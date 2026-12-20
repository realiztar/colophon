# Hosting Colophon Connect: Neon and Cloudflare

Colophon Connect is the optional online part of Colophon: accounts, reading
progress across devices, friends, the feed, recommendations and reading
groups. The app works the same without it.

This note looks at one way to host it: Neon for PostgreSQL and accounts,
Cloudflare Workers for the API, R2 for profile pictures and banners, and
Durable Objects for Read Together and live updates. The aims are to pay
nothing while the community is small, keep running costs low later, and be
able to move to another provider without changing Colophon much.

The figures below are the providers' free plans as published in December
2026. They change often; check them again before relying on them.

## Short answer

The combination works, but not as proposed. Three parts fit well and two
do not:

- **Workers, R2 and Durable Objects fit.** They match what Connect does,
  their free plans cover a small community, and they stop rather than bill
  when a free limit is reached (R2 is the exception: it bills past its free
  amounts).
- **Neon's free plan is the weak link.** It gives 100 compute-hours a month
  per project. A database that is asked something at least every five
  minutes never sleeps, and at its smallest size it uses those hours in
  about 16 days. A few dozen readers spread across time zones are enough
  for that. When the hours run out, the database stops until next month,
  and Connect with it. Neon also says its free plan is not meant for
  uninterrupted service.
- **Neon Auth does not match Colophon's accounts.** Connect accounts today
  are a username and a password, with no email. Neon Auth is built around
  email and social sign-in, needs your own mail server in production, and
  passwords stored in it cannot be moved out to another system. That last
  point works against the goal of changing provider later.

The recommendation is to build on Cloudflare alone, with **D1** (Cloudflare's
SQLite database) in place of Neon, and to keep Colophon's own accounts.
Details and the reasons are below.

## Where this stands

The Cloudflare part of the recommendation below is built, except R2 and
Durable Objects:

- Connect's rules moved into `crates/colophon-connect-core`, written once
  against a small database interface. The axum server runs them over
  SQLite; the Worker in `connect-worker/` runs them over D1. The same test
  suite checks both (see `connect-worker/README.md`).
- The app stretches passwords with Argon2id itself; both hosts keep only a
  salted SHA-256 of the result. Failed sign-ins are counted in the
  database, so both hosts slow down guessing.
- Pictures stay in the database for now, as base64 text: R2 needs a
  payment card on the Cloudflare account. Moving them later does not
  change the app.
- Read Together is still not live: no Durable Objects yet.
- Accounts stay a username and a password, with no email. A forgotten
  password comes back with an authenticator app's code (TOTP), offered
  right after the account is made, or with one of ten backup codes given
  then. With the authenticator on, signing in asks for its code too. Its
  secrets are sealed with a key kept outside the database (`CONNECT_KEY`
  on the Worker). Email can be added later, once Connect has a domain to
  send from.

The rest of this note is the study as it was written, before that work.

## What Connect was when this was written

- A Rust server (`server/`, about 1,650 lines): axum for the routes and one
  SQLite file through rusqlite.
- Accounts are a username, a display name and a password. Passwords are
  hashed with Argon2. Sessions are random tokens; the server keeps only a
  SHA-256 hash of each. Failed sign-ins are slowed down in memory.
- Profile pictures are stored inside the database. A picture is served only
  to readers allowed to see that profile.
- Reading groups exist; the app asks for their state when it needs it.
  Nothing is live yet: Read Together in real time would be new work.
- The app and the server share one crate, `colophon-connect-api`, which
  defines every request and answer. The app knows nothing else about the
  server. This is what makes a move cheap, and it should stay that way.

## The proposal, piece by piece

### Neon: PostgreSQL

- Free plan: 100 compute-hours a month per project, 1 GB of storage per
  project, 5 GB of data transfer. The database sleeps after 5 minutes
  without queries and takes a few hundred milliseconds to wake.
- Restores go back up to 6 hours.
- From a Worker it is reached through Hyperdrive, Cloudflare's connection
  pool: 100,000 queries a day on the free plan.

The compute-hours are the problem described above. Storage is enough for a
long time. Moving to PostgreSQL also means rewriting the SQL: Connect's
queries are written for SQLite and would need changes (placeholders,
identity columns, date functions).

Neon makes sense later if Connect needs things PostgreSQL does better, such
as heavy search or reports across many readers, or more data than D1 holds.

### Neon Auth: accounts

- Free for up to 60,000 monthly active users. It is a managed version of
  Better Auth.
- Sessions are short JSON Web Tokens (15 minutes) signed with a published
  key, so the API can check them without asking the database.
- Production needs your own mail server; the shared one sends only sign-in
  codes.
- Native apps must send a trusted `Origin` header. Redirects to an app's own
  link scheme are refused, so signing in with Google on Android needs a web
  page in between.
- Existing password hashes cannot be imported.

It solves one real problem (see Workers below), but it would add an email
address to every account, add a token refresh to the app, and tie passwords
to Neon.

### Cloudflare Workers: the API

- Free plan: 100,000 requests a day, 10 ms of CPU time per request, 128 MB
  of memory.
- Rust runs there through workers-rs, compiled to WebAssembly. The routes
  can stay close to what they are; the database code has to be rewritten,
  because rusqlite cannot run there and Cloudflare's database calls are
  asynchronous.

