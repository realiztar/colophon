//! The two neural networks ocrs runs, and fetching them.
//!
//! They don't ship with the app: they are about 12 MB and only readers of
//! scanned PDFs need them. [`download_models`] fetches them once, when the
//! reader agrees, from where the ocrs project publishes them (the same
//! files its command-line tool downloads). Each file's size and SHA-256 are
//! pinned here; a file that doesn't match is thrown away, never loaded.
//!
//! The ocrs authors say these URLs may not last. If they go, host a copy
//! (the license allows it, with attribution) and change the URLs: the
//! hashes keep guarding the files.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::error::{Error, Result};

/// A model file: where it comes from and what it must be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelFile {
    /// Its name in the models folder.
    pub name: &'static str,
    pub url: &'static str,
    /// In bytes.
    pub size: u64,
    /// SHA-256 of the file, in lowercase hex.
    pub sha256: &'static str,
}

/// Finds the words on a page: a segmentation network that marks the pixels
/// that are text. Trained by the ocrs project on Google's HierText dataset;
/// CC BY-SA 4.0.
pub const DETECTION_MODEL: ModelFile = ModelFile {
    name: "text-detection.onnx",
    url: "https://ocrs-models.s3-accelerate.amazonaws.com/text-detection.onnx",
    size: 2_499_479,
    sha256: "a917b23dbd9524b465df7e922641b3ff2981623df4ded5a0234004ef2fee7cfe",
};

/// Reads the characters of a line: a CRNN that turns a line image into a
/// sequence of characters. Same origin and license as the detection model.
pub const RECOGNITION_MODEL: ModelFile = ModelFile {
    name: "text-recognition.onnx",
    url: "https://ocrs-models.s3-accelerate.amazonaws.com/text-recognition.onnx",
    size: 9_713_177,
    sha256: "86c145c2edb96c8caed5b1ebb8f44d706408922211451c309c625157dd6061c5",
};

/// Both models.
pub const MODELS: [ModelFile; 2] = [DETECTION_MODEL, RECOGNITION_MODEL];

/// Bytes [`download_models`] fetches when nothing is there yet (about
/// 11.6 MiB), to tell the reader before asking.
pub const DOWNLOAD_SIZE: u64 = DETECTION_MODEL.size + RECOGNITION_MODEL.size;

/// How to credit the models where the app lists what it uses.
pub const MODELS_ATTRIBUTION: &str = "Ocrs models (https://github.com/robertknight/ocrs-models), \
     trained on the HierText dataset by Google Research. Licensed under CC BY-SA 4.0.";

/// How far [`download_models`] has got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    /// Bytes downloaded so far over both files, counting those already
    /// there.
    pub done: u64,
    /// Bytes in all: [`DOWNLOAD_SIZE`].
    pub total: u64,
}

impl Progress {
    /// From 0 to 1.
    pub fn fraction(&self) -> f32 {
        if self.total == 0 { 1.0 } else { (self.done as f64 / self.total as f64).min(1.0) as f32 }
    }
}

/// Whether both models are in `dir`, with the right sizes. Cheap enough to
/// call when a menu opens: it reads no file. Files only get their final
/// name once their SHA-256 has been checked, so a file there with the right
/// size is a checked one.
pub fn models_present(dir: &Path) -> bool {
    MODELS.iter().all(|model| {
        fs::metadata(dir.join(model.name)).is_ok_and(|meta| meta.is_file() && meta.len() == model.size)
    })
}

