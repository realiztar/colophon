//! The system's media controls for Colophon's audiobooks: the player that
//! the desktop or the phone shows outside the app, and the buttons of
//! keyboards, headsets and lock screens.
//!
//! - Linux: MPRIS over D-Bus, in pure Rust (zbus). GNOME's and KDE's media
//!   players, the media keys and `playerctl` use it. MPRIS takes the cover as
//!   a URL, so it goes to a file in the cache folder while it is shown.
//! - Windows: the System Media Transport Controls of the app's window
//!   (through souvlaki): the media flyout, the lock screen and the keyboard's
//!   media keys. They need the window's handle, [`Config::window`].
//! - Android: a `MediaSession` with its media notification, which the lock
//!   screen, quick settings, Bluetooth and headsets use, and a foreground
//!   service while the book plays, so that it goes on with the screen off or
//!   another app in front. It needs the app's Java helper, so the app brings
//!   it in with [`install_system_backend`]: colophon-spike-ui's
//!   `android_bridge::init` does. It also takes the audio focus while the
//!   book plays and asks for a pause when another app takes it or the
//!   headphones are unplugged.
//! - Elsewhere [`MediaControls::new`] fails with [`Error::Unavailable`].
//!
//! # In the app
//!
//! Make one [`MediaControls`] when a book is loaded into the player, keep it
//! as long as the player lives (after the player screen closes too, while a
//! mini player plays the book) and drop it when the book is closed: the
//! controls go away with it. On Linux the desktop shows a player while it
//! exists, so do not make one before there is something to play.
//!
//! - [`MediaControls::set_metadata`] when the book is loaded and at every
//!   `PlayerEvent::Chapter`. The controls show one chapter at a time, as the
//!   player screen does: `title` is the chapter's, `album` the book's,
//!   `author` the book's author, `cover` the book's cover (the same bytes
//!   every time cost nothing: only a new cover is passed on), and `duration`
//!   the chapter's length. A seek bar over a whole 20-hour book would be of
//!   little use.
//! - [`MediaControls::set_playback`] at every `PlayerEvent::Playing` and
//!   `PlayerEvent::Progress`, with the position in the chapter
//!   (`progress.position.seconds`). Calling it four times a second costs
//!   nothing: the systems move the position on by themselves, so this crate
//!   tells them only when playback starts, pauses or stops, or the position
//!   is not where they would put it (a seek, a new chapter). After
//!   `PlayerEvent::Ended`, `Paused` at the end.
//! - [`MediaControls::set_speed`] when the speed changes, so that the
//!   systems move the position on at the book's pace.
//! - `on_action` runs on another thread (D-Bus's, Windows', Android's main
//!   thread): hand the [`Action`] to the app's event loop
//!   (`slint::invoke_from_event_loop`, or `upgrade_in_event_loop` on a weak
//!   handle) and act there: `Play` and `Pause` to the player, `Toggle` the
//!   way the play button does, `Next` and `Previous` to the next and previous
//!   chapter, `SeekBy` to `Player::skip`, `SetPosition` to a place in the
//!   current chapter, `Stop` to a pause (the user dismissed the controls:
//!   the app may also close the book). The player's own events then bring
//!   the controls up to date: do not set the playback from `on_action`.
//!
//! On Windows, pass the main window's `HWND` in [`Config::window`], once
//! the window is shown: with Slint's `raw-window-handle-06` feature,
//! `app.window().window_handle()` implements raw-window-handle's
//! `HasWindowHandle`, whose `RawWindowHandle::Win32` has the `hwnd`
//! (`hwnd.get()`). On Android, [`Config::labels`] are the notification's
//! texts, in the app's language.
//!
//! ```no_run
//! use std::time::Duration;
//!
//! use colophon_media::{Action, Config, MediaControls, Metadata, Playback};
//!
//! let config = Config::new("es");
//! let mut controls = MediaControls::new(&config, |action: Action| {
//!     // Into the app's event loop, to the player.
//!     println!("{action:?}");
//! })?;
//! controls.set_metadata(&Metadata {
//!     title: "Capítulo 1".into(),
//!     author: Some("Benito Pérez Galdós".into()),
//!     album: Some("Marianela".into()),
//!     cover: None,
//!     duration: Some(Duration::from_secs(1260)),
//! });
//! controls.set_playback(Playback::Playing { position: Duration::from_secs(42) });
//! # Ok::<(), colophon_media::Error>(())
//! ```

