//! Ogg (Vorbis and Opus) and FLAC: Vorbis comments with their chapters
//! (`CHAPTER001=00:00:00.000`, `CHAPTER001NAME=…`), the cover
//! (`METADATA_BLOCK_PICTURE`, or a FLAC `PICTURE` block) and the duration.

use std::io::{self, Read, Seek, SeekFrom};

use super::{Cover, FileChapter, FileInfo, Tags, cover};

/// The most read for the headers: comments may carry a large cover.
const MAX_HEADERS: usize = 32 << 20;
/// The tail of the file searched for the last Ogg page.
const TAIL: u64 = 256 << 10;

/// Applies Vorbis comments to `info`.
pub(crate) fn apply_comments(comments: &[(String, String)], info: &mut FileInfo) {
    let mut chapter_times: Vec<(u32, f64)> = Vec::new();
    let mut chapter_names: Vec<(u32, String)> = Vec::new();
    let mut narrator = None;
    let mut performer = None;
    let mut legacy_cover: Option<Vec<u8>> = None;
    let mut legacy_mime = String::new();
    for (key, value) in comments {
        let key = key.to_ascii_uppercase();
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        if let Some(rest) = key.strip_prefix("CHAPTER") {
            let digits = rest.chars().take_while(char::is_ascii_digit).count();
            if let (Ok(n), suffix) = (rest[..digits].parse::<u32>(), &rest[digits..]) {
                match suffix {
                    "" => {
                        if let Some(t) = parse_time(value) {
                            chapter_times.push((n, t));
                        }
                    }
                    "NAME" => chapter_names.push((n, value.to_string())),
                    _ => {}
                }
            }
            continue;
        }
        let tags: &mut Tags = &mut info.tags;
        match key.as_str() {
            "TITLE" => tags.title = Some(value.to_string()),
            "ALBUM" => tags.album = Some(value.to_string()),
            "ARTIST" => tags.artist = Some(value.to_string()),
            "ALBUMARTIST" | "ALBUM ARTIST" | "ALBUM_ARTIST" => tags.album_artist = Some(value.to_string()),
            "COMPOSER" => tags.composer = Some(value.to_string()),
            "NARRATOR" | "NARRATEDBY" | "READER" => narrator = Some(value.to_string()),
            "PERFORMER" => performer = Some(value.to_string()),
            "METADATA_BLOCK_PICTURE" => {
                if let Some((kind, picture)) = base64(value).and_then(|bytes| picture(&bytes)) {
                    let better = info.cover.is_none() || kind == 3;
                    if better {
                        info.cover = Some(picture);
                    }
                }
            }
            "COVERART" => legacy_cover = base64(value),
            "COVERARTMIME" => legacy_mime = value.to_string(),
            _ => {}
        }
    }
    info.tags.narrator = narrator.or(performer).or(info.tags.narrator.take());
    if info.cover.is_none() {
        info.cover = legacy_cover.map(|bytes| cover(&legacy_mime, bytes));
    }
    chapter_times.sort_by_key(|(n, _)| *n);
    if !chapter_times.is_empty() {
        info.chapters = chapter_times
            .into_iter()
            .map(|(n, start)| FileChapter {
                title: chapter_names
                    .iter()
                    .find(|(m, _)| *m == n)
                    .map(|(_, t)| t.clone())
                    .unwrap_or_default(),
                start,
            })
            .collect();
    }
}

/// "HH:MM:SS.mmm", "MM:SS" or seconds.
pub(crate) fn parse_time(text: &str) -> Option<f64> {
    let mut seconds = 0.0;
    for part in text.trim().split(':') {
        let value: f64 = part.trim().replace(',', ".").parse().ok()?;
        if !value.is_finite() || value < 0.0 {
            return None;
        }
        seconds = seconds * 60.0 + value;
    }
    Some(seconds)
}

