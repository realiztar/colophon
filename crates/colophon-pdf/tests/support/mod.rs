//! A tiny PDF writer for tests: numbered objects, an xref table, and
//! optional RC4 encryption with the standard security handler (revision 3).

#![allow(dead_code)]

use md5::{Digest, Md5};

enum Body {
    Dict(String),
    Stream { dict: String, data: Vec<u8> },
}

/// Standard security handler settings.
pub struct Encryption {
    pub user: String,
    pub owner: String,
}

#[derive(Default)]
pub struct Builder {
    objects: Vec<Option<Body>>,
}

impl Builder {
    pub fn new() -> Builder {
        Builder::default()
    }

    /// A fresh object number, to fill in later with `set`.
    pub fn reserve(&mut self) -> u32 {
        self.objects.push(None);
        self.objects.len() as u32
    }

    pub fn set(&mut self, id: u32, body: &str) {
        self.objects[id as usize - 1] = Some(Body::Dict(body.to_string()));
    }

    pub fn add(&mut self, body: &str) -> u32 {
        let id = self.reserve();
        self.set(id, body);
        id
    }

    /// A stream object; `/Length` is added.
    pub fn add_stream(&mut self, dict: &str, data: &[u8]) -> u32 {
        let id = self.reserve();
        self.set_stream(id, dict, data);
        id
    }

    pub fn set_stream(&mut self, id: u32, dict: &str, data: &[u8]) {
        self.objects[id as usize - 1] = Some(Body::Stream { dict: dict.to_string(), data: data.to_vec() });
    }

    /// The file, with `trailer` entries added to the trailer dictionary
    /// (`/Root` and `/Info`, say).
    pub fn finish(self, trailer: &str) -> Vec<u8> {
        self.finish_encrypted(trailer, None)
    }

    pub fn finish_encrypted(mut self, trailer: &str, encryption: Option<&Encryption>) -> Vec<u8> {
        let id0: [u8; 16] = *b"colophon-test-id";
        let mut trailer = trailer.to_string();
        let mut key = None;
        if let Some(enc) = encryption {
            let (k, o, u) = standard_r3(enc.user.as_bytes(), enc.owner.as_bytes(), P, &id0);
            let dict = format!(
                "<< /Filter /Standard /V 2 /R 3 /Length 128 /O <{}> /U <{}> /P {P} >>",
                hex(&o),
                hex(&u)
            );
            let encrypt_id = self.add(&dict);
            trailer.push_str(&format!(" /Encrypt {encrypt_id} 0 R /ID [<{0}> <{0}>]", hex(&id0)));
            key = Some((k, encrypt_id));
        }

        let mut out = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
        let mut offsets = Vec::new();
        for (i, body) in self.objects.iter().enumerate() {
            let id = i as u32 + 1;
            offsets.push(out.len());
            out.extend(format!("{id} 0 obj\n").as_bytes());
            match body {
                Some(Body::Dict(d)) => out.extend(d.as_bytes()),
                Some(Body::Stream { dict, data }) => {
                    let data = match &key {
                        Some((k, encrypt_id)) if *encrypt_id != id => rc4(&object_key(k, id), data),
                        _ => data.clone(),
                    };
                    let dict = dict.trim();
                    let inner = dict.strip_prefix("<<").and_then(|d| d.strip_suffix(">>")).unwrap_or("");
                    out.extend(format!("<< /Length {} {inner} >>\nstream\n", data.len()).as_bytes());
                    out.extend(&data);
                    out.extend(b"\nendstream");
                }
                None => out.extend(b"null"),
            }
            out.extend(b"\nendobj\n");
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", self.objects.len() + 1).as_bytes());
        for off in offsets {
            out.extend(format!("{off:010} 00000 n \n").as_bytes());
        }
        out.extend(
            format!("trailer\n<< /Size {} {trailer} >>\nstartxref\n{xref}\n%%EOF\n", self.objects.len() + 1)
                .as_bytes(),
        );
        out
    }
}

/// Permissions: print and copy denied, as "protected" PDFs often are.
const P: i32 = -3904;

const PAD: [u8; 32] = [
    0x28, 0xBF, 0x4E, 0x5E, 0x4E, 0x75, 0x8A, 0x41, 0x64, 0x00, 0x4E, 0x56, 0xFF, 0xFA, 0x01, 0x08, 0x2E,
    0x2E, 0x00, 0xB6, 0xD0, 0x68, 0x3E, 0x80, 0x2F, 0x0C, 0xA9, 0xFE, 0x64, 0x53, 0x69, 0x7A,
];

fn pad(password: &[u8]) -> Vec<u8> {
    let n = password.len().min(32);
    let mut out = password[..n].to_vec();
    out.extend(&PAD[..32 - n]);
    out
}

fn md5(data: &[u8]) -> [u8; 16] {
    Md5::digest(data).into()
}

fn rc4(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut s: Vec<u8> = (0..=255).collect();
    let mut j = 0u8;
    for i in 0..256 {
        j = j.wrapping_add(s[i]).wrapping_add(key[i % key.len()]);
        s.swap(i, j as usize);
    }
    let (mut i, mut j) = (0u8, 0u8);
    data.iter()
        .map(|b| {
            i = i.wrapping_add(1);
            j = j.wrapping_add(s[i as usize]);
            s.swap(i as usize, j as usize);
            b ^ s[s[i as usize].wrapping_add(s[j as usize]) as usize]
        })
        .collect()
}

/// RC4 with the key XORed by 1..=19, after one plain pass (algorithms 3
/// and 5, revision 3).
fn rc4_rounds(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut out = rc4(key, data);
    for i in 1..=19u8 {
        let k: Vec<u8> = key.iter().map(|b| b ^ i).collect();
        out = rc4(&k, &out);
    }
    out
}

/// File key, /O and /U for a 128-bit RC4 revision 3 handler.
fn standard_r3(user: &[u8], owner: &[u8], p: i32, id0: &[u8]) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let mut h = md5(&pad(owner));
    for _ in 0..50 {
        h = md5(&h);
    }
    let o = rc4_rounds(&h, &pad(user));