#[cfg(any(target_os = "linux", windows))]
mod cover;
#[cfg(target_os = "linux")]
mod mpris;
#[cfg(windows)]
mod smtc;
mod tracker;

use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tracker::Tracker;

/// What the user asked of the controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    Play,
    Pause,
    /// Play if paused, pause if playing.
    Toggle,
    /// The next chapter.
    Next,
    /// The previous chapter (or the start of this one, as the player does).
    Previous,
    /// Forward this many seconds, or back if negative.
    SeekBy(f64),
    /// To this place in what the metadata names (the chapter).
    SetPosition(Duration),
    /// Stop: the user pressed stop or dismissed the controls.
    Stop,
}

/// What plays: one chapter of a book, as the controls show it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Metadata {
    /// The chapter's title (or the book's, for a book without chapters).
    pub title: String,
    /// The book's author.
    pub author: Option<String>,
    /// The book's title.
    pub album: Option<String>,
    /// The book's cover: a JPEG or PNG file's bytes.
    pub cover: Option<Vec<u8>>,
    /// The length of what `title` names; the positions of
    /// [`MediaControls::set_playback`] count from its start.
    pub duration: Option<Duration>,
}

/// Whether the book plays, and where.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Playback {
    Playing {
        position: Duration,
    },
    Paused {
        position: Duration,
    },
    /// Nothing to resume.
    #[default]
    Stopped,
}

impl Playback {
    /// The position, unless stopped.
    pub fn position(&self) -> Option<Duration> {
        match self {
            Playback::Playing { position } | Playback::Paused { position } => Some(*position),
            Playback::Stopped => None,
        }
    }

    pub fn is_playing(&self) -> bool {
        matches!(self, Playback::Playing { .. })
    }
}

/// The texts the controls show where the system has none of its own: the
/// Android notification's (its channel, as the system's settings list it,
/// and its buttons, which screen readers say).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Labels {
    /// The notification channel's name.
    pub channel: String,
    pub play: String,
    pub pause: String,
    pub previous: String,
    pub next: String,
    /// Back [`Config::skip`].
    pub back: String,
    /// Forward [`Config::skip`].
    pub forward: String,
}

impl Labels {
    /// The texts in `language` (a BCP 47 tag or a POSIX locale: Spanish for
    /// "es", "es-AR"..., else English), the buttons skipping `skip`. They
    /// are the player screen's.
    pub fn for_language(language: &str, skip: Duration) -> Labels {
        let seconds = skip.as_secs();
        let spanish =
            language.split(['-', '_', '.', '@']).next().is_some_and(|l| l.eq_ignore_ascii_case("es"));
        if spanish {
            Labels {
                channel: "Reproducción de audiolibros".into(),
                play: "Reproducir".into(),
                pause: "Pausar".into(),
                previous: "Capítulo anterior".into(),
                next: "Capítulo siguiente".into(),
                back: format!("Atrás {seconds} segundos"),
                forward: format!("Adelante {seconds} segundos"),
            }
        } else {
            Labels {
                channel: "Audiobook playback".into(),
                play: "Play".into(),
                pause: "Pause".into(),
                previous: "Previous chapter".into(),
                next: "Next chapter".into(),
                back: format!("Back {seconds} seconds"),
                forward: format!("Forward {seconds} seconds"),
            }
        }
    }
}

