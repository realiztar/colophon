//! `META-INF/encryption.xml`: embedded-font obfuscation and DRM detection.
//!
//! Font obfuscation is part of the EPUB standard (OCF): publishers XOR the first
//! bytes of embedded fonts with a key derived from the book identifier, so the
//! font can't be trivially extracted. Reading systems must undo it to use the
//! font. It is not DRM. Any other algorithm in `encryption.xml` means real
//! encryption, i.e. DRM, which Colophon refuses to open. The one exception is
//! a Readium LCP book of the public basic test profile opened with its
//! passphrase (see [`crate::lcp`]): its resources are decrypted on read.

use std::collections::HashMap;

use sha1::{Digest, Sha1};

use crate::error::{Error, Result};

const IDPF_OBFUSCATION: &str = "http://www.idpf.org/2008/embedding";
const ADOBE_OBFUSCATION: &str = "http://ns.adobe.com/pdf/enc#RC";
const XMLENC_NS: &str = "http://www.w3.org/2001/04/xmlenc#";

/// How one resource is obfuscated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Obfuscation {
    /// IDPF: SHA-1 of the unique identifier, first 1040 bytes.
    Idpf,
    /// Adobe: 16 bytes of the identifier's UUID, first 1024 bytes.
    Adobe,
}

/// Obfuscated resources (by container path, with a leading `/`) and their keys.
#[derive(Debug, Default)]
pub(crate) struct Encryption {
    resources: HashMap<String, Obfuscation>,
    idpf_key: Option<[u8; 20]>,
    adobe_key: Option<[u8; 16]>,
    /// Resources encrypted with Readium LCP, and whether they were deflated
    /// before encryption.
    lcp_resources: HashMap<String, bool>,
    /// The content key of an LCP basic-profile book opened with its passphrase.
    lcp_key: Option<[u8; 32]>,
}

impl Encryption {
    /// Parses `encryption.xml`. Fails with [`Error::DrmProtected`] when a
    /// resource uses anything other than font obfuscation, except that with
    /// `lcp_key`, the content key of a Readium LCP book, its AES-256-CBC
    /// resources are accepted and decrypted on read.
    pub(crate) fn parse(
        xml: &str,
        unique_identifier: Option<&str>,
        identifiers: &[String],
        lcp_key: Option<[u8; 32]>,
    ) -> Result<Self> {
        let doc = roxmltree::Document::parse(xml)
            .map_err(|e| Error::Xml { path: "META-INF/encryption.xml".into(), message: e.to_string() })?;
        let mut resources = HashMap::new();
        let mut lcp_resources = HashMap::new();
        for data in doc.descendants().filter(|n| n.has_tag_name((XMLENC_NS, "EncryptedData"))) {
            let algorithm = data
                .descendants()
                .find(|n| n.has_tag_name((XMLENC_NS, "EncryptionMethod")))
                .and_then(|n| n.attribute("Algorithm"))
                .unwrap_or_default();
            let uri = data
                .descendants()
                .find(|n| n.has_tag_name((XMLENC_NS, "CipherReference")))
                .and_then(|n| n.attribute("URI"))
                .unwrap_or_default();
            let kind = match algorithm {
                IDPF_OBFUSCATION => Obfuscation::Idpf,
                ADOBE_OBFUSCATION => Obfuscation::Adobe,
                crate::lcp::AES256_CBC if lcp_key.is_some() => {
                    lcp_resources.insert(normalize_uri(uri), deflated(data));
                    continue;
                }
                other => {
                    return Err(Error::DrmProtected { scheme: describe_scheme(other) });
                }
            };
            resources.insert(normalize_uri(uri), kind);
        }

        let idpf_key = unique_identifier.map(|id| {
            let cleaned: String = id.chars().filter(|c| !matches!(c, ' ' | '\t' | '\r' | '\n')).collect();
            Sha1::digest(cleaned.as_bytes()).into()
        });
        let adobe_key = identifiers.iter().find_map(|id| adobe_key_from_identifier(id));
        Ok(Self { resources, idpf_key, adobe_key, lcp_resources, lcp_key })
    }

    /// The bytes of resource `path` as published: font obfuscation undone and,
    /// in an LCP book opened with its passphrase, decrypted.
    pub(crate) fn decode(&self, path: &str, mut bytes: Vec<u8>) -> Result<Vec<u8>> {
        if let (Some(&deflated), Some(key)) = (self.lcp_resources.get(path), &self.lcp_key) {
            return crate::lcp::decrypt_resource(key, &bytes, deflated)
                .ok_or_else(|| Error::Invalid(format!("could not decrypt {path}")));
        }
        self.deobfuscate(path, &mut bytes);
        Ok(bytes)
    }

