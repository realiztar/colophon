//! Voices from an OpenAI-compatible speech service (`POST /v1/audio/speech`)
//! with the reader's own key. A request is made only when the app speaks
//! with a [`CloudVoice`] (or calls [`synthesize_cloud`]); nothing here
//! connects by itself.

use std::time::Duration;

use super::pcm::{Synthesis, SynthesisRequest, Synthesizer};
use super::{SpeechError, Voice};

/// What the service sends back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CloudFormat {
    #[default]
    Mp3,
    /// Ogg Opus; needs the `opus` feature.
    Opus,
    Wav,
    /// Raw 16-bit mono PCM at 24 kHz, as OpenAI sends it.
    Pcm,
}

impl CloudFormat {
    fn name(self) -> &'static str {
        match self {
            CloudFormat::Mp3 => "mp3",
            CloudFormat::Opus => "opus",
            CloudFormat::Wav => "wav",
            CloudFormat::Pcm => "pcm",
        }
    }
}

/// A service and voice: OpenAI's, or another with the same API.
#[derive(Clone, PartialEq)]
pub struct CloudVoice {
    /// Up to and including the version: `https://api.openai.com/v1`.
    pub base_url: String,
    /// Sent as `Authorization: Bearer`; empty for none (a local server).
    pub api_key: String,
    /// "gpt-4o-mini-tts", "tts-1"...
    pub model: String,
    /// "alloy", "nova"...
    pub voice: String,
    pub format: CloudFormat,
}

impl std::fmt::Debug for CloudVoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CloudVoice")
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("voice", &self.voice)
            .field("format", &self.format)
            .finish_non_exhaustive()
    }
}

impl CloudVoice {
    pub fn new(
        base_url: impl Into<String>,
        api_key: impl Into<String>,
        model: impl Into<String>,
        voice: impl Into<String>,
    ) -> CloudVoice {
        CloudVoice {
            base_url: base_url.into(),
            api_key: api_key.into(),
            model: model.into(),
            voice: voice.into(),
            format: CloudFormat::default(),
        }
    }

    fn endpoint(&self) -> String {
        let base = self.base_url.trim().trim_end_matches('/');
        if base.ends_with("/audio/speech") { base.to_string() } else { format!("{base}/audio/speech") }
    }

    fn body(&self, text: &str, voice: Option<&str>) -> String {
        serde_json::json!({
            "model": self.model,
            "input": text,
            "voice": voice.unwrap_or(&self.voice),
            "response_format": self.format.name(),
        })
        .to_string()
    }
}

/// Asks the service for `text` spoken (with `voice`, or the configured
/// one). Blocks until the audio has come.
pub fn synthesize_cloud(voice: &CloudVoice, text: &str) -> Result<Synthesis, SpeechError> {
    fetch(voice, text, None)
}

fn fetch(voice: &CloudVoice, text: &str, choice: Option<&str>) -> Result<Synthesis, SpeechError> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(90)))
        .user_agent("Colophon")
        .build()
        .into();
    let mut request = agent.post(&voice.endpoint()).header("content-type", "application/json");
    if !voice.api_key.is_empty() {
        request = request.header("authorization", &format!("Bearer {}", voice.api_key));
    }
    let response = request
        .send(voice.body(text, choice))
        .map_err(|e| SpeechError::Unavailable(format!("speech service: {e}")))?;
    let status = response.status().as_u16();
    let mut body = response.into_body();
    if status >= 400 {
        let text = body.read_to_string().unwrap_or_default();
        return Err(SpeechError::Failed(error_message(status, &text)));
    }
    let bytes = body
        .with_config()
        .limit(256 << 20)
        .read_to_vec()
        .map_err(|e| SpeechError::Failed(format!("speech service: {e}")))?;
    decode(bytes, voice.format)
}

/// The service's own message, if it sent one.
fn error_message(status: u16, body: &str) -> String {
    let message = serde_json::from_str::<serde_json::Value>(body).ok().and_then(|json| {
        let message =
            json.pointer("/error/message").or_else(|| json.get("detail")).or_else(|| json.get("message"))?;
        Some(message.as_str().map_or_else(|| message.to_string(), str::to_string))
    });
    match message {
        Some(message) => format!("speech service ({status}): {message}"),
        None if status == 401 || status == 403 => format!("speech service ({status}): the key was refused"),
        None => format!("speech service: error {status}"),
    }
}

