//! Colophon Connect's rules, written once for every host. The axum server
//! (`server/`) runs them over SQLite; the Cloudflare Worker
//! (`connect-worker/`) over D1. Each host turns its own requests into a
//! [`Request`], calls [`handle`] with its database ([`db::Db`]) and its
//! clock and random numbers ([`Host`]), and sends back the [`Reply`].
//!
//! Nothing here reads the clock, makes random numbers or starts threads,
//! so it builds for `wasm32-unknown-unknown` as it is.

use colophon_connect_api::*;
use serde::Serialize;
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};

pub mod db;
pub mod store;

use db::{Db, DbError};
use store::{Store, User};

/// The tables, as SQL. The axum server runs it at every start; it is also
/// the Worker's first D1 migration, word for word.
pub const SCHEMA: &str = include_str!("schema.sql");

/// The largest request body: a picture and some room.
pub const MAX_BODY: usize = MAX_AVATAR + 64 * 1024;

/// What the host gives the rules.
pub trait Host {
    /// Seconds since 1970, UTC.
    fn now(&self) -> i64;
    /// Fills `bytes` from a secure random source.
    fn random(&self, bytes: &mut [u8]);
    /// The server's own secret, kept outside the database: authenticator
    /// secrets are sealed with it, so a copy of the database alone does not
    /// give their codes. `None`: the authenticator cannot be turned on.
    fn sealing_key(&self) -> Option<&[u8]>;
}

/// Something the server says no to, as the app reads it.
#[derive(Debug, Clone)]
pub struct Fail {
    pub status: u16,
    pub problem: Problem,
}

impl Fail {
    pub fn new(status: u16, code: &str, message: &str) -> Self {
        Self { status, problem: Problem { code: code.into(), message: message.into() } }
    }
}

impl From<DbError> for Fail {
    fn from(e: DbError) -> Self {
        log::error!("database: {e}");
        Fail::new(500, "server", "Something went wrong on the server.")
    }
}

/// A request, as the host received it.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    pub method: &'a str,
    /// The path, still percent-encoded: "/v1/users/ana".
    pub path: &'a str,
    /// What follows "?", if anything.
    pub query: &'a str,
    /// The `Authorization` header.
    pub authorization: Option<&'a str>,
    /// The `Content-Type` header.
    pub content_type: Option<&'a str>,
    pub body: &'a [u8],
}

/// The answer to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub content_type: &'static str,
    /// A `Cache-Control` header, when there is one.
    pub cache: Option<&'static str>,
    pub body: Vec<u8>,
}

impl Reply {
    fn json(value: &impl Serialize) -> Self {
        match serde_json::to_vec(value) {
            Ok(body) => Reply { status: 200, content_type: "application/json", cache: None, body },
            Err(_) => Reply::fail(Fail::new(500, "server", "Something went wrong on the server.")),
        }
    }

    fn fail(fail: Fail) -> Self {
        Reply {
            status: fail.status,
            content_type: "application/json",
            cache: None,
            body: serde_json::to_vec(&fail.problem).unwrap_or_default(),
        }
    }

    fn empty(status: u16) -> Self {
        Reply { status, content_type: "text/plain; charset=utf-8", cache: None, body: Vec::new() }
    }
}

/// SHA-256 of the parts, one after another.
pub(crate) fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part);
    }
    hasher.finalize().into()
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Answers one request.
pub async fn handle(db: &impl Db, host: &impl Host, request: &Request<'_>) -> Reply {
    if request.body.len() > MAX_BODY {
        return Reply::empty(413);
    }
    if request.path == "/" {
        return match request.method {
            "GET" | "HEAD" => Reply {
                status: 200,
                content_type: "text/plain; charset=utf-8",
                cache: None,
                body: b"Colophon Connect".to_vec(),
            },
            _ => Reply::empty(405),
        };
    }
    let Some(rest) = request.path.strip_prefix(&format!("/{VERSION}/")) else {
        return Reply::empty(404);
    };
    let segments: Vec<String> = rest.split('/').map(decode).collect();
    let segments: Vec<&str> = segments.iter().map(String::as_str).collect();
    let store = Store::new(db, host);
    match route(&store, request, &segments).await {
        Ok(reply) => reply,
        Err(fail) => Reply::fail(fail),
    }
}

