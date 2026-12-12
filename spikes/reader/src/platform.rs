//! What the spike needs from each system: a description of the device for
//! the report, memory use, and (on Android) the books bundled as assets.

use std::time::Instant;

/// The device the benchmark ran on, as shown in the report.
#[derive(Debug, Clone, Default)]
pub struct DeviceInfo {
    /// Maker and model ("Google Pixel 7"), or the kind of computer.
    pub model: String,
    /// Operating system and version.
    pub system: String,
    /// Processor or system-on-chip, when the system says.
    pub cpu: String,
    pub cores: usize,
    pub memory_mb: Option<u64>,
}

impl DeviceInfo {
    #[cfg(not(target_os = "android"))]
    pub fn current() -> Self {
        let os_release = std::fs::read_to_string("/etc/os-release").ok();
        let system = os_release
            .as_deref()
            .and_then(|text| field(text, "PRETTY_NAME=", '\n'))
            .map(|name| name.trim_matches('"').to_string())
            .unwrap_or_else(|| std::env::consts::OS.to_string());
        let cpu = std::fs::read_to_string("/proc/cpuinfo")
            .ok()
            .and_then(|text| {
                field(&text, "model name", '\n').map(|v| v.trim_start_matches([' ', '\t', ':']).to_string())
            })
            .or_else(|| std::env::var("PROCESSOR_IDENTIFIER").ok())
            .unwrap_or_default();
        Self { model: "Escritorio".into(), system, cpu, cores: cores(), memory_mb: total_memory_mb() }
    }
}

fn cores() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

/// The value after `key` in `text`, up to `end`.
fn field<'a>(text: &'a str, key: &str, end: char) -> Option<&'a str> {
    let start = text.find(key)? + key.len();
    let rest = &text[start..];
    Some(rest.split(end).next().unwrap_or(rest).trim())
}

/// A field of `/proc/self/status` or `/proc/meminfo`, in kB (Linux, Android).
fn proc_kb(file: &str, key: &str) -> Option<u64> {
    let text = std::fs::read_to_string(file).ok()?;
    field(&text, key, '\n')?.trim_start_matches(':').split_whitespace().next()?.parse().ok()
}

/// Most memory the process has held at once (peak resident set), in kB.
pub fn peak_memory_kb() -> Option<u64> {
    proc_kb("/proc/self/status", "VmHWM")
}

/// Memory the process holds now (resident set), in kB.
pub fn memory_kb() -> Option<u64> {
    proc_kb("/proc/self/status", "VmRSS")
}

fn total_memory_mb() -> Option<u64> {
    proc_kb("/proc/meminfo", "MemTotal").map(|kb| kb / 1024)
}

/// Milliseconds since `start`.
pub fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

#[cfg(target_os = "android")]
pub mod android {
    use std::ffi::{CStr, CString};
    use std::panic::AssertUnwindSafe;
    use std::time::Instant;

    use jni::objects::JObject;
    use jni::{jni_sig, jni_str};
    use winit::event_loop::EventLoop;
    use winit::platform::android::EventLoopBuilderExtAndroid;
    use winit::platform::android::activity::AndroidApp;

    use super::{DeviceInfo, cores, ms, total_memory_mb};
    use crate::bench::BookSource;

    pub fn main(app: AndroidApp) {
        let started = Instant::now();
        android_logger::init_once(
            android_logger::Config::default()
                .with_max_level(log::LevelFilter::Info)
                .with_tag("colophon")
                .with_filter(android_logger::FilterBuilder::new().parse("info,xml5ever=error").build()),
        );
        // Panics would otherwise vanish with stderr.
        std::panic::set_hook(Box::new(|info| log::error!("{info}")));

        let books = bundled_books(&app);
        log::info!("{} bundled books", books.len());
        let ran = std::panic::catch_unwind(AssertUnwindSafe(|| {
            match EventLoop::with_user_event().with_android_app(app).build() {
                Ok(event_loop) => {
                    log::info!("event loop ready");
                    if let Err(e) = crate::shell::run(event_loop, books, device_info(), started) {
                        log::error!("event loop: {e}");
                    }
                }
                Err(e) => log::error!("no event loop: {e}"),
            }
        }));
        if ran.is_err() {
            // Unwinding out of here would finish the activity and leave the
            // process without a window: crash instead, so the system reports
            // it and the next start gets a new process.
            log::error!("the event loop panicked");
            std::process::abort();
        }
        // Returning would finish the activity but keep the process, and
        // winit cannot make a second event loop in it when the app opens
        // again: end the process instead, as if the system had reclaimed it.
        log::info!("leaving");
        exit()
    }

