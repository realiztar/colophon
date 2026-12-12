//! Headless mode: the benchmark and a scripted reading session with no
//! window, saving every screen as a PNG. To check the app where there is no
//! display (CI, this repository's development container).

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::time::Instant;

use crate::app::{App, Command, Input};
use crate::bench::{BookSource, run_benchmark};
use crate::platform::DeviceInfo;

/// Runs the benchmark on `books` for a `width × height` screen at `scale`
/// device pixels per CSS px, then reads a little, writing PNGs into `out`.
pub fn headless(
    out: &Path,
    books: Vec<BookSource>,
    width: u32,
    height: u32,
    scale: f32,
) -> Result<(), Box<dyn std::error::Error>> {
    std::fs::create_dir_all(out)?;
    let device = DeviceInfo::current();
    let mut app = App::new(books.clone(), device.clone(), None, Instant::now());
    app.resize(width, height, scale);
    save(out, "00-midiendo", &mut app)?;

    let report = run_benchmark(&books, &app.settings(), device, &|text| eprintln!("{text}"));
    let target = report.target.clone();
    app.set_report(report);
    save(out, "01-resultados", &mut app)?;
    #[cfg(feature = "gpu")]
    if let Some(target) = target {
        let gpu = crate::bench::measure_gpu(&books, &target, &|text| eprintln!("{text}"));
        app.bench_event(crate::bench::BenchEvent::Renderer(gpu));
    }
    #[cfg(not(feature = "gpu"))]
    let _ = target;
    app.handle(Input::Scroll { dy: height as f32 });
    save(out, "02-resultados-abajo", &mut app)?;

    let (w, h) = (width as f32, height as f32);
    app.handle(Input::Command(Command::Read(0)));
    save(out, "03-libro", &mut app)?;
    for _ in 0..3 {
        app.handle(Input::Tap { x: w * 0.9, y: h / 2.0 });
    }
    save(out, "04-tres-paginas-despues", &mut app)?;
    app.handle(Input::Tap { x: w / 2.0, y: h / 2.0 });
    save(out, "05-menu", &mut app)?;
    // "A+" is the third of seven buttons along the top.
    app.handle(Input::Tap { x: w * 2.5 / 7.0, y: 20.0 * scale });
    app.handle(Input::Tap { x: w * 2.5 / 7.0, y: 20.0 * scale });
    save(out, "06-letra-mas-grande", &mut app)?;
    app.handle(Input::Command(Command::Theme));
    save(out, "07-sepia", &mut app)?;
    app.handle(Input::Command(Command::Theme));
    app.handle(Input::Command(Command::Hyphens));
    save(out, "08-noche-sin-guiones", &mut app)?;
    app.handle(Input::Command(Command::NextBook));
    for _ in 0..4 {
        app.handle(Input::Swipe { dx: -200.0 });
    }
    save(out, "09-otro-libro", &mut app)?;
    Ok(())
}

fn save(out: &Path, name: &str, app: &mut App) -> Result<(), Box<dyn std::error::Error>> {
    let (width, height) = app.size();
    let path = out.join(format!("{name}.png"));
    let mut encoder = png::Encoder::new(BufWriter::new(File::create(&path)?), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(app.draw())?;
    eprintln!("→ {}", path.display());
    Ok(())
}
