//! Installing StarDict dictionaries from archives, and querying all the
//! installed ones.

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::dictionary::{Dictionary, Entry};
use crate::error::{Error, Result};

/// A dictionary just installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub name: String,
    pub word_count: usize,
    /// Its own folder under the destination.
    pub dir: PathBuf,
}

/// Folder depth searched for `.ifo` files.
const MAX_DEPTH: usize = 6;

/// Installs the StarDict dictionary in `source` (a folder, an `.ifo` file,
/// a `.zip`, `.tar`, `.tar.gz`/`.tgz`, `.tar.bz2` or `.tar.xz`) into its own
/// folder under `dest_dir`, replacing an earlier install of the same name.
/// When the archive holds several dictionaries, all are installed and the
/// first is returned; see [`install_all`].
pub fn install(source: impl AsRef<Path>, dest_dir: impl AsRef<Path>) -> Result<Installed> {
    install_all(source, dest_dir)?
        .into_iter()
        .next()
        .ok_or_else(|| Error::NotFound("no StarDict dictionary".into()))
}

/// Installs every StarDict dictionary found in `source`.
pub fn install_all(source: impl AsRef<Path>, dest_dir: impl AsRef<Path>) -> Result<Vec<Installed>> {
    let (source, dest_dir) = (source.as_ref(), dest_dir.as_ref());
    std::fs::create_dir_all(dest_dir)?;
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
    let staging = Staging(dest_dir.join(format!(".installing-{}-{nanos}", std::process::id())));
    std::fs::create_dir_all(&staging.0)?;

    unpack(source, &staging.0)?;
    let mut ifos = Vec::new();
    find_ifos(&staging.0, 0, &mut ifos)?;
    ifos.sort();
    if ifos.is_empty() {
        return Err(Error::NotFound(format!("no StarDict dictionary (.ifo) in {}", source.display())));
    }

    // One broken dictionary in a bundle doesn't stop the others.
    let mut installed = Vec::new();
    let mut first_error = None;
    for ifo in ifos {
        match install_one(&ifo, dest_dir) {
            Ok(one) => installed.push(one),
            Err(e) => {
                log::warn!("could not install {}: {e}", ifo.display());
                first_error.get_or_insert(e);
            }
        }
    }
    match first_error {
        Some(e) if installed.is_empty() => Err(e),
        _ => Ok(installed),
    }
}

/// Moves one unpacked dictionary into its folder under `dest_dir`.
fn install_one(ifo: &Path, dest_dir: &Path) -> Result<Installed> {
    // Closed before moving: Windows can't rename open files.
    let (name, files) = {
        let dictionary = Dictionary::open(ifo)?;
        (dictionary.name().to_owned(), dictionary.files().to_vec())
    };
    let dir = dest_dir.join(folder_name(&name));
    if dir.exists() {
        std::fs::remove_dir_all(&dir)?;
    }
    std::fs::create_dir_all(&dir)?;
    for file in &files {
        if let Some(file_name) = file.file_name() {
            std::fs::rename(file, dir.join(file_name))?;
        }
    }
    // Pictures and sounds some dictionaries refer to.
    let res = ifo.parent().map(|p| p.join("res"));
    if let Some(res) = res.filter(|r| r.is_dir()) {
        std::fs::rename(res, dir.join("res"))?;
    }
    let moved = Dictionary::open(dir.join(ifo.file_name().unwrap_or_default()))?;
    Ok(Installed { name: moved.name().to_owned(), word_count: moved.word_count(), dir })
}

/// Removes the staging folder however the install ends.
struct Staging(PathBuf);

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Archive {
    Zip,
    Gzip,
    Bzip2,
    Xz,
    Tar,
}

