//! speech-dispatcher, Linux's speech service, through its socket and its
//! text protocol (SSIP), in plain Rust. Each word gets an SSML `<mark>`
//! named after its byte range, so the index-mark events say which word is
//! being spoken.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::text::words;
use super::{BackendEvent, EventSink, SpeakRequest, SpeechBackend, SpeechError, SpeechSettings, Voice};

/// How long to wait for an answer.
const REPLY_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_PORT: u16 = 6560;

/// Where speech-dispatcher listens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Address {
    Unix(PathBuf),
    Tcp(String, u16),
}

impl Address {
    /// `SPEECHD_ADDRESS`, else the user's socket
    /// (`$XDG_RUNTIME_DIR/speech-dispatcher/speechd.sock`).
    pub fn from_env() -> Option<Address> {
        if let Some(address) = std::env::var("SPEECHD_ADDRESS").ok().and_then(|a| Address::parse(&a)) {
            return Some(address);
        }
        Some(Address::Unix(default_socket()?))
    }

    /// `unix_socket:/path`, `unix_socket` (the user's socket) or
    /// `inet_socket:host:port` (port 6560 if not given).
    pub fn parse(text: &str) -> Option<Address> {
        let text = text.trim();
        let (method, rest) = text.split_once(':').unwrap_or((text, ""));
        match method {
            "unix_socket" if rest.is_empty() => default_socket().map(Address::Unix),
            "unix_socket" => Some(Address::Unix(PathBuf::from(rest))),
            "inet_socket" => {
                let (host, port) = match rest.rsplit_once(':') {
                    Some((host, port)) => (host, port.parse().ok()?),
                    None => (rest, DEFAULT_PORT),
                };
                let host = if host.is_empty() { "127.0.0.1" } else { host };
                Some(Address::Tcp(host.to_string(), port))
            }
            _ => None,
        }
    }
}

fn default_socket() -> Option<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()).map(PathBuf::from);
    let base = runtime.or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))?;
    Some(base.join("speech-dispatcher").join("speechd.sock"))
}

enum Stream {
    Unix(UnixStream),
    Tcp(TcpStream),
}

impl Stream {
    fn connect(address: &Address) -> std::io::Result<Stream> {
        Ok(match address {
            Address::Unix(path) => Stream::Unix(UnixStream::connect(path)?),
            Address::Tcp(host, port) => Stream::Tcp(TcpStream::connect((host.as_str(), *port))?),
        })
    }

    fn reader(&self) -> std::io::Result<Box<dyn Read + Send>> {
        Ok(match self {
            Stream::Unix(s) => Box::new(s.try_clone()?),
            Stream::Tcp(s) => Box::new(s.try_clone()?),
        })
    }

    fn write_all(&mut self, data: &[u8]) -> std::io::Result<()> {
        match self {
            Stream::Unix(s) => s.write_all(data),
            Stream::Tcp(s) => s.write_all(data),
        }
    }

    fn shutdown(&self) {
        let _ = match self {
            Stream::Unix(s) => s.shutdown(Shutdown::Both),
            Stream::Tcp(s) => s.shutdown(Shutdown::Both),
        };
    }
}

/// A reply: its code, its data lines and its final text.
#[derive(Debug, Clone, PartialEq)]
struct Reply {
    code: u16,
    data: Vec<String>,
    text: String,
}

impl Reply {
    fn ok(self) -> Result<Reply, SpeechError> {
        if (200..300).contains(&self.code) {
            Ok(self)
        } else {
            Err(SpeechError::Failed(format!("speech-dispatcher: {} {}", self.code, self.text)))
        }
    }
}

/// What the reader thread needs to route events.
#[derive(Default)]
struct Routes {
    sink: Option<EventSink>,
    /// speech-dispatcher's message ids to ours.
    ids: HashMap<u64, u64>,
    /// The latest message id learnt: events for later ones are kept until
    /// their reply has been read.
    latest: u64,
    early: Vec<(u64, u16, Option<String>)>,
}

