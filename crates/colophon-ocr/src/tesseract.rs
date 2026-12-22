//! Optional desktop OCR for installed languages beyond ocrs's alphabet.
//! No page is written to disk. The reader explicitly chooses the executable.
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use crate::page::{RawChar, build_page};
use crate::{Error, Page, Rect, Result, RgbaImage};

#[derive(Debug)]
pub struct Tesseract {
    executable: PathBuf,
    language: String,
}

impl Tesseract {
    pub fn configured() -> Option<Self> {
        let executable = PathBuf::from(std::env::var_os("COLOPHON_TESSERACT")?);
        let language = std::env::var("COLOPHON_OCR_LANG").unwrap_or_else(|_| "spa".to_owned());
        if !executable.is_absolute()
            || !executable.is_file()
            || language.is_empty()
            || !language.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'+'))
        {
            return None;
        }
        Some(Self { executable, language })
    }

    pub fn recognize(&self, image: &RgbaImage) -> Result<Page> {
        let mut child = Command::new(&self.executable)
            .env("OMP_THREAD_LIMIT", "2")
            .args(["stdin", "stdout", "-l", &self.language, "-c", "tessedit_create_tsv=1"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut input = child.stdin.take().expect("piped input");
        let (width, height) = image.dimensions();
        let output = std::thread::scope(|scope| -> Result<_> {
            let writer = scope.spawn(move || -> std::io::Result<()> {
                writeln!(input, "P6\n{width} {height}\n255")?;
                let mut row = Vec::with_capacity(width as usize * 3);
                for pixels in image.rows() {
                    row.clear();
                    for pixel in pixels {
                        row.extend_from_slice(&pixel.0[..3]);
                    }
                    input.write_all(&row)?;
                }
                Ok(())
            });
            let result = child.wait_with_output()?;
            if !result.status.success() {
                return Err(Error::Recognition(format!(
                    "Tesseract failed. Check the {} language data.",
                    self.language
                )));
            }
            writer.join().map_err(|_| Error::Recognition("Tesseract input failed".into()))??;
            Ok(result.stdout)
        })?;
        let text = std::str::from_utf8(&output).map_err(|e| Error::Recognition(e.to_string()))?;
        Ok(parse(width, height, text))
    }
}

// TSV gives a box per word. Subdivide it for the selection model, counting
// characters rather than UTF-8 bytes so accented letters keep their place.
fn parse(width: u32, height: u32, tsv: &str) -> Page {
    let mut lines = Vec::new();
    let mut last = None;
    for row in tsv.lines() {
        let fields: Vec<_> = row.splitn(12, '\t').collect();
        if fields.len() != 12 || fields[0] != "5" || fields[11].trim().is_empty() {
            continue;
        }
        let Some([x, y, w, h]) = fields[6..10]
            .iter()
            .map(|v| v.parse::<u32>().ok())
            .collect::<Option<Vec<_>>>()
            .and_then(|v| <[u32; 4]>::try_from(v).ok())
        else {
            continue;
        };
        let id = (fields[1], fields[2], fields[3], fields[4]);
        if last != Some(id) {
            lines.push(Vec::new());
            last = Some(id);
        }
        let line = lines.last_mut().expect("line created above");
        if !line.is_empty() {
            line.push(RawChar { ch: ' ', rect: Rect::default() });
        }
        let step = w as f32 / fields[11].chars().count() as f32;
        for (index, ch) in fields[11].chars().enumerate() {
            line.push(RawChar {
                ch,
                rect: Rect::new(x as f32 + step * index as f32, y as f32, step, h as f32),
            });
        }
    }
    build_page(width, height, &lines)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spanish_letters_keep_their_boxes() {
        let text = "5\t1\t1\t1\t1\t1\t0\t0\t70\t20\t90\tcanción\n5\t1\t1\t1\t1\t2\t80\t0\t40\t20\t90\tniño";
        let page = parse(120, 20, text);
        assert_eq!(page.text(), "canción niño");
        assert_eq!(page.words().next().unwrap().chars.len(), 7);
    }
}
