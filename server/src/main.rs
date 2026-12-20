//! `colophon-connect [--db connect.sqlite] [--key connect.key] [--listen 127.0.0.1:8787]`
//!
//! Serves Colophon Connect over plain HTTP on the given address. Put a
//! reverse proxy with HTTPS in front of it for anything but trying it on
//! one computer.
//!
//! The key file (made the first time) seals the readers' authenticator
//! secrets. Keep it, and keep it apart from the database's backups:
//! without it, every authenticator has to be added again.

use colophon_connect::store::Store;
use colophon_connect::{Server, load_key, serve};

#[tokio::main]
async fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let mut db = String::from("connect.sqlite");
    let mut key = String::from("connect.key");
    let mut listen = String::from("127.0.0.1:8787");
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--db" => db = args.next().unwrap_or(db),
            "--key" => key = args.next().unwrap_or(key),
            "--listen" => listen = args.next().unwrap_or(listen),
            _ => {
                eprintln!(
                    "usage: colophon-connect [--db connect.sqlite] [--key connect.key] [--listen 127.0.0.1:8787]"
                );
                std::process::exit(2);
            }
        }
    }
    let store = match Store::open(&db) {
        Ok(store) => store,
        Err(e) => {
            eprintln!("{db}: {e}");
            std::process::exit(1);
        }
    };
    let key = match load_key(std::path::Path::new(&key)) {
        Ok(k) => k,
        Err(e) => {
            eprintln!("{key}: {e}");
            std::process::exit(1);
        }
    };
    let listener = match tokio::net::TcpListener::bind(&listen).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("{listen}: {e}");
            std::process::exit(1);
        }
    };
    log::info!("Colophon Connect on http://{listen}, keeping its data in {db}");
    if let Err(e) = serve(listener, Server::with_key(store, key)).await {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