impl Routes {
    fn dispatch(&mut self, msg: u64, code: u16, mark: Option<String>) {
        let Some(&id) = self.ids.get(&msg) else {
            if msg > self.latest {
                self.early.push((msg, code, mark));
            }
            return;
        };
        let event = match code {
            701 => BackendEvent::Started,
            700 => match mark.as_deref().and_then(parse_mark) {
                Some(range) => BackendEvent::Word(range),
                None => return,
            },
            702 => BackendEvent::Finished,
            703 => BackendEvent::Error("speech-dispatcher canceled it".into()),
            _ => return,
        };
        if matches!(code, 702 | 703) {
            self.ids.remove(&msg);
        }
        if let Some(sink) = &self.sink {
            sink.send(id, event);
        }
    }

    /// Message `msg` is ours as `id`: routes what came for it already.
    fn learn(&mut self, msg: u64, id: u64) {
        self.ids.insert(msg, id);
        self.latest = self.latest.max(msg);
        let (now, later): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.early).into_iter().partition(|e| e.0 <= msg);
        self.early = later;
        for (msg, code, mark) in now {
            self.dispatch(msg, code, mark);
        }
    }
}

/// The settings last sent, to send only changes.
#[derive(Debug, Default)]
struct Sent {
    rate: Option<i32>,
    pitch: Option<i32>,
    volume: Option<i32>,
    language: Option<String>,
    voice: Option<String>,
}

/// A connection to speech-dispatcher.
pub struct SpeechDispatcher {
    stream: Stream,
    replies: Receiver<Reply>,
    routes: Arc<Mutex<Routes>>,
    reader: Option<JoinHandle<()>>,
    sent: Sent,
}

impl std::fmt::Debug for SpeechDispatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SpeechDispatcher").field("sent", &self.sent).finish_non_exhaustive()
    }
}

impl SpeechDispatcher {
    /// Connects to the user's speech-dispatcher (see [`Address::from_env`]).
    pub fn connect() -> Result<SpeechDispatcher, SpeechError> {
        let address = Address::from_env()
            .ok_or_else(|| SpeechError::Unavailable("no speech-dispatcher address".into()))?;
        SpeechDispatcher::connect_to(&address)
    }