fn unpack(source: &Path, dest: &Path) -> Result<()> {
    if source.is_dir() {
        return copy_dir(source, dest, 0);
    }
    if source.extension().is_some_and(|e| e.eq_ignore_ascii_case("ifo")) {
        return copy_ifo_siblings(source, dest);
    }
    let mut head = [0u8; 262];
    let mut file = File::open(source)?;
    let n = read_up_to(&mut file, &mut head)?;
    let head = &head[..n];
    let kind = if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") {
        Archive::Zip
    } else if head.starts_with(&[0x1f, 0x8b]) {
        Archive::Gzip
    } else if head.starts_with(b"BZh") {
        Archive::Bzip2
    } else if head.starts_with(&[0xfd, b'7', b'z', b'X', b'Z', 0]) {
        Archive::Xz
    } else if head.len() >= 262 && &head[257..262] == b"ustar" {
        Archive::Tar
    } else {
        return Err(Error::Unsupported(format!("{} is not a zip or tar archive", source.display())));
    };
    let reader = BufReader::new(File::open(source)?);
    match kind {
        Archive::Zip => unzip(source, dest),
        Archive::Gzip => untar(flate2::read::MultiGzDecoder::new(reader), dest),
        Archive::Bzip2 => untar(bzip2::read::MultiBzDecoder::new(reader), dest),
        Archive::Xz => untar(lzma_rust2::XzReader::new(reader, true), dest),
        Archive::Tar => untar(reader, dest),
    }
}

fn read_up_to(file: &mut File, buf: &mut [u8]) -> Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match file.read(&mut buf[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok(n)
}

fn unzip(source: &Path, dest: &Path) -> Result<()> {
    let mut zip = zip::ZipArchive::new(BufReader::new(File::open(source)?)).map_err(zip_error)?;
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).map_err(zip_error)?;
        // Names that would escape the folder ("../x", "/x") are skipped.
        let Some(name) = file.enclosed_name() else {
            continue;
        };
        let path = dest.join(name);
        if file.is_dir() {
            std::fs::create_dir_all(&path)?;
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::io::copy(&mut file, &mut File::create(&path)?)?;
    }
    Ok(())
}

fn zip_error(e: zip::result::ZipError) -> Error {
    match e {
        zip::result::ZipError::Io(e) => Error::Io(e),
        other => Error::Invalid(other.to_string()),
    }
}

fn untar(reader: impl Read, dest: &Path) -> Result<()> {
    let mut archive = tar::Archive::new(reader);
    archive.set_preserve_permissions(false);
    archive.set_overwrite(true);
    // unpack_in refuses paths that would escape `dest`.
    for entry in archive.entries()? {
        let mut entry = entry?;
        if matches!(entry.header().entry_type(), tar::EntryType::Regular | tar::EntryType::Directory) {
            entry.unpack_in(dest)?;
        }
    }
    Ok(())
}

fn copy_dir(from: &Path, to: &Path, depth: usize) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let path = entry?.path();
        let target = to.join(path.file_name().unwrap_or_default());
        if path.is_dir() {
            if depth < MAX_DEPTH {
                copy_dir(&path, &target, depth + 1)?;
            }
        } else if path.is_file() {
            std::fs::copy(&path, &target)?;
        }
    }
    Ok(())
}

/// For an `.ifo` given alone: its dictionary files and `res` folder.
fn copy_ifo_siblings(ifo: &Path, dest: &Path) -> Result<()> {
    let dir = ifo.parent().unwrap_or(Path::new("."));
    let name = ifo.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let stem = name[..name.len().saturating_sub(4)].to_lowercase();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let file = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_lowercase();
        if path.is_file() && file.strip_prefix(&stem).is_some_and(|rest| rest.starts_with('.')) {
            std::fs::copy(&path, dest.join(path.file_name().unwrap_or_default()))?;
        }
    }
    let res = dir.join("res");
    if res.is_dir() {
        copy_dir(&res, &dest.join("res"), 0)?;
    }
    Ok(())
}

fn find_ifos(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        if name.starts_with('.') || name == "__MACOSX" {
            continue;
        }
        if path.is_dir() {
            if depth < MAX_DEPTH {
                find_ifos(&path, depth + 1, out)?;
            }
        } else if name.to_lowercase().ends_with(".ifo") {
            out.push(path);
        }
    }
    Ok(())
}

/// A safe folder name from a dictionary name.
fn folder_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || "-_.".contains(c) { c } else { '_' })
        .take(64)
        .collect();
    let cleaned = cleaned.trim_matches(['_', '.']);
    if cleaned.is_empty() { "dictionary".to_owned() } else { cleaned.to_owned() }
}

/// The dictionaries installed in a folder.
#[derive(Debug, Default)]
pub struct Library {
    dictionaries: Vec<Dictionary>,
}

/// One dictionary's answer to a lookup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LookupResult {
    /// The dictionary's name.
    pub dictionary: String,
    pub entries: Vec<Entry>,
}

