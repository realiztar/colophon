//! The reading assistant: asks a language model about the book, with the
//! reader's own key, and only when the reader asks. The text sent is the
//! one the reader saw and approved: the pages on screen, or the book up to
//! them, never what comes after.
//!
//! Two kinds of provider: Anthropic's Messages API, and any service that
//! speaks OpenAI's chat completions (OpenAI itself, OpenRouter, a local
//! LM Studio or Ollama). Answers stream in as they are written.

use std::io::{BufRead, BufReader, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Value, json};

/// Anthropic's most capable model for everyday work: the default.
pub const DEFAULT_ANTHROPIC_MODEL: &str = "claude-opus-5-5";
pub const DEFAULT_OPENAI_BASE: &str = "https://api.openai.com/v1";
const ANTHROPIC_URL: &str = "https://api.anthropic.com/v1/messages";
const ANTHROPIC_VERSION: &str = "2026-10-21";
/// Retries a request a safety classifier declined on the model Anthropic
/// recommends for it, server-side.
const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Provider {
    Anthropic,
    /// OpenAI's chat completions at this base URL (`…/v1`).
    OpenAiCompatible {
        base_url: String,
    },
}

#[derive(Clone, PartialEq, Eq)]
pub struct Config {
    pub provider: Provider,
    pub model: String,
    pub key: String,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never the key.
        f.debug_struct("Config").field("provider", &self.provider).field("model", &self.model).finish()
    }
}

/// What the reader asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Task {
    /// The pages on screen: words, references, context.
    Explain,
    /// The story so far, without spoilers.
    Recap,
    /// The pages on screen, in the reader's language.
    Translate,
    /// A question of the reader's own, about the book so far.
    Ask,
}

impl Task {
    /// Whether it needs the book up to here, or only the pages on screen.
    pub fn needs_book_so_far(self) -> bool {
        matches!(self, Task::Recap | Task::Ask)
    }
}

/// The book being read, for the instructions.
#[derive(Debug, Clone, Default)]
pub struct BookInfo {
    pub title: String,
    pub author: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Reader,
    Assistant,
}

/// A conversation: instructions, the approved book text, and the turns.
#[derive(Debug, Clone)]
pub struct Conversation {
    pub system: String,
    /// The book's text the reader approved, sent with the first turn.
    pub context: String,
    pub turns: Vec<(Role, String)>,
    /// Quick tasks think less.
    pub quick: bool,
}

/// The instructions for the model, in the reader's language.
pub fn system_prompt(book: &BookInfo, spanish: bool) -> String {
    let language = if spanish { "Spanish" } else { "English" };
    let by = if book.author.is_empty() { String::new() } else { format!(" by {}", book.author) };
    format!(
        "You are a reading companion inside Colophon, an e-book reader. The reader is reading \
         “{title}”{by}. The book's text they have reached comes between <book> tags.\n\n\
         Never reveal or hint at anything that happens after the end of that text, even if you \
         know the book: answer as if the story stopped there. If a question can only be answered \
         with what comes later, say so kindly instead of answering.\n\n\
         Answer in {language}, in plain text without Markdown (no headings, no bold, no lists \
         with symbols), in short paragraphs.",
        title = book.title,
    )
}

/// The reader's request for a task, in the model's terms.
pub fn task_prompt(task: Task, question: &str, spanish: bool) -> String {
    let language = if spanish { "Spanish" } else { "English" };
    match task {
        Task::Explain => "Explain these pages for someone reading them now: hard or old words, \
                          references, historical or cultural context, and anything easy to miss. \
                          Be brief: a few short paragraphs."
            .to_string(),
        Task::Recap => "Summarize the story so far, up to the end of the text, so I can pick it \
                        up again: who the main people are, what has happened, and where things \
                        stand now. Nothing beyond the text."
            .to_string(),
        Task::Translate => format!(
            "Translate these pages into {language}. Keep the tone and the paragraphs, and add \
             nothing else."
        ),
        Task::Ask => question.trim().to_string(),
    }
}

/// What arrives while an answer is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// More of the answer.
    Text(String),
    Done,
    /// The provider declined to answer.
    Refused,
    Error(Failure),
}

/// What went wrong, for the app to say in the reader's language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The provider did not accept the key.
    Key,
    /// Too many requests for now; the provider's words.
    Busy(String),
    /// The provider could not be reached; why.
    Unreachable(String),
    /// The answer stopped coming; why.
    Cut(String),
    /// The provider's own explanation.
    Provider(String),
    /// Only a status code.
    Status(u16),
}

