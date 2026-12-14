//! An open comic: its pages in reading order and what ComicInfo says.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use image::RgbaImage;

use crate::archive::{Container, Item};
use crate::decode::decode_image;
use crate::error::{Error, Result};
use crate::info::Info;
use crate::natural;

/// File extensions read as pages.
const PAGE_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp", "gif", "bmp"];

/// Bytes read from the start of a page to find its size without decoding it.
const SIZE_PREFIX: u64 = 64 << 10;

/// A comic or manga: a CBZ, CB7, CBT or CBR archive, or a folder of images.
///
/// Reading methods take `&self`; a comic can be shared between threads (one
/// decoding the current page, another preloading the next).
#[derive(Debug)]
pub struct Comic {
    path: PathBuf,
    container: Container,
    pages: Vec<Item>,
    info: Info,
    sizes: Mutex<Vec<Option<(u32, u32)>>>,
}

impl Comic {
    /// Opens a comic archive or a folder of images and lists its pages.
    pub fn open(path: impl AsRef<Path>) -> Result<Comic> {
        let path = path.as_ref();
        let (container, items) = Container::open(path)?;

        let comic_info = items
            .iter()
            .filter(|item| {
                file_name(&item.name).eq_ignore_ascii_case("ComicInfo.xml") && !is_hidden(&item.name)
            })
            .min_by_key(|item| item.name.matches('/').count());
        let mut info = match comic_info {
            Some(item) => match container.read(item) {
                Ok(bytes) => Info::parse_comic_info(&bytes).unwrap_or_default(),
                Err(e) => {
                    log::warn!("could not read {}: {e}", item.name);
                    Info::default()
                }
            },
            None => Info::default(),
        };
        let stem = if path.is_dir() { path.file_name() } else { path.file_stem() };
        if let Some(stem) = stem.and_then(|s| s.to_str()) {
            info.complete_from_name(stem);
        }

        let mut pages: Vec<Item> = items.into_iter().filter(|item| is_page(&item.name)).collect();
        if pages.is_empty() {
            return Err(Error::NoPages);
        }
        pages.sort_by(|a, b| natural::compare(&a.name, &b.name));
        container.use_pages(&pages)?;
        let sizes = Mutex::new(vec![None; pages.len()]);
        Ok(Comic { path: path.to_owned(), container, pages, info, sizes })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// ComicInfo, completed with series, volume and number from the file name.
    pub fn info(&self) -> &Info {
        &self.info
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// Path of the page inside the archive or folder.
    pub fn page_name(&self, index: usize) -> Result<&str> {
        Ok(&self.page(index)?.name)
    }

    /// The page's file as stored (JPEG, PNG...).
    pub fn page_bytes(&self, index: usize) -> Result<Vec<u8>> {
        self.container.read(self.page(index)?)
    }

    /// Width and height of a page, read from the image header without
    /// decoding it. Cached after the first call.
    pub fn page_size(&self, index: usize) -> Result<(u32, u32)> {
        let item = self.page(index)?;
        if let Some(size) = self.sizes.lock().ok().and_then(|sizes| sizes[index]) {
            return Ok(size);
        }
        let prefix = self.container.read_prefix(item, SIZE_PREFIX)?;
        let size = match header_size(&prefix) {
            Some(size) => size,
            None if prefix.len() as u64 >= SIZE_PREFIX => {
                // A big EXIF or ICC block before the frame header.
                let bytes = self.container.read(item)?;
                header_size(&bytes).ok_or_else(|| decode_error(index, "unknown image size"))?
            }
            None => return Err(decode_error(index, "unknown image size")),
        };
        if let Ok(mut sizes) = self.sizes.lock() {
            sizes[index] = Some(size);
        }
        Ok(size)
    }

    /// Decodes a page to RGBA, scaled down to fit in `max_width` x
    /// `max_height` (aspect ratio kept, never scaled up; 0 means no limit).
    pub fn decode(&self, index: usize, max_width: u32, max_height: u32) -> Result<RgbaImage> {
        let bytes = self.page_bytes(index)?;
        let image = decode_image(&bytes, max_width, max_height).map_err(|e| decode_error(index, &e))?;
        if let Ok(mut sizes) = self.sizes.lock()
            && sizes[index].is_none()
            && max_width == 0
            && max_height == 0
        {
            sizes[index] = Some(image.dimensions());
        }
        Ok(image)
    }

    /// The page is a two-page spread: ComicInfo says so, or it is clearly
    /// wider than tall.
    pub fn is_double(&self, index: usize) -> Result<bool> {
        self.page(index)?;
        if self.info.pages.iter().any(|p| p.image == index && p.double_page) {
            return Ok(true);
        }
        let (w, h) = self.page_size(index)?;
        Ok(w as f32 > h as f32 * 1.1)
    }

    /// Index of the cover: ComicInfo's front cover, or the first page.
    pub fn cover_index(&self) -> usize {
        self.info
            .pages
            .iter()
            .find(|p| p.kind == crate::PageKind::FrontCover && p.image < self.pages.len())
            .map_or(0, |p| p.image)
    }

    /// The cover decoded to fit in `max_width` x `max_height`.
    pub fn cover(&self, max_width: u32, max_height: u32) -> Result<RgbaImage> {
        self.decode(self.cover_index(), max_width, max_height)
    }

    fn page(&self, index: usize) -> Result<&Item> {
        self.pages.get(index).ok_or(Error::PageOutOfRange { index, count: self.pages.len() })
    }
}

fn decode_error(index: usize, message: &str) -> Error {
    Error::Decode { index, message: message.to_owned() }
}

fn header_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let size = imagesize::blob_size(bytes).ok()?;
    let w = u32::try_from(size.width).ok()?;
    let h = u32::try_from(size.height).ok()?;
    (w > 0 && h > 0).then_some((w, h))
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Resource forks, dotfiles and anything in a hidden folder.
fn is_hidden(path: &str) -> bool {
    path.split('/').any(|part| part.starts_with('.') || part.eq_ignore_ascii_case("__MACOSX"))
}

fn is_page(path: &str) -> bool {
    let name = file_name(path);
    let Some((_, ext)) = name.rsplit_once('.') else {
        return false;
    };
    PAGE_EXTENSIONS.iter().any(|e| e.eq_ignore_ascii_case(ext))
        && !is_hidden(path)
        && !name.eq_ignore_ascii_case("Thumbs.db")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_filter() {
        assert!(is_page("01.jpg"));
        assert!(is_page("Chapter 1/02.JPEG"));
        assert!(is_page("x.webp"));
        assert!(!is_page("__MACOSX/._01.jpg"));
        assert!(!is_page("__MACOSX/01.jpg"));
        assert!(!is_page(".hidden.png"));
        assert!(!is_page(".thumbs/01.png"));
        assert!(!is_page("Thumbs.db"));
        assert!(!is_page("ComicInfo.xml"));
        assert!(!is_page("jpg"));
    }
}
