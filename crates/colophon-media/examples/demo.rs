//! Shows a made-up audiobook in the system's media controls, playing, and
//! prints what the controls ask, for a minute or the seconds given:
//!
//! ```text
//! cargo run -p colophon-media --example demo [SECONDS]
//! ```
//!
//! On Linux it appears in the desktop's media player (GNOME's, KDE's), and
//! `playerctl` or `busctl --user` can drive it. Windows' controls need a
//! window, which this has not.

use std::time::{Duration, Instant};

use colophon_media::{Config, MediaControls, Metadata, Playback};

fn main() {
    let seconds = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(60);
    let config = Config::new(&std::env::var("LANG").unwrap_or_default());
    let mut controls = match MediaControls::new(&config, |action| println!("{action:?}")) {
        Ok(controls) => controls,
        Err(e) => {
            eprintln!("no media controls: {e}");
            std::process::exit(1);
        }
    };
    controls.set_metadata(&Metadata {
        title: "I. Perdido".into(),
        author: Some("Benito Pérez Galdós".into()),
        album: Some("Marianela".into()),
        cover: Some(include_bytes!("../../../assets/icon/colophon-256.png").to_vec()),
        duration: Some(Duration::from_secs(25 * 60)),
    });
    // As the player does: a position four times a second.
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(seconds) {
        controls.set_playback(Playback::Playing { position: start.elapsed() });
        std::thread::sleep(Duration::from_millis(250));
    }
}
