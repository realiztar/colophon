//! Phase 0, spike A: an EPUB reader with a built-in benchmark, the same code
//! on desktop (a winit window) and on Android (NativeActivity, no Java).
//!
//! On start it measures the engine on the bundled books in a background
//! thread (first page, whole book, memory, and page painting with Vello on
//! the CPU, and with Skia when built in) and shows the results; Vello on the
//! GPU is measured when asked. Then it is a minimal reader to check the
//! rendering by hand. Its own screens are HTML
//! pages laid out and painted by Blitz too, so the spike needs no UI toolkit.

mod app;
mod bench;
#[cfg(not(target_os = "android"))]
mod headless;
mod platform;
mod reader;
mod shell;
mod view;

pub use app::{App, Command, Input, Notify};
#[cfg(feature = "gpu")]
pub use bench::measure_gpu;
pub use bench::{BenchEvent, BookSource, PaintTarget, RendererReport, Report, run_benchmark};
#[cfg(not(target_os = "android"))]
pub use headless::headless;
pub use platform::DeviceInfo;
pub use shell::run;

/// Entry point of the Android app: called by NativeActivity's glue on its own
/// thread once the activity starts.
#[cfg(target_os = "android")]
#[allow(unsafe_code)] // `no_mangle`: the glue looks this symbol up by name.
#[unsafe(no_mangle)]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    platform::android::main(app);
}
