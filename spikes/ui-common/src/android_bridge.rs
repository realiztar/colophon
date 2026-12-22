//! What the Android app asks of the system beyond Slint: books in through
//! the system's file picker or "Open with", files out, sharing, the
//! reader's screen (brightness, orientation, immersive mode, staying on),
//! reading aloud with the system's TextToSpeech ([`AndroidSpeech`], a
//! colophon-audio speech backend that [`init`] installs as the system's),
//! and the audiobook's media controls ([`AndroidMedia`], colophon-media's
//! backend, which [`init`] installs too).
//!
//! The Java half, `java/dev/colophon/ColophonAndroid.java` and the classes
//! beside it, is compiled to DEX by build.rs and loaded from memory, as
//! Slint does with its own helper: the activity is a NativeActivity with no
//! Java code of its own. An APK that plays audiobooks in the background
//! carries the same classes as code too, since Android creates its
//! `PlaybackService` by name: the loader in memory asks the activity's class
//! loader first, so those are the ones used, and there is one copy of each.
//! Call [`init`] once at start. The rest may be called from any thread, Slint's
//! included; without `init` they do nothing, and requests end empty. Results
//! come on another thread: hand them to Slint with `invoke_from_event_loop`.
//!
//! Only the platform-free parts build off Android, for their tests.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use colophon_media::{Action, Labels, Playback};

#[cfg(target_os = "android")]
pub use platform::{
    AndroidMedia, AndroidSpeech, init, keep_screen_on, load_session, open_link, open_media, opened_with,
    pick_avatar, pick_books, pick_fonts, reading_week, save_document, save_session, set_brightness,
    set_immersive, set_orientation, share_text,
};

/// The kinds of font file the picker offers: TrueType, OpenType, WOFF and
/// WOFF2 under their names old and new, and `application/octet-stream`,
/// which many providers give font files.
pub const FONT_MIME_TYPES: &[&str] = &[
    "font/ttf",
    "font/otf",
    "font/sfnt",
    "font/collection",
    "font/woff",
    "font/woff2",
    "application/x-font-ttf",
    "application/x-font-otf",
    "application/x-font-truetype",
    "application/x-font-opentype",
    "application/vnd.ms-opentype",
    "application/font-sfnt",
    "application/font-woff",
    "application/octet-stream",
];

/// The kinds of file the picker offers and "Open with" accepts: EPUB, the
/// formats Colophon converts, and `application/octet-stream`, which some
/// providers give FB2 or MOBI files.
pub const BOOK_MIME_TYPES: &[&str] = &[
    "application/epub+zip",
    "application/x-fictionbook+xml",
    "text/plain",
    "text/markdown",
    "text/html",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    "application/vnd.oasis.opendocument.text",
    "application/rtf",
    "application/x-mobipocket-ebook",
    "application/vnd.comicbook+zip",
    "application/x-cbz",
    "application/pdf",
    "image/vnd.djvu",
    "image/x-djvu",
    "application/octet-stream",
];

/// Audiobooks: the picker offers them, "Open with" does not (every song
/// would offer Colophon).
pub const AUDIO_MIME_TYPES: &[&str] = &[
    "audio/mp4",
    "audio/x-m4b",
    "audio/mpeg",
    "audio/ogg",
    "audio/opus",
    "audio/flac",
    "audio/aac",
    "audio/wav",
    "audio/x-wav",
];

/// The file extensions of each kind of book; a copy whose name has none of
/// them gets the first of its kind's.
const EXTENSIONS: &[(&str, &[&str])] = &[
    ("application/epub+zip", &["epub"]),
    ("application/x-fictionbook+xml", &["fb2"]),
    ("text/plain", &["txt", "text"]),
    ("text/markdown", &["md", "markdown"]),
    ("text/html", &["html", "htm", "xhtml"]),
    ("application/vnd.openxmlformats-officedocument.wordprocessingml.document", &["docx"]),
    ("application/vnd.oasis.opendocument.text", &["odt"]),
    ("application/rtf", &["rtf"]),
    ("application/x-mobipocket-ebook", &["mobi", "azw", "azw3", "prc"]),
    ("application/vnd.comicbook+zip", &["cbz"]),
    ("application/x-cbz", &["cbz"]),
    ("application/pdf", &["pdf"]),
    ("image/vnd.djvu", &["djvu", "djv"]),
    ("image/x-djvu", &["djvu", "djv"]),
    ("audio/mp4", &["m4b", "m4a"]),
    ("audio/x-m4b", &["m4b"]),
    ("audio/mpeg", &["mp3"]),
    ("audio/ogg", &["ogg", "oga", "opus"]),
    ("audio/opus", &["opus"]),
    ("audio/flac", &["flac"]),
    ("audio/aac", &["aac"]),
    ("audio/wav", &["wav"]),
    ("audio/x-wav", &["wav"]),
];

/// The longest name a copy gets, in bytes: well under the 255 of Android's
/// file systems, with room for " (2)" and the copy's temporary name.
const MAX_NAME: usize = 120;

/// The name for a copy of a book brought in: `display_name` (its provider's
/// name for it, or the end of its URI) reduced to its last path part, without
/// control characters, those other systems refuse (`<>:"|?*`) or leading
/// dots, with the extension of `mime_type` when it has no book extension,
/// shortened to [`MAX_NAME`] bytes, and with " (2)", " (3)"... when `taken`
/// already has it.
fn import_name(display_name: &str, mime_type: &str, taken: &[String]) -> String {
    let last = display_name.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String =
        last.chars().map(|c| if c.is_control() || "<>:\"|?*".contains(c) { '_' } else { c }).collect();
    let clean = clean.trim_matches(|c: char| c.is_whitespace() || c == '.');
    let (stem, extension) = match split_extension(clean) {
        (stem, Some(ext)) if is_book_extension(ext) => (stem, Some(ext)),
        (stem, ext) => match extension_for(mime_type) {
            Some(own) => (clean, Some(own)),
            None => (stem, ext),
        },
    };
    let stem = if stem.is_empty() { "book" } else { stem };
    (1u32..)
        .map(|n| {
            let suffix = if n == 1 { String::new() } else { format!(" ({n})") };
            let room = MAX_NAME - suffix.len() - extension.map_or(0, |e| e.len() + 1);
            let stem = truncate(stem, room).trim_end_matches(|c: char| c.is_whitespace() || c == '.');
            match extension {
                Some(ext) => format!("{stem}{suffix}.{ext}"),
                None => format!("{stem}{suffix}"),
            }
        })
        .find(|name| !taken.contains(name))
        .unwrap_or_else(|| "book".into())
}

