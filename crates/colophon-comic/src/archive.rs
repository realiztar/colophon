//! Comic containers: ZIP (CBZ), 7z (CB7), tar (CBT), RAR (CBR) and folders.
//!
//! Each container lists its files once when opened and then reads single
//! files on demand. Archives that need a mutable reader sit behind a mutex so
//! a [`crate::Comic`] can be shared between threads.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use crate::error::{Error, Result};

/// Decoded files of a solid 7z block kept in memory after the requested
/// one, so reading forward doesn't decode the block from its start again.
const SOLID_CACHE_BYTES: u64 = 64 << 20;

/// Folder depth searched for images when opening a plain folder.
const MAX_FOLDER_DEPTH: usize = 8;

/// A file inside a container.
#[derive(Debug, Clone)]
pub(crate) struct Item {
    /// Path inside the container, with `/` separators.
    pub name: String,
    loc: Loc,
}

#[derive(Debug, Clone, Copy)]
enum Loc {
    /// Index of the entry in the archive's own list.
    Index(usize),
    /// Data position in an uncompressed tar file.
    Span { offset: u64, size: u64 },
    /// A file under the folder, found by its name.
    Path,
}

#[derive(Debug)]
pub(crate) enum Container {
    Zip(Mutex<zip::ZipArchive<BufReader<File>>>),
    SevenZ(Box<Mutex<SevenZ>>),
    Tar(PathBuf),
    Folder(PathBuf),
    #[cfg(feature = "cbr")]
    Rar(Box<Mutex<rar_reader::Archive<BufReader<File>>>>),
}

/// The container formats, from the file's first bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Zip,
    SevenZ,
    Tar,
    Rar,
}

impl Container {
    /// Opens `path` and lists its files (directories excluded).
    pub(crate) fn open(path: &Path) -> Result<(Container, Vec<Item>)> {
        if path.is_dir() {
            let mut items = Vec::new();
            list_folder(path, "", 0, &mut items)?;
            return Ok((Container::Folder(path.to_owned()), items));
        }
        match detect(path)? {
            Format::Zip => open_zip(path),
            Format::SevenZ => open_7z(path),
            Format::Tar => open_tar(path),
            Format::Rar => open_rar(path),
        }
    }

    /// Reads a whole file.
    pub(crate) fn read(&self, item: &Item) -> Result<Vec<u8>> {
        match (self, item.loc) {
            (Container::Zip(zip), Loc::Index(i)) => {
                let mut zip = lock(zip);
                let mut file = zip.by_index(i).map_err(zip_error)?;
                let mut out = Vec::with_capacity(file.size().min(256 << 20) as usize);
                file.read_to_end(&mut out)?;
                Ok(out)
            }
            (Container::SevenZ(sevenz), Loc::Index(i)) => lock(sevenz).read(i),
            (Container::Tar(path), Loc::Span { offset, size }) => {
                let mut file = File::open(path)?;
                file.seek(SeekFrom::Start(offset))?;
                let mut out = Vec::with_capacity(size.min(256 << 20) as usize);
                file.take(size).read_to_end(&mut out)?;
                Ok(out)
            }
            (Container::Folder(root), Loc::Path) => Ok(std::fs::read(root.join(&item.name))?),
            #[cfg(feature = "cbr")]
            (Container::Rar(rar), Loc::Index(i)) => lock(rar).extract_to_vec(i).map_err(rar_error),
            _ => Err(Error::Invalid(format!("no such file: {}", item.name))),
        }
    }

    /// Reads at least the first `len` bytes of a file (all of it when shorter),
    /// cheaply where the container allows it.
    pub(crate) fn read_prefix(&self, item: &Item, len: u64) -> Result<Vec<u8>> {
        match (self, item.loc) {
            (Container::Zip(zip), Loc::Index(i)) => {
                let mut zip = lock(zip);
                let file = zip.by_index(i).map_err(zip_error)?;
                let mut out = Vec::new();
                file.take(len).read_to_end(&mut out)?;
                Ok(out)
            }
            (Container::Tar(path), Loc::Span { offset, size }) => {
                let mut file = File::open(path)?;
                file.seek(SeekFrom::Start(offset))?;
                let mut out = Vec::new();
                file.take(size.min(len)).read_to_end(&mut out)?;
                Ok(out)
            }
            (Container::Folder(root), Loc::Path) => {
                let mut out = Vec::new();
                File::open(root.join(&item.name))?.take(len).read_to_end(&mut out)?;
                Ok(out)
            }
            _ => self.read(item),
        }
    }

