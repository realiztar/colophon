//! Piper (<https://github.com/rhasspy/piper>), a local neural voice: when the
//! `piper` program is installed and the reader has a voice model, each
//! utterance runs `piper --model <model> --output_raw`, which writes 16-bit
//! mono PCM; a [`PcmSpeaker`](super::PcmSpeaker) plays it.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::pcm::{Synthesis, SynthesisRequest, Synthesizer};
use super::{SpeechError, Voice};

/// A Piper voice: the program and a model (`.onnx`, with its `.onnx.json`
/// beside it).
#[derive(Debug, Clone)]
pub struct Piper {
    program: PathBuf,
    model: PathBuf,
    sample_rate: u32,
    language: String,
    length_scale: f32,
}

impl Piper {
    /// The `piper` on the PATH, with `model`.
    pub fn new(model: impl Into<PathBuf>) -> Result<Piper, SpeechError> {
        let program =
            Piper::find().ok_or_else(|| SpeechError::Unavailable("piper is not installed".into()))?;
        Piper::with_program(program, model)
    }

    /// `program` (a Piper executable) with `model`.
    pub fn with_program(
        program: impl Into<PathBuf>,
        model: impl Into<PathBuf>,
    ) -> Result<Piper, SpeechError> {
        let model = model.into();
        if !model.is_file() {
            return Err(SpeechError::Unavailable(format!("no Piper model at {}", model.display())));
        }
        let mut config = model.clone().into_os_string();
        config.push(".json");
        let config = std::fs::read(&config).ok().and_then(|data| serde_json::from_slice(&data).ok());
        let (sample_rate, language, length_scale) = read_config(config.as_ref());
        Ok(Piper { program: program.into(), model, sample_rate, language, length_scale })
    }

    /// `piper` (`piper.exe` on Windows) on the PATH.
    pub fn find() -> Option<PathBuf> {
        let name = if cfg!(windows) { "piper.exe" } else { "piper" };
        std::env::split_paths(&std::env::var_os("PATH")?)
            .map(|dir| dir.join(name))
            .find(|path| path.is_file())
    }

    pub fn model(&self) -> &Path {
        &self.model
    }

    /// The model's language (BCP 47, "es-ES"), from its configuration.
    pub fn language(&self) -> &str {
        &self.language
    }

    /// The arguments for one utterance.
    fn arguments(&self, rate: f32) -> Vec<String> {
        let length_scale = self.length_scale / rate.clamp(0.5, 3.0);
        vec![
            "--model".into(),
            self.model.to_string_lossy().into_owned(),
            "--output_raw".into(),
            "--length_scale".into(),
            format!("{length_scale:.3}"),
        ]
    }
}

/// Sample rate, language and length scale from a model's configuration.
fn read_config(config: Option<&serde_json::Value>) -> (u32, String, f32) {
    let Some(config) = config else { return (22_050, String::new(), 1.0) };
    let rate =
        config.pointer("/audio/sample_rate").and_then(|v| v.as_u64()).and_then(|r| u32::try_from(r).ok());
    let language = config
        .pointer("/language/code")
        .or_else(|| config.pointer("/espeak/voice"))
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .replace('_', "-");
    let scale = config.pointer("/inference/length_scale").and_then(|v| v.as_f64()).filter(|s| *s > 0.0);
    (rate.filter(|r| *r > 0).unwrap_or(22_050), language, scale.unwrap_or(1.0) as f32)
}

impl Synthesizer for Piper {
    fn voices(&mut self) -> Result<Vec<Voice>, SpeechError> {
        let name = self.model.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        Ok(vec![Voice { id: name.clone(), name, language: self.language.clone(), local: true }])
    }

