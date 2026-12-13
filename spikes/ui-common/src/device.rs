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
        #[cfg(windows)]
        {
            win::device_info()
        }
        #[cfg(not(any(target_os = "android", windows)))]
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

#[cfg(windows)]
pub fn since_process_start() -> Option<std::time::Duration> {
    win::since_process_start()
}

#[cfg(not(any(target_os = "linux", target_os = "android", windows)))]
pub fn since_process_start() -> Option<std::time::Duration> {
    None
}

pub fn cores() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

/// The value after `key` in `text`, up to `end`.
#[cfg(not(windows))]
fn field<'a>(text: &'a str, key: &str, end: char) -> Option<&'a str> {
    let start = text.find(key)? + key.len();
    let rest = &text[start..];
    Some(rest.split(end).next().unwrap_or(rest).trim())
}

/// A field of `/proc/self/status` or `/proc/meminfo`, in kB (Linux, Android).
#[cfg(not(windows))]
fn proc_kb(file: &str, key: &str) -> Option<u64> {
    let text = std::fs::read_to_string(file).ok()?;
    field(&text, key, '\n')?.trim_start_matches(':').split_whitespace().next()?.parse().ok()
}

/// Most memory the process has held at once (peak resident set; on
/// Windows, peak working set), in MB.
pub fn peak_memory_mb() -> Option<f64> {
    #[cfg(windows)]
    return win::process_memory_mb().map(|(_, peak)| peak);
    #[cfg(not(windows))]
    proc_kb("/proc/self/status", "VmHWM").map(|kb| kb as f64 / 1024.0)
}

/// Memory the process holds now (resident set; on Windows, working set),
/// in MB.
pub fn memory_mb() -> Option<f64> {
    #[cfg(windows)]
    return win::process_memory_mb().map(|(now, _)| now);
    #[cfg(not(windows))]
    proc_kb("/proc/self/status", "VmRSS").map(|kb| kb as f64 / 1024.0)
}

#[cfg(not(windows))]
fn total_memory_mb() -> Option<u64> {
    proc_kb("/proc/meminfo", "MemTotal").map(|kb| kb / 1024)
}

/// A file for the log of a desktop app with no console (a release build on
/// Windows): `name` next to the executable, else in the temporary folder.
#[cfg(not(target_os = "android"))]
pub fn log_file(name: &str) -> Option<(PathBuf, std::fs::File)> {
    let beside = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.join(name)));
    [beside, Some(std::env::temp_dir().join(name))]
        .into_iter()
        .flatten()
        .find_map(|path| std::fs::File::create(&path).ok().map(|file| (path, file)))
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

/// What the results show about a Windows computer, and the process's
/// memory: Windows has no /proc.
#[cfg(windows)]
mod win {
    use std::time::Duration;

    use windows::System::Profile::AnalyticsInfo;
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    use windows::Win32::System::SystemInformation::{
        GetSystemTimePreciseAsFileTime, GlobalMemoryStatusEx, MEMORYSTATUSEX,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    use windows::core::{PCWSTR, w};

    use super::{DeviceInfo, cores};

    const MB: f64 = 1024.0 * 1024.0;

    pub(super) fn device_info() -> DeviceInfo {
        DeviceInfo {
            model: "Escritorio".into(),
            system: version().unwrap_or_else(|| "Windows".into()),
            cpu: processor_name().or_else(|| std::env::var("PROCESSOR_IDENTIFIER").ok()).unwrap_or_default(),
            cores: cores(),
            memory_mb: total_memory_mb(),
        }
    }

    /// "Windows 11 · 26100.2894": the version WinRT reports packs four
    /// 16-bit numbers in one; Windows 11 is Windows 10 from build 22000 on,
    /// and the server editions share their builds.
    fn version() -> Option<String> {
        let packed: u64 =
            AnalyticsInfo::VersionInfo().ok()?.DeviceFamilyVersion().ok()?.to_string().parse().ok()?;
        let (build, revision) = ((packed >> 16) & 0xffff, packed & 0xffff);
        let server =
            registry_string(w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"), w!("InstallationType"))
                .is_some_and(|kind| kind == "Server");
        let name = match (server, build) {
            (true, _) => "Windows Server",
            (false, 22000..) => "Windows 11",
            (false, _) => "Windows 10",
        };
        Some(format!("{name} · {build}.{revision}"))
    }

    /// The processor's name, as the system's settings show it.
    fn processor_name() -> Option<String> {
        registry_string(w!(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0"), w!("ProcessorNameString"))
    }

    /// A text value under HKEY_LOCAL_MACHINE, trimmed; `None` when empty.
    #[allow(unsafe_code)] // FFI: the registry.
    fn registry_string(key: PCWSTR, value: PCWSTR) -> Option<String> {
        let mut buffer = [0u16; 128];
        let mut size = std::mem::size_of_val(&buffer) as u32;
        // SAFETY: the buffer and its size in bytes match; RegGetValueW
        // writes at most that many bytes, ending the string with a NUL.
        unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key,
                value,
                RRF_RT_REG_SZ,
                None,
                Some(buffer.as_mut_ptr().cast()),
                Some(&mut size),
            )
        }
        .ok()
        .ok()?;
        let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        let text = String::from_utf16_lossy(&buffer[..len]).trim().to_string();
        (!text.is_empty()).then_some(text)
    }

    #[allow(unsafe_code)] // FFI: GlobalMemoryStatusEx.
    fn total_memory_mb() -> Option<u64> {
        let mut status =
            MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        // SAFETY: the struct's dwLength says its size, as the call requires.
        unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
        Some(status.ullTotalPhys / (1024 * 1024))
    }

    /// The working set now and at its peak, in MB.
    #[allow(unsafe_code)] // FFI: GetProcessMemoryInfo.
    pub(super) fn process_memory_mb() -> Option<(f64, f64)> {
        let mut counters = PROCESS_MEMORY_COUNTERS::default();
        let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        // SAFETY: GetCurrentProcess returns a pseudo handle that needs no
        // closing; the counters are a plain struct of the size given.
        unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) }.ok()?;
        Some((counters.WorkingSetSize as f64 / MB, counters.PeakWorkingSetSize as f64 / MB))
    }

    /// Time since Windows created this process.
    #[allow(unsafe_code)] // FFI: GetProcessTimes.
    pub(super) fn since_process_start() -> Option<Duration> {
        let (mut created, mut exited, mut kernel, mut user) = Default::default();
        // SAFETY: the pseudo handle needs no closing; the call writes one
        // FILETIME to each pointer, all valid.
        unsafe { GetProcessTimes(GetCurrentProcess(), &mut created, &mut exited, &mut kernel, &mut user) }
            .ok()?;
        // SAFETY: it only reads the clock.
        let now = unsafe { GetSystemTimePreciseAsFileTime() };
        // FILETIME counts 100 ns intervals.
        let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
        let since = ticks(now).checked_sub(ticks(created))?;
        Some(Duration::from_nanos(since.saturating_mul(100)))
    }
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