/// How to make the controls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// The app's name, as the system shows it (MPRIS's `Identity`).
    pub name: String,
    /// The app's id: MPRIS's bus name is `org.mpris.MediaPlayer2.` and this
    /// (with `.instance` and the process id after it when another Colophon
    /// has it). Letters, digits and `_`.
    pub id: String,
    /// Windows: the app's main window, an `HWND`. Its controls are the
    /// window's, so without it there are none.
    pub window: Option<isize>,
    /// How far the back and forward buttons go: Windows' rewind and fast
    /// forward, Android's notification buttons.
    pub skip: Duration,
    /// The texts of Android's notification.
    pub labels: Labels,
    /// Where the cover is kept as a file while it is shown (MPRIS and
    /// Windows take it so); by default `colophon-media` in the system's
    /// cache folder.
    pub cache_dir: Option<PathBuf>,
}

/// How far the player screen's buttons skip.
const SKIP: Duration = Duration::from_secs(30);

impl Config {
    /// Colophon's, with texts in `language` (see [`Labels::for_language`]).
    pub fn new(language: &str) -> Config {
        Config {
            name: "Colophon".into(),
            id: "colophon".into(),
            window: None,
            skip: SKIP,
            labels: Labels::for_language(language, SKIP),
            cache_dir: None,
        }
    }
}

impl Default for Config {
    fn default() -> Config {
        Config::new("en")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// No media controls here: not this system, no session bus, no window,
    /// no backend installed.
    #[error("{0}")]
    Unavailable(String),
    #[error("{0}")]
    Failed(String),
}

/// Where a backend sends what the user asks, from any thread.
#[derive(Clone)]
pub struct ActionSink(Arc<dyn Fn(Action) + Send + Sync>);

impl std::fmt::Debug for ActionSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ActionSink")
    }
}

impl ActionSink {
    pub fn new(f: impl Fn(Action) + Send + Sync + 'static) -> ActionSink {
        ActionSink(Arc::new(f))
    }

    pub fn send(&self, action: Action) {
        (self.0)(action);
    }
}

/// A change of playback, as [`MediaControls`] passes it on to its backend.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlaybackUpdate {
    pub playback: Playback,
    /// The player's speed (1 is normal).
    pub speed: f32,
    /// Playing, paused or stopped is new, or the speed is.
    pub state_changed: bool,
    /// The position is not where the system, moving it on since it was last
    /// told, would have it: a seek, a new chapter.
    pub jumped: bool,
}

impl PlaybackUpdate {
    /// Whether the system needs to hear of it. Otherwise it is only the
    /// latest position, which the system works out by itself.
    pub fn is_news(&self) -> bool {
        self.state_changed || self.jumped
    }
}

/// The system's side of [`MediaControls`]. Dropping it removes the
/// controls.
pub trait Backend: Send {
    /// What plays; `cover_changed` when its cover is not the one last given.
    fn set_metadata(&mut self, metadata: &Metadata, cover_changed: bool) -> Result<(), Error>;

    /// Every playback update, news or not (see [`PlaybackUpdate::is_news`]).
    fn set_playback(&mut self, update: &PlaybackUpdate) -> Result<(), Error>;
}

type BackendFactory = Box<dyn Fn(&Config, ActionSink) -> Result<Box<dyn Backend>, Error> + Send + Sync>;

static SYSTEM_BACKEND: Mutex<Option<BackendFactory>> = Mutex::new(None);

/// Makes [`MediaControls::new`] use `factory`: how the app brings in
/// controls this crate cannot reach by itself (Android's, which need the
/// app's Java helper). It gets the controls' configuration and where to send
/// what the user asks.
pub fn install_system_backend(
    factory: impl Fn(&Config, ActionSink) -> Result<Box<dyn Backend>, Error> + Send + Sync + 'static,
) {
    *SYSTEM_BACKEND.lock().unwrap_or_else(PoisonError::into_inner) = Some(Box::new(factory));
}