/// A Vorbis comment block (little-endian lengths): the vendor, then
/// "KEY=value" pairs.
pub(crate) fn vorbis_comments(data: &[u8]) -> Option<Vec<(String, String)>> {
    let le32 =
        |b: &[u8]| -> Option<usize> { Some(u32::from_le_bytes(b.get(..4)?.try_into().ok()?) as usize) };
    let vendor = le32(data)?;
    let mut rest = data.get(4 + vendor..)?;
    let count = le32(rest)?;
    rest = &rest[4..];
    let mut out = Vec::new();
    for _ in 0..count {
        let len = le32(rest)?;
        let entry = rest.get(4..4 + len)?;
        rest = &rest[4 + len..];
        let entry = String::from_utf8_lossy(entry);
        if let Some((key, value)) = entry.split_once('=') {
            out.push((key.to_string(), value.to_string()));
        }
    }
    Some(out)
}

/// A FLAC picture block (big-endian): its type and image.
pub(crate) fn picture(data: &[u8]) -> Option<(u32, Cover)> {
    let be32 =
        |at: usize| -> Option<u32> { Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?)) };
    let kind = be32(0)?;
    let mime_len = be32(4)? as usize;
    let mime = String::from_utf8_lossy(data.get(8..8 + mime_len)?).into_owned();
    let description_len = be32(8 + mime_len)? as usize;
    let at = 12 + mime_len + description_len + 16;
    let len = be32(at)? as usize;
    let image = data.get(at + 4..at + 4 + len)?;
    (!image.is_empty()).then(|| (kind, cover(&mime, image.to_vec())))
}

/// Standard base64, padding and whitespace allowed.
pub(crate) fn base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut buffer = 0u32;
    let mut bits = 0;
    for c in text.bytes() {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            c if c.is_ascii_whitespace() => continue,
            _ => return None,
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    Some(out)
}

/// Reads a FLAC file whose "fLaC" marker is at `start`.
pub(crate) fn read_flac<R: Read + Seek>(r: &mut R, start: u64) -> io::Result<FileInfo> {
    r.seek(SeekFrom::Start(start + 4))?;
    let mut info = FileInfo::default();
    let mut read = 0;
    loop {
        let mut header = [0u8; 4];
        r.read_exact(&mut header)?;
        let last = header[0] & 0x80 != 0;
        let kind = header[0] & 0x7f;
        let len = u32::from_be_bytes([0, header[1], header[2], header[3]]) as usize;
        read += len;
        match kind {
            0 | 4 | 6 if read <= MAX_HEADERS => {
                let mut block = vec![0; len];
                r.read_exact(&mut block)?;
                match kind {
                    0 if block.len() >= 18 => {
                        let rate = (u32::from(block[10]) << 12)
                            | (u32::from(block[11]) << 4)
                            | u32::from(block[12] >> 4);
                        let total = (u64::from(block[13] & 0x0f) << 32)
                            | u64::from(u32::from_be_bytes([block[14], block[15], block[16], block[17]]));
                        if rate > 0 && total > 0 {
                            info.duration = Some(total as f64 / f64::from(rate));
                        }
                    }
                    4 => {
                        if let Some(comments) = vorbis_comments(&block) {
                            apply_comments(&comments, &mut info);
                        }
                    }
                    6 => {
                        if let Some((kind, picture)) = picture(&block)
                            && (info.cover.is_none() || kind == 3)
                        {
                            info.cover = Some(picture);
                        }
                    }
                    _ => {}
                }
            }
            127 => break,
            _ => {
                r.seek(SeekFrom::Current(len as i64))?;
            }
        }
        if last {
            break;
        }
    }
    Ok(info)
}

/// An Ogg page: its stream serial and the packet pieces it carries.
struct Page {
    serial: u32,
    /// Each segment run as (bytes, whether it ends a packet).
    pieces: Vec<(Vec<u8>, bool)>,
}

