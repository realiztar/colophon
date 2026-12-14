//! Audiobooks: one file (M4B, M4A, MP3, Ogg Vorbis or Opus, FLAC, WAV) or a
//! folder of numbered files, which are then its chapters. Their tags, cover,
//! duration and chapters come from the files' headers, without decoding the
//! audio, so a shelf of them opens fast.
//!
//! Chapters: MP4 chapter tracks and Nero `chpl` atoms, ID3v2 `CHAP` frames
//! (ordered by `CTOC`), and Vorbis comments (`CHAPTER001=00:00:00.000`,
//! `CHAPTER001NAME=…`). A file without chapters is one chapter.

pub(crate) mod id3;
pub(crate) mod mp4;
pub(crate) mod xiph;

use std::cmp::Ordering;
use std::fmt;
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// The extensions of the audio files an audiobook may be made of.
pub const EXTENSIONS: &[&str] = &["m4b", "m4a", "mp4", "aac", "mp3", "ogg", "oga", "opus", "flac", "wav"];

/// Image files a folder's cover may be, best first.
const COVER_NAMES: &[&str] = &["cover", "folder", "front", "album", "albumart"];
/// The largest cover image read from a folder.
const MAX_COVER: u64 = 20 << 20;

/// Why an audiobook could not be opened.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("{}: not an audio file Colophon can play", .0.display())]
    Unsupported(PathBuf),
    #[error("{}: no audio files", .0.display())]
    Empty(PathBuf),
}

/// An audiobook: its files, one after another, and its chapters. Times are
/// seconds from the start of the book.
#[derive(Debug, Clone, PartialEq)]
pub struct Audiobook {
    /// The file or folder it was opened from.
    pub path: PathBuf,
    pub title: String,
    /// The artist, else the album artist.
    pub author: Option<String>,
    /// From a narrator tag (`©nrt`, `TXXX:NARRATOR`, `NARRATOR`), else the
    /// performer (Vorbis), else the composer, where audiobook tools often
    /// put it.
    pub narrator: Option<String>,
    pub cover: Option<Cover>,
    pub duration: f64,
    /// Never empty, in order, each ending where the next starts. A title may
    /// be empty: show "Chapter n" for those.
    pub chapters: Vec<Chapter>,
    pub files: Vec<AudioFile>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Chapter {
    pub title: String,
    pub start: f64,
    pub end: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AudioFile {
    pub path: PathBuf,
    /// Where it starts in the book.
    pub start: f64,
    pub duration: f64,
}

/// A cover image as stored in the file.
#[derive(Clone, PartialEq, Eq)]
pub struct Cover {
    /// "image/jpeg", "image/png"..., from the bytes when the file says none.
    pub mime: String,
    pub data: Vec<u8>,
}

impl fmt::Debug for Cover {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Cover({}, {} bytes)", self.mime, self.data.len())
    }
}

/// A place in an audiobook, as a bookmark keeps it: a chapter and the
/// seconds into it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Position {
    pub chapter: usize,
    pub seconds: f64,
}

/// The tags of one file that matter for a book.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tags {
    pub title: Option<String>,
    pub album: Option<String>,
    pub artist: Option<String>,
    pub album_artist: Option<String>,
    pub composer: Option<String>,
    pub narrator: Option<String>,
}

/// A chapter as one file states it: where it starts in the file.
#[derive(Debug, Clone, PartialEq)]
pub struct FileChapter {
    pub title: String,
    pub start: f64,
}

/// What one audio file says about itself.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileInfo {
    pub tags: Tags,
    /// In the file's order; each ends where the next starts.
    pub chapters: Vec<FileChapter>,
    pub cover: Option<Cover>,
    /// Seconds, when the headers tell (else see [`read_file`]).
    pub duration: Option<f64>,
}

/// Whether `path` has the extension of an audio file an audiobook may have.
pub fn is_audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// Opens an audiobook: an audio file, or a folder of them (or of folders of
/// them, such as "CD 1", "CD 2").
pub fn open(path: &Path) -> Result<Audiobook, Error> {
    if path.is_dir() { open_folder(path) } else { open_file(path) }
}

