//! The cover as a file, for the desktop controls that take a URL (MPRIS) or
//! a path (Windows): written once per cover, named by its fingerprint and
//! the process, so that a new cover gets a new name the desktop does not
//! have in its own cache, and removed when another replaces it or the
//! controls go.

use std::path::{Path, PathBuf};

/// The cover file shown, if any.
#[derive(Debug)]
pub(crate) struct CoverFile {
    dir: PathBuf,
    path: Option<PathBuf>,
}

impl CoverFile {
    /// Covers in `dir`, else in `colophon-media` in the system's cache
    /// folder.
    pub(crate) fn new(dir: Option<&Path>) -> CoverFile {
        CoverFile { dir: dir.map_or_else(default_dir, Path::to_path_buf), path: None }
    }

    /// Writes `bytes`, a JPEG or PNG file, in place of the cover before;
    /// `None` removes it. The new file's path, `None` if there is no cover or
    /// it could not be written.
    pub(crate) fn set(&mut self, bytes: Option<&[u8]>) -> Option<&Path> {
        let old = self.path.take();
        if let Some(bytes) = bytes.filter(|b| !b.is_empty()) {
            match self.write(bytes) {
                Ok(path) => self.path = Some(path),
                Err(e) => {
                    log::warn!("media controls: could not keep the cover in {}: {e}", self.dir.display())
                }
            }
        }
        if let Some(old) = old.filter(|old| Some(old) != self.path.as_ref()) {
            let _ = std::fs::remove_file(old);
        }
        self.path.as_deref()
    }

    fn write(&self, bytes: &[u8]) -> std::io::Result<PathBuf> {
        let name =
            format!("cover-{}-{:016x}.{}", std::process::id(), crate::fingerprint(bytes), extension(bytes));
        let path = self.dir.join(name);
        if !path.exists() {
            std::fs::create_dir_all(&self.dir)?;
            // Written aside and renamed, so that the desktop never reads half
            // a picture.
            let part = path.with_extension("part");
            std::fs::write(&part, bytes)?;
            std::fs::rename(&part, &path)?;
        }
        Ok(path)
    }
}

impl Drop for CoverFile {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// `colophon-media` in the system's cache folder, else in a temporary one.
fn default_dir() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .unwrap_or_else(std::env::temp_dir)
        .join("colophon-media")
}

/// The picture's usual extension, from its first bytes.
fn extension(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG") {
        "png"
    } else if bytes.starts_with(b"GIF8") {
        "gif"
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "webp"
    } else {
        "jpg"
    }
}

/// A `file://` URL for an absolute path, with what URLs cannot hold
/// percent-encoded.
#[cfg(unix)]
pub(crate) fn file_url(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;

    let mut url = String::from("file://");
    for &byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            url.push(char::from(byte));
        } else {
            url.push_str(&format!("%{byte:02X}"));
        }
    }
    url
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    const JPEG: &[u8] = b"\xFF\xD8\xFF\xE0 a cover";
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n another";

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("colophon-media-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn one_file_per_cover() {
        let dir = scratch("covers");
        let mut covers = CoverFile::new(Some(&dir));
        let first = covers.set(Some(JPEG)).unwrap().to_path_buf();
        assert_eq!(std::fs::read(&first).unwrap(), JPEG);
        assert_eq!(first.extension().unwrap(), "jpg");
        assert_eq!(covers.set(Some(JPEG)).unwrap(), first);
        let second = covers.set(Some(PNG)).unwrap().to_path_buf();
        assert_eq!(second.extension().unwrap(), "png");
        assert!(!first.exists() && second.exists());
        assert_eq!(covers.set(Some(&[])), None);
        assert!(!second.exists());
        covers.set(Some(PNG));
        drop(covers);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn urls_are_encoded() {
        assert_eq!(file_url(Path::new("/home/ana/.cache/c-1.jpg")), "file:///home/ana/.cache/c-1.jpg");
        assert_eq!(
            file_url(Path::new("/home/José María/x#1.png")),
            "file:///home/Jos%C3%A9%20Mar%C3%ADa/x%231.png"
        );
    }

    #[test]
    fn extensions_follow_the_bytes() {
        assert_eq!(extension(JPEG), "jpg");
        assert_eq!(extension(PNG), "png");
        assert_eq!(extension(b"RIFF\0\0\0\0WEBPVP8 "), "webp");
        assert_eq!(extension(b""), "jpg");
    }
}
