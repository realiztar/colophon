//! Linux: MPRIS, the D-Bus interface that desktops (GNOME's and KDE's media
//! players), media keys and tools like `playerctl` use to show and drive a
//! player: <https://specifications.freedesktop.org/mpris-spec/latest/>.
//!
//! The objects live on zbus's own thread, which answers the desktop's
//! questions from a [`State`] that [`Mpris`] keeps up to date; what the user
//! asks goes to the app on a thread of its own, so that `on_action` can take
//! its time, or call the controls back, without holding up D-Bus.

use std::collections::HashMap;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use zbus::blocking::Connection;
use zbus::blocking::connection::Builder;
use zbus::fdo::{RequestNameFlags, RequestNameReply};
use zbus::interface;
use zbus::names::{BusName, OwnedWellKnownName, WellKnownName};
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

use crate::cover::{CoverFile, file_url};
use crate::{Action, ActionSink, Backend, Config, Error, Metadata, Playback, PlaybackUpdate};

const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const BUS_PREFIX: &str = "org.mpris.MediaPlayer2.";
/// Where the tracks' ids live: anywhere but under /org/mpris, which the
/// specification keeps.
const TRACKS: &str = "/dev/colophon/Track";
/// What a track's buttons depend on.
const CAPABILITIES: [&str; 5] = ["CanGoNext", "CanGoPrevious", "CanPlay", "CanPause", "CanSeek"];

/// What plays, as MPRIS says it.
#[derive(Debug, Clone, PartialEq)]
struct Track {
    /// A new number for each chapter, for `mpris:trackid`.
    number: u64,
    title: String,
    artist: Option<String>,
    album: Option<String>,
    length: Option<Duration>,
    art_url: Option<String>,
}

impl Track {
    fn id(&self) -> Option<OwnedObjectPath> {
        OwnedObjectPath::try_from(format!("{TRACKS}/{}", self.number)).ok()
    }
}

/// What the desktop is shown: the app's last word.
#[derive(Debug)]
struct State {
    track: Option<Track>,
    playback: Playback,
    /// When `playback` was said, to move a playing position on from there.
    at: Instant,
    rate: f64,
}

impl State {
    fn status(&self) -> &'static str {
        match self.playback {
            Playback::Playing { .. } => "Playing",
            Playback::Paused { .. } => "Paused",
            Playback::Stopped => "Stopped",
        }
    }

    /// Where the playback is now, in microseconds.
    fn position(&self) -> i64 {
        let position = match self.playback {
            Playback::Playing { position } => {
                let now = position + self.at.elapsed().mul_f64(self.rate);
                self.track.as_ref().and_then(|t| t.length).map_or(now, |length| now.min(length))
            }
            Playback::Paused { position } => position,
            Playback::Stopped => Duration::ZERO,
        };
        micros(position)
    }

    fn metadata(&self) -> HashMap<String, OwnedValue> {
        let Some(track) = &self.track else { return HashMap::new() };
        let mut entries: Vec<(&str, Value<'_>)> = vec![("xesam:title", Value::from(track.title.as_str()))];
        if let Some(id) = track.id() {
            entries.push(("mpris:trackid", Value::from(ObjectPath::from(id))));
        }
        if let Some(length) = track.length {
            entries.push(("mpris:length", Value::from(micros(length))));
        }
        if let Some(url) = &track.art_url {
            entries.push(("mpris:artUrl", Value::from(url.as_str())));
        }
        if let Some(artist) = &track.artist {
            entries.push(("xesam:artist", Value::from(vec![artist.as_str()])));
        }
        if let Some(album) = &track.album {
            entries.push(("xesam:album", Value::from(album.as_str())));
        }
        entries
            .into_iter()
            .filter_map(|(key, value)| Some((key.to_string(), value.try_to_owned().ok()?)))
            .collect()
    }

    /// The value of a property of the player's that may change.
    fn property(&self, name: &str) -> Value<'static> {
        match name {
            "PlaybackStatus" => Value::from(self.status()),
            "Rate" => Value::from(self.rate),
            "MinimumRate" => Value::from(self.rate.min(1.0)),
            "MaximumRate" => Value::from(self.rate.max(1.0)),
            "Metadata" => Value::from(self.metadata()),
            _ => Value::from(self.track.is_some()),
        }
    }
}