The 10 ms limit rules out hashing passwords with Argon2 on the server, which
needs far more than that at safe settings. There is a standard way around
it: the app stretches the password with Argon2 on the reader's device and
sends the result; the server stores only a fast SHA-256 hash of that result.
Someone who steals the database still has to run Argon2 for every guess.
Password managers such as Bitwarden work this way. It needs a change to the
sign-up and sign-in requests in `colophon-connect-api`, and it suits Colophon
because every Connect client is the app itself.

Slowing down repeated failed sign-ins cannot live in memory on Workers; it
needs a Durable Object or Cloudflare's rate-limiting feature.

### R2: profile pictures and banners

- Free plan: 10 GB stored, 1 million writes and 10 million reads a month,
  no charge for data going out. Past those amounts it bills.
- The `r2.dev` address is for development only; production needs your own
  domain.

A profile picture of about 50 KB and a banner of about 250 KB per reader fit
some 30,000 readers in 10 GB. Pictures should go on being served through
the API rather than from a public bucket address, so the "who can see this
profile" check still applies. Caching keeps the cost of that low.

### Durable Objects: Read Together and live updates

- Free plan: SQLite-backed objects only, 100,000 requests a day, 13,000
  GB-seconds of running time a day, 5 GB stored.
- With WebSocket hibernation, an object whose readers are connected but
  quiet does not count running time.

One object per reading group fits Read Together well: the group's readers
connect to it, it passes on positions and messages, and it keeps the
group's state. Cloudflare counts WebSocket messages at 20 to 1 as requests
on paid plans; whether that applies to the free daily limit is not stated.
Either way, a group of five sharing their place every 30 seconds for an hour
sends 600 messages, so the free plan covers many groups a day.

## Why D1 instead of Neon

- Connect's schema and queries are already SQLite. Most of the SQL moves
  as it is.
- No compute-hours to run out: D1's free plan counts rows, not time awake.
  It gives 5 million rows read and 100,000 rows written a day, 500 MB per
  database and 5 GB per account. Past a daily limit, queries fail until the
  next day, and then work again.
- One provider, one account, one bill, and no connection pool in between.
- 500 MB is plenty once pictures live in R2: reading progress, friends and
  groups take little room per reader.

## How far the free plans go

Rough figures, assuming an active reader makes 20 to 40 requests a day
(syncing, the feed, friends, pictures already cached):

| Limit | Enough for about |
|---|---|
| Workers: 100,000 requests a day | 2,500 to 5,000 active readers a day |
| D1: 100,000 rows written a day | 5,000 or more active readers a day |
| R2: 10 GB | 30,000 readers with a picture and a banner |
| Neon: 100 compute-hours a month | a few dozen readers, if their use is spread through the day |

## Risks to plan for

- **Free limits stop the service.** Most of Cloudflare's free limits reset
  each day; Neon's resets each month. The app already works without
  Connect, so readers lose only the online features meanwhile.
- **Data protection.** Both are US companies. Choose EU locations where
  available (R2 and Durable Objects can be kept in the EU), name the
  providers in the privacy policy, and sign their data processing
  agreements.
- **Backups.** Keep copies outside the provider: a scheduled export of the
  database to another place. D1 can also go back in time a few days on its
  own.
- **Paid plans.** Workers Paid costs $5 a month and raises every limit
  above well past a small community's needs. That is the first step when
  Connect grows.

## Keeping a move cheap

These rules keep Colophon independent of whoever hosts Connect:

1. **The API is the contract.** Every request and answer stays defined in
   `colophon-connect-api`. Any host implements that; the app never calls a
   provider directly.
2. **A shared test suite.** The server's tests already go through the
   app's client. Make them runnable against any address, so a new host is
   checked by the same tests.
3. **Plain SQL.** Stay within what SQLite and D1 share.
4. **Pictures behind the API.** The app asks for `/users/{name}/avatar`; it
   never stores a storage address.
5. **Sessions the app does not read.** The app keeps a token and sends it
   back; what is inside is the server's business.
6. **Readers can take their data.** `/me/export` already gives each reader
   everything Connect holds about them.

The current axum server stays as the reference version and for anyone who
wants to run Connect on their own machine.

## The other option: a small server

The current server, unchanged, runs on a virtual server for about €4 to €6
a month, behind Caddy for HTTPS. There is nothing to rewrite, live updates
for Read Together are a WebSocket route in axum, and the limits are the
machine's own. The cost is looking after one machine: updates and backups.

## Recommendation

1. Build Connect on Cloudflare: Workers for the API, D1 for the database,
   R2 for pictures and banners, one Durable Object per Read Together group.
   Leave Neon out for now.
2. Keep Colophon's own accounts, without email. Move the Argon2 step to the
   app so sign-in fits in 10 ms of CPU.
3. Serve pictures through the API, on your own domain.
4. Keep the API in `colophon-connect-api` as the only contract, and the
   current server as the reference and fallback.
5. Move to Workers Paid ($5 a month) when daily requests approach the free
   limit, before readers notice.
6. Consider Neon again only if Connect needs PostgreSQL itself.

The work is mostly rewriting the database layer (about 1,150 lines today)
for D1, plus the change to how passwords are sent, plus Read Together as new
work. If paying nothing is not a must, the small server is less work and
can come first; the Cloudflare version can follow without changing the app.
