//! What the server keeps, in one SQLite file, and every question asked of
//! it. Synchronous: the routes call it under a lock.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{Datelike, Duration, NaiveDate};
use colophon_connect_api::*;
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

use crate::Fail;

const SCHEMA: &str = "
PRAGMA foreign_keys = ON;
PRAGMA journal_mode = WAL;
CREATE TABLE IF NOT EXISTS users (
    id INTEGER PRIMARY KEY,
    username TEXT NOT NULL UNIQUE,
    display_name TEXT NOT NULL,
    bio TEXT NOT NULL DEFAULT '',
    avatar BLOB,
    password TEXT NOT NULL,
    public INTEGER NOT NULL DEFAULT 0,
    ranked INTEGER NOT NULL DEFAULT 0,
    plus INTEGER NOT NULL DEFAULT 0,
    created INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS tokens (
    hash TEXT PRIMARY KEY,
    user INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created INTEGER NOT NULL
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
";

#[derive(Debug)]
pub struct Store {
    db: Connection,
}

/// The signed-in reader.
#[derive(Debug, Clone, Copy)]
pub struct User(pub i64);

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn hash_token(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn db(e: rusqlite::Error) -> Fail {
    log::error!("database: {e}");
    Fail::new(500, "server", "Something went wrong on the server.")
}

fn trimmed(text: &str, most: usize) -> String {
    text.trim().chars().take(most).collect()
}

impl Store {
    pub fn open(path: &str) -> Result<Self, rusqlite::Error> {
        let db = Connection::open(path)?;
        db.execute_batch(SCHEMA)?;
        Ok(Self { db })
    }

    // Accounts.

    pub fn create_user(&self, form: &SignUp, password_hash: &str) -> Result<User, Fail> {
        let taken: bool = self
            .db
            .query_row("SELECT 1 FROM users WHERE username = ?1", [&form.username], |_| Ok(true))
            .optional()
            .map_err(db)?
            .is_some();
        if taken {
            return Err(Fail::new(409, "taken", "That username is taken."));
        }
        self.db
            .execute(
                "INSERT INTO users (username, display_name, password, created) VALUES (?1, ?2, ?3, ?4)",
                params![form.username, trimmed(&form.display_name, 60), password_hash, now()],
            )
            .map_err(db)?;
        Ok(User(self.db.last_insert_rowid()))
    }

    pub fn password_of(&self, username: &str) -> Result<Option<(User, String)>, Fail> {
        self.db
            .query_row("SELECT id, password FROM users WHERE username = ?1", [username], |r| {
                Ok((User(r.get(0)?), r.get(1)?))
            })
            .optional()
            .map_err(db)
    }

    pub fn password_of_user(&self, user: User) -> Result<String, Fail> {
        self.db.query_row("SELECT password FROM users WHERE id = ?1", [user.0], |r| r.get(0)).map_err(db)
    }

    pub fn new_token(&self, user: User, token: &str) -> Result<(), Fail> {
        self.db
            .execute(
                "INSERT INTO tokens (hash, user, created) VALUES (?1, ?2, ?3)",
                params![hash_token(token), user.0, now()],
            )
            .map_err(db)?;
        Ok(())
    }

    pub fn user_of_token(&self, token: &str) -> Result<Option<User>, Fail> {
        self.db
            .query_row("SELECT user FROM tokens WHERE hash = ?1", [hash_token(token)], |r| {
                Ok(User(r.get(0)?))
            })
            .optional()
            .map_err(db)
    }

    pub fn end_token(&self, token: &str) -> Result<(), Fail> {
        self.db.execute("DELETE FROM tokens WHERE hash = ?1", [hash_token(token)]).map_err(db)?;
        Ok(())
    }

    pub fn me(&self, user: User) -> Result<Me, Fail> {
        self.db
            .query_row(
                "SELECT username, display_name, bio, avatar IS NOT NULL, public, ranked, plus FROM users WHERE id = ?1",
                [user.0],
                |r| {
                    Ok(Me {
                        username: r.get(0)?,
                        display_name: r.get(1)?,
                        bio: r.get(2)?,
                        has_avatar: r.get(3)?,
                        public: r.get(4)?,
                        ranked: r.get(5)?,
                        plus: supporter(r.get(6)?),
                    })
                },
            )
            .map_err(db)
    }

    pub fn change_me(&self, user: User, change: &MeChange) -> Result<Me, Fail> {
        if let Some(name) = &change.display_name {
            let name = trimmed(name, 60);
            if name.is_empty() {
                return Err(Fail::new(400, "empty_name", "The name can't be empty."));
            }
            self.db
                .execute("UPDATE users SET display_name = ?1 WHERE id = ?2", params![name, user.0])
                .map_err(db)?;
        }
        if let Some(bio) = &change.bio {
            self.db
                .execute("UPDATE users SET bio = ?1 WHERE id = ?2", params![trimmed(bio, MAX_BIO), user.0])
                .map_err(db)?;
        }
        if let Some(public) = change.public {
            self.db
                .execute("UPDATE users SET public = ?1 WHERE id = ?2", params![public, user.0])
                .map_err(db)?;
        }
        if let Some(ranked) = change.ranked {
            self.db
                .execute("UPDATE users SET ranked = ?1 WHERE id = ?2", params![ranked, user.0])
                .map_err(db)?;
        }
        self.me(user)
    }

    pub fn set_avatar(&self, user: User, jpeg: &[u8]) -> Result<(), Fail> {
        self.db.execute("UPDATE users SET avatar = ?1 WHERE id = ?2", params![jpeg, user.0]).map_err(db)?;
        Ok(())
    }

    pub fn avatar(&self, viewer: User, username: &str) -> Result<Vec<u8>, Fail> {
        let other = self.user_named(viewer, username)?;
        self.db
            .query_row("SELECT avatar FROM users WHERE id = ?1", [other.0], |r| {
                r.get::<_, Option<Vec<u8>>>(0)
            })
            .map_err(db)?
            .ok_or_else(|| Fail::new(404, "not_found", "No picture."))
    }

    pub fn delete_user(&self, user: User) -> Result<(), Fail> {
        // Groups they own go with them; their other rows cascade.
        self.db.execute("DELETE FROM users WHERE id = ?1", [user.0]).map_err(db)?;
        self.db.execute("DELETE FROM books WHERE id NOT IN (SELECT book FROM progress UNION SELECT book FROM favorites UNION SELECT book FROM ratings UNION SELECT book FROM events UNION SELECT book FROM reading_groups)", []).map_err(db)?;
        Ok(())
    }

    // Books.

    fn keep_book(&self, book: &BookRef) -> Result<String, Fail> {
        let id = if book.id.is_empty() { format!("m:{}", book.key) } else { book.id.clone() };
        self.db
            .execute(
                "INSERT INTO books (id, key, title, author, work, cover) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(id) DO UPDATE SET cover = COALESCE(excluded.cover, cover)",
                params![
                    id,
                    trimmed(&book.key, 300),
                    trimmed(&book.title, 300),
                    trimmed(&book.author, 300),
                    book.work,
                    book.cover.map(|c| c as i64)
                ],
            )
            .map_err(db)?;
        Ok(id)
    }

    fn book(&self, id: &str) -> Result<BookRef, Fail> {
        self.db
            .query_row("SELECT id, key, title, author, work, cover FROM books WHERE id = ?1", [id], book_row)
            .map_err(db)
    }

    fn event(
        &self,
        user: User,
        kind: &str,
        book: &str,
        detail: &str,
        target: Option<User>,
    ) -> Result<(), Fail> {
        self.db
            .execute(
                "INSERT INTO events (user, kind, book, detail, target, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![user.0, kind, book, detail, target.map(|t| t.0), now()],
            )
            .map_err(db)?;
        Ok(())
    }

    // Sync.

    pub fn sync(&self, user: User, changes: &Sync) -> Result<Sync, Fail> {
        for p in &changes.progress {
            let id = self.keep_book(&p.book)?;
            let old: Option<(f32, bool, i64)> = self
                .db
                .query_row(
                    "SELECT progress, finished, updated FROM progress WHERE user = ?1 AND book = ?2",
                    params![user.0, id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .map_err(db)?;
            if old.is_some_and(|(_, _, updated)| updated >= p.updated) {
                continue;
            }
            self.db
                .execute(
                    "INSERT INTO progress (user, book, progress, finished, updated) VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(user, book) DO UPDATE SET progress = excluded.progress, finished = excluded.finished, updated = excluded.updated",
                    params![user.0, id, p.progress.clamp(0.0, 1.0), p.finished, p.updated],
                )
                .map_err(db)?;
            let was_started = old.is_some_and(|(progress, finished, _)| progress > 0.0 || finished);
            let was_finished = old.is_some_and(|(_, finished, _)| finished);
            if p.finished && !was_finished {
                self.event(user, "finished", &id, "", None)?;
            } else if !p.finished && p.progress > 0.0 && !was_started {
                self.event(user, "started", &id, "", None)?;
            }
        }
        for d in &changes.days {
            if NaiveDate::parse_from_str(&d.day, "%Y-%m-%d").is_err() {
                continue;
            }
            // The most a device saw for a day: syncing twice adds nothing.
            self.db
                .execute(
                    "INSERT INTO days (user, day, seconds) VALUES (?1, ?2, ?3)
                     ON CONFLICT(user, day) DO UPDATE SET seconds = MAX(seconds, excluded.seconds)",
                    params![user.0, d.day, d.seconds.min(86_400)],
                )
                .map_err(db)?;
        }
        Ok(Sync { progress: self.progress(user)?, days: self.days(user)? })
    }

    fn progress(&self, user: User) -> Result<Vec<Progress>, Fail> {
        let mut q = self
            .db
            .prepare(
                "SELECT b.id, b.key, b.title, b.author, b.work, b.cover, p.progress, p.finished, p.updated
                 FROM progress p JOIN books b ON b.id = p.book WHERE p.user = ?1 ORDER BY p.updated DESC",
            )
            .map_err(db)?;
        q.query_map([user.0], |r| {
            Ok(Progress { book: book_row(r)?, progress: r.get(6)?, finished: r.get(7)?, updated: r.get(8)? })
        })
        .map_err(db)?
        .collect::<Result<_, _>>()
        .map_err(db)
    }

    fn days(&self, user: User) -> Result<Vec<Day>, Fail> {
        let mut q =
            self.db.prepare("SELECT day, seconds FROM days WHERE user = ?1 ORDER BY day").map_err(db)?;
        q.query_map([user.0], |r| Ok(Day { day: r.get(0)?, seconds: r.get(1)? }))
            .map_err(db)?
            .collect::<Result<_, _>>()
            .map_err(db)
    }

    pub fn stats(&self, user: User, today: NaiveDate) -> Result<Stats, Fail> {
        let days: BTreeMap<NaiveDate, u32> = self
            .days(user)?
            .into_iter()
            .filter_map(|d| Some((NaiveDate::parse_from_str(&d.day, "%Y-%m-%d").ok()?, d.seconds)))
            .collect();
        let progress = self.progress(user)?;
        Ok(stats_of(&days, &progress, today))
    }

    // The profile.

    pub fn set_favorites(&self, user: User, favorites: &[Favorite]) -> Result<(), Fail> {
        let before: HashSet<String> = self.favorite_ids(user)?;
        self.db.execute("DELETE FROM favorites WHERE user = ?1", [user.0]).map_err(db)?;
        for (rank, f) in favorites.iter().take(MAX_FAVORITES).enumerate() {
            let id = self.keep_book(&f.book)?;
            self.db
                .execute(
                    "INSERT OR REPLACE INTO favorites (user, book, rank, note) VALUES (?1, ?2, ?3, ?4)",
                    params![user.0, id, rank as i64, trimmed(&f.note, MAX_NOTE)],
                )
                .map_err(db)?;
            if !before.contains(&id) {
                self.event(user, "favorited", &id, "", None)?;
            }
        }
        Ok(())
    }

    fn favorite_ids(&self, user: User) -> Result<HashSet<String>, Fail> {
        let mut q = self.db.prepare("SELECT book FROM favorites WHERE user = ?1").map_err(db)?;
        q.query_map([user.0], |r| r.get(0)).map_err(db)?.collect::<Result<_, _>>().map_err(db)
    }

    fn favorites(&self, user: User) -> Result<Vec<Favorite>, Fail> {
        let mut q = self
            .db
            .prepare(
                "SELECT b.id, b.key, b.title, b.author, b.work, b.cover, f.note
                 FROM favorites f JOIN books b ON b.id = f.book WHERE f.user = ?1 ORDER BY f.rank",
            )
            .map_err(db)?;
        q.query_map([user.0], |r| Ok(Favorite { book: book_row(r)?, note: r.get(6)? }))
            .map_err(db)?
            .collect::<Result<_, _>>()
            .map_err(db)
    }

    pub fn rate(&self, user: User, rating: &Rating) -> Result<(), Fail> {
        if !(1..=5).contains(&rating.stars) {
            return Err(Fail::new(400, "stars", "From 1 to 5 stars."));
        }
        let id = self.keep_book(&rating.book)?;
        let old: Option<u8> = self
            .db
            .query_row("SELECT stars FROM ratings WHERE user = ?1 AND book = ?2", params![user.0, id], |r| {
                r.get(0)
            })
            .optional()
            .map_err(db)?;
        self.db
            .execute(
                "INSERT INTO ratings (user, book, stars, review, updated) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(user, book) DO UPDATE SET stars = excluded.stars, review = excluded.review, updated = excluded.updated",
                params![user.0, id, rating.stars, trimmed(&rating.review, MAX_REVIEW), now()],
            )
            .map_err(db)?;
        if old != Some(rating.stars) {
            self.event(user, "rated", &id, &rating.stars.to_string(), None)?;
        }
        Ok(())
    }

    pub fn unrate(&self, user: User, book: &str) -> Result<(), Fail> {
        self.db
            .execute("DELETE FROM ratings WHERE user = ?1 AND book = ?2", params![user.0, book])
            .map_err(db)?;
        Ok(())
    }

    fn ratings(&self, user: User) -> Result<Vec<Rating>, Fail> {
        let mut q = self
            .db
            .prepare(
                "SELECT b.id, b.key, b.title, b.author, b.work, b.cover, r.stars, r.review
                 FROM ratings r JOIN books b ON b.id = r.book WHERE r.user = ?1 ORDER BY r.updated DESC",
            )
            .map_err(db)?;
        q.query_map([user.0], |r| Ok(Rating { book: book_row(r)?, stars: r.get(6)?, review: r.get(7)? }))
            .map_err(db)?
            .collect::<Result<_, _>>()
            .map_err(db)
    }

    fn person(&self, user: User) -> Result<Person, Fail> {
        self.db
            .query_row(
                "SELECT username, display_name, avatar IS NOT NULL, plus FROM users WHERE id = ?1",
                [user.0],
                person_row,
            )
            .map_err(db)
    }

    /// Another reader by name, unless one blocked the other.
    fn user_named(&self, viewer: User, username: &str) -> Result<User, Fail> {
        let other: Option<User> = self
            .db
            .query_row("SELECT id FROM users WHERE username = ?1", [username], |r| Ok(User(r.get(0)?)))
            .optional()
            .map_err(db)?;
        match other {
            Some(other) if other.0 == viewer.0 || !self.blocked_either(viewer, other)? => Ok(other),
            _ => Err(Fail::new(404, "not_found", "There's no reader with that name.")),
        }
    }

    fn blocked_either(&self, a: User, b: User) -> Result<bool, Fail> {
        self.db
            .query_row(
                "SELECT 1 FROM blocks WHERE (user = ?1 AND blocked = ?2) OR (user = ?2 AND blocked = ?1)",
                params![a.0, b.0],
                |_| Ok(()),
            )
            .optional()
            .map_err(db)
            .map(|r| r.is_some())
    }

    fn relation(&self, me: User, other: User) -> Result<Relation, Fail> {
        if me.0 == other.0 {
            return Ok(Relation::Me);
        }
        let exists = |sql: &str, a: i64, b: i64| -> Result<bool, Fail> {
            self.db.query_row(sql, params![a, b], |_| Ok(())).optional().map_err(db).map(|r| r.is_some())
        };
        if exists("SELECT 1 FROM friends WHERE a = ?1 AND b = ?2", me.0, other.0)? {
            Ok(Relation::Friend)
        } else if exists("SELECT 1 FROM requests WHERE asker = ?1 AND asked = ?2", me.0, other.0)? {
            Ok(Relation::Asked)
        } else if exists("SELECT 1 FROM requests WHERE asker = ?1 AND asked = ?2", other.0, me.0)? {
            Ok(Relation::AskedMe)
        } else {
            Ok(Relation::None)
        }
    }

    pub fn profile(&self, viewer: User, username: &str) -> Result<Profile, Fail> {
        let other = self.user_named(viewer, username)?;
        let relation = self.relation(viewer, other)?;
        let (bio, public, ranked): (String, bool, bool) = self
            .db
            .query_row("SELECT bio, public, ranked FROM users WHERE id = ?1", [other.0], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .map_err(db)?;
        let visible = public || matches!(relation, Relation::Me | Relation::Friend);
        let person = self.person(other)?;
        if !visible {
            return Ok(Profile { person, relation, ..Profile::default() });
        }
        let progress = self.progress(other)?;
        Ok(Profile {
            person,
            bio,
            relation,
            visible,
            ranked,
            favorites: self.favorites(other)?,
            reading: progress
                .iter()
                .filter(|p| !p.finished && p.progress > 0.0)
                .take(6)
                .map(|p| Reading { book: p.book.clone(), progress: p.progress })
                .collect(),
            finished: progress.iter().filter(|p| p.finished).count() as u32,
            ratings: self.ratings(other)?.into_iter().take(20).collect(),
        })
    }

    pub fn find_people(&self, viewer: User, query: &str) -> Result<Vec<Person>, Fail> {
        let query = query.trim().to_lowercase();
        if query.len() < 2 {
            return Ok(Vec::new());
        }
        let like = format!("{}%", query.replace(['%', '_'], ""));
        let mut q = self
            .db
            .prepare(
                "SELECT username, display_name, avatar IS NOT NULL, plus FROM users u
                 WHERE (username LIKE ?1 OR lower(display_name) LIKE ?1) AND id != ?2
                 AND NOT EXISTS (SELECT 1 FROM blocks WHERE (user = ?2 AND blocked = u.id) OR (user = u.id AND blocked = ?2))
                 ORDER BY username LIMIT 20",
            )
            .map_err(db)?;
        q.query_map(params![like, viewer.0], person_row).map_err(db)?.collect::<Result<_, _>>().map_err(db)
    }

    // Friends.

    pub fn befriend(&self, me: User, username: &str) -> Result<Relation, Fail> {
        let other = self.user_named(me, username)?;
        match self.relation(me, other)? {
            Relation::Me => Err(Fail::new(400, "self", "That's you.")),
            Relation::Friend => Ok(Relation::Friend),
            Relation::AskedMe => {
                let t = now();
                self.db
                    .execute("DELETE FROM requests WHERE asker = ?1 AND asked = ?2", params![other.0, me.0])
                    .map_err(db)?;
                self.db
                    .execute(
                        "INSERT OR IGNORE INTO friends (a, b, since) VALUES (?1, ?2, ?3)",
                        params![me.0, other.0, t],
                    )
                    .map_err(db)?;
                self.db
                    .execute(
                        "INSERT OR IGNORE INTO friends (a, b, since) VALUES (?1, ?2, ?3)",
                        params![other.0, me.0, t],
                    )
                    .map_err(db)?;
                Ok(Relation::Friend)
            }
            Relation::Asked | Relation::None => {
                self.db
                    .execute(
                        "INSERT OR IGNORE INTO requests (asker, asked, created) VALUES (?1, ?2, ?3)",
                        params![me.0, other.0, now()],
                    )
                    .map_err(db)?;
                Ok(Relation::Asked)
            }
        }
    }

    pub fn unfriend(&self, me: User, username: &str) -> Result<(), Fail> {
        let other = self.user_named(me, username)?;
        self.part(me, other)
    }

    fn part(&self, me: User, other: User) -> Result<(), Fail> {
        self.db
            .execute(
                "DELETE FROM friends WHERE (a = ?1 AND b = ?2) OR (a = ?2 AND b = ?1)",
                params![me.0, other.0],
            )
            .map_err(db)?;
        self.db
            .execute(
                "DELETE FROM requests WHERE (asker = ?1 AND asked = ?2) OR (asker = ?2 AND asked = ?1)",
                params![me.0, other.0],
            )
            .map_err(db)?;
        Ok(())
    }

    pub fn block(&self, me: User, username: &str) -> Result<(), Fail> {
        let other = self.user_named(me, username)?;
        if other.0 == me.0 {
            return Err(Fail::new(400, "self", "That's you."));
        }
        self.part(me, other)?;
        self.db
            .execute("INSERT OR IGNORE INTO blocks (user, blocked) VALUES (?1, ?2)", params![me.0, other.0])
            .map_err(db)?;
        // Out of each other's groups.
        self.db
            .execute(
                "DELETE FROM members WHERE user = ?2 AND grp IN (SELECT id FROM reading_groups WHERE owner = ?1)",
                params![me.0, other.0],
            )
            .map_err(db)?;
        Ok(())
    }

    pub fn unblock(&self, me: User, username: &str) -> Result<(), Fail> {
        self.db
            .execute(
                "DELETE FROM blocks WHERE user = ?1 AND blocked = (SELECT id FROM users WHERE username = ?2)",
                params![me.0, username],
            )
            .map_err(db)?;
        Ok(())
    }

    pub fn report(&self, me: User, report: &Report) -> Result<(), Fail> {
        let other = self.user_named(me, &report.username)?;
        self.db
            .execute(
                "INSERT INTO reports (reporter, reported, reason, created) VALUES (?1, ?2, ?3, ?4)",
                params![me.0, other.0, trimmed(&report.reason, 2000), now()],
            )
            .map_err(db)?;
        log::warn!("report about {}: {}", report.username, report.reason);
        Ok(())
    }

    fn friend_ids(&self, me: User) -> Result<Vec<User>, Fail> {
        let mut q = self.db.prepare("SELECT b FROM friends WHERE a = ?1").map_err(db)?;
        q.query_map([me.0], |r| Ok(User(r.get(0)?))).map_err(db)?.collect::<Result<_, _>>().map_err(db)
    }

    pub fn friends(&self, me: User) -> Result<Friends, Fail> {
        let mut friends = Vec::new();
        for f in self.friend_ids(me)? {
            let reading = self
                .progress(f)?
                .into_iter()
                .find(|p| !p.finished && p.progress > 0.0)
                .map(|p| Reading { book: p.book, progress: p.progress });
            friends.push(Friend { person: self.person(f)?, reading });
        }
        friends.sort_by_key(|f| f.person.display_name.to_lowercase());
        let people = |sql: &str| -> Result<Vec<Person>, Fail> {
            let mut q = self.db.prepare(sql).map_err(db)?;
            q.query_map([me.0], person_row).map_err(db)?.collect::<Result<_, _>>().map_err(db)
        };
        Ok(Friends {
            friends,
            incoming: people(
                "SELECT u.username, u.display_name, u.avatar IS NOT NULL, u.plus FROM requests r JOIN users u ON u.id = r.asker WHERE r.asked = ?1 ORDER BY r.created DESC",
            )?,
            outgoing: people(
                "SELECT u.username, u.display_name, u.avatar IS NOT NULL, u.plus FROM requests r JOIN users u ON u.id = r.asked WHERE r.asker = ?1 ORDER BY r.created DESC",
            )?,
        })
    }

    pub fn feed(&self, me: User) -> Result<Vec<Event>, Fail> {
        let mut q = self
            .db
            .prepare(
                "SELECT u.username, u.display_name, u.avatar IS NOT NULL, u.plus, e.kind,
                        b.id, b.key, b.title, b.author, b.work, b.cover, e.detail, e.at,
                        CASE WHEN e.kind = 'rated' THEN COALESCE(r.review, '') ELSE '' END
                 FROM events e JOIN users u ON u.id = e.user JOIN books b ON b.id = e.book
                 LEFT JOIN ratings r ON r.user = e.user AND r.book = e.book
                 WHERE e.user IN (SELECT b FROM friends WHERE a = ?1) AND (e.target IS NULL OR e.target = ?1)
                 ORDER BY e.at DESC, e.id DESC LIMIT 100",
            )
            .map_err(db)?;
        let rows = q
            .query_map([me.0], |r| {
                let kind: String = r.get(4)?;
                Ok((
                    Person {
                        username: r.get(0)?,
                        display_name: r.get(1)?,
                        has_avatar: r.get(2)?,
                        plus: supporter(r.get(3)?),
                    },
                    kind,
                    BookRef {
                        id: r.get(5)?,
                        key: r.get(6)?,
                        title: r.get(7)?,
                        author: r.get(8)?,
                        work: r.get(9)?,
                        cover: r.get::<_, Option<i64>>(10)?.map(|c| c as u64),
                    },
                    r.get::<_, String>(11)?,
                    r.get::<_, i64>(12)?,
                    r.get::<_, String>(13)?,
                ))
            })
            .map_err(db)?;
        let mut events = Vec::new();
        for row in rows {
            let (person, kind, book, detail, at, review) = row.map_err(db)?;
            let kind = match kind.as_str() {
                "started" => EventKind::Started,
                "finished" => EventKind::Finished,
                "rated" => EventKind::Rated,
                "favorited" => EventKind::Favorited,
                "recommended" => EventKind::Recommended,
                "grouped" => EventKind::Grouped,
                _ => continue,
            };
            events.push(Event { person, kind, book, detail, at, review });
        }
        Ok(events)
    }

    pub fn recommend(&self, me: User, recommend: &Recommend) -> Result<(), Fail> {
        let other = self.user_named(me, &recommend.to)?;
        if self.relation(me, other)? != Relation::Friend {
            return Err(Fail::new(403, "not_friends", "You can recommend books to friends."));
        }
        let id = self.keep_book(&recommend.book)?;
        self.event(me, "recommended", &id, &trimmed(&recommend.note, MAX_NOTE), Some(other))
    }

    pub fn compare(&self, me: User, username: &str) -> Result<Vec<Shared>, Fail> {
        let other = self.user_named(me, username)?;
        if self.relation(me, other)? != Relation::Friend {
            return Err(Fail::new(403, "not_friends", "You can compare with friends."));
        }
        let theirs: HashMap<String, (f32, BookRef)> = self
            .progress(other)?
            .into_iter()
            .flat_map(|p| {
                let value = (p.progress, p.book.clone());
                [(p.book.id.clone(), value.clone()), (format!("k:{}", p.book.key), value)]
            })
            .collect();
        let my_stars: HashMap<String, u8> =
            self.ratings(me)?.into_iter().map(|r| (r.book.id, r.stars)).collect();
        let their_stars: HashMap<String, u8> =
            self.ratings(other)?.into_iter().map(|r| (r.book.id, r.stars)).collect();
        let mut shared = Vec::new();
        for p in self.progress(me)? {
            let found = theirs.get(&p.book.id).or_else(|| theirs.get(&format!("k:{}", p.book.key)));
            if let Some((progress, their_book)) = found {
                shared.push(Shared {
                    my_stars: my_stars.get(&p.book.id).copied(),
                    their_stars: their_stars.get(&their_book.id).copied(),
                    book: p.book,
                    mine: p.progress,
                    theirs: *progress,
                });
            }
        }
        Ok(shared)
    }

    // Reading together.

    pub fn new_group(&self, me: User, group: &NewGroup) -> Result<Group, Fail> {
        let name = trimmed(&group.name, 80);
        if name.is_empty() {
            return Err(Fail::new(400, "empty_name", "The group needs a name."));
        }
        // Friends only, all checked before anything is kept.
        let mut invited = Vec::new();
        for username in group.invite.iter().take(20) {
            let other = self.user_named(me, username)?;
            if self.relation(me, other)? != Relation::Friend {
                return Err(Fail::new(403, "not_friends", "You can invite friends."));
            }
            invited.push(other);
        }
        let book = self.keep_book(&group.book)?;
        let t = now();
        self.db
            .execute(
                "INSERT INTO reading_groups (name, book, owner, created) VALUES (?1, ?2, ?3, ?4)",
                params![name, book, me.0, t],
            )
            .map_err(db)?;
        let id = self.db.last_insert_rowid();
        self.db
            .execute(
                "INSERT INTO members (grp, user, joined, updated) VALUES (?1, ?2, 1, ?3)",
                params![id, me.0, t],
            )
            .map_err(db)?;
        for other in invited {
            self.db
                .execute(
                    "INSERT OR IGNORE INTO members (grp, user, joined, updated) VALUES (?1, ?2, 0, ?3)",
                    params![id, other.0, t],
                )
                .map_err(db)?;
        }
        self.event(me, "grouped", &book, &name, None)?;
        self.group(me, id)
    }

    fn member(&self, me: User, id: i64) -> Result<bool, Fail> {
        self.db
            .query_row("SELECT joined FROM members WHERE grp = ?1 AND user = ?2", params![id, me.0], |r| {
                r.get(0)
            })
            .optional()
            .map_err(db)?
            .ok_or_else(|| Fail::new(404, "not_found", "There's no such group."))
    }

    pub fn group(&self, me: User, id: i64) -> Result<Group, Fail> {
        let joined = self.member(me, id)?;
        let (name, book, owner, target, target_day): (String, String, i64, Option<f32>, Option<String>) =
            self.db
                .query_row(
                    "SELECT name, book, owner, target, target_day FROM reading_groups WHERE id = ?1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .map_err(db)?;
        let mut q = self
            .db
            .prepare(
                "SELECT u.username, u.display_name, u.avatar IS NOT NULL, u.plus, m.progress, m.joined, m.updated
                 FROM members m JOIN users u ON u.id = m.user WHERE m.grp = ?1 ORDER BY m.joined DESC, m.progress DESC",
            )
            .map_err(db)?;
        let members = q
            .query_map([id], |r| {
                Ok(Member {
                    person: person_row(r)?,
                    progress: r.get(4)?,
                    joined: r.get(5)?,
                    updated: r.get(6)?,
                })
            })
            .map_err(db)?
            .collect::<Result<_, _>>()
            .map_err(db)?;
        Ok(Group {
            id,
            name,
            book: self.book(&book)?,
            owner: self.person(User(owner))?.username,
            members,
            target,
            target_day,
            joined,
        })
    }

    pub fn groups(&self, me: User) -> Result<Vec<Group>, Fail> {
        let mut q =
            self.db.prepare("SELECT grp FROM members WHERE user = ?1 ORDER BY updated DESC").map_err(db)?;
        let ids: Vec<i64> =
            q.query_map([me.0], |r| r.get(0)).map_err(db)?.collect::<Result<_, _>>().map_err(db)?;
        ids.into_iter().map(|id| self.group(me, id)).collect()
    }

    pub fn join_group(&self, me: User, id: i64) -> Result<Group, Fail> {
        self.member(me, id)?;
        self.db
            .execute(
                "UPDATE members SET joined = 1, updated = ?3 WHERE grp = ?1 AND user = ?2",
                params![id, me.0, now()],
            )
            .map_err(db)?;
        self.group(me, id)
    }

    pub fn leave_group(&self, me: User, id: i64) -> Result<(), Fail> {
        self.member(me, id)?;
        self.db.execute("DELETE FROM members WHERE grp = ?1 AND user = ?2", params![id, me.0]).map_err(db)?;
        // The last one out closes it.
        self.db
            .execute("DELETE FROM reading_groups WHERE id = ?1 AND NOT EXISTS (SELECT 1 FROM members WHERE grp = ?1)", [id])
            .map_err(db)?;
        Ok(())
    }

    pub fn group_progress(&self, me: User, id: i64, progress: f32) -> Result<Group, Fail> {
        self.member(me, id)?;
        self.db
            .execute(
                "UPDATE members SET progress = ?3, joined = 1, updated = ?4 WHERE grp = ?1 AND user = ?2",
                params![id, me.0, progress.clamp(0.0, 1.0), now()],
            )
            .map_err(db)?;
        self.group(me, id)
    }

    pub fn group_target(&self, me: User, id: i64, target: &GroupTarget) -> Result<Group, Fail> {
        self.member(me, id)?;
        let day = target.target_day.as_deref().filter(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").is_ok());
        self.db
            .execute(
                "UPDATE reading_groups SET target = ?2, target_day = ?3 WHERE id = ?1",
                params![id, target.target.map(|t| t.clamp(0.0, 1.0)), day],
            )
            .map_err(db)?;
        self.group(me, id)
    }

    // Recommendations.

    pub fn signals(&self, me: User) -> Result<Signals, Fail> {
        let mut mine: HashMap<String, Signal> = HashMap::new();
        let add = |map: &mut HashMap<String, Signal>, book: BookRef, weight: f32, by: Option<String>| {
            let entry = map.entry(book.id.clone()).or_insert(Signal { book, weight: 0.0, by });
            entry.weight += weight;
        };
        for f in self.favorites(me)? {
            add(&mut mine, f.book, 5.0, None);
        }
        let mut disliked = HashSet::new();
        for r in self.ratings(me)? {
            match r.stars {
                5 => add(&mut mine, r.book, 4.0, None),
                4 => add(&mut mine, r.book, 3.0, None),
                3 => add(&mut mine, r.book, 1.0, None),
                _ => {
                    disliked.insert(r.book.id);
                }
            }
        }
        let progress = self.progress(me)?;
        let known: Vec<String> =
            progress.iter().flat_map(|p| [p.book.id.clone(), p.book.key.clone()]).collect();
        for p in progress {
            if disliked.contains(&p.book.id) {
                continue;
            }
            add(&mut mine, p.book, if p.finished { 2.0 } else { 1.0 }, None);
        }
        let mut friends: HashMap<String, Signal> = HashMap::new();
        for f in self.friend_ids(me)? {
            let name = self.person(f)?.username;
            for fav in self.favorites(f)? {
                add(&mut friends, fav.book, 3.0, Some(name.clone()));
            }
            for r in self.ratings(f)?.into_iter().filter(|r| r.stars >= 4) {
                add(&mut friends, r.book, f32::from(r.stars) - 2.0, Some(name.clone()));
            }
        }
        // What friends recommended to the reader counts most.
        for e in self.feed(me)?.into_iter().filter(|e| e.kind == EventKind::Recommended) {
            add(&mut friends, e.book, 6.0, Some(e.person.username));
        }
        // Nothing the reader has read already.
        let known_ids: HashSet<&String> = known.iter().collect();
        friends.retain(|id, signal| !known_ids.contains(id) && !known_ids.contains(&signal.book.key));
        let sorted = |map: HashMap<String, Signal>| {
            let mut list: Vec<Signal> = map.into_values().collect();
            list.sort_by(|a, b| b.weight.total_cmp(&a.weight).then_with(|| a.book.id.cmp(&b.book.id)));
            list.truncate(40);
            list
        };
        Ok(Signals { mine: sorted(mine), friends: sorted(friends), known })
    }

    pub fn export(&self, me: User) -> Result<Export, Fail> {
        Ok(Export {
            me: self.me(me)?,
            progress: self.progress(me)?,
            days: self.days(me)?,
            favorites: self.favorites(me)?,
            ratings: self.ratings(me)?,
            friends: self.friends(me)?.friends.into_iter().map(|f| f.person).collect(),
            groups: self.groups(me)?,
        })
    }
}

fn book_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<BookRef> {
    Ok(BookRef {
        id: r.get(0)?,
        key: r.get(1)?,
        title: r.get(2)?,
        author: r.get(3)?,
        work: r.get(4)?,
        cover: r.get::<_, Option<i64>>(5)?.map(|c| c as u64),
    })
}

fn person_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Person> {
    Ok(Person {
        username: r.get(0)?,
        display_name: r.get(1)?,
        has_avatar: r.get(2)?,
        plus: supporter(r.get(3)?),
    })
}

/// The statistics from the days read and the books' progress, as of
/// `today` in the reader's own time.
pub fn stats_of(days: &BTreeMap<NaiveDate, u32>, progress: &[Progress], today: NaiveDate) -> Stats {
    let monday = today - Duration::days(i64::from(today.weekday().num_days_from_monday()));
    let mut week = [0u32; 7];
    for (i, slot) in week.iter_mut().enumerate() {
        *slot = days.get(&(monday + Duration::days(i as i64))).copied().unwrap_or(0);
    }
    let last_week_seconds =
        (1..=7).map(|i| u64::from(days.get(&(monday - Duration::days(i))).copied().unwrap_or(0))).sum();
    let read = |d: NaiveDate| days.get(&d).is_some_and(|s| *s > 0);
    // Today not read yet keeps yesterday's streak.
    let mut day = if read(today) { today } else { today - Duration::days(1) };
    let mut streak = 0;
    while read(day) {
        streak += 1;
        day -= Duration::days(1);
    }
    let mut best_streak = 0;
    let mut run = 0;
    let mut previous: Option<NaiveDate> = None;
    for (d, s) in days {
        if *s == 0 {
            continue;
        }
        run = if previous.is_some_and(|p| *d - p == Duration::days(1)) { run + 1 } else { 1 };
        best_streak = best_streak.max(run);
        previous = Some(*d);
    }
    let month: u64 =
        (0..30).map(|i| u64::from(days.get(&(today - Duration::days(i))).copied().unwrap_or(0))).sum();
    let mut by_year: BTreeMap<i32, u32> = BTreeMap::new();
    for p in progress.iter().filter(|p| p.finished) {
        let year = chrono::DateTime::from_timestamp(p.updated, 0).map_or(today.year(), |t| t.year());
        *by_year.entry(year).or_default() += 1;
    }
    let best_day = days
        .iter()
        .max_by_key(|(_, s)| **s)
        .filter(|(_, s)| **s > 0)
        .map(|(d, s)| Day { day: d.format("%Y-%m-%d").to_string(), seconds: *s });
    Stats {
        total_seconds: days.values().map(|s| u64::from(*s)).sum(),
        week,
        last_week_seconds,
        streak,
        best_streak,
        daily_minutes: month as f32 / 30.0 / 60.0,
        started: progress.iter().filter(|p| p.progress > 0.0 || p.finished).count() as u32,
        finished: progress.iter().filter(|p| p.finished).count() as u32,
        finished_this_year: by_year.get(&today.year()).copied().unwrap_or(0),
        by_year: by_year.into_iter().collect(),
        best_day,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn streaks_count_days_in_a_row_up_to_yesterday() {
        let days: BTreeMap<NaiveDate, u32> = [
            ("2026-12-07", 600),
            ("2026-12-09", 60),
            ("2026-12-10", 120),
            ("2026-12-11", 1800),
            ("2026-12-12", 300),
        ]
        .into_iter()
        .map(|(d, s)| (day(d), s))
        .collect();
        // Sunday the 13th, nothing read yet today.
        let stats = stats_of(&days, &[], day("2026-12-13"));
        assert_eq!(stats.streak, 4);
        assert_eq!(stats.best_streak, 4);
        assert_eq!(stats.week, [600, 0, 60, 120, 1800, 300, 0]);
        assert_eq!(stats.total_seconds, 2880);
        assert_eq!(stats.best_day.unwrap().day, "2026-12-11");
        // Monday: last week is the one before.
        let monday = stats_of(&days, &[], day("2026-12-14"));
        assert_eq!(monday.last_week_seconds, 2880);
        assert_eq!(monday.streak, 0);
    }
}
