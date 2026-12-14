//! Keyboard shortcuts: which keys do what in the reader, the page viewer
//! and the audiobook player. Every action has keys of its own by default;
//! the reader can set others in Settings, and those are kept in
//! `settings.txt` (see [`text`] and [`load`]). The key handlers in Slint
//! ask [`action`] what a key means where it was pressed.
//!
//! A key is written as its modifiers and its name: `Ctrl+Shift+T`, `Right`,
//! `Space`, `F11`. A letter or a digit is itself; any other character is
//! its code point, `U+002B` for "+", so that the list stays easy to read
//! back. Shift counts for letters, digits and named keys only: for "+" or
//! "?" it is part of how the character is typed.

use std::cell::RefCell;

use slint::platform::Key;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::ui::{App, KeyAction, Keys, ShortcutRow};
use crate::with_state;

/// Where an action works.
const READER: u8 = 1;
const VIEWER: u8 = 2;
const PLAYER: u8 = 4;
const ELSEWHERE: u8 = 8;

struct Spec {
    action: KeyAction,
    /// Its name in `settings.txt`.
    id: &'static str,
    en: &'static str,
    es: &'static str,
    places: u8,
    keys: &'static [&'static str],
}

const fn spec(
    action: KeyAction,
    id: &'static str,
    en: &'static str,
    es: &'static str,
    places: u8,
    keys: &'static [&'static str],
) -> Spec {
    Spec { action, id, en, es, places, keys }
}

/// The actions, in the order Settings lists them. When two share a key in
/// the same place, the first one listed wins.
const ACTIONS: &[Spec] = &[
    spec(
        KeyAction::NextPage,
        "next-page",
        "Next page",
        "Página siguiente",
        READER | VIEWER,
        &["Right", "Down", "PageDown", "Space"],
    ),
    spec(
        KeyAction::PreviousPage,
        "previous-page",
        "Previous page",
        "Página anterior",
        READER | VIEWER,
        &["Left", "Up", "PageUp", "Shift+Space"],
    ),
    spec(KeyAction::FirstPage, "first-page", "First page", "Primera página", READER | VIEWER, &["Home"]),
    spec(KeyAction::LastPage, "last-page", "Last page", "Última página", READER | VIEWER, &["End"]),
    spec(KeyAction::Contents, "contents", "Contents", "Índice", READER | VIEWER, &["Ctrl+T"]),
    spec(KeyAction::Search, "search", "Search the book", "Buscar en el libro", READER | VIEWER, &["Ctrl+F"]),
    spec(KeyAction::Bookmark, "bookmark", "Bookmark this page", "Marcar esta página", READER, &["Ctrl+D"]),
    spec(KeyAction::Notes, "notes", "Notes and highlights", "Notas y resaltados", READER, &[]),
    spec(KeyAction::TextPanel, "text-panel", "Text and page", "Texto y página", READER, &[]),
    spec(KeyAction::ReadAloud, "read-aloud", "Read aloud", "Leer en voz alta", READER, &[]),
    spec(KeyAction::FullScreen, "full-screen", "Full screen", "Pantalla completa", READER, &["F11"]),
    spec(
        KeyAction::ShowControls,
        "show-controls",
        "Show or hide the controls",
        "Mostrar u ocultar los controles",
        READER,
        &["Return"],
    ),
    spec(
        KeyAction::JumpBack,
        "jump-back",
        "Back to where you were",
        "Volver a donde estabas",
        READER,
        &["Alt+Left"],
    ),
    spec(
        KeyAction::LargerText,
        "larger-text",
        "Larger text",
        "Texto más grande",
        READER,
        &["Ctrl+U+003D", "Ctrl+U+002B"],
    ),
    spec(KeyAction::SmallerText, "smaller-text", "Smaller text", "Texto más chico", READER, &["Ctrl+U+002D"]),
    spec(
        KeyAction::DefaultSize,
        "default-size",
        "Usual text size",
        "Tamaño de texto habitual",
        READER,
        &["Ctrl+0"],
    ),
    spec(KeyAction::ZoomIn, "zoom-in", "Zoom in", "Acercar", VIEWER, &["U+002B", "U+003D"]),
    spec(KeyAction::ZoomOut, "zoom-out", "Zoom out", "Alejar", VIEWER, &["U+002D"]),
    spec(KeyAction::ZoomReset, "zoom-reset", "Whole page", "Página entera", VIEWER, &["0"]),
    spec(KeyAction::PlayPause, "play-pause", "Play or pause", "Reproducir o pausar", PLAYER, &["Space"]),
    spec(
        KeyAction::SkipForward,
        "skip-forward",
        "Forward 30 seconds",
        "Adelantar 30 segundos",
        PLAYER,
        &["Right"],
    ),
    spec(KeyAction::SkipBack, "skip-back", "Back 30 seconds", "Retroceder 30 segundos", PLAYER, &["Left"]),
    spec(
        KeyAction::Back,
        "back",
        "Back, or close",
        "Atrás, o cerrar",
        READER | VIEWER | PLAYER | ELSEWHERE,
        &["Escape"],
    ),
];

