//! ID3v2 tags (2.2, 2.3 and 2.4): text frames, the cover (`APIC`), and
//! chapters (`CHAP`, ordered by `CTOC`); ID3v1 as a fallback; and an MP3's
//! duration from its first frame (Xing/Info or VBRI header, else its bitrate).

use std::borrow::Cow;

use super::{Cover, FileChapter, Tags, cover};

/// Size of a whole ID3v2 tag from its 10-byte header, footer included.
pub(crate) fn tag_size(header: &[u8]) -> Option<usize> {
    if header.len() < 10 || &header[..3] != b"ID3" || header[6..10].iter().any(|b| b & 0x80 != 0) {
        return None;
    }
    let footer = if header[3] == 4 && header[5] & 0x10 != 0 { 10 } else { 0 };
    Some(10 + syncsafe(&header[6..10]) as usize + footer)
}

/// What an ID3v2 tag holds.
#[derive(Debug, Default)]
pub(crate) struct Id3 {
    pub tags: Tags,
    pub chapters: Vec<FileChapter>,
    pub cover: Option<Cover>,
}

/// A `CHAP` frame.
struct Chap {
    id: String,
    start_ms: u32,
    title: String,
}

/// A `CTOC` frame.
struct Ctoc {
    id: String,
    top_level: bool,
    children: Vec<String>,
}

#[derive(Default)]
struct Collector {
    tags: Tags,
    covers: Vec<(u8, Cover)>,
    chaps: Vec<Chap>,
    tocs: Vec<Ctoc>,
}

/// Parses a whole tag (`data` starts with "ID3").
pub(crate) fn parse(data: &[u8]) -> Option<Id3> {
    let size = tag_size(data)?;
    let major = data[3];
    if !(2..=4).contains(&major) {
        return None;
    }
    let flags = data[5];
    let end = size.min(data.len()).max(10);
    let mut body: Cow<[u8]> = Cow::Borrowed(&data[10..end]);
    // 2.4 unsynchronises frame by frame instead.
    if flags & 0x80 != 0 && major < 4 {
        body = Cow::Owned(resync(&body));
    }
    let mut start = 0;
    if flags & 0x40 != 0 && major >= 3 && body.len() >= 4 {
        start = if major == 3 { 4 + be32(&body[..4]) as usize } else { syncsafe(&body[..4]) as usize };
    }
    let mut out = Collector::default();
    frames(body.get(start..).unwrap_or_default(), major, &mut |id, data| frame(id, data, major, &mut out));
    out.covers.sort_by_key(|(kind, _)| *kind != 3); // the front cover first
    Some(Id3 {
        tags: out.tags,
        chapters: chapters(out.chaps, &out.tocs),
        cover: out.covers.into_iter().next().map(|c| c.1),
    })
}

/// The chapters in time order; only those a top-level table of contents
/// reaches, when there is one.
fn chapters(mut chaps: Vec<Chap>, tocs: &[Ctoc]) -> Vec<FileChapter> {
    if let Some(top) = tocs.iter().find(|t| t.top_level) {
        let mut reached = Vec::new();
        let mut stack: Vec<&str> = top.children.iter().rev().map(String::as_str).collect();
        // Nested tables, at most a few levels and never twice.
        let mut seen = vec![top.id.as_str()];
        while let Some(id) = stack.pop() {
            if let Some(toc) = tocs.iter().find(|t| t.id == id) {
                if !seen.contains(&id) {
                    seen.push(id);
                    stack.extend(toc.children.iter().rev().map(String::as_str));
                }
            } else {
                reached.push(id.to_string());
            }
        }
        if chaps.iter().any(|c| reached.contains(&c.id)) {
            chaps.retain(|c| reached.contains(&c.id));
        }
    }
    chaps.sort_by_key(|c| c.start_ms);
    chaps.into_iter().map(|c| FileChapter { title: c.title, start: f64::from(c.start_ms) / 1000.0 }).collect()
}

