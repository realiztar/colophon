//! MP4 (M4B, M4A): the duration (`mvhd`), iTunes tags (`ilst`) with the
//! cover, and chapters from a QuickTime chapter track (what Apple's apps
//! write) or else from a Nero `chpl` atom.

use std::io::{self, Read, Seek, SeekFrom};

use super::id3::utf16;
use super::{Cover, FileChapter, FileInfo, Tags, cover};

/// The largest `moov` atom read: its sample tables grow with the length,
/// to a few megabytes for a book of tens of hours.
const MAX_MOOV: u64 = 256 << 20;
/// The largest chapter title sample read.
const MAX_TITLE: u32 = 4096;

/// An atom's type and content.
struct Atom<'a> {
    kind: [u8; 4],
    data: &'a [u8],
}

/// The atoms one after another in `data`.
fn atoms(mut data: &[u8]) -> impl Iterator<Item = Atom<'_>> {
    std::iter::from_fn(move || {
        if data.len() < 8 {
            return None;
        }
        let size = u32::from_be_bytes(data[..4].try_into().ok()?) as u64;
        let kind: [u8; 4] = data[4..8].try_into().ok()?;
        let (header, size) = match size {
            0 => (8, data.len() as u64),
            1 => (16, u64::from_be_bytes(data.get(8..16)?.try_into().ok()?)),
            n => (8, n),
        };
        if size < header || size > data.len() as u64 {
            return None;
        }
        let atom = Atom { kind, data: &data[header as usize..size as usize] };
        data = &data[size as usize..];
        Some(atom)
    })
}

fn child<'a>(data: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    atoms(data).find(|a| &a.kind == kind).map(|a| a.data)
}

fn path<'a>(data: &'a [u8], kinds: &[&[u8; 4]]) -> Option<&'a [u8]> {
    kinds.iter().try_fold(data, |data, kind| child(data, kind))
}

/// A `meta` atom's children: after its version and flags in MP4, at once
/// in QuickTime files.
fn meta_children(meta: &[u8]) -> &[u8] {
    if meta.get(4..8) == Some(b"hdlr") { meta } else { meta.get(4..).unwrap_or_default() }
}

fn be32(b: &[u8]) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(..4)?.try_into().ok()?))
}

fn be64(b: &[u8]) -> Option<u64> {
    Some(u64::from_be_bytes(b.get(..8)?.try_into().ok()?))
}

/// Reads an MP4 file's information.
pub(crate) fn read<R: Read + Seek>(r: &mut R) -> io::Result<FileInfo> {
    let len = r.seek(SeekFrom::End(0))?;
    let moov = find_top_level(r, len, b"moov")?
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no moov atom"))?;
    let mut info = FileInfo { duration: duration(&moov), ..FileInfo::default() };
    if let Some(ilst) = ilst(&moov) {
        read_ilst(ilst, &mut info.tags, &mut info.cover);
    }
    info.chapters = match chapter_track(r, &moov)? {
        Some(chapters) if !chapters.is_empty() => chapters,
        _ => path(&moov, &[b"udta", b"chpl"]).and_then(chpl).unwrap_or_default(),
    };
    Ok(info)
}

/// The content of the first top-level atom of `kind`.
fn find_top_level<R: Read + Seek>(r: &mut R, len: u64, kind: &[u8; 4]) -> io::Result<Option<Vec<u8>>> {
    let mut pos = 0;
    while pos + 8 <= len {
        r.seek(SeekFrom::Start(pos))?;
        let mut header = [0u8; 16];
        r.read_exact(&mut header[..8])?;
        let size = u64::from(u32::from_be_bytes([header[0], header[1], header[2], header[3]]));
        let (header_len, size) = match size {
            0 => (8, len - pos),
            1 => {
                r.read_exact(&mut header[8..])?;
                (16, u64::from_be_bytes(header[8..16].try_into().unwrap_or_default()))
            }
            n => (8, n),
        };
        if size < header_len {
            return Ok(None);
        }
        if &header[4..8] == kind {
            let content = (size - header_len).min(len - pos - header_len);
            if content > MAX_MOOV {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "moov atom too large"));
            }
            let mut data = vec![0; content as usize];
            r.read_exact(&mut data)?;
            return Ok(Some(data));
        }
        pos += size;
    }
    Ok(None)
}