fn read_page<R: Read>(r: &mut R) -> io::Result<Page> {
    let mut header = [0u8; 27];
    r.read_exact(&mut header)?;
    if &header[..4] != b"OggS" {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "not an Ogg page"));
    }
    let serial = u32::from_le_bytes(header[14..18].try_into().unwrap_or_default());
    let mut lacing = vec![0u8; usize::from(header[26])];
    r.read_exact(&mut lacing)?;
    let mut pieces = Vec::new();
    let mut size = 0usize;
    for (i, &len) in lacing.iter().enumerate() {
        size += usize::from(len);
        if len < 255 || i + 1 == lacing.len() {
            let mut bytes = vec![0; size];
            r.read_exact(&mut bytes)?;
            pieces.push((bytes, len < 255));
            size = 0;
        }
    }
    Ok(Page { serial, pieces })
}

/// Reads an Ogg Vorbis or Ogg Opus file.
pub(crate) fn read_ogg<R: Read + Seek>(r: &mut R) -> io::Result<FileInfo> {
    let len = r.seek(SeekFrom::End(0))?;
    r.seek(SeekFrom::Start(0))?;
    let mut reader = io::BufReader::new(&mut *r);
    // The first two packets of the first stream: identification, comments.
    let mut packets: Vec<Vec<u8>> = Vec::new();
    let mut partial = Vec::new();
    let mut serial = None;
    let mut read = 0;
    while packets.len() < 2 && read < MAX_HEADERS {
        let page = read_page(&mut reader)?;
        if *serial.get_or_insert(page.serial) != page.serial {
            continue;
        }
        for (bytes, ends) in page.pieces {
            read += bytes.len();
            partial.extend(bytes);
            if ends {
                packets.push(std::mem::take(&mut partial));
            }
        }
    }
    drop(reader);
    let (Some(id), Some(comments), Some(serial)) = (packets.first(), packets.get(1), serial) else {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "no Ogg headers"));
    };
    let mut info = FileInfo::default();
    // Samples per second of the granule position, and samples to skip.
    let (rate, pre_skip, comment_data) = if id.starts_with(b"\x01vorbis") && id.len() >= 16 {
        let rate = u32::from_le_bytes(id[12..16].try_into().unwrap_or_default());
        (rate, 0, comments.strip_prefix(b"\x03vorbis"))
    } else if id.starts_with(b"OpusHead") && id.len() >= 12 {
        let pre_skip = u16::from_le_bytes([id[10], id[11]]);
        (48_000, u64::from(pre_skip), comments.strip_prefix(b"OpusTags"))
    } else {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "not Vorbis or Opus"));
    };
    if let Some(comments) = comment_data.and_then(vorbis_comments) {
        apply_comments(&comments, &mut info);
    }
    if let Some(granule) = last_granule(r, len, serial)?
        && rate > 0
    {
        let samples = (granule as u64).saturating_sub(pre_skip);
        info.duration = Some(samples as f64 / f64::from(rate));
    }
    Ok(info)
}

