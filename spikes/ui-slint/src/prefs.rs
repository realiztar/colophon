//! The reader's choices, kept between sessions in `settings.txt` in the
//! library's folder: a `name = value` line each. Read at start, and
//! written a moment after something changes.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use slint::{ComponentHandle, Timer, TimerMode};

use colophon_spike_ui::strings::Lang;

use crate::ui::{Aloud, App, Assistant, Connect, Fonts, Theme, Tools, Viewer};

thread_local! {
    static PREFS: RefCell<Prefs> = RefCell::new(Prefs::default());
}

#[derive(Default)]
struct Prefs {
    file: Option<PathBuf>,
    /// What was written last: nothing to write while it stays the same.
    written: String,
    _timer: Option<Timer>,
}

/// The app's choices now, as the file holds them.
fn snapshot(app: &App) -> BTreeMap<&'static str, String> {
    let theme = app.global::<Theme>();
    let assistant = app.global::<Assistant>();
    let tools = app.global::<Tools>();
    // While a book shows a look of its own, every other book's is the one
    // to keep.
    let look = crate::look::general().unwrap_or_else(|| crate::look::Look::read(app));
    BTreeMap::from([
        ("assistant-provider", assistant.get_provider().to_string()),
        ("assistant-model", assistant.get_model().trim().to_string()),
        ("assistant-address", assistant.get_base_url().trim().to_string()),
        ("lang", Lang::at(app.get_language()).tag().to_string()),
        ("appearance", theme.get_mode().to_string()),
        ("system-color", app.get_system_color().to_string()),
        ("cover-colors", app.get_cover_colors().to_string()),
        ("reduce-motion", theme.get_reduce_motion().to_string()),
        ("name", app.get_name().replace(['\n', '\r'], " ")),
        ("reading-theme", look.theme.to_string()),
        ("font-size", look.font_size.to_string()),
        ("line-spacing", look.line_spacing.to_string()),
        ("font", look.font.to_string()),
        ("own-font", look.own_font.replace(['\n', '\r'], " ")),
        ("justify", look.justify.to_string()),
        ("two-pages", (app.get_page_layout() == 1).to_string()),
        ("scroll", look.scroll.to_string()),
        ("page-turn", app.get_page_turn().to_string()),
        ("line-length", look.line_length.to_string()),
        ("shelf-style", app.get_shelf_style().to_string()),
        ("indent", look.indent.to_string()),
        ("paragraph-space", look.paragraph.to_string()),
        ("letter-space", look.letters.to_string()),
        ("word-space", look.words.to_string()),
        ("brightness", format!("{:.2}", tools.get_brightness())),
        ("warmth", format!("{:.2}", tools.get_warmth())),
        ("tap-zones", tools.get_tap_zones().to_string()),
        ("aloud-rate", app.global::<Aloud>().get_rate().to_string()),
        ("aloud-pitch", app.global::<Aloud>().get_pitch().to_string()),
        ("aloud-engine", app.global::<Aloud>().get_engine().to_string()),
        ("aloud-voice", crate::listen::voice_id().replace(['\n', '\r'], " ")),
        ("aloud-piper", crate::listen::piper_model().replace(['\n', '\r'], " ")),
        ("aloud-online-url", app.global::<Aloud>().get_cloud_url().trim().to_string()),
        ("aloud-online-model", app.global::<Aloud>().get_cloud_model().trim().to_string()),
        ("aloud-online-voice", app.global::<Aloud>().get_cloud_voice().trim().to_string()),
        ("audio-speed", crate::listening::speed().to_string()),
        ("orientation", tools.get_orientation().to_string()),
        ("full-screen", tools.get_immersive().to_string()),
        ("pages-fit", app.global::<Viewer>().get_fit().to_string()),
        ("pages-layout", app.global::<Viewer>().get_layout().to_string()),
        ("pages-trim", app.global::<Viewer>().get_crop().to_string()),
        ("discover", app.get_discover_enabled().to_string()),
        ("connect-server", app.global::<Connect>().get_server().trim().to_string()),
        ("connect-sync-progress", app.global::<Connect>().get_sync_progress().to_string()),
        ("connect-sync-time", app.global::<Connect>().get_sync_time().to_string()),
        ("connect-social", app.global::<Connect>().get_social().to_string()),
        ("connect-friends", app.global::<Connect>().get_friends_on().to_string()),
        ("connect-activity", app.global::<Connect>().get_activity_on().to_string()),
        ("connect-together", app.global::<Connect>().get_together_on().to_string()),
        // The keys set in Settings, where they differ from the defaults.
        ("shortcuts", crate::shortcuts::text()),
    ])
}