/// Calls `f` with each frame's (4-character) id and content.
fn frames(mut data: &[u8], major: u8, f: &mut dyn FnMut(&[u8; 4], &[u8])) {
    let header = if major == 2 { 6 } else { 10 };
    while data.len() >= header && data[0] != 0 {
        let (id, size, flags) = if major == 2 {
            let Some(id) = id_from_v22(&data[..3]) else { break };
            (id, be24(&data[3..6]) as usize, 0)
        } else {
            let id: [u8; 4] = data[..4].try_into().unwrap_or_default();
            let size = if major == 4 { v24_size(data) } else { be32(&data[4..8]) as usize };
            (id, size, u16::from_be_bytes([data[8], data[9]]))
        };
        if !valid_id(&id) || header + size > data.len() {
            break;
        }
        let content = &data[header..header + size];
        data = &data[header + size..];
        let content = match frame_content(content, major, flags) {
            Some(content) => content,
            None => continue,
        };
        f(&id, &content);
    }
}

/// A 2.4 frame's size: syncsafe, as the standard says, unless only the plain
/// number (which some taggers wrote) leads to another frame.
fn v24_size(data: &[u8]) -> usize {
    let safe = syncsafe(&data[4..8]) as usize;
    let plain = be32(&data[4..8]) as usize;
    if safe == plain {
        return safe;
    }
    let next_ok = |size: usize| match data.get(10 + size..) {
        Some(rest) => rest.len() < 4 || rest[0] == 0 || valid_id(&rest[..4].try_into().unwrap_or_default()),
        None => false,
    };
    if !next_ok(safe) && next_ok(plain) { plain } else { safe }
}

/// A frame's content after its format flags: `None` for compressed or
/// encrypted frames.
fn frame_content(content: &[u8], major: u8, flags: u16) -> Option<Cow<'_, [u8]>> {
    match major {
        3 => {
            if flags & 0x00c0 != 0 {
                return None;
            }
            let skip = if flags & 0x0020 != 0 { 1 } else { 0 };
            Some(Cow::Borrowed(content.get(skip..)?))
        }
        4 => {
            if flags & 0x000c != 0 {
                return None;
            }
            let mut skip = if flags & 0x0040 != 0 { 1 } else { 0 };
            if flags & 0x0001 != 0 {
                skip += 4;
            }
            let content = content.get(skip..)?;
            Some(if flags & 0x0002 != 0 { Cow::Owned(resync(content)) } else { Cow::Borrowed(content) })
        }
        _ => Some(Cow::Borrowed(content)),
    }
}

fn frame(id: &[u8; 4], data: &[u8], major: u8, out: &mut Collector) {
    match id {
        b"TXXX" => {
            let Some((&enc, rest)) = data.split_first() else { return };
            let (description, rest) = terminated(enc, rest);
            let value = text(enc, rest);
            let key = description.trim().to_ascii_lowercase().replace([' ', '_', '-'], "");
            if matches!(key.as_str(), "narrator" | "narratedby" | "reader" | "readby") && !value.is_empty() {
                out.tags.narrator = Some(value);
            }
        }
        [b'T', ..] => {
            let Some((&enc, rest)) = data.split_first() else { return };
            let value = text(enc, rest);
            if value.is_empty() {
                return;
            }
            let slot = match id {
                b"TIT2" => &mut out.tags.title,
                b"TALB" => &mut out.tags.album,
                b"TPE1" => &mut out.tags.artist,
                b"TPE2" => &mut out.tags.album_artist,
                b"TCOM" => &mut out.tags.composer,
                _ => return,
            };
            *slot = Some(value);
        }
        b"APIC" => {
            if let Some(picture) = apic(data, major) {
                out.covers.push(picture);
            }
        }
        b"CHAP" => {
            let (element, rest) = latin1_terminated(data);
            if rest.len() < 16 {
                return;
            }
            let start_ms = be32(&rest[..4]);
            let mut sub = Collector::default();
            frames(&rest[16..], major, &mut |id, data| frame(id, data, major, &mut sub));
            out.chaps.push(Chap { id: element, start_ms, title: sub.tags.title.unwrap_or_default() });
        }
        b"CTOC" => {
            let (element, rest) = latin1_terminated(data);
            let [flags, count, rest @ ..] = rest else { return };
            let mut rest = rest;
            let mut children = Vec::new();
            for _ in 0..*count {
                let (child, after) = latin1_terminated(rest);
                children.push(child);
                rest = after;
            }
            out.tocs.push(Ctoc { id: element, top_level: flags & 0x02 != 0, children });
        }
        _ => {}
    }
}