    /// Checks that the pages can be read (not encrypted, not in a RAR 4
    /// solid stream) and tells a solid 7z which files to keep in memory.
    pub(crate) fn use_pages(&self, pages: &[Item]) -> Result<()> {
        let indices = pages.iter().filter_map(|item| match item.loc {
            Loc::Index(i) => Some(i),
            _ => None,
        });
        match self {
            Container::Zip(zip) => {
                let mut zip = lock(zip);
                for i in indices {
                    if zip.by_index_raw(i).map_err(zip_error)?.encrypted() {
                        return Err(Error::Unsupported("encrypted ZIP archives".into()));
                    }
                }
            }
            Container::SevenZ(sevenz) => {
                let mut sevenz = lock(sevenz);
                sevenz.pages = vec![false; sevenz.archive.files.len()];
                for i in indices {
                    if let Some(slot) = sevenz.pages.get_mut(i) {
                        *slot = true;
                    }
                }
            }
            #[cfg(feature = "cbr")]
            Container::Rar(rar) => {
                let rar = lock(rar);
                for i in indices {
                    let entry = &rar.entries()[i];
                    if entry.encrypted {
                        return Err(Error::Unsupported("encrypted RAR archives".into()));
                    }
                    // libarchive, which rar-reader ports, can't continue a
                    // RAR 4 solid stream past its first file.
                    if entry.solid && rar.format() == rar_reader::Format::Rar4 {
                        return Err(Error::Unsupported(
                            "solid RAR 4 archives can't be read; convert the comic to CBZ".into(),
                        ));
                    }
                }
            }
            Container::Tar(_) | Container::Folder(_) => {}
        }
        Ok(())
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panic while reading leaves the archive usable: every read seeks first.
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn detect(path: &Path) -> Result<Format> {
    let mut head = [0u8; 512];
    let mut file = File::open(path)?;
    let mut len = 0;
    while len < head.len() {
        match file.read(&mut head[len..])? {
            0 => break,
            n => len += n,
        }
    }
    let head = &head[..len];
    if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") || head.starts_with(b"PK\x07\x08") {
        return Ok(Format::Zip);
    }
    if head.starts_with(b"7z\xBC\xAF\x27\x1C") {
        return Ok(Format::SevenZ);
    }
    if head.starts_with(b"Rar!\x1A\x07") {
        return Ok(Format::Rar);
    }
    if head.len() >= 262 && &head[257..262] == b"ustar" {
        return Ok(Format::Tar);
    }
    // Self-extracting or oddly built archives: trust the extension.
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    match ext.as_str() {
        "cbz" | "zip" => Ok(Format::Zip),
        "cb7" | "7z" => Ok(Format::SevenZ),
        "cbt" | "tar" => Ok(Format::Tar),
        "cbr" | "rar" => Ok(Format::Rar),
        _ => Err(Error::Unsupported(format!("unknown comic format: {}", path.display()))),
    }
}

fn list_folder(root: &Path, prefix: &str, depth: usize, items: &mut Vec<Item>) -> Result<()> {
    let dir = if prefix.is_empty() { root.to_owned() } else { root.join(prefix) };
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let rel = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
        let path = entry.path();
        if path.is_dir() {
            if depth < MAX_FOLDER_DEPTH {
                list_folder(root, &rel, depth + 1, items)?;
            }
        } else if path.is_file() {
            items.push(Item { name: rel, loc: Loc::Path });
        }
    }
    Ok(())
}

fn open_zip(path: &Path) -> Result<(Container, Vec<Item>)> {
    let mut zip = zip::ZipArchive::new(BufReader::new(File::open(path)?)).map_err(zip_error)?;
    let mut items = Vec::new();
    for i in 0..zip.len() {
        let file = zip.by_index_raw(i).map_err(zip_error)?;
        if file.is_dir() {
            continue;
        }
        let name = file.name().map_err(zip_error)?.replace('\\', "/");
        items.push(Item { name, loc: Loc::Index(i) });
    }
    Ok((Container::Zip(Mutex::new(zip)), items))
}

fn zip_error(e: zip::result::ZipError) -> Error {
    match e {
        zip::result::ZipError::Io(e) => Error::Io(e),
        zip::result::ZipError::UnsupportedArchive(what) => Error::Unsupported(what.to_string()),
        other => Error::Invalid(other.to_string()),
    }
}

fn open_tar(path: &Path) -> Result<(Container, Vec<Item>)> {
    let mut archive = tar::Archive::new(BufReader::new(File::open(path)?));
    let mut items = Vec::new();
    for entry in archive.entries_with_seek()? {
        let entry = entry?;
        if !matches!(entry.header().entry_type(), tar::EntryType::Regular | tar::EntryType::Continuous) {
            continue;
        }
        let name = String::from_utf8_lossy(&entry.path_bytes()).replace('\\', "/");
        let name = name.trim_start_matches("./").to_owned();
        items.push(Item { name, loc: Loc::Span { offset: entry.raw_file_position(), size: entry.size() } });
    }
    Ok((Container::Tar(path.to_owned()), items))
}

/// A 7z archive with a small cache for solid blocks.
pub(crate) struct SevenZ {
    file: BufReader<File>,
    archive: sevenz_rust2::Archive,
    /// Which files (by index) are pages and worth caching.
    pages: Vec<bool>,
    cache: HashMap<usize, Vec<u8>>,
}

