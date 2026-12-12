//! The screens, as components: the library's grid, a book's page and the
//! cover flying to it, the reader, the settings, the results and the
//! navigation. Their state is in `app::Ui`.

use std::rc::Rc;

use colophon_spike_ui::strings::Texts;
use colophon_spike_ui::theme::{self, ReadingTheme, Scheme};
use dioxus_native::CustomWidgetAttr;
use dioxus_native::prelude::*;

use crate::app::{
    BAR, Hero, LIBRARY_HEADER, Layout, RAIL, Rect, Ui, close_book, go_back, open_book, read, turn_page,
    variables,
};
use crate::books;
use crate::page::{PageImage, PageWidget};

fn texts(ui: &Ui) -> &'static Texts {
    ui.lang.cloned().texts()
}

fn css(c: theme::Color) -> String {
    c.css()
}

fn rgba(c: theme::Color, alpha: f32) -> String {
    format!("rgba({}, {}, {}, {alpha})", c.r, c.g, c.b)
}

fn placeholder(book: usize) -> String {
    let (r, g, b) = books()[book].placeholder();
    format!("rgb({r}, {g}, {b})")
}

/// The library: a title, and the grid of covers, of which only the rows on
/// screen exist.
#[component]
pub(crate) fn Library(layout: Layout) -> Element {
    let mut ui = use_context::<Ui>();
    let rows = use_memo(move || ui.layout().grid().visible_rows(ui.scroll.cloned()));
    let t = texts(&ui);
    let grid = layout.grid();
    let shown = ui.tab.cloned() == 0;
    let ready = ui.covers_ready.cloned();
    let subtitle = if ready {
        t.books(books().len())
    } else {
        format!("{} {}/{}", t.preparing_covers, ui.covers_made.cloned(), books().len())
    };
    let selected = ui.selected.cloned();
    let lifted = ui.hero.cloned().map(|h| h.book);
    let block = Rect { x: layout.content.x, y: layout.content.y, w: grid.area.w, h: layout.content.h };
    let display = if shown { "block" } else { "none" };
    let pad = grid.pad;
    let content_height = grid.content_height();
    let first = rows().start * grid.columns;
    let last = (rows().end * grid.columns).min(books().len());

    rsx! {
        div { class: "block", style: "{block.css()} display: {display};",
            div {
                class: "library-header",
                style: "padding-left: {pad}px; padding-right: {pad}px;",
                div { class: "headline", role: "heading", {t.library} }
                div { class: "subtitle", {subtitle} }
            }
            div {
                class: "grid",
                style: "top: {LIBRARY_HEADER}px; width: {grid.area.w}px; height: {grid.area.h}px;",
                onscroll: move |event| ui.scroll.set(event.scroll_top()),
                onmounted: move |event| ui.grid.set(Some(event.data())),
                div { class: "grid-content", style: "height: {content_height}px;",
                    for index in first..last {
                        BookCell {
                            key: "{index}",
                            index,
                            corner: grid.cell(index),
                            width: grid.cell_width,
                            cover_height: grid.cover_height,
                            ready,
                            selected: selected == Some(index),
                            lifted: lifted == Some(index),
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn BookCell(
    index: usize,
    corner: (f64, f64),
    width: f64,
    cover_height: f64,
    ready: bool,
    selected: bool,
    lifted: bool,
) -> Element {
    let ui = use_context::<Ui>();
    let book = &books()[index];
    let (x, y) = corner;
    let mut class = String::from("cell");
    if selected {
        class.push_str(" selected");
    }
    if lifted {
        class.push_str(" lifted");
    }
    let label =
        if book.author.is_empty() { book.title.clone() } else { format!("{}, {}", book.title, book.author) };
    let progress = book.progress * 100.0;
    let background = placeholder(index);

    rsx! {
        button {
            class,
            style: "left: {x}px; top: {y}px; width: {width}px;",
            aria_label: label,
            onclick: move |_| open_book(ui, index),
            div { class: "cover", style: "height: {cover_height}px; background: {background};",
                div { class: "placeholder-title", {book.title.as_str()} }
                if ready {
                    img { src: "cover://{index}", alt: "" }
                }
                if progress > 0.0 {
                    div { class: "read-bar", style: "width: {progress}%;" }
                }
            }
            div { class: "cell-title", {book.title.as_str()} }
            div { class: "cell-author", {book.author.as_str()} }
        }
    }
}

/// The pane beside the grid on wide windows, before a book is chosen.
#[component]
pub(crate) fn EmptyPane(rect: Rect) -> Element {
    let ui = use_context::<Ui>();
    rsx! {
        div { class: "block empty-pane", style: "{rect.css()}", {texts(&ui).choose_book} }
    }
}

/// A book's page: a pane on wide windows, a page of its own otherwise,
/// fading in as its cover flies to it.
#[component]
pub(crate) fn Detail(book: usize, layout: Layout, scheme: Scheme, hero: Option<Hero>) -> Element {
    let ui = use_context::<Ui>();
    let t = texts(&ui);
    let info = &books()[book];
    let rect = layout.detail();
    let pane = layout.expanded;
    let opacity = hero.map_or(1.0, |h| h.detail_opacity());
    let transition = if hero.is_some_and(|h| h.moving) { "opacity 300ms ease-in-out" } else { "none" };
    let cover_width = layout.detail_cover_width();
    let cover_height = cover_width * 1.5;
    let [left, top, right, _] = if pane { [0.0; 4] } else { layout.insets };
    let glow = top + 64.0 + 16.0 + cover_height;
    let cover_visibility = if hero.is_some() { "hidden" } else { "visible" };
    let ready = ui.covers_ready.cloned();
    let progress = if info.progress > 0.0 { t.percent(info.progress) } else { t.not_started.to_string() };
    let filled = info.progress * 100.0;
    let real = info.is_real();
    let action = if !real {
        t.only_corpus
    } else if info.progress > 0.0 {
        t.continue_reading
    } else {
        t.read
    };
    let year = if info.year > 0 { info.year.to_string() } else { String::new() };
    let background = placeholder(book);
    let ink = css(scheme.on_surface);

    rsx! {
        div {
            class: "detail",
            role: "dialog",
            aria_label: info.title.as_str(),
            style: "{rect.css()} {variables(&scheme)} opacity: {opacity}; transition: {transition};",
            div { class: "detail-glow", style: "height: {glow}px;" }
            div {
                class: "detail-body",
                style: "padding-top: {top}px; padding-left: {left}px; padding-right: {right}px;",
                div { class: "detail-bar",
                    if !pane {
                        button {
                            class: "icon-button",
                            aria_label: t.back,
                            onclick: move |_| close_book(ui),
                            Icon { shape: Shape::Back, color: ink }
                        }
                    }
                }
                div { class: "detail-header",
                    div {
                        class: "detail-cover",
                        style: "width: {cover_width}px; height: {cover_height}px; background: {background}; visibility: {cover_visibility};",
                        if ready {
                            img { src: "cover://{book}", alt: "" }
                        }
                    }
                    div { class: "detail-text",
                        div { class: "detail-title", role: "heading", {info.title.as_str()} }
                        div { class: "detail-author", {info.author.as_str()} }
                        div { class: "detail-year", {year} }
                    }
                }
                div { class: "detail-progress",
                    {progress}
                    div { class: "track",
                        div { class: "fill", style: "width: {filled}%;" }
                    }
                }
                div { class: "detail-actions",
                    button {
                        class: if real { "filled-button" } else { "filled-button disabled" },
                        disabled: !real,
                        onclick: move |_| {
                            if real {
                                read(ui, book);
                            }
                        },
                        {action}
                    }
                }
            }
        }
    }
}

/// The cover in flight: at its place on the book's page, moved back to the
/// grid by a transform, which a CSS transition then runs.
#[component]
pub(crate) fn HeroCover(hero: Hero) -> Element {
    let ui = use_context::<Ui>();
    let Hero { book, from, to, .. } = hero;
    let transform = if hero.at_grid() {
        format!(
            "translate({}px, {}px) scale({}, {})",
            from.x - to.x,
            from.y - to.y,
            from.w / to.w,
            from.h / to.h
        )
    } else {
        "none".to_string()
    };
    let transition = if hero.moving { "transform 300ms ease-in-out" } else { "none" };
    let background = placeholder(book);
    let ready = ui.covers_ready.cloned();
    rsx! {
        div {
            class: "hero",
            style: "{to.css()} transform: {transform}; transition: {transition}; background: {background};",
            if ready {
                img { src: "cover://{book}", alt: "" }
            }
        }
    }
}

/// The reader: the pages of the engine of experiment A, which slide on a
/// turn; a tap at the sides turns, in the middle shows the bars.
#[component]
pub(crate) fn Reader(layout: Layout) -> Element {
    let mut ui = use_context::<Ui>();
    let t = texts(&ui);
    let colors = ReadingTheme::ALL[ui.reading_theme.cloned().min(4)].colors();
    let (paper, ink) = (colors.background, colors.text);
    let [_, top, _, bottom] = layout.insets;
    let (width, height) = (layout.width, layout.height);
    let area_height = height - top - bottom;
    let pages = ui.pages.read().clone();
    let chrome = ui.chrome.cloned();
    let title = ui.reader_title.cloned();
    let location = ui
        .location
        .cloned()
        .map(|(document, documents, page, pages)| {
            let part = if ui.lang.cloned().is_spanish() { "parte" } else { "part" };
            format!("{} · {part} {document}/{documents}", t.page(page, pages))
        })
        .unwrap_or_default();
    let progress = ui.progress.cloned() * 100.0;
    let pressed = use_hook(|| Rc::new(std::cell::Cell::new(None::<(f64, f64)>)));
    let released = Rc::clone(&pressed);

    let mut shown = Vec::with_capacity(2);
    let (enter, leave) =
        if pages.forward { ("in-next", "out-next") } else { ("in-previous", "out-previous") };
    if let Some((number, image)) = pages.previous.clone() {
        shown.push((number, image, leave));
    }
    if let Some((number, image)) = pages.current.clone() {
        shown.push((number, image, if pages.sliding { enter } else { "" }));
    }

    let ink_text = css(ink);
    let bar = rgba(paper, 0.94);
    let rail = rgba(ink, 0.2);
    let fill = rgba(ink, 0.7);
    let top_height = top + 56.0;
    let bottom_height = bottom + 48.0;
    let bottom_padding = bottom + 8.0;

    rsx! {
        div {
            class: "reader",
            style: "width: {width}px; height: {height}px; background: {css(paper)};",
            div {
                class: "page-area",
                role: "img",
                aria_label: location.as_str(),
                style: "top: {top}px; width: {width}px; height: {area_height}px;",
                onpointerdown: move |event| {
                    let point = event.client_coordinates();
                    pressed.set(Some((point.x, point.y)));
                },
                onpointerup: move |event| {
                    let Some((x0, y0)) = released.take() else { return };
                    let point = event.client_coordinates();
                    let (dx, dy) = (point.x - x0, point.y - y0);
                    if dx.abs() > 40.0 && dx.abs() > dy.abs() {
                        turn_page(ui, dx < 0.0);
                    } else if point.x < width / 3.0 {
                        turn_page(ui, false);
                    } else if point.x > width * 2.0 / 3.0 {
                        turn_page(ui, true);
                    } else {
                        ui.chrome.toggle();
                    }
                },
                for (number, image, class) in shown {
                    PageView { key: "{number}", image, class }
                }
            }
            if chrome {
                div {
                    class: "reader-top",
                    style: "height: {top_height}px; padding-top: {top}px; background: {bar}; color: {ink_text};",
                    button {
                        class: "icon-button",
                        aria_label: t.back,
                        onclick: move |_| {
                            go_back(ui);
                        },
                        Icon { shape: Shape::Back, color: ink_text.clone() }
                    }
                    div { class: "reader-title", {title} }
                }
                div {
                    class: "reader-bottom",
                    style: "height: {bottom_height}px; padding-bottom: {bottom_padding}px; background: {bar}; color: {ink_text};",
                    div { class: "reader-location", {location.clone()} }
                    div { class: "reader-track", style: "background: {rail};",
                        div { style: "height: 3px; width: {progress}%; background: {fill};" }
                    }
                }
            }
        }
    }
}

/// One page, drawn by a custom widget; `class` names its slide.
#[component]
fn PageView(image: PageImage, class: &'static str) -> Element {
    let widget = use_hook(|| CustomWidgetAttr::new(PageWidget::new(image.clone())));
    rsx! {
        div { class: "page {class}",
            object { "data": widget.clone() }
        }
    }
}

/// The settings: a text field for the keyboard test, the language, the
/// appearance and the reading.
#[component]
pub(crate) fn SettingsScreen(layout: Layout) -> Element {
    let mut ui = use_context::<Ui>();
    let t = texts(&ui);
    let mut dragged = use_signal(|| None::<f32>);
    let shown = ui.tab.cloned() == 1;
    let rect = layout.content;
    let pad = if rect.w < 600.0 { 16.0 } else { 24.0 };
    let bottom = if layout.compact { 0.0 } else { layout.insets[3] } + 24.0;
    let display = if shown { "block" } else { "none" };
    let name = ui.name.cloned();
    let greeting = t.greet(&name);
    let language = if ui.lang.cloned().is_spanish() { 0 } else { 1 };
    let mode = match ui.mode.cloned() {
        0 => 2,
        mode => mode - 1,
    };
    let reading_theme = ui.reading_theme.cloned();
    let font_size = dragged.cloned().unwrap_or(ui.font_size.cloned());

    rsx! {
        div {
            class: "block scroll page-pad",
            style: "{rect.css()} padding-left: {pad}px; padding-right: {pad}px; padding-bottom: {bottom}px; display: {display};",
            div { class: "headline", role: "heading", {t.settings} }

            div { class: "section-title", {t.profile} }
            div { class: "field-label", {t.your_name} }
            input {
                class: "text-field",
                r#type: "text",
                value: name,
                placeholder: t.your_name_hint,
                aria_label: t.your_name,
                oninput: move |event| {
                    let value = event.value();
                    log::info!("name: {value}");
                    ui.name.set(value);
                },
                onmounted: move |event| ui.name_field.set(Some(event.data())),
            }
            div { class: "greeting", {greeting} }

            div { class: "section-title", {t.language} }
            Segmented {
                options: vec!["Español".to_string(), "English".to_string()],
                current: language,
                on_select: move |index: usize| ui.lang.set(if index == 0 { colophon_spike_ui::strings::Lang::Es } else { colophon_spike_ui::strings::Lang::En }),
            }

            div { class: "section-title", {t.appearance} }
            Segmented {
                options: vec![t.light.to_string(), t.dark.to_string(), t.automatic.to_string()],
                current: mode,
                on_select: move |index: usize| ui.mode.set(if index == 2 { 0 } else { index + 1 }),
            }
            SettingRow {
                title: t.system_color,
                hint: t.system_color_hint,
                on: ui.system_color.cloned(),
                on_toggle: move |on| ui.system_color.set(on),
            }
            SettingRow {
                title: t.cover_colors,
                hint: t.cover_colors_hint,
                on: ui.cover_colors.cloned(),
                on_toggle: move |on| ui.cover_colors.set(on),
            }
            SettingRow {
                title: t.reduce_motion,
                hint: t.reduce_motion_hint,
                on: ui.reduce_motion.cloned(),
                on_toggle: move |on| ui.reduce_motion.set(on),
            }

            div { class: "section-title", {t.reading} }
            div { class: "setting-title", style: "margin-top: 12px;", {t.reading_theme} }
            div { class: "swatches", role: "radiogroup",
                for (index, theme) in ReadingTheme::ALL.into_iter().enumerate() {
                    Swatch {
                        key: "{index}",
                        label: t.reading_themes[index],
                        paper: css(theme.colors().background),
                        ink: css(theme.colors().text),
                        on: index == reading_theme,
                        on_select: move |_| ui.reading_theme.set(index),
                    }
                }
            }
            div { class: "setting-title", style: "margin-top: 16px;", {t.page_turn} }
            Segmented {
                options: vec![t.slide.to_string(), t.no_animation.to_string()],
                current: ui.page_turn.cloned(),
                on_select: move |index: usize| ui.page_turn.set(index),
            }
            div { class: "slider-head",
                div { class: "setting-title grow", {t.font_size} }
                div { class: "muted", "{font_size} px" }
            }
            Slider {
                label: t.font_size,
                value: font_size,
                minimum: 14.0,
                maximum: 28.0,
                on_change: move |value| dragged.set(Some(value)),
                on_release: move |value| {
                    dragged.set(None);
                    ui.font_size.set(value);
                },
            }
        }
    }
}

#[component]
fn Segmented(options: Vec<String>, current: usize, on_select: EventHandler<usize>) -> Element {
    rsx! {
        div { class: "segmented", role: "radiogroup",
            for (index, option) in options.into_iter().enumerate() {
                button {
                    key: "{index}",
                    class: match (index == 0, index == current) {
                        (true, true) => "segment first on",
                        (true, false) => "segment first",
                        (false, true) => "segment on",
                        (false, false) => "segment",
                    },
                    role: "radio",
                    aria_checked: index == current,
                    onclick: move |_| on_select.call(index),
                    {option}
                }
            }
        }
    }
}

#[component]
fn SettingRow(title: &'static str, hint: &'static str, on: bool, on_toggle: EventHandler<bool>) -> Element {
    rsx! {
        div { class: "setting-row",
            div { class: "setting-text",
                div { class: "setting-title", {title} }
                div { class: "setting-hint", {hint} }
            }
            button {
                class: if on { "switch on" } else { "switch" },
                role: "switch",
                aria_checked: on,
                aria_label: title,
                onclick: move |_| on_toggle.call(!on),
                div { class: "knob" }
            }
        }
    }
}

#[component]
fn Swatch(label: &'static str, paper: String, ink: String, on: bool, on_select: EventHandler<()>) -> Element {
    rsx! {
        button {
            class: if on { "swatch on" } else { "swatch" },
            role: "radio",
            aria_checked: on,
            aria_label: label,
            onclick: move |_| on_select.call(()),
            div { class: "swatch-dot", style: "background: {paper}; color: {ink};", "Aa" }
            div { class: "swatch-label", {label} }
        }
    }
}

/// A slider for the pointer: it captures the pointer while pressed and
/// reports the value on release.
#[component]
fn Slider(
    label: &'static str,
    value: f32,
    minimum: f32,
    maximum: f32,
    on_change: EventHandler<f32>,
    on_release: EventHandler<f32>,
) -> Element {
    let mut track = use_signal(|| None::<Rc<MountedData>>);
    let mut span = use_signal(|| None::<(f64, f64)>);
    let mut dragging = use_signal(|| false);
    let fraction = ((value - minimum) / (maximum - minimum)).clamp(0.0, 1.0) * 100.0;
    let value_at = move |x: f64| -> Option<f32> {
        let (left, width) = span.cloned()?;
        let f = ((x - left) / width.max(1.0)).clamp(0.0, 1.0) as f32;
        Some((minimum + f * (maximum - minimum)).round())
    };

    rsx! {
        div {
            class: "slider",
            role: "slider",
            aria_label: label,
            aria_valuemin: minimum,
            aria_valuemax: maximum,
            aria_valuenow: value,
            onmounted: move |event| track.set(Some(event.data())),
            onpointerdown: move |event| {
                let x = event.client_coordinates().x;
                let pointer = event.pointer_id();
                dragging.set(true);
                let Some(track) = track.cloned() else { return };
                spawn(async move {
                    let _ = track.set_pointer_capture(pointer).await;
                    if let Ok(rect) = track.get_client_rect().await {
                        span.set(Some((rect.origin.x, rect.size.width)));
                        if let Some(value) = value_at(x) {
                            on_change.call(value);
                        }
                    }
                });
            },
            onpointermove: move |event| {
                if dragging.cloned() && let Some(value) = value_at(event.client_coordinates().x) {
                    on_change.call(value);
                }
            },
            onpointerup: move |event| {
                if dragging.cloned() {
                    dragging.set(false);
                    on_release.call(value_at(event.client_coordinates().x).unwrap_or(value));
                }
            },
            div { class: "slider-rail" }
            div { class: "slider-fill", style: "width: {fraction}%;" }
            div { class: "slider-thumb", style: "left: {fraction}%;" }
        }
    }
}

/// The measurements and their results.
#[component]
pub(crate) fn Results(layout: Layout) -> Element {
    let ui = use_context::<Ui>();
    let t = texts(&ui);
    let lines = use_memo(move || {
        let spanish = ui.lang.read().is_spanish();
        if ui.measured.cloned() == 0 {
            Vec::new()
        } else {
            crate::with_state(|s| s.report.lines(spanish)).unwrap_or_default()
        }
    });
    let shown = ui.tab.cloned() == 2;
    let rect = layout.content;
    let pad = if rect.w < 600.0 { 16.0 } else { 24.0 };
    let bottom = if layout.compact { 0.0 } else { layout.insets[3] } + 24.0;
    let display = if shown { "block" } else { "none" };
    let measuring = ui.measuring.cloned();
    let status = ui.status.cloned();
    let hint = if status.is_empty() && lines.read().is_empty() { t.measure_hint.to_string() } else { status };

    rsx! {
        div {
            class: "block scroll page-pad",
            style: "{rect.css()} padding-left: {pad}px; padding-right: {pad}px; padding-bottom: {bottom}px; display: {display};",
            div { class: "headline", role: "heading", {t.results} }
            div { style: "margin-top: 12px;",
                button {
                    class: if measuring { "filled-button disabled" } else { "filled-button" },
                    disabled: measuring,
                    onclick: move |_| crate::bench::start(ui),
                    {if measuring { t.measuring } else { t.measure }}
                }
            }
            div { class: "status", {hint} }
            for (index, (label, value)) in lines().into_iter().enumerate() {
                div { key: "{index}", class: "result",
                    div { class: "result-label", {label} }
                    div { class: "result-value", {value} }
                }
            }
        }
    }
}

/// The navigation: a bar at the bottom on phones, a rail at the side on
/// wider windows.
#[component]
pub(crate) fn Navigation(layout: Layout, scheme: Scheme) -> Element {
    let ui = use_context::<Ui>();
    let t = texts(&ui);
    let tab = ui.tab.cloned();
    let [left, top, right, bottom] = layout.insets;
    let items = [(t.library, Shape::Library), (t.settings, Shape::Settings), (t.results, Shape::Results)];
    let (class, style) = if layout.compact {
        (
            "nav-bar",
            format!(
                "top: {}px; width: {}px; height: {}px; padding-left: {left}px; padding-right: {right}px; padding-bottom: {bottom}px;",
                layout.height - BAR - bottom,
                layout.width,
                BAR + bottom
            ),
        )
    } else {
        (
            "nav-rail",
            format!(
                "width: {}px; height: {}px; padding-top: {}px; padding-left: {left}px;",
                RAIL + left,
                layout.height,
                top + 24.0
            ),
        )
    };
    rsx! {
        div { class, role: "tablist", style,
            for (index, (label, shape)) in items.into_iter().enumerate() {
                NavItem {
                    key: "{index}",
                    label,
                    shape,
                    on: index == tab,
                    color: css(if index == tab { scheme.on_secondary_container } else { scheme.on_surface_variant }),
                    on_select: move |_| {
                        let mut tab = ui.tab;
                        tab.set(index);
                    },
                }
            }
        }
    }
}

#[component]
fn NavItem(
    label: &'static str,
    shape: Shape,
    on: bool,
    color: String,
    on_select: EventHandler<()>,
) -> Element {
    rsx! {
        button {
            class: if on { "nav-item on" } else { "nav-item" },
            role: "tab",
            aria_selected: on,
            aria_label: label,
            onclick: move |_| on_select.call(()),
            div { class: "nav-pill",
                Icon { shape, color }
            }
            div { class: "nav-label", {label} }
        }
    }
}

/// The app's icons, the same as the Slint app's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Shape {
    Back,
    Library,
    Settings,
    Results,
}

/// An icon in `color`. Blitz draws inline SVG through usvg, which does not
/// see the page's CSS, so the color is an attribute; the key makes a new
/// element when it changes.
#[component]
fn Icon(shape: Shape, color: String) -> Element {
    let body = match shape {
        Shape::Back => rsx! {
            path { "d": "M20 11H7.8l5.6-5.6L12 4l-8 8 8 8 1.4-1.4L7.8 13H20z" }
        },
        Shape::Library => rsx! {
            rect { "x": "3", "y": "4", "width": "4", "height": "16", "rx": "1" }
            rect { "x": "9", "y": "4", "width": "4", "height": "16", "rx": "1" }
            rect { "x": "15.2", "y": "4.6", "width": "4", "height": "16", "rx": "1", "transform": "rotate(-12 17.2 12.6)" }
        },
        Shape::Settings => rsx! {
            rect { "x": "3", "y": "5", "width": "18", "height": "2", "rx": "1" }
            circle { "cx": "8", "cy": "6", "r": "2.6" }
            rect { "x": "3", "y": "11", "width": "18", "height": "2", "rx": "1" }
            circle { "cx": "16", "cy": "12", "r": "2.6" }
            rect { "x": "3", "y": "17", "width": "18", "height": "2", "rx": "1" }
            circle { "cx": "10", "cy": "18", "r": "2.6" }
        },
        Shape::Results => rsx! {
            rect { "x": "4", "y": "12", "width": "4", "height": "8", "rx": "1" }
            rect { "x": "10", "y": "6", "width": "4", "height": "14", "rx": "1" }
            rect { "x": "16", "y": "9", "width": "4", "height": "11", "rx": "1" }
        },
    };
    rsx! {
        for color in std::iter::once(color) {
            svg {
                key: "{color}",
                "viewBox": "0 0 24 24",
                "width": "24",
                "height": "24",
                "fill": "{color}",
                "aria-hidden": "true",
                {body.clone()}
            }
        }
    }
}