    /// Undoes obfuscation in place if `path` is an obfuscated resource.
    pub(crate) fn deobfuscate(&self, path: &str, bytes: &mut [u8]) {
        match self.resources.get(path) {
            Some(Obfuscation::Idpf) => {
                if let Some(key) = &self.idpf_key {
                    xor_prefix(bytes, key, 1040);
                }
            }
            Some(Obfuscation::Adobe) => {
                if let Some(key) = &self.adobe_key {
                    xor_prefix(bytes, key, 1024);
                }
            }
            None => {}
        }
    }

    #[cfg(test)]
    pub(crate) fn obfuscation_of(&self, path: &str) -> Option<Obfuscation> {
        self.resources.get(path).copied()
    }
}

/// Whether an `EncryptedData` declares its resource deflated before encryption
/// (`<Compression Method="8"/>`, as LCP does for text).
fn deflated(data: roxmltree::Node<'_, '_>) -> bool {
    data.descendants().any(|n| n.tag_name().name() == "Compression" && n.attribute("Method") == Some("8"))
}

fn xor_prefix(bytes: &mut [u8], key: &[u8], len: usize) {
    for (i, b) in bytes.iter_mut().take(len).enumerate() {
        *b ^= key[i % key.len()];
    }
}

/// Adobe's key: the 16 bytes of the `urn:uuid:` identifier.
fn adobe_key_from_identifier(id: &str) -> Option<[u8; 16]> {
    let hex: String = id.trim().trim_start_matches("urn:uuid:").chars().filter(|c| *c != '-').collect();
    if hex.len() != 32 {
        return None;
    }
    let mut key = [0u8; 16];
    for (i, chunk) in hex.as_bytes().chunks(2).enumerate() {
        key[i] = u8::from_str_radix(std::str::from_utf8(chunk).ok()?, 16).ok()?;
    }
    Some(key)
}

/// Container-relative URI → our path form (leading `/`, percent-decoded).
fn normalize_uri(uri: &str) -> String {
    let decoded = percent_decode(uri);
    if decoded.starts_with('/') { decoded } else { format!("/{decoded}") }
}

pub(crate) fn percent_decode(s: &str) -> String {
    fn hex(b: u8) -> Option<u8> {
        (b as char).to_digit(16).map(|d| d as u8)
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push(hi << 4 | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

fn describe_scheme(algorithm: &str) -> String {
    if algorithm.is_empty() { "unknown encryption".into() } else { algorithm.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENCRYPTION_XML: &str = r#"<?xml version="1.0"?>
<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container"
            xmlns:enc="http://www.w3.org/2001/04/xmlenc#">
  <enc:EncryptedData>
    <enc:EncryptionMethod Algorithm="http://www.idpf.org/2008/embedding"/>
    <enc:CipherData><enc:CipherReference URI="OEBPS/fonts/Some%20Font.otf"/></enc:CipherData>
  </enc:EncryptedData>
</encryption>"#;

    #[test]
    fn idpf_obfuscation_round_trips() {
        let enc = Encryption::parse(ENCRYPTION_XML, Some(" urn:uuid:1234 \n"), &[], None).unwrap();
        assert_eq!(enc.obfuscation_of("/OEBPS/fonts/Some Font.otf"), Some(Obfuscation::Idpf));
        let original: Vec<u8> = (0..3000u32).map(|i| (i % 251) as u8).collect();
        let mut data = original.clone();
        enc.deobfuscate("/OEBPS/fonts/Some Font.otf", &mut data); // obfuscate
        assert_ne!(data[..1040], original[..1040]);
        assert_eq!(data[1040..], original[1040..]);
        enc.deobfuscate("/OEBPS/fonts/Some Font.otf", &mut data); // and back
        assert_eq!(data, original);
    }

    #[test]
    fn idpf_key_ignores_whitespace_in_identifier() {
        let a = Encryption::parse(ENCRYPTION_XML, Some("urn:uuid:1234"), &[], None).unwrap();
        let b = Encryption::parse(ENCRYPTION_XML, Some(" urn:uuid:\t1234\n"), &[], None).unwrap();
        assert_eq!(a.idpf_key, b.idpf_key);
    }

    #[test]
    fn adobe_key_comes_from_uuid() {
        let key = adobe_key_from_identifier("urn:uuid:0a1b2c3d-4e5f-6071-8293-a4b5c6d7e8f9").unwrap();
        assert_eq!(key[0], 0x0a);
        assert_eq!(key[15], 0xf9);
        assert!(adobe_key_from_identifier("isbn:978").is_none());
    }

    #[test]
    fn real_encryption_is_reported_as_drm() {
        let xml = ENCRYPTION_XML
            .replace("http://www.idpf.org/2008/embedding", "http://www.w3.org/2001/04/xmlenc#aes128-cbc");
        let err = Encryption::parse(&xml, Some("id"), &[], None).unwrap_err();
        assert!(matches!(err, Error::DrmProtected { .. }));
    }
}