/// Reads one file's tags, chapters, cover and duration. When the headers
/// do not give the duration, the decoder finds it.
pub fn read_file(path: &Path) -> Result<FileInfo, Error> {
    let io_error = |source| Error::Io { path: path.to_path_buf(), source };
    let file = File::open(path).map_err(io_error)?;
    let mut info = match read_info(&mut BufReader::new(file)) {
        Ok(Some(info)) => info,
        Ok(None) => return Err(Error::Unsupported(path.to_path_buf())),
        Err(e) if e.kind() == io::ErrorKind::InvalidData || e.kind() == io::ErrorKind::UnexpectedEof => {
            log::info!("{}: {e}", path.display());
            FileInfo::default()
        }
        Err(e) => return Err(io_error(e)),
    };
    if info.duration.is_none_or(|d| d <= 0.0) {
        info.duration = crate::decode::duration(path);
        if info.duration.is_none() {
            return Err(Error::Unsupported(path.to_path_buf()));
        }
    }
    Ok(info)
}

/// Reads a file by its first bytes; `None` for a kind not known here.
pub(crate) fn read_info<R: Read + Seek>(r: &mut R) -> io::Result<Option<FileInfo>> {
    let len = r.seek(SeekFrom::End(0))?;
    r.seek(SeekFrom::Start(0))?;
    let mut head = [0u8; 12];
    let n = read_up_to(r, &mut head)?;
    let head = &head[..n];
    if head.starts_with(b"OggS") {
        return xiph::read_ogg(r).map(Some);
    }
    if head.starts_with(b"fLaC") {
        return xiph::read_flac(r, 0).map(Some);
    }
    if head.get(4..8) == Some(b"ftyp") {
        return mp4::read(r).map(Some);
    }
    if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WAVE") {
        return Ok(Some(FileInfo { duration: wav_duration(r)?, ..FileInfo::default() }));
    }
    // MPEG audio, perhaps after an ID3v2 tag.
    let mut info = FileInfo::default();
    let mut audio_start = 0;
    if let Some(size) = id3::tag_size(head) {
        let mut tag = vec![0; size.min(len as usize)];
        r.seek(SeekFrom::Start(0))?;
        r.read_exact(&mut tag)?;
        if let Some(id3) = id3::parse(&tag) {
            info.tags = id3.tags;
            info.chapters = id3.chapters;
            info.cover = id3.cover;
        }
        audio_start = size as u64;
        // FLAC with an ID3v2 tag before it.
        let mut marker = [0u8; 4];
        r.seek(SeekFrom::Start(audio_start))?;
        if read_up_to(r, &mut marker)? == 4 && &marker == b"fLaC" {
            let mut flac = xiph::read_flac(r, audio_start)?;
            if flac.tags == Tags::default() {
                flac.tags = info.tags;
            }
            flac.cover = flac.cover.or(info.cover);
            return Ok(Some(flac));
        }
    }
    let mut audio_len = len.saturating_sub(audio_start);
    if len >= 128 {
        let mut v1 = [0u8; 128];
        r.seek(SeekFrom::Start(len - 128))?;
        r.read_exact(&mut v1)?;
        if let Some(tags) = id3::v1(&v1) {
            audio_len = audio_len.saturating_sub(128);
            if audio_start == 0 {
                info.tags = tags;
            }
        }
    }
    let mut first = vec![0u8; 64 << 10];
    r.seek(SeekFrom::Start(audio_start))?;
    let n = read_up_to(r, &mut first)?;
    match id3::mp3_duration(&first[..n], audio_len) {
        Some(duration) => {
            info.duration = Some(duration);
            Ok(Some(info))
        }
        // Tags but no MPEG frames found: perhaps ADTS AAC, for the decoder.
        None if audio_start > 0 => Ok(Some(info)),
        None => Ok(None),
    }
}