    /// Connects, first starting speech-dispatcher if it is installed and not
    /// running (`speech-dispatcher --spawn`, as its own clients do).
    pub fn connect_or_spawn() -> Result<SpeechDispatcher, SpeechError> {
        let first = match SpeechDispatcher::connect() {
            Ok(connection) => return Ok(connection),
            Err(e) => e,
        };
        if std::env::var_os("SPEECHD_ADDRESS").is_some() {
            return Err(first);
        }
        let spawned = std::process::Command::new("speech-dispatcher")
            .arg("--spawn")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        if spawned.is_err() {
            return Err(SpeechError::Unavailable("speech-dispatcher is not installed".into()));
        }
        // The first start reads every module's voices: give it time.
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match SpeechDispatcher::connect() {
                Ok(connection) => return Ok(connection),
                Err(e) if Instant::now() >= deadline => return Err(e),
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
    }

    pub fn connect_to(address: &Address) -> Result<SpeechDispatcher, SpeechError> {
        let unavailable = |e: std::io::Error| SpeechError::Unavailable(format!("speech-dispatcher: {e}"));
        let stream = Stream::connect(address).map_err(unavailable)?;
        let read = stream.reader().map_err(unavailable)?;
        let routes = Arc::new(Mutex::new(Routes::default()));
        let (send, replies) = mpsc::channel();
        let reader_routes = Arc::clone(&routes);
        let reader = std::thread::Builder::new()
            .name("colophon-speechd".into())
            .spawn(move || read_replies(read, &send, &reader_routes))
            .map_err(unavailable)?;
        let mut connection =
            SpeechDispatcher { stream, replies, routes, reader: Some(reader), sent: Sent::default() };
        let user = std::env::var("USER").ok().filter(|u| !u.is_empty() && !u.contains([' ', ':']));
        let user = user.unwrap_or_else(|| "user".into());
        connection.command(&format!("SET self CLIENT_NAME {user}:colophon:reader"))?;
        connection.command("SET self SSML_MODE on")?;
        connection.command("SET self NOTIFICATION all on")?;
        Ok(connection)
    }

    fn routes(&self) -> MutexGuard<'_, Routes> {
        self.routes.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn send_line(&mut self, line: &str) -> Result<(), SpeechError> {
        self.stream
            .write_all(format!("{line}\r\n").as_bytes())
            .map_err(|e| SpeechError::Unavailable(format!("speech-dispatcher: {e}")))
    }

    fn reply(&mut self) -> Result<Reply, SpeechError> {
        match self.replies.recv_timeout(REPLY_TIMEOUT) {
            Ok(reply) => reply.ok(),
            Err(RecvTimeoutError::Timeout) => {
                Err(SpeechError::Failed("speech-dispatcher did not answer".into()))
            }
            Err(RecvTimeoutError::Disconnected) => {
                Err(SpeechError::Unavailable("speech-dispatcher closed the connection".into()))
            }
        }
    }

    fn command(&mut self, line: &str) -> Result<Reply, SpeechError> {
        // Late answers to commands that timed out.
        while self.replies.try_recv().is_ok() {}
        self.send_line(line)?;
        self.reply()
    }

    /// Sends the settings that changed.
    fn apply(&mut self, request: &SpeakRequest<'_>) -> Result<(), SpeechError> {
        let rate = ssip_rate(request.rate);
        if self.sent.rate != Some(rate) {
            self.command(&format!("SET self RATE {rate}"))?;
            self.sent.rate = Some(rate);
        }
        let pitch = ssip_pitch(request.pitch);
        if self.sent.pitch != Some(pitch) {
            self.command(&format!("SET self PITCH {pitch}"))?;
            self.sent.pitch = Some(pitch);
        }
        let volume = ssip_volume(request.volume);
        if self.sent.volume != Some(volume) {
            self.command(&format!("SET self VOLUME {volume}"))?;
            self.sent.volume = Some(volume);
        }
        let language = request.lang.map(|l| l.trim().replace('_', "-")).filter(|l| is_token(l));
        let voice =
            request.voice.map(str::to_string).filter(|v| !v.trim().is_empty() && !v.contains(['\r', '\n']));
        // Choosing a language chooses its default voice: the voice after it.
        let language_changed = language.is_some() && self.sent.language != language;
        if language_changed || (self.sent.voice.is_some() && voice.is_none()) {
            if let Some(language) = &language {
                self.command(&format!("SET self LANGUAGE {language}"))?;
            }
            self.sent.language = language;
            self.sent.voice = None;
        }
        if voice.is_some() && self.sent.voice != voice {
            if let Some(voice) = &voice {
                self.command(&format!("SET self SYNTHESIS_VOICE {voice}"))?;
            }
            self.sent.voice = voice;
        }
        Ok(())
    }
}

impl SpeechBackend for SpeechDispatcher {
    fn voices(&mut self) -> Result<Vec<Voice>, SpeechError> {
        let reply = self.command("LIST SYNTHESIS_VOICES")?;
        Ok(reply.data.iter().filter_map(|line| parse_voice(line)).collect())
    }

    fn speak(&mut self, request: &SpeakRequest<'_>, events: &EventSink) -> Result<(), SpeechError> {
        self.routes().sink = Some(events.clone());
        self.apply(request)?;
        self.command("SPEAK")?;
        self.send_line(&format!("{}\r\n.", ssml(request.text)))?;
        let reply = self.reply()?;
        let msg = reply.data.first().and_then(|m| m.trim().parse().ok());
        let msg = msg.ok_or_else(|| SpeechError::Failed("speech-dispatcher gave no message id".into()))?;
        self.routes().learn(msg, request.id);
        Ok(())
    }

