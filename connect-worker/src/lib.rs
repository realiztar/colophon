//! Colophon Connect on Cloudflare Workers, with its data in D1.
//!
//! The rules are `colophon-connect-core`'s, the same the axum server runs:
//! this file only turns a Worker request into theirs, answers their
//! database questions from D1 and gives them the time and random bytes.

use colophon_connect_core::db::{Changes, Db, DbError, Row, Statement, Value};
use colophon_connect_core::{Host, MAX_BODY, handle};
use worker::wasm_bindgen::JsValue;
use worker::{Context, D1Database, D1PreparedStatement, D1Result, Date, Env, Request, Response, event};

/// The D1 binding's name in wrangler.toml.
const BINDING: &str = "DB";
/// The secret that seals authenticator secrets: 64 hex digits, set with
/// `wrangler secret put CONNECT_KEY` (see README.md).
const KEY: &str = "CONNECT_KEY";

#[event(start)]
fn start() {
    // The rules log database failures and reports; they show in
    // `wrangler tail` and the dashboard.
    let _ = log::set_logger(&Console);
    log::set_max_level(log::LevelFilter::Info);
}

#[event(fetch)]
async fn fetch(mut req: Request, env: Env, _ctx: Context) -> worker::Result<Response> {
    let too_long = req
        .headers()
        .get("Content-Length")?
        .and_then(|n| n.parse::<usize>().ok())
        .is_some_and(|n| n > MAX_BODY);
    if too_long {
        return Ok(Response::empty()?.with_status(413));
    }
    let url = req.url()?;
    let method = req.method().to_string();
    let authorization = req.headers().get("Authorization")?;
    let content_type = req.headers().get("Content-Type")?;
    let body = req.bytes().await?;
    let db = D1(env.d1(BINDING)?);
    let request = colophon_connect_core::Request {
        method: &method,
        path: url.path(),
        query: url.query().unwrap_or(""),
        authorization: authorization.as_deref(),
        content_type: content_type.as_deref(),
        body: &body,
    };
    let key = env.secret(KEY).ok().map(|k| k.to_string()).and_then(|k| key_bytes(&k));
    let reply = handle(&db, &Runtime(key), &request).await;
    let response = Response::from_bytes(reply.body)?.with_status(reply.status);
    response.headers().set("Content-Type", reply.content_type)?;
    if let Some(cache) = reply.cache {
        response.headers().set("Cache-Control", cache)?;
    }
    Ok(response)
}

/// The key from its 64 hex digits.
fn key_bytes(text: &str) -> Option<Vec<u8>> {
    let text = text.trim();
    if text.len() != 64 {
        return None;
    }
    (0..32).map(|i| u8::from_str_radix(text.get(2 * i..2 * i + 2)?, 16).ok()).collect()
}

/// The Workers runtime's clock and random numbers, and the sealing key.
struct Runtime(Option<Vec<u8>>);

impl Host for Runtime {
    fn now(&self) -> i64 {
        (Date::now().as_millis() / 1000) as i64
    }

    fn random(&self, bytes: &mut [u8]) {
        // crypto.getRandomValues does not fail for sizes this small; if it
        // ever did, ending the request beats handing out a guessable token.
        getrandom::getrandom(bytes).expect("crypto.getRandomValues");
    }

    fn sealing_key(&self) -> Option<&[u8]> {
        self.0.as_deref()
    }
}

/// The D1 database, answering the rules' questions.
struct D1(D1Database);

fn failed(e: worker::Error) -> DbError {
    DbError(e.to_string())
}

impl D1 {
    fn prepare(&self, sql: &str, params: &[Value]) -> Result<D1PreparedStatement, DbError> {
        let values: Vec<JsValue> = params
            .iter()
            .map(|p| match p {
                Value::Null => JsValue::NULL,
                // Ids and times are far below 2^53: exact as JavaScript numbers.
                Value::Int(v) => JsValue::from_f64(*v as f64),
                Value::Real(v) => JsValue::from_f64(*v),
                Value::Text(v) => JsValue::from_str(v),
            })
            .collect();
        self.0.prepare(sql).bind(&values).map_err(failed)
    }
}

fn changes(result: &D1Result) -> Result<Changes, DbError> {
    if let Some(error) = result.error() {
        return Err(DbError(error));
    }
    let meta = result.meta().map_err(failed)?;
    Ok(Changes {
        rows: meta.as_ref().and_then(|m| m.changes).unwrap_or(0) as u64,
        last_id: meta.and_then(|m| m.last_row_id).unwrap_or(0),
    })
}

impl Db for D1 {
    async fn query(&self, sql: &str, params: &[Value]) -> Result<Vec<Row>, DbError> {
        let result = self.prepare(sql, params)?.all().await.map_err(failed)?;
        result.results::<Row>().map_err(failed)
    }

    async fn run(&self, sql: &str, params: &[Value]) -> Result<Changes, DbError> {
        changes(&self.prepare(sql, params)?.run().await.map_err(failed)?)
    }

    async fn batch(&self, statements: &[Statement]) -> Result<Vec<Changes>, DbError> {
        // A D1 batch runs as one transaction: all or none.
        let prepared =
            statements.iter().map(|s| self.prepare(&s.sql, &s.params)).collect::<Result<Vec<_>, _>>()?;
        self.0.batch(prepared).await.map_err(failed)?.iter().map(changes).collect()
    }
}

/// Log lines to the Workers console.
struct Console;

impl log::Log for Console {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= log::Level::Info
    }

    fn log(&self, record: &log::Record<'_>) {
        match record.level() {
            log::Level::Error => worker::console_error!("{}", record.args()),
            log::Level::Warn => worker::console_warn!("{}", record.args()),
            _ if self.enabled(record.metadata()) => worker::console_log!("{}", record.args()),
            _ => {}
        }
    }

    fn flush(&self) {}
}