/// The keys with a name, and Slint's key for each.
const NAMED: &[(&str, Key)] = &[
    ("Left", Key::LeftArrow),
    ("Right", Key::RightArrow),
    ("Up", Key::UpArrow),
    ("Down", Key::DownArrow),
    ("PageUp", Key::PageUp),
    ("PageDown", Key::PageDown),
    ("Home", Key::Home),
    ("End", Key::End),
    ("Return", Key::Return),
    ("Tab", Key::Tab),
    ("Backspace", Key::Backspace),
    ("Delete", Key::Delete),
    ("Insert", Key::Insert),
    ("Escape", Key::Escape),
    ("Space", Key::Space),
    ("F1", Key::F1),
    ("F2", Key::F2),
    ("F3", Key::F3),
    ("F4", Key::F4),
    ("F5", Key::F5),
    ("F6", Key::F6),
    ("F7", Key::F7),
    ("F8", Key::F8),
    ("F9", Key::F9),
    ("F10", Key::F10),
    ("F11", Key::F11),
    ("F12", Key::F12),
];

/// Keys that are only modifiers, or the system's: not keys to set.
const IGNORED: &[Key] = &[
    Key::Shift,
    Key::ShiftR,
    Key::Control,
    Key::ControlR,
    Key::Alt,
    Key::AltGr,
    Key::Meta,
    Key::MetaR,
    Key::CapsLock,
    Key::Back,
];

/// A key with its modifiers.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Combo {
    /// A named key ("Right"), a letter or digit ("T"), or a character by
    /// its code point ("U+002B").
    key: String,
    control: bool,
    alt: bool,
    shift: bool,
    meta: bool,
}

impl Combo {
    /// The key Slint reports, as `text` with its modifiers; `None` for a
    /// modifier alone, or for text that is not one key.
    fn pressed(text: &str, control: bool, alt: bool, shift: bool, meta: bool) -> Option<Combo> {
        if IGNORED.iter().any(|&key| SharedString::from(key) == text) {
            return None;
        }
        let key = if let Some((name, _)) = NAMED.iter().find(|(_, key)| SharedString::from(*key) == text) {
            name.to_string()
        } else {
            let mut chars = text.chars();
            let (Some(c), None) = (chars.next(), chars.next()) else { return None };
            if c.is_control() {
                return None;
            }
            if c.is_alphanumeric() {
                let mut upper = c.to_uppercase();
                match (upper.next(), upper.next()) {
                    (Some(u), None) => u.to_string(),
                    _ => c.to_string(),
                }
            } else {
                return Some(Combo { key: format!("U+{:04X}", c as u32), control, alt, shift: false, meta });
            }
        };
        Some(Combo { key, control, alt, shift, meta })
    }