    fn stop(&mut self) {
        {
            let mut routes = self.routes();
            if let Some(&latest) = routes.ids.keys().max() {
                routes.latest = routes.latest.max(latest);
            }
            routes.ids.clear();
            routes.early.clear();
        }
        if let Err(e) = self.command("CANCEL self") {
            log::warn!("{e}");
        }
    }

    fn settings_changed(&mut self, _settings: &SpeechSettings) {
        // From the next sentence: speech-dispatcher's settings do not
        // change what it is saying.
    }

    fn queue_depth(&self) -> usize {
        2
    }
}

impl Drop for SpeechDispatcher {
    fn drop(&mut self) {
        let _ = self.send_line("QUIT");
        self.stream.shutdown();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

/// Reads replies and events until the connection closes.
fn read_replies(read: Box<dyn Read + Send>, replies: &Sender<Reply>, routes: &Mutex<Routes>) {
    let mut lines = BufReader::new(read);
    let mut data = Vec::new();
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        match lines.read_until(b'\n', &mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let line = String::from_utf8_lossy(&buffer);
        let line = line.trim_end_matches(['\r', '\n']);
        let Some(code) = line.get(..3).and_then(|c| c.parse::<u16>().ok()) else { continue };
        let rest = line.get(4..).unwrap_or_default().to_string();
        if line.as_bytes().get(3) == Some(&b'-') {
            data.push(rest);
            continue;
        }
        let reply = Reply { code, data: std::mem::take(&mut data), text: rest };
        if (700..800).contains(&reply.code) {
            let Some(msg) = reply.data.first().and_then(|m| m.trim().parse().ok()) else { continue };
            let mark = reply.data.get(2).cloned();
            routes.lock().unwrap_or_else(PoisonError::into_inner).dispatch(msg, reply.code, mark);
        } else if replies.send(reply).is_err() {
            break;
        }
    }
    // Gone: what was being spoken will not be.
    let mut routes = routes.lock().unwrap_or_else(PoisonError::into_inner);
    let ids: Vec<u64> = routes.ids.drain().map(|(_, id)| id).collect();
    if let Some(sink) = &routes.sink {
        for id in ids {
            sink.send(id, BackendEvent::Error("speech-dispatcher closed the connection".into()));
        }
    }
}

/// `text` as SSML on one line, with a mark before each word named after
/// its byte range ("12_17").
fn ssml(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2 + 32);
    out.push_str("<speak>");
    let mut at = 0;
    for range in words(text) {
        escape_into(&mut out, &text[at..range.start]);
        let _ = write!(out, "<mark name=\"{}_{}\"/>", range.start, range.end);
        escape_into(&mut out, &text[range.clone()]);
        at = range.end;
    }
    escape_into(&mut out, &text[at..]);
    out.push_str("</speak>");
    out
}

fn escape_into(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
}

fn parse_mark(name: &str) -> Option<std::ops::Range<usize>> {
    let (start, end) = name.trim().split_once('_')?;
    let (start, end) = (start.parse().ok()?, end.parse().ok()?);
    (start <= end).then_some(start..end)
}

/// A line of `LIST SYNTHESIS_VOICES`: name, language and variant, by tabs.
fn parse_voice(line: &str) -> Option<Voice> {
    let mut fields = line.split('\t');
    let name = fields.next()?.trim();
    if name.is_empty() {
        return None;
    }
    let language = fields.next().unwrap_or_default().trim();
    let language = if language == "none" { "" } else { language };
    let variant = fields.next().unwrap_or_default().trim();
    let label = if variant.is_empty() || variant == "none" {
        name.to_string()
    } else {
        format!("{name} ({variant})")
    };
    Some(Voice { id: name.to_string(), name: label, language: language.to_string(), local: true })
}

/// A language tag fit for a command.
fn is_token(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// 0.5–3 to SSIP's -100–100: the ends at 0.5 and 3, logarithmic between.
fn ssip_rate(rate: f32) -> i32 {
    let rate = f64::from(rate.clamp(0.5, 3.0));
    let value = if rate >= 1.0 { 100.0 * rate.ln() / 3f64.ln() } else { 100.0 * rate.log2() };
    value.round() as i32
}

/// 0.5–2 to -100–100.
fn ssip_pitch(pitch: f32) -> i32 {
    (100.0 * f64::from(pitch.clamp(0.5, 2.0)).log2()).round() as i32
}

/// 0–1 to -100–100.
fn ssip_volume(volume: f32) -> i32 {
    (f64::from(volume.clamp(0.0, 1.0)) * 200.0 - 100.0).round() as i32
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixListener;

    use super::*;

    #[test]
    fn parses_addresses() {
        assert_eq!(
            Address::parse("unix_socket:/run/user/1000/sd.sock"),
            Some(Address::Unix("/run/user/1000/sd.sock".into()))
        );
        assert_eq!(
            Address::parse("inet_socket:localhost:7000"),
            Some(Address::Tcp("localhost".into(), 7000))
        );
        assert_eq!(Address::parse("inet_socket:192.168.1.2"), Some(Address::Tcp("192.168.1.2".into(), 6560)));
        assert_eq!(Address::parse("inet_socket:host:port"), None);
        assert_eq!(Address::parse("serial"), None);
    }

    #[test]
    fn formats_ssml_with_a_mark_per_word() {
        assert_eq!(
            ssml("Él dijo: <hola> & adiós\n."),
            "<speak><mark name=\"0_3\"/>Él <mark name=\"4_8\"/>dijo: &lt;<mark name=\"11_15\"/>hola&gt; &amp; \
             <mark name=\"19_25\"/>adiós .</speak>"
        );
        assert_eq!(parse_mark("20_26"), Some(20..26));
        assert_eq!(parse_mark("x"), None);
    }

    #[test]
    fn maps_the_settings() {
        assert_eq!((ssip_rate(0.5), ssip_rate(1.0), ssip_rate(3.0), ssip_rate(1.5)), (-100, 0, 100, 37));
        assert_eq!((ssip_pitch(0.5), ssip_pitch(1.0), ssip_pitch(2.0)), (-100, 0, 100));
        assert_eq!((ssip_volume(0.0), ssip_volume(0.5), ssip_volume(1.0)), (-100, 0, 100));
    }

    #[test]
    fn parses_voices() {
        let voice = parse_voice("Lucía\tes-ES\tnone").unwrap();
        assert_eq!(
            (voice.id.as_str(), voice.name.as_str(), voice.language.as_str()),
            ("Lucía", "Lucía", "es-ES")
        );
        assert_eq!(parse_voice("es\tes\tmale2").unwrap().name, "es (male2)");
        assert_eq!(parse_voice("").map(|v| v.id), None);
    }

    /// A fake speech-dispatcher: answers commands and, for each message,
    /// says it began, reaches each mark and ends (the second message's
    /// events before its reply, as a race could deliver them).
    fn fake_server(listener: UnixListener, log: Arc<Mutex<Vec<String>>>) -> JoinHandle<()> {
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut out = stream.try_clone().unwrap();
            let mut lines = BufReader::new(stream);
            let mut msg = 0;
            let mut line = String::new();
            loop {
                line.clear();
                if lines.read_line(&mut line).unwrap() == 0 {
                    break;
                }
                let command = line.trim_end().to_string();
                log.lock().unwrap().push(command.clone());
                let reply = match command.as_str() {
                    "SPEAK" => {
                        out.write_all(b"230 OK RECEIVING DATA\r\n").unwrap();
                        let mut data = String::new();
                        loop {
                            line.clear();
                            lines.read_line(&mut line).unwrap();
                            if line.trim_end() == "." {
                                break;
                            }
                            data.push_str(line.trim_end());
                        }
                        log.lock().unwrap().push(data.clone());
                        msg += 1;
                        let mut events = format!("701-{msg}\r\n701-9\r\n701 BEGIN\r\n");
                        for mark in data.split("<mark name=\"").skip(1) {
                            let name = &mark[..mark.find('"').unwrap()];
                            events
                                .push_str(&format!("700-{msg}\r\n700-9\r\n700-{name}\r\n700 INDEX MARK\r\n"));
                        }
                        events.push_str(&format!("702-{msg}\r\n702-9\r\n702 END\r\n"));
                        let queued = format!("225-{msg}\r\n225 OK MESSAGE QUEUED\r\n");
                        if msg == 2 { events + &queued } else { queued + &events }
                    }
                    "LIST SYNTHESIS_VOICES" => {
                        "249-Lucía\tes-ES\tnone\r\n249-Alan\ten-GB\tnone\r\n249 OK VOICE LIST SENT\r\n"
                            .to_string()
                    }
                    "CANCEL self" => "210 OK CANCELED\r\n".to_string(),
                    "QUIT" => {
                        let _ = out.write_all(b"231 HAPPY HACKING\r\n");
                        break;
                    }
                    c if c.starts_with("SET self SYNTHESIS_VOICE Nadie") => {
                        "409 ERR VOICE NOT FOUND\r\n".into()
                    }
                    c if c.starts_with("SET ") => "200 OK SET\r\n".to_string(),
                    _ => "300 ERR UNKNOWN\r\n".to_string(),
                };
                out.write_all(reply.as_bytes()).unwrap();
            }
        })
    }