/// Downloads the models into `dir` (created if needed), skipping any that
/// is already there and intact. Blocks until done: call it from a
/// background thread, and only once the reader has agreed, since this is
/// the only thing in the crate that goes on the network.
///
/// `progress` is called as data arrives (every few kilobytes); returning
/// `false` stops the download with [`Error::Cancelled`]. Each file is
/// written to `<name>.part`, checked against its pinned size and SHA-256,
/// then renamed, so a broken or cancelled download never leaves a file
/// that looks complete; the next call starts that file over.
///
/// HTTPS goes through rustls with Mozilla's root certificates, through the
/// proxy named by `HTTPS_PROXY` or `ALL_PROXY` if one is set. If
/// `SSL_CERT_FILE` names a PEM file, its certificates are trusted instead
/// of Mozilla's: networks that inspect HTTPS (some workplaces and schools)
/// need theirs.
pub fn download_models(dir: &Path, mut progress: impl FnMut(Progress) -> bool) -> Result<()> {
    fs::create_dir_all(dir)?;
    let agent = agent();
    let mut before = 0;
    for model in &MODELS {
        let path = dir.join(model.name);
        if !is_intact(&path, model) {
            log::info!("ocr: downloading {}", model.url);
            let response = agent.get(model.url).call().map_err(|e| download_error(model, e))?;
            let body = response.into_body().into_reader();
            save(body, model, &path, |n| progress(Progress { done: before + n, total: DOWNLOAD_SIZE }))?;
        }
        before += model.size;
        if !progress(Progress { done: before, total: DOWNLOAD_SIZE }) {
            return Err(Error::Cancelled);
        }
    }
    Ok(())
}

/// Whether the file at `path` is the model, checked byte by byte.
fn is_intact(path: &Path, model: &ModelFile) -> bool {
    let Ok(file) = File::open(path) else { return false };
    if !file.metadata().is_ok_and(|meta| meta.len() == model.size) {
        return false;
    }
    let mut hasher = Sha256::new();
    io::copy(&mut io::BufReader::new(file), &mut hasher).is_ok() && hex(&hasher.finalize()) == model.sha256
}

/// Writes what `reader` gives to `path`, by way of `<path>.part`, keeping
/// it only if it has the model's size and SHA-256. `progress` gets the
/// bytes so far and says whether to go on.
fn save(
    mut reader: impl Read,
    model: &ModelFile,
    path: &Path,
    mut progress: impl FnMut(u64) -> bool,
) -> Result<()> {
    let mut part_name = path.as_os_str().to_owned();
    part_name.push(".part");
    let part = Path::new(&part_name);
    let result = (|| {
        let mut file = File::create(part)?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0; 64 * 1024];
        let mut done = 0u64;
        loop {
            let n = match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(download_error(model, e)),
            };
            done += n as u64;
            if done > model.size {
                return Err(download_error(model, format!("more than the expected {} bytes", model.size)));
            }
            hasher.update(&buf[..n]);
            file.write_all(&buf[..n])?;
            if !progress(done) {
                return Err(Error::Cancelled);
            }
        }
        if done != model.size {
            return Err(download_error(model, format!("{done} bytes of {}", model.size)));
        }
        let actual = hex(&hasher.finalize());
        if actual != model.sha256 {
            return Err(Error::Checksum { file: model.name, actual });
        }
        file.sync_all()?;
        Ok(())
    })();
    match result {
        Ok(()) => Ok(fs::rename(part, path)?),
        Err(e) => {
            let _ = fs::remove_file(part);
            Err(e)
        }
    }
}

fn download_error(model: &ModelFile, message: impl ToString) -> Error {
    Error::Download { file: model.name, message: message.to_string() }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// An HTTP client for the download. Generous timeouts for slow mobile
/// connections, but a connection that stops sending for 30 seconds fails
/// rather than hanging.
fn agent() -> ureq::Agent {
    let mut config = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(30)))
        .user_agent("Colophon");
    if let Some(roots) = roots_from_env() {
        config = config.tls_config(ureq::tls::TlsConfig::builder().root_certs(roots).build());
    }
    config.build().into()
}