impl std::fmt::Debug for SevenZ {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SevenZ")
            .field("files", &self.archive.files.len())
            .field("solid", &self.archive.is_solid)
            .field("cached", &self.cache.len())
            .finish()
    }
}

fn open_7z(path: &Path) -> Result<(Container, Vec<Item>)> {
    let mut file = BufReader::new(File::open(path)?);
    let archive =
        sevenz_rust2::Archive::read(&mut file, &sevenz_rust2::Password::empty()).map_err(sevenz_error)?;
    let items = archive
        .files
        .iter()
        .enumerate()
        .filter(|(_, f)| !f.is_directory && !f.is_anti_item)
        .map(|(i, f)| Item { name: f.name.replace('\\', "/"), loc: Loc::Index(i) })
        .collect();
    let pages = vec![true; archive.files.len()];
    let sevenz = SevenZ { file, archive, pages, cache: HashMap::new() };
    Ok((Container::SevenZ(Box::new(Mutex::new(sevenz))), items))
}

impl SevenZ {
    /// Reads file `index`. In a solid block every file before it has to be
    /// decoded too, so the page files after it are kept, up to a budget.
    fn read(&mut self, index: usize) -> Result<Vec<u8>> {
        if let Some(bytes) = self.cache.get(&index) {
            return Ok(bytes.clone());
        }
        let SevenZ { file, archive, pages, cache } = self;
        let Some(block) = archive.stream_map.file_block_index.get(index).copied().flatten() else {
            return Ok(Vec::new());
        };
        let first = archive.stream_map.block_first_file_index[block];
        cache.clear();
        let mut next = first;
        let mut found = None;
        let mut budget = SOLID_CACHE_BYTES;
        let password = sevenz_rust2::Password::empty();
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(4)) as u32;
        let decoder = sevenz_rust2::BlockDecoder::new(threads, block, archive, &password, file);
        let result = decoder.for_each_entries(&mut |entry, reader| {
            let current = next;
            next += 1;
            if current == index {
                let mut data = Vec::with_capacity(entry.size.min(256 << 20) as usize);
                reader.read_to_end(&mut data)?;
                found = Some(data);
                return Ok(true);
            }
            if found.is_none() {
                io::copy(reader, &mut io::sink())?;
                return Ok(true);
            }
            if !pages.get(current).copied().unwrap_or(false) || entry.size > budget {
                return Ok(false);
            }
            let mut data = Vec::with_capacity(entry.size as usize);
            reader.read_to_end(&mut data)?;
            budget -= entry.size;
            cache.insert(current, data);
            Ok(true)
        });
        // The data is good even when a later file of the block fails.
        match (found, result) {
            (Some(data), _) => Ok(data),
            (None, Err(e)) => Err(sevenz_error(e)),
            (None, Ok(_)) => Err(Error::Invalid(format!("file {index} not found in its 7z block"))),
        }
    }
}

fn sevenz_error(e: sevenz_rust2::Error) -> Error {
    use sevenz_rust2::Error as E;
    match e {
        E::PasswordRequired | E::MaybeBadPassword(_) => Error::Unsupported("encrypted 7z archives".into()),
        E::UnsupportedCompressionMethod(m) => Error::Unsupported(format!("7z compression method {m}")),
        E::Unsupported(what) => Error::Unsupported(format!("7z archive: {what}")),
        E::ExternalUnsupported => Error::Unsupported("7z archive with an external compression method".into()),
        E::Io(e, _) | E::FileOpen(e, _) => Error::Io(e),
        other => Error::Invalid(other.to_string()),
    }
}

#[cfg(feature = "cbr")]
fn open_rar(path: &Path) -> Result<(Container, Vec<Item>)> {
    let mut limits = rar_reader::Limits::default();
    // A long reading session extracts the same pages many times.
    limits.max_total_size = u64::MAX;
    let archive = rar_reader::Archive::open_path(path, limits).map_err(rar_error)?;
    let mut items = Vec::new();
    for (i, entry) in archive.entries().iter().enumerate() {
        if !entry.is_file() {
            continue;
        }
        items.push(Item { name: entry.name.replace('\\', "/"), loc: Loc::Index(i) });
    }
    Ok((Container::Rar(Box::new(Mutex::new(archive))), items))
}

#[cfg(not(feature = "cbr"))]
fn open_rar(_path: &Path) -> Result<(Container, Vec<Item>)> {
    Err(Error::Unsupported("RAR comics (CBR) are not supported in this build".into()))
}

#[cfg(feature = "cbr")]
fn rar_error(e: rar_reader::Error) -> Error {
    match e {
        rar_reader::Error::Io(e) | rar_reader::Error::Output(e) => Error::Io(e),
        rar_reader::Error::Unsupported(what) => Error::Unsupported(format!("RAR archive with {what}")),
        other => Error::Invalid(other.to_string()),
    }
}
