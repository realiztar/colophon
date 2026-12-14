//! Loading the models and recognizing a page.

use std::fmt;
use std::path::Path;
use std::time::Instant;

use image::RgbaImage;
use ocrs::{DecodeMethod, ImageSource, OcrEngine, OcrEngineParams, OcrInput, TextItem};
use rten_imageproc::{Point, RotatedRect};

use crate::error::{Error, Result};
use crate::models::{DETECTION_MODEL, ModelFile, RECOGNITION_MODEL, models_present};
use crate::page::{Page, RawChar, Rect, build_page};
use crate::tiles::tiles;

/// The detection network's input, width by height, if the model doesn't
/// say (the ocrs model is this size).
const DETECTOR_INPUT: (u32, u32) = (600, 800);

/// Share of the work that detection takes, for progress: reading the lines
/// takes most of the time.
const DETECTION_SHARE: f32 = 0.15;

/// How to recognize. The defaults suit book pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// Lines read in one go. On a page of 40 lines (4 cores), reading
    /// them all at once peaked at 680 MB; 8 at a time (the default), at
    /// 385 MB for 5% more time; 1 at a time, at 295 MB (most of it
    /// detection) but 30% slower.
    pub lines_per_batch: usize,
    /// When above 0, characters are decoded with a beam search keeping
    /// this many candidates instead of taking the likeliest character at
    /// each step. Measured on a book page with a width of 10: 15 to 20%
    /// slower, for half a point more words right. Off (0) by default.
    pub beam_width: u32,
}

impl Default for Options {
    fn default() -> Self {
        Options { lines_per_batch: 8, beam_width: 0 }
    }
}

/// The OCR engine with its models loaded. Loading takes a few milliseconds
/// (the models are small), so it's fine to load on first use; keep it for
/// the next pages. It can be shared between threads.
pub struct Ocr {
    engine: OcrEngine,
    options: Options,
    /// Width and height the detection network takes.
    detector: (u32, u32),
}

impl fmt::Debug for Ocr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ocr").field("options", &self.options).field("detector", &self.detector).finish()
    }
}

impl Ocr {
    /// Loads the models from `dir`, where [`download_models`] put them,
    /// with the default [`Options`].
    ///
    /// [`download_models`]: crate::download_models
    pub fn load(dir: &Path) -> Result<Ocr> {
        Ocr::load_with(dir, Options::default())
    }

    /// [`Ocr::load`] with other [`Options`].
    pub fn load_with(dir: &Path, options: Options) -> Result<Ocr> {
        if !models_present(dir) {
            return Err(Error::ModelsMissing);
        }
        let detection = load_model(dir, &DETECTION_MODEL)?;
        let detector = input_size(&detection).unwrap_or(DETECTOR_INPUT);
        log::debug!("ocr: detection input {}x{} px", detector.0, detector.1);
        let engine = OcrEngine::new(OcrEngineParams {
            detection_model: Some(detection),
            recognition_model: Some(load_model(dir, &RECOGNITION_MODEL)?),
            decode_method: match options.beam_width {
                0 => DecodeMethod::Greedy,
                width => DecodeMethod::BeamSearch { width },
            },
            ..OcrEngineParams::default()
        })
        .map_err(|e| Error::Model { file: RECOGNITION_MODEL.name, message: e.to_string() })?;
        let options = Options { lines_per_batch: options.lines_per_batch.max(1), ..options };
        Ok(Ocr { engine, options, detector })
    }

    /// The options in use (`lines_per_batch` at least 1).
    pub fn options(&self) -> Options {
        self.options
    }

    /// Finds and reads the text in an image: a page rendered by
    /// `colophon-pdf`, say. Blocks while it works, on all the cores it
    /// can use: call it from a background thread.
    pub fn recognize(&self, image: &RgbaImage) -> Result<Page> {
        self.recognize_with(image, |_| true)
    }

