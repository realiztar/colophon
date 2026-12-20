//! The app's side: a blocking client, to call from a thread that is not
//! the interface's.

use std::fmt;
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::*;

/// What went wrong with a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The server could not be reached.
    Offline(String),
    /// The session ended (signed out elsewhere, or the account is gone).
    SignedOut,
    /// The server said no, with its reason.
    Refused { status: u16, code: String, message: String },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Offline(e) => write!(f, "offline: {e}"),
            Error::SignedOut => write!(f, "signed out"),
            Error::Refused { status, code, message } => write!(f, "{status} {code}: {message}"),
        }
    }
}

impl std::error::Error for Error {}

impl Error {
    /// The server's word for it, to pick the reader's message by.
    pub fn code(&self) -> &str {
        match self {
            Error::Offline(_) => "offline",
            Error::SignedOut => "signed_out",
            Error::Refused { code, .. } => code,
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// A new account: the reader, and the backup codes to show them once.
#[derive(Debug, Clone, PartialEq)]
pub struct NewAccount {
    pub me: Me,
    pub backup_codes: Vec<String>,
}

fn short_password(password: &str) -> Result<()> {
    if password.chars().count() < MIN_PASSWORD {
        return Err(Error::Refused {
            status: 400,
            code: "short_password".into(),
            message: "The password needs at least 8 characters.".into(),
        });
    }
    Ok(())
}

/// A server, and the session on it once signed in.
#[derive(Debug, Clone)]
pub struct Client {
    base: String,
    token: Option<String>,
    agent: ureq::Agent,
}

impl Client {
    /// `base` is the server's address, "https://…" (or "http://" on this
    /// computer, for trying it).
    pub fn new(base: &str, token: Option<String>) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(Duration::from_secs(30)))
            .http_status_as_error(false)
            .user_agent(concat!("Colophon/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        Self { base: base.trim_end_matches('/').to_string(), token, agent }
    }

    /// Whether an address can be used: https, or http to this computer.
    pub fn address_ok(base: &str) -> bool {
        let base = base.trim();
        base.starts_with("https://")
            || base.starts_with("http://127.0.0.1")
            || base.starts_with("http://localhost")
            || base.starts_with("http://[::1]")
    }

    pub fn token(&self) -> Option<&str> {
        self.token.as_deref()
    }

    fn url(&self, path: &str) -> String {
        format!("{}/{VERSION}{path}", self.base)
    }

    fn send<T: DeserializeOwned>(
        &self,
        method: &str,
        path: &str,
        body: Option<Vec<u8>>,
        kind: &str,
    ) -> Result<T> {
        let url = self.url(path);
        let mut request = ureq::http::Request::builder().method(method).uri(&url);
        if let Some(token) = &self.token {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        let response = match body {
            Some(body) => {
                let request = request
                    .header("Content-Type", kind)
                    .body(body)
                    .map_err(|e| Error::Offline(e.to_string()))?;
                self.agent.run(request)
            }
            None => {
                let request = request.body(()).map_err(|e| Error::Offline(e.to_string()))?;
                self.agent.run(request)
            }
        };
        let mut response = response.map_err(|e| Error::Offline(e.to_string()))?;
        let status = response.status().as_u16();
        let text = response
            .body_mut()
            .with_config()
            .limit(16 * 1024 * 1024)
            .read_to_string()
            .map_err(|e| Error::Offline(e.to_string()))?;
        if status == 401 {
            return Err(Error::SignedOut);
        }
        if !(200..300).contains(&status) {
            let problem: Problem = serde_json::from_str(&text)
                .unwrap_or(Problem { code: "error".into(), message: format!("HTTP {status}") });
            return Err(Error::Refused { status, code: problem.code, message: problem.message });
        }
        let text = if text.is_empty() { "null" } else { &text };
        serde_json::from_str(text).map_err(|e| Error::Refused {
            status,
            code: "bad_answer".into(),
            message: e.to_string(),
        })
    }

    fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        self.send("GET", path, None, "")
    }

    fn json<T: DeserializeOwned>(&self, method: &str, path: &str, body: &impl Serialize) -> Result<T> {
        let body = serde_json::to_vec(body).map_err(|e| Error::Offline(e.to_string()))?;
        self.send(method, path, Some(body), "application/json")
    }

    fn call(&self, method: &str, path: &str) -> Result<()> {
        self.send::<Option<()>>(method, path, None, "").map(|_| ())
    }

    // Accounts. The password is stretched here, on the device, and only
    // the key goes to the server. Stretching takes a moment of the
    // processor and 64 MiB: another reason to call from a background
    // thread.

    /// Makes an account. The server never sees the password, so its
    /// length is checked here.
    /// A new account, and its backup codes, to show the reader once.
    pub fn sign_up(&mut self, username: &str, display_name: &str, password: &str) -> Result<NewAccount> {
        short_password(password)?;
        let username = username.trim().to_lowercase();
        let form =
            SignUp { key: stretch(&username, password), username, display_name: display_name.to_string() };
        let session: Session = self.json("POST", "/signup", &form)?;
        self.token = Some(session.token);
        Ok(NewAccount { me: session.me, backup_codes: session.backup_codes })
    }

    /// Signs in. With the authenticator on, this fails with `code_needed`
    /// once the password is right: ask for the code and call
    /// [`Client::log_in_with_code`].
    pub fn log_in(&mut self, username: &str, password: &str) -> Result<Me> {
        self.log_in_with(username, password, None)
    }

    /// Signs in with the authenticator's code, or a backup code.
    pub fn log_in_with_code(&mut self, username: &str, password: &str, code: &str) -> Result<Me> {
        self.log_in_with(username, password, Some(code))
    }

    fn log_in_with(&mut self, username: &str, password: &str, code: Option<&str>) -> Result<Me> {
        let username = username.trim().to_lowercase();
        let form = LogIn { key: stretch(&username, password), username, code: code.map(str::to_string) };
        let session: Session = self.json("POST", "/login", &form)?;
        self.token = Some(session.token);
        Ok(session.me)
    }

    /// A new password, with the authenticator's code or a backup code;
    /// signs in, and every other session of the account ends.
    pub fn recover(&mut self, username: &str, code: &str, new_password: &str) -> Result<Me> {
        short_password(new_password)?;
        let username = username.trim().to_lowercase();
        let form = Recover { key: stretch(&username, new_password), username, code: code.to_string() };
        let session: Session = self.json("POST", "/recover", &form)?;
        self.token = Some(session.token);
        Ok(session.me)
    }

    /// Starts adding an authenticator: show the secret, then confirm a code
    /// from it with [`Client::confirm_authenticator`].
    pub fn start_authenticator(&self) -> Result<AuthenticatorSetup> {
        self.send("POST", "/me/authenticator", Some(b"{}".to_vec()), "application/json")
    }

    pub fn confirm_authenticator(&self, code: &str) -> Result<Me> {
        self.json("POST", "/me/authenticator/confirm", &Code { code: code.to_string() })
    }

    pub fn remove_authenticator(&self, password: &str) -> Result<Me> {
        let me = self.me()?;
        self.json("DELETE", "/me/authenticator", &Password { key: stretch(&me.username, password) })
    }

    /// New backup codes, in place of the old ones.
    pub fn new_backup_codes(&self, password: &str) -> Result<Vec<String>> {
        let me = self.me()?;
        let codes: BackupCodes =
            self.json("POST", "/me/backup-codes", &Password { key: stretch(&me.username, password) })?;
        Ok(codes.codes)
    }

    pub fn log_out(&mut self) -> Result<()> {
        let result = self.call("POST", "/logout");
        self.token = None;
        result
    }

    pub fn me(&self) -> Result<Me> {
        self.get("/me")
    }

    pub fn change_me(&self, change: &MeChange) -> Result<Me> {
        self.json("PATCH", "/me", change)
    }

    /// A square JPEG, at most [`MAX_AVATAR`] bytes.
    pub fn set_avatar(&self, jpeg: Vec<u8>) -> Result<()> {
        self.send::<Option<()>>("PUT", "/me/avatar", Some(jpeg), "image/jpeg").map(|_| ())
    }

    pub fn avatar(&self, username: &str) -> Result<Vec<u8>> {
        let url = self.url(&format!("/users/{username}/avatar"));
        let mut request = self.agent.get(&url);
        if let Some(token) = &self.token {
            request = request.header("Authorization", &format!("Bearer {token}"));
        }
        let mut response = request.call().map_err(|e| Error::Offline(e.to_string()))?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(Error::Refused { status, code: "not_found".into(), message: String::new() });
        }
        response
            .body_mut()
            .with_config()
            .limit(MAX_AVATAR as u64 * 2)
            .read_to_vec()
            .map_err(|e| Error::Offline(e.to_string()))
    }

    pub fn delete_account(&mut self, password: &str) -> Result<()> {
        // The key is made with the username, so ask for it first.
        let me = self.me()?;
        let _: Option<()> = self.json("DELETE", "/me", &Password { key: stretch(&me.username, password) })?;
        self.token = None;
        Ok(())
    }

    pub fn export(&self) -> Result<String> {
        let export: serde_json::Value = self.get("/me/export")?;
        serde_json::to_string_pretty(&export).map_err(|e| Error::Offline(e.to_string()))
    }

    // Sync and statistics.

    pub fn sync(&self, changes: &Sync) -> Result<Sync> {
        self.json("POST", "/sync", changes)
    }

    pub fn stats(&self, today: &str) -> Result<Stats> {
        self.get(&format!("/stats?today={today}"))
    }

    // The profile.

    pub fn set_favorites(&self, favorites: &[Favorite]) -> Result<()> {
        self.json::<Option<()>>("PUT", "/favorites", &favorites).map(|_| ())
    }

    pub fn rate(&self, rating: &Rating) -> Result<()> {
        self.json::<Option<()>>("PUT", "/ratings", rating).map(|_| ())
    }

    pub fn unrate(&self, book: &str) -> Result<()> {
        self.call("DELETE", &format!("/ratings?book={}", encode(book)))
    }

    pub fn profile(&self, username: &str) -> Result<Profile> {
        self.get(&format!("/users/{username}"))
    }

    pub fn find_people(&self, query: &str) -> Result<Vec<Person>> {
        self.get(&format!("/users?q={}", encode(query)))
    }

    // Friends.

    pub fn friends(&self) -> Result<Friends> {
        self.get("/friends")
    }

    /// Asks to be friends, or accepts when they asked first.
    pub fn befriend(&self, username: &str) -> Result<Relation> {
        self.send("POST", &format!("/friends/{username}"), None, "")
    }

    /// Ends a friendship, or declines or withdraws a request.
    pub fn unfriend(&self, username: &str) -> Result<()> {
        self.call("DELETE", &format!("/friends/{username}"))
    }

    pub fn block(&self, username: &str) -> Result<()> {
        self.call("POST", &format!("/blocks/{username}"))
    }

    pub fn unblock(&self, username: &str) -> Result<()> {
        self.call("DELETE", &format!("/blocks/{username}"))
    }

    pub fn report(&self, report: &Report) -> Result<()> {
        self.json::<Option<()>>("POST", "/reports", report).map(|_| ())
    }

    pub fn feed(&self) -> Result<Vec<Event>> {
        self.get("/feed")
    }

    pub fn recommend(&self, recommend: &Recommend) -> Result<()> {
        self.json::<Option<()>>("POST", "/recommend", recommend).map(|_| ())
    }

    pub fn compare(&self, username: &str) -> Result<Vec<Shared>> {
        self.get(&format!("/compare/{username}"))
    }

    // Reading together.

    pub fn groups(&self) -> Result<Vec<Group>> {
        self.get("/groups")
    }

    pub fn new_group(&self, group: &NewGroup) -> Result<Group> {
        self.json("POST", "/groups", group)
    }

    pub fn group(&self, id: i64) -> Result<Group> {
        self.get(&format!("/groups/{id}"))
    }

    pub fn join_group(&self, id: i64) -> Result<Group> {
        self.send("POST", &format!("/groups/{id}/join"), None, "")
    }

    pub fn leave_group(&self, id: i64) -> Result<()> {
        self.call("POST", &format!("/groups/{id}/leave"))
    }

    pub fn group_progress(&self, id: i64, progress: f32) -> Result<Group> {
        self.json("PUT", &format!("/groups/{id}/progress"), &GroupProgress { progress })
    }

    pub fn group_target(&self, id: i64, target: &GroupTarget) -> Result<Group> {
        self.json("PUT", &format!("/groups/{id}/target"), target)
    }

    pub fn signals(&self) -> Result<Signals> {
        self.get("/signals")
    }
}

/// The key the server knows a password by: Argon2id of the password,
/// salted with the username (see [`STRETCH_SALT`]), as 64 hex digits.
/// The same on every device, so any of them can sign in.
pub fn stretch(username: &str, password: &str) -> String {
    use argon2::{Algorithm, Argon2, Params, Version};
    let salt = format!("{STRETCH_SALT}{}", username.trim().to_lowercase());
    let mut key = [0u8; 32];
    // Fixed numbers, known to be valid: neither call can fail.
    let params = Params::new(STRETCH_MEMORY_KIB, STRETCH_PASSES, STRETCH_LANES, Some(key.len()))
        .expect("valid Argon2 parameters");
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt.as_bytes(), &mut key)
        .expect("Argon2 with a valid salt and output length");
    key.iter().map(|b| format!("{b:02x}")).collect()
}

/// Percent-encodes `s` for a query string.
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_stretches_the_same_for_the_same_reader_only() {
        let key = stretch("Ana ", "a long password");
        assert!(valid_key(&key));
        assert_eq!(key, stretch("ana", "a long password"));
        assert_ne!(key, stretch("bea", "a long password"));
        assert_ne!(key, stretch("ana", "a long passwore"));
    }
}
