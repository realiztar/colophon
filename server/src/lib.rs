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
}

impl Server {
    pub fn new(store: Store) -> Self {
        Self { store: Arc::new(Mutex::new(store)) }
    }
}

/// The clock and random numbers of this computer.
struct System;

impl Host for System {
    fn now(&self) -> i64 {
        SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
    }

    fn random(&self, bytes: &mut [u8]) {
        rand::rng().fill_bytes(bytes);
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
        Some(pollster::block_on(handle(&*store, &System, &request)))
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