    /// [`Ocr::recognize`], telling `progress` how far it has got (0 to 1)
    /// after each step: detection, then each batch of lines. Returning
    /// `false` stops with [`Error::Cancelled`], when the reader has left
    /// the page, say.
    pub fn recognize_with(&self, image: &RgbaImage, mut progress: impl FnMut(f32) -> bool) -> Result<Page> {
        let (width, height) = image.dimensions();
        if width == 0 || height == 0 {
            return Ok(build_page(width, height, &[]));
        }
        let start = Instant::now();
        let input = self.prepare(image)?;
        let words = self.detect(image, &input, &mut progress)?;
        let detected = start.elapsed();
        let lines = self.engine.find_text_lines(&input, &words);
        let laid_out = start.elapsed();

        let mut raw: Vec<Vec<RawChar>> = Vec::with_capacity(lines.len());
        let mut read = 0;
        for batch in lines.chunks(self.options.lines_per_batch) {
            let texts = self.engine.recognize_text(&input, batch).map_err(recognition_error)?;
            raw.extend(texts.iter().flatten().map(|line| line.chars().iter().map(raw_char).collect()));
            read += batch.len();
            if !progress(DETECTION_SHARE + (1.0 - DETECTION_SHARE) * read as f32 / lines.len() as f32) {
                return Err(Error::Cancelled);
            }
        }
        log::debug!(
            "ocr: {width}x{height} px, {} words in {} lines; ms to detect {}, find lines {}, read {}",
            words.len(),
            lines.len(),
            detected.as_millis(),
            (laid_out - detected).as_millis(),
            (start.elapsed() - laid_out).as_millis(),
        );
        Ok(build_page(width, height, &raw))
    }

    fn prepare(&self, image: &RgbaImage) -> Result<OcrInput> {
        let source = ImageSource::from_bytes(image.as_raw(), image.dimensions())
            .map_err(|e| Error::Recognition(e.to_string()))?;
        self.engine.prepare_input(source).map_err(recognition_error)
    }

    /// The boxes of the words, in pixels of the image, in no order; in
    /// tiles when the image is too big for the detector in one go (see
    /// the `tiles` module).
    fn detect(
        &self,
        image: &RgbaImage,
        input: &OcrInput,
        progress: &mut impl FnMut(f32) -> bool,
    ) -> Result<Vec<RotatedRect>> {
        let tiles = tiles(image.width(), image.height(), self.detector);
        let mut words = Vec::new();
        if let [_] = tiles[..] {
            words = self.engine.detect_words(input).map_err(recognition_error)?;
        } else {
            for (i, tile) in tiles.iter().enumerate() {
                let part =
                    image::imageops::crop_imm(image, tile.x, tile.y, tile.width, tile.height).to_image();
                let found = self.engine.detect_words(&self.prepare(&part)?).map_err(recognition_error)?;
                for word in found {
                    let center = word.center();
                    let (x, y) = (center.x + tile.x as f32, center.y + tile.y as f32);
                    if tile.owns(x, y) {
                        let center = Point::from_yx(y, x);
                        words.push(RotatedRect::new(center, word.up_axis(), word.width(), word.height()));
                    }
                }
                if i + 1 < tiles.len() && !progress(DETECTION_SHARE * (i + 1) as f32 / tiles.len() as f32) {
                    return Err(Error::Cancelled);
                }
            }
            log::debug!("ocr: detected in {} tiles", tiles.len());
        }
        if !progress(DETECTION_SHARE) {
            return Err(Error::Cancelled);
        }
        Ok(words)
    }
}

fn raw_char(c: &ocrs::TextChar) -> RawChar {
    let r = &c.rect;
    RawChar {
        ch: c.char,
        rect: Rect::new(r.left() as f32, r.top() as f32, r.width() as f32, r.height() as f32),
    }
}

fn load_model(dir: &Path, model: &ModelFile) -> Result<rten::Model> {
    rten::Model::load_file(dir.join(model.name))
        .map_err(|e| Error::Model { file: model.name, message: e.to_string() })
}

/// The width and height of a model's image input (batch, channels, height,
/// width), when fixed.
fn input_size(model: &rten::Model) -> Option<(u32, u32)> {
    let id = *model.input_ids().first()?;
    match model.node_info(id)?.shape()?[..] {
        [_, _, rten::Dimension::Fixed(h), rten::Dimension::Fixed(w)] => Some((w as u32, h as u32)),
        _ => None,
    }
}

fn recognition_error(e: ocrs::OcrError) -> Error {
    Error::Recognition(e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_can_be_shared_between_threads() {
        fn shareable<T: Send + Sync>() {}
        shareable::<Ocr>();
    }

    #[test]
    fn missing_models_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(Ocr::load(dir.path()), Err(Error::ModelsMissing)));
    }
}