fn micros(duration: Duration) -> i64 {
    i64::try_from(duration.as_micros()).unwrap_or(i64::MAX)
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `org.mpris.MediaPlayer2`: the app.
struct Root {
    identity: String,
}

#[interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    /// Not offered: CanRaise is false.
    fn raise(&self) {}

    /// Not offered: CanQuit is false.
    fn quit(&self) {}

    #[zbus(property)]
    fn can_quit(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn can_raise(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn identity(&self) -> String {
        self.identity.clone()
    }

    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        Vec::new()
    }

    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        Vec::new()
    }
}

/// `org.mpris.MediaPlayer2.Player`: the book playing.
struct Player {
    state: Arc<Mutex<State>>,
    actions: Sender<Action>,
}

impl Player {
    fn send(&self, action: Action) {
        // Only fails once the controls are going.
        let _ = self.actions.send(action);
    }
}

#[interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn next(&self) {
        self.send(Action::Next);
    }

    fn previous(&self) {
        self.send(Action::Previous);
    }

    fn pause(&self) {
        self.send(Action::Pause);
    }

    fn play_pause(&self) {
        self.send(Action::Toggle);
    }

    fn stop(&self) {
        self.send(Action::Stop);
    }

    fn play(&self) {
        self.send(Action::Play);
    }

    /// `offset` microseconds forward, or back if negative.
    fn seek(&self, offset: i64) {
        self.send(Action::SeekBy(offset as f64 / 1e6));
    }

    /// To `position` microseconds into track `track_id`; nothing, as the
    /// specification asks, if another track plays by now or the position is
    /// outside it.
    fn set_position(&self, track_id: ObjectPath<'_>, position: i64) {
        let fits = {
            let state = lock(&self.state);
            state.track.as_ref().is_some_and(|track| {
                track.id().is_some_and(|id| id.as_ref() == track_id)
                    && position >= 0
                    && track.length.is_none_or(|length| position <= micros(length))
            })
        };
        if let (true, Ok(position)) = (fits, u64::try_from(position)) {
            self.send(Action::SetPosition(Duration::from_micros(position)));
        }
    }

    /// Not offered: no URI schemes are supported.
    fn open_uri(&self, _uri: String) {}

    /// The position moved other than by playing: a seek, a new chapter.
    #[zbus(signal)]
    async fn seeked(emitter: &SignalEmitter<'_>, position: i64) -> zbus::Result<()>;

    #[zbus(property)]
    fn playback_status(&self) -> &'static str {
        lock(&self.state).status()
    }

    /// The speed, which only the app changes.
    #[zbus(property)]
    fn rate(&self) -> f64 {
        lock(&self.state).rate
    }

    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        lock(&self.state).rate.min(1.0)
    }

    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        lock(&self.state).rate.max(1.0)
    }

    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, OwnedValue> {
        lock(&self.state).metadata()
    }

    #[zbus(property)]
    fn volume(&self) -> f64 {
        1.0
    }

    /// Read when asked, never signalled: the desktop moves it on with Rate,
    /// and hears of jumps through Seeked.
    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 {
        lock(&self.state).position()
    }

    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        lock(&self.state).track.is_some()
    }

    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        lock(&self.state).track.is_some()
    }

    #[zbus(property)]
    fn can_play(&self) -> bool {
        lock(&self.state).track.is_some()
    }

    #[zbus(property)]
    fn can_pause(&self) -> bool {
        lock(&self.state).track.is_some()
    }

    #[zbus(property)]
    fn can_seek(&self) -> bool {
        lock(&self.state).track.is_some()
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn can_control(&self) -> bool {
        true
    }
}

/// The app's player on the session bus, while this lives.
pub(crate) struct Mpris {
    connection: Connection,
    name: OwnedWellKnownName,
    state: Arc<Mutex<State>>,
    cover: CoverFile,
    tracks: u64,
}

impl Mpris {
    /// On the session bus; unavailable without one.
    pub(crate) fn new(config: &Config, actions: ActionSink) -> Result<Mpris, Error> {
        let bus = Builder::session().map_err(|e| Error::Unavailable(format!("no session bus: {e}")))?;
        Mpris::on(bus, config, actions)
    }

    /// On the bus `bus` connects to.
    fn on(bus: Builder<'_>, config: &Config, actions: ActionSink) -> Result<Mpris, Error> {
        let state = Arc::new(Mutex::new(State {
            track: None,
            playback: Playback::Stopped,
            at: Instant::now(),
            rate: 1.0,
        }));
        let (send, receive) = mpsc::channel();
        // Ends when the Player object, which holds `send`, goes.
        std::thread::Builder::new()
            .name("colophon-media".into())
            .spawn(move || receive.into_iter().for_each(|action| actions.send(action)))
            .map_err(|e| Error::Failed(format!("no thread for the media controls: {e}")))?;
        let connection = bus
            .serve_at(PATH, Root { identity: config.name.clone() })
            .and_then(|bus| bus.serve_at(PATH, Player { state: Arc::clone(&state), actions: send }))
            .and_then(Builder::build)
            .map_err(|e| Error::Unavailable(format!("no session bus: {e}")))?;
        let name = take_name(&connection, &config.id)?;
        log::info!("media controls: MPRIS as {name}");
        Ok(Mpris { connection, name, state, cover: CoverFile::new(config.cache_dir.as_deref()), tracks: 0 })
    }