type Answer = Result<Reply, Fail>;

fn ok<T: Serialize>(value: T) -> Answer {
    Ok(Reply::json(&value))
}

async fn route<D: Db, H: Host>(store: &Store<'_, D, H>, request: &Request<'_>, path: &[&str]) -> Answer {
    let method = request.method;
    // Which methods each path takes: another method there is a 405, an
    // unknown path a 404.
    let allowed: &[&str] = match path {
        ["signup"] | ["login"] | ["logout"] | ["recover"] | ["recommend"] | ["reports"] => &["POST"],
        ["me"] => &["GET", "PATCH", "DELETE"],
        ["me", "authenticator"] => &["POST", "DELETE"],
        ["me", "authenticator", "confirm"] | ["me", "backup-codes"] => &["POST"],
        ["me", "avatar"] | ["favorites"] => &["PUT"],
        ["me", "export"] | ["stats"] | ["users"] | ["users", _] | ["users", _, "avatar"] | ["friends"] => {
            &["GET"]
        }
        ["feed"] | ["compare", _] | ["signals"] => &["GET"],
        ["sync"] => &["POST"],
        ["ratings"] => &["PUT", "DELETE"],
        ["friends", _] | ["blocks", _] => &["POST", "DELETE"],
        ["groups"] => &["GET", "POST"],
        ["groups", _] => &["GET"],
        ["groups", _, "join"] | ["groups", _, "leave"] => &["POST"],
        ["groups", _, "progress"] | ["groups", _, "target"] => &["PUT"],
        _ => return Ok(Reply::empty(404)),
    };
    // HEAD answers as GET does, as axum's routes do.
    let method = if method == "HEAD" && allowed.contains(&"GET") { "GET" } else { method };
    if !allowed.contains(&method) {
        return Ok(Reply::empty(405));
    }

    // Without an account.
    match path {
        ["signup"] => return sign_up(store, json(request)?).await,
        ["login"] => return log_in(store, json(request)?).await,
        ["recover"] => return recover(store, json(request)?).await,
        ["logout"] => {
            if let Some(token) = bearer(request) {
                store.end_token(token).await?;
            }
            return ok(());
        }
        _ => {}
    }

    // Signed in.
    let token = bearer(request).ok_or_else(|| Fail::new(401, "signed_out", "Sign in first."))?;
    let user =
        store.user_of_token(token).await?.ok_or_else(|| Fail::new(401, "signed_out", "Sign in again."))?;
    match (method, path) {
        ("GET", ["me"]) => ok(store.me(user).await?),
        ("PATCH", ["me"]) => ok(store.change_me(user, &json(request)?).await?),
        ("DELETE", ["me"]) => delete_me(store, user, json(request)?).await,
        ("POST", ["me", "authenticator"]) => ok(store.start_authenticator(user).await?),
        ("POST", ["me", "authenticator", "confirm"]) => {
            let code: Code = json(request)?;
            ok(store.confirm_authenticator(user, &code.code).await?)
        }
        ("DELETE", ["me", "authenticator"]) => {
            confirm_password(store, user, json(request)?).await?;
            ok(store.remove_authenticator(user).await?)
        }
        ("POST", ["me", "backup-codes"]) => {
            confirm_password(store, user, json(request)?).await?;
            ok(BackupCodes { codes: store.new_backup_codes(user).await? })
        }
        ("PUT", ["me", "avatar"]) => {
            let body = request.body;
            if body.len() > MAX_AVATAR || !body.starts_with(&[0xff, 0xd8]) {
                return Err(Fail::new(400, "picture", "A JPEG picture of up to 256 KB."));
            }
            ok(store.set_avatar(user, body).await?)
        }
        ("GET", ["users", username, "avatar"]) => {
            let jpeg = store.avatar(user, username).await?;
            Ok(Reply {
                status: 200,
                content_type: "image/jpeg",
                cache: Some("private, max-age=600"),
                body: jpeg,
            })
        }
        ("GET", ["me", "export"]) => ok(store.export(user).await?),
        ("POST", ["sync"]) => ok(store.sync(user, &json(request)?).await?),
        ("GET", ["stats"]) => ok(store.stats(user, query_value(request, "today").as_deref()).await?),
        ("PUT", ["favorites"]) => ok(store.set_favorites(user, &json::<Vec<Favorite>>(request)?).await?),
        ("PUT", ["ratings"]) => ok(store.rate(user, &json(request)?).await?),
        ("DELETE", ["ratings"]) => ok(store.unrate(user, &required(request, "book")?).await?),
        ("GET", ["users"]) => ok(store.find_people(user, &required(request, "q")?).await?),
        ("GET", ["users", username]) => ok(store.profile(user, username).await?),
        ("GET", ["friends"]) => ok(store.friends(user).await?),
        ("POST", ["friends", username]) => ok(store.befriend(user, username).await?),
        ("DELETE", ["friends", username]) => ok(store.unfriend(user, username).await?),
        ("POST", ["blocks", username]) => ok(store.block(user, username).await?),
        ("DELETE", ["blocks", username]) => ok(store.unblock(user, username).await?),
        ("POST", ["reports"]) => ok(store.report(user, &json(request)?).await?),
        ("GET", ["feed"]) => ok(store.feed(user).await?),
        ("POST", ["recommend"]) => ok(store.recommend(user, &json(request)?).await?),
        ("GET", ["compare", username]) => ok(store.compare(user, username).await?),
        ("GET", ["groups"]) => ok(store.groups(user).await?),
        ("POST", ["groups"]) => ok(store.new_group(user, &json(request)?).await?),
        ("GET", ["groups", id]) => ok(store.group(user, number(id)?).await?),
        ("POST", ["groups", id, "join"]) => ok(store.join_group(user, number(id)?).await?),
        ("POST", ["groups", id, "leave"]) => ok(store.leave_group(user, number(id)?).await?),
        ("PUT", ["groups", id, "progress"]) => {
            let id = number(id)?;
            let p: GroupProgress = json(request)?;
            ok(store.group_progress(user, id, p.progress).await?)
        }
        ("PUT", ["groups", id, "target"]) => {
            let id = number(id)?;
            ok(store.group_target(user, id, &json(request)?).await?)
        }
        ("GET", ["signals"]) => ok(store.signals(user).await?),
        _ => Ok(Reply::empty(405)),
    }
}