/// An attached picture: its type (3 is the front cover) and the image.
fn apic(data: &[u8], major: u8) -> Option<(u8, Cover)> {
    let (&enc, rest) = data.split_first()?;
    let (mime, rest) = if major == 2 {
        let format = String::from_utf8_lossy(rest.get(..3)?).to_ascii_lowercase();
        (format!("image/{}", if format == "jpg" { "jpeg" } else { &format }), rest.get(3..)?)
    } else {
        latin1_terminated(rest)
    };
    let (&kind, rest) = rest.split_first()?;
    let (_description, image) = terminated(enc, rest);
    (!image.is_empty()).then(|| (kind, cover(&mime, image.to_vec())))
}

/// The 2.4 frame id of a 2.2 one, for the frames read here.
fn id_from_v22(id: &[u8]) -> Option<[u8; 4]> {
    Some(*match id {
        b"TT2" => b"TIT2",
        b"TAL" => b"TALB",
        b"TP1" => b"TPE1",
        b"TP2" => b"TPE2",
        b"TCM" => b"TCOM",
        b"TXX" => b"TXXX",
        b"PIC" => b"APIC",
        _ if id.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) => b"XXXX",
        _ => return None,
    })
}

fn valid_id(id: &[u8; 4]) -> bool {
    id.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

/// The first non-empty value of a text frame's content.
pub(crate) fn text(enc: u8, bytes: &[u8]) -> String {
    let mut rest = bytes;
    while !rest.is_empty() {
        let (value, after) = terminated(enc, rest);
        let value = value.trim();
        if !value.is_empty() {
            return value.to_string();
        }
        rest = after;
    }
    String::new()
}

/// A string in encoding `enc` up to its terminator, and what follows it.
fn terminated(enc: u8, bytes: &[u8]) -> (String, &[u8]) {
    match enc {
        1 | 2 => {
            let end =
                bytes.as_chunks::<2>().0.iter().position(|c| *c == [0, 0]).map_or(bytes.len(), |i| i * 2);
            let rest = bytes.get(end + 2..).unwrap_or_default();
            (utf16(&bytes[..end], enc == 2), rest)
        }
        _ => {
            let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
            let rest = bytes.get(end + 1..).unwrap_or_default();
            let value = if enc == 3 {
                String::from_utf8_lossy(&bytes[..end]).into_owned()
            } else {
                bytes[..end].iter().map(|&b| char::from(b)).collect()
            };
            (value, rest)
        }
    }
}

fn latin1_terminated(bytes: &[u8]) -> (String, &[u8]) {
    terminated(0, bytes)
}

/// UTF-16 with a byte-order mark, else big-endian when `be`, else little.
pub(crate) fn utf16(bytes: &[u8], be: bool) -> String {
    let (be, bytes) = match bytes {
        [0xfe, 0xff, rest @ ..] => (true, rest),
        [0xff, 0xfe, rest @ ..] => (false, rest),
        _ => (be, bytes),
    };
    let units = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| if be { u16::from_be_bytes(c) } else { u16::from_le_bytes(c) });
    char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect()
}

/// Undoes unsynchronisation: drops each 0x00 that follows a 0xFF.
fn resync(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut previous = 0u8;
    for &b in data {
        if !(previous == 0xff && b == 0) {
            out.push(b);
        }
        previous = b;
    }
    out
}

fn syncsafe(b: &[u8]) -> u32 {
    b[..4].iter().fold(0, |n, &b| (n << 7) | u32::from(b & 0x7f))
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

fn be24(b: &[u8]) -> u32 {
    u32::from_be_bytes([0, b[0], b[1], b[2]])
}

/// Tags of an ID3v1 tag (the last 128 bytes of the file).
pub(crate) fn v1(data: &[u8]) -> Option<Tags> {
    if data.len() != 128 || &data[..3] != b"TAG" {
        return None;
    }
    let field = |range: std::ops::Range<usize>| {
        let raw = &data[range];
        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
        let value: String = raw[..end].iter().map(|&b| char::from(b)).collect();
        let value = value.trim().to_string();
        (!value.is_empty()).then_some(value)
    };
    Some(Tags { title: field(3..33), artist: field(33..63), album: field(63..93), ..Tags::default() })
}

/// An MPEG audio frame header.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FrameHeader {
    /// 1 for MPEG-1, 2 for MPEG-2, 25 for MPEG-2.5.
    version: u8,
    layer: u8,
    bitrate: u32,
    sample_rate: u32,
    mono: bool,
    length: usize,
}