/// Seconds, from the movie header.
fn duration(moov: &[u8]) -> Option<f64> {
    let mvhd = child(moov, b"mvhd")?;
    let (timescale, duration) = if mvhd.first() == Some(&1) {
        (be32(mvhd.get(20..)?)?, be64(mvhd.get(24..)?)?)
    } else {
        (be32(mvhd.get(12..)?)?, u64::from(be32(mvhd.get(16..)?)?))
    };
    (timescale > 0 && duration > 0 && duration != u64::from(u32::MAX))
        .then(|| duration as f64 / f64::from(timescale))
}

fn ilst(moov: &[u8]) -> Option<&[u8]> {
    let meta = path(moov, &[b"udta", b"meta"]).or_else(|| child(moov, b"meta"))?;
    child(meta_children(meta), b"ilst")
}

fn read_ilst(ilst: &[u8], tags: &mut Tags, cover_out: &mut Option<Cover>) {
    for item in atoms(ilst) {
        if &item.kind == b"----" {
            let name = child(item.data, b"name").and_then(|n| n.get(4..)).map(String::from_utf8_lossy);
            let is_narrator = name.is_some_and(|n| {
                let n = n.to_ascii_lowercase().replace([' ', '_', '-'], "");
                n == "narrator" || n == "narratedby"
            });
            if is_narrator && let Some(value) = data_text(item.data) {
                tags.narrator = Some(value);
            }
            continue;
        }
        if &item.kind == b"covr" {
            if cover_out.is_none() {
                *cover_out = atoms(item.data).filter(|a| &a.kind == b"data").find_map(|data| {
                    let kind = be32(data.data)?;
                    let image = data.data.get(8..)?;
                    let mime = match kind {
                        13 => "image/jpeg",
                        14 => "image/png",
                        27 => "image/bmp",
                        _ => "",
                    };
                    (!image.is_empty()).then(|| cover(mime, image.to_vec()))
                });
            }
            continue;
        }
        let slot = match &item.kind {
            b"\xa9nam" => &mut tags.title,
            b"\xa9alb" => &mut tags.album,
            b"\xa9ART" => &mut tags.artist,
            b"aART" => &mut tags.album_artist,
            b"\xa9wrt" => &mut tags.composer,
            b"\xa9nrt" => &mut tags.narrator,
            _ => continue,
        };
        if let Some(value) = data_text(item.data) {
            *slot = Some(value);
        }
    }
}

/// The text of an item's first `data` atom.
fn data_text(item: &[u8]) -> Option<String> {
    let data = child(item, b"data")?;
    let kind = be32(data)?;
    let bytes = data.get(8..)?;
    let text = match kind {
        2 => utf16(bytes, true),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    };
    let text = text.trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string();
    (!text.is_empty()).then_some(text)
}

/// Nero chapters: version, flags, (a reserved word in version 1), a count,
/// then each start in 100 ns units and a title of up to 255 bytes.
fn chpl(data: &[u8]) -> Option<Vec<FileChapter>> {
    let version = *data.first()?;
    let mut rest = data.get(if version >= 1 { 8 } else { 4 }..)?;
    let count = *rest.first()?;
    rest = &rest[1..];
    let mut chapters = Vec::new();
    for _ in 0..count {
        let start = be64(rest)?;
        let len = usize::from(*rest.get(8)?);
        let title = rest.get(9..9 + len)?;
        chapters.push(FileChapter {
            title: String::from_utf8_lossy(title).trim().to_string(),
            start: start as f64 / 10_000_000.0,
        });
        rest = &rest[9 + len..];
    }
    Some(chapters)
}

