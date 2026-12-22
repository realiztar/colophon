//! Updates of the app installed with Colophon-Setup.exe (Inno Setup), from
//! its releases on GitHub. Only when asked, from Settings: nothing is
//! checked in the background.
//!
//! A newer release is installed by downloading its Setup.exe and running it
//! with /VERYSILENT: it closes this app, installs into the same folder, and
//! opens the app again.

use std::io::Read;
use std::path::{Path, PathBuf};

use slint::ComponentHandle;

use crate::{App, with_state};

/// The releases, newest first (the 0.1 test builds are pre-releases).
const RELEASES: &str = "https://api.github.com/repos/realiztar/colophon/releases?per_page=10";
const SETUP: &str = "Colophon-Setup.exe";

/// The version CI built, like 0.2.42; a local build has none.
fn current() -> Option<&'static str> {
    option_env!("COLOPHON_VERSION")
}

/// Installed by Setup.exe: its uninstaller sits beside the app.
fn installed_in() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    dir.join("unins000.exe").is_file().then_some(dir)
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
                Ok(Some(status)) => tell(status, false),
                Ok(None) => {
                    // The new Setup.exe is running and will close this app.
                    let _ = slint::invoke_from_event_loop(|| {
                        let _ = slint::quit_event_loop();
                    });
                }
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
    match (current(), installed_in()) {
        (Some(v), Some(_)) => say(spanish, format!("Versión {v}"), format!("Version {v}")),
        (Some(v), None) => say(
            spanish,
            format!(
                "Versión {v}. Las actualizaciones funcionan en la versión instalada con Colophon-Setup.exe."
            ),
            format!("Version {v}. Updates work in the version installed with Colophon-Setup.exe."),
        ),
        (None, _) => say(
            spanish,
            "Versión de desarrollo: no se actualiza.".into(),
            "Development build: it does not update.".into(),
        ),
    }
}

/// A release's tag, `v0.1.42`, as numbers to compare.
fn parse(version: &str) -> Vec<u64> {
    version.trim_start_matches('v').split('.').map(|part| part.parse().unwrap_or(0)).collect()
}

struct Release {
    version: String,
    setup_url: String,
}

/// The newest stable release that has a Setup.exe.
fn newest() -> Result<Option<Release>, String> {
    let body: serde_json::Value = ureq::get(RELEASES)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", "Colophon")
        .call()
        .map_err(|e| e.to_string())?
        .body_mut()
        .read_json()
        .map_err(|e| e.to_string())?;
    let mut best: Option<Release> = None;
    for release in body.as_array().into_iter().flatten() {
        if release["prerelease"].as_bool() != Some(false) || release["draft"].as_bool() != Some(false) {
            continue;
        }
        let Some(tag) = release["tag_name"].as_str() else { continue };
        let setup = release["assets"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|asset| asset["name"].as_str() == Some(SETUP))
            .and_then(|asset| asset["browser_download_url"].as_str());
        let Some(url) = setup else { continue };
        if best.as_ref().is_none_or(|b| parse(tag) > parse(&b.version)) {
            best = Some(Release {
                version: tag.trim_start_matches('v').to_string(),
                setup_url: url.to_string(),
            });
        }
    }
    Ok(best)
}

/// Installs a newer release (returns `None`: the app is about to close), or
/// says why not.
fn check_and_install(
    spanish: bool,
    tell: &impl Fn(slint::SharedString, bool),
) -> Result<Option<slint::SharedString>, String> {
    let Some(current) = current() else {
        return Ok(Some(status_at_start(spanish)));
    };
    let Some(dir) = installed_in() else {
        return Ok(Some(status_at_start(spanish)));
    };
    let Some(release) = newest()? else {
        return Ok(Some(say(spanish, "No hay versiones publicadas.".into(), "No releases yet.".into())));
    };
    if parse(&release.version) <= parse(current) {
        return Ok(Some(say(
            spanish,
            format!("Tenés la última versión ({current})."),
            format!("You have the latest version ({current})."),
        )));
    }
    let next = release.version;
    log::info!("update: {current} → {next}");
    tell(
        say(spanish, format!("Descargando la versión {next}…"), format!("Downloading version {next}…")),
        true,
    );
    let setup = std::env::temp_dir().join(format!("Colophon-Setup-{next}.exe"));
    download(&release.setup_url, &setup)?;
    tell(say(spanish, "Instalando…".into(), "Installing…".into()), true);
    run_setup(&setup, &dir)?;
    Ok(None)
}

fn download(url: &str, to: &Path) -> Result<(), String> {
    let mut response = ureq::get(url).header("User-Agent", "Colophon").call().map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    response
        .body_mut()
        .with_config()
        .limit(512 * 1024 * 1024)
        .reader()
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    std::fs::write(to, bytes).map_err(|e| e.to_string())
}

/// Runs the new Setup.exe without its wizard, for the same scope as now:
/// all users when the app is under Program Files (Windows then asks for
/// administrator rights), else the current user.
fn run_setup(setup: &Path, dir: &Path) -> Result<(), String> {
    let all_users = std::env::var_os("ProgramFiles").is_some_and(|pf| dir.starts_with(pf));
    std::process::Command::new(setup)
        .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
        .arg(if all_users { "/ALLUSERS" } else { "/CURRENTUSER" })
        .spawn()
        .map(drop)
        .map_err(|e| e.to_string())
}