    /// Whether the system destroyed the activity: to recreate it (after a
    /// configuration change the manifest does not take), or to reclaim it
    /// ("Don't keep activities"). winit 0.30 ignores it, and the activity's
    /// `onDestroy` waits until `android_main` returns: the app must leave,
    /// or it hangs on a blank screen.
    #[allow(unsafe_code)] // JNI, with the references android-activity holds.
    pub fn activity_destroyed(app: &AndroidApp) -> bool {
        // SAFETY: android-activity made this pointer from the process's Java
        // VM, which lives as long as the process.
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
        let activity = app.activity_as_ptr() as jni::sys::jobject;
        let destroyed = vm.attach_current_thread(|env| -> jni::errors::Result<bool> {
            // SAFETY: a global reference that android-activity owns and keeps
            // valid while `app` lives; a `Cast` never deletes it.
            let activity = unsafe { env.as_cast_raw::<JObject>(&activity)? };
            env.call_method(&activity, jni_str!("isDestroyed"), jni_sig!(() -> boolean), &[])?.z()
        });
        destroyed.unwrap_or_else(|e| {
            log::error!("Activity.isDestroyed: {e}");
            false
        })
    }

    #[allow(unsafe_code)] // FFI to bionic.
    fn exit() -> ! {
        // SAFETY: `_exit` ends the process at once. Unlike `exit`, it runs no
        // atexit handlers, which could race with threads still running (the
        // benchmark, a GPU driver's).
        unsafe { libc::_exit(0) }
    }

    /// The EPUB files under `assets/books`, in name order.
    fn bundled_books(app: &AndroidApp) -> Vec<BookSource> {
        let assets = app.asset_manager();
        let Some(dir) = assets.open_dir(c"books") else { return Vec::new() };
        let mut names: Vec<CString> = dir.collect();
        names.sort();
        names
            .into_iter()
            .filter_map(|file| {
                let file = file.to_str().ok()?;
                let start = Instant::now();
                let mut asset = assets.open(&CString::new(format!("books/{file}")).ok()?)?;
                let bytes = asset.buffer().ok()?.to_vec();
                Some(BookSource::new(file, bytes, ms(start)))
            })
            .collect()
    }

    fn device_info() -> DeviceInfo {
        let maker = property(c"ro.product.manufacturer");
        let model = property(c"ro.product.model");
        let soc = [property(c"ro.soc.manufacturer"), property(c"ro.soc.model")].join(" ");
        DeviceInfo {
            model: if model.starts_with(&maker) { model } else { format!("{maker} {model}") },
            system: format!(
                "Android {} (API {})",
                property(c"ro.build.version.release"),
                property(c"ro.build.version.sdk")
            ),
            cpu: if soc.trim().is_empty() { property(c"ro.hardware") } else { soc.trim().to_string() },
            cores: cores(),
            memory_mb: total_memory_mb(),
        }
    }

    /// A system property ("ro.product.model"), empty when unset.
    #[allow(unsafe_code)] // FFI to bionic.
    fn property(name: &CStr) -> String {
        let mut value = [0 as libc::c_char; libc::PROP_VALUE_MAX as usize];
        // SAFETY: `name` is NUL-terminated and `value` has the PROP_VALUE_MAX
        // bytes the call may write, terminator included.
        let len = unsafe { libc::__system_property_get(name.as_ptr(), value.as_mut_ptr()) };
        if len <= 0 {
            return String::new();
        }
        // SAFETY: on success the call wrote a NUL-terminated string into `value`.
        unsafe { CStr::from_ptr(value.as_ptr()) }.to_string_lossy().into_owned()
    }
}