    #[test]
    fn talks_to_speech_dispatcher() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("speechd.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let log = Arc::new(Mutex::new(Vec::new()));
        let server = fake_server(listener, Arc::clone(&log));

        let mut speechd = SpeechDispatcher::connect_to(&Address::Unix(socket)).unwrap();
        let voices = speechd.voices().unwrap();
        assert_eq!(voices.iter().map(|v| v.language.as_str()).collect::<Vec<_>>(), ["es-ES", "en-GB"]);

        let events = Arc::new(Mutex::new(Vec::new()));
        let got = Arc::clone(&events);
        let sink = EventSink::new(move |id, event| got.lock().unwrap().push((id, event)));
        let request = SpeakRequest {
            id: 7,
            text: "Hola, mundo.",
            lang: Some("es_ES"),
            voice: None,
            rate: 1.5,
            pitch: 1.0,
            volume: 1.0,
        };
        speechd.speak(&request, &sink).unwrap();
        speechd.speak(&SpeakRequest { id: 8, text: "Adiós.", ..request }, &sink).unwrap();
        let bad = speechd.speak(&SpeakRequest { id: 9, voice: Some("Nadie"), ..request }, &sink);
        assert!(matches!(bad, Err(SpeechError::Failed(_))), "{bad:?}");

        let deadline = Instant::now() + Duration::from_secs(5);
        while events.lock().unwrap().len() < 7 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            *events.lock().unwrap(),
            [
                (7, BackendEvent::Started),
                (7, BackendEvent::Word(0..4)),
                (7, BackendEvent::Word(6..11)),
                (7, BackendEvent::Finished),
                (8, BackendEvent::Started),
                (8, BackendEvent::Word(0..6)),
                (8, BackendEvent::Finished),
            ]
        );
        speechd.stop();
        drop(speechd);
        server.join().unwrap();
        let log = log.lock().unwrap();
        assert_eq!(
            log[..],
            [
                format!(
                    "SET self CLIENT_NAME {}:colophon:reader",
                    std::env::var("USER").unwrap_or("user".into())
                ),
                "SET self SSML_MODE on".into(),
                "SET self NOTIFICATION all on".into(),
                "LIST SYNTHESIS_VOICES".into(),
                "SET self RATE 37".into(),
                "SET self PITCH 0".into(),
                "SET self VOLUME 100".into(),
                "SET self LANGUAGE es-ES".into(),
                "SPEAK".into(),
                "<speak><mark name=\"0_4\"/>Hola, <mark name=\"6_11\"/>mundo.</speak>".into(),
                "SPEAK".into(),
                "<speak><mark name=\"0_6\"/>Adiós.</speak>".into(),
                "SET self SYNTHESIS_VOICE Nadie".into(),
                "CANCEL self".into(),
                "QUIT".into(),
            ]
        );
    }
}
