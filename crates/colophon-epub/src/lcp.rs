//! Readium LCP: the license of a protected book, to explain it to the reader,
//! and the public basic test profile.
//!
//! LCP is DRM, and Colophon does not remove DRM: [`Book::open`] refuses LCP
//! books with [`Error::DrmProtected`]. [`lcp_license`] reads what the app can
//! show instead: the passphrase hint and the bookseller's links. Books of the
//! production profiles open only in LCP-certified reading apps and stay closed
//! here. The basic profile is a public profile for testing LCP software; only
//! books of that profile are decrypted ([`Book::open_lcp`]), with the reader's
//! own passphrase.

use std::fs::File;
use std::io::{Cursor, Read, Seek};
use std::path::Path;

use aes::Aes256;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockModeDecrypt, KeyIvInit};
use rbook::Epub;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::book::{Book, SharedBytes, invalid};
use crate::error::{Error, Result};

/// The public LCP profile for testing, the only one Colophon opens.
pub const BASIC_PROFILE: &str = "http://readium.org/lcp/basic-profile";
pub(crate) const LICENSE_PATH: &str = "/META-INF/license.lcpl";
/// How LCP encrypts keys and resources (the IV is the first 16 bytes).
pub(crate) const AES256_CBC: &str = "http://www.w3.org/2001/04/xmlenc#aes256-cbc";
/// How the basic profile derives the user key from the passphrase.
const SHA256: &str = "http://www.w3.org/2001/04/xmlenc#sha256";

/// What an LCP license tells the reader.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LcpLicense {
    pub id: String,
    /// Who issued the license (a bookseller or library), as a URI.
    pub provider: String,
    /// When it was issued (RFC 3339).
    pub issued: String,
    /// The encryption profile: [`BASIC_PROFILE`], or a production profile
    /// (`http://readium.org/lcp/profile-1.0`…) for certified apps only.
    pub profile: String,
    /// The bookseller's hint for the passphrase.
    pub text_hint: String,
    /// A page where the reader can recover the passphrase.
    pub hint_url: Option<String>,
    /// Where the protected publication can be downloaded.
    pub publication_url: Option<String>,
    /// The license status document (returns, renewals).
    pub status_url: Option<String>,
}

impl LcpLicense {
    /// Parses a license document (`license.lcpl`, JSON).
    pub fn parse(json: &[u8]) -> Option<Self> {
        let license: Value = serde_json::from_slice(json).ok()?;
        let encryption = license.get("encryption")?;
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        Some(Self {
            id: license.get("id")?.as_str()?.to_string(),
            provider: text(&license["provider"]),
            issued: text(&license["issued"]),
            profile: text(&encryption["profile"]),
            text_hint: text(&encryption["user_key"]["text_hint"]),
            hint_url: link(&license, "hint"),
            publication_url: link(&license, "publication"),
            status_url: link(&license, "status"),
        })
    }

    /// Whether the license uses the basic test profile, which
    /// [`Book::open_lcp`] opens.
    pub fn is_basic_profile(&self) -> bool {
        self.profile == BASIC_PROFILE
    }
}

/// The `href` of the license link with relation `rel`.
fn link(license: &Value, rel: &str) -> Option<String> {
    let has_rel = |link: &&Value| match &link["rel"] {
        Value::Array(rels) => rels.iter().any(|r| r.as_str() == Some(rel)),
        other => other.as_str() == Some(rel),
    };
    license["links"].as_array()?.iter().find(has_rel)?["href"].as_str().map(str::to_string)
}

/// The Readium LCP license of a book: of an `.epub` (its
/// `META-INF/license.lcpl`), an unzipped EPUB directory, or a standalone
/// `.lcpl` file. `None` when there is none or it can't be read.
pub fn lcp_license(path: impl AsRef<Path>) -> Option<LcpLicense> {
    let path = path.as_ref();
    let json = if path.is_dir() {
        std::fs::read(path.join("META-INF").join("license.lcpl")).ok()?
    } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lcpl")) {
        std::fs::read(path).ok()?
    } else {
        license_in_zip(File::open(path).ok()?)?
    };
    LcpLicense::parse(&json)
}