/// A WAV file's duration, from its `fmt ` and `data` chunks.
fn wav_duration<R: Read + Seek>(r: &mut R) -> io::Result<Option<f64>> {
    r.seek(SeekFrom::Start(12))?;
    let mut byte_rate = 0u32;
    loop {
        let mut header = [0u8; 8];
        if read_up_to(r, &mut header)? < 8 {
            return Ok(None);
        }
        let size = u32::from_le_bytes(header[4..8].try_into().unwrap_or_default());
        match &header[..4] {
            b"fmt " => {
                let mut fmt = vec![0u8; size as usize];
                r.read_exact(&mut fmt)?;
                byte_rate =
                    fmt.get(8..12).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap_or_default()));
                if size % 2 == 1 {
                    r.seek(SeekFrom::Current(1))?;
                }
            }
            b"data" if byte_rate > 0 => return Ok(Some(f64::from(size) / f64::from(byte_rate))),
            _ => {
                r.seek(SeekFrom::Current(i64::from(size) + i64::from(size % 2)))?;
            }
        }
    }
}

fn read_up_to<R: Read>(r: &mut R, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

/// A cover whose MIME type is checked against the bytes.
pub(crate) fn cover(mime: &str, data: Vec<u8>) -> Cover {
    let sniffed = match data.as_slice() {
        [0xff, 0xd8, ..] => Some("image/jpeg"),
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [b'G', b'I', b'F', ..] => Some("image/gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        [b'B', b'M', ..] => Some("image/bmp"),
        _ => None,
    };
    let mime = mime.trim().to_ascii_lowercase();
    let mime = match (sniffed, mime.as_str()) {
        (Some(sniffed), _) => sniffed.to_string(),
        (None, "image/jpg") => "image/jpeg".to_string(),
        (None, m) if m.starts_with("image/") => m.to_string(),
        (None, _) => "application/octet-stream".to_string(),
    };
    Cover { mime, data }
}

fn file_stem(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().trim().to_string()).unwrap_or_default()
}

fn open_file(path: &Path) -> Result<Audiobook, Error> {
    let info = read_file(path)?;
    let duration = info.duration.unwrap_or(0.0);
    let title = info.tags.title.clone().or(info.tags.album.clone()).unwrap_or_else(|| file_stem(path));
    let chapters = book_chapters(&info.chapters, 0.0, duration, &title);
    let Tags { artist, album_artist, composer, narrator, .. } = info.tags;
    Ok(Audiobook {
        path: path.to_path_buf(),
        title,
        author: artist.or(album_artist),
        narrator: narrator.or(composer),
        cover: info.cover,
        duration,
        chapters,
        files: vec![AudioFile { path: path.to_path_buf(), start: 0.0, duration }],
    })
}

/// A file's chapters in book time; one named `fallback` when it has none.
fn book_chapters(chapters: &[FileChapter], start: f64, duration: f64, fallback: &str) -> Vec<Chapter> {
    let mut list: Vec<FileChapter> = chapters
        .iter()
        .filter(|c| c.start >= 0.0 && (duration <= 0.0 || c.start < duration))
        .cloned()
        .collect();
    list.sort_by(|a, b| a.start.total_cmp(&b.start));
    list.dedup_by(|b, a| (b.start - a.start).abs() < 1e-6);
    match list.first_mut() {
        None => list.push(FileChapter { title: fallback.to_string(), start: 0.0 }),
        // A moment before the first chapter belongs to it.
        Some(first) if first.start < 1.0 => first.start = 0.0,
        Some(_) => list.insert(0, FileChapter { title: fallback.to_string(), start: 0.0 }),
    }
    let ends: Vec<f64> = list
        .iter()
        .skip(1)
        .map(|c| c.start)
        .chain([duration.max(list.last().map_or(0.0, |c| c.start))])
        .collect();
    list.into_iter()
        .zip(ends)
        .map(|(c, end)| Chapter { title: c.title, start: start + c.start, end: start + end })
        .collect()
}

/// The audio files of a folder in natural order ("2" before "10"); those of
/// its subfolders (discs) when it has none of its own.
fn folder_files(dir: &Path) -> Result<Vec<PathBuf>, Error> {
    let io_error = |source| Error::Io { path: dir.to_path_buf(), source };
    let mut files = Vec::new();
    let mut subfolders = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(io_error)? {
        let path = entry.map_err(io_error)?.path();
        if path.is_dir() {
            subfolders.push(path);
        } else if is_audio_file(&path) {
            files.push(path);
        }
    }
    if files.is_empty() {
        subfolders.sort_by(|a, b| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
        for sub in subfolders {
            let Ok(entries) = std::fs::read_dir(&sub) else { continue };
            let mut inner: Vec<PathBuf> = entries
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.is_file() && is_audio_file(p))
                .collect();
            inner.sort_by(|a, b| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
            files.extend(inner);
        }
    } else {
        files.sort_by(|a, b| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
    }
    Ok(files)
}

fn open_folder(dir: &Path) -> Result<Audiobook, Error> {
    let paths = folder_files(dir)?;
    let mut infos = Vec::new();
    for path in paths {
        match read_file(&path) {
            Ok(info) => infos.push((path, info)),
            Err(e) => log::warn!("{e}"),
        }
    }
    if infos.is_empty() {
        return Err(Error::Empty(dir.to_path_buf()));
    }
    // Titles name the files only when they differ from file to file.
    let mut titles: Vec<&str> = infos.iter().filter_map(|(_, i)| i.tags.title.as_deref()).collect();
    titles.sort_unstable();
    titles.dedup();
    let distinct_titles = titles.len() == infos.len();
    let mut files = Vec::new();
    let mut chapters = Vec::new();
    let mut start = 0.0;
    for (path, info) in &infos {
        let duration = info.duration.unwrap_or(0.0);
        let name = match (&info.tags.title, distinct_titles) {
            (Some(title), true) => title.clone(),
            _ => file_stem(path),
        };
        chapters.extend(book_chapters(&info.chapters, start, duration, &name));
        files.push(AudioFile { path: path.clone(), start, duration });
        start += duration;
    }
    let first = |f: fn(&Tags) -> &Option<String>| infos.iter().find_map(|(_, i)| f(&i.tags).clone());
    let folder_name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(Audiobook {
        path: dir.to_path_buf(),
        title: first(|t| &t.album).unwrap_or(folder_name),
        author: first(|t| &t.artist).or_else(|| first(|t| &t.album_artist)),
        narrator: first(|t| &t.narrator).or_else(|| first(|t| &t.composer)),
        cover: infos.iter().find_map(|(_, i)| i.cover.clone()).or_else(|| folder_cover(dir)),
        duration: start,
        chapters,
        files,
    })
}

/// An image in the folder: "cover.jpg" and the like, else the first one.
fn folder_cover(dir: &Path) -> Option<Cover> {
    let mut images: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| ["jpg", "jpeg", "png", "webp"].iter().any(|x| x.eq_ignore_ascii_case(e)))
        })
        .collect();
    images.sort_by_key(|p| {
        let stem = file_stem(p).to_lowercase();
        (COVER_NAMES.iter().position(|n| *n == stem).unwrap_or(COVER_NAMES.len()), p.clone())
    });
    images.into_iter().find_map(|path| {
        let len = std::fs::metadata(&path).ok()?.len();
        if len > MAX_COVER {
            return None;
        }
        Some(cover("", std::fs::read(&path).ok()?))
    })
}

