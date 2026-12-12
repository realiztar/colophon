//! The system's own colors (experiment C): the accent color, from the
//! wallpaper palette on Android 12+, from the personalization settings on
//! Windows and from the XDG desktop portal on Linux; and, on Linux, whether
//! the user prefers a dark interface. Each falls back to Colophon's seed.

use colophon_theme::Color;

/// What the system says about its colors; `None` where it says nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SystemColors {
    pub accent: Option<Color>,
    /// Only where the framework cannot tell (Linux portals).
    pub prefers_dark: Option<bool>,
}

/// Reads the system's colors now (Windows and Linux).
#[cfg(not(target_os = "android"))]
pub fn system_colors() -> SystemColors {
    #[cfg(windows)]
    {
        SystemColors { accent: windows::accent(), prefers_dark: None }
    }
    #[cfg(target_os = "linux")]
    {
        portal::read().unwrap_or_default()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        SystemColors::default()
    }
}

/// Calls `on_change` with the new colors each time the user changes them,
/// from another thread (Windows and Linux).
#[cfg(not(target_os = "android"))]
pub fn watch(on_change: impl Fn(SystemColors) + Send + Sync + 'static) {
    #[cfg(windows)]
    windows::watch(on_change);
    #[cfg(target_os = "linux")]
    std::thread::Builder::new()
        .name("portal".into())
        .spawn(move || {
            if let Err(e) = portal::watch(&on_change) {
                log::info!("no XDG portal for colors: {e}");
            }
        })
        .map(drop)
        .unwrap_or_else(|e| log::error!("no thread for the portal: {e}"));
    #[cfg(not(any(windows, target_os = "linux")))]
    drop(on_change);
}

#[cfg(windows)]
mod windows {
    use colophon_theme::Color;
    use windows::Foundation::TypedEventHandler;
    use windows::UI::ViewManagement::{UIColorType, UISettings};

    use super::SystemColors;

    pub fn accent() -> Option<Color> {
        let settings = UISettings::new().ok()?;
        let c = settings.GetColorValue(UIColorType::Accent).ok()?;
        Some(Color::rgb(c.R, c.G, c.B))
    }

    pub fn watch(on_change: impl Fn(SystemColors) + Send + Sync + 'static) {
        let Ok(settings) = UISettings::new() else { return };
        let handler = TypedEventHandler::new(move |_, _| {
            on_change(SystemColors { accent: accent(), prefers_dark: None });
            Ok(())
        });
        match settings.ColorValuesChanged(&handler) {
            // The handler lives as long as the settings object: for good.
            Ok(_) => std::mem::forget(settings),
            Err(e) => log::info!("no accent color changes: {e}"),
        }
    }
}

#[cfg(target_os = "linux")]
mod portal {
    use colophon_theme::Color;
    use zbus::blocking::{Connection, Proxy};
    use zbus::zvariant::{OwnedValue, Value};

    use super::SystemColors;

    const NAMESPACE: &str = "org.freedesktop.appearance";

