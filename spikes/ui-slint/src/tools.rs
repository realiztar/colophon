//! The reader's tools beyond the text: the page's light and warmth, a
//! reading timer, full screen and, on Android, the screen's orientation
//! and staying awake while a book is open.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Timer, TimerMode};

use crate::ui::{App, Tools};

thread_local! {
    static TIMER: RefCell<Option<(Timer, Instant)>> = const { RefCell::new(None) };
}

fn spanish() -> bool {
    crate::with_state(|s| s.lang.is_spanish()) == Some(true)
}

/// A book opened: the reader's screen, as the tools set it.
pub fn opened(app: &App) {
    screen(app, true);
    light(app, true);
}

/// The book closed: the screen as the system has it.
pub fn closed(app: &App) {
    screen(app, false);
    light(app, false);
    set_timer(app, 0);
}

/// The light of the page. On Android the screen's own brightness, which
/// the reader sets apart from the system's; elsewhere a shade over the
/// page, which `reader.slint` draws from the same values.
fn light(app: &App, reading: bool) {
    let _level = reading.then(|| app.global::<Tools>().get_brightness()).filter(|b| *b < 0.999);
    #[cfg(target_os = "android")]
    colophon_spike_ui::android_bridge::set_brightness(_level.map(|b| b.clamp(0.02, 1.0)));
    let _ = app;
}

fn screen(app: &App, reading: bool) {
    let tools = app.global::<Tools>();
    let immersive = reading && tools.get_immersive();
    #[cfg(target_os = "android")]
    {
        use colophon_spike_ui::android_bridge::{self as bridge, Orientation};
        bridge::set_immersive(immersive);
        bridge::keep_screen_on(reading);
        bridge::set_orientation(match (reading, tools.get_orientation()) {
            (true, 1) => Orientation::Portrait,
            (true, 2) => Orientation::Landscape,
            _ => Orientation::Auto,
        });
    }
    #[cfg(not(target_os = "android"))]
    {
        let window = app.window();
        if window.is_fullscreen() != immersive {
            window.set_fullscreen(immersive);
        }
    }
}

/// Starts the timer for `minutes`, or with 0 stops it.
fn set_timer(app: &App, minutes: i32) {
    let tools = app.global::<Tools>();
    tools.set_timer(minutes);
    if minutes <= 0 {
        TIMER.with(|t| t.borrow_mut().take());
        tools.set_timer_left("".into());
        return;
    }
    let end = Instant::now() + Duration::from_secs(minutes as u64 * 60);
    let timer = Timer::default();
    let weak = app.as_weak();
    timer.start(TimerMode::Repeated, Duration::from_secs(1), move || {
        if let Some(app) = weak.upgrade() {
            tick(&app);
        }
    });
    TIMER.with(|t| *t.borrow_mut() = Some((timer, end)));
    tick(app);
}

fn tick(app: &App) {
    let Some(end) = TIMER.with(|t| t.borrow().as_ref().map(|(_, end)| *end)) else { return };
    let left = end.saturating_duration_since(Instant::now());
    let tools = app.global::<Tools>();
    if left.is_zero() {
        TIMER.with(|t| t.borrow_mut().take());
        tools.set_timer(0);
        tools.set_timer_left("".into());
        crate::listen::stop(app);
        let text = if spanish() { "Se terminó el tiempo de lectura." } else { "Your reading time is up." };
        crate::notify(app, text.into());
        return;
    }
    let minutes = left.as_secs().div_ceil(60);
    let text = if spanish() { format!("quedan {minutes} min") } else { format!("{minutes} min left") };
    if tools.get_timer_left().as_str() != text {
        tools.set_timer_left(text.into());
    }
}

/// F11 or the window's own button changed full screen: the switch follows.
pub fn full_screen_toggled(app: &App, on: bool) {
    app.global::<Tools>().set_immersive(on);
}

pub fn connect(app: &App) {
    let tools = app.global::<Tools>();
    tools.set_android(cfg!(target_os = "android"));

    let weak = app.as_weak();
    tools.on_light_changed(move || {
        if let Some(app) = weak.upgrade() {
            light(&app, app.get_reading());
        }
    });
    let weak = app.as_weak();
    tools.on_screen_changed(move || {
        if let Some(app) = weak.upgrade() {
            screen(&app, app.get_reading());
        }
    });
    let weak = app.as_weak();
    tools.on_timer_set(move |minutes| {
        if let Some(app) = weak.upgrade() {
            set_timer(&app, minutes);
        }
    });
    let weak = app.as_weak();
    tools.on_spacing_changed(move || {
        if let Some(app) = weak.upgrade() {
            crate::look::changed(&app);
            crate::relayout(&app);
        }
    });
}
