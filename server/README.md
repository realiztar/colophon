# Colophon Connect server

Colophon Connect is the optional account in Colophon: it syncs reading
progress between devices, keeps the reading statistics, and holds the
social parts (a profile with favorite books, friends and their activity,
reading a book together, and the signals Discover picks books from).
Colophon works the same without it.

This is its server: a small JSON API in Rust ([axum](https://github.com/tokio-rs/axum))
over one SQLite file. The rules themselves are in
[`crates/colophon-connect-core`](../crates/colophon-connect-core), shared
with the Cloudflare Worker in [`connect-worker/`](../connect-worker); this
crate runs them over SQLite.

Passwords never reach the server: the app stretches each one with
Argon2id (64 MiB, 3 passes, 1 lane, salted with the username) and sends the
result, of which the server keeps a SHA-256 with a random salt of its own.
Sessions are random tokens, of which the server keeps only a SHA-256 hash.
Failed sign-ins are counted in the database: after 8 wrong passwords or
codes a username is refused for 15 minutes.

There is no email. A forgotten password comes back with the code of an
authenticator app (TOTP, offered right after the account is made) or one of
the ten backup codes the account gets then; each code works once, and
every other session ends. With the authenticator on, signing in asks for
its code, or a backup code, once the password is right. Backup codes are
kept as SHA-256 hashes; authenticator secrets are sealed with the server's
key, kept apart from the database.

## Run it

```bash
cargo run --release -p colophon-connect -- --db connect.sqlite --key connect.key --listen 127.0.0.1:8787
```

`connect.key` is made the first time, readable only by its owner. Keep it,
and keep it out of the database's backups: without it every authenticator
has to be added again.

It speaks plain HTTP. For anything beyond trying it on one computer, put a
reverse proxy with HTTPS in front of it (Caddy, nginx). The app accepts
`http://` only for `localhost` and `127.0.0.1`.

In the app, write the server's address under the sign-in form on the
**Connect** screen, or build the app with `COLOPHON_CONNECT_URL=https://…` to
make it the default.

The same tests check this server and the Worker:
`cargo test -p colophon-connect --test connect` starts a server of its own,
and with `COLOPHON_CONNECT_TEST_URL=http://…` set it tests the server at
that address instead.

A database made before passwords were stretched on the device, or before
the authenticator, cannot be used: the server says `no such column`.
Start with a new file.

## What it keeps

Per account: username, display name, bio, an optional picture, a hashed
password, reading progress per book, seconds read per day, favorite books
with notes, ratings and reviews, friends and friend requests, blocks,
reading groups and their members' progress, and activity events shown to
friends. **Delete account** removes all of it; **Export** returns it as
JSON. Profiles are visible to friends only unless the reader makes theirs
public.

## License

The server is licensed under the GNU Affero General Public License,
version 3 or later (AGPL-3.0-or-later): anyone who runs a modified version
as a service must offer its source to its users. The Colophon app itself
stays under GPL-3.0-or-later. The full text is in [LICENSE](LICENSE).