/// [`lcp_license`] for an EPUB, or a license document, held in memory.
pub fn lcp_license_from_bytes(bytes: &[u8]) -> Option<LcpLicense> {
    if bytes.trim_ascii_start().starts_with(b"{") {
        return LcpLicense::parse(bytes);
    }
    LcpLicense::parse(&license_in_zip(Cursor::new(bytes))?)
}

fn license_in_zip(reader: impl Read + Seek) -> Option<Vec<u8>> {
    let mut zip = zip::ZipArchive::new(reader).ok()?;
    let mut file = zip.by_name(LICENSE_PATH.trim_start_matches('/')).ok()?;
    let mut json = Vec::new();
    file.read_to_end(&mut json).ok()?;
    Some(json)
}

impl Book {
    /// Opens a book protected with Readium LCP's basic test profile, with the
    /// reader's passphrase. A book without an LCP license opens as with
    /// [`Book::open`].
    ///
    /// Fails with [`Error::WrongPassphrase`] when the passphrase doesn't match,
    /// and with [`Error::DrmProtected`] for any other LCP profile: those books
    /// open only in LCP-certified reading apps.
    pub fn open_lcp(path: impl AsRef<Path>, passphrase: &str) -> Result<Self> {
        let path = path.as_ref();
        // Without the navigation documents, which may be encrypted: see `Book::build`.
        let epub = Epub::options().skip_toc(true).open(path).map_err(invalid)?;
        match content_key(&epub, passphrase)? {
            Some(key) => Self::build(epub, Some(key)),
            None => Self::open(path),
        }
    }

    /// [`Book::open_lcp`] for an EPUB held in memory.
    pub fn from_bytes_lcp(bytes: Vec<u8>, passphrase: &str) -> Result<Self> {
        let bytes = SharedBytes::new(bytes);
        let epub = Epub::options().skip_toc(true).read(Cursor::new(bytes.clone())).map_err(invalid)?;
        match content_key(&epub, passphrase)? {
            Some(key) => Self::build(epub, Some(key)),
            None => Self::from_shared_bytes(bytes),
        }
    }
}

/// The content key of an LCP book, from its license and the reader's
/// passphrase. `None` for a book without a license.
fn content_key(epub: &Epub, passphrase: &str) -> Result<Option<[u8; 32]>> {
    if !epub.contains_resource(LICENSE_PATH) {
        return Ok(None);
    }
    let json = epub.read_resource_bytes(LICENSE_PATH).map_err(invalid)?;
    let keys =
        LicenseKeys::parse(&json).ok_or_else(|| Error::Invalid("unreadable Readium LCP license".into()))?;
    keys.content_key(passphrase).map(Some)
}

/// What decrypting needs from a license.
struct LicenseKeys {
    id: String,
    profile: String,
    user_key_algorithm: String,
    /// The license id encrypted with the user key.
    key_check: Vec<u8>,
    content_key_algorithm: String,
    /// The content key encrypted with the user key.
    encrypted_content_key: Vec<u8>,
}

impl LicenseKeys {
    fn parse(json: &[u8]) -> Option<Self> {
        let license: Value = serde_json::from_slice(json).ok()?;
        let encryption = license.get("encryption")?;
        let text = |value: &Value| value.as_str().map(str::to_string);
        let base64 = |value: &Value| BASE64.decode(value.as_str()?.trim()).ok();
        Some(Self {
            id: text(&license["id"])?,
            profile: text(&encryption["profile"])?,
            user_key_algorithm: text(&encryption["user_key"]["algorithm"]).unwrap_or_default(),
            key_check: base64(&encryption["user_key"]["key_check"])?,
            content_key_algorithm: text(&encryption["content_key"]["algorithm"]).unwrap_or_default(),
            encrypted_content_key: base64(&encryption["content_key"]["encrypted_value"])?,
        })
    }

