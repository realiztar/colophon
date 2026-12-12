//! The measurements of a run, in the same words for both apps: on the
//! results screen and in the log, where the CI scripts read them.

use std::time::Duration;

use crate::covers::ThumbnailReport;
use crate::device::DeviceInfo;
use crate::frames::{FrameSummary, decimal, percentile};

#[derive(Debug, Clone, Default)]
pub struct Report {
    /// "Slint 1.19.1 · Skia (GL)".
    pub framework: String,
    pub device: DeviceInfo,
    /// From the system creating the process to the first frame.
    pub since_process: Option<Duration>,
    /// From the app's own code starting to the first frame.
    pub since_main: Option<Duration>,
    pub thumbnails: Option<ThumbnailReport>,
    pub scroll: Option<FrameSummary>,
    pub hero: Option<FrameSummary>,
    pub turns: Option<FrameSummary>,
    /// Pages turning with a curl (experiment D), where the app can draw it.
    pub curl_turns: Option<FrameSummary>,
    /// From asking for a page to having it painted, in ms.
    pub page_latency: Vec<f64>,
    /// Colors from a cover: seed and both schemes, in ms.
    pub cover_theme: Vec<f64>,
    pub memory_mb: Option<f64>,
    pub peak_memory_mb: Option<f64>,
    /// The 3D books (experiment D): frames with the pointer moving over
    /// each number of books.
    pub books3d: Vec<(usize, FrameSummary)>,
    /// A 3D book opening and closing.
    pub books3d_open: Option<FrameSummary>,
    /// Video memory the 3D books take, in MB, and the card that draws them.
    pub books3d_gpu_mb: Option<f64>,
    pub books3d_gpu: Option<String>,
    /// The same books lying flat, drawn by the UI: frames while the pointer
    /// goes from book to book.
    pub books2d: Vec<(usize, FrameSummary)>,
    /// What the automatic setting makes of the 3D books.
    pub books_automatic: Option<Automatic>,
}

/// The automatic setting's verdict on the run with the most 3D books: at
/// their middle frame rate, do they lie flat?
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Automatic {
    pub books: usize,
    /// From the middle frame interval: what the setting judges.
    pub fps: f64,
    /// Below this the books lie flat.
    pub limit_fps: f64,
    pub flat: bool,
}