/// A track's id, handler and sample tables.
struct Track<'a> {
    id: u32,
    handler: [u8; 4],
    timescale: u32,
    chapter_refs: Vec<u32>,
    stbl: Option<&'a [u8]>,
}

fn track(trak: &[u8]) -> Option<Track<'_>> {
    let tkhd = child(trak, b"tkhd")?;
    let id = be32(tkhd.get(if tkhd.first() == Some(&1) { 20 } else { 12 }..)?)?;
    let mdia = child(trak, b"mdia")?;
    let handler = child(mdia, b"hdlr").and_then(|h| h.get(8..12)?.try_into().ok()).unwrap_or_default();
    let mdhd = child(mdia, b"mdhd")?;
    let timescale = be32(mdhd.get(if mdhd.first() == Some(&1) { 20 } else { 12 }..)?)?;
    let chapter_refs = path(trak, &[b"tref", b"chap"])
        .map(|refs| refs.as_chunks::<4>().0.iter().map(|&c| u32::from_be_bytes(c)).collect())
        .unwrap_or_default();
    Some(Track { id, handler, timescale, chapter_refs, stbl: path(mdia, &[b"minf", b"stbl"]) })
}

/// Chapters from the text track the sound track names in `tref/chap`.
fn chapter_track<R: Read + Seek>(r: &mut R, moov: &[u8]) -> io::Result<Option<Vec<FileChapter>>> {
    let tracks: Vec<Track> =
        atoms(moov).filter(|a| &a.kind == b"trak").filter_map(|a| track(a.data)).collect();
    let Some(refs) = tracks.iter().find(|t| &t.handler == b"soun" && !t.chapter_refs.is_empty()) else {
        return Ok(None);
    };
    let Some(text) = tracks.iter().find(|t| refs.chapter_refs.contains(&t.id) && t.id != refs.id) else {
        return Ok(None);
    };
    let (Some(stbl), true) = (text.stbl, text.timescale > 0) else { return Ok(None) };
    let Some(samples) = samples(stbl) else { return Ok(None) };
    let mut chapters = Vec::with_capacity(samples.len());
    for (offset, size, start) in samples {
        r.seek(SeekFrom::Start(offset))?;
        let mut bytes = vec![0; size.min(MAX_TITLE) as usize];
        r.read_exact(&mut bytes)?;
        chapters.push(FileChapter {
            title: sample_text(&bytes),
            start: start as f64 / f64::from(text.timescale),
        });
    }
    Ok(Some(chapters))
}

/// A text sample: a 16-bit length, then UTF-8 or UTF-16 with a byte-order
/// mark (and possibly style atoms after it).
fn sample_text(bytes: &[u8]) -> String {
    let len = bytes.get(..2).map_or(0, |b| usize::from(u16::from_be_bytes([b[0], b[1]])));
    let text = bytes.get(2..2 + len).or_else(|| bytes.get(2..)).unwrap_or_default();
    let text = if text.starts_with(&[0xfe, 0xff]) || text.starts_with(&[0xff, 0xfe]) {
        utf16(text, true)
    } else {
        String::from_utf8_lossy(text).into_owned()
    };
    text.trim().to_string()
}

