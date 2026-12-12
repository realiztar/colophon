//! What the apps need from each system: the device for the report, memory
//! use, a folder for thumbnails, and the bundled books.

#[cfg(not(target_os = "android"))]
use std::path::{Path, PathBuf};

/// The device the measurements ran on, as the results show it.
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
    pub fn current() -> Self {
        #[cfg(target_os = "android")]
        {
            android::device_info()
        }
        #[cfg(not(target_os = "android"))]
        {
            let os_release = std::fs::read_to_string("/etc/os-release").ok();
            let system = os_release
                .as_deref()
                .and_then(|text| field(text, "PRETTY_NAME=", '\n'))
                .map(|name| name.trim_matches('"').to_string())
                .unwrap_or_else(|| std::env::consts::OS.to_string());
            let cpu = std::fs::read_to_string("/proc/cpuinfo")
                .ok()
                .and_then(|text| {
                    field(&text, "model name", '\n')
                        .map(|v| v.trim_start_matches([' ', '\t', ':']).to_string())
                })
                .or_else(|| std::env::var("PROCESSOR_IDENTIFIER").ok())
                .unwrap_or_default();
            Self { model: "Escritorio".into(), system, cpu, cores: cores(), memory_mb: total_memory_mb() }
        }
    }
}

/// How long an automatic run leaves its results on screen before it goes on
/// ("ime") or quits ("exit"): long enough for a screenshot.
pub const RESULTS_SHOWN: std::time::Duration = std::time::Duration::from_secs(8);

/// Whether to run the measurements on their own at start, for CI: the
/// `COLOPHON_AUTORUN` variable on desktop ("exit" also quits when they end),
/// the `debug.colophon.autorun` property on Android (`adb shell setprop`).
pub fn autorun() -> Option<String> {
    #[cfg(target_os = "android")]
    let value = android::property_value("debug.colophon.autorun");
    #[cfg(not(target_os = "android"))]
    let value = std::env::var("COLOPHON_AUTORUN").unwrap_or_default();
    let value = value.trim().to_string();
    (!value.is_empty() && value != "0").then_some(value)
}

/// Time since the system started this process (Linux and Android), to
/// measure a cold start from the very beginning: on Android that includes
/// the system creating the activity before the app's code runs.
#[cfg(any(target_os = "linux", target_os = "android"))]
#[allow(unsafe_code)] // FFI: sysconf.
pub fn since_process_start() -> Option<std::time::Duration> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    // Fields after the command name, which may hold spaces; `starttime` is
    // the 22nd field, in clock ticks since boot.
    let after_name = &stat[stat.rfind(')')? + 2..];
    let start_ticks: f64 = after_name.split(' ').nth(19)?.parse().ok()?;
    let uptime: f64 = std::fs::read_to_string("/proc/uptime").ok()?.split(' ').next()?.parse().ok()?;
    // SAFETY: sysconf only reads a configuration value.
    let ticks_per_second = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if ticks_per_second <= 0 {
        return None;
    }
    let seconds = uptime - start_ticks / ticks_per_second as f64;
    (seconds >= 0.0).then(|| std::time::Duration::from_secs_f64(seconds))
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub fn since_process_start() -> Option<std::time::Duration> {
    None
}

pub fn cores() -> usize {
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

/// Most memory the process has held at once (peak resident set), in MB.
/// None where the system does not say (Windows).
pub fn peak_memory_mb() -> Option<f64> {
    proc_kb("/proc/self/status", "VmHWM").map(|kb| kb as f64 / 1024.0)
}

/// Memory the process holds now (resident set), in MB.
pub fn memory_mb() -> Option<f64> {
    proc_kb("/proc/self/status", "VmRSS").map(|kb| kb as f64 / 1024.0)
}

fn total_memory_mb() -> Option<u64> {
    proc_kb("/proc/meminfo", "MemTotal").map(|kb| kb / 1024)
}

/// A folder for the app's thumbnails on the desktop: the system's cache
/// folder, else a temporary one.
#[cfg(not(target_os = "android"))]
pub fn cache_dir(app: &str) -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    base.join(app)
}

/// The bundled books on the desktop: the EPUB files in `books/` next to the
/// executable, else those of `list` (one path per line, relative to the
/// repository root `repo`, `#` for comments) that exist.
#[cfg(not(target_os = "android"))]
pub fn desktop_books(list: &str, repo: &Path) -> Vec<PathBuf> {
    let beside = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.join("books")));
    if let Some(entries) = beside.and_then(|dir| std::fs::read_dir(dir).ok()) {
        let mut books: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "epub"))
            .collect();
        books.sort();
        if !books.is_empty() {
            return books;
        }
    }
    list.lines()
        .map(|line| line.split('#').next().unwrap_or("").trim())
        .filter(|line| !line.is_empty())
        .map(|line| repo.join(line))
        .filter(|path| path.exists())
        .collect()
}

#[cfg(target_os = "android")]
pub mod android {
    use std::ffi::{CStr, CString};
    use std::path::PathBuf;

    use android_activity::AndroidApp;
    use jni::objects::{JObject, JValue};
    use jni::{jni_sig, jni_str};

    use super::{DeviceInfo, cores, total_memory_mb};

