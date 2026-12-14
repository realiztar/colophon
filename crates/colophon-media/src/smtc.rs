//! Windows: the System Media Transport Controls (the media flyout, the lock
//! screen, the keyboard's media keys), through souvlaki. A desktop app's
//! controls belong to one of its windows (souvlaki asks for them with
//! `ISystemMediaTransportControlsInterop::GetForWindow`, the one unsafe call,
//! which stays in souvlaki), so they need the app's `HWND`.
//!
//! Windows does not move a playing position on by itself, so the timeline
//! is also brought up to date every few seconds while the book plays.

use std::time::{Duration, Instant};

use souvlaki::{
    MediaControlEvent, MediaControls as Souvlaki, MediaMetadata, MediaPlayback, MediaPosition,
    PlatformConfig, SeekDirection,
};

use crate::cover::CoverFile;
use crate::{Action, ActionSink, Backend, Config, Error, Metadata, Playback, PlaybackUpdate};

/// How often the timeline is brought up to date while playing.
const REFRESH: Duration = Duration::from_secs(5);

pub(crate) struct Smtc {
    controls: Souvlaki,
    cover: CoverFile,
    /// The cover's path, as souvlaki takes it: "file://" and the path as it is.
    cover_url: Option<String>,
    /// When the timeline was last brought up to date.
    told: Option<Instant>,
}

impl Smtc {
    pub(crate) fn new(config: &Config, actions: ActionSink) -> Result<Smtc, Error> {
        // souvlaki panics without a window.
        let Some(window) = config.window.filter(|&hwnd| hwnd != 0) else {
            return Err(Error::Unavailable("Windows' media controls need the app's window".into()));
        };
        let platform = PlatformConfig {
            display_name: &config.name,
            dbus_name: &config.id,
            hwnd: Some(std::ptr::with_exposed_provenance_mut(window as usize)),
        };
        let mut controls = Souvlaki::new(platform)
            .map_err(|e| Error::Unavailable(format!("Windows' media controls: {e}")))?;
        let skip = config.skip.as_secs_f64();
        controls
            .attach(move |event| {
                if let Some(action) = action(event, skip) {
                    actions.send(action);
                }
            })
            .map_err(|e| Error::Failed(format!("Windows' media controls: {e}")))?;
        Ok(Smtc { controls, cover: CoverFile::new(config.cache_dir.as_deref()), cover_url: None, told: None })
    }
}

/// What the user asked, from what Windows says; skips go `skip` seconds.
fn action(event: MediaControlEvent, skip: f64) -> Option<Action> {
    Some(match event {
        MediaControlEvent::Play => Action::Play,
        MediaControlEvent::Pause => Action::Pause,
        MediaControlEvent::Toggle => Action::Toggle,
        MediaControlEvent::Next => Action::Next,
        MediaControlEvent::Previous => Action::Previous,
        MediaControlEvent::Stop => Action::Stop,
        MediaControlEvent::Seek(SeekDirection::Forward) => Action::SeekBy(skip),
        MediaControlEvent::Seek(SeekDirection::Backward) => Action::SeekBy(-skip),
        MediaControlEvent::SeekBy(SeekDirection::Forward, by) => Action::SeekBy(by.as_secs_f64()),
        MediaControlEvent::SeekBy(SeekDirection::Backward, by) => Action::SeekBy(-by.as_secs_f64()),
        MediaControlEvent::SetPosition(MediaPosition(position)) => Action::SetPosition(position),
        _ => return None,
    })
}

fn failed(e: souvlaki::Error) -> Error {
    Error::Failed(format!("Windows' media controls: {e}"))
}

impl Backend for Smtc {
    fn set_metadata(&mut self, metadata: &Metadata, cover_changed: bool) -> Result<(), Error> {
        if cover_changed {
            self.cover_url =
                self.cover.set(metadata.cover.as_deref()).map(|path| format!("file://{}", path.display()));
        }
        self.controls
            .set_metadata(MediaMetadata {
                title: Some(&metadata.title),
                album: metadata.album.as_deref(),
                artist: metadata.author.as_deref(),
                cover_url: self.cover_url.as_deref(),
                duration: metadata.duration,
            })
            .map_err(failed)
    }

    fn set_playback(&mut self, update: &PlaybackUpdate) -> Result<(), Error> {
        let stale = update.playback.is_playing() && self.told.is_none_or(|told| told.elapsed() >= REFRESH);
        if !update.is_news() && !stale {
            return Ok(());
        }
        self.told = Some(Instant::now());
        let playback = match update.playback {
            Playback::Playing { position } => {
                MediaPlayback::Playing { progress: Some(MediaPosition(position)) }
            }
            Playback::Paused { position } => {
                MediaPlayback::Paused { progress: Some(MediaPosition(position)) }
            }
            Playback::Stopped => MediaPlayback::Stopped,
        };
        self.controls.set_playback(playback).map_err(failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_buttons_are_actions() {
        assert_eq!(
            action(MediaControlEvent::Seek(SeekDirection::Backward), 30.0),
            Some(Action::SeekBy(-30.0))
        );
        let by = MediaControlEvent::SeekBy(SeekDirection::Forward, Duration::from_secs(10));
        assert_eq!(action(by, 30.0), Some(Action::SeekBy(10.0)));
        assert_eq!(action(MediaControlEvent::Raise, 30.0), None);
    }
}