/// The installed backend, else this system's.
fn system_backend(config: &Config, actions: ActionSink) -> Result<Box<dyn Backend>, Error> {
    if let Some(factory) = SYSTEM_BACKEND.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
        return factory(config, actions);
    }
    #[cfg(target_os = "linux")]
    return mpris::Mpris::new(config, actions).map(|b| Box::new(b) as Box<dyn Backend>);
    #[cfg(windows)]
    return smtc::Smtc::new(config, actions).map(|b| Box::new(b) as Box<dyn Backend>);
    #[allow(unreachable_code)]
    Err(Error::Unavailable("no media controls on this system: install a backend".into()))
}

/// The system's media controls, while this lives. Failures after it is made
/// are logged and otherwise ignored: the book plays on without them.
pub struct MediaControls {
    backend: Box<dyn Backend>,
    tracker: Tracker,
    speed: f32,
    /// A fingerprint of the cover shown (`Some(None)` for none); `None`
    /// when unknown, after the backend failed.
    cover: Option<Option<u64>>,
}

impl std::fmt::Debug for MediaControls {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaControls").field("speed", &self.speed).finish_non_exhaustive()
    }
}

impl MediaControls {
    /// Shows the controls, empty and stopped until the first
    /// [`MediaControls::set_metadata`]. `on_action` hears what the user asks,
    /// on another thread.
    pub fn new(config: &Config, on_action: impl Fn(Action) + Send + 'static) -> Result<MediaControls, Error> {
        // Sync for the backends, which may call it from several threads.
        let on_action = Mutex::new(on_action);
        let actions = ActionSink::new(move |action| {
            (on_action.lock().unwrap_or_else(PoisonError::into_inner))(action);
        });
        Ok(MediaControls::with_backend(system_backend(config, actions)?))
    }

    fn with_backend(backend: Box<dyn Backend>) -> MediaControls {
        MediaControls { backend, tracker: Tracker::default(), speed: 1.0, cover: Some(None) }
    }

    /// What plays now. See the crate's documentation for what goes where.
    pub fn set_metadata(&mut self, metadata: &Metadata) {
        let cover = Some(metadata.cover.as_deref().map(fingerprint));
        let cover_changed = cover != self.cover;
        self.cover = cover;
        if let Err(e) = self.backend.set_metadata(metadata, cover_changed) {
            // The cover is passed on again next time.
            self.cover = None;
            log::warn!("media controls: metadata: {e}");
        }
    }

    /// Whether it plays, and where in what the metadata names. As often as
    /// the player says: only what is news reaches the system.
    pub fn set_playback(&mut self, playback: Playback) {
        let update = self.tracker.update(playback, self.speed, Instant::now());
        if let Err(e) = self.backend.set_playback(&update) {
            log::warn!("media controls: playback: {e}");
        }
    }

    /// The player's speed, 1 being normal.
    pub fn set_speed(&mut self, speed: f32) {
        if !speed.is_finite() || speed <= 0.0 || speed == self.speed {
            return;
        }
        self.speed = speed;
        // Tell the system now, where the book is by now.
        if let Some(playback) = self.tracker.current(Instant::now()) {
            self.set_playback(playback);
        }
    }
}

