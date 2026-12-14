//! Telling DRM apart from password encryption when a PDF fails to open.
//!
//! hayro opens PDFs encrypted with the standard security handler (RC4 and
//! AES, revisions 2 to 6) given the user or owner password. Any other
//! security handler is DRM or certificate encryption; those PDFs are
//! refused with [`Error::Unsupported`]. Nothing here decrypts anything.

use crate::error::Error;

/// The error for a PDF hayro refused for its encryption, or `None` if the
/// file has no encryption dictionary hayro would have read.
pub(crate) fn encryption_error(data: &[u8]) -> Option<Error> {
    if is_lcp_package(data) {
        return Some(drm("Readium LCP"));
    }
    let filter = encryption_filter(data)?;
    let error = match filter.as_slice() {
        b"Standard" => {
            Error::Unsupported("the PDF uses an encryption method Colophon can't read".to_string())
        }
        b"EBX_HANDLER" | b"ADEPT" => drm("Adobe DRM (ADEPT)"),
        b"Adobe.APS" => drm("Adobe LiveCycle Rights Management"),
        b"Adobe.PubSec" | b"PubSec" => Error::Unsupported(
            "the PDF is encrypted for specific certificate holders, which Colophon can't open".to_string(),
        ),
        name if name.starts_with(b"FOPN") => drm("FileOpen DRM"),
        name => drm(&format!("the {} security handler", String::from_utf8_lossy(name))),
    };
    Some(error)
}

fn drm(what: &str) -> Error {
    Error::Unsupported(format!("the PDF is protected with DRM ({what}), which Colophon can't open"))
}

/// An LCP-protected PDF is a ZIP package with a license, not a PDF.
fn is_lcp_package(data: &[u8]) -> bool {
    data.starts_with(b"PK\x03\x04") && find(data, b"license.lcpl").is_some()
}

/// The `/Filter` name of the document's encryption dictionary. The
/// dictionary is never compressed or encrypted (it may not live in an
/// object stream), so a plain byte scan finds it.
fn encryption_filter(data: &[u8]) -> Option<Vec<u8>> {
    // The newest trailer comes last.
    let mut end = data.len();
    while let Some(pos) = rfind(&data[..end], b"/Encrypt") {
        end = pos;
        let rest = &data[pos + b"/Encrypt".len()..];
        // `/EncryptMetadata` and the like are other keys.
        if rest.first().is_some_and(|&b| is_regular(b)) {
            continue;
        }
        let rest = skip_ws(rest);
        let dict = if rest.starts_with(b"<<") {
            rest
        } else {
            let Some((num, rest)) = read_uint(rest) else { continue };
            let Some((generation, rest)) = read_uint(skip_ws(rest)) else { continue };
            if !skip_ws(rest).starts_with(b"R") {
                continue;
            }
            match find_object(data, num, generation) {
                Some(obj) => obj,
                None => continue,
            }
        };
        if let Some(name) = filter_name(dict) {
            return Some(name);
        }
    }
    None
}

/// The bytes after `num gen obj`.
fn find_object(data: &[u8], num: u64, generation: u64) -> Option<&[u8]> {
    let needle = num.to_string();
    let mut start = 0;
    while let Some(off) = find(&data[start..], needle.as_bytes()) {
        let pos = start + off;
        start = pos + needle.len();
        if pos > 0 && is_regular(data[pos - 1]) {
            continue;
        }
        let rest = &data[start..];
        if rest.first().is_none_or(|&b| !is_ws(b)) {
            continue;
        }
        let Some((g, rest)) = read_uint(skip_ws(rest)) else { continue };
        let rest = skip_ws(rest);
        if g == generation && rest.starts_with(b"obj") {
            return Some(&rest[3..]);
        }
    }
    None
}

/// The name after `/Filter` in the dictionary at the start of `obj`.
fn filter_name(obj: &[u8]) -> Option<Vec<u8>> {
    let obj = &obj[..obj.len().min(8192)];
    let obj = match find(obj, b"endobj") {
        Some(end) => &obj[..end],
        None => obj,
    };
    let mut start = 0;
    while let Some(off) = find(&obj[start..], b"/Filter") {
        let rest = &obj[start + off + b"/Filter".len()..];
        start += off + 1;
        if rest.first().is_some_and(|&b| is_regular(b)) {
            continue;
        }
        let rest = skip_ws(rest);
        let name = rest.strip_prefix(b"/")?;
        let len = name.iter().position(|&b| !is_regular(b)).unwrap_or(name.len());
        return Some(name[..len].to_vec());
    }
    None
}

fn read_uint(bytes: &[u8]) -> Option<(u64, &[u8])> {
    let len = bytes.iter().position(|b| !b.is_ascii_digit()).unwrap_or(bytes.len());
    if len == 0 || len > 12 {
        return None;
    }
    let value = std::str::from_utf8(&bytes[..len]).ok()?.parse().ok()?;
    Some((value, &bytes[len..]))
}

fn skip_ws(bytes: &[u8]) -> &[u8] {
    let len = bytes.iter().position(|&b| !is_ws(b)).unwrap_or(bytes.len());
    &bytes[len..]
}

fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\n' | b'\r' | b'\t' | b'\x0C' | b'\0')
}

/// Part of a name or number (not white space or a delimiter).
fn is_regular(b: u8) -> bool {
    !is_ws(b) && !b"()<>[]{}/%".contains(&b)
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn rfind(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).rposition(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_filter_through_a_reference() {
        let pdf = b"%PDF-1.6\n7 0 obj\n<< /Filter /EBX_HANDLER /V 2 /EncryptMetadata false >>\nendobj\n\
                    trailer << /Size 8 /Encrypt 7 0 R /Root 1 0 R >>";
        assert_eq!(encryption_filter(pdf).as_deref(), Some(&b"EBX_HANDLER"[..]));
        assert!(matches!(encryption_error(pdf), Some(Error::Unsupported(m)) if m.contains("DRM")));
    }

    #[test]
    fn skips_object_numbers_that_only_end_alike() {
        let pdf = b"17 0 obj << /Filter /FlateDecode >> endobj\n7 0 obj<</Filter/Standard/V 4>>endobj\n\
                    trailer<</Encrypt 7 0 R>>";
        assert_eq!(encryption_filter(pdf).as_deref(), Some(&b"Standard"[..]));
    }

    #[test]
    fn reads_inline_dictionaries() {
        let pdf = b"trailer << /Encrypt << /Filter /FOPN_foweb /V 1 >> >>";
        assert!(matches!(encryption_error(pdf), Some(Error::Unsupported(m)) if m.contains("FileOpen")));
        assert!(encryption_error(b"%PDF-1.4 no encryption here").is_none());
    }
}