/// Compares names with their numbers as numbers ("Track 2" before
/// "Track 10"), ignoring case.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let number = |it: &mut std::iter::Peekable<std::str::Chars<'_>>| {
                    let mut digits = String::new();
                    while let Some(c) = it.next_if(char::is_ascii_digit) {
                        digits.push(c);
                    }
                    digits.trim_start_matches('0').to_string()
                };
                let (m, n) = (number(&mut x), number(&mut y));
                let order = m.len().cmp(&n.len()).then_with(|| m.cmp(&n));
                if order != Ordering::Equal {
                    return order;
                }
            }
            (Some(c), Some(d)) => {
                let order = c.to_lowercase().cmp(d.to_lowercase());
                if order != Ordering::Equal {
                    return order;
                }
                x.next();
                y.next();
            }
        }
    }
}

impl Audiobook {
    /// The chapter playing at `seconds`.
    pub fn chapter_at(&self, seconds: f64) -> usize {
        self.chapters.partition_point(|c| c.start <= seconds).saturating_sub(1)
    }

    /// The position at `seconds` from the start of the book.
    pub fn position_at(&self, seconds: f64) -> Position {
        let chapter = self.chapter_at(seconds);
        let start = self.chapters.get(chapter).map_or(0.0, |c| c.start);
        Position { chapter, seconds: (seconds - start).max(0.0) }
    }