/// The granule position of the stream's last page with one.
fn last_granule<R: Read + Seek>(r: &mut R, len: u64, serial: u32) -> io::Result<Option<i64>> {
    let start = len.saturating_sub(TAIL);
    r.seek(SeekFrom::Start(start))?;
    let mut tail = Vec::new();
    r.take(TAIL).read_to_end(&mut tail)?;
    let mut last = None;
    let mut at = 0;
    while let Some(found) = tail[at..].windows(4).position(|w| w == b"OggS") {
        let page = at + found;
        if let Some(header) = tail.get(page..page + 18) {
            let granule = i64::from_le_bytes(header[6..14].try_into().unwrap_or_default());
            let page_serial = u32::from_le_bytes(header[14..18].try_into().unwrap_or_default());
            if page_serial == serial && granule >= 0 {
                last = Some(granule);
            }
        }
        at = page + 4;
    }
    Ok(last)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Cursor;

    use super::*;

    pub(crate) fn comment_block(pairs: &[(&str, &str)]) -> Vec<u8> {
        let vendor = b"colophon test";
        let mut out = (vendor.len() as u32).to_le_bytes().to_vec();
        out.extend_from_slice(vendor);
        out.extend_from_slice(&(pairs.len() as u32).to_le_bytes());
        for (key, value) in pairs {
            let entry = format!("{key}={value}");
            out.extend_from_slice(&(entry.len() as u32).to_le_bytes());
            out.extend_from_slice(entry.as_bytes());
        }
        out
    }

    /// One Ogg page carrying `packet` (lacing for one whole packet).
    fn page(serial: u32, sequence: u32, granule: i64, flags: u8, packet: &[u8]) -> Vec<u8> {
        let mut lacing = vec![255u8; packet.len() / 255];
        lacing.push((packet.len() % 255) as u8);
        let mut out = b"OggS".to_vec();
        out.push(0);
        out.push(flags);
        out.extend_from_slice(&granule.to_le_bytes());
        out.extend_from_slice(&serial.to_le_bytes());
        out.extend_from_slice(&sequence.to_le_bytes());
        out.extend_from_slice(&[0; 4]); // CRC, not checked here
        out.push(lacing.len() as u8);
        out.extend(lacing);
        out.extend_from_slice(packet);
        out
    }

    pub(crate) fn ogg_opus(pairs: &[(&str, &str)], seconds: u32) -> Vec<u8> {
        let mut head = b"OpusHead".to_vec();
        head.extend_from_slice(&[1, 1]);
        head.extend_from_slice(&312u16.to_le_bytes());
        head.extend_from_slice(&48_000u32.to_le_bytes());
        head.extend_from_slice(&[0, 0, 0]);
        let tags = [b"OpusTags".as_slice(), &comment_block(pairs)].concat();
        let granule = i64::from(seconds) * 48_000 + 312;
        [page(7, 0, 0, 2, &head), page(7, 1, 0, 0, &tags), page(7, 2, granule, 4, &[0xf8, 0xff, 0xfe])]
            .concat()
    }

    #[test]
    fn reads_ogg_opus_chapters_and_tags() {
        let file = ogg_opus(
            &[
                ("TITLE", "Fortunata y Jacinta"),
                ("ARTIST", "Benito Pérez Galdós"),
                ("CHAPTER001", "00:00:00.000"),
                ("CHAPTER001NAME", "Parte primera"),
                ("CHAPTER002", "00:12:30.500"),
                ("chapter002name", "Parte segunda"),
                ("CHAPTER010", "1:02:03"),
                ("PERFORMER", "Narradora"),
            ],
            4000,
        );
        let info = read_ogg(&mut Cursor::new(file)).unwrap();
        assert_eq!(info.duration, Some(4000.0));
        assert_eq!(info.tags.title.as_deref(), Some("Fortunata y Jacinta"));
        assert_eq!(info.tags.narrator.as_deref(), Some("Narradora"));
        let chapters: Vec<_> = info.chapters.iter().map(|c| (c.title.as_str(), c.start)).collect();
        assert_eq!(chapters, [("Parte primera", 0.0), ("Parte segunda", 750.5), ("", 3723.0)]);
    }

    #[test]
    fn reads_ogg_vorbis_with_a_long_comment_packet() {
        let mut id = b"\x01vorbis".to_vec();
        id.extend_from_slice(&0u32.to_le_bytes());
        id.push(2);
        id.extend_from_slice(&22_050u32.to_le_bytes());
        id.extend_from_slice(&[0; 14]);
        let long = "x".repeat(70_000);
        let comments =
            [b"\x03vorbis".as_slice(), &comment_block(&[("ALBUM", "Libro"), ("DESCRIPTION", &long)])]
                .concat();
        // The comment packet spans pages: 255-byte segments, then the rest.
        let mut file = page(9, 0, 0, 2, &id);
        let (first, second) = comments.split_at(255 * 200);
        let mut first_page = page(9, 1, -1, 0, &[]);
        first_page.truncate(26);
        first_page.push(200);
        first_page.extend(vec![255u8; 200]);
        first_page.extend_from_slice(first);
        file.extend(first_page);
        file.extend(page(9, 2, -1, 1, second));
        file.extend(page(9, 3, 22_050 * 90, 4, &[0; 10]));
        let info = read_ogg(&mut Cursor::new(file)).unwrap();
        assert_eq!(info.tags.album.as_deref(), Some("Libro"));
        assert_eq!(info.duration, Some(90.0));
    }

    fn picture_block(kind: u32, mime: &str, image: &[u8]) -> Vec<u8> {
        let mut out = kind.to_be_bytes().to_vec();
        out.extend_from_slice(&(mime.len() as u32).to_be_bytes());
        out.extend_from_slice(mime.as_bytes());
        out.extend_from_slice(&0u32.to_be_bytes());
        out.extend_from_slice(&[0; 16]);
        out.extend_from_slice(&(image.len() as u32).to_be_bytes());
        out.extend_from_slice(image);
        out
    }

    fn base64_encode(bytes: &[u8]) -> String {
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let n = chunk.iter().enumerate().fold(0u32, |n, (i, &b)| n | (u32::from(b) << (16 - 8 * i)));
            for i in 0..4 {
                if i <= chunk.len() {
                    out.push(char::from(ALPHABET[(n >> (18 - 6 * i)) as usize & 63]));
                } else {
                    out.push('=');
                }
            }
        }
        out
    }

    #[test]
    fn base64_round_trips() {
        for text in [&b""[..], b"a", b"ab", b"abc", b"\xff\xd8\xff\xe0 cover"] {
            assert_eq!(base64(&base64_encode(text)).as_deref(), Some(text));
        }
        assert_eq!(base64("aGVs\nbG8=").as_deref(), Some(&b"hello"[..]));
        assert_eq!(base64("a*b"), None);
    }

    #[test]
    fn reads_flac_blocks() {
        let mut file = b"fLaC".to_vec();
        let mut streaminfo = vec![0u8; 34];
        // 44.1 kHz, stereo, 16 bits, 441 000 samples: 10 s.
        streaminfo[10] = (44_100u32 >> 12) as u8;
        streaminfo[11] = (44_100u32 >> 4) as u8;
        streaminfo[12] = ((44_100u32 & 0xf) << 4) as u8 | (1 << 1);
        streaminfo[13] = 0xf0;
        streaminfo[14..18].copy_from_slice(&441_000u32.to_be_bytes());
        let blocks = [
            (0u8, streaminfo),
            (4, comment_block(&[("TITLE", "Marianela"), ("CHAPTER000", "0"), ("CHAPTER001", "00:05")])),
            (6, picture_block(3, "image/jpeg", b"\xff\xd8 front")),
        ];
        for (i, (kind, block)) in blocks.iter().enumerate() {
            let last = if i + 1 == blocks.len() { 0x80 } else { 0 };
            file.push(kind | last);
            file.extend_from_slice(&(block.len() as u32).to_be_bytes()[1..]);
            file.extend_from_slice(block);
        }
        let info = read_flac(&mut Cursor::new(file), 0).unwrap();
        assert_eq!(info.duration, Some(10.0));
        assert_eq!(info.tags.title.as_deref(), Some("Marianela"));
        assert_eq!(info.chapters.iter().map(|c| c.start).collect::<Vec<_>>(), [0.0, 5.0]);
        assert_eq!(info.cover.unwrap().data, b"\xff\xd8 front");
    }

    #[test]
    fn reads_the_cover_from_a_comment() {
        let block = picture_block(3, "image/png", b"\x89PNG image");
        let mut info = FileInfo::default();
        apply_comments(&[("METADATA_BLOCK_PICTURE".into(), base64_encode(&block))], &mut info);
        let cover = info.cover.unwrap();
        assert_eq!((cover.mime.as_str(), cover.data.as_slice()), ("image/png", &b"\x89PNG image"[..]));
    }

    #[test]
    fn parses_chapter_times() {
        assert_eq!(parse_time("00:00:00.000"), Some(0.0));
        assert_eq!(parse_time("01:02:03.250"), Some(3723.25));
        assert_eq!(parse_time("12:30"), Some(750.0));
        assert_eq!(parse_time("100:00:00"), Some(360_000.0));
        assert_eq!(parse_time("0:01,5"), Some(1.5));
        assert_eq!(parse_time("ab:00"), None);
        assert_eq!(parse_time("-1"), None);
    }
}