fn text(values: &BTreeMap<&'static str, String>) -> String {
    let mut text = String::from("# Colophon's settings.\n");
    for (name, value) in values {
        text.push_str(&format!("{name} = {value}\n"));
    }
    text
}

/// Reads the settings in `dir` and applies them; then watches for changes.
/// Returns the language: the one chosen, or on the first start the
/// system's, if the app speaks it, and English otherwise.
pub fn load(app: &App, dir: &Path) -> Lang {
    let file = dir.join("settings.txt");
    let saved = std::fs::read_to_string(&file).unwrap_or_default();
    let mut language = None;
    for line in saved.lines().filter(|l| !l.starts_with('#')) {
        let Some((name, value)) = line.split_once('=') else { continue };
        let (name, value) = (name.trim(), value.trim());
        let int = || value.parse::<i32>().ok();
        let float = || value.parse::<f32>().ok();
        let bool = || value.parse::<bool>().ok();
        let theme = app.global::<Theme>();
        let assistant = app.global::<Assistant>();
        let tools = app.global::<Tools>();
        match name {
            "assistant-provider" => int().into_iter().for_each(|v| assistant.set_provider(v.clamp(0, 1))),
            "assistant-model" => assistant.set_model(value.into()),
            "assistant-address" => assistant.set_base_url(value.into()),
            // The language by its tag; "language" was 0 Spanish, 1 English.
            "lang" => language = Lang::from_tag(value).or(language),
            "language" => {
                language = language.or(match int() {
                    Some(0) => Some(Lang::Es),
                    Some(1) => Some(Lang::En),
                    _ => None,
                })
            }
            "appearance" => int().into_iter().for_each(|v| theme.set_mode(v.clamp(0, 2))),
            "system-color" => bool().into_iter().for_each(|v| app.set_system_color(v)),
            "cover-colors" => bool().into_iter().for_each(|v| app.set_cover_colors(v)),
            "reduce-motion" => bool().into_iter().for_each(|v| theme.set_reduce_motion(v)),
            "name" => app.set_name(value.into()),
            "reading-theme" => int().into_iter().for_each(|v| app.set_reading_theme(v.clamp(0, 4))),
            "font-size" => float().into_iter().for_each(|v| app.set_font_size(v.clamp(12.0, 32.0))),
            "line-spacing" => int().into_iter().for_each(|v| app.set_line_spacing(v.clamp(0, 2))),
            // 3: one the reader brought, "own-font".
            "font" => int().into_iter().for_each(|v| app.set_reading_font(v.clamp(0, 3))),
            "own-font" => app.global::<Fonts>().set_chosen(value.into()),
            "shortcuts" => crate::shortcuts::load(value),
            "justify" => bool().into_iter().for_each(|v| app.set_justify(v)),
            // "pages" once meant 0 automatic, 1 one, 2 two: one page is the
            // default now, and two pages a choice of their own.
            "two-pages" => bool().into_iter().for_each(|v| app.set_page_layout(i32::from(v))),
            "scroll" => bool().into_iter().for_each(|v| app.set_reading_scroll(v)),
            "page-turn" => int().into_iter().for_each(|v| app.set_page_turn(v.clamp(0, 3))),
            "line-length" => int().into_iter().for_each(|v| app.set_line_length(v.clamp(0, 2))),
            "shelf-style" => int().into_iter().for_each(|v| app.set_shelf_style(v.clamp(0, 2))),
            "indent" => int().into_iter().for_each(|v| tools.set_indent(v.clamp(0, 3))),
            "paragraph-space" => int().into_iter().for_each(|v| tools.set_paragraph(v.clamp(0, 3))),
            "letter-space" => int().into_iter().for_each(|v| tools.set_letters(v.clamp(0, 2))),
            "word-space" => int().into_iter().for_each(|v| tools.set_words(v.clamp(0, 2))),
            "brightness" => float().into_iter().for_each(|v| tools.set_brightness(v.clamp(0.2, 1.0))),
            "warmth" => float().into_iter().for_each(|v| tools.set_warmth(v.clamp(0.0, 1.0))),
            "tap-zones" => int().into_iter().for_each(|v| tools.set_tap_zones(v.clamp(0, 2))),
            "aloud-rate" => int().into_iter().for_each(|v| app.global::<Aloud>().set_rate(v.clamp(0, 4))),
            "aloud-pitch" => int().into_iter().for_each(|v| app.global::<Aloud>().set_pitch(v.clamp(0, 2))),
            "aloud-engine" => int().into_iter().for_each(|v| {
                // Piper runs on computers only.
                let v = if v == 1 && cfg!(target_os = "android") { 0 } else { v.clamp(0, 2) };
                app.global::<Aloud>().set_engine(v);
            }),
            "aloud-voice" => crate::listen::set_voice_id(app, value),
            "aloud-piper" => crate::listen::set_piper_model(value),
            "aloud-online-url" => app.global::<Aloud>().set_cloud_url(value.into()),
            "aloud-online-model" => app.global::<Aloud>().set_cloud_model(value.into()),
            "aloud-online-voice" => app.global::<Aloud>().set_cloud_voice(value.into()),
            "audio-speed" => {
                int().into_iter().for_each(|v| crate::listening::set_speed(app, v.max(0) as usize))
            }
            "orientation" => int().into_iter().for_each(|v| tools.set_orientation(v.clamp(0, 2))),
            "full-screen" => bool().into_iter().for_each(|v| tools.set_immersive(v)),
            "pages-fit" => int().into_iter().for_each(|v| app.global::<Viewer>().set_fit(v.clamp(0, 2))),
            "pages-layout" => {
                int().into_iter().for_each(|v| app.global::<Viewer>().set_layout(v.clamp(0, 2)))
            }
            "pages-trim" => bool().into_iter().for_each(|v| app.global::<Viewer>().set_crop(v)),
            "discover" => bool().into_iter().for_each(|v| app.set_discover_enabled(v)),
            "connect-server" => app.global::<Connect>().set_server(value.into()),
            "connect-sync-progress" => {
                bool().into_iter().for_each(|v| app.global::<Connect>().set_sync_progress(v))
            }
            "connect-sync-time" => bool().into_iter().for_each(|v| app.global::<Connect>().set_sync_time(v)),
            "connect-social" => bool().into_iter().for_each(|v| app.global::<Connect>().set_social(v)),
            "connect-friends" => bool().into_iter().for_each(|v| app.global::<Connect>().set_friends_on(v)),
            "connect-activity" => bool().into_iter().for_each(|v| app.global::<Connect>().set_activity_on(v)),
            "connect-together" => bool().into_iter().for_each(|v| app.global::<Connect>().set_together_on(v)),
            _ => {}
        }
    }
    let language = language.or_else(Lang::system).unwrap_or_default();
    app.set_language(language.index() as i32);
    // What the file holds: a language just picked from the system's is
    // written at the first look, so later starts keep it.
    let written = saved;
    let timer = Timer::default();
    let weak = app.as_weak();
    // Cheaper than a callback on each control: a look every second.
    timer.start(TimerMode::Repeated, Duration::from_secs(1), move || {
        if let Some(app) = weak.upgrade() {
            save(&app);
        }
    });
    PREFS.with(|p| *p.borrow_mut() = Prefs { file: Some(file), written, _timer: Some(timer) });
    language
}

/// Writes the settings if they changed.
pub fn save(app: &App) {
    let now = text(&snapshot(app));
    PREFS.with(|p| {
        let mut p = p.borrow_mut();
        let Some(file) = p.file.clone() else { return };
        if now == p.written {
            return;
        }
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let partial = file.with_extension("part");
        match std::fs::write(&partial, &now).and_then(|()| std::fs::rename(&partial, &file)) {
            Ok(()) => p.written = now,
            Err(e) => log::warn!("settings: {e}"),
        }
    });
}