fn decode(bytes: Vec<u8>, format: CloudFormat) -> Result<Synthesis, SpeechError> {
    if format == CloudFormat::Pcm {
        let samples =
            bytes.as_chunks::<2>().0.iter().map(|&b| f32::from(i16::from_le_bytes(b)) / 32768.0).collect();
        return Ok(Synthesis { samples, sample_rate: 24_000, channels: 1, words: None });
    }
    let (samples, sample_rate, channels) = crate::decode::decode_all(bytes, Some(format.name()))
        .map_err(|e| SpeechError::Failed(format!("the service's audio: {e}")))?;
    Ok(Synthesis { samples, sample_rate, channels, words: None })
}

impl Synthesizer for CloudVoice {
    fn voices(&mut self) -> Result<Vec<Voice>, SpeechError> {
        // Any language; the service's other voices go by name in the settings.
        Ok(vec![Voice {
            id: self.voice.clone(),
            name: self.voice.clone(),
            language: String::new(),
            local: false,
        }])
    }

    /// The rate is left to the player, which stretches the audio, so a
    /// change applies at once.
    fn synthesize(&mut self, request: &SynthesisRequest<'_>) -> Result<Synthesis, SpeechError> {
        fetch(self, request.text, request.voice.filter(|v| !v.is_empty()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_the_request() {
        let mut voice = CloudVoice::new("https://api.openai.com/v1/", "sk-test", "gpt-4o-mini-tts", "nova");
        assert_eq!(voice.endpoint(), "https://api.openai.com/v1/audio/speech");
        voice.base_url = "http://localhost:8880/v1/audio/speech".into();
        assert_eq!(voice.endpoint(), "http://localhost:8880/v1/audio/speech");
        let body: serde_json::Value = serde_json::from_str(&voice.body("Hola \"tú\".", None)).unwrap();
        assert_eq!(
            body,
            serde_json::json!({
                "model": "gpt-4o-mini-tts", "input": "Hola \"tú\".", "voice": "nova", "response_format": "mp3"
            })
        );
        voice.format = CloudFormat::Pcm;
        let body: serde_json::Value = serde_json::from_str(&voice.body("Hi", Some("alloy"))).unwrap();
        assert_eq!(body["voice"], "alloy");
        assert_eq!(body["response_format"], "pcm");
        // The key stays out of logs.
        assert!(!format!("{voice:?}").contains("sk-test"));
    }

    #[test]
    fn decodes_what_comes_back() {
        let pcm: Vec<u8> = [16384i16, -16384, 0].iter().flat_map(|s| s.to_le_bytes()).collect();
        let synthesis = decode(pcm, CloudFormat::Pcm).unwrap();
        assert_eq!((synthesis.sample_rate, synthesis.channels), (24_000, 1));
        assert_eq!(synthesis.samples, [0.5, -0.5, 0.0]);
        let tone: Vec<i16> = (0..2400).map(|i| ((i as f32 * 0.1).sin() * 8000.0) as i16).collect();
        let synthesis = decode(crate::decode::tests::wav(&tone, 24_000, 1), CloudFormat::Wav).unwrap();
        assert_eq!((synthesis.sample_rate, synthesis.channels, synthesis.samples.len()), (24_000, 1, 2400));
        assert!(decode(b"not audio".to_vec(), CloudFormat::Mp3).is_err());
    }

    #[test]
    fn reports_the_service_errors() {
        let body = r#"{"error":{"message":"Incorrect API key provided","type":"invalid_request_error"}}"#;
        assert_eq!(error_message(401, body), "speech service (401): Incorrect API key provided");
        assert_eq!(error_message(403, ""), "speech service (403): the key was refused");
        assert_eq!(
            error_message(422, r#"{"detail":"Voice not found"}"#),
            "speech service (422): Voice not found"
        );
        assert_eq!(error_message(500, "<html>"), "speech service: error 500");
    }
}