    /// Seconds from the start of the book of `position`, within the book.
    pub fn seconds_at(&self, position: Position) -> f64 {
        let start = match self.chapters.get(position.chapter) {
            Some(chapter) => chapter.start,
            None => return self.duration,
        };
        (start + position.seconds.max(0.0)).clamp(0.0, self.duration.max(0.0))
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::id3::tests::{chap, mpeg_frame, tag, text_frame};
    use super::*;

    #[test]
    fn natural_order() {
        let mut names = vec!["Track 10.mp3", "track 2.mp3", "Track 1.mp3", "Track 02b.mp3", "Intro.mp3"];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(names, ["Intro.mp3", "Track 1.mp3", "track 2.mp3", "Track 02b.mp3", "Track 10.mp3"]);
        assert_eq!(natural_cmp("01", "1"), Ordering::Less);
    }

    #[test]
    fn covers_are_sniffed() {
        assert_eq!(cover("", vec![0xff, 0xd8, 0xff]).mime, "image/jpeg");
        assert_eq!(cover("image/jpg", vec![1, 2]).mime, "image/jpeg");
        assert_eq!(cover("image/jpeg", b"\x89PNG".to_vec()).mime, "image/png");
        assert_eq!(cover("text/plain", vec![1]).mime, "application/octet-stream");
    }

    #[test]
    fn chapters_fill_the_file() {
        let list = [
            FileChapter { title: "B".into(), start: 30.0 },
            FileChapter { title: "A".into(), start: 0.4 },
            FileChapter { title: "Past the end".into(), start: 500.0 },
        ];
        let chapters = book_chapters(&list, 100.0, 60.0, "File");
        let got: Vec<_> = chapters.iter().map(|c| (c.title.as_str(), c.start, c.end)).collect();
        assert_eq!(got, [("A", 100.0, 130.0), ("B", 130.0, 160.0)]);
        let late = book_chapters(&[FileChapter { title: "One".into(), start: 10.0 }], 0.0, 20.0, "Intro");
        assert_eq!(late.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), ["Intro", "One"]);
        let none = book_chapters(&[], 5.0, 20.0, "Whole");
        assert_eq!(none, [Chapter { title: "Whole".into(), start: 5.0, end: 25.0 }]);
    }

    /// An MP3 with an ID3v2 tag and `frames` frames (by its Xing header).
    fn mp3(tag_frames: &[Vec<u8>], frames: u32) -> Vec<u8> {
        [tag(3, tag_frames), mpeg_frame(Some(frames)), mpeg_frame(None), mpeg_frame(None)].concat()
    }

    #[test]
    fn reads_an_mp3_with_chapters() {
        let file = mp3(
            &[
                text_frame(b"TIT2", 3, "Misericordia".as_bytes()),
                text_frame(b"TPE1", 3, "Galdós".as_bytes()),
                text_frame(b"TCOM", 3, "Lector".as_bytes()),
                chap("ch0", 0, 30_000, "Uno", 3),
                chap("ch1", 30_000, 60_000, "Dos", 3),
            ],
            1000,
        );
        let info = read_info(&mut Cursor::new(file)).unwrap().unwrap();
        let seconds = 1000.0 * 1152.0 / 44100.0;
        assert!((info.duration.unwrap() - seconds).abs() < 1e-9);
        assert_eq!(info.chapters.len(), 2);
        assert_eq!(info.tags.title.as_deref(), Some("Misericordia"));
    }

    #[test]
    fn unknown_files_are_refused() {
        assert_eq!(read_info(&mut Cursor::new(b"%PDF-1.7 not audio at all".to_vec())).unwrap(), None);
    }