impl FrameHeader {
    pub(crate) fn parse(b: &[u8]) -> Option<FrameHeader> {
        if b.len() < 4 || b[0] != 0xff || b[1] & 0xe0 != 0xe0 {
            return None;
        }
        let version = match (b[1] >> 3) & 3 {
            0 => 25,
            2 => 2,
            3 => 1,
            _ => return None,
        };
        let layer = match (b[1] >> 1) & 3 {
            1 => 3,
            2 => 2,
            3 => 1,
            _ => return None,
        };
        let index = usize::from(b[2] >> 4);
        if index == 0 || index == 15 {
            return None;
        }
        const V1L1: [u32; 15] = [0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448];
        const V1L2: [u32; 15] = [0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384];
        const V1L3: [u32; 15] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
        const V2L1: [u32; 15] = [0, 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256];
        const V2L23: [u32; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
        let kbps = match (version, layer) {
            (1, 1) => V1L1[index],
            (1, 2) => V1L2[index],
            (1, _) => V1L3[index],
            (_, 1) => V2L1[index],
            _ => V2L23[index],
        };
        let rates: [u32; 3] = match version {
            1 => [44100, 48000, 32000],
            2 => [22050, 24000, 16000],
            _ => [11025, 12000, 8000],
        };
        let sample_rate = *rates.get(usize::from((b[2] >> 2) & 3))?;
        let padding = usize::from((b[2] >> 1) & 1);
        let bitrate = kbps * 1000;
        let length = match layer {
            1 => (12 * bitrate / sample_rate) as usize * 4 + padding * 4,
            3 if version != 1 => (72 * bitrate / sample_rate) as usize + padding,
            _ => (144 * bitrate / sample_rate) as usize + padding,
        };
        Some(FrameHeader { version, layer, bitrate, sample_rate, mono: b[3] >> 6 == 3, length })
    }

    fn samples_per_frame(&self) -> u32 {
        match (self.layer, self.version) {
            (1, _) => 384,
            (3, 2 | 25) => 576,
            _ => 1152,
        }
    }
}

/// The duration of MPEG audio whose first bytes (after any ID3v2 tag) are
/// `head`, and which is `audio_len` bytes long.
pub(crate) fn mp3_duration(head: &[u8], audio_len: u64) -> Option<f64> {
    // The first frame header followed by another (or the end of `head`).
    let (start, header) = (0..head.len().saturating_sub(4)).find_map(|i| {
        let header = FrameHeader::parse(&head[i..])?;
        let next = i + header.length;
        let confirmed = next + 4 > head.len()
            || FrameHeader::parse(&head[next..])
                .is_some_and(|n| n.version == header.version && n.layer == header.layer);
        confirmed.then_some((i, header))
    })?;
    let frame = &head[start..];
    let side_info = match (header.version, header.mono) {
        (1, false) => 32,
        (1, true) | (_, false) => 17,
        (_, true) => 9,
    };
    let xing = frame.get(4 + side_info..);
    let frames = match xing {
        Some([b'X', b'i', b'n', b'g', rest @ ..] | [b'I', b'n', b'f', b'o', rest @ ..])
            if rest.len() >= 8 && rest[3] & 1 != 0 =>
        {
            Some(be32(&rest[4..8]))
        }
        _ => match frame.get(36..54) {
            Some(vbri) if &vbri[..4] == b"VBRI" => Some(be32(&vbri[14..18])),
            _ => None,
        },
    };
    match frames {
        Some(frames) if frames > 0 => {
            Some(f64::from(frames) * f64::from(header.samples_per_frame()) / f64::from(header.sample_rate))
        }
        _ => {
            let bytes = audio_len.saturating_sub(start as u64);
            Some(bytes as f64 * 8.0 / f64::from(header.bitrate))
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A text frame (ID3v2.3/2.4 layout, UTF-8 or Latin-1 by `enc`).
    pub(crate) fn text_frame(id: &[u8; 4], enc: u8, value: &[u8]) -> Vec<u8> {
        let mut content = vec![enc];
        content.extend_from_slice(value);
        frame_bytes(id, &content, 3)
    }

    pub(crate) fn frame_bytes(id: &[u8; 4], content: &[u8], major: u8) -> Vec<u8> {
        let mut out = id.to_vec();
        let size = content.len() as u32;
        if major == 4 {
            out.extend_from_slice(&syncsafe_bytes(size));
        } else {
            out.extend_from_slice(&size.to_be_bytes());
        }
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(content);
        out
    }

    pub(crate) fn syncsafe_bytes(n: u32) -> [u8; 4] {
        [(n >> 21) as u8 & 0x7f, (n >> 14) as u8 & 0x7f, (n >> 7) as u8 & 0x7f, n as u8 & 0x7f]
    }

    pub(crate) fn chap(element: &str, start_ms: u32, end_ms: u32, title: &str, major: u8) -> Vec<u8> {
        let mut content = element.as_bytes().to_vec();
        content.push(0);
        for n in [start_ms, end_ms, u32::MAX, u32::MAX] {
            content.extend_from_slice(&n.to_be_bytes());
        }
        let mut title_content = vec![3];
        title_content.extend_from_slice(title.as_bytes());
        content.extend(frame_bytes(b"TIT2", &title_content, major));
        frame_bytes(b"CHAP", &content, major)
    }

    pub(crate) fn ctoc(element: &str, top_level: bool, children: &[&str], major: u8) -> Vec<u8> {
        let mut content = element.as_bytes().to_vec();
        content.push(0);
        content.push(if top_level { 0x03 } else { 0x01 });
        content.push(children.len() as u8);
        for child in children {
            content.extend_from_slice(child.as_bytes());
            content.push(0);
        }
        frame_bytes(b"CTOC", &content, major)
    }

    /// A whole tag of version `major` around `frames`, with some padding.
    pub(crate) fn tag(major: u8, frames: &[Vec<u8>]) -> Vec<u8> {
        let mut body: Vec<u8> = frames.concat();
        body.extend_from_slice(&[0; 16]);
        let mut out = vec![b'I', b'D', b'3', major, 0, 0];
        out.extend_from_slice(&syncsafe_bytes(body.len() as u32));
        out.extend(body);
        out
    }

    #[test]
    fn reads_text_frames_in_each_encoding() {
        let utf16: Vec<u8> =
            [0xff, 0xfe].into_iter().chain("Niebla".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let data = tag(
            3,
            &[
                text_frame(b"TIT2", 1, &utf16),
                text_frame(b"TALB", 0, b"Novelas \xe9xito"),
                text_frame(b"TPE1", 3, "Miguel de Unamuno".as_bytes()),
                text_frame(b"TCOM", 3, b"\0Lector"),
            ],
        );
        let id3 = parse(&data).unwrap();
        assert_eq!(id3.tags.title.as_deref(), Some("Niebla"));
        assert_eq!(id3.tags.album.as_deref(), Some("Novelas éxito"));
        assert_eq!(id3.tags.artist.as_deref(), Some("Miguel de Unamuno"));
        assert_eq!(id3.tags.composer.as_deref(), Some("Lector"));
        assert_eq!(tag_size(&data), Some(data.len()));
    }

    #[test]
    fn reads_chapters_in_toc_order_of_time() {
        for major in [3, 4] {
            let data = tag(
                major,
                &[
                    ctoc("toc", true, &["c1", "c0", "sub"], major),
                    ctoc("sub", false, &["c2"], major),
                    chap("c1", 61_500, 120_000, "Capítulo 2", major),
                    chap("c0", 0, 61_500, "Capítulo 1", major),
                    chap("c2", 120_000, 300_000, "Capítulo 3", major),
                    chap("stray", 10_000, 20_000, "Not in the table", major),
                ],
            );
            let id3 = parse(&data).unwrap();
            let got: Vec<_> = id3.chapters.iter().map(|c| (c.title.as_str(), c.start)).collect();
            assert_eq!(got, [("Capítulo 1", 0.0), ("Capítulo 2", 61.5), ("Capítulo 3", 120.0)], "v2.{major}");
        }
    }

    #[test]
    fn chapters_without_a_toc_are_all_read() {
        let data = tag(4, &[chap("b", 5000, 9000, "Two", 4), chap("a", 0, 5000, "One", 4)]);
        let id3 = parse(&data).unwrap();
        assert_eq!(id3.chapters.len(), 2);
        assert_eq!(id3.chapters[0].title, "One");
    }

    #[test]
    fn reads_the_front_cover_and_the_narrator() {
        let mut back = vec![0u8];
        back.extend_from_slice(b"image/png\0\x04\0");
        back.extend_from_slice(b"\x89PNG back");
        let mut front = vec![3u8];
        front.extend_from_slice(b"image/jpeg\0\x03cover\0");
        front.extend_from_slice(b"\xff\xd8\xff front");
        let mut narrator = vec![3u8];
        narrator.extend_from_slice(b"NARRATOR\0Ana Lectora");
        let data = tag(
            3,
            &[
                frame_bytes(b"APIC", &back, 3),
                frame_bytes(b"APIC", &front, 3),
                frame_bytes(b"TXXX", &narrator, 3),
            ],
        );
        let id3 = parse(&data).unwrap();
        let cover = id3.cover.unwrap();
        assert_eq!(cover.mime, "image/jpeg");
        assert_eq!(cover.data, b"\xff\xd8\xff front");
        assert_eq!(id3.tags.narrator.as_deref(), Some("Ana Lectora"));
    }

    #[test]
    fn undoes_unsynchronisation() {
        let mut data = tag(3, &[text_frame(b"TIT2", 0, b"A\xff\0B")]);
        // The whole tag is unsynchronised: 0xFF 0x00 stands for 0xFF.
        data[5] = 0x80;
        let id3 = parse(&data).unwrap();
        assert_eq!(id3.tags.title.as_deref(), Some("A\u{ff}B"));
    }

    #[test]
    fn reads_version_2_2() {
        let mut frame = b"TT2".to_vec();
        frame.extend_from_slice(&[0, 0, 6, 0]);
        frame.extend_from_slice(b"Title");
        let mut data = vec![b'I', b'D', b'3', 2, 0, 0];
        data.extend_from_slice(&syncsafe_bytes(frame.len() as u32 + 4));
        data.extend(frame);
        data.extend([0; 4]);
        assert_eq!(parse(&data).unwrap().tags.title.as_deref(), Some("Title"));
    }

    #[test]
    fn reads_id3v1() {
        let mut data = b"TAG".to_vec();
        for field in ["Título", "Autor", "Libro"] {
            let mut bytes: Vec<u8> = field.chars().map(|c| c as u8).collect();
            bytes.resize(30, 0);
            data.extend(bytes);
        }
        data.resize(128, 0);
        let tags = v1(&data).unwrap();
        assert_eq!(tags.title.as_deref(), Some("Título"));
        assert_eq!(tags.album.as_deref(), Some("Libro"));
    }

    /// An MPEG-1 layer III frame, 128 kbps, 44.1 kHz, stereo: 417 bytes.
    pub(crate) fn mpeg_frame(xing_frames: Option<u32>) -> Vec<u8> {
        let mut frame = vec![0xff, 0xfb, 0x90, 0x00];
        frame.resize(417, 0);
        if let Some(n) = xing_frames {
            frame[36..40].copy_from_slice(b"Xing");
            frame[40..44].copy_from_slice(&1u32.to_be_bytes());
            frame[44..48].copy_from_slice(&n.to_be_bytes());
        }
        frame
    }

    #[test]
    fn mp3_duration_from_xing_and_bitrate() {
        let header = FrameHeader::parse(&mpeg_frame(None)).unwrap();
        assert_eq!((header.bitrate, header.sample_rate, header.length), (128_000, 44100, 417));
        let vbr: Vec<u8> = [mpeg_frame(Some(3828)), mpeg_frame(None), mpeg_frame(None)].concat();
        let seconds = mp3_duration(&vbr, 1_000_000).unwrap();
        assert!((seconds - 3828.0 * 1152.0 / 44100.0).abs() < 1e-9, "{seconds}");
        // No header: bytes over bitrate. 160 000 bytes at 128 kbps are 10 s.
        let cbr: Vec<u8> = [vec![0; 7], mpeg_frame(None), mpeg_frame(None)].concat();
        let seconds = mp3_duration(&cbr, 160_007).unwrap();
        assert!((seconds - 10.0).abs() < 1e-9, "{seconds}");
        assert_eq!(mp3_duration(&[0; 100], 100), None);
    }
}