    let mut input = pad(user);
    input.extend(&o);
    input.extend(p.to_le_bytes());
    input.extend(id0);
    let mut key = md5(&input);
    for _ in 0..50 {
        key = md5(&key);
    }

    let mut input = PAD.to_vec();
    input.extend(id0);
    let mut u = rc4_rounds(&key, &md5(&input));
    u.extend([0u8; 16]);
    (key.to_vec(), o, u)
}

fn object_key(key: &[u8], id: u32) -> Vec<u8> {
    let mut input = key.to_vec();
    input.extend(&id.to_le_bytes()[..3]);
    input.extend([0, 0]);
    md5(&input).to_vec()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}

/// A UTF-16BE text string as a hex string.
pub fn utf16(text: &str) -> String {
    let mut bytes = vec![0xFE, 0xFF];
    for unit in text.encode_utf16() {
        bytes.extend(unit.to_be_bytes());
    }
    format!("<{}>", hex(&bytes))
}

/// A document of pages with the given content streams, on Letter paper
/// (612 x 792) with Helvetica as /F1 and Times-Roman as /F2. Returns the
/// builder, the page ids and the catalog id, so tests can add more before
/// `finish`.
pub fn simple_doc(contents: &[&str]) -> (Builder, Vec<u32>, u32) {
    let mut b = Builder::new();
    let catalog = b.reserve();
    let pages = b.reserve();
    let font = b.add("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>");
    let times = b.add("<< /Type /Font /Subtype /Type1 /BaseFont /Times-Roman /Encoding /WinAnsiEncoding >>");
    let mut ids = Vec::new();
    for content in contents {
        let stream = b.add_stream("<< >>", content.as_bytes());
        ids.push(b.add(&format!(
            "<< /Type /Page /Parent {pages} 0 R /Contents {stream} 0 R \
             /Resources << /Font << /F1 {font} 0 R /F2 {times} 0 R >> >> >>"
        )));
    }
    let kids: String = ids.iter().map(|id| format!("{id} 0 R ")).collect();
    b.set(pages, &format!("<< /Type /Pages /Kids [{kids}] /Count {} /MediaBox [0 0 612 792] >>", ids.len()));
    b.set(catalog, &format!("<< /Type /Catalog /Pages {pages} 0 R >>"));
    (b, ids, catalog)
}

/// `simple_doc` finished, with the catalog as root.
pub fn simple_pdf(contents: &[&str]) -> Vec<u8> {
    let (b, _, catalog) = simple_doc(contents);
    b.finish(&format!("/Root {catalog} 0 R"))
}
