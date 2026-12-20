-- Colophon Connect's tables. The axum server runs this at every start;
-- the Worker's D1 database gets it as its first migration
-- (connect-worker/migrations), which must stay the same text.
CREATE TABLE IF NOT EXISTS users (
    id INTEGER PRIMARY KEY,
    username TEXT NOT NULL UNIQUE,
    display_name TEXT NOT NULL,
    bio TEXT NOT NULL DEFAULT '',
    -- The JPEG in base64: D1 passes values as JSON.
    avatar TEXT,
    -- SHA-256 of salt and key, in hex; the key is the password stretched
    -- on the device.
    salt TEXT NOT NULL,
    secret TEXT NOT NULL,
    public INTEGER NOT NULL DEFAULT 0,
    ranked INTEGER NOT NULL DEFAULT 0,
    plus INTEGER NOT NULL DEFAULT 0,
    -- The authenticator's secret, sealed with the server's key (see
    -- store.rs): `totp` once confirmed, `totp_pending` while being added.
    totp TEXT,
    totp_pending TEXT,
    -- The last time step whose code was used: each code works once.
    totp_step INTEGER NOT NULL DEFAULT 0,
    created INTEGER NOT NULL
);
-- Backup codes not used yet, as SHA-256 of the user and the code.
CREATE TABLE IF NOT EXISTS backup_codes (
    user INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    hash TEXT NOT NULL,
    PRIMARY KEY (user, hash)
);
CREATE TABLE IF NOT EXISTS tokens (
    hash TEXT PRIMARY KEY,
    user INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created INTEGER NOT NULL
);
-- Failed sign-ins by username, to slow down guessing.
CREATE TABLE IF NOT EXISTS failures (
    username TEXT PRIMARY KEY,
    count INTEGER NOT NULL,
    since INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS books (
    id TEXT PRIMARY KEY,
    key TEXT NOT NULL,
    title TEXT NOT NULL,
    author TEXT NOT NULL,
    work TEXT,
    cover INTEGER
);
CREATE TABLE IF NOT EXISTS progress (
    user INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    book TEXT NOT NULL REFERENCES books(id),
    progress REAL NOT NULL,
    finished INTEGER NOT NULL,
    updated INTEGER NOT NULL,
    PRIMARY KEY (user, book)
);
CREATE TABLE IF NOT EXISTS days (
    user INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    day TEXT NOT NULL,
    seconds INTEGER NOT NULL,
    PRIMARY KEY (user, day)
);
CREATE TABLE IF NOT EXISTS favorites (
    user INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    book TEXT NOT NULL REFERENCES books(id),
    rank INTEGER NOT NULL,
    note TEXT NOT NULL,
    PRIMARY KEY (user, book)
);
CREATE TABLE IF NOT EXISTS ratings (
    user INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    book TEXT NOT NULL REFERENCES books(id),
    stars INTEGER NOT NULL,
    review TEXT NOT NULL,
    updated INTEGER NOT NULL,
    PRIMARY KEY (user, book)
);
-- Both ways: (a, b) and (b, a).
CREATE TABLE IF NOT EXISTS friends (
    a INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    b INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    since INTEGER NOT NULL,
    PRIMARY KEY (a, b)
);
CREATE TABLE IF NOT EXISTS requests (
    asker INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    asked INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created INTEGER NOT NULL,
    PRIMARY KEY (asker, asked)
);
CREATE TABLE IF NOT EXISTS blocks (
    user INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    blocked INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    PRIMARY KEY (user, blocked)
);
CREATE TABLE IF NOT EXISTS reports (
    id INTEGER PRIMARY KEY,
    reporter INTEGER,
    reported INTEGER,
    reason TEXT NOT NULL,
    created INTEGER NOT NULL
);
-- `target` set: only that reader sees it (a recommendation).
CREATE TABLE IF NOT EXISTS events (
    id INTEGER PRIMARY KEY,
    user INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    book TEXT NOT NULL REFERENCES books(id),
    detail TEXT NOT NULL,
    target INTEGER REFERENCES users(id) ON DELETE CASCADE,
    at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS events_by_user ON events (user, at);
CREATE TABLE IF NOT EXISTS reading_groups (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    book TEXT NOT NULL REFERENCES books(id),
    owner INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    target REAL,
    target_day TEXT,
    created INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS members (
    grp INTEGER NOT NULL REFERENCES reading_groups(id) ON DELETE CASCADE,
    user INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    progress REAL NOT NULL DEFAULT 0,
    joined INTEGER NOT NULL,
    updated INTEGER NOT NULL,
    PRIMARY KEY (grp, user)
);