/// The Messages API request for `conversation`.
pub fn anthropic_body(model: &str, conversation: &Conversation) -> Value {
    let mut messages = Vec::new();
    for (i, (role, text)) in conversation.turns.iter().enumerate() {
        let role_name = match role {
            Role::Reader => "user",
            Role::Assistant => "assistant",
        };
        if i == 0 {
            // The book's text first, then the request: follow-ups reuse
            // the same beginning, which the cache keeps.
            messages.push(json!({
                "role": role_name,
                "content": [
                    {"type": "text", "text": format!("<book>\n{}\n</book>", conversation.context)},
                    {"type": "text", "text": text},
                ],
            }));
        } else {
            messages.push(json!({"role": role_name, "content": text}));
        }
    }
    let mut body = json!({
        "model": model,
        "max_tokens": 8000,
        "stream": true,
        "system": conversation.system,
        "messages": messages,
        "cache_control": {"type": "ephemeral"},
    });
    // The current generations take an effort; quick tasks need little.
    let current = ["claude-opus-5", "claude-sonnet-5", "claude-haiku-5", "claude-fable-5", "claude-mythos-5"];
    if current.iter().any(|m| model.starts_with(m)) {
        body["output_config"] = json!({"effort": if conversation.quick { "low" } else { "medium" }});
    }
    if takes_fallbacks(model) {
        body["fallbacks"] = json!("default");
    }
    body
}

/// Models whose declined requests the API can retry on another model.
fn takes_fallbacks(model: &str) -> bool {
    ["claude-opus-5", "claude-fable-5", "claude-mythos-5", "claude-sonnet-5-5"]
        .iter()
        .any(|m| model.starts_with(m))
}

/// The chat completions request for `conversation`.
pub fn openai_body(model: &str, conversation: &Conversation) -> Value {
    let mut messages = vec![json!({"role": "system", "content": conversation.system})];
    for (i, (role, text)) in conversation.turns.iter().enumerate() {
        let role = match role {
            Role::Reader => "user",
            Role::Assistant => "assistant",
        };
        let content = if i == 0 {
            format!("<book>\n{}\n</book>\n\n{text}", conversation.context)
        } else {
            text.clone()
        };
        messages.push(json!({"role": role, "content": content}));
    }
    json!({"model": model, "stream": true, "messages": messages})
}

/// Reads a stream of server-sent events, calling `on` with what each
/// `data:` line says, until it ends, `cancel` is set, or `on` returns
/// false.
fn read_events(
    reader: impl Read,
    cancel: &AtomicBool,
    mut on: impl FnMut(&str) -> bool,
) -> std::io::Result<()> {
    let reader = BufReader::new(reader);
    for line in reader.lines() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let line = line?;
        if let Some(data) = line.strip_prefix("data:")
            && !on(data.trim())
        {
            break;
        }
    }
    Ok(())
}

/// What one `data:` line of Anthropic's stream means. `None` for the
/// events that carry nothing to show (pings, thinking, block edges).
pub fn anthropic_event(data: &str) -> Option<Event> {
    let value: Value = serde_json::from_str(data).ok()?;
    match value["type"].as_str()? {
        "content_block_delta" if value["delta"]["type"] == "text_delta" => {
            Some(Event::Text(value["delta"]["text"].as_str()?.to_string()))
        }
        "message_delta" if value["delta"]["stop_reason"] == "refusal" => Some(Event::Refused),
        "message_stop" => Some(Event::Done),
        "error" => Some(Event::Error(match value["error"]["message"].as_str() {
            Some(message) => Failure::Provider(message.to_string()),
            None => Failure::Status(500),
        })),
        _ => None,
    }
}

/// What one `data:` line of a chat completions stream means.
pub fn openai_event(data: &str) -> Option<Event> {
    if data == "[DONE]" {
        return Some(Event::Done);
    }
    let value: Value = serde_json::from_str(data).ok()?;
    if let Some(message) = value["error"]["message"].as_str() {
        return Some(Event::Error(Failure::Provider(message.to_string())));
    }
    let choice = &value["choices"][0];
    if choice["finish_reason"] == "content_filter" {
        return Some(Event::Refused);
    }
    let text = choice["delta"]["content"].as_str()?;
    (!text.is_empty()).then(|| Event::Text(text.to_string()))
}

/// What a failed answer's status and JSON body say went wrong.
fn failure(status: u16, body: &str) -> Failure {
    let message = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(str::to_string));
    match (status, message) {
        (401 | 403, _) => Failure::Key,
        (429, m) => Failure::Busy(m.unwrap_or_default()),
        (_, Some(m)) => Failure::Provider(m),
        (s, None) => Failure::Status(s),
    }
}