    /// Tells the desktop the player's `properties` changed, with their values.
    fn changed(&self, properties: &[&str]) -> Result<(), Error> {
        let changed: HashMap<&str, Value<'_>> = {
            let state = lock(&self.state);
            properties.iter().map(|&name| (name, state.property(name))).collect()
        };
        let body = (PLAYER, changed, Vec::<&str>::new());
        self.connection
            .emit_signal(
                None::<BusName<'_>>,
                PATH,
                "org.freedesktop.DBus.Properties",
                "PropertiesChanged",
                &body,
            )
            .map_err(dbus_failed)
    }

    /// Tells the desktop the position jumped to `position` microseconds.
    fn seeked(&self, position: i64) -> Result<(), Error> {
        self.connection
            .emit_signal(None::<BusName<'_>>, PATH, PLAYER, "Seeked", &(position,))
            .map_err(dbus_failed)
    }
}

fn dbus_failed(e: zbus::Error) -> Error {
    Error::Failed(format!("D-Bus: {e}"))
}

/// `org.mpris.MediaPlayer2.<id>`, or with `.instance<pid>` after it when
/// another player has that, as the specification says.
fn take_name(connection: &Connection, id: &str) -> Result<OwnedWellKnownName, Error> {
    let first = format!("{BUS_PREFIX}{id}");
    let instance = format!("{first}.instance{}", std::process::id());
    for name in [first, instance] {
        let name = WellKnownName::try_from(name).map_err(|e| Error::Failed(format!("bus name: {e}")))?;
        match connection.request_name_with_flags(&name, RequestNameFlags::DoNotQueue.into()) {
            Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner) => return Ok(name.into()),
            // zbus says a taken name so.
            Ok(RequestNameReply::Exists | RequestNameReply::InQueue) | Err(zbus::Error::NameTaken) => {}
            Err(e) => return Err(Error::Failed(format!("could not take {name}: {e}"))),
        }
    }
    Err(Error::Unavailable(format!("the bus names of {BUS_PREFIX}{id} are taken")))
}

impl Backend for Mpris {
    fn set_metadata(&mut self, metadata: &Metadata, cover_changed: bool) -> Result<(), Error> {
        let art_url = if cover_changed {
            self.cover.set(metadata.cover.as_deref()).map(file_url)
        } else {
            lock(&self.state).track.as_ref().and_then(|t| t.art_url.clone())
        };
        let had_track = {
            let mut state = lock(&self.state);
            let had_track = state.track.is_some();
            // The same chapter keeps its id: only its cover or author changed.
            let same = state.track.as_ref().filter(|t| {
                t.title == metadata.title && t.album == metadata.album && t.length == metadata.duration
            });
            let number = match same {
                Some(track) => track.number,
                None => {
                    self.tracks += 1;
                    self.tracks
                }
            };
            state.track = Some(Track {
                number,
                title: metadata.title.clone(),
                artist: metadata.author.clone(),
                album: metadata.album.clone(),
                length: metadata.duration,
                art_url,
            });
            had_track
        };
        if had_track {
            self.changed(&["Metadata"])
        } else {
            self.changed(&[&["Metadata"][..], &CAPABILITIES].concat())
        }
    }

    fn set_playback(&mut self, update: &PlaybackUpdate) -> Result<(), Error> {
        let (status_changed, rate_changed, was_stopped, position) = {
            let mut state = lock(&self.state);
            let old_status = state.status();
            let was_stopped = state.playback == Playback::Stopped;
            let rate = f64::from(update.speed);
            let rate_changed = state.rate != rate;
            state.playback = update.playback;
            state.at = Instant::now();
            state.rate = rate;
            (state.status() != old_status, rate_changed, was_stopped, state.position())
        };
        let mut changed = Vec::new();
        if status_changed {
            changed.push("PlaybackStatus");
        }
        if rate_changed {
            changed.extend(["Rate", "MinimumRate", "MaximumRate"]);
        }
        if !changed.is_empty() {
            self.changed(&changed)?;
        }
        // Stopped is at 0: starting elsewhere is a jump too.
        if update.jumped || (was_stopped && position != 0) {
            self.seeked(position)?;
        }
        Ok(())
    }
}