impl Library {
    /// Opens every dictionary under `dir` (each usually in its own folder),
    /// sorted by name. Broken ones are skipped with a warning; a missing
    /// folder is an empty library.
    pub fn scan(dir: impl AsRef<Path>) -> Result<Library> {
        let dir = dir.as_ref();
        if !dir.is_dir() {
            return Ok(Library::default());
        }
        let mut ifos = Vec::new();
        find_ifos(dir, 0, &mut ifos)?;
        let mut dictionaries: Vec<Dictionary> = ifos
            .iter()
            .filter_map(|ifo| {
                Dictionary::open(ifo)
                    .map_err(|e| log::warn!("skipping dictionary {}: {e}", ifo.display()))
                    .ok()
            })
            .collect();
        dictionaries.sort_by_key(|d| d.name().to_lowercase());
        Ok(Library { dictionaries })
    }

    pub fn from_dictionaries(dictionaries: Vec<Dictionary>) -> Library {
        Library { dictionaries }
    }

    pub fn dictionaries(&self) -> &[Dictionary] {
        &self.dictionaries
    }

    /// Looks `word` up in every dictionary that has it. With a language
    /// hint ("es", "en-US"), dictionaries whose name or `lang` mentions that
    /// language come first.
    pub fn lookup(&self, word: &str, lang_hint: Option<&str>) -> Vec<LookupResult> {
        let mut order: Vec<&Dictionary> = self.dictionaries.iter().collect();
        if let Some(lang) = lang_hint {
            order.sort_by_key(|d| !d.matches_language(lang));
        }
        order
            .into_iter()
            .filter_map(|d| {
                let entries = d.lookup(word);
                (!entries.is_empty()).then(|| LookupResult { dictionary: d.name().to_owned(), entries })
            })
            .collect()
    }
}

/// Names a language goes by in dictionary names, by ISO 639-1 code.
const LANGUAGE_NAMES: &[(&str, &[&str])] = &[
    ("en", &["eng", "english", "inglés", "ingles", "anglais", "englisch", "inglese", "wordnet", "webster"]),
    (
        "es",
        &["spa", "spanish", "español", "espanol", "castellano", "espagnol", "spanisch", "spagnolo", "rae"],
    ),
    ("fr", &["fra", "fre", "french", "français", "francais", "francés", "frances", "französisch"]),
    ("de", &["deu", "ger", "german", "deutsch", "alemán", "aleman", "allemand", "tedesco"]),
    ("it", &["ita", "italian", "italiano", "italien", "italienisch"]),
    ("pt", &["por", "portuguese", "português", "portugues", "portugais"]),
    ("ca", &["cat", "catalan", "català", "catalán"]),
    ("gl", &["glg", "galician", "galego", "gallego"]),
    ("eu", &["eus", "baq", "basque", "euskara", "euskera", "vasco"]),
    ("nl", &["nld", "dut", "dutch", "nederlands", "neerlandés"]),
    ("ru", &["rus", "russian", "русский", "ruso"]),
    ("pl", &["pol", "polish", "polski", "polaco"]),
    ("ja", &["jpn", "japanese", "日本語", "japonés"]),
    ("zh", &["zho", "chi", "chinese", "中文", "chino"]),
    ("la", &["lat", "latin", "latín"]),
];

impl Dictionary {
    /// Whether the dictionary's `lang`, name or file name mentions a
    /// language, given as a code ("es", "en-US").
    pub fn matches_language(&self, lang: &str) -> bool {
        let code = lang.split(['-', '_']).next().unwrap_or_default().to_lowercase();
        if code.is_empty() {
            return false;
        }
        let names = LANGUAGE_NAMES.iter().find(|(c, _)| *c == code).map_or(&[][..], |(_, n)| *n);
        let file = self.ifo_path().file_stem().and_then(|s| s.to_str()).unwrap_or_default();
        let info = self.info();
        [info.lang.as_deref().unwrap_or_default(), &info.name, file].iter().any(|text| {
            text.to_lowercase()
                .split(|c: char| !c.is_alphanumeric())
                .any(|token| token == code || names.contains(&token))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names() {
        assert_eq!(folder_name("Diccionario Español–Inglés"), "Diccionario_Español_Inglés");
        assert_eq!(folder_name("../../etc"), "etc");
        assert_eq!(folder_name("///"), "dictionary");
    }
}