/// A short fingerprint of a cover, to tell covers apart.
fn fingerprint(bytes: &[u8]) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A backend that keeps what it is told.
    #[derive(Default, Clone)]
    struct Recorder(Arc<Mutex<Vec<String>>>);

    impl Backend for Recorder {
        fn set_metadata(&mut self, metadata: &Metadata, cover_changed: bool) -> Result<(), Error> {
            self.0.lock().unwrap().push(format!("metadata {} cover {cover_changed}", metadata.title));
            Ok(())
        }

        fn set_playback(&mut self, update: &PlaybackUpdate) -> Result<(), Error> {
            if update.is_news() {
                self.0.lock().unwrap().push(format!("playback {:?} x{}", update.playback, update.speed));
            }
            Ok(())
        }
    }

    #[test]
    fn covers_are_passed_on_when_new() {
        let recorder = Recorder::default();
        let mut controls = MediaControls::with_backend(Box::new(recorder.clone()));
        let mut metadata = Metadata { title: "1".into(), ..Metadata::default() };
        controls.set_metadata(&metadata);
        metadata.cover = Some(vec![1, 2, 3]);
        metadata.title = "2".into();
        controls.set_metadata(&metadata);
        metadata.title = "3".into();
        controls.set_metadata(&metadata);
        metadata.cover = None;
        metadata.title = "4".into();
        controls.set_metadata(&metadata);
        assert_eq!(
            *recorder.0.lock().unwrap(),
            [
                "metadata 1 cover false",
                "metadata 2 cover true",
                "metadata 3 cover false",
                "metadata 4 cover true"
            ]
        );
    }

    /// A backend that fails once, then records.
    struct Flaky(bool, Recorder);

    impl Backend for Flaky {
        fn set_metadata(&mut self, metadata: &Metadata, cover_changed: bool) -> Result<(), Error> {
            if std::mem::replace(&mut self.0, false) {
                return Err(Error::Failed("not now".into()));
            }
            self.1.set_metadata(metadata, cover_changed)
        }

        fn set_playback(&mut self, update: &PlaybackUpdate) -> Result<(), Error> {
            self.1.set_playback(update)
        }
    }

    #[test]
    fn a_cover_that_failed_is_passed_on_again() {
        let recorder = Recorder::default();
        let mut controls = MediaControls::with_backend(Box::new(Flaky(true, recorder.clone())));
        let metadata = Metadata { title: "1".into(), cover: Some(vec![1]), ..Metadata::default() };
        controls.set_metadata(&metadata);
        controls.set_metadata(&metadata);
        controls.set_metadata(&metadata);
        assert_eq!(*recorder.0.lock().unwrap(), ["metadata 1 cover true", "metadata 1 cover false"]);
    }

    #[test]
    fn speed_is_news() {
        let recorder = Recorder::default();
        let mut controls = MediaControls::with_backend(Box::new(recorder.clone()));
        // Nothing to tell before any playback.
        controls.set_speed(1.5);
        controls.set_playback(Playback::Paused { position: Duration::from_secs(5) });
        controls.set_speed(1.5);
        controls.set_speed(f32::NAN);
        controls.set_speed(2.0);
        assert_eq!(
            *recorder.0.lock().unwrap(),
            ["playback Paused { position: 5s } x1.5", "playback Paused { position: 5s } x2"]
        );
    }

    #[test]
    fn labels_speak_spanish_and_english() {
        let skip = Duration::from_secs(30);
        assert_eq!(Labels::for_language("es-AR", skip).back, "Atrás 30 segundos");
        assert_eq!(Labels::for_language("es_ES.UTF-8", skip).play, "Reproducir");
        assert_eq!(Labels::for_language("en", skip).forward, "Forward 30 seconds");
        assert_eq!(Labels::for_language("fr", Duration::from_secs(10)).back, "Back 10 seconds");
        assert_eq!(Labels::for_language("", skip), Config::default().labels);
        assert_eq!(Config::new("es").labels.channel, "Reproducción de audiolibros");
    }

    #[test]
    fn installed_backends_come_first() {
        // The only test that installs one: the others make their backends
        // themselves.
        let recorder = Recorder::default();
        let installed = recorder.clone();
        install_system_backend(move |config, actions| {
            actions.send(Action::SeekBy(-config.skip.as_secs_f64()));
            Ok(Box::new(installed.clone()))
        });
        let (send, receive) = std::sync::mpsc::channel();
        let mut controls = MediaControls::new(&Config::default(), move |action| send.send(action).unwrap());
        *SYSTEM_BACKEND.lock().unwrap() = None;
        controls.as_mut().unwrap().set_metadata(&Metadata::default());
        assert_eq!(receive.try_recv(), Ok(Action::SeekBy(-30.0)));
        assert_eq!(*recorder.0.lock().unwrap(), ["metadata  cover false"]);
    }
}