async fn sign_up<D: Db, H: Host>(store: &Store<'_, D, H>, form: SignUp) -> Answer {
    let form = SignUp { username: form.username.trim().to_lowercase(), ..form };
    if !valid_username(&form.username) {
        return Err(Fail::new(400, "username", "3 to 24 letters, digits, dots or underscores."));
    }
    if !valid_key(&form.key) {
        return Err(Fail::new(400, "key", "The password must be stretched on the device; update Colophon."));
    }
    if form.display_name.trim().is_empty() {
        return Err(Fail::new(400, "empty_name", "The name can't be empty."));
    }
    let (user, backup_codes) = store.create_user(&form).await?;
    let token = store.new_token(user).await?;
    ok(Session { token, me: store.me(user).await?, backup_codes })
}

async fn log_in<D: Db, H: Host>(store: &Store<'_, D, H>, form: LogIn) -> Answer {
    let username = form.username.trim().to_lowercase();
    if !valid_key(&form.key) {
        return Err(Fail::new(400, "key", "The password must be stretched on the device; update Colophon."));
    }
    // No account has such a name: nothing to look up, and nothing to count.
    if !valid_username(&username) {
        return Err(Fail::new(403, "wrong_password", "That username and password don't match."));
    }
    let user = store.log_in(&username, &form.key, form.code.as_deref()).await?;
    session(store, user).await
}