    fn content_key(&self, passphrase: &str) -> Result<[u8; 32]> {
        if self.profile != BASIC_PROFILE {
            return Err(Error::DrmProtected {
                scheme: format!(
                    "Readium LCP, profile {}: it opens only in an LCP-certified reading app",
                    self.profile
                ),
            });
        }
        if self.user_key_algorithm != SHA256 || self.content_key_algorithm != AES256_CBC {
            return Err(Error::Invalid("unsupported algorithms in the Readium LCP license".into()));
        }
        // In the basic profile the user key is the SHA-256 of the passphrase
        // (production profiles transform it with a secret of certified apps).
        let user_key: [u8; 32] = Sha256::digest(passphrase.as_bytes()).into();
        if decrypt(&user_key, &self.key_check).as_deref() != Some(self.id.as_bytes()) {
            return Err(Error::WrongPassphrase);
        }
        let content_key = decrypt(&user_key, &self.encrypted_content_key).ok_or(Error::WrongPassphrase)?;
        content_key.try_into().map_err(|_| Error::Invalid("the LCP content key is not 256 bits long".into()))
    }
}

/// AES-256-CBC with the IV as the first 16 bytes and PKCS#7 padding.
pub(crate) fn decrypt(key: &[u8; 32], data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 32 || !data.len().is_multiple_of(16) {
        return None;
    }
    let (iv, ciphertext) = data.split_at(16);
    let mut buffer = ciphertext.to_vec();
    let decryptor = cbc::Decryptor::<Aes256>::new_from_slices(key, iv).ok()?;
    let len = decryptor.decrypt_padded::<Pkcs7>(&mut buffer).ok()?.len();
    buffer.truncate(len);
    Some(buffer)
}

/// A resource of an LCP book: decrypted and, if it was deflated before
/// encryption, inflated.
pub(crate) fn decrypt_resource(key: &[u8; 32], data: &[u8], deflated: bool) -> Option<Vec<u8>> {
    let plain = decrypt(key, data)?;
    if !deflated {
        return Some(plain);
    }
    let mut inflated = Vec::with_capacity(plain.len() * 3);
    flate2::read::DeflateDecoder::new(plain.as_slice()).read_to_end(&mut inflated).ok()?;
    Some(inflated)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use cbc::cipher::BlockModeEncrypt;

    use super::*;
    use crate::testing::{epub, package, xhtml};

    const PASSPHRASE: &str = "correct horse battery staple";
    const LICENSE_ID: &str = "8f1f7c4e-6a2c-4d1e-9b0a-1c2d3e4f5a6b";
    const CONTENT_KEY: [u8; 32] = [7; 32];

    /// AES-256-CBC as LCP does it: the IV, then the padded ciphertext.
    fn encrypt(key: &[u8; 32], iv: u8, plain: &[u8]) -> Vec<u8> {
        let iv = [iv; 16];
        let mut buffer = plain.to_vec();
        buffer.resize(plain.len() + 16, 0);
        let encryptor = cbc::Encryptor::<Aes256>::new_from_slices(key, &iv).unwrap();
        let ciphertext = encryptor.encrypt_padded::<Pkcs7>(&mut buffer, plain.len()).unwrap().to_vec();
        [iv.as_slice(), &ciphertext].concat()
    }

    fn deflate(data: &[u8]) -> Vec<u8> {
        let mut encoder = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(data).unwrap();
        encoder.finish().unwrap()
    }

    fn license(profile: &str) -> String {
        let user_key: [u8; 32] = Sha256::digest(PASSPHRASE.as_bytes()).into();
        let key_check = BASE64.encode(encrypt(&user_key, 1, LICENSE_ID.as_bytes()));
        let content_key = BASE64.encode(encrypt(&user_key, 2, &CONTENT_KEY));
        format!(
            r#"{{
  "id": "{LICENSE_ID}",
  "issued": "2026-12-01T10:00:00Z",
  "provider": "https://bookseller.example",
  "encryption": {{
    "profile": "{profile}",
    "content_key": {{"algorithm": "{AES256_CBC}", "encrypted_value": "{content_key}"}},
    "user_key": {{"algorithm": "{SHA256}", "text_hint": "The usual one, lowercase", "key_check": "{key_check}"}}
  }},
  "links": [
    {{"rel": "hint", "href": "https://bookseller.example/hint", "type": "text/html"}},
    {{"rel": ["publication"], "href": "https://bookseller.example/book.epub", "type": "application/epub+zip"}},
    {{"rel": "status", "href": "https://bookseller.example/status/1", "type": "application/vnd.readium.license.status.v1.0+json"}}
  ],
  "signature": {{"algorithm": "http://www.w3.org/2001/04/xmldsig-more#ecdsa-sha256", "certificate": "", "value": ""}}
}}"#
        )
    }

    fn encrypted_data(uri: &str, compressed: bool) -> String {
        let compression = if compressed {
            r#"<enc:EncryptionProperties><enc:EncryptionProperty xmlns:ns="http://www.idpf.org/2016/encryption#compression">
        <ns:Compression Method="8" OriginalLength="100"/></enc:EncryptionProperty></enc:EncryptionProperties>"#
        } else {
            ""
        };
        format!(
            r#"<enc:EncryptedData>
    <enc:EncryptionMethod Algorithm="{AES256_CBC}"/>
    <ds:KeyInfo xmlns:ds="http://www.w3.org/2000/09/xmldsig#">
      <ds:RetrievalMethod URI="license.lcpl#/encryption/content_key" Type="http://readium.org/2014/01/lcp#EncryptedContentKey"/>
    </ds:KeyInfo>
    <enc:CipherData><enc:CipherReference URI="{uri}"/></enc:CipherData>
    {compression}
  </enc:EncryptedData>"#
        )
    }

    const NAV: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Nav</title></head>