    /// Reads a key as `settings.txt` writes it.
    fn parse(text: &str) -> Option<Combo> {
        let mut combo = Combo { key: String::new(), control: false, alt: false, shift: false, meta: false };
        let mut rest = text.trim();
        loop {
            if let Some(after) = rest.strip_prefix("Ctrl+") {
                combo.control = true;
                rest = after;
            } else if let Some(after) = rest.strip_prefix("Alt+") {
                combo.alt = true;
                rest = after;
            } else if let Some(after) = rest.strip_prefix("Shift+") {
                combo.shift = true;
                rest = after;
            } else if let Some(after) = rest.strip_prefix("Meta+") {
                combo.meta = true;
                rest = after;
            } else {
                break;
            }
        }
        let named = NAMED.iter().any(|(name, _)| *name == rest);
        let character = rest
            .strip_prefix("U+")
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .and_then(char::from_u32)
            .is_some_and(|c| !c.is_alphanumeric() && !c.is_control());
        let mut chars = rest.chars();
        let plain = matches!((chars.next(), chars.next()), (Some(c), None) if c.is_alphanumeric() && !c.is_lowercase());
        if !(named || character || plain) {
            return None;
        }
        if character {
            combo.shift = false;
        }
        combo.key = rest.to_string();
        Some(combo)
    }

