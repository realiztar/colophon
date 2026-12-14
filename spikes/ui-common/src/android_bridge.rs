//! What the Android app asks of the system beyond Slint: books in through
//! the system's file picker or "Open with", files out, sharing, and the
//! reader's screen (brightness, orientation, immersive mode, staying on).
//!
//! The Java half, `java/dev/colophon/ColophonAndroid.java`, is compiled to
//! DEX by build.rs and loaded from memory, as Slint does with its own helper:
//! the activity is a NativeActivity with no Java code of its own. Call
//! [`init`] once at start. The rest may be called from any thread, Slint's
//! included; without `init` they do nothing, and requests end empty. Results
//! come on another thread: hand them to Slint with `invoke_from_event_loop`.
//!
//! Only the platform-free parts build off Android, for their tests.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Mutex, PoisonError};

#[cfg(target_os = "android")]
pub use platform::{
    init, keep_screen_on, opened_with, pick_books, save_document, set_brightness, set_immersive,
    set_orientation, share_text,
};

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
    "application/octet-stream",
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
    use std::path::PathBuf;
    use std::sync::OnceLock;

    use android_activity::AndroidApp;
    use jni::objects::{JClass, JClassLoader, JObject, JObjectArray, JString, JValue, LoaderContext};
    use jni::refs::Global;
    use jni::sys::{jboolean, jlong};
    use jni::{Env, JavaVM, jni_sig, jni_str};

    use super::{BOOK_MIME_TYPES, Orientation, Waiting, import_name, window_brightness};

    /// The Java half, compiled by build.rs.
    const DEX: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/classes.dex"));

    // Only these bindings: jni's bind_java_type! calls AtomicBool::fetch_update.
    #[allow(deprecated, reason = "https://github.com/jni-rs/jni-rs/issues/846")]
    mod java {
        use jni::bind_java_type;

        bind_java_type! {
            pub(super) ColophonAndroid => "dev.colophon.ColophonAndroid",
            constructors {
                pub fn new(activity: android.app.Activity),
            },
            methods {
                pub fn pick_books(request: jlong, mime_types: JString[]),
                pub fn opened_with() -> JString[],
                pub fn save_document(request: jlong, name: JString, mime_type: JString, bytes: jbyte[]),
                pub fn share_text(title: JString, text: JString),
                pub fn set_brightness(level: jfloat),
                pub fn set_orientation(orientation: jint),
                pub fn keep_screen_on(on: jboolean),
                pub fn set_immersive(on: jboolean),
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
            },
        }
    }
    use java::{ColophonAndroid, ColophonAndroidAPI};

    static HELPER: OnceLock<Global<ColophonAndroid<'static>>> = OnceLock::new();
    static PICKS: Waiting<Vec<PathBuf>> = Waiting::new();
    static SAVES: Waiting<bool> = Waiting::new();

    /// Loads the Java half and registers its native methods; once, at start.
    pub fn init(app: &AndroidApp) {
        if HELPER.get().is_some() {
            return;
        }
        match JavaVM::singleton().and_then(|vm| vm.attach_current_thread(|env| load(env, app))) {
            Ok(helper) => {
                let _ = HELPER.set(helper);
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

    /// Opens the system's file picker for books, several at once.
    /// `on_picked` gets the paths of their copies in the app's cache
    /// (`cache/import`), on another thread; none if the user cancels.
    pub fn pick_books(on_picked: impl FnOnce(Vec<PathBuf>) + Send + 'static) {
        let request = PICKS.add(Box::new(on_picked));
        let started = with_helper("pick_books", |env, helper| {
            let mime_types = string_array(env, BOOK_MIME_TYPES)?;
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
        for (mime, _) in EXTENSIONS {
            assert!(BOOK_MIME_TYPES.contains(mime), "{mime}");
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
