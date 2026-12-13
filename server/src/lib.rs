//! Colophon Connect's server: a small JSON API over one SQLite file.
//!
//! Run it behind a reverse proxy that serves HTTPS (Caddy, nginx). The app
//! talks to it only for readers who make an account; Colophon works the
//! same without it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use argon2::Argon2;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, FromRequestParts, Path, Query, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use colophon_connect_api::*;
use rand::RngCore;
use serde::Deserialize;

pub mod store;

use store::{Store, User};

/// Something the server says no to, as the app reads it.
#[derive(Debug)]
pub struct Fail {
    status: StatusCode,
    problem: Problem,
}

impl Fail {
    pub fn new(status: u16, code: &str, message: &str) -> Self {
        Self {
            status: StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            problem: Problem { code: code.into(), message: message.into() },
        }
    }
}

impl IntoResponse for Fail {
    fn into_response(self) -> Response {
        (self.status, Json(self.problem)).into_response()
    }
}

type Answer<T> = Result<Json<T>, Fail>;

#[derive(Debug, Clone)]
pub struct Server {
    store: Arc<Mutex<Store>>,
    /// Failed sign-ins by username, to slow down guessing.
    failures: Arc<Mutex<HashMap<String, (u32, Instant)>>>,
}

impl Server {
    pub fn new(store: Store) -> Self {
        Self { store: Arc::new(Mutex::new(store)), failures: Arc::default() }
    }

    fn with<T>(&self, f: impl FnOnce(&Store) -> Result<T, Fail>) -> Result<T, Fail> {
        let store =
            self.store.lock().map_err(|_| Fail::new(500, "server", "Something went wrong on the server."))?;
        f(&store)
    }
}

/// The routes, under `/v1`.
pub fn router(server: Server) -> Router {
    let v1 = Router::new()
        .route("/signup", post(sign_up))
        .route("/login", post(log_in))
        .route("/logout", post(log_out))
        .route("/me", get(me).patch(change_me).delete(delete_me))
        .route("/me/avatar", put(set_avatar))
        .route("/me/export", get(export))
        .route("/sync", post(sync))
        .route("/stats", get(stats))
        .route("/favorites", put(set_favorites))
        .route("/ratings", put(rate).delete(unrate))
        .route("/users", get(find_people))
        .route("/users/{username}", get(profile))
        .route("/users/{username}/avatar", get(avatar))
        .route("/friends", get(friends))
        .route("/friends/{username}", post(befriend).delete(unfriend))
        .route("/blocks/{username}", post(block).delete(unblock))
        .route("/reports", post(report))
        .route("/feed", get(feed))
        .route("/recommend", post(recommend))
        .route("/compare/{username}", get(compare))
        .route("/groups", get(groups).post(new_group))
        .route("/groups/{id}", get(group))
        .route("/groups/{id}/join", post(join_group))
        .route("/groups/{id}/leave", post(leave_group))
        .route("/groups/{id}/progress", put(group_progress))
        .route("/groups/{id}/target", put(group_target))
        .route("/signals", get(signals));
    Router::new()
        .nest(&format!("/{VERSION}"), v1)
        .route("/", get(|| async { "Colophon Connect" }))
        .layer(DefaultBodyLimit::max(MAX_AVATAR + 64 * 1024))
        .with_state(server)
}

/// Serves until the process is told to stop.
pub async fn serve(listener: tokio::net::TcpListener, server: Server) -> std::io::Result<()> {
    axum::serve(listener, router(server))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
}

/// The reader a request comes from, by its token.
struct Signed(User);

impl FromRequestParts<Server> for Signed {
    type Rejection = Fail;

    async fn from_request_parts(parts: &mut Parts, server: &Server) -> Result<Self, Fail> {
        let token = bearer(&parts.headers).ok_or_else(|| Fail::new(401, "signed_out", "Sign in first."))?;
        let user = server.with(|s| s.user_of_token(&token))?;
        user.map(Signed).ok_or_else(|| Fail::new(401, "signed_out", "Sign in again."))
    }
}

