# Colophon Connect server

Colophon Connect is the optional account in Colophon: it syncs reading
progress between devices, keeps the reading statistics, and holds the
social parts (a profile with favorite books, friends and their activity,
reading a book together, and the signals Discover picks books from).
Colophon works the same without it.

This is its server: a small JSON API in Rust ([axum](https://github.com/tokio-rs/axum))
over one SQLite file. Passwords are hashed with Argon2; sessions are random
tokens, of which the server keeps only a SHA-256 hash.

## Run it

```bash
cargo run --release -p colophon-connect -- --db connect.sqlite --listen 127.0.0.1:8787
```

It speaks plain HTTP. For anything beyond trying it on one computer, put a
reverse proxy with HTTPS in front of it (Caddy, nginx). The app accepts
`http://` only for `localhost` and `127.0.0.1`.

In the app, write the server's address under the sign-in form on the
**Connect** screen, or build the app with `COLOPHON_CONNECT_URL=https://…` to
make it the default.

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