<body><nav epub:type="toc"><ol><li><a href="c1.xhtml">Capítulo uno</a></li></ol></nav>
<nav epub:type="landmarks"><ol><li><a epub:type="bodymatter" href="c1.xhtml">Start</a></li></ol></nav></body></html>"#;

    /// A basic-profile LCP book: the nav and the chapter deflated then
    /// encrypted, a picture encrypted as is.
    fn lcp_book(profile: &str) -> Vec<u8> {
        let manifest = r#"
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>
    <item id="pic" href="pic.png" media-type="image/png"/>"#;
        let opf = package("3.0", "", manifest, r#"<spine><itemref idref="c1"/></spine>"#);
        let chapter =
            xhtml(r#"<p>¡Hola, lectora!</p><figure id="f1"><img src="pic.png" alt="A map"/></figure>"#);
        let encryption = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container" xmlns:enc="http://www.w3.org/2001/04/xmlenc#">
  {}
  {}
  {}
</encryption>"#,
            encrypted_data("OEBPS/nav.xhtml", true),
            encrypted_data("OEBPS/c1.xhtml", true),
            encrypted_data("OEBPS/pic.png", false),
        );
        let license = license(profile);
        epub(&[
            ("META-INF/license.lcpl", license.as_bytes()),
            ("META-INF/encryption.xml", encryption.as_bytes()),
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/nav.xhtml", &encrypt(&CONTENT_KEY, 3, &deflate(NAV.as_bytes()))),
            ("OEBPS/c1.xhtml", &encrypt(&CONTENT_KEY, 4, &deflate(chapter.as_bytes()))),
            ("OEBPS/pic.png", &encrypt(&CONTENT_KEY, 5, b"\x89PNG picture")),
        ])
    }

    #[test]
    fn opens_a_basic_profile_book_with_its_passphrase() {
        let book = Book::from_bytes_lcp(lcp_book(BASIC_PROFILE), PASSPHRASE).unwrap();
        assert_eq!(book.text(0).unwrap(), "¡Hola, lectora!");
        assert_eq!(book.resource("/OEBPS/pic.png").unwrap(), b"\x89PNG picture");
        assert_eq!(book.toc().len(), 1, "the encrypted nav is read decrypted");
        assert_eq!(book.toc()[0].label, "Capítulo uno");
        assert_eq!(book.landmarks()[0].kind, "bodymatter");
        assert_eq!(book.figures().len(), 1);
    }

    #[test]
    fn opens_a_basic_profile_book_from_a_file() {
        let dir = std::env::temp_dir().join(format!("colophon-lcp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("book.epub");
        std::fs::write(&path, lcp_book(BASIC_PROFILE)).unwrap();
        let opened = Book::open_lcp(&path, PASSPHRASE).map(|b| b.text(0).unwrap());
        let wrong = Book::open_lcp(&path, "nope");
        let refused = Book::open(&path);
        let license = lcp_license(&path);
        std::fs::remove_dir_all(&dir).unwrap();

        assert_eq!(opened.unwrap(), "¡Hola, lectora!");
        assert!(matches!(wrong, Err(Error::WrongPassphrase)));
        assert!(matches!(refused, Err(Error::DrmProtected { scheme }) if scheme == "Readium LCP"));
        assert_eq!(license.unwrap().id, LICENSE_ID);
    }

    #[test]
    fn wrong_passphrase_fails() {
        let error =
            Book::from_bytes_lcp(lcp_book(BASIC_PROFILE), "Correct horse battery staple").unwrap_err();
        assert!(matches!(error, Error::WrongPassphrase), "{error:?}");
    }

    #[test]
    fn plain_open_refuses_lcp_even_with_an_encrypted_nav() {
        match Book::from_bytes(lcp_book(BASIC_PROFILE)) {
            Err(Error::DrmProtected { scheme }) => assert_eq!(scheme, "Readium LCP"),
            other => panic!("expected DRM error, got {other:?}"),
        }
    }

    #[test]
    fn production_profile_needs_a_certified_app() {
        let book = lcp_book("http://readium.org/lcp/profile-1.0");
        match Book::from_bytes_lcp(book, PASSPHRASE) {
            Err(Error::DrmProtected { scheme }) => {
                assert!(scheme.contains("Readium LCP") && scheme.contains("certified"), "{scheme}");
                assert!(scheme.contains("profile-1.0"), "{scheme}");
            }
            other => panic!("expected DRM error, got {other:?}"),
        }
    }

    #[test]
    fn reads_the_license_for_the_reader() {
        let license = lcp_license_from_bytes(&lcp_book("http://readium.org/lcp/profile-1.0")).unwrap();
        assert_eq!(license.id, LICENSE_ID);
        assert_eq!(license.provider, "https://bookseller.example");
        assert_eq!(license.issued, "2026-12-01T10:00:00Z");
        assert_eq!(license.profile, "http://readium.org/lcp/profile-1.0");
        assert!(!license.is_basic_profile());
        assert_eq!(license.text_hint, "The usual one, lowercase");
        assert_eq!(license.hint_url.as_deref(), Some("https://bookseller.example/hint"));
        assert_eq!(license.publication_url.as_deref(), Some("https://bookseller.example/book.epub"));
        assert_eq!(license.status_url.as_deref(), Some("https://bookseller.example/status/1"));

        let standalone = license_for_json(&license_json());
        assert_eq!(standalone.map(|l| l.is_basic_profile()), Some(true));
        assert_eq!(lcp_license_from_bytes(&epub(&[])), None);
        assert_eq!(LcpLicense::parse(b"{\"id\": 1}"), None);
    }

    fn license_json() -> String {
        license(BASIC_PROFILE)
    }

    fn license_for_json(json: &str) -> Option<LcpLicense> {
        lcp_license_from_bytes(format!("\n  {json}").as_bytes())
    }

    #[test]
    fn book_without_license_opens_normally() {
        let opf = package(
            "3.0",
            "",
            r#"<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>"#,
            r#"<spine><itemref idref="c1"/></spine>"#,
        );
        let chapter = xhtml("<p>Free</p>");
        let book = Book::from_bytes_lcp(
            epub(&[
                ("OEBPS/content.opf", opf.as_bytes()),
                ("OEBPS/nav.xhtml", NAV.as_bytes()),
                ("OEBPS/c1.xhtml", chapter.as_bytes()),
            ]),
            "anything",
        )
        .unwrap();
        assert_eq!(book.text(0).unwrap(), "Free");
        assert_eq!(book.toc().len(), 1);
    }

    #[test]
    fn decrypts_and_inflates_resources() {
        let data = encrypt(&CONTENT_KEY, 9, &deflate(b"texto"));
        assert_eq!(decrypt_resource(&CONTENT_KEY, &data, true).as_deref(), Some(&b"texto"[..]));
        assert_eq!(decrypt(&CONTENT_KEY, &data[..20]), None);
        assert_eq!(decrypt(&[0; 32], &encrypt(&CONTENT_KEY, 9, b"x")).filter(|p| p == b"x"), None);
    }
}
