//! Colophon Connect's server: a small JSON API over one SQLite file.
//!
//! Run it behind a reverse proxy that serves HTTPS (Caddy, nginx). The app
//! talks to it only for readers who make an account; Colophon works the
//! same without it.
//!
//! The rules live in `colophon-connect-core`, shared with the Cloudflare
//! Worker; this is the axum and SQLite host for them.

use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use colophon_connect_core::{Host, MAX_BODY, Reply, Request, handle};
use rand::RngCore;

pub mod store;

use store::Store;

#[derive(Debug, Clone)]
pub struct Server {
    store: Arc<Mutex<Store>>,
    key: Arc<[u8; 32]>,
}

impl Server {
    /// A server with a sealing key of its own, new each time: for tests and
    /// for trying it, as authenticators added stop working at the next start.
    pub fn new(store: Store) -> Self {
        let mut key = [0u8; 32];
        rand::rng().fill_bytes(&mut key);
        Self::with_key(store, key)
    }

    /// A server whose authenticator secrets are sealed with `key`: keep it
    /// apart from the database, and the same from one start to the next.
    pub fn with_key(store: Store, key: [u8; 32]) -> Self {
        Self { store: Arc::new(Mutex::new(store)), key: Arc::new(key) }
    }
}

/// The clock and random numbers of this computer, and the server's key.
struct System<'a>(&'a [u8; 32]);

impl Host for System<'_> {
    fn now(&self) -> i64 {
        SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
    }

    fn random(&self, bytes: &mut [u8]) {
        rand::rng().fill_bytes(bytes);
    }

    fn sealing_key(&self) -> Option<&[u8]> {
        Some(self.0)
    }
}

/// The key in `path`, made there the first time, readable only by its owner.
pub fn load_key(path: &std::path::Path) -> std::io::Result<[u8; 32]> {
    match std::fs::read(path) {
        Ok(bytes) => bytes.try_into().map_err(|_| std::io::Error::other("the key file must hold 32 bytes")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let mut key = [0u8; 32];
            rand::rng().fill_bytes(&mut key);
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            std::io::Write::write_all(&mut options.open(path)?, &key)?;
            Ok(key)
        }
        Err(e) => Err(e),
    }
}

/// Every route, under `/v1`: the shared rules pick the answer.
pub fn router(server: Server) -> Router {
    Router::new().fallback(answer).layer(DefaultBodyLimit::max(MAX_BODY)).with_state(server)
}

/// Serves until the process is told to stop.
pub async fn serve(listener: tokio::net::TcpListener, server: Server) -> std::io::Result<()> {
    axum::serve(listener, router(server))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
}

async fn answer(
    State(server): State<Server>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    // The rules are async for the Worker's sake; here the database answers
    // at once, so each request runs them to the end on a blocking thread,
    // holding the connection.
    let reply = tokio::task::spawn_blocking(move || {
        let header = |name| headers.get(name).and_then(|v| v.to_str().ok());
        let request = Request {
            method: method.as_str(),
            path: uri.path(),
            query: uri.query().unwrap_or(""),
            authorization: header(header::AUTHORIZATION),
            content_type: header(header::CONTENT_TYPE),
            body: &body,
        };
        let store = server.store.lock().ok()?;
        Some(pollster::block_on(handle(&*store, &System(&server.key), &request)))
    })
    .await;
    match reply {
        Ok(Some(reply)) => respond(reply),
        _ => {
            log::error!("a request failed on its way through the server");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

fn respond(reply: Reply) -> Response {
    let status = StatusCode::from_u16(reply.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut response = (status, [(header::CONTENT_TYPE, reply.content_type)], reply.body).into_response();
    if let Some(cache) = reply.cache {
        response.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static(cache));
    }
    response
}
