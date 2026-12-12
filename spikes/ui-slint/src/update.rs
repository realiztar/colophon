//! Updates of the app installed with Setup.exe (Velopack), from its
//! releases on GitHub. Only when asked, from Settings: nothing is checked
//! in the background.

use slint::ComponentHandle;
use velopack::sources::GithubSource;
use velopack::{UpdateCheck, UpdateManager};

use crate::{App, with_state};

/// Where the releases are: Setup.exe and the update packages beside it.
const RELEASES: &str = "https://github.com/realiztar/colophon";

fn manager() -> Result<UpdateManager, velopack::Error> {
    // The test builds are published as pre-releases.
    UpdateManager::new(GithubSource::new(RELEASES, None, true), None, None)
}

fn spanish() -> bool {
    with_state(|s| s.lang.is_spanish()).unwrap_or(true)
}

fn say(spanish: bool, es: String, en: String) -> slint::SharedString {
    if spanish { es } else { en }.into()
}

/// Shows the version and wires the Settings button.
pub fn connect(app: &App) {
    app.set_updates_shown(true);
    app.set_update_status(status_at_start(spanish()));
    let weak = app.as_weak();
    app.on_check_updates(move || {
        let Some(app) = weak.upgrade() else { return };
        let spanish = spanish();
        app.set_updating(true);
        app.set_update_status(say(spanish, "Buscando…".into(), "Checking…".into()));
        let weak = weak.clone();
        std::thread::spawn(move || {
            let tell = |status: slint::SharedString, busy: bool| {
                let _ = weak.upgrade_in_event_loop(move |app| {
                    app.set_update_status(status);
                    app.set_updating(busy);
                });
            };
            match check_and_install(spanish, &tell) {
                Ok(status) => tell(status, false),
                Err(e) => {
                    log::warn!("update: {e}");
                    tell(
                        say(spanish, format!("No se pudo actualizar: {e}"), format!("Could not update: {e}")),
                        false,
                    );
                }
            }
        });
    });
}

fn status_at_start(spanish: bool) -> slint::SharedString {
    match manager() {
        Ok(m) => {
            let v = m.get_current_version_as_string();
            say(spanish, format!("Versión {v}"), format!("Version {v}"))
        }
        // Run from the zip, not installed: nothing to update in place.
        Err(_) => say(
            spanish,
            "Las actualizaciones funcionan en la versión instalada con Setup.exe.".into(),
            "Updates work in the version installed with Setup.exe.".into(),
        ),
    }
}

/// Downloads and installs a newer release, then restarts the app; or says
/// there is none.
fn check_and_install(
    spanish: bool,
    tell: &impl Fn(slint::SharedString, bool),
) -> Result<slint::SharedString, velopack::Error> {
    let manager = manager()?;
    let current = manager.get_current_version_as_string();
    let info = match manager.check_for_updates()? {
        UpdateCheck::UpdateAvailable(info) => info,
        UpdateCheck::NoUpdateAvailable | UpdateCheck::RemoteIsEmpty => {
            return Ok(say(
                spanish,
                format!("Tenés la última versión ({current})."),
                format!("You have the latest version ({current})."),
            ));
        }
    };
    let next = info.TargetFullRelease.Version.clone();
    log::info!("update: {current} → {next}");
    tell(
        say(spanish, format!("Descargando la versión {next}…"), format!("Downloading version {next}…")),
        true,
    );
    manager.download_updates(&info, None)?;
    tell(say(spanish, "Instalando y reiniciando…".into(), "Installing and restarting…".into()), true);
    manager.apply_updates_and_restart(&*info)?;
    Ok("".into())
}
