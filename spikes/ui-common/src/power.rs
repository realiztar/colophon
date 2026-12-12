//! Whether the computer is saving battery (experiment D: the 3D books lie
//! flat then): Windows's energy saver (battery saver before Windows 11
//! 24H2), and on Linux the "power saver" power profile, which the XDG
//! desktop portal reports.

/// Calls `on_change` with whether the computer saves battery: once with
/// what it does now, then on each change, from any thread. Nothing where
/// the system cannot tell.
#[cfg(not(target_os = "android"))]
pub fn watch(on_change: impl Fn(bool) + Send + Sync + 'static) {
    #[cfg(windows)]
    windows::watch(on_change);
    #[cfg(target_os = "linux")]
    std::thread::Builder::new()
        .name("power".into())
        .spawn(move || {
            if let Err(e) = portal::watch(&on_change) {
                log::info!("no XDG portal for the power profile: {e}");
            }
        })
        .map(drop)
        .unwrap_or_else(|e| log::error!("no thread for the power profile: {e}"));
    #[cfg(not(any(windows, target_os = "linux")))]
    drop(on_change);
}

#[cfg(windows)]
mod windows {
    use std::sync::Arc;

    use windows::Foundation::EventHandler;
    use windows::System::Power::{EnergySaverStatus, PowerManager};
    use windows::core::IInspectable;

    fn saving() -> Option<bool> {
        PowerManager::EnergySaverStatus().ok().map(|status| status == EnergySaverStatus::On)
    }

    pub fn watch(on_change: impl Fn(bool) + Send + Sync + 'static) {
        let on_change = Arc::new(on_change);
        if let Some(now) = saving() {
            on_change(now);
        }
        let changed = on_change.clone();
        let handler = EventHandler::<IInspectable>::new(move |_, _| {
            if let Some(now) = saving() {
                changed(now);
            }
            Ok(())
        });
        // The system keeps the handler for the life of the process.
        if let Err(e) = PowerManager::EnergySaverStatusChanged(&handler) {
            log::info!("no energy saver changes: {e}");
        }
    }
}

#[cfg(target_os = "linux")]
mod portal {
    use zbus::blocking::{Connection, Proxy};

    const PROPERTY: &str = "power-saver-enabled";

    pub fn watch(on_change: &dyn Fn(bool)) -> zbus::Result<()> {
        let connection = Connection::session()?;
        let proxy = Proxy::new(
            &connection,
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.PowerProfileMonitor",
        )?;
        on_change(proxy.get_property::<bool>(PROPERTY)?);
        for change in proxy.receive_property_changed::<bool>(PROPERTY) {
            if let Ok(saving) = change.get() {
                on_change(saving);
            }
        }
        Ok(())
    }
}