/// The certificates in the PEM file `SSL_CERT_FILE` names, if it is set
/// and holds any.
fn roots_from_env() -> Option<ureq::tls::RootCerts> {
    let path = std::env::var_os("SSL_CERT_FILE")?;
    let pem = fs::read(&path).ok()?;
    let certs: Vec<_> = ureq::tls::parse_pem(&pem)
        .filter_map(|item| match item {
            Ok(ureq::tls::PemItem::Certificate(cert)) => Some(cert),
            _ => None,
        })
        .collect();
    log::debug!("ocr: {} root certificates from {}", certs.len(), Path::new(&path).display());
    (!certs.is_empty()).then(|| ureq::tls::RootCerts::new_with_certs(&certs))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up model whose content is `data`.
    fn fake_model(data: &[u8]) -> ModelFile {
        let sha256 = hex(&Sha256::digest(data)).leak();
        ModelFile {
            name: "fake.onnx",
            url: "https://example.invalid/fake.onnx",
            size: data.len() as u64,
            sha256,
        }
    }

    #[test]
    fn pinned_hashes_look_right() {
        for model in MODELS {
            assert_eq!(model.sha256.len(), 64);
            assert!(model.sha256.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
            assert!(model.url.ends_with(model.name));
        }
        assert_eq!(DOWNLOAD_SIZE, 12_212_656);
    }

    #[test]
    fn progress_fraction() {
        assert_eq!(Progress { done: 0, total: 0 }.fraction(), 1.0);
        assert_eq!(Progress { done: 25, total: 100 }.fraction(), 0.25);
    }

    #[test]
    fn present_only_with_the_right_sizes() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!models_present(dir.path()));
        assert!(!models_present(&dir.path().join("missing")));
        for model in MODELS {
            File::create(dir.path().join(model.name)).unwrap().set_len(model.size).unwrap();
        }
        assert!(models_present(dir.path()));
        File::create(dir.path().join(DETECTION_MODEL.name)).unwrap().set_len(10).unwrap();
        assert!(!models_present(dir.path()));
    }

    #[test]
    fn saves_a_good_file_through_a_part_file() {
        let dir = tempfile::tempdir().unwrap();
        let data = vec![7u8; 200_000];
        let model = fake_model(&data);
        let path = dir.path().join(model.name);
        let mut seen = Vec::new();
        save(&data[..], &model, &path, |n| {
            seen.push(n);
            true
        })
        .unwrap();
        assert_eq!(fs::read(&path).unwrap(), data);
        assert!(is_intact(&path, &model));
        assert!(!dir.path().join("fake.onnx.part").exists());
        assert_eq!(seen.last(), Some(&200_000));
        assert!(seen.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn a_wrong_file_is_not_kept() {
        let dir = tempfile::tempdir().unwrap();
        let model = fake_model(b"the real model");
        let path = dir.path().join(model.name);
        // Same size, other bytes.
        let err = save(&b"the fake model"[..], &model, &path, |_| true).unwrap_err();
        assert!(matches!(err, Error::Checksum { .. }), "{err}");
        // Cut short, and too long.
        let err = save(&b"the real"[..], &model, &path, |_| true).unwrap_err();
        assert!(matches!(err, Error::Download { .. }), "{err}");
        let err = save(&b"the real model, and more"[..], &model, &path, |_| true).unwrap_err();
        assert!(matches!(err, Error::Download { .. }), "{err}");
        assert!(!path.exists());
        assert!(!dir.path().join("fake.onnx.part").exists());
    }

    #[test]
    fn cancelling_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let data = vec![1u8; 300_000];
        let model = fake_model(&data);
        let path = dir.path().join(model.name);
        let err = save(&data[..], &model, &path, |n| n < 100_000).unwrap_err();
        assert!(matches!(err, Error::Cancelled));
        assert!(!path.exists());
        assert!(!dir.path().join("fake.onnx.part").exists());
    }

    #[test]
    fn a_damaged_model_is_not_intact() {
        let dir = tempfile::tempdir().unwrap();
        let model = fake_model(b"model bytes");
        let path = dir.path().join(model.name);
        fs::write(&path, b"model bytez").unwrap();
        assert!(!is_intact(&path, &model));
        fs::write(&path, b"model bytes").unwrap();
        assert!(is_intact(&path, &model));
    }
}
