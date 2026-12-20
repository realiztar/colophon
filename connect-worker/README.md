# Colophon Connect on Cloudflare Workers

Colophon Connect (accounts, sync, statistics, friends, the feed and reading
groups) as a [Cloudflare Worker](https://developers.cloudflare.com/workers/)
written in Rust with [workers-rs](https://github.com/cloudflare/workers-rs),
keeping its data in [D1](https://developers.cloudflare.com/d1/), Cloudflare's
SQLite database.

The rules are not here: they live in
[`crates/colophon-connect-core`](../crates/colophon-connect-core), the same
code the axum server in [`server/`](../server) runs. This crate only turns
a Worker request into theirs, answers their database questions from D1
and gives them the time and random bytes. Both hosts pass the same test
suite, `server/tests/connect.rs`, and the app cannot tell them apart.

Why Cloudflare, and what it costs: [docs/connect-infrastructure.md](../docs/connect-infrastructure.md).

## What is different from the axum server

- **Passwords are stretched on the device**, as with the axum server: the
  app runs Argon2id (64 MiB, 3 passes) and sends the result; the server
  keeps a salted SHA-256 of it. A Worker on the free plan has 10 ms of CPU
  per request, far too little for Argon2.
- **Pictures are kept in D1**, as base64 text, at most 256 KB each. They
  can move to R2 later without changing the app: it asks for
  `/v1/users/{name}/avatar` and never sees where a picture is stored.
- **Read Together is not live yet**: reading groups work as on the axum
  server, by asking. Live updates would need a Durable Object per group.
- **The key that seals authenticators is a Worker secret**, `CONNECT_KEY`
  (64 hex digits), where the axum server keeps a file. Connect asks for no
  email: a forgotten password comes back with the authenticator's code or
  a backup code. The authenticator's secrets are kept sealed with this key,
  so a copy of the database alone does not give their codes. Without it,
  the authenticator can't be turned on.

## This directory

- `src/lib.rs`: the Worker.
- `wrangler.toml`: the Worker's name, the D1 binding (`DB`) and the build
  command.
- `migrations/0001_schema.sql`: the tables. It must stay word for word
  `crates/colophon-connect-core/src/schema.sql`; a test in that crate
  checks it.
- `Cargo.toml`: a workspace of its own, left out of the main one, so the
  main workspace's builds, Clippy and CI never build it. Its `target/`,
  `build/`, `node_modules/` and `.wrangler/` stay out of git.

## What you need

- Rust (the version in `../rust-toolchain.toml`) and its WebAssembly
  target: `rustup target add wasm32-unknown-unknown`.
- Node.js 20 or later, for Wrangler, Cloudflare's command-line tool.
- `npm install` here, once, to get Wrangler (pinned in `package.json`).

The build command in `wrangler.toml` installs `worker-build` with
`cargo install` the first time. `worker-build` then downloads
`wasm-bindgen` and binaryen's `wasm-opt` from GitHub, and `esbuild` from
npm. Without GitHub, install them yourself and point to them:
`cargo install wasm-bindgen-cli --version 0.2.130` (it must match the
`wasm-bindgen` in `Cargo.lock`), `npm install binaryen`, then set
`WASM_BINDGEN_BIN` and `WASM_OPT_BIN` to the two programs.

## Try it on this computer

No Cloudflare account is needed: Wrangler runs the Worker and a D1
database locally.

```bash
cd connect-worker
npm install
echo "CONNECT_KEY=$(openssl rand -hex 32)" > .dev.vars
npx wrangler d1 migrations apply colophon-connect --local
npx wrangler dev --local
```

`.dev.vars` holds the local key that seals authenticators; it stays out
of git.

It answers on `http://localhost:8787` (`--port` picks another). The local
database is kept in `.wrangler/state`; delete that directory to start
again.

Run the shared tests against it from the repository's root, in another
terminal:

```bash
COLOPHON_CONNECT_TEST_URL=http://127.0.0.1:8787 cargo test -p colophon-connect --test connect
```

Every test runs against an outside server too; each names its readers
apart, so the tests can run again and again on the same database.

In the app, write `http://localhost:8787` as the server's address under the
sign-in form on the **Connect** screen (the app takes `http://` only for
this computer).

## Put it on Cloudflare

You need a Cloudflare account; the free plan is enough. Nothing here asks
for a payment card, and the free plan does not bill: past a daily limit,
requests fail until the next day.

```bash
cd connect-worker
npx wrangler login
npx wrangler d1 create colophon-connect
```

`d1 create` prints the new database's `database_id`. Put it in
`wrangler.toml`, in place of the zeros, then:

```bash
npx wrangler d1 migrations apply colophon-connect --remote
openssl rand -hex 32 | npx wrangler secret put CONNECT_KEY
npx wrangler deploy
```

The second line makes the key that seals authenticators and hands it to
Cloudflare without showing it. Cloudflare never shows it again either:
set it once, and don't set it again, or every authenticator stops working
and readers have to add theirs again (backup codes still work).

The Worker answers at `https://colophon-connect.<your-subdomain>.workers.dev`,
where `<your-subdomain>` is the account's workers.dev name, shown by
`deploy` and in the dashboard under Workers & Pages. Give that address to
the app, or build the app with `COLOPHON_CONNECT_URL` set to it. A domain of
your own can be added later, under the Worker's settings, without
changing anything here.

To see what the Worker logs (database errors, reports about readers):
`npx wrangler tail`.

## Free plan limits

As Cloudflare published them in December 2026; they change, so check
[Workers](https://developers.cloudflare.com/workers/platform/limits/) and
[D1](https://developers.cloudflare.com/d1/platform/limits/) before relying
on them.

| Limit | Free plan |
|---|---|
| Requests | 100,000 a day |
| CPU time | 10 ms per request |
| Memory | 128 MB |
| Worker size | 3 MB compressed |
| D1 rows read | 5 million a day |
| D1 rows written | 100,000 a day |
| D1 storage | 500 MB per database, 5 GB per account |
| D1 queries | 50 per request |

How this Worker stays within them:

- The compressed Worker is about 0.27 MB (0.65 MB uncompressed):
  `opt-level = "z"`, LTO, `panic = "abort"` and `wasm-opt -Oz`.
- Signing in costs one SHA-256; the slow part, Argon2, runs on the device.
- No request makes more than about a dozen queries. Lists of friends and
  groups take one query for all of them, not one each, and a sync writes
  any number of books in four statements (`json_each`).
- A picture of 256 KB takes about 340 KB of the 500 MB as base64.

## Changing the tables

The schema is in one place, `crates/colophon-connect-core/src/schema.sql`,
copied to `migrations/0001_schema.sql`. Until Connect has readers on
Cloudflare, change both together. Once it does, a change needs a new
migration here (`migrations/0002_….sql`, applied with
`npx wrangler d1 migrations apply`) and the same change made safe to run
at every start of the axum server.

## License

GNU Affero General Public License, version 3 or later, like the axum
server: anyone who runs a modified version as a service must offer its
source to its users. The full text is in [LICENSE](LICENSE).