    /// The EPUB files under `assets/books`, copied once to the app's private
    /// storage (`files/books`) so that they open like any file, in name order.
    pub fn bundled_books(app: &AndroidApp) -> Vec<PathBuf> {
        let Some(files) = app.internal_data_path() else { return Vec::new() };
        let dir = files.join("books");
        if let Err(e) = std::fs::create_dir_all(&dir) {
            log::error!("{}: {e}", dir.display());
            return Vec::new();
        }
        let assets = app.asset_manager();
        let Some(listing) = assets.open_dir(c"books") else { return Vec::new() };
        let mut names: Vec<CString> = listing.collect();
        names.sort();
        names
            .into_iter()
            .filter_map(|name| {
                let name = name.to_str().ok()?.to_owned();
                let path = dir.join(&name);
                if !path.exists() {
                    let mut asset = assets.open(&CString::new(format!("books/{name}")).ok()?)?;
                    let bytes = asset.buffer().ok()?.to_vec();
                    let partial = path.with_extension("part");
                    std::fs::write(&partial, bytes).ok()?;
                    std::fs::rename(&partial, &path).ok()?;
                }
                Some(path)
            })
            .collect()
    }

    /// The app's cache folder for thumbnails.
    pub fn cache_dir(app: &AndroidApp) -> PathBuf {
        app.internal_data_path().unwrap_or_else(std::env::temp_dir).join("thumbnails")
    }

    pub(super) fn device_info() -> DeviceInfo {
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

    /// A system property by name, empty when unset or invalid.
    pub fn property_value(name: &str) -> String {
        CString::new(name).map(|name| property(&name)).unwrap_or_default()
    }

    /// Android's API level.
    pub fn api_level() -> u32 {
        property(c"ro.build.version.sdk").parse().unwrap_or(0)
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

    /// Runs `f` with JNI and the activity, logging a failure as `what`.
    #[allow(unsafe_code)] // JNI, with the references android-activity holds.
    fn with_activity<T>(
        app: &AndroidApp,
        what: &str,
        f: impl FnOnce(&mut jni::Env<'_>, &JObject<'_>) -> jni::errors::Result<T>,
    ) -> Option<T> {
        // SAFETY: android-activity made this pointer from the process's Java
        // VM, which lives as long as the process.
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
        let activity = app.activity_as_ptr() as jni::sys::jobject;
        let result = vm.attach_current_thread(|env| -> jni::errors::Result<T> {
            // SAFETY: a global reference that android-activity owns and keeps
            // valid while `app` lives; a `Cast` never deletes it.
            let activity = unsafe { env.as_cast_raw::<JObject>(&activity)? };
            f(env, &activity)
        });
        result.map_err(|e| log::error!("{what}: {e}")).ok()
    }

    /// Whether the system destroyed the activity: after back, to recreate it
    /// or to reclaim it ("Don't keep activities"). Its `onDestroy` waits
    /// until `android_main` returns, so an app whose event loop never hears
    /// of it must end its process, or the system shows it as not answering.
    pub fn activity_destroyed(app: &AndroidApp) -> bool {
        with_activity(app, "Activity.isDestroyed", |env, activity| {
            env.call_method(activity, jni_str!("isDestroyed"), jni_sig!(() -> boolean), &[])?.z()
        })
        .unwrap_or(false)
    }

    /// Closes the activity, as back does on an app's first screen.
    pub fn finish(app: &AndroidApp) {
        with_activity(app, "Activity.finish", |env, activity| {
            env.call_method(activity, jni_str!("finish"), jni_sig!(() -> void), &[])?.v()
        });
    }

    /// The system bars' size in pixels (left, top, right, bottom), which a
    /// window drawn under translucent bars must keep clear of. Stable
    /// insets: the bars as if shown, without the keyboard. `None` before the
    /// window's first layout.
    pub fn system_bar_insets(app: &AndroidApp) -> Option<[u32; 4]> {
        with_activity(app, "WindowInsets", |env, activity| {
            let window = env
                .call_method(activity, jni_str!("getWindow"), jni_sig!(() -> android.view.Window), &[])?
                .l()?;
            let decor = env
                .call_method(&window, jni_str!("getDecorView"), jni_sig!(() -> android.view.View), &[])?
                .l()?;
            let insets = env
                .call_method(
                    &decor,
                    jni_str!("getRootWindowInsets"),
                    jni_sig!(() -> android.view.WindowInsets),
                    &[],
                )?
                .l()?;
            if insets.is_null() {
                return Ok(None);
            }
            let mut side = |name| -> jni::errors::Result<u32> {
                Ok(u32::try_from(env.call_method(&insets, name, jni_sig!(() -> int), &[])?.i()?).unwrap_or(0))
            };
            Ok(Some([
                side(jni_str!("getStableInsetLeft"))?,
                side(jni_str!("getStableInsetTop"))?,
                side(jni_str!("getStableInsetRight"))?,
                side(jni_str!("getStableInsetBottom"))?,
            ]))
        })
        .flatten()
    }

    /// Whether the user turned animations off (Accessibility, "Remove
    /// animations", or the developer options' animator scale at 0).
    pub fn animations_off(app: &AndroidApp) -> bool {
        with_activity(app, "animator_duration_scale", |env, activity| {
            let resolver = env
                .call_method(activity, jni_str!("getContentResolver"), jni_sig!(() -> android.content.ContentResolver), &[])?
                .l()?;
            let name = env.new_string("animator_duration_scale")?;
            env.call_static_method(
                jni_str!("android/provider/Settings$Global"),
                jni_str!("getFloat"),
                jni_sig!((resolver: android.content.ContentResolver, name: java.lang.String, default: float) -> float),
                &[JValue::Object(&resolver), JValue::Object(&name), JValue::Float(1.0)],
            )?
            .f()
        })
        .is_some_and(|scale| scale == 0.0)
    }

    /// Ends the process at once, as if the system had reclaimed it.
    #[allow(unsafe_code)] // FFI to bionic.
    pub fn exit() -> ! {
        // SAFETY: `_exit` ends the process at once. Unlike `exit`, it runs no
        // atexit handlers, which could race with threads still running.
        unsafe { libc::_exit(0) }
    }
}