impl Drop for Mpris {
    fn drop(&mut self) {
        // Gone from the desktop at once, whatever else holds the connection.
        let _ = self.connection.release_name(self.name.as_ref());
        let server = self.connection.object_server();
        let _ = server.remove::<Player, _>(PATH);
        let _ = server.remove::<Root, _>(PATH);
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::path::PathBuf;
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc::Receiver;

    use zbus::MatchRule;
    use zbus::blocking::MessageIterator;
    use zbus::blocking::fdo::{DBusProxy, PropertiesProxy};
    use zbus::message::Type;
    use zbus::names::InterfaceName;

    use super::*;
    use crate::MediaControls;

    const NAME: &str = "org.mpris.MediaPlayer2.colophon";
    const COVER: &[u8] = b"\xFF\xD8\xFF\xE0 not much of a cover";

    /// A session bus of the test's own: dbus-daemon, stopped when this is
    /// dropped. `None` without dbus-daemon.
    struct Bus {
        daemon: Child,
        address: String,
    }

    impl Bus {
        fn start() -> Option<Bus> {
            let mut daemon = Command::new("dbus-daemon")
                .args(["--session", "--nofork", "--nopidfile", "--print-address"])
                .stdout(Stdio::piped())
                // It warns that it cannot raise its file limit, unprivileged.
                .stderr(Stdio::null())
                .spawn()
                .ok()?;
            let mut address = String::new();
            BufReader::new(daemon.stdout.take()?).read_line(&mut address).ok()?;
            Some(Bus { daemon, address: address.trim().to_string() })
        }

        fn connect(&self) -> Builder<'_> {
            Builder::address(self.address.as_str()).unwrap()
        }
    }

    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.daemon.kill();
            let _ = self.daemon.wait();
        }
    }

    fn get(properties: &PropertiesProxy<'_>, interface: &'static str, name: &str) -> OwnedValue {
        properties.get(InterfaceName::from_static_str_unchecked(interface), name).unwrap()
    }

    fn names(client: &Connection) -> Vec<String> {
        DBusProxy::new(client).unwrap().list_names().unwrap().into_iter().map(|n| n.to_string()).collect()
    }

    fn next(actions: &Receiver<Action>) -> Action {
        actions.recv_timeout(Duration::from_secs(5)).expect("no action")
    }

    /// Calls a method of the player's, as the desktop does.
    macro_rules! call {
        ($client:expr, $method:literal, $body:expr) => {
            $client.call_method(Some(NAME), PATH, Some(PLAYER), $method, $body).unwrap()
        };
    }

    #[test]
    fn the_desktop_sees_the_book_and_its_buttons_reach_the_app() {
        let Some(bus) = Bus::start() else {
            eprintln!("skipped: no dbus-daemon to run a session bus");
            return;
        };
        let cache = std::env::temp_dir().join(format!("colophon-media-mpris-{}", std::process::id()));
        let config = Config { cache_dir: Some(cache.clone()), ..Config::default() };
        let (send, actions) = mpsc::channel();
        let sink = ActionSink::new(move |action| {
            let _ = send.send(action);
        });
        let mpris = Mpris::on(bus.connect(), &config, sink).unwrap();
        let mut controls = MediaControls::with_backend(Box::new(mpris));

        // The desktop, on the same bus.
        let client = bus.connect().build().unwrap();
        assert!(names(&client).iter().any(|n| n == NAME));
        let properties = PropertiesProxy::builder(&client).destination(NAME).unwrap().path(PATH).unwrap();
        let properties = properties.build().unwrap();
        assert_eq!(
            get(&properties, "org.mpris.MediaPlayer2", "Identity"),
            Value::from("Colophon").try_into().unwrap()
        );
        assert_eq!(get(&properties, PLAYER, "PlaybackStatus"), Value::from("Stopped").try_into().unwrap());
        assert!(!bool::try_from(get(&properties, PLAYER, "CanSeek")).unwrap());

        controls.set_metadata(&Metadata {
            title: "Capítulo II".into(),
            author: Some("Benito Pérez Galdós".into()),
            album: Some("Marianela".into()),
            cover: Some(COVER.to_vec()),
            duration: Some(Duration::from_secs(1200)),
        });
        controls.set_speed(1.5);
        controls.set_playback(Playback::Playing { position: Duration::from_secs(61) });

        let metadata = HashMap::<String, OwnedValue>::try_from(get(&properties, PLAYER, "Metadata")).unwrap();
        let text = |key: &str| String::try_from(metadata[key].try_clone().unwrap()).unwrap();
        assert_eq!(text("xesam:title"), "Capítulo II");
        assert_eq!(text("xesam:album"), "Marianela");
        let artists = Vec::<String>::try_from(metadata["xesam:artist"].try_clone().unwrap()).unwrap();
        assert_eq!(artists, ["Benito Pérez Galdós"]);
        assert_eq!(i64::try_from(metadata["mpris:length"].try_clone().unwrap()).unwrap(), 1_200_000_000);
        let art = text("mpris:artUrl");
        let art_path = PathBuf::from(art.strip_prefix("file://").unwrap());
        assert!(art_path.starts_with(&cache), "{art}");
        assert_eq!(std::fs::read(&art_path).unwrap(), COVER);
        let track = OwnedObjectPath::try_from(metadata["mpris:trackid"].try_clone().unwrap()).unwrap();

        assert_eq!(get(&properties, PLAYER, "PlaybackStatus"), Value::from("Playing").try_into().unwrap());
        assert_eq!(f64::try_from(get(&properties, PLAYER, "Rate")).unwrap(), 1.5);
        assert!(bool::try_from(get(&properties, PLAYER, "CanGoNext")).unwrap());
        let position = i64::try_from(get(&properties, PLAYER, "Position")).unwrap();
        assert!((61_000_000..63_000_000).contains(&position), "{position}");

        // The buttons.
        call!(client, "PlayPause", &());
        assert_eq!(next(&actions), Action::Toggle);
        call!(client, "Seek", &(-30_000_000i64,));
        assert_eq!(next(&actions), Action::SeekBy(-30.0));
        call!(client, "SetPosition", &(&track, 90_000_000i64));
        assert_eq!(next(&actions), Action::SetPosition(Duration::from_secs(90)));
        // Not this track, or past its end: nothing.
        call!(client, "SetPosition", &(ObjectPath::try_from("/dev/colophon/Track/99").unwrap(), 1i64));
        call!(client, "SetPosition", &(&track, 1_300_000_000i64));
        call!(client, "Next", &());
        assert_eq!(next(&actions), Action::Next);
        call!(client, "Previous", &());
        assert_eq!(next(&actions), Action::Previous);

        // A jump is signalled; steady playing is not.
        let rule = MatchRule::builder().msg_type(Type::Signal).interface(PLAYER).unwrap();
        let rule = rule.member("Seeked").unwrap().build();
        let mut seeked = MessageIterator::for_match_rule(rule, &client, None).unwrap();
        let (send_seek, seeks) = mpsc::channel();
        std::thread::spawn(move || {
            while let Some(Ok(message)) = seeked.next() {
                let Ok(position) = message.body().deserialize::<i64>() else { continue };
                if send_seek.send(position).is_err() {
                    break;
                }
            }
        });
        controls.set_playback(Playback::Playing { position: Duration::from_secs_f64(61.2) });
        controls.set_playback(Playback::Playing { position: Duration::from_secs(300) });
        assert_eq!(seeks.recv_timeout(Duration::from_secs(5)), Ok(300_000_000));
        assert!(seeks.recv_timeout(Duration::from_millis(200)).is_err());

        controls.set_playback(Playback::Paused { position: Duration::from_secs(301) });
        assert_eq!(get(&properties, PLAYER, "PlaybackStatus"), Value::from("Paused").try_into().unwrap());
        assert_eq!(i64::try_from(get(&properties, PLAYER, "Position")).unwrap(), 301_000_000);

        // Dropped: gone from the bus, and its cover from the cache.
        drop(controls);
        assert!(!names(&client).iter().any(|n| n == NAME));
        assert!(!art_path.exists());
        let _ = std::fs::remove_dir(&cache);
    }

    #[test]
    fn a_second_player_takes_an_instance_name() {
        let Some(bus) = Bus::start() else {
            eprintln!("skipped: no dbus-daemon to run a session bus");
            return;
        };
        let sink = || ActionSink::new(|_| {});
        let first = Mpris::on(bus.connect(), &Config::default(), sink()).unwrap();
        let second = Mpris::on(bus.connect(), &Config::default(), sink()).unwrap();
        assert_eq!(first.name.as_str(), NAME);
        assert_eq!(second.name.as_str(), format!("{NAME}.instance{}", std::process::id()));
        assert!(Mpris::on(bus.connect(), &Config::default(), sink()).is_err());
    }
}