/// "name.ext" as ("name", Some("ext")), when the extension is short and
/// plain.
fn split_extension(name: &str) -> (&str, Option<&str>) {
    match name.rsplit_once('.') {
        Some((stem, ext))
            if !stem.is_empty()
                && (1..=10).contains(&ext.len())
                && ext.chars().all(|c| c.is_ascii_alphanumeric()) =>
        {
            (stem, Some(ext))
        }
        _ => (name, None),
    }
}

fn is_book_extension(ext: &str) -> bool {
    EXTENSIONS.iter().flat_map(|(_, exts)| exts.iter()).any(|e| e.eq_ignore_ascii_case(ext))
}

/// The usual extension of a MIME type ("text/plain; charset=utf-8": "txt").
fn extension_for(mime_type: &str) -> Option<&'static str> {
    let essence = mime_type.split(';').next().unwrap_or_default().trim();
    EXTENSIONS.iter().find(|(mime, _)| mime.eq_ignore_ascii_case(essence)).map(|(_, exts)| exts[0])
}

/// The longest start of `text` of at most `max` bytes.
fn truncate(text: &str, max: usize) -> &str {
    let mut end = max.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// The screen orientations the reader can hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Orientation {
    /// As the system turns it, with its rotation setting.
    #[default]
    Auto,
    Portrait,
    Landscape,
    /// Portrait upside down.
    ReversePortrait,
    /// Landscape the other way round.
    ReverseLandscape,
    /// Whichever the screen has now.
    Locked,
}

impl Orientation {
    /// Android's `ActivityInfo.SCREEN_ORIENTATION_*` value.
    fn android_value(self) -> i32 {
        match self {
            Orientation::Auto => -1,            // SCREEN_ORIENTATION_UNSPECIFIED
            Orientation::Portrait => 1,         // SCREEN_ORIENTATION_PORTRAIT
            Orientation::Landscape => 0,        // SCREEN_ORIENTATION_LANDSCAPE
            Orientation::ReversePortrait => 9,  // SCREEN_ORIENTATION_REVERSE_PORTRAIT
            Orientation::ReverseLandscape => 8, // SCREEN_ORIENTATION_REVERSE_LANDSCAPE
            Orientation::Locked => 14,          // SCREEN_ORIENTATION_LOCKED
        }
    }
}

/// The window's `screenBrightness` for `level`: 0.01 to 1 (0 would turn
/// some screens off), or -1 (`BRIGHTNESS_OVERRIDE_NONE`) to follow the
/// system.
fn window_brightness(level: Option<f32>) -> f32 {
    match level {
        Some(level) if level.is_finite() => level.clamp(0.01, 1.0),
        _ => -1.0,
    }
}

/// A voice from the Java half's list.
#[derive(Debug, Clone, PartialEq, Eq)]
struct VoiceLine {
    id: String,
    name: String,
    language: String,
    local: bool,
}

/// A line of `ttsVoices()`: the voice's name, its BCP 47 language, 1 if it
/// works offline, and the language's name, separated by tabs.
fn parse_voice_line(line: &str) -> Option<VoiceLine> {
    let mut fields = line.split('\t').map(str::trim);
    let id = fields.next().filter(|id| !id.is_empty())?;
    let language = fields.next().unwrap_or_default();
    let local = fields.next() != Some("0");
    let name = match fields.next() {
        Some(display) if !display.is_empty() => format!("{display} ({id})"),
        _ => id.to_string(),
    };
    Some(VoiceLine { id: id.to_string(), name, language: language.to_string(), local })
}

/// TextToSpeech's `ERROR_*` codes, in words.
fn tts_error_message(code: i32) -> &'static str {
    match code {
        -3 => "the voice could not say it",
        -4 => "the speech service failed",
        -5 => "the sound output failed",
        -6 => "the voice needs the network, and could not reach it",
        -7 => "the voice's network took too long",
        -8 => "the speech request was refused",
        -9 => "the voice is still being downloaded",
        _ => "the speech engine failed",
    }
}

/// What the user asked of the media controls, from the Java half's
/// `MediaPlayback.ACTION_*` and its seconds.
fn media_action(code: i32, seconds: f64) -> Option<Action> {
    Some(match code {
        0 => Action::Play,
        1 => Action::Pause,
        2 => Action::Toggle,
        3 => Action::Next,
        4 => Action::Previous,
        5 if seconds.is_finite() => Action::SeekBy(seconds),
        6 if seconds.is_finite() && seconds >= 0.0 => Action::SetPosition(Duration::from_secs_f64(seconds)),
        7 => Action::Stop,
        _ => return None,
    })
}

/// The playback as the Java half takes it: a `MediaPlayback.STATE_*` and
/// the position in milliseconds.
fn media_state(playback: &Playback) -> (i32, i64) {
    match *playback {
        Playback::Stopped => (0, 0),
        Playback::Paused { position } => (1, millis(position)),
        Playback::Playing { position } => (2, millis(position)),
    }
}

/// The media controls' texts, in the order of `MediaPlayback.LABEL_*`.
fn media_labels(labels: &Labels) -> [&str; 7] {
    [
        &labels.channel,
        &labels.play,
        &labels.pause,
        &labels.previous,
        &labels.next,
        &labels.back,
        &labels.forward,
    ]
}