    fn synthesize(&mut self, request: &SynthesisRequest<'_>) -> Result<Synthesis, SpeechError> {
        let mut command = Command::new(&self.program);
        command
            .args(self.arguments(request.rate))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // CREATE_NO_WINDOW: no console flashing up.
            command.creation_flags(0x0800_0000);
        }
        let mut child = command.spawn().map_err(|e| SpeechError::Unavailable(format!("piper: {e}")))?;
        // One line is one utterance for Piper.
        let line: String = request.text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        if let Some(mut stdin) = child.stdin.take() {
            let _ = writeln!(stdin, "{line}");
        }
        let output = child.wait_with_output().map_err(|e| SpeechError::Failed(format!("piper: {e}")))?;
        if !output.status.success() {
            let message = String::from_utf8_lossy(&output.stderr);
            let last = message.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or_default();
            return Err(SpeechError::Failed(format!("piper failed ({}): {last}", output.status)));
        }
        let samples = output
            .stdout
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&b| f32::from(i16::from_le_bytes(b)) / 32768.0)
            .collect();
        Ok(Synthesis { samples, sample_rate: self.sample_rate, channels: 1, words: None })
    }

    fn applies_rate(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_model_configuration() {
        let config = serde_json::json!({
            "audio": { "sample_rate": 16000, "quality": "low" },
            "espeak": { "voice": "es" },
            "language": { "code": "es_ES" },
            "inference": { "noise_scale": 0.667, "length_scale": 1.2, "noise_w": 0.8 }
        });
        assert_eq!(read_config(Some(&config)), (16_000, "es-ES".to_string(), 1.2));
        let old = serde_json::json!({ "audio": { "sample_rate": 22050 }, "espeak": { "voice": "en-us" } });
        assert_eq!(read_config(Some(&old)), (22_050, "en-us".to_string(), 1.0));
        assert_eq!(read_config(None), (22_050, String::new(), 1.0));
    }

    #[test]
    fn the_rate_shortens_the_length() {
        let dir = tempfile::tempdir().unwrap();
        let model = dir.path().join("es_ES-voz-low.onnx");
        std::fs::write(&model, b"model").unwrap();
        std::fs::write(dir.path().join("es_ES-voz-low.onnx.json"), br#"{"inference":{"length_scale":1.5}}"#)
            .unwrap();
        let piper = Piper::with_program("piper", &model).unwrap();
        let args = piper.arguments(2.0);
        assert_eq!(args[0], "--model");
        assert_eq!(args[2..], ["--output_raw", "--length_scale", "0.750"]);
        assert!(Piper::with_program("piper", dir.path().join("missing.onnx")).is_err());
    }

    /// A fake `piper` that answers with three samples and keeps its
    /// arguments and input.
    #[cfg(unix)]
    #[test]
    fn runs_piper_and_reads_its_samples() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let model = dir.path().join("voz.onnx");
        std::fs::write(&model, b"model").unwrap();
        std::fs::write(
            dir.path().join("voz.onnx.json"),
            br#"{"audio":{"sample_rate":16000},"language":{"code":"es_MX"}}"#,
        )
        .unwrap();
        let log = dir.path().join("log");
        let script = dir.path().join("piper");
        let body = format!(
            "#!/bin/sh\necho \"$@\" > '{log}'\ncat >> '{log}'\nprintf '\\000\\100\\000\\300\\377\\177'\n",
            log = log.display()
        );
        std::fs::write(&script, body).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut piper = Piper::with_program(&script, &model).unwrap();
        assert_eq!(piper.voices().unwrap()[0].language, "es-MX");
        let request =
            SynthesisRequest { text: "Hola,\nmundo.", lang: None, voice: None, rate: 1.0, pitch: 1.0 };
        // Another test's fork can hold the new script open for a moment
        // ("text file busy"): try again.
        let mut result = piper.synthesize(&request);
        for _ in 0..50 {
            if !matches!(&result, Err(e) if e.to_string().contains("busy")) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
            result = piper.synthesize(&request);
        }
        let synthesis = result.unwrap();
        assert_eq!(synthesis.sample_rate, 16_000);
        assert_eq!(synthesis.samples, [0.5, -0.5, 32767.0 / 32768.0]);
        let log = std::fs::read_to_string(&log).unwrap();
        assert_eq!(
            log,
            format!("--model {} --output_raw --length_scale 1.000\nHola, mundo.\n", model.display())
        );
    }

    #[cfg(unix)]
    #[test]
    fn reports_piper_failing() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let model = dir.path().join("voz.onnx");
        std::fs::write(&model, b"model").unwrap();
        let script = dir.path().join("piper");
        std::fs::write(&script, "#!/bin/sh\ncat > /dev/null\necho 'Unable to load model' >&2\nexit 3\n")
            .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut piper = Piper::with_program(&script, &model).unwrap();
        let request = SynthesisRequest { text: "Hola", lang: None, voice: None, rate: 1.0, pitch: 1.0 };
        let mut result = piper.synthesize(&request);
        for _ in 0..50 {
            if !matches!(&result, Err(e) if e.to_string().contains("busy")) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
            result = piper.synthesize(&request);
        }
        let error = result.unwrap_err().to_string();
        assert!(error.contains("Unable to load model"), "{error}");
    }
}