/// Each sample's file offset, size and start time, from `stts`, `stsz`,
/// `stsc` and `stco` (or `co64`).
fn samples(stbl: &[u8]) -> Option<Vec<(u64, u32, u64)>> {
    let stsz = child(stbl, b"stsz")?;
    let uniform = be32(stsz.get(4..)?)?;
    let count = be32(stsz.get(8..)?)? as usize;
    let sizes: Vec<u32> = if uniform != 0 {
        vec![uniform; count.min(1 << 20)]
    } else {
        stsz.get(12..)?.as_chunks::<4>().0.iter().take(count).map(|&c| u32::from_be_bytes(c)).collect()
    };
    let offsets: Vec<u64> = if let Some(stco) = child(stbl, b"stco") {
        let n = be32(stco.get(4..)?)? as usize;
        stco.get(8..)?.as_chunks::<4>().0.iter().take(n).map(|&c| u64::from(u32::from_be_bytes(c))).collect()
    } else {
        let co64 = child(stbl, b"co64")?;
        let n = be32(co64.get(4..)?)? as usize;
        co64.get(8..)?.as_chunks::<8>().0.iter().take(n).map(|&c| u64::from_be_bytes(c)).collect()
    };
    let stsc = child(stbl, b"stsc")?;
    let n = be32(stsc.get(4..)?)? as usize;
    let runs: Vec<(u32, u32)> = stsc
        .get(8..)?
        .as_chunks::<12>()
        .0
        .iter()
        .take(n)
        .filter_map(|e| Some((be32(e)?, be32(&e[4..])?)))
        .collect();
    let stts = child(stbl, b"stts")?;
    let n = be32(stts.get(4..)?)? as usize;
    let mut starts = Vec::with_capacity(sizes.len());
    let mut time = 0u64;
    for entry in stts.get(8..)?.as_chunks::<8>().0.iter().take(n) {
        let (count, delta) = (be32(entry)?, be32(&entry[4..])?);
        for _ in 0..count {
            if starts.len() == sizes.len() {
                break;
            }
            starts.push(time);
            time += u64::from(delta);
        }
    }
    let mut out = Vec::with_capacity(sizes.len());
    let mut sample = 0;
    for (chunk, &chunk_offset) in offsets.iter().enumerate() {
        let chunk_number = chunk as u32 + 1;
        let per_chunk = runs.iter().rev().find(|(first, _)| *first <= chunk_number).map_or(0, |r| r.1);
        let mut offset = chunk_offset;
        for _ in 0..per_chunk {
            let (Some(&size), Some(&start)) = (sizes.get(sample), starts.get(sample)) else {
                return Some(out);
            };
            out.push((offset, size, start));
            offset += u64::from(size);
            sample += 1;
        }
    }
    Some(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Cursor;

    use super::*;

    pub(crate) fn atom(kind: &[u8; 4], content: &[u8]) -> Vec<u8> {
        let mut out = ((content.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(content);
        out
    }

    fn full(version_flags: u32, content: &[u8]) -> Vec<u8> {
        [version_flags.to_be_bytes().as_slice(), content].concat()
    }

    fn mvhd(timescale: u32, duration: u32) -> Vec<u8> {
        let mut content = vec![0u8; 100];
        content[12..16].copy_from_slice(&timescale.to_be_bytes());
        content[16..20].copy_from_slice(&duration.to_be_bytes());
        atom(b"mvhd", &content)
    }

    fn text_item(kind: &[u8; 4], text: &str) -> Vec<u8> {
        let data = [1u32.to_be_bytes().as_slice(), &[0; 4], text.as_bytes()].concat();
        atom(kind, &atom(b"data", &data))
    }

    pub(crate) fn chpl_atom(chapters: &[(f64, &str)]) -> Vec<u8> {
        // As FFmpeg writes it: version 1, a reserved word, an 8-bit count.
        let mut content = vec![1, 0, 0, 0, 0, 0, 0, 0, chapters.len() as u8];
        for (start, title) in chapters {
            content.extend_from_slice(&((start * 10_000_000.0) as u64).to_be_bytes());
            content.push(title.len() as u8);
            content.extend_from_slice(title.as_bytes());
        }
        atom(b"chpl", &content)
    }

    fn ilst(items: &[Vec<u8>]) -> Vec<u8> {
        let hdlr = atom(b"hdlr", &[0u8; 25]);
        let meta = full(0, &[hdlr, atom(b"ilst", &items.concat())].concat());
        atom(b"meta", &meta)
    }

    /// A minimal M4B: `ftyp`, `moov` (header, tags, Nero chapters) and an
    /// empty `mdat`.
    pub(crate) fn m4b_with_chpl(chapters: &[(f64, &str)], seconds: u32) -> Vec<u8> {
        let mut cover = [14u32.to_be_bytes().as_slice(), &[0; 4]].concat();
        cover.extend_from_slice(b"\x89PNG cover");
        let tags = ilst(&[
            text_item(b"\xa9nam", "La Regenta"),
            text_item(b"\xa9ART", "Leopoldo Alas"),
            text_item(b"\xa9nrt", "Ana Lectora"),
            atom(b"covr", &atom(b"data", &cover)),
        ]);
        let udta = atom(b"udta", &[chpl_atom(chapters), tags].concat());
        let moov = atom(b"moov", &[mvhd(1000, seconds * 1000), udta].concat());
        [atom(b"ftyp", b"M4B \0\0\0\0M4B mp42isom"), moov, atom(b"mdat", &[0; 32])].concat()
    }

    #[test]
    fn reads_tags_and_nero_chapters() {
        let file = m4b_with_chpl(&[(0.0, "Uno"), (95.25, "Dos"), (300.0, "Tres")], 600);
        let info = read(&mut Cursor::new(file)).unwrap();
        assert_eq!(info.duration, Some(600.0));
        assert_eq!(info.tags.title.as_deref(), Some("La Regenta"));
        assert_eq!(info.tags.artist.as_deref(), Some("Leopoldo Alas"));
        assert_eq!(info.tags.narrator.as_deref(), Some("Ana Lectora"));
        let cover = info.cover.unwrap();
        assert_eq!((cover.mime.as_str(), cover.data.as_slice()), ("image/png", b"\x89PNG cover".as_slice()));
        let chapters: Vec<_> = info.chapters.iter().map(|c| (c.title.as_str(), c.start)).collect();
        assert_eq!(chapters, [("Uno", 0.0), ("Dos", 95.25), ("Tres", 300.0)]);
    }

    fn table(kind: &[u8; 4], entries: &[&[u32]]) -> Vec<u8> {
        let mut content = vec![0, 0, 0, 0];
        content.extend_from_slice(&(entries.len() as u32).to_be_bytes());
        for entry in entries {
            for n in *entry {
                content.extend_from_slice(&n.to_be_bytes());
            }
        }
        atom(kind, &content)
    }

    fn trak(id: u32, handler: &[u8; 4], timescale: u32, chap: Option<u32>, stbl: Vec<u8>) -> Vec<u8> {
        let mut tkhd = vec![0u8; 84];
        tkhd[12..16].copy_from_slice(&id.to_be_bytes());
        let mut hdlr = vec![0u8; 25];
        hdlr[8..12].copy_from_slice(handler);
        let mut mdhd = vec![0u8; 24];
        mdhd[12..16].copy_from_slice(&timescale.to_be_bytes());
        let mdia = atom(
            b"mdia",
            &[atom(b"mdhd", &mdhd), atom(b"hdlr", &hdlr), atom(b"minf", &atom(b"stbl", &stbl))].concat(),
        );
        let tref = chap.map(|c| atom(b"tref", &atom(b"chap", &c.to_be_bytes()))).unwrap_or_default();
        atom(b"trak", &[atom(b"tkhd", &tkhd), tref, mdia].concat())
    }

    /// An M4B with a QuickTime chapter track: the titles are samples in
    /// `mdat`, two in the first chunk and one in a second.
    fn m4b_with_chapter_track(titles: &[(&str, u32)], timescale: u32, utf16_title: bool) -> Vec<u8> {
        let samples: Vec<Vec<u8>> = titles
            .iter()
            .enumerate()
            .map(|(i, (title, _))| {
                let text: Vec<u8> = if utf16_title && i == 1 {
                    [0xfe, 0xff].into_iter().chain(title.encode_utf16().flat_map(u16::to_be_bytes)).collect()
                } else {
                    title.as_bytes().to_vec()
                };
                let mut sample = (text.len() as u16).to_be_bytes().to_vec();
                sample.extend(text);
                // A style atom after the text, as QuickTime writes.
                sample.extend(atom(b"encd", &[0, 0, 1, 0]));
                sample
            })
            .collect();
        let ftyp = atom(b"ftyp", b"M4A \0\0\0\0M4A mp42isom");
        // mdat comes first, so the offsets are known before moov is built.
        let mdat_content: Vec<u8> = samples.concat();
        let mdat = atom(b"mdat", &mdat_content);
        let first = (ftyp.len() + 8) as u32;
        let second = first + (samples[0].len() + samples[1].len()) as u32;
        let durations: Vec<u32> = titles.windows(2).map(|w| w[1].1 - w[0].1).chain([timescale]).collect();
        let stbl = [
            table(
                b"stts",
                &durations
                    .iter()
                    .map(|d| [1, *d])
                    .collect::<Vec<_>>()
                    .iter()
                    .map(|e| &e[..])
                    .collect::<Vec<_>>(),
            ),
            table(b"stsc", &[&[1, 2, 1], &[2, 1, 1]]),
            {
                let mut stsz = vec![0u8; 8];
                stsz.extend_from_slice(&(samples.len() as u32).to_be_bytes());
                for s in &samples {
                    stsz.extend_from_slice(&(s.len() as u32).to_be_bytes());
                }
                atom(b"stsz", &stsz)
            },
            table(b"stco", &[&[first], &[second]]),
        ]
        .concat();
        let sound = trak(1, b"soun", 44100, Some(2), Vec::new());
        let text = trak(2, b"text", timescale, None, stbl);
        let moov = atom(b"moov", &[mvhd(600, 600 * 400), sound, text].concat());
        [ftyp, mdat, moov].concat()
    }

    #[test]
    fn reads_a_quicktime_chapter_track() {
        let titles = [("Prólogo", 0), ("Capítulo primero", 600 * 30), ("Capítulo segundo", 600 * 200)];
        let info = read(&mut Cursor::new(m4b_with_chapter_track(&titles, 600, true))).unwrap();
        assert_eq!(info.duration, Some(400.0));
        let chapters: Vec<_> = info.chapters.iter().map(|c| (c.title.as_str(), c.start)).collect();
        assert_eq!(chapters, [("Prólogo", 0.0), ("Capítulo primero", 30.0), ("Capítulo segundo", 200.0)]);
    }

    #[test]
    fn the_chapter_track_wins_over_chpl() {
        let titles = [("Track one", 0), ("Track two", 1000), ("Track three", 5000)];
        let mut file = m4b_with_chapter_track(&titles, 1000, false);
        // A chpl in a udta at the end of moov, which is the last atom.
        let udta = atom(b"udta", &chpl_atom(&[(0.0, "Nero")]));
        let moov_at = find_moov(&file);
        let size = u32::from_be_bytes(file[moov_at..moov_at + 4].try_into().unwrap()) + udta.len() as u32;
        file[moov_at..moov_at + 4].copy_from_slice(&size.to_be_bytes());
        file.extend(udta);
        let info = read(&mut Cursor::new(file)).unwrap();
        assert_eq!(info.chapters.len(), 3);
        assert_eq!(info.chapters[2].title, "Track three");
        assert_eq!(info.chapters[2].start, 5.0);
    }

    fn find_moov(file: &[u8]) -> usize {
        let mut pos = 0;
        loop {
            let size = u32::from_be_bytes(file[pos..pos + 4].try_into().unwrap()) as usize;
            if &file[pos + 4..pos + 8] == b"moov" {
                return pos;
            }
            pos += size;
        }
    }

    #[test]
    fn bad_atoms_end_the_walk() {
        assert!(atoms(&[0, 0, 0, 4, b'f', b'r', b'e', b'e']).next().is_none());
        assert!(atoms(&[0, 0, 0, 99, b'f', b'r', b'e', b'e']).next().is_none());
        assert!(read(&mut Cursor::new(atom(b"ftyp", b"M4A "))).is_err());
        assert_eq!(chpl(&[1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0]), None);
    }
}