    fn proxy(connection: &Connection) -> zbus::Result<Proxy<'_>> {
        Proxy::new(
            connection,
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings",
        )
    }

    /// A setting, through `ReadOne` or the older `Read`.
    fn setting(proxy: &Proxy<'_>, key: &str) -> Option<OwnedValue> {
        let value: OwnedValue = proxy
            .call("ReadOne", &(NAMESPACE, key))
            .or_else(|_| proxy.call("Read", &(NAMESPACE, key)))
            .ok()?;
        unwrap_variant(value)
    }

    /// `Read` answers a variant inside a variant.
    fn unwrap_variant(value: OwnedValue) -> Option<OwnedValue> {
        match &*value {
            Value::Value(inner) => OwnedValue::try_from(inner.as_ref().try_clone().ok()?).ok(),
            _ => Some(value),
        }
    }

    fn accent(value: OwnedValue) -> Option<Color> {
        let (r, g, b): (f64, f64, f64) = value.try_into().ok()?;
        // Out of range means "no accent color".
        let channel = |v: f64| (0.0..=1.0).contains(&v).then(|| (v * 255.0).round() as u8);
        Some(Color::rgb(channel(r)?, channel(g)?, channel(b)?))
    }

    fn prefers_dark(value: OwnedValue) -> Option<bool> {
        match u32::try_from(value).ok()? {
            1 => Some(true),
            2 => Some(false),
            _ => None,
        }
    }

    pub fn read() -> Option<SystemColors> {
        let connection = Connection::session().ok()?;
        let proxy = proxy(&connection).ok()?;
        Some(SystemColors {
            accent: setting(&proxy, "accent-color").and_then(accent),
            prefers_dark: setting(&proxy, "color-scheme").and_then(prefers_dark),
        })
    }

    pub fn watch(on_change: &dyn Fn(SystemColors)) -> zbus::Result<()> {
        let connection = Connection::session()?;
        let proxy = proxy(&connection)?;
        let mut current = SystemColors {
            accent: setting(&proxy, "accent-color").and_then(accent),
            prefers_dark: setting(&proxy, "color-scheme").and_then(prefers_dark),
        };
        for signal in proxy.receive_signal("SettingChanged")? {
            let Ok((namespace, key, value)) = signal.body().deserialize::<(String, String, OwnedValue)>()
            else {
                continue;
            };
            if namespace != NAMESPACE {
                continue;
            }
            let Some(value) = unwrap_variant(value) else { continue };
            match key.as_str() {
                "accent-color" => current.accent = accent(value),
                "color-scheme" => current.prefers_dark = prefers_dark(value),
                _ => continue,
            }
            on_change(current);
        }
        Ok(())
    }
}

#[cfg(target_os = "android")]
pub mod android {
    use android_activity::AndroidApp;
    use colophon_theme::Color;
    use jni::objects::{JObject, JValue};
    use jni::{jni_sig, jni_str};

    /// The wallpaper palette's main accent (`system_accent1_500`), on
    /// Android 12 and later.
    #[allow(unsafe_code)] // JNI, with the references android-activity holds.
    pub fn accent(app: &AndroidApp) -> Option<Color> {
        if crate::device::android::api_level() < 31 {
            return None;
        }
        // SAFETY: android-activity made this pointer from the process's Java
        // VM, which lives as long as the process.
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
        let activity = app.activity_as_ptr() as jni::sys::jobject;
        let argb = vm.attach_current_thread(|env| -> jni::errors::Result<i32> {
            // SAFETY: a global reference that android-activity owns and keeps
            // valid while `app` lives; a `Cast` never deletes it.
            let activity = unsafe { env.as_cast_raw::<JObject>(&activity)? };
            let resources = env
                .call_method(&activity, jni_str!("getResources"), jni_sig!(() -> android.content.res.Resources), &[])?
                .l()?;
            let name = env.new_string("system_accent1_500")?;
            let kind = env.new_string("color")?;
            let package = env.new_string("android")?;
            let id = env
                .call_method(
                    &resources,
                    jni_str!("getIdentifier"),
                    jni_sig!((name: java.lang.String, kind: java.lang.String, package: java.lang.String) -> int),
                    &[JValue::Object(&name), JValue::Object(&kind), JValue::Object(&package)],
                )?
                .i()?;
            if id == 0 {
                return Ok(0);
            }
            let theme = env
                .call_method(&activity, jni_str!("getTheme"), jni_sig!(() -> android.content.res.Resources::Theme), &[])?
                .l()?;
            env.call_method(
                &resources,
                jni_str!("getColor"),
                jni_sig!((id: int, theme: android.content.res.Resources::Theme) -> int),
                &[JValue::Int(id), JValue::Object(&theme)],
            )?
            .i()
        });
        match argb {
            Ok(0) => None,
            Ok(argb) => {
                let [_, r, g, b] = (argb as u32).to_be_bytes();
                Some(Color::rgb(r, g, b))
            }
            Err(e) => {
                log::error!("system_accent1_500: {e}");
                None
            }
        }
    }
}