    #[test]
    fn opens_a_folder_of_numbered_files() {
        let dir = tempfile::tempdir().unwrap();
        // Written out of order; named so that plain sorting would misplace 10.
        for (n, frames) in [(10u32, 200u32), (1, 100), (2, 150)] {
            let title = format!("Capítulo {n}");
            let file = mp3(
                &[
                    text_frame(b"TIT2", 3, title.as_bytes()),
                    text_frame(b"TALB", 3, "Doña Perfecta".as_bytes()),
                    text_frame(b"TPE1", 3, "Benito Pérez Galdós".as_bytes()),
                ],
                frames,
            );
            std::fs::write(dir.path().join(format!("{n} - parte.mp3")), file).unwrap();
        }
        std::fs::write(dir.path().join("cover.jpg"), b"\xff\xd8\xff cover").unwrap();
        std::fs::write(dir.path().join("notes.txt"), b"not audio").unwrap();
        let book = open(dir.path()).unwrap();
        assert_eq!(book.title, "Doña Perfecta");
        assert_eq!(book.author.as_deref(), Some("Benito Pérez Galdós"));
        assert_eq!(book.cover.as_ref().map(|c| c.mime.as_str()), Some("image/jpeg"));
        let frame = 1152.0 / 44100.0;
        let titles: Vec<_> = book.chapters.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, ["Capítulo 1", "Capítulo 2", "Capítulo 10"]);
        assert!((book.chapters[1].start - 100.0 * frame).abs() < 1e-9);
        assert!((book.chapters[2].start - 250.0 * frame).abs() < 1e-9);
        assert!((book.duration - 450.0 * frame).abs() < 1e-9);
        assert_eq!(book.files.len(), 3);
        assert!(book.files[2].path.ends_with("10 - parte.mp3"));

        // Positions go both ways.
        let at = book.chapters[2].start + 1.5;
        let position = book.position_at(at);
        assert_eq!(position.chapter, 2);
        assert!((position.seconds - 1.5).abs() < 1e-9);
        assert!((book.seconds_at(position) - at).abs() < 1e-9);
        assert_eq!(book.seconds_at(Position { chapter: 99, seconds: 0.0 }), book.duration);
    }

    #[test]
    fn opens_a_single_m4b() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.m4b");
        std::fs::write(&path, mp4::tests::m4b_with_chpl(&[(0.0, "Uno"), (100.0, "Dos")], 250)).unwrap();
        let book = open(&path).unwrap();
        assert_eq!(book.title, "La Regenta");
        assert_eq!(book.narrator.as_deref(), Some("Ana Lectora"));
        assert_eq!(book.duration, 250.0);
        assert_eq!(book.chapters[1], Chapter { title: "Dos".into(), start: 100.0, end: 250.0 });
        assert_eq!(book.chapter_at(99.9), 0);
        assert_eq!(book.chapter_at(100.0), 1);
    }

    #[test]
    fn opens_a_disc_folder_and_an_ogg() {
        let dir = tempfile::tempdir().unwrap();
        let disc = dir.path().join("CD 1");
        std::fs::create_dir(&disc).unwrap();
        std::fs::write(disc.join("a.opus"), xiph::tests::ogg_opus(&[("ALBUM", "Libro")], 60)).unwrap();
        let book = open(dir.path()).unwrap();
        assert_eq!(book.title, "Libro");
        assert_eq!(book.duration, 60.0);
        assert_eq!(book.chapters.len(), 1);
        assert_eq!(book.chapters[0].title, "a");
    }

    #[test]
    fn reads_wav_durations() {
        let mut wav = b"RIFF\0\0\0\0WAVE".to_vec();
        let mut fmt = vec![1, 0, 1, 0];
        fmt.extend_from_slice(&8000u32.to_le_bytes());
        fmt.extend_from_slice(&16000u32.to_le_bytes());
        fmt.extend_from_slice(&[2, 0, 16, 0]);
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&(fmt.len() as u32).to_le_bytes());
        wav.extend(fmt);
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&32000u32.to_le_bytes());
        let info = read_info(&mut Cursor::new(wav)).unwrap().unwrap();
        assert_eq!(info.duration, Some(2.0));
    }
}