fn bearer(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    value.strip_prefix("Bearer ").map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

fn new_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

async fn hash_password(password: String) -> Result<String, Fail> {
    tokio::task::spawn_blocking(move || {
        let mut salt = [0u8; 16];
        rand::rng().fill_bytes(&mut salt);
        let salt = SaltString::encode_b64(&salt)
            .map_err(|_| Fail::new(500, "server", "Could not keep the password."))?;
        Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .map(|h| h.to_string())
            .map_err(|_| Fail::new(500, "server", "Could not keep the password."))
    })
    .await
    .map_err(|_| Fail::new(500, "server", "Could not keep the password."))?
}

async fn password_matches(password: String, hash: String) -> bool {
    tokio::task::spawn_blocking(move || {
        PasswordHash::new(&hash)
            .is_ok_and(|h| Argon2::default().verify_password(password.as_bytes(), &h).is_ok())
    })
    .await
    .unwrap_or(false)
}

async fn sign_up(State(server): State<Server>, Json(form): Json<SignUp>) -> Answer<Session> {
    let form = SignUp { username: form.username.trim().to_lowercase(), ..form };
    if !valid_username(&form.username) {
        return Err(Fail::new(400, "username", "3 to 24 letters, digits, dots or underscores."));
    }
    if form.password.chars().count() < MIN_PASSWORD {
        return Err(Fail::new(400, "short_password", "The password needs at least 8 characters."));
    }
    if form.display_name.trim().is_empty() {
        return Err(Fail::new(400, "empty_name", "The name can't be empty."));
    }
    let hash = hash_password(form.password.clone()).await?;
    let token = new_token();
    server.with(|s| {
        let user = s.create_user(&form, &hash)?;
        s.new_token(user, &token)?;
        Ok(Json(Session { token: token.clone(), me: s.me(user)? }))
    })
}

const MOST_FAILURES: u32 = 8;
const FAILURE_WINDOW: Duration = Duration::from_secs(15 * 60);

async fn log_in(State(server): State<Server>, Json(form): Json<LogIn>) -> Answer<Session> {
    let username = form.username.trim().to_lowercase();
    let wrong = || Fail::new(401, "wrong_password", "That username and password don't match.");
    {
        let failures = server.failures.lock().map_err(|_| wrong())?;
        if failures
            .get(&username)
            .is_some_and(|(n, since)| *n >= MOST_FAILURES && since.elapsed() < FAILURE_WINDOW)
        {
            return Err(Fail::new(429, "too_many", "Too many tries. Wait a few minutes."));
        }
    }
    let found = server.with(|s| s.password_of(&username))?;
    let matched = match &found {
        Some((_, hash)) => password_matches(form.password, hash.clone()).await,
        None => false,
    };
    let Some((user, _)) = found.filter(|_| matched) else {
        if let Ok(mut failures) = server.failures.lock() {
            let entry = failures.entry(username).or_insert((0, Instant::now()));
            if entry.1.elapsed() >= FAILURE_WINDOW {
                *entry = (0, Instant::now());
            }
            entry.0 += 1;
        }
        // A 401 here would read as "signed out": this is a wrong password.
        return Err(Fail::new(403, "wrong_password", "That username and password don't match."));
    };
    if let Ok(mut failures) = server.failures.lock() {
        failures.remove(&username);
    }
    let token = new_token();
    server.with(|s| {
        s.new_token(user, &token)?;
        Ok(Json(Session { token: token.clone(), me: s.me(user)? }))
    })
}

async fn log_out(State(server): State<Server>, headers: HeaderMap) -> Answer<()> {
    if let Some(token) = bearer(&headers) {
        server.with(|s| s.end_token(&token))?;
    }
    Ok(Json(()))
}

async fn me(State(server): State<Server>, Signed(user): Signed) -> Answer<Me> {
    server.with(|s| s.me(user)).map(Json)
}

async fn change_me(
    State(server): State<Server>,
    Signed(user): Signed,
    Json(change): Json<MeChange>,
) -> Answer<Me> {
    server.with(|s| s.change_me(user, &change)).map(Json)
}

async fn delete_me(
    State(server): State<Server>,
    Signed(user): Signed,
    Json(form): Json<Password>,
) -> Answer<()> {
    let hash = server.with(|s| s.password_of_user(user))?;
    if !password_matches(form.password, hash).await {
        return Err(Fail::new(403, "wrong_password", "That password isn't right."));
    }
    server.with(|s| s.delete_user(user)).map(Json)
}

async fn set_avatar(State(server): State<Server>, Signed(user): Signed, body: Bytes) -> Answer<()> {
    if body.len() > MAX_AVATAR || !body.starts_with(&[0xff, 0xd8]) {
        return Err(Fail::new(400, "picture", "A JPEG picture of up to 256 KB."));
    }
    server.with(|s| s.set_avatar(user, &body)).map(Json)
}

async fn avatar(
    State(server): State<Server>,
    Signed(user): Signed,
    Path(username): Path<String>,
) -> Result<Response, Fail> {
    let jpeg = server.with(|s| s.avatar(user, &username))?;
    Ok(([(header::CONTENT_TYPE, "image/jpeg"), (header::CACHE_CONTROL, "private, max-age=600")], jpeg)
        .into_response())
}

async fn export(State(server): State<Server>, Signed(user): Signed) -> Answer<Export> {
    server.with(|s| s.export(user)).map(Json)
}

async fn sync(State(server): State<Server>, Signed(user): Signed, Json(changes): Json<Sync>) -> Answer<Sync> {
    server.with(|s| s.sync(user, &changes)).map(Json)
}

#[derive(Deserialize)]
struct Today {
    today: Option<String>,
}

async fn stats(State(server): State<Server>, Signed(user): Signed, Query(q): Query<Today>) -> Answer<Stats> {
    let today = q
        .today
        .and_then(|d| chrono::NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok())
        .unwrap_or_else(|| chrono::Utc::now().date_naive());
    server.with(|s| s.stats(user, today)).map(Json)
}

async fn set_favorites(
    State(server): State<Server>,
    Signed(user): Signed,
    Json(list): Json<Vec<Favorite>>,
) -> Answer<()> {
    server.with(|s| s.set_favorites(user, &list)).map(Json)
}

async fn rate(State(server): State<Server>, Signed(user): Signed, Json(rating): Json<Rating>) -> Answer<()> {
    server.with(|s| s.rate(user, &rating)).map(Json)
}

#[derive(Deserialize)]
struct BookQuery {
    book: String,
}

async fn unrate(
    State(server): State<Server>,
    Signed(user): Signed,
    Query(q): Query<BookQuery>,
) -> Answer<()> {
    server.with(|s| s.unrate(user, &q.book)).map(Json)
}

#[derive(Deserialize)]
struct Find {
    q: String,
}

async fn find_people(
    State(server): State<Server>,
    Signed(user): Signed,
    Query(q): Query<Find>,
) -> Answer<Vec<Person>> {
    server.with(|s| s.find_people(user, &q.q)).map(Json)
}

async fn profile(
    State(server): State<Server>,
    Signed(user): Signed,
    Path(username): Path<String>,
) -> Answer<Profile> {
    server.with(|s| s.profile(user, &username)).map(Json)
}

async fn friends(State(server): State<Server>, Signed(user): Signed) -> Answer<Friends> {
    server.with(|s| s.friends(user)).map(Json)
}

async fn befriend(
    State(server): State<Server>,
    Signed(user): Signed,
    Path(username): Path<String>,
) -> Answer<Relation> {
    server.with(|s| s.befriend(user, &username)).map(Json)
}

async fn unfriend(
    State(server): State<Server>,
    Signed(user): Signed,
    Path(username): Path<String>,
) -> Answer<()> {
    server.with(|s| s.unfriend(user, &username)).map(Json)
}

async fn block(
    State(server): State<Server>,
    Signed(user): Signed,
    Path(username): Path<String>,
) -> Answer<()> {
    server.with(|s| s.block(user, &username)).map(Json)
}

async fn unblock(
    State(server): State<Server>,
    Signed(user): Signed,
    Path(username): Path<String>,
) -> Answer<()> {
    server.with(|s| s.unblock(user, &username)).map(Json)
}

async fn report(
    State(server): State<Server>,
    Signed(user): Signed,
    Json(report): Json<Report>,
) -> Answer<()> {
    server.with(|s| s.report(user, &report)).map(Json)
}

async fn feed(State(server): State<Server>, Signed(user): Signed) -> Answer<Vec<Event>> {
    server.with(|s| s.feed(user)).map(Json)
}

async fn recommend(
    State(server): State<Server>,
    Signed(user): Signed,
    Json(r): Json<Recommend>,
) -> Answer<()> {
    server.with(|s| s.recommend(user, &r)).map(Json)
}

async fn compare(
    State(server): State<Server>,
    Signed(user): Signed,
    Path(username): Path<String>,
) -> Answer<Vec<Shared>> {
    server.with(|s| s.compare(user, &username)).map(Json)
}

async fn groups(State(server): State<Server>, Signed(user): Signed) -> Answer<Vec<Group>> {
    server.with(|s| s.groups(user)).map(Json)
}

async fn new_group(
    State(server): State<Server>,
    Signed(user): Signed,
    Json(g): Json<NewGroup>,
) -> Answer<Group> {
    server.with(|s| s.new_group(user, &g)).map(Json)
}

async fn group(State(server): State<Server>, Signed(user): Signed, Path(id): Path<i64>) -> Answer<Group> {
    server.with(|s| s.group(user, id)).map(Json)
}

async fn join_group(
    State(server): State<Server>,
    Signed(user): Signed,
    Path(id): Path<i64>,
) -> Answer<Group> {
    server.with(|s| s.join_group(user, id)).map(Json)
}

async fn leave_group(State(server): State<Server>, Signed(user): Signed, Path(id): Path<i64>) -> Answer<()> {
    server.with(|s| s.leave_group(user, id)).map(Json)
}

async fn group_progress(
    State(server): State<Server>,
    Signed(user): Signed,
    Path(id): Path<i64>,
    Json(p): Json<GroupProgress>,
) -> Answer<Group> {
    server.with(|s| s.group_progress(user, id, p.progress)).map(Json)
}

async fn group_target(
    State(server): State<Server>,
    Signed(user): Signed,
    Path(id): Path<i64>,
    Json(t): Json<GroupTarget>,
) -> Answer<Group> {
    server.with(|s| s.group_target(user, id, &t)).map(Json)
}

async fn signals(State(server): State<Server>, Signed(user): Signed) -> Answer<Signals> {
    server.with(|s| s.signals(user)).map(Json)
}