impl Report {
    /// (label, value) pairs.
    pub fn lines(&self, spanish: bool) -> Vec<(String, String)> {
        let t = |es: &str, en: &str| if spanish { es.to_string() } else { en.to_string() };
        let ms = |d: Duration| decimal(d.as_secs_f64() * 1000.0, 0, spanish);
        let mut lines = Vec::new();
        let d = &self.device;
        let mut device = format!("{} · {}", d.model, d.system);
        if !d.cpu.is_empty() {
            device += &format!(" · {}", d.cpu);
        }
        device += &format!(" · {} {}", d.cores, t("núcleos", "cores"));
        if let Some(mb) = d.memory_mb {
            device += &format!(" · {mb} MB");
        }
        lines.push((t("Dispositivo", "Device"), device));
        lines.push((t("Versión", "Build"), format!("{} · {}", self.framework, crate::build_id())));
        if self.since_process.is_some() || self.since_main.is_some() {
            let mut start = Vec::new();
            if let Some(d) = self.since_process {
                start.push(format!(
                    "{} ms {}",
                    ms(d),
                    t("desde que el sistema creó el proceso", "since the system made the process")
                ));
            }
            if let Some(d) = self.since_main {
                start.push(format!(
                    "{} ms {}",
                    ms(d),
                    t("desde que arrancó el código de la app", "since the app's code started")
                ));
            }
            lines.push((
                t("Arranque en frío, hasta el primer cuadro", "Cold start, to the first frame"),
                start.join("; "),
            ));
        }
        if let Some(r) = self.thumbnails {
            lines.push((
                t("Miniaturas de las portadas", "Cover thumbnails"),
                if spanish {
                    format!(
                        "{} hechas en {} ms; {} ya estaban; {} fallaron",
                        r.made,
                        ms(r.elapsed),
                        r.already_there,
                        r.failed
                    )
                } else {
                    format!(
                        "{} made in {} ms; {} already there; {} failed",
                        r.made,
                        ms(r.elapsed),
                        r.already_there,
                        r.failed
                    )
                },
            ));
        }
        for (summary, es, en) in [
            (self.scroll, "Desplazamiento de la biblioteca", "Library scroll"),
            (self.hero, "Transición de la portada (abrir y cerrar)", "Cover transition (open and close)"),
            (self.turns, "Paso de página deslizante", "Sliding page turn"),
            (self.curl_turns, "Paso de página con curva", "Page turn with a curl"),
        ] {
            if let Some(s) = summary {
                lines.push((t(es, en), s.line(spanish)));
            }
        }
        if !self.page_latency.is_empty() {
            lines.push((
                t("Página pintada, de la orden a la imagen", "Page painted, from request to image"),
                format!(
                    "p50 {} ms · p95 {} ms",
                    decimal(percentile(&self.page_latency, 50.0), 1, spanish),
                    decimal(percentile(&self.page_latency, 95.0), 1, spanish)
                ),
            ));
        }
        if !self.cover_theme.is_empty() {
            lines.push((
                t("Colores desde la portada", "Colors from the cover"),
                format!(
                    "p50 {} ms · {} {} ms",
                    decimal(percentile(&self.cover_theme, 50.0), 1, spanish),
                    t("máx.", "max"),
                    decimal(percentile(&self.cover_theme, 100.0), 1, spanish)
                ),
            ));
        }
        for (count, s) in &self.books3d {
            lines.push((
                if spanish {
                    format!("Libros 3D: {count}, con el puntero encima")
                } else {
                    format!("3D books: {count}, the pointer over them")
                },
                s.line(spanish),
            ));
        }
        if let Some(s) = self.books3d_open {
            lines.push((
                t("Libro 3D que se abre y se cierra", "A 3D book opening and closing"),
                s.line(spanish),
            ));
        }
        if let Some(mb) = self.books3d_gpu_mb {
            let card = self.books3d_gpu.as_ref().map_or(String::new(), |gpu| format!(" · {gpu}"));
            lines.push((
                t("Memoria de video de los libros 3D", "Video memory of the 3D books"),
                format!("{} MB{card}", decimal(mb, 0, spanish)),
            ));
        }
        for (count, s) in &self.books2d {
            lines.push((
                if spanish {
                    format!("Libros planos: {count}, con el puntero encima")
                } else {
                    format!("Flat books: {count}, the pointer over them")
                },
                s.line(spanish),
            ));
        }
        if let Some(a) = self.books_automatic {
            let (books, fps, limit) = (a.books, a.fps.round(), a.limit_fps.round());
            lines.push((
                t("Libros en automático", "Books on automatic"),
                match (a.flat, spanish) {
                    (true, true) => {
                        format!("planos: con {books} libros, el 3D va a {fps} fps (menos de {limit})")
                    }
                    (true, false) => {
                        format!("flat: with {books} books, 3D runs at {fps} fps (under {limit})")
                    }
                    (false, true) => format!("en 3D: con {books} libros va a {fps} fps ({limit} o más)"),
                    (false, false) => {
                        format!("in 3D: with {books} books it runs at {fps} fps ({limit} or more)")
                    }
                },
            ));
        }
        if self.memory_mb.is_some() || self.peak_memory_mb.is_some() {
            let show = |v: Option<f64>| v.map_or("?".to_string(), |v| decimal(v, 0, spanish));
            lines.push((
                t("Memoria", "Memory"),
                format!(
                    "{} MB {} · {} MB {}",
                    show(self.memory_mb),
                    t("ahora", "now"),
                    show(self.peak_memory_mb),
                    t("de pico", "peak")
                ),
            ));
        }
        lines
    }

    /// Writes the lines to the log, in English, for the CI scripts.
    pub fn log(&self) {
        for (label, value) in self.lines(false) {
            log::info!("result: {label}: {value}");
        }
    }
}
