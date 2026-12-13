//! The assistant's keys, in the system's own safe: the Credential Manager
//! on Windows, the Secret Service (GNOME Keyring, KWallet) on Linux. They
//! are never written to Colophon's files. Where there is no safe (Android
//! until experiment E, a Linux desktop without one), a key lives only
//! while the app runs.

use std::cell::RefCell;
use std::collections::HashMap;

thread_local! {
    /// Keys that could not go to a safe: for this session only.
    static SESSION: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

#[cfg(any(windows, target_os = "linux"))]
const SERVICE: &str = "Colophon";

#[cfg(any(windows, target_os = "linux"))]
fn store_ready() -> bool {
    use std::sync::OnceLock;
    static READY: OnceLock<bool> = OnceLock::new();
    *READY.get_or_init(|| {
        #[cfg(windows)]
        let store = windows_native_keyring_store::Store::new();
        #[cfg(target_os = "linux")]
        let store = zbus_secret_service_keyring_store::Store::new();
        match store {
            Ok(store) => {
                keyring_core::set_default_store(store);
                true
            }
            Err(e) => {
                log::warn!("no safe for keys: {e}");
                false
            }
        }
    })
}

#[cfg(not(any(windows, target_os = "linux")))]
fn store_ready() -> bool {
    false
}

/// Where keys are kept, to tell the reader.
pub fn where_kept(spanish: bool) -> &'static str {
    match (cfg!(windows), store_ready(), spanish) {
        (true, true, true) => "Se guarda en el Administrador de credenciales de Windows.",
        (true, true, false) => "It is kept in Windows Credential Manager.",
        (false, true, true) => "Se guarda en el llavero del sistema.",
        (false, true, false) => "It is kept in your system's keyring.",
        (_, false, true) => "Este sistema no tiene un llavero seguro: la clave se olvida al cerrar Colophon.",
        (_, false, false) => "This system has no secure keyring: the key is forgotten when Colophon closes.",
    }
}

/// Keeps `key` for `name` (a provider). An empty key forgets it.
pub fn save(name: &str, key: &str) {
    if key.is_empty() {
        forget(name);
        return;
    }
    #[cfg(any(windows, target_os = "linux"))]
    if store_ready() {
        match keyring_core::Entry::new(SERVICE, name).and_then(|e| e.set_password(key)) {
            Ok(()) => return,
            Err(e) => log::warn!("could not keep the key in the safe: {e}"),
        }
    }
    SESSION.with(|s| s.borrow_mut().insert(name.to_string(), key.to_string()));
}

/// The key kept for `name`, if there is one.
pub fn load(name: &str) -> Option<String> {
    if let Some(key) = SESSION.with(|s| s.borrow().get(name).cloned()) {
        return Some(key);
    }
    #[cfg(any(windows, target_os = "linux"))]
    if store_ready() {
        match keyring_core::Entry::new(SERVICE, name).and_then(|e| e.get_password()) {
            Ok(key) => return Some(key),
            Err(keyring_core::Error::NoEntry) => {}
            Err(e) => log::warn!("could not read the key: {e}"),
        }
    }
    None
}

pub fn forget(name: &str) {
    SESSION.with(|s| s.borrow_mut().remove(name));
    #[cfg(any(windows, target_os = "linux"))]
    if store_ready() {
        match keyring_core::Entry::new(SERVICE, name).and_then(|e| e.delete_credential()) {
            Ok(()) | Err(keyring_core::Error::NoEntry) => {}
            Err(e) => log::warn!("could not forget the key: {e}"),
        }
    }
}