fn millis(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

/// What a request calls with its answer.
type Callback<T> = Box<dyn FnOnce(T) + Send>;

/// Callbacks waiting for an answer from Java, by request number.
struct Waiting<T> {
    next: AtomicI64,
    callbacks: Mutex<BTreeMap<i64, Callback<T>>>,
}

impl<T> Waiting<T> {
    const fn new() -> Self {
        Self { next: AtomicI64::new(1), callbacks: Mutex::new(BTreeMap::new()) }
    }

    /// Keeps `callback` until [`Self::finish`]; its request number.
    fn add(&self, callback: Callback<T>) -> i64 {
        let request = self.next.fetch_add(1, Ordering::Relaxed);
        self.callbacks.lock().unwrap_or_else(PoisonError::into_inner).insert(request, callback);
        request
    }

    /// Calls the callback of `request` with `value`, once; nothing for an
    /// unknown request.
    fn finish(&self, request: i64, value: T) {
        // Not under the lock: the callback may start another request.
        let callback = self.callbacks.lock().unwrap_or_else(PoisonError::into_inner).remove(&request);
        match callback {
            Some(callback) => callback(value),
            None => log::warn!("android_bridge: no request {request}"),
        }
    }
}

#[cfg(target_os = "android")]
mod platform {
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, OnceLock, PoisonError};

    use android_activity::AndroidApp;
    use colophon_audio::speech::{
        BackendEvent, EventSink, SpeakRequest, SpeechBackend, SpeechError, Voice, install_system_backend,
        utf16_range_to_utf8,
    };
    use colophon_media::{ActionSink, Backend, Config, Error as MediaError, Metadata, PlaybackUpdate};
    use jni::objects::{JClass, JClassLoader, JObject, JObjectArray, JString, JValue, LoaderContext};
    use jni::refs::Global;
    use jni::sys::{jboolean, jdouble, jint, jlong};
    use jni::{Env, JavaVM, jni_sig, jni_str};

    use super::{
        AUDIO_MIME_TYPES, BOOK_MIME_TYPES, Orientation, Waiting, import_name, media_action, media_labels,
        media_state, millis, parse_voice_line, tts_error_message, window_brightness,
    };

    /// The Java half, compiled by build.rs.
    const DEX: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/classes.dex"));

    // Only these bindings: jni's bind_java_type! calls AtomicBool::fetch_update.
    #[allow(deprecated, reason = "https://github.com/jni-rs/jni-rs/issues/846")]
    #[allow(clippy::too_many_arguments, reason = "ttsSpeak's binding: the utterance and its settings")]
    mod java {
        use jni::bind_java_type;

        bind_java_type! {
            pub(super) ColophonAndroid => "dev.colophon.ColophonAndroid",
            constructors {
                pub fn new(activity: android.app.Activity),
            },
            methods {
                pub fn open_link(address: JString) -> jboolean,
                pub fn reading_week(day: JString, time: JString, streak: JString, prompt: JString),
                pub fn save_session(token: JString) -> jboolean,
                pub fn load_session() -> JString,
                pub fn pick_avatar(request: jlong),
                pub fn pick_books(request: jlong, mime_types: JString[]),
                pub fn opened_with() -> JString[],
                pub fn save_document(request: jlong, name: JString, mime_type: JString, bytes: jbyte[]),
                pub fn share_text(title: JString, text: JString),
                pub fn open_media(name: JString, mime_type: JString, bytes: jbyte[]) -> jboolean,
                pub fn set_brightness(level: jfloat),
                pub fn set_orientation(orientation: jint),
                pub fn keep_screen_on(on: jboolean),
                pub fn set_immersive(on: jboolean),
                pub fn tts_speak(
                    id: jlong,
                    text: JString,
                    language: JString,
                    voice: JString,
                    rate: jfloat,
                    pitch: jfloat,
                    volume: jfloat,
                ) -> jboolean,
                pub fn tts_voices() -> JString[],
                pub fn tts_stop(),
                pub fn tts_shutdown(),
                pub fn media_open(labels: JString[], skip_ms: jlong),
                pub fn media_metadata(title: JString, artist: JString, album: JString, duration_ms: jlong),
                pub fn media_cover(cover: jbyte[]),
                pub fn media_playback(state: jint, position_ms: jlong, speed: jfloat),
                pub fn media_close(),
            },
            native_methods_export = false,
            native_methods {
                static fn books_picked {
                    sig = (request: jlong, paths: JString[]),
                    fn = super::on_books_picked,
                },
                static fn document_saved {
                    sig = (request: jlong, saved: jboolean),
                    fn = super::on_document_saved,
                },
                static fn import_name {
                    sig = (display_name: JString, mime_type: JString, taken: JString[]) -> JString,
                    fn = super::on_import_name,
                },
                static fn tts_started {
                    sig = (id: jlong),
                    fn = super::on_tts_started,
                },
                static fn tts_done {
                    sig = (id: jlong),
                    fn = super::on_tts_done,
                },
                static fn tts_error {
                    sig = (id: jlong, code: jint),
                    fn = super::on_tts_error,
                },
                static fn tts_range {
                    sig = (id: jlong, start: jint, end: jint),
                    fn = super::on_tts_range,
                },
                static fn media_action {
                    sig = (action: jint, seconds: jdouble),
                    fn = super::on_media_action,
                },
            },
        }
    }
    use java::{ColophonAndroid, ColophonAndroidAPI};

    static HELPER: OnceLock<Global<ColophonAndroid<'static>>> = OnceLock::new();
    static PICKS: Waiting<Vec<PathBuf>> = Waiting::new();
    static SAVES: Waiting<bool> = Waiting::new();

    /// Loads the Java half and registers its native methods, and makes
    /// [`AndroidSpeech`] colophon-audio's system speech and [`AndroidMedia`]
    /// colophon-media's system controls; once, at start.
    pub fn init(app: &AndroidApp) {
        if HELPER.get().is_some() {
            return;
        }
        match JavaVM::singleton().and_then(|vm| vm.attach_current_thread(|env| load(env, app))) {
            Ok(helper) => {
                let _ = HELPER.set(helper);
                install_system_backend(|| {
                    AndroidSpeech::new().map(|s| Box::new(s) as Box<dyn SpeechBackend>)
                });
                colophon_media::install_system_backend(|config, actions| {
                    AndroidMedia::new(config, actions).map(|m| Box::new(m) as Box<dyn Backend>)
                });
            }
            Err(e) => log::error!("android_bridge: {e}"),
        }
    }

    #[allow(unsafe_code)] // JNI: the activity android-activity holds, and the DEX in memory.
    fn load(env: &mut Env<'_>, app: &AndroidApp) -> jni::errors::Result<Global<ColophonAndroid<'static>>> {
        let activity = app.activity_as_ptr() as jni::sys::jobject;
        // SAFETY: a global reference that android-activity owns and keeps
        // valid while `app` lives; a `Cast` never deletes it.
        let activity = unsafe { env.as_cast_raw::<JObject>(&activity)? };
        let parent = env
            .call_method(&activity, jni_str!("getClassLoader"), jni_sig!(() -> java.lang.ClassLoader), &[])?
            .l()?;
        // SAFETY: DEX is static, and InMemoryDexClassLoader only reads it.
        let dex = unsafe { env.new_direct_byte_buffer(DEX.as_ptr().cast_mut(), DEX.len())? };
        let loader = env.new_object(
            jni_str!("dalvik/system/InMemoryDexClassLoader"),
            jni_sig!((buffer: java.nio.ByteBuffer, parent: java.lang.ClassLoader) -> void),
            &[JValue::Object(&dex), JValue::Object(&parent)],
        )?;
        let loader = JClassLoader::cast_local(env, loader)?;
        // Loads the class and registers its native methods.
        ColophonAndroidAPI::get(env, &LoaderContext::Loader(&loader))?;
        let helper = ColophonAndroid::new(env, &*activity)?;
        env.new_global_ref(&helper)
    }

    /// Runs `f` with JNI and the Java half, logging a failure as `what`;
    /// `None` without [`init`] or on failure.
    fn with_helper<T>(
        what: &str,
        f: impl FnOnce(&mut Env<'_>, &ColophonAndroid<'static>) -> jni::errors::Result<T>,
    ) -> Option<T> {
        let Some(helper) = HELPER.get() else {
            log::warn!("{what}: android_bridge::init has not run");
            return None;
        };
        JavaVM::singleton()
            .and_then(|vm| vm.attach_current_thread(|env| f(env, helper.as_ref())))
            .map_err(|e| log::error!("{what}: {e}"))
            .ok()
    }

    pub fn open_link(address: &str) -> bool {
        with_helper("open_link", |env, helper| {
            let address = JString::new(env, address)?;
            helper.open_link(env, &address)
        })
        .unwrap_or(false)
    }

    pub fn reading_week(day: &str, time: &str, streak: &str, prompt: &str) {
        with_helper("reading_week", |env, helper| {
            let day = JString::new(env, day)?;
            let time = JString::new(env, time)?;
            let streak = JString::new(env, streak)?;
            let prompt = JString::new(env, prompt)?;
            helper.reading_week(env, &day, &time, &streak, &prompt)
        });
    }

    /// Save an encrypted Connect session, or remove it with an empty token.
    pub fn save_session(token: &str) -> bool {
        with_helper("save_session", |env, helper| {
            let token = JString::new(env, token)?;
            helper.save_session(env, &token)
        })
        .unwrap_or(false)
    }

    pub fn load_session() -> Option<String> {
        with_helper("load_session", |env, helper| helper.load_session(env)?.try_to_string(env))
            .filter(|s| !s.is_empty())
    }

    /// None means cancellation. Read before the Java callback deletes its copy.
    pub fn pick_avatar(done: impl FnOnce(Option<std::io::Result<Vec<u8>>>) + Send + 'static) {
        let request = PICKS.add(Box::new(move |paths| done(paths.first().map(std::fs::read))));
        if with_helper("pick_avatar", |env, helper| helper.pick_avatar(env, request)).is_none() {
            PICKS.finish(request, Vec::new());
        }
    }

    /// Opens the system's file picker for books, several at once.
    /// `on_picked` gets the paths of their copies in the app's cache
    /// (`cache/import`), on another thread; none if the user cancels.
    pub fn pick_books(on_picked: impl FnOnce(Vec<PathBuf>) + Send + 'static) {
        let request = PICKS.add(Box::new(on_picked));
        let started = with_helper("pick_books", |env, helper| {
            let all: Vec<&str> = BOOK_MIME_TYPES.iter().chain(AUDIO_MIME_TYPES).copied().collect();
            let mime_types = string_array(env, &all)?;
            helper.pick_books(env, request, &mime_types)
        });
        if started.is_none() {
            PICKS.finish(request, Vec::new());
        }
    }

    /// Opens the system's file picker for fonts, several at once, like
    /// [`pick_books`]: `on_picked` gets the paths of their copies in the
    /// app's cache, on another thread; none if the user cancels.
    pub fn pick_fonts(on_picked: impl FnOnce(Vec<PathBuf>) + Send + 'static) {
        let request = PICKS.add(Box::new(on_picked));
        let started = with_helper("pick_fonts", |env, helper| {
            let mime_types = string_array(env, super::FONT_MIME_TYPES)?;
            helper.pick_books(env, request, &mime_types)
        });
        if started.is_none() {
            PICKS.finish(request, Vec::new());
        }
    }

    /// The books the app was opened with ("Open with", or shared to it),
    /// copied to the cache like picked ones; empty after the first call, or
    /// when the app comes back from the recent apps. It copies on the
    /// calling thread, which may take a while for a file in the cloud: the
    /// activity waits for `android_main` while it starts, so call it on a
    /// thread of its own if that matters.
    pub fn opened_with() -> Vec<PathBuf> {
        with_helper("opened_with", |env, helper| {
            let paths = helper.opened_with(env)?;
            strings(env, &paths)
        })
        .map(|paths| paths.into_iter().map(PathBuf::from).collect())
        .unwrap_or_default()
    }

    /// Asks the user where to save a file named `name` of type `mime`, and
    /// writes `bytes` there. `on_done` hears whether it was written, on
    /// another thread: false if the user cancels.
    pub fn save_document(
        name: &str,
        mime: &str,
        bytes: Vec<u8>,
        on_done: impl FnOnce(bool) + Send + 'static,
    ) {
        let request = SAVES.add(Box::new(on_done));
        let started = with_helper("save_document", |env, helper| {
            let name = JString::new(env, name)?;
            let mime = JString::new(env, if mime.is_empty() { "application/octet-stream" } else { mime })?;
            let bytes = env.byte_array_from_slice(&bytes)?;
            helper.save_document(env, request, &name, &mime, &bytes)
        });
        if started.is_none() {
            SAVES.finish(request, false);
        }
    }

    /// Offers `text` to other apps in the system's share sheet, under
    /// `title` (the subject of an email) when not empty.
    pub fn share_text(title: &str, text: &str) {
        with_helper("share_text", |env, helper| {
            let title = JString::new(env, title)?;
            let text = JString::new(env, text)?;
            helper.share_text(env, &title, &text)
        });
    }

    /// Opens a book's video (or other media file), `bytes` named `name`,
    /// in the app the user picks to play it. False if it could not be
    /// handed over.
    pub fn open_media(name: &str, mime: &str, bytes: &[u8]) -> bool {
        with_helper("open_media", |env, helper| {
            let name = JString::new(env, name)?;
            let mime = JString::new(env, mime)?;
            let bytes = env.byte_array_from_slice(bytes)?;
            helper.open_media(env, &name, &mime, &bytes)
        })
        .unwrap_or(false)
    }

    /// The screen's brightness while the app shows, 0.01 to 1; `None`
    /// follows the system's.
    pub fn set_brightness(level: Option<f32>) {
        with_helper("set_brightness", |env, helper| helper.set_brightness(env, window_brightness(level)));
    }

    /// Holds the screen in an orientation, or lets it turn.
    pub fn set_orientation(lock: Orientation) {
        with_helper("set_orientation", |env, helper| helper.set_orientation(env, lock.android_value()));
    }

    /// Hides the status and navigation bars (a swipe from an edge shows them
    /// for a moment over the app), or shows them again. Slint's safe area
    /// follows on Android 11 and newer, where its helper reads the visible
    /// bars: it shrinks to the display cutout. On 9 and 10 the helper reads
    /// stable insets, so the bars' room stays empty.
    pub fn set_immersive(on: bool) {
        with_helper("set_immersive", |env, helper| helper.set_immersive(env, on));
    }

    /// Keeps the screen from turning off while the app shows.
    pub fn keep_screen_on(on: bool) {
        with_helper("keep_screen_on", |env, helper| helper.keep_screen_on(env, on));
    }

    /// What the speech callbacks need: where events go, and each utterance's
    /// text, to turn Java's UTF-16 offsets into byte ranges.
    struct Speaking {
        sink: Option<EventSink>,
        texts: BTreeMap<jlong, String>,
    }

    static SPEAKING: Mutex<Speaking> = Mutex::new(Speaking { sink: None, texts: BTreeMap::new() });

    fn speaking() -> std::sync::MutexGuard<'static, Speaking> {
        SPEAKING.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Android's TextToSpeech, for colophon-audio's `Speaker`: the voices
    /// the reader installed, words reported as they are spoken (Android 8
    /// and newer, with engines that tell). The engine starts on first use
    /// (the call waits for it, a few seconds at most) and stops when this is
    /// dropped. One at a time.
    #[derive(Debug)]
    pub struct AndroidSpeech(());

    impl AndroidSpeech {
        /// Fails without [`init`].
        pub fn new() -> Result<AndroidSpeech, SpeechError> {
            if HELPER.get().is_none() {
                return Err(SpeechError::Unavailable("android_bridge::init has not run".into()));
            }
            Ok(AndroidSpeech(()))
        }
    }

    impl SpeechBackend for AndroidSpeech {
        fn voices(&mut self) -> Result<Vec<Voice>, SpeechError> {
            let lines = with_helper("tts_voices", |env, helper| {
                let lines = helper.tts_voices(env)?;
                strings(env, &lines)
            })
            .ok_or_else(|| SpeechError::Unavailable("TextToSpeech is not available".into()))?;
            let voices = lines.iter().filter_map(|line| parse_voice_line(line));
            Ok(voices
                .map(|v| Voice { id: v.id, name: v.name, language: v.language, local: v.local })
                .collect())
        }

        fn speak(&mut self, request: &SpeakRequest<'_>, events: &EventSink) -> Result<(), SpeechError> {
            let id = jlong::try_from(request.id)
                .map_err(|_| SpeechError::Failed("utterance id too large".into()))?;
            {
                let mut speaking = speaking();
                speaking.sink = Some(events.clone());
                speaking.texts.insert(id, request.text.to_string());
            }
            let queued = with_helper("tts_speak", |env, helper| {
                let text = JString::new(env, request.text)?;
                let language = JString::new(env, request.lang.unwrap_or_default().replace('_', "-"))?;
                let voice = JString::new(env, request.voice.unwrap_or_default())?;
                helper.tts_speak(
                    env,
                    id,
                    &text,
                    &language,
                    &voice,
                    request.rate,
                    request.pitch,
                    request.volume,
                )
            });
            if queued == Some(true) {
                return Ok(());
            }
            speaking().texts.remove(&id);
            Err(match queued {
                None => SpeechError::Unavailable("TextToSpeech is not available".into()),
                Some(_) => SpeechError::Failed("TextToSpeech did not take the text".into()),
            })
        }

        fn stop(&mut self) {
            speaking().texts.clear();
            with_helper("tts_stop", |env, helper| helper.tts_stop(env));
        }

        fn queue_depth(&self) -> usize {
            // The next sentence waits in TextToSpeech's queue: no gap.
            2
        }
    }

    impl Drop for AndroidSpeech {
        fn drop(&mut self) {
            with_helper("tts_shutdown", |env, helper| helper.tts_shutdown(env));
            let mut speaking = speaking();
            speaking.sink = None;
            speaking.texts.clear();
        }
    }

    /// Sends the event `make` makes from utterance `id`'s text, if it is
    /// still being spoken; `last` forgets it.
    fn send_speech(id: jlong, last: bool, make: impl FnOnce(&str) -> Option<BackendEvent>) {
        let mut speaking = speaking();
        let Some(event) = speaking.texts.get(&id).map(|text| make(text)) else { return };
        if last {
            speaking.texts.remove(&id);
        }
        let sink = speaking.sink.clone();
        // Not under the lock.
        drop(speaking);
        if let (Some(sink), Some(event), Ok(id)) = (sink, event, u64::try_from(id)) {
            sink.send(id, event);
        }
    }

    fn on_tts_started<'local>(
        _env: &mut Env<'local>,
        _class: JClass<'local>,
        id: jlong,
    ) -> jni::errors::Result<()> {
        send_speech(id, false, |_| Some(BackendEvent::Started));
        Ok(())
    }

    fn on_tts_done<'local>(
        _env: &mut Env<'local>,
        _class: JClass<'local>,
        id: jlong,
    ) -> jni::errors::Result<()> {
        send_speech(id, true, |_| Some(BackendEvent::Finished));
        Ok(())
    }

    fn on_tts_error<'local>(
        _env: &mut Env<'local>,
        _class: JClass<'local>,
        id: jlong,
        code: jint,
    ) -> jni::errors::Result<()> {
        send_speech(id, true, |_| Some(BackendEvent::Error(tts_error_message(code).into())));
        Ok(())
    }

    fn on_tts_range<'local>(
        _env: &mut Env<'local>,
        _class: JClass<'local>,
        id: jlong,
        start: jint,
        end: jint,
    ) -> jni::errors::Result<()> {
        send_speech(id, false, |text| {
            let range = usize::try_from(start).ok()?..usize::try_from(end).ok()?;
            utf16_range_to_utf8(text, range).map(BackendEvent::Word)
        });
        Ok(())
    }

    /// Who has the media controls, and where what the user asks goes.
    struct Media {
        /// The newest [`AndroidMedia`]'s number; 0 for none.
        owner: u64,
        actions: Option<ActionSink>,
    }

    static MEDIA: Mutex<Media> = Mutex::new(Media { owner: 0, actions: None });
    static MEDIA_OWNERS: AtomicU64 = AtomicU64::new(1);

    fn media() -> std::sync::MutexGuard<'static, Media> {
        MEDIA.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Android's media controls, for colophon-media: a `MediaSession` (the
    /// lock screen, quick settings, Bluetooth and headset buttons) with its
    /// media notification, the audio focus, a pause when the headphones are
    /// unplugged, and while the book plays a foreground service and a wake
    /// lock, so that it plays on in the background (see the Java half's
    /// `MediaPlayback` and `PlaybackService`; the service needs the APK to
    /// carry the Java code and the manifest to declare it). One at a time: a
    /// newer one takes over, and an older one then does nothing.
    #[derive(Debug)]
    pub struct AndroidMedia {
        owner: u64,
    }

    impl AndroidMedia {
        /// Fails without [`init`].
        pub fn new(config: &Config, actions: ActionSink) -> Result<AndroidMedia, MediaError> {
            if HELPER.get().is_none() {
                return Err(MediaError::Unavailable("android_bridge::init has not run".into()));
            }
            let owner = MEDIA_OWNERS.fetch_add(1, Ordering::Relaxed);
            *media() = Media { owner, actions: Some(actions) };
            let opened = with_helper("media_open", |env, helper| {
                let labels = string_array(env, &media_labels(&config.labels))?;
                helper.media_open(env, &labels, millis(config.skip))
            });
            if opened.is_none() {
                *media() = Media { owner: 0, actions: None };
                return Err(MediaError::Unavailable("no media session".into()));
            }
            Ok(AndroidMedia { owner })
        }

        fn is_current(&self) -> bool {
            media().owner == self.owner
        }
    }

    impl Backend for AndroidMedia {
        fn set_metadata(&mut self, metadata: &Metadata, cover_changed: bool) -> Result<(), MediaError> {
            if !self.is_current() {
                return Ok(());
            }
            with_helper("media_metadata", |env, helper| {
                let title = JString::new(env, &metadata.title)?;
                let artist = JString::new(env, metadata.author.as_deref().unwrap_or_default())?;
                let album = JString::new(env, metadata.album.as_deref().unwrap_or_default())?;
                let duration = metadata.duration.map_or(-1, millis);
                helper.media_metadata(env, &title, &artist, &album, duration)?;
                if cover_changed {
                    let cover = env.byte_array_from_slice(metadata.cover.as_deref().unwrap_or_default())?;
                    helper.media_cover(env, &cover)?;
                }
                Ok(())
            })
            .ok_or_else(|| MediaError::Failed("the media session did not take the metadata".into()))
        }

        fn set_playback(&mut self, update: &PlaybackUpdate) -> Result<(), MediaError> {
            // Android moves a playing position on by itself.
            if !update.is_news() || !self.is_current() {
                return Ok(());
            }
            let (state, position) = media_state(&update.playback);
            with_helper("media_playback", |env, helper| {
                helper.media_playback(env, state, position, update.speed)
            })
            .ok_or_else(|| MediaError::Failed("the media session did not take the playback".into()))
        }
    }

    impl Drop for AndroidMedia {
        fn drop(&mut self) {
            {
                let mut media = media();
                if media.owner != self.owner {
                    return;
                }
                *media = Media { owner: 0, actions: None };
            }
            with_helper("media_close", |env, helper| helper.media_close(env));
        }
    }

    fn on_media_action<'local>(
        _env: &mut Env<'local>,
        _class: JClass<'local>,
        action: jint,
        seconds: jdouble,
    ) -> jni::errors::Result<()> {
        // Not under the lock: the app may make or drop controls in return.
        let actions = media().actions.clone();
        match (media_action(action, seconds), actions) {
            (Some(action), Some(actions)) => actions.send(action),
            (None, _) => log::warn!("android_bridge: unknown media action {action} ({seconds})"),
            (Some(_), None) => {}
        }
        Ok(())
    }

    fn string_array<'local>(
        env: &mut Env<'local>,
        items: &[&str],
    ) -> jni::errors::Result<JObjectArray<'local, JString<'local>>> {
        let array = JObjectArray::<JString>::new(env, items.len(), JString::null())?;
        for (i, item) in items.iter().enumerate() {
            let item = JString::new(env, item)?;
            array.set_element(env, i, &item)?;
            env.delete_local_ref(item);
        }
        Ok(array)
    }

    /// The strings of a Java `String[]`, which may be null; nulls skipped.
    fn strings(env: &mut Env<'_>, array: &JObjectArray<'_, JString<'_>>) -> jni::errors::Result<Vec<String>> {
        if array.is_null() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for i in 0..array.len(env)? {
            // Freed one by one: a pick may hold hundreds of books.
            let item = array.get_element(env, i)?;
            if !item.is_null() {
                out.push(item.try_to_string(env)?);
            }
            env.delete_local_ref(item);
        }
        Ok(out)
    }

    fn on_books_picked<'local>(
        env: &mut Env<'local>,
        _class: JClass<'local>,
        request: jlong,
        paths: JObjectArray<'local, JString<'local>>,
    ) -> jni::errors::Result<()> {
        let paths = strings(env, &paths)?;
        PICKS.finish(request, paths.into_iter().map(PathBuf::from).collect());
        Ok(())
    }

    fn on_document_saved<'local>(
        _env: &mut Env<'local>,
        _class: JClass<'local>,
        request: jlong,
        saved: jboolean,
    ) -> jni::errors::Result<()> {
        SAVES.finish(request, saved);
        Ok(())
    }

    fn on_import_name<'local>(
        env: &mut Env<'local>,
        _class: JClass<'local>,
        display_name: JString<'local>,
        mime_type: JString<'local>,
        taken: JObjectArray<'local, JString<'local>>,
    ) -> jni::errors::Result<JString<'local>> {
        let text = |env: &mut Env<'local>, s: &JString<'local>| {
            if s.is_null() { Ok(String::new()) } else { s.try_to_string(env) }
        };
        let display_name = text(env, &display_name)?;
        let mime_type = text(env, &mime_type)?;
        let taken = strings(env, &taken)?;
        JString::new(env, import_name(&display_name, &mime_type, &taken))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mime_types_are_plain_and_unique() {
        for (i, mime) in BOOK_MIME_TYPES.iter().enumerate() {
            let (kind, sub) = mime.split_once('/').expect(mime);
            assert!(!kind.is_empty() && !sub.is_empty() && !sub.contains('/'), "{mime}");
            assert_eq!(*mime, mime.to_ascii_lowercase());
            assert!(!BOOK_MIME_TYPES[..i].contains(mime), "{mime} twice");
        }
        assert_eq!(BOOK_MIME_TYPES[0], "application/epub+zip");
    }

    #[test]
    fn every_book_type_has_an_extension() {
        for mime in BOOK_MIME_TYPES.iter().filter(|m| **m != "application/octet-stream") {
            assert!(extension_for(mime).is_some(), "{mime}");
        }
        for mime in AUDIO_MIME_TYPES {
            assert!(extension_for(mime).is_some(), "{mime}");
        }
        for (mime, _) in EXTENSIONS {
            assert!(BOOK_MIME_TYPES.contains(mime) || AUDIO_MIME_TYPES.contains(mime), "{mime}");
        }
    }

    /// The manifest's "Open with" filter takes every type the picker offers.
    #[test]
    fn manifest_opens_every_book_type() {
        let manifest = include_str!("../../ui-slint/android/AndroidManifest.xml");
        let view =
            manifest.split("<intent-filter").find(|f| f.contains("android.intent.action.VIEW")).unwrap();
        for mime in BOOK_MIME_TYPES {
            assert!(view.contains(&format!("android:mimeType=\"{mime}\"")), "{mime}");
        }
        assert!(view.contains("android:scheme=\"content\"") && view.contains("android:scheme=\"file\""));
    }

    #[test]
    fn names_keep_what_they_can() {
        let none: &[String] = &[];
        assert_eq!(import_name("Don Quijote.epub", "application/epub+zip", none), "Don Quijote.epub");
        assert_eq!(import_name("Cien años.EPUB", "application/octet-stream", none), "Cien años.EPUB");
        assert_eq!(import_name("La Regenta.fb2", "", none), "La Regenta.fb2");
        // A wrong type does not change a book's own extension.
        assert_eq!(import_name("Notas.md", "text/plain", none), "Notas.md");
    }

    #[test]
    fn names_get_their_type_extension() {
        let none: &[String] = &[];
        assert_eq!(
            import_name("Fortunata y Jacinta", "application/epub+zip", none),
            "Fortunata y Jacinta.epub"
        );
        assert_eq!(import_name("Capítulo 1.2", "application/pdf", none), "Capítulo 1.2.pdf");
        assert_eq!(import_name("Atlas", "image/vnd.djvu", none), "Atlas.djvu");
        assert_eq!(import_name("Atlas.djv", "image/x-djvu", none), "Atlas.djv");
        assert_eq!(import_name("notes", "text/plain; charset=utf-8", none), "notes.txt");
        assert_eq!(import_name("data.bin", "application/octet-stream", none), "data.bin");
        assert_eq!(import_name("", "application/x-mobipocket-ebook", none), "book.mobi");
        assert_eq!(import_name("", "", none), "book");
    }

    #[test]
    fn names_lose_paths_and_unsafe_characters() {
        let none: &[String] = &[];
        assert_eq!(import_name("primary:Download/Books/Niebla.epub", "", none), "Niebla.epub");
        assert_eq!(import_name("..\\..\\x.epub", "", none), "x.epub");
        assert_eq!(import_name("../../etc/passwd", "", none), "passwd");
        assert_eq!(import_name("..", "application/epub+zip", none), "book.epub");
        assert_eq!(import_name(".hidden.epub", "", none), "hidden.epub");
        assert_eq!(import_name("  Marianela.epub  ", "", none), "Marianela.epub");
        assert_eq!(import_name("¿Qué? \"Sí\": <1|2>*.epub", "", none), "¿Qué_ _Sí__ _1_2__.epub");
        assert_eq!(import_name("a\u{0}b\nc.txt", "", none), "a_b_c.txt");
    }

    #[test]
    fn long_names_are_shortened_whole() {
        let none: &[String] = &[];
        let name = import_name(&format!("{}.epub", "ñ".repeat(200)), "", none);
        assert!(name.len() <= MAX_NAME, "{}", name.len());
        assert!(name.ends_with("ñ.epub"), "{name}");
        let taken = vec![name.clone()];
        let second = import_name(&format!("{}.epub", "ñ".repeat(200)), "", &taken);
        assert!(second.len() <= MAX_NAME && second.ends_with(" (2).epub"), "{second}");
    }

    #[test]
    fn taken_names_get_a_number() {
        let taken = vec!["Niebla.epub".to_string(), "Niebla (2).epub".to_string()];
        assert_eq!(import_name("Niebla.epub", "", &taken), "Niebla (3).epub");
        assert_eq!(import_name("Niebla", "", &taken[..1]), "Niebla");
        assert_eq!(import_name("Niebla", "application/epub+zip", &taken[..1]), "Niebla (2).epub");
    }

    #[test]
    fn brightness_stays_in_range() {
        assert_eq!(window_brightness(None), -1.0);
        assert_eq!(window_brightness(Some(f32::NAN)), -1.0);
        assert_eq!(window_brightness(Some(0.0)), 0.01);
        assert_eq!(window_brightness(Some(0.5)), 0.5);
        assert_eq!(window_brightness(Some(3.0)), 1.0);
    }

    #[test]
    fn orientations_are_androids() {
        assert_eq!(Orientation::default(), Orientation::Auto);
        assert_eq!(Orientation::Auto.android_value(), -1);
        assert_eq!(Orientation::Locked.android_value(), 14);
    }

    #[test]
    fn reads_voice_lines() {
        assert_eq!(
            parse_voice_line("es-es-x-eea-local\tes-ES\t1\tespañol (España)"),
            Some(VoiceLine {
                id: "es-es-x-eea-local".into(),
                name: "español (España) (es-es-x-eea-local)".into(),
                language: "es-ES".into(),
                local: true,
            })
        );
        let network = parse_voice_line("en-us-x-tpd-network\ten-US\t0\t").unwrap();
        assert_eq!((network.name.as_str(), network.local), ("en-us-x-tpd-network", false));
        assert_eq!(parse_voice_line(""), None);
        assert_eq!(parse_voice_line("\tes\t1\tx"), None);
    }

    #[test]
    fn tts_errors_have_words() {
        assert_eq!(tts_error_message(-9), "the voice is still being downloaded");
        assert_eq!(tts_error_message(-1), "the speech engine failed");
    }

    /// The Java half's numbers for actions, states and texts are these.
    #[test]
    fn media_codes_are_the_java_halfs() {
        let java = include_str!("../java/dev/colophon/MediaPlayback.java");
        let constant = |name: &str| -> i32 {
            let line = java.lines().find(|l| l.contains(&format!(" int {name} = "))).expect(name);
            line.split('=').nth(1).unwrap().trim().trim_end_matches(';').parse().unwrap()
        };
        let actions = [
            ("ACTION_PLAY", Action::Play),
            ("ACTION_PAUSE", Action::Pause),
            ("ACTION_TOGGLE", Action::Toggle),
            ("ACTION_NEXT", Action::Next),
            ("ACTION_PREVIOUS", Action::Previous),
            ("ACTION_SEEK_BY", Action::SeekBy(-30.0)),
            ("ACTION_SET_POSITION", Action::SetPosition(Duration::from_millis(1500))),
            ("ACTION_STOP", Action::Stop),
        ];
        for (name, action) in actions {
            let seconds = match action {
                Action::SeekBy(seconds) => seconds,
                Action::SetPosition(at) => at.as_secs_f64(),
                _ => 0.0,
            };
            assert_eq!(media_action(constant(name), seconds), Some(action), "{name}");
        }

        let at = Duration::from_millis(61_250);
        assert_eq!(media_state(&Playback::Stopped), (constant("STATE_STOPPED"), 0));
        assert_eq!(media_state(&Playback::Paused { position: at }), (constant("STATE_PAUSED"), 61_250));
        assert_eq!(media_state(&Playback::Playing { position: at }), (constant("STATE_PLAYING"), 61_250));

        let labels = Labels::for_language("es", Duration::from_secs(30));
        let sent = media_labels(&labels);
        let texts = [
            ("LABEL_CHANNEL", &labels.channel),
            ("LABEL_PLAY", &labels.play),
            ("LABEL_PAUSE", &labels.pause),
            ("LABEL_PREVIOUS", &labels.previous),
            ("LABEL_NEXT", &labels.next),
            ("LABEL_BACK", &labels.back),
            ("LABEL_FORWARD", &labels.forward),
        ];
        for (name, text) in texts {
            assert_eq!(sent[constant(name) as usize], text.as_str(), "{name}");
        }
    }

    #[test]
    fn media_actions_need_their_seconds() {
        assert_eq!(media_action(5, f64::NAN), None);
        assert_eq!(media_action(6, -1.0), None);
        assert_eq!(media_action(8, 0.0), None);
        assert_eq!(millis(Duration::MAX), i64::MAX);
    }

    /// The app's manifest declares the playback service, as a media one,
    /// with its permissions, and has the code for it.
    #[test]
    fn manifest_declares_the_playback_service() {
        let manifest = include_str!("../../ui-slint/android/AndroidManifest.xml");
        let service = manifest.split("<service").nth(1).expect("no service").split("/>").next().unwrap();
        assert!(service.contains("android:name=\"dev.colophon.PlaybackService\""), "{service}");
        assert!(service.contains("android:foregroundServiceType=\"mediaPlayback\""), "{service}");
        assert!(service.contains("android:exported=\"false\""), "{service}");
        for permission in
            ["FOREGROUND_SERVICE", "FOREGROUND_SERVICE_MEDIA_PLAYBACK", "POST_NOTIFICATIONS", "WAKE_LOCK"]
        {
            let line = format!("<uses-permission android:name=\"android.permission.{permission}\" />");
            assert!(manifest.contains(&line), "{permission}");
        }
        assert!(manifest.contains("android:hasCode=\"true\""));
    }

    #[test]
    fn requests_finish_once() {
        let waiting: Waiting<u32> = Waiting::new();
        let (send, receive) = std::sync::mpsc::channel();
        let first = waiting.add(Box::new(move |n| send.send(n).unwrap()));
        let second = waiting.add(Box::new(|_| panic!("not finished")));
        assert_ne!(first, second);
        waiting.finish(first, 7);
        waiting.finish(first, 8);
        assert_eq!(receive.try_iter().collect::<Vec<_>>(), [7]);
    }
}