async fn recover<D: Db, H: Host>(store: &Store<'_, D, H>, form: Recover) -> Answer {
    let username = form.username.trim().to_lowercase();
    if !valid_key(&form.key) {
        return Err(Fail::new(400, "key", "The password must be stretched on the device; update Colophon."));
    }
    if !valid_username(&username) {
        return Err(Fail::new(403, "wrong_code", "That username and code don't match."));
    }
    let user = store.recover(&username, &form.code, &form.key).await?;
    session(store, user).await
}

async fn session<D: Db, H: Host>(store: &Store<'_, D, H>, user: User) -> Answer {
    let token = store.new_token(user).await?;
    ok(Session { token, me: store.me(user).await?, backup_codes: Vec::new() })
}

/// The password again, before something that can't be undone.
async fn confirm_password<D: Db, H: Host>(
    store: &Store<'_, D, H>,
    user: User,
    form: Password,
) -> Result<(), Fail> {
    if !valid_key(&form.key) || !store.key_matches(user, &form.key).await? {
        return Err(Fail::new(403, "wrong_password", "That password isn't right."));
    }
    Ok(())
}

async fn delete_me<D: Db, H: Host>(store: &Store<'_, D, H>, user: User, form: Password) -> Answer {
    confirm_password(store, user, form).await?;
    ok(store.delete_user(user).await?)
}

fn bearer<'a>(request: &Request<'a>) -> Option<&'a str> {
    request.authorization?.strip_prefix("Bearer ").map(str::trim).filter(|t| !t.is_empty())
}

/// The body as JSON: refused as axum refuses it, 415 without the JSON
/// content type, 400 when it does not parse, 422 when it does not fit.
fn json<T: DeserializeOwned>(request: &Request<'_>) -> Result<T, Fail> {
    let kind = request.content_type.unwrap_or("");
    let essence = kind.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let is_json =
        essence == "application/json" || (essence.starts_with("application/") && essence.ends_with("+json"));
    if !is_json {
        return Err(Fail::new(
            415,
            "content_type",
            "Expected a request with Content-Type: application/json.",
        ));
    }
    serde_json::from_slice(request.body).map_err(|e| match e.classify() {
        serde_json::error::Category::Data => Fail::new(422, "bad_request", &e.to_string()),
        _ => Fail::new(400, "bad_request", &e.to_string()),
    })
}

fn number(segment: &str) -> Result<i64, Fail> {
    segment.parse().map_err(|_| Fail::new(400, "bad_request", "Not a number."))
}

/// A value from the query string, decoded.
fn query_value(request: &Request<'_>, name: &str) -> Option<String> {
    request.query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        (decode_form(key) == name).then(|| decode_form(value))
    })
}

fn required(request: &Request<'_>, name: &str) -> Result<String, Fail> {
    query_value(request, name).ok_or_else(|| Fail::new(400, "bad_request", &format!("Missing `{name}`.")))
}

/// A query string part: "+" is a space, then percent-decoding.
fn decode_form(text: &str) -> String {
    decode(&text.replace('+', " "))
}

/// Percent-decoding; what does not decode stays as it is.
fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let pair = bytes.get(i + 1..i + 3).and_then(|p| std::str::from_utf8(p).ok());
        match (bytes[i], pair.and_then(|p| u8::from_str_radix(p, 16).ok())) {
            (b'%', Some(b)) => {
                out.push(b);
                i += 3;
            }
            (b, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_worker_migration_is_the_schema() {
        assert_eq!(include_str!("../../../connect-worker/migrations/0001_schema.sql"), SCHEMA);
    }

    #[test]
    fn query_strings_decode() {
        let request = Request {
            method: "GET",
            path: "/v1/users",
            query: "q=ana+l%C3%B3pez&book=%2Fworks%2FOL1W",
            authorization: None,
            content_type: None,
            body: &[],
        };
        assert_eq!(query_value(&request, "q").as_deref(), Some("ana lópez"));
        assert_eq!(query_value(&request, "book").as_deref(), Some("/works/OL1W"));
        assert_eq!(query_value(&request, "today"), None);
        assert_eq!(decode("100%"), "100%");
    }
}