/// Sends `conversation` and calls `on` with the answer as it streams in,
/// until it ends or `cancel` is set. Blocks: run it on its own thread.
pub fn ask(config: &Config, conversation: &Conversation, cancel: &AtomicBool, mut on: impl FnMut(Event)) {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(120)))
        .user_agent("Colophon")
        .build()
        .into();
    let (request, anthropic) = match &config.provider {
        Provider::Anthropic => {
            let mut request = agent
                .post(ANTHROPIC_URL)
                .header("x-api-key", &config.key)
                .header("anthropic-version", ANTHROPIC_VERSION)
                .header("content-type", "application/json");
            if takes_fallbacks(&config.model) {
                request = request.header("anthropic-beta", FALLBACK_BETA);
            }
            (request.send(anthropic_body(&config.model, conversation).to_string()), true)
        }
        Provider::OpenAiCompatible { base_url } => {
            let url = format!("{}/chat/completions", base_url.trim_end_matches('/'));
            let mut request = agent.post(&url).header("content-type", "application/json");
            if !config.key.is_empty() {
                request = request.header("authorization", &format!("Bearer {}", config.key));
            }
            (request.send(openai_body(&config.model, conversation).to_string()), false)
        }
    };
    let response = match request {
        Ok(response) => response,
        Err(e) => {
            on(Event::Error(Failure::Unreachable(e.to_string())));
            return;
        }
    };
    let status = response.status().as_u16();
    let mut body = response.into_body();
    if status >= 400 {
        let text = body.read_to_string().unwrap_or_default();
        on(Event::Error(failure(status, &text)));
        return;
    }
    let mut ended = false;
    let read = read_events(body.as_reader(), cancel, |data| {
        let event = if anthropic { anthropic_event(data) } else { openai_event(data) };
        match event {
            Some(Event::Text(text)) => {
                on(Event::Text(text));
                true
            }
            Some(other) => {
                ended = true;
                on(other);
                false
            }
            None => true,
        }
    });
    if cancel.load(Ordering::Relaxed) {
        return;
    }
    match read {
        Err(e) => on(Event::Error(Failure::Cut(e.to_string()))),
        Ok(()) if !ended => on(Event::Done),
        Ok(()) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_say_what_went_wrong() {
        assert_eq!(failure(401, "{}"), Failure::Key);
        assert_eq!(failure(429, "not json"), Failure::Busy(String::new()));
        let body = r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#;
        assert_eq!(failure(529, body), Failure::Provider("Overloaded".into()));
        assert_eq!(failure(502, ""), Failure::Status(502));
        let event = r#"{"type":"error","error":{"type":"api_error","message":"Internal"}}"#;
        assert_eq!(anthropic_event(event), Some(Event::Error(Failure::Provider("Internal".into()))));
    }

    #[test]
    fn anthropic_stream_gives_the_text_and_its_end() {
        let stream = "event: message_start\n\
            data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\"}}\n\n\
            event: content_block_start\n\
            data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\"}}\n\n\
            data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hola\"}}\n\n\
            event: ping\ndata: {\"type\":\"ping\"}\n\n\
            data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\", Elizabeth\"}}\n\n\
            data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"}}\n\n\
            data: {\"type\":\"message_stop\"}\n\n";
        let mut events = Vec::new();
        read_events(stream.as_bytes(), &AtomicBool::new(false), |data| {
            if let Some(e) = anthropic_event(data) {
                events.push(e);
            }
            true
        })
        .unwrap();
        assert_eq!(events, vec![Event::Text("Hola".into()), Event::Text(", Elizabeth".into()), Event::Done]);
        assert_eq!(
            anthropic_event("{\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"refusal\"}}"),
            Some(Event::Refused)
        );
    }

    #[test]
    fn openai_stream_gives_the_text_and_its_end() {
        assert_eq!(
            openai_event("{\"choices\":[{\"delta\":{\"content\":\"Hi\"}}]}"),
            Some(Event::Text("Hi".into()))
        );
        assert_eq!(openai_event("{\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}"), None);
        assert_eq!(openai_event("[DONE]"), Some(Event::Done));
    }

    #[test]
    fn requests_carry_the_book_once_and_the_turns() {
        let conversation = Conversation {
            system: system_prompt(&BookInfo { title: "Emma".into(), author: "Jane Austen".into() }, true),
            context: "Emma Woodhouse, handsome, clever, and rich".into(),
            turns: vec![
                (Role::Reader, task_prompt(Task::Recap, "", true)),
                (Role::Assistant, "Emma vive en Highbury.".into()),
                (Role::Reader, "¿Quién es Harriet?".into()),
            ],
            quick: false,
        };
        let body = anthropic_body(DEFAULT_ANTHROPIC_MODEL, &conversation);
        assert_eq!(body["messages"].as_array().unwrap().len(), 3);
        assert!(body["messages"][0]["content"][0]["text"].as_str().unwrap().contains("Emma Woodhouse"));
        assert_eq!(body["messages"][2]["content"], "¿Quién es Harriet?");
        assert_eq!(body["output_config"]["effort"], "medium");
        assert_eq!(body["fallbacks"], "default");
        assert!(body["system"].as_str().unwrap().contains("Spanish"));
        assert!(body.get("temperature").is_none());

        let body = openai_body("some-model", &conversation);
        assert_eq!(body["messages"].as_array().unwrap().len(), 4);
        assert_eq!(body["messages"][0]["role"], "system");
        // Another provider's model gets neither effort nor fallbacks.
        let body = anthropic_body("claude-haiku-4-5", &conversation);
        assert!(body.get("fallbacks").is_none() && body.get("output_config").is_none());
    }

    #[test]
    fn keys_never_show_in_logs() {
        let config = Config { provider: Provider::Anthropic, model: "m".into(), key: "sk-secret".into() };
        assert!(!format!("{config:?}").contains("sk-secret"));
    }
}