    /// As `settings.txt` writes it.
    fn text(&self) -> String {
        let mut text = String::new();
        for (on, name) in
            [(self.control, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+"), (self.meta, "Meta+")]
        {
            if on {
                text.push_str(name);
            }
        }
        text.push_str(&self.key);
        text
    }

    /// As the reader sees it: "Ctrl+→", "Page Down", "+".
    fn label(&self, spanish: bool) -> String {
        let key = match self.key.as_str() {
            "Left" => "←".to_string(),
            "Right" => "→".to_string(),
            "Up" => "↑".to_string(),
            "Down" => "↓".to_string(),
            "PageUp" => (if spanish { "Re Pág" } else { "Page Up" }).to_string(),
            "PageDown" => (if spanish { "Av Pág" } else { "Page Down" }).to_string(),
            "Home" => (if spanish { "Inicio" } else { "Home" }).to_string(),
            "End" => (if spanish { "Fin" } else { "End" }).to_string(),
            "Return" => "Enter".to_string(),
            "Backspace" => (if spanish { "Retroceso" } else { "Backspace" }).to_string(),
            "Delete" => (if spanish { "Supr" } else { "Delete" }).to_string(),
            "Escape" => "Esc".to_string(),
            "Space" => (if spanish { "Espacio" } else { "Space" }).to_string(),
            other => match other.strip_prefix("U+").and_then(|hex| u32::from_str_radix(hex, 16).ok()) {
                Some(code) => char::from_u32(code).map(String::from).unwrap_or_default(),
                None => other.to_string(),
            },
        };
        let mut label = String::new();
        for (on, name) in [
            (self.control, "Ctrl+"),
            (self.alt, "Alt+"),
            (self.shift, if spanish { "Mayús+" } else { "Shift+" }),
            (self.meta, "Meta+"),
        ] {
            if on {
                label.push_str(name);
            }
        }
        label.push_str(&key);
        label
    }
}

fn defaults() -> Vec<Vec<Combo>> {
    ACTIONS.iter().map(|spec| spec.keys.iter().filter_map(|k| Combo::parse(k)).collect()).collect()
}

thread_local! {
    /// Each action's keys, in the order of `ACTIONS`.
    static BINDINGS: RefCell<Vec<Vec<Combo>>> = RefCell::new(defaults());
}

fn spanish() -> bool {
    with_state(|s| s.lang.is_spanish()).unwrap_or(false)
}

/// Where a key handler is: 0 the reader, 1 the page viewer, 2 the
/// audiobook player, anything else elsewhere.
fn place(code: i32) -> u8 {
    match code {
        0 => READER,
        1 => VIEWER,
        2 => PLAYER,
        _ => ELSEWHERE,
    }
}

/// What `combo` does in `place`, by `bindings`.
fn find(bindings: &[Vec<Combo>], place: u8, combo: &Combo) -> KeyAction {
    ACTIONS
        .iter()
        .zip(bindings)
        .find(|(spec, keys)| spec.places & place != 0 && keys.contains(combo))
        .map_or(KeyAction::None, |(spec, _)| spec.action)
}

/// What the key pressed does where it was pressed.
fn action(place_code: i32, text: &str, control: bool, alt: bool, shift: bool, meta: bool) -> KeyAction {
    let Some(combo) = Combo::pressed(text, control, alt, shift, meta) else { return KeyAction::None };
    BINDINGS.with(|b| find(&b.borrow(), place(place_code), &combo))
}

/// The actions whose keys are not the default ones, for `settings.txt`:
/// `id=key,key;id=key`, an action with no key as `id=`.
pub fn text() -> String {
    let defaults = defaults();
    BINDINGS.with(|b| {
        ACTIONS
            .iter()
            .zip(b.borrow().iter())
            .zip(&defaults)
            .filter(|((_, keys), default)| keys != default)
            .map(|((spec, keys), _)| {
                format!("{}={}", spec.id, keys.iter().map(Combo::text).collect::<Vec<_>>().join(","))
            })
            .collect::<Vec<_>>()
            .join(";")
    })
}

/// Reads the keys `text` sets (see [`text`]); the other actions keep their
/// default ones.
pub fn load(text: &str) {
    let mut bindings = defaults();
    for entry in text.split(';') {
        let Some((id, keys)) = entry.split_once('=') else { continue };
        let Some(at) = ACTIONS.iter().position(|spec| spec.id == id.trim()) else { continue };
        bindings[at] = keys.split(',').filter(|k| !k.trim().is_empty()).filter_map(Combo::parse).collect();
    }
    BINDINGS.with(|b| *b.borrow_mut() = bindings);
}

/// For each action, the other actions that share one of its keys where
/// both work.
fn conflicts(bindings: &[Vec<Combo>]) -> Vec<Vec<usize>> {
    (0..ACTIONS.len())
        .map(|a| {
            (0..ACTIONS.len())
                .filter(|&b| {
                    b != a
                        && ACTIONS[a].places & ACTIONS[b].places != 0
                        && bindings[a].iter().any(|key| bindings[b].contains(key))
                })
                .collect()
        })
        .collect()
}

/// Settings' list again.
pub fn show(app: &App) {
    let spanish = spanish();
    let name = |spec: &Spec| if spanish { spec.es } else { spec.en };
    let rows: Vec<ShortcutRow> = BINDINGS.with(|b| {
        let bindings = b.borrow();
        let conflicts = conflicts(&bindings);
        ACTIONS
            .iter()
            .zip(bindings.iter())
            .zip(conflicts)
            .map(|((spec, keys), others)| ShortcutRow {
                name: name(spec).into(),
                keys: if keys.is_empty() {
                    (if spanish { "Sin tecla" } else { "Not set" }).into()
                } else {
                    keys.iter().map(|k| k.label(spanish)).collect::<Vec<_>>().join(", ").into()
                },
                conflict: if others.is_empty() {
                    "".into()
                } else {
                    let names = others.iter().map(|&o| name(&ACTIONS[o])).collect::<Vec<_>>().join(", ");
                    if spanish {
                        format!("La misma tecla hace: {names}").into()
                    } else {
                        format!("The same key also does: {names}").into()
                    }
                },
                also: format!("{} {} {}", spec.id, spec.en, spec.es).into(),
            })
            .collect()
    });
    app.global::<Keys>().set_rows(ModelRc::new(VecModel::from(rows)));
}

pub fn connect(app: &App) {
    let keys = app.global::<Keys>();
    keys.set_available(cfg!(not(target_os = "android")));
    keys.on_action(|place, text, control, alt, shift, meta| action(place, &text, control, alt, shift, meta));
    let weak = app.as_weak();
    keys.on_set(move |row, text, control, alt, shift, meta| {
        let Some(combo) = Combo::pressed(&text, control, alt, shift, meta) else { return false };
        let Some(app) = weak.upgrade() else { return true };
        if let Ok(row) = usize::try_from(row) {
            BINDINGS.with(|b| {
                if let Some(keys) = b.borrow_mut().get_mut(row) {
                    *keys = vec![combo];
                }
            });
        }
        show(&app);
        true
    });
    let weak = app.as_weak();
    keys.on_reset(move || {
        BINDINGS.with(|b| *b.borrow_mut() = defaults());
        if let Some(app) = weak.upgrade() {
            show(&app);
        }
    });
    show(app);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(k: Key) -> String {
        SharedString::from(k).to_string()
    }

    #[test]
    fn the_defaults_read_back_and_do_what_they_did() {
        let defaults = defaults();
        for (spec, keys) in ACTIONS.iter().zip(&defaults) {
            assert_eq!(keys.len(), spec.keys.len(), "{}", spec.id);
            for (combo, written) in keys.iter().zip(spec.keys) {
                assert_eq!(&combo.text(), written);
            }
        }
        let pressed =
            |text: &str, control, shift| Combo::pressed(text, control, false, shift, false).unwrap();
        assert_eq!(
            find(&defaults, READER, &pressed(&key(Key::RightArrow), false, false)),
            KeyAction::NextPage
        );
        assert_eq!(
            find(&defaults, PLAYER, &pressed(&key(Key::RightArrow), false, false)),
            KeyAction::SkipForward
        );
        assert_eq!(find(&defaults, READER, &pressed(" ", false, true)), KeyAction::PreviousPage);
        assert_eq!(find(&defaults, READER, &pressed("t", true, false)), KeyAction::Contents);
        assert_eq!(find(&defaults, READER, &pressed("T", true, false)), KeyAction::Contents);
        // "+" is typed with Shift on many keyboards: it does not count.
        assert_eq!(find(&defaults, READER, &pressed("+", true, true)), KeyAction::LargerText);
        assert_eq!(find(&defaults, VIEWER, &pressed("+", false, true)), KeyAction::ZoomIn);
        assert_eq!(find(&defaults, ELSEWHERE, &pressed(&key(Key::Escape), false, false)), KeyAction::Back);
        assert_eq!(
            find(&defaults, ELSEWHERE, &pressed(&key(Key::RightArrow), false, false)),
            KeyAction::None
        );
        assert!(Combo::pressed(&key(Key::Shift), false, false, true, false).is_none());
        // No two defaults clash.
        assert!(conflicts(&defaults).iter().all(Vec::is_empty));
    }

    #[test]
    fn keeps_what_changed_and_finds_clashes() {
        load("contents=Ctrl+K;notes=Ctrl+Alt+N,U+003F;read-aloud=;nothing=Ctrl+Q;search=Bogus+");
        let written = text();
        assert_eq!(written, "contents=Ctrl+K;search=;notes=Ctrl+Alt+N,U+003F");
        let bindings = BINDINGS.with(|b| b.borrow().clone());
        assert_eq!(
            find(&bindings, READER, &Combo::pressed("k", true, false, false, false).unwrap()),
            KeyAction::Contents
        );
        assert_eq!(
            find(&bindings, READER, &Combo::pressed("?", false, false, true, false).unwrap()),
            KeyAction::Notes
        );
        assert_eq!(
            find(&bindings, READER, &Combo::pressed("t", true, false, false, false).unwrap()),
            KeyAction::None
        );
        // Notes on Space would clash with the next page, not with play.
        let mut clashing = defaults();
        let notes = ACTIONS.iter().position(|s| s.id == "notes").unwrap();
        clashing[notes] = vec![Combo::parse("Space").unwrap()];
        let found = conflicts(&clashing);
        let next = ACTIONS.iter().position(|s| s.id == "next-page").unwrap();
        let play = ACTIONS.iter().position(|s| s.id == "play-pause").unwrap();
        assert_eq!(found[notes], [next]);
        assert_eq!(found[next], [notes]);
        assert!(found[play].is_empty());
        load("");
        assert_eq!(text(), "");
    }
}
