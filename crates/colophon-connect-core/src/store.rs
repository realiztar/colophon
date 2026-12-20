//! What Connect keeps, and every question asked of it, over any [`Db`].
//!
//! Each call goes to the database as few times as it can: on Cloudflare
//! every query is a trip to D1, and a request may make only so many.

use std::collections::{BTreeMap, HashMap, HashSet};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use chrono::{Datelike, Duration, NaiveDate};
use colophon_connect_api::*;
use serde::Deserialize;
use serde_json::json;

use crate::db::{Db, Statement, Value, all, first, flag};
use crate::{Fail, Host, hex, params, sha256};

/// The signed-in reader.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct User(pub i64);

/// The rules over a database, with the host's clock and random bytes.
#[derive(Debug)]
pub struct Store<'a, D, H> {
    db: &'a D,
    host: &'a H,
}

fn trimmed(text: &str, most: usize) -> String {
    text.trim().chars().take(most).collect()
}

fn valid_day(day: &str) -> bool {
    NaiveDate::parse_from_str(day, "%Y-%m-%d").is_ok()
}

/// The book's id: its own, or one made from its key.
fn book_id(book: &BookRef) -> String {
    if book.id.is_empty() { format!("m:{}", book.key) } else { book.id.clone() }
}

/// Keeps a book, or adds its cover to the one kept.
fn keep_book(book: &BookRef) -> (String, Statement) {
    let id = book_id(book);
    let statement = Statement::new(
        "INSERT INTO books (id, key, title, author, work, cover) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(id) DO UPDATE SET cover = COALESCE(excluded.cover, cover)",
        params![
            id.as_str(),
            trimmed(&book.key, 300),
            trimmed(&book.title, 300),
            trimmed(&book.author, 300),
            book.work.clone(),
            book.cover.map(|c| c as i64)
        ],
    );
    (id, statement)
}

/// Keeps many books, or adds their covers, in one statement.
fn keep_books(books: &[&BookRef]) -> Statement {
    let rows = books
        .iter()
        .map(|b| {
            json!({
                "id": book_id(b),
                "key": trimmed(&b.key, 300),
                "title": trimmed(&b.title, 300),
                "author": trimmed(&b.author, 300),
                "work": b.work,
                "cover": b.cover.map(|c| c as i64),
            })
        })
        .collect();
    Statement::new(
        "INSERT INTO books (id, key, title, author, work, cover)
         SELECT json_extract(j.value, '$.id'), json_extract(j.value, '$.key'), json_extract(j.value, '$.title'),
                json_extract(j.value, '$.author'), json_extract(j.value, '$.work'), json_extract(j.value, '$.cover')
         FROM json_each(?1) AS j WHERE true ORDER BY j.key
         ON CONFLICT(id) DO UPDATE SET cover = COALESCE(excluded.cover, cover)",
        params![array(rows)],
    )
}

/// Rows for `json_each`, as one text parameter.
fn array(rows: Vec<serde_json::Value>) -> String {
    serde_json::Value::Array(rows).to_string()
}

// Rows. Columns are named for these fields; `flag` reads SQLite's 0 and 1.

#[derive(Deserialize)]
struct BookRow {
    id: String,
    key: String,
    title: String,
    author: String,
    work: Option<String>,
    cover: Option<i64>,
}

impl From<BookRow> for BookRef {
    fn from(r: BookRow) -> Self {
        BookRef {
            id: r.id,
            key: r.key,
            title: r.title,
            author: r.author,
            work: r.work,
            cover: r.cover.map(|c| c as u64),
        }
    }
}

const BOOK: &str = "b.id, b.key, b.title, b.author, b.work, b.cover";
const PERSON: &str = "u.username, u.display_name, u.avatar IS NOT NULL AS has_avatar, u.plus";

#[derive(Deserialize)]
struct PersonRow {
    username: String,
    display_name: String,
    #[serde(deserialize_with = "flag")]
    has_avatar: bool,
    #[serde(deserialize_with = "flag")]
    plus: bool,
}

impl From<PersonRow> for Person {
    fn from(r: PersonRow) -> Self {
        Person {
            username: r.username,
            display_name: r.display_name,
            has_avatar: r.has_avatar,
            plus: supporter(r.plus),
        }
    }
}

#[derive(Deserialize)]
struct ProgressRow {
    #[serde(flatten)]
    book: BookRow,
    progress: f32,
    #[serde(deserialize_with = "flag")]
    finished: bool,
    updated: i64,
}

#[derive(Deserialize)]
struct FavoriteRow {
    #[serde(flatten)]
    book: BookRow,
    note: String,
}

#[derive(Deserialize)]
struct RatingRow {
    #[serde(flatten)]
    book: BookRow,
    stars: u8,
    review: String,
}

impl<'a, D: Db, H: Host> Store<'a, D, H> {
    pub fn new(db: &'a D, host: &'a H) -> Self {
        Self { db, host }
    }

    fn now(&self) -> i64 {
        self.host.now()
    }

    async fn one<T: serde::de::DeserializeOwned>(
        &self,
        sql: &str,
        params: Vec<Value>,
    ) -> Result<Option<T>, Fail> {
        Ok(first(self.db, sql, &params).await?)
    }

    async fn many<T: serde::de::DeserializeOwned>(
        &self,
        sql: &str,
        params: Vec<Value>,
    ) -> Result<Vec<T>, Fail> {
        Ok(all(self.db, sql, &params).await?)
    }

    async fn run(&self, sql: &str, params: Vec<Value>) -> Result<(), Fail> {
        self.db.run(sql, &params).await?;
        Ok(())
    }

    async fn exists(&self, sql: &str, params: Vec<Value>) -> Result<bool, Fail> {
        Ok(!self.db.query(sql, &params).await?.is_empty())
    }

    /// An insert, and the new row's id.
    async fn insert(&self, sql: &str, params: Vec<Value>) -> Result<i64, Fail> {
        Ok(self.db.run(sql, &params).await?.last_id)
    }

    async fn batch(&self, statements: &[Statement]) -> Result<(), Fail> {
        if !statements.is_empty() {
            self.db.batch(statements).await?;
        }
        Ok(())
    }

    /// Random bytes from the host, in hex.
    fn random_hex(&self, len: usize) -> String {
        let mut bytes = vec![0u8; len];
        self.host.random(&mut bytes);
        hex(&bytes)
    }

    // Accounts.

    /// A new account with the stretched password `key`, kept as a salted
    /// SHA-256 of it, and its first backup codes.
    pub async fn create_user(&self, form: &SignUp) -> Result<(User, Vec<String>), Fail> {
        if self.exists("SELECT 1 FROM users WHERE username = ?1", params![&form.username]).await? {
            return Err(Fail::new(409, "taken", "That username is taken."));
        }
        let salt = self.random_hex(16);
        let secret = secret_of(&salt, &form.key);
        let id = self
            .insert(
                "INSERT INTO users (username, display_name, salt, secret, created) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![&form.username, trimmed(&form.display_name, 60), salt, secret, self.now()],
            )
            .await?;
        let user = User(id);
        let codes = self.new_backup_codes(user).await?;
        Ok((user, codes))
    }

    /// Whether `key` is the reader's, compared in constant time.
    pub async fn key_matches(&self, user: User, key: &str) -> Result<bool, Fail> {
        #[derive(Deserialize)]
        struct Kept {
            salt: String,
            secret: String,
        }
        let kept = self.one::<Kept>("SELECT salt, secret FROM users WHERE id = ?1", params![user.0]).await?;
        Ok(kept.is_some_and(|k| same(&secret_of(&k.salt, key), &k.secret)))
    }

    /// Refuses a username tried too many times lately, whoever asks.
    async fn not_too_many(&self, username: &str) -> Result<(), Fail> {
        #[derive(Deserialize)]
        struct Failures {
            count: u32,
            since: i64,
        }
        let failures = self
            .one::<Failures>("SELECT count, since FROM failures WHERE username = ?1", params![username])
            .await?;
        if failures.is_some_and(|f| f.count >= MOST_FAILURES && self.now() - f.since < FAILURE_WINDOW) {
            return Err(Fail::new(429, "too_many", "Too many tries. Wait a few minutes."));
        }
        Ok(())
    }

    /// Counts a wrong password or code against the username.
    async fn count_failure(&self, username: &str) -> Result<(), Fail> {
        let now = self.now();
        self.batch(&[
            Statement::new(
                "INSERT INTO failures (username, count, since) VALUES (?1, 1, ?2)
                 ON CONFLICT(username) DO UPDATE SET
                     count = CASE WHEN ?2 - since >= ?3 THEN 1 ELSE count + 1 END,
                     since = CASE WHEN ?2 - since >= ?3 THEN ?2 ELSE since END",
                params![username, now, FAILURE_WINDOW],
            ),
            // Old tries are forgotten, so the table stays small.
            Statement::new("DELETE FROM failures WHERE since < ?1", params![now - FAILURE_WINDOW]),
        ])
        .await
    }

    /// Signs in by username and key, slowing down guessing: after too many
    /// wrong tries a name is refused for a while, whoever asks. With the
    /// authenticator on, `code` must be its code or a backup code.
    pub async fn log_in(&self, username: &str, key: &str, code: Option<&str>) -> Result<User, Fail> {
        self.not_too_many(username).await?;
        let kept = self.account(username).await?;
        // Without the account, hash all the same, so both take as long.
        let matched = match &kept {
            Some(k) => same(&secret_of(&k.salt, key), &k.secret),
            None => {
                std::hint::black_box(secret_of("00", key));
                false
            }
        };
        let Some(k) = kept.filter(|_| matched) else {
            self.count_failure(username).await?;
            // A 401 here would read as "signed out": this is a wrong password.
            return Err(Fail::new(403, "wrong_password", "That username and password don't match."));
        };
        if k.totp.is_some() {
            // Only now, with the right password, is it told that a code is
            // needed: the authenticator is nobody else's business.
            let Some(code) = code else {
                return Err(Fail::new(403, "code_needed", "Write the code from your authenticator."));
            };
            if !self.code_matches(&k, code).await? {
                self.count_failure(username).await?;
                return Err(Fail::new(403, "wrong_code", "That code isn't right."));
            }
        }
        self.run("DELETE FROM failures WHERE username = ?1", params![username]).await?;
        Ok(User(k.id))
    }

    /// A new password for an account, by its authenticator's code or one of
    /// its backup codes. Every session of the account ends.
    pub async fn recover(&self, username: &str, code: &str, key: &str) -> Result<User, Fail> {
        self.not_too_many(username).await?;
        let wrong = || Fail::new(403, "wrong_code", "That username and code don't match.");
        let kept = self.account(username).await?;
        let matched = match &kept {
            Some(k) => self.code_matches(k, code).await?,
            None => false,
        };
        let Some(k) = kept.filter(|_| matched) else {
            self.count_failure(username).await?;
            return Err(wrong());
        };
        let salt = self.random_hex(16);
        self.batch(&[
            Statement::new(
                "UPDATE users SET salt = ?1, secret = ?2 WHERE id = ?3",
                params![salt.as_str(), secret_of(&salt, key), k.id],
            ),
            Statement::new("DELETE FROM tokens WHERE user = ?1", params![k.id]),
            Statement::new("DELETE FROM failures WHERE username = ?1", params![username]),
        ])
        .await?;
        Ok(User(k.id))
    }

    async fn account(&self, username: &str) -> Result<Option<Account>, Fail> {
        self.one::<Account>(
            "SELECT id, salt, secret, totp, totp_step FROM users WHERE username = ?1",
            params![username],
        )
        .await
    }

    /// Whether `code` is the account's: the authenticator's code now (or 30
    /// seconds either side, for clocks a little off), not used before, or a
    /// backup code, which goes once used.
    async fn code_matches(&self, account: &Account, code: &str) -> Result<bool, Fail> {
        let code = normalize_code(code);
        if code.len() == totp::DIGITS && code.bytes().all(|b| b.is_ascii_digit()) {
            let Some(secret) = account.totp.as_deref().and_then(|t| self.unseal(account.id, t)) else {
                return Ok(false);
            };
            let now = totp::step_of(self.now());
            let step = (now - 1..=now + 1)
                .filter(|&step| step > account.totp_step)
                .find(|&step| same(&totp::code_at(&secret, step), &code));
            let Some(step) = step else { return Ok(false) };
            // Only if no other request used it first.
            let changes = self
                .db
                .run(
                    "UPDATE users SET totp_step = ?1 WHERE id = ?2 AND totp_step < ?1",
                    &[Value::from(step), Value::from(account.id)],
                )
                .await?;
            return Ok(changes.rows == 1);
        }
        if code.len() == BACKUP_CODE_LEN {
            let changes = self
                .db
                .run(
                    "DELETE FROM backup_codes WHERE user = ?1 AND hash = ?2",
                    &[Value::from(account.id), Value::from(backup_hash(account.id, &code))],
                )
                .await?;
            return Ok(changes.rows == 1);
        }
        Ok(false)
    }

    /// New backup codes for the reader, in place of any left.
    pub async fn new_backup_codes(&self, user: User) -> Result<Vec<String>, Fail> {
        let codes: Vec<String> = (0..BACKUP_CODES).map(|_| self.backup_code()).collect();
        let mut writes = vec![Statement::new("DELETE FROM backup_codes WHERE user = ?1", params![user.0])];
        let hashes: Vec<serde_json::Value> = codes
            .iter()
            .map(|c| serde_json::Value::String(backup_hash(user.0, &normalize_code(c))))
            .collect();
        writes.push(Statement::new(
            "INSERT OR IGNORE INTO backup_codes (user, hash) SELECT ?1, j.value FROM json_each(?2) AS j",
            params![user.0, array(hashes)],
        ));
        self.batch(&writes).await?;
        Ok(codes)
    }

    /// Ten letters and digits that can't be mistaken for each other, about
    /// 49 bits, shown as two groups of five.
    fn backup_code(&self) -> String {
        const LETTERS: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
        let mut code = String::new();
        while code.len() < BACKUP_CODE_LEN + 1 {
            let mut byte = [0u8];
            self.host.random(&mut byte);
            // Only bytes that fall evenly on the letters.
            if usize::from(byte[0]) < 256 - 256 % LETTERS.len() {
                if code.len() == 5 {
                    code.push('-');
                }
                code.push(LETTERS[usize::from(byte[0]) % LETTERS.len()] as char);
            }
        }
        code
    }

    /// Starts adding an authenticator: a new secret, kept aside until a
    /// code from it is confirmed.
    pub async fn start_authenticator(&self, user: User) -> Result<AuthenticatorSetup, Fail> {
        #[derive(Deserialize)]
        struct Name {
            username: String,
        }
        let mut secret = [0u8; totp::SECRET_LEN];
        self.host.random(&mut secret);
        let sealed = self.seal(user.0, &secret).ok_or_else(no_sealing_key)?;
        let name = self
            .one::<Name>("SELECT username FROM users WHERE id = ?1", params![user.0])
            .await?
            .ok_or_else(server_error)?;
        self.run("UPDATE users SET totp_pending = ?1 WHERE id = ?2", params![sealed, user.0]).await?;
        let secret = totp::to_base32(&secret);
        Ok(AuthenticatorSetup { uri: totp::uri(&name.username, &secret), secret })
    }

    /// Turns the authenticator on once its code is right.
    pub async fn confirm_authenticator(&self, user: User, code: &str) -> Result<Me, Fail> {
        #[derive(Deserialize)]
        struct Pending {
            totp_pending: Option<String>,
        }
        let pending = self
            .one::<Pending>("SELECT totp_pending FROM users WHERE id = ?1", params![user.0])
            .await?
            .and_then(|p| p.totp_pending)
            .ok_or_else(|| Fail::new(409, "no_setup", "Start adding the authenticator again."))?;
        let secret = self.unseal(user.0, &pending).ok_or_else(no_sealing_key)?;
        let code = normalize_code(code);
        let now = totp::step_of(self.now());
        let step = (now - 1..=now + 1).find(|&step| same(&totp::code_at(&secret, step), &code));
        let Some(step) = step else {
            return Err(Fail::new(403, "wrong_code", "That code isn't right."));
        };
        self.run(
            "UPDATE users SET totp = totp_pending, totp_pending = NULL, totp_step = ?1 WHERE id = ?2",
            params![step, user.0],
        )
        .await?;
        self.me(user).await
    }

    pub async fn remove_authenticator(&self, user: User) -> Result<Me, Fail> {
        self.run(
            "UPDATE users SET totp = NULL, totp_pending = NULL, totp_step = 0 WHERE id = ?1",
            params![user.0],
        )
        .await?;
        self.me(user).await
    }

    /// An authenticator secret sealed for one reader: a random nonce, then
    /// the secret masked with SHA-256 of the server's key, the reader and
    /// the nonce. Without the key it is noise.
    fn seal(&self, user: i64, secret: &[u8; totp::SECRET_LEN]) -> Option<String> {
        let key = self.host.sealing_key()?;
        let mut nonce = [0u8; 16];
        self.host.random(&mut nonce);
        let mask = sealing_mask(key, user, &nonce);
        let masked: Vec<u8> = secret.iter().zip(mask).map(|(s, m)| s ^ m).collect();
        Some(format!("{}{}", hex(&nonce), hex(&masked)))
    }

    fn unseal(&self, user: i64, sealed: &str) -> Option<Vec<u8>> {
        let key = self.host.sealing_key()?;
        let bytes = unhex(sealed);
        if bytes.len() != 16 + totp::SECRET_LEN {
            return None;
        }
        let (nonce, masked) = bytes.split_at(16);
        let mask = sealing_mask(key, user, nonce);
        Some(masked.iter().zip(mask).map(|(s, m)| s ^ m).collect())
    }

    /// A new session token for the reader; only its hash is kept.
    pub async fn new_token(&self, user: User) -> Result<String, Fail> {
        let token = self.random_hex(32);
        self.run(
            "INSERT INTO tokens (hash, user, created) VALUES (?1, ?2, ?3)",
            params![hash_token(&token), user.0, self.now()],
        )
        .await?;
        Ok(token)
    }

    pub async fn user_of_token(&self, token: &str) -> Result<Option<User>, Fail> {
        #[derive(Deserialize)]
        struct Owner {
            user: i64,
        }
        let owner =
            self.one::<Owner>("SELECT user FROM tokens WHERE hash = ?1", params![hash_token(token)]).await?;
        Ok(owner.map(|o| User(o.user)))
    }

    pub async fn end_token(&self, token: &str) -> Result<(), Fail> {
        self.run("DELETE FROM tokens WHERE hash = ?1", params![hash_token(token)]).await
    }

    pub async fn me(&self, user: User) -> Result<Me, Fail> {
        #[derive(Deserialize)]
        struct MeRow {
            #[serde(flatten)]
            person: PersonRow,
            bio: String,
            #[serde(deserialize_with = "flag")]
            public: bool,
            #[serde(deserialize_with = "flag")]
            ranked: bool,
            #[serde(deserialize_with = "flag")]
            authenticator: bool,
            backup_codes_left: u32,
        }
        let row = self
            .one::<MeRow>(
                &format!(
                    "SELECT {PERSON}, u.bio, u.public, u.ranked, u.totp IS NOT NULL AS authenticator,
                        (SELECT COUNT(*) FROM backup_codes c WHERE c.user = u.id) AS backup_codes_left
                     FROM users u WHERE u.id = ?1"
                ),
                params![user.0],
            )
            .await?
            .ok_or_else(server_error)?;
        Ok(Me {
            username: row.person.username,
            display_name: row.person.display_name,
            bio: row.bio,
            has_avatar: row.person.has_avatar,
            public: row.public,
            ranked: row.ranked,
            plus: supporter(row.person.plus),
            authenticator: row.authenticator,
            backup_codes_left: row.backup_codes_left,
        })
    }

    pub async fn change_me(&self, user: User, change: &MeChange) -> Result<Me, Fail> {
        let mut writes = Vec::new();
        if let Some(name) = &change.display_name {
            let name = trimmed(name, 60);
            if name.is_empty() {
                return Err(Fail::new(400, "empty_name", "The name can't be empty."));
            }
            writes.push(Statement::new(
                "UPDATE users SET display_name = ?1 WHERE id = ?2",
                params![name, user.0],
            ));
        }
        if let Some(bio) = &change.bio {
            writes.push(Statement::new(
                "UPDATE users SET bio = ?1 WHERE id = ?2",
                params![trimmed(bio, MAX_BIO), user.0],
            ));
        }
        if let Some(public) = change.public {
            writes
                .push(Statement::new("UPDATE users SET public = ?1 WHERE id = ?2", params![public, user.0]));
        }
        if let Some(ranked) = change.ranked {
            writes
                .push(Statement::new("UPDATE users SET ranked = ?1 WHERE id = ?2", params![ranked, user.0]));
        }
        self.batch(&writes).await?;
        self.me(user).await
    }

    pub async fn set_avatar(&self, user: User, jpeg: &[u8]) -> Result<(), Fail> {
        self.run("UPDATE users SET avatar = ?1 WHERE id = ?2", params![BASE64.encode(jpeg), user.0]).await
    }

    /// Another reader's picture, to readers who may see them at all.
    pub async fn avatar(&self, viewer: User, username: &str) -> Result<Vec<u8>, Fail> {
        #[derive(Deserialize)]
        struct Picture {
            avatar: Option<String>,
        }
        let other = self.user_named(viewer, username).await?;
        let picture = self.one::<Picture>("SELECT avatar FROM users WHERE id = ?1", params![other.0]).await?;
        let no_picture = || Fail::new(404, "not_found", "No picture.");
        let text = picture.and_then(|p| p.avatar).ok_or_else(no_picture)?;
        BASE64.decode(text).map_err(|_| no_picture())
    }

    pub async fn delete_user(&self, user: User) -> Result<(), Fail> {
        // Groups they own go with them; their other rows cascade.
        self.batch(&[
            Statement::new("DELETE FROM users WHERE id = ?1", params![user.0]),
            Statement::new(
                "DELETE FROM books WHERE id NOT IN (SELECT book FROM progress UNION SELECT book FROM favorites UNION SELECT book FROM ratings UNION SELECT book FROM events UNION SELECT book FROM reading_groups)",
                Vec::new(),
            ),
        ])
        .await
    }

    // Books.

    fn event(&self, user: User, kind: &str, book: &str, detail: &str, target: Option<User>) -> Statement {
        Statement::new(
            "INSERT INTO events (user, kind, book, detail, target, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![user.0, kind, book, detail, target.map(|t| t.0), self.now()],
        )
    }

    // Sync.

    pub async fn sync(&self, user: User, changes: &Sync) -> Result<Sync, Fail> {
        #[derive(Deserialize)]
        struct Old {
            book: String,
            progress: f32,
            #[serde(deserialize_with = "flag")]
            finished: bool,
            updated: i64,
        }
        // What the server has, read once. The writes go in a few
        // statements whatever the number of books: a first sync can bring
        // a whole library.
        let mut old: HashMap<String, (f32, bool, i64)> = self
            .many::<Old>(
                "SELECT book, progress, finished, updated FROM progress WHERE user = ?1",
                params![user.0],
            )
            .await?
            .into_iter()
            .map(|o| (o.book, (o.progress, o.finished, o.updated)))
            .collect();
        let mut books = Vec::new();
        let mut newer = Vec::new();
        let mut events = Vec::new();
        for p in &changes.progress {
            let id = book_id(&p.book);
            books.push(&p.book);
            let before = old.get(&id).copied();
            if before.is_some_and(|(_, _, updated)| updated >= p.updated) {
                continue;
            }
            let progress = p.progress.clamp(0.0, 1.0);
            newer.push(
                json!({"book": id, "progress": progress, "finished": p.finished, "updated": p.updated}),
            );
            let was_started = before.is_some_and(|(progress, finished, _)| progress > 0.0 || finished);
            let was_finished = before.is_some_and(|(_, finished, _)| finished);
            if p.finished && !was_finished {
                events.push(json!({"kind": "finished", "book": id}));
            } else if !p.finished && p.progress > 0.0 && !was_started {
                events.push(json!({"kind": "started", "book": id}));
            }
            old.insert(id, (progress, p.finished, p.updated));
        }
        // The most a device saw for a day: syncing twice adds nothing.
        let days: Vec<serde_json::Value> = changes
            .days
            .iter()
            .filter(|d| valid_day(&d.day))
            .map(|d| json!({"day": d.day, "seconds": d.seconds.min(86_400)}))
            .collect();
        let mut writes = Vec::new();
        if !books.is_empty() {
            writes.push(keep_books(&books));
        }
        if !newer.is_empty() {
            writes.push(Statement::new(
                "INSERT INTO progress (user, book, progress, finished, updated)
                 SELECT ?1, json_extract(j.value, '$.book'), json_extract(j.value, '$.progress'),
                        json_extract(j.value, '$.finished'), json_extract(j.value, '$.updated')
                 FROM json_each(?2) AS j WHERE true ORDER BY j.key
                 ON CONFLICT(user, book) DO UPDATE SET progress = excluded.progress, finished = excluded.finished, updated = excluded.updated",
                params![user.0, array(newer)],
            ));
        }
        if !events.is_empty() {
            writes.push(self.events(user, events));
        }
        if !days.is_empty() {
            writes.push(Statement::new(
                "INSERT INTO days (user, day, seconds)
                 SELECT ?1, json_extract(j.value, '$.day'), json_extract(j.value, '$.seconds')
                 FROM json_each(?2) AS j WHERE true ORDER BY j.key
                 ON CONFLICT(user, day) DO UPDATE SET seconds = MAX(seconds, excluded.seconds)",
                params![user.0, array(days)],
            ));
        }
        self.batch(&writes).await?;
        Ok(Sync { progress: self.progress(user).await?, days: self.days(user).await? })
    }

    /// Events without detail or target, `{"kind", "book"}` each, in one
    /// statement.
    fn events(&self, user: User, events: Vec<serde_json::Value>) -> Statement {
        Statement::new(
            "INSERT INTO events (user, kind, book, detail, target, at)
             SELECT ?1, json_extract(j.value, '$.kind'), json_extract(j.value, '$.book'), '', NULL, ?2
             FROM json_each(?3) AS j ORDER BY j.key",
            params![user.0, self.now(), array(events)],
        )
    }

    async fn progress(&self, user: User) -> Result<Vec<Progress>, Fail> {
        let rows = self
            .many::<ProgressRow>(
                &format!(
                    "SELECT {BOOK}, p.progress, p.finished, p.updated
                     FROM progress p JOIN books b ON b.id = p.book WHERE p.user = ?1 ORDER BY p.updated DESC"
                ),
                params![user.0],
            )
            .await?;
        Ok(rows
            .into_iter()
            .map(|r| Progress {
                book: r.book.into(),
                progress: r.progress,
                finished: r.finished,
                updated: r.updated,
            })
            .collect())
    }

    async fn days(&self, user: User) -> Result<Vec<Day>, Fail> {
        #[derive(Deserialize)]
        struct DayRow {
            day: String,
            seconds: u32,
        }
        let rows = self
            .many::<DayRow>("SELECT day, seconds FROM days WHERE user = ?1 ORDER BY day", params![user.0])
            .await?;
        Ok(rows.into_iter().map(|d| Day { day: d.day, seconds: d.seconds }).collect())
    }

    /// The statistics as of `today` in the reader's own time; with no day
    /// given, today in UTC.
    pub async fn stats(&self, user: User, today: Option<&str>) -> Result<Stats, Fail> {
        let today = today
            .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
            .or_else(|| chrono::DateTime::from_timestamp(self.now(), 0).map(|t| t.date_naive()))
            .unwrap_or_default();
        let days: BTreeMap<NaiveDate, u32> = self
            .days(user)
            .await?
            .into_iter()
            .filter_map(|d| Some((NaiveDate::parse_from_str(&d.day, "%Y-%m-%d").ok()?, d.seconds)))
            .collect();
        let progress = self.progress(user).await?;
        Ok(stats_of(&days, &progress, today))
    }

    // The profile.

    pub async fn set_favorites(&self, user: User, favorites: &[Favorite]) -> Result<(), Fail> {
        #[derive(Deserialize)]
        struct Book {
            book: String,
        }
        let before: HashSet<String> = self
            .many::<Book>("SELECT book FROM favorites WHERE user = ?1", params![user.0])
            .await?
            .into_iter()
            .map(|b| b.book)
            .collect();
        let kept: Vec<&Favorite> = favorites.iter().take(MAX_FAVORITES).collect();
        let mut writes = vec![Statement::new("DELETE FROM favorites WHERE user = ?1", params![user.0])];
        if !kept.is_empty() {
            let books: Vec<&BookRef> = kept.iter().map(|f| &f.book).collect();
            writes.push(keep_books(&books));
            let rows = kept
                .iter()
                .enumerate()
                .map(|(rank, f)| json!({"book": book_id(&f.book), "rank": rank, "note": trimmed(&f.note, MAX_NOTE)}))
                .collect();
            writes.push(Statement::new(
                "INSERT OR REPLACE INTO favorites (user, book, rank, note)
                 SELECT ?1, json_extract(j.value, '$.book'), json_extract(j.value, '$.rank'), json_extract(j.value, '$.note')
                 FROM json_each(?2) AS j ORDER BY j.key",
                params![user.0, array(rows)],
            ));
            let events: Vec<serde_json::Value> = kept
                .iter()
                .map(|f| book_id(&f.book))
                .filter(|id| !before.contains(id))
                .map(|id| json!({"kind": "favorited", "book": id}))
                .collect();
            if !events.is_empty() {
                writes.push(self.events(user, events));
            }
        }
        self.batch(&writes).await
    }

    async fn favorites(&self, user: User) -> Result<Vec<Favorite>, Fail> {
        let rows = self
            .many::<FavoriteRow>(
                &format!(
                    "SELECT {BOOK}, f.note
                     FROM favorites f JOIN books b ON b.id = f.book WHERE f.user = ?1 ORDER BY f.rank"
                ),
                params![user.0],
            )
            .await?;
        Ok(rows.into_iter().map(|r| Favorite { book: r.book.into(), note: r.note }).collect())
    }

    pub async fn rate(&self, user: User, rating: &Rating) -> Result<(), Fail> {
        #[derive(Deserialize)]
        struct Stars {
            stars: u8,
        }
        if !(1..=5).contains(&rating.stars) {
            return Err(Fail::new(400, "stars", "From 1 to 5 stars."));
        }
        let (id, keep) = keep_book(&rating.book);
        let old = self
            .one::<Stars>(
                "SELECT stars FROM ratings WHERE user = ?1 AND book = ?2",
                params![user.0, id.as_str()],
            )
            .await?
            .map(|s| s.stars);
        let mut writes = vec![
            keep,
            Statement::new(
                "INSERT INTO ratings (user, book, stars, review, updated) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(user, book) DO UPDATE SET stars = excluded.stars, review = excluded.review, updated = excluded.updated",
                params![user.0, id.as_str(), rating.stars, trimmed(&rating.review, MAX_REVIEW), self.now()],
            ),
        ];
        if old != Some(rating.stars) {
            writes.push(self.event(user, "rated", &id, &rating.stars.to_string(), None));
        }
        self.batch(&writes).await
    }

    pub async fn unrate(&self, user: User, book: &str) -> Result<(), Fail> {
        self.run("DELETE FROM ratings WHERE user = ?1 AND book = ?2", params![user.0, book]).await
    }

    async fn ratings(&self, user: User) -> Result<Vec<Rating>, Fail> {
        let rows = self
            .many::<RatingRow>(
                &format!(
                    "SELECT {BOOK}, r.stars, r.review
                     FROM ratings r JOIN books b ON b.id = r.book WHERE r.user = ?1 ORDER BY r.updated DESC"
                ),
                params![user.0],
            )
            .await?;
        Ok(rows
            .into_iter()
            .map(|r| Rating { book: r.book.into(), stars: r.stars, review: r.review })
            .collect())
    }

    /// Another reader by name, unless one blocked the other.
    async fn user_named(&self, viewer: User, username: &str) -> Result<User, Fail> {
        #[derive(Deserialize)]
        struct Found {
            id: i64,
            #[serde(deserialize_with = "flag")]
            blocked: bool,
        }
        let found = self
            .one::<Found>(
                "SELECT u.id, EXISTS (SELECT 1 FROM blocks WHERE (user = ?2 AND blocked = u.id) OR (user = u.id AND blocked = ?2)) AS blocked
                 FROM users u WHERE u.username = ?1",
                params![username, viewer.0],
            )
            .await?;
        match found {
            Some(f) if f.id == viewer.0 || !f.blocked => Ok(User(f.id)),
            _ => Err(Fail::new(404, "not_found", "There's no reader with that name.")),
        }
    }

    async fn relation(&self, me: User, other: User) -> Result<Relation, Fail> {
        #[derive(Deserialize)]
        struct Ties {
            #[serde(deserialize_with = "flag")]
            friend: bool,
            #[serde(deserialize_with = "flag")]
            asked: bool,
            #[serde(deserialize_with = "flag")]
            asked_me: bool,
        }
        if me == other {
            return Ok(Relation::Me);
        }
        let ties = self
            .one::<Ties>(
                "SELECT EXISTS (SELECT 1 FROM friends WHERE a = ?1 AND b = ?2) AS friend,
                        EXISTS (SELECT 1 FROM requests WHERE asker = ?1 AND asked = ?2) AS asked,
                        EXISTS (SELECT 1 FROM requests WHERE asker = ?2 AND asked = ?1) AS asked_me",
                params![me.0, other.0],
            )
            .await?
            .ok_or_else(server_error)?;
        Ok(if ties.friend {
            Relation::Friend
        } else if ties.asked {
            Relation::Asked
        } else if ties.asked_me {
            Relation::AskedMe
        } else {
            Relation::None
        })
    }

    pub async fn profile(&self, viewer: User, username: &str) -> Result<Profile, Fail> {
        #[derive(Deserialize)]
        struct ProfileRow {
            #[serde(flatten)]
            person: PersonRow,
            bio: String,
            #[serde(deserialize_with = "flag")]
            public: bool,
            #[serde(deserialize_with = "flag")]
            ranked: bool,
        }
        let other = self.user_named(viewer, username).await?;
        let relation = self.relation(viewer, other).await?;
        let row = self
            .one::<ProfileRow>(
                &format!("SELECT {PERSON}, u.bio, u.public, u.ranked FROM users u WHERE u.id = ?1"),
                params![other.0],
            )
            .await?
            .ok_or_else(server_error)?;
        let visible = row.public || matches!(relation, Relation::Me | Relation::Friend);
        let person = Person::from(row.person);
        if !visible {
            return Ok(Profile { person, relation, ..Profile::default() });
        }
        let progress = self.progress(other).await?;
        Ok(Profile {
            person,
            bio: row.bio,
            relation,
            visible,
            ranked: row.ranked,
            favorites: self.favorites(other).await?,
            reading: progress
                .iter()
                .filter(|p| !p.finished && p.progress > 0.0)
                .take(6)
                .map(|p| Reading { book: p.book.clone(), progress: p.progress })
                .collect(),
            finished: progress.iter().filter(|p| p.finished).count() as u32,
            ratings: self.ratings(other).await?.into_iter().take(20).collect(),
        })
    }

    pub async fn find_people(&self, viewer: User, query: &str) -> Result<Vec<Person>, Fail> {
        let query = query.trim().to_lowercase();
        if query.len() < 2 {
            return Ok(Vec::new());
        }
        let like = format!("{}%", query.replace(['%', '_'], ""));
        let rows = self
            .many::<PersonRow>(
                &format!(
                    "SELECT {PERSON} FROM users u
                     WHERE (u.username LIKE ?1 OR lower(u.display_name) LIKE ?1) AND u.id != ?2
                     AND NOT EXISTS (SELECT 1 FROM blocks WHERE (user = ?2 AND blocked = u.id) OR (user = u.id AND blocked = ?2))
                     ORDER BY u.username LIMIT 20"
                ),
                params![like, viewer.0],
            )
            .await?;
        Ok(rows.into_iter().map(Person::from).collect())
    }

    // Friends.

    pub async fn befriend(&self, me: User, username: &str) -> Result<Relation, Fail> {
        let other = self.user_named(me, username).await?;
        match self.relation(me, other).await? {
            Relation::Me => Err(Fail::new(400, "self", "That's you.")),
            Relation::Friend => Ok(Relation::Friend),
            Relation::AskedMe => {
                let t = self.now();
                self.batch(&[
                    Statement::new(
                        "DELETE FROM requests WHERE asker = ?1 AND asked = ?2",
                        params![other.0, me.0],
                    ),
                    Statement::new(
                        "INSERT OR IGNORE INTO friends (a, b, since) VALUES (?1, ?2, ?3)",
                        params![me.0, other.0, t],
                    ),
                    Statement::new(
                        "INSERT OR IGNORE INTO friends (a, b, since) VALUES (?1, ?2, ?3)",
                        params![other.0, me.0, t],
                    ),
                ])
                .await?;
                Ok(Relation::Friend)
            }
            Relation::Asked | Relation::None => {
                self.run(
                    "INSERT OR IGNORE INTO requests (asker, asked, created) VALUES (?1, ?2, ?3)",
                    params![me.0, other.0, self.now()],
                )
                .await?;
                Ok(Relation::Asked)
            }
        }
    }

    pub async fn unfriend(&self, me: User, username: &str) -> Result<(), Fail> {
        let other = self.user_named(me, username).await?;
        self.batch(&part(me, other)).await
    }

    pub async fn block(&self, me: User, username: &str) -> Result<(), Fail> {
        let other = self.user_named(me, username).await?;
        if other == me {
            return Err(Fail::new(400, "self", "That's you."));
        }
        let mut writes = part(me, other).to_vec();
        writes.push(Statement::new(
            "INSERT OR IGNORE INTO blocks (user, blocked) VALUES (?1, ?2)",
            params![me.0, other.0],
        ));
        // Out of each other's groups.
        writes.push(Statement::new(
            "DELETE FROM members WHERE user = ?2 AND grp IN (SELECT id FROM reading_groups WHERE owner = ?1)",
            params![me.0, other.0],
        ));
        self.batch(&writes).await
    }

    pub async fn unblock(&self, me: User, username: &str) -> Result<(), Fail> {
        self.run(
            "DELETE FROM blocks WHERE user = ?1 AND blocked = (SELECT id FROM users WHERE username = ?2)",
            params![me.0, username],
        )
        .await
    }

    pub async fn report(&self, me: User, report: &Report) -> Result<(), Fail> {
        let other = self.user_named(me, &report.username).await?;
        self.run(
            "INSERT INTO reports (reporter, reported, reason, created) VALUES (?1, ?2, ?3, ?4)",
            params![me.0, other.0, trimmed(&report.reason, 2000), self.now()],
        )
        .await?;
        log::warn!("report about {}: {}", report.username, report.reason);
        Ok(())
    }

    pub async fn friends(&self, me: User) -> Result<Friends, Fail> {
        #[derive(Deserialize)]
        struct FriendRow {
            uid: i64,
            #[serde(flatten)]
            person: PersonRow,
        }
        #[derive(Deserialize)]
        struct ReadingRow {
            uid: i64,
            #[serde(flatten)]
            book: BookRow,
            progress: f32,
        }
        let rows = self
            .many::<FriendRow>(
                &format!(
                    "SELECT u.id AS uid, {PERSON} FROM friends f JOIN users u ON u.id = f.b WHERE f.a = ?1"
                ),
                params![me.0],
            )
            .await?;
        // Each friend's latest book started and not finished.
        let mut reading: HashMap<i64, Reading> = HashMap::new();
        for r in self
            .many::<ReadingRow>(
                &format!(
                    "SELECT p.user AS uid, {BOOK}, p.progress FROM progress p JOIN books b ON b.id = p.book
                     WHERE p.user IN (SELECT b FROM friends WHERE a = ?1) AND p.finished = 0 AND p.progress > 0
                     ORDER BY p.updated DESC"
                ),
                params![me.0],
            )
            .await?
        {
            reading.entry(r.uid).or_insert(Reading { book: r.book.into(), progress: r.progress });
        }
        let mut friends: Vec<Friend> = rows
            .into_iter()
            .map(|r| Friend { reading: reading.remove(&r.uid), person: r.person.into() })
            .collect();
        friends.sort_by_key(|f| f.person.display_name.to_lowercase());
        let incoming = self
            .many::<PersonRow>(
                &format!("SELECT {PERSON} FROM requests r JOIN users u ON u.id = r.asker WHERE r.asked = ?1 ORDER BY r.created DESC"),
                params![me.0],
            )
            .await?;
        let outgoing = self
            .many::<PersonRow>(
                &format!("SELECT {PERSON} FROM requests r JOIN users u ON u.id = r.asked WHERE r.asker = ?1 ORDER BY r.created DESC"),
                params![me.0],
            )
            .await?;
        Ok(Friends {
            friends,
            incoming: incoming.into_iter().map(Person::from).collect(),
            outgoing: outgoing.into_iter().map(Person::from).collect(),
        })
    }

    pub async fn feed(&self, me: User) -> Result<Vec<Event>, Fail> {
        #[derive(Deserialize)]
        struct EventRow {
            #[serde(flatten)]
            person: PersonRow,
            kind: String,
            #[serde(flatten)]
            book: BookRow,
            detail: String,
            at: i64,
            review: String,
        }
        let rows = self
            .many::<EventRow>(
                &format!(
                    "SELECT {PERSON}, e.kind, {BOOK}, e.detail, e.at,
                            CASE WHEN e.kind = 'rated' THEN COALESCE(r.review, '') ELSE '' END AS review
                     FROM events e JOIN users u ON u.id = e.user JOIN books b ON b.id = e.book
                     LEFT JOIN ratings r ON r.user = e.user AND r.book = e.book
                     WHERE e.user IN (SELECT b FROM friends WHERE a = ?1) AND (e.target IS NULL OR e.target = ?1)
                     ORDER BY e.at DESC, e.id DESC LIMIT 100"
                ),
                params![me.0],
            )
            .await?;
        Ok(rows
            .into_iter()
            .filter_map(|r| {
                let kind = match r.kind.as_str() {
                    "started" => EventKind::Started,
                    "finished" => EventKind::Finished,
                    "rated" => EventKind::Rated,
                    "favorited" => EventKind::Favorited,
                    "recommended" => EventKind::Recommended,
                    "grouped" => EventKind::Grouped,
                    _ => return None,
                };
                Some(Event {
                    person: r.person.into(),
                    kind,
                    book: r.book.into(),
                    detail: r.detail,
                    at: r.at,
                    review: r.review,
                })
            })
            .collect())
    }

    pub async fn recommend(&self, me: User, recommend: &Recommend) -> Result<(), Fail> {
        let other = self.user_named(me, &recommend.to).await?;
        if self.relation(me, other).await? != Relation::Friend {
            return Err(Fail::new(403, "not_friends", "You can recommend books to friends."));
        }
        let (id, keep) = keep_book(&recommend.book);
        let event = self.event(me, "recommended", &id, &trimmed(&recommend.note, MAX_NOTE), Some(other));
        self.batch(&[keep, event]).await
    }

    pub async fn compare(&self, me: User, username: &str) -> Result<Vec<Shared>, Fail> {
        let other = self.user_named(me, username).await?;
        if self.relation(me, other).await? != Relation::Friend {
            return Err(Fail::new(403, "not_friends", "You can compare with friends."));
        }
        let theirs: HashMap<String, (f32, BookRef)> = self
            .progress(other)
            .await?
            .into_iter()
            .flat_map(|p| {
                let value = (p.progress, p.book.clone());
                [(p.book.id.clone(), value.clone()), (format!("k:{}", p.book.key), value)]
            })
            .collect();
        let my_stars: HashMap<String, u8> =
            self.ratings(me).await?.into_iter().map(|r| (r.book.id, r.stars)).collect();
        let their_stars: HashMap<String, u8> =
            self.ratings(other).await?.into_iter().map(|r| (r.book.id, r.stars)).collect();
        let mut shared = Vec::new();
        for p in self.progress(me).await? {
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

    pub async fn new_group(&self, me: User, group: &NewGroup) -> Result<Group, Fail> {
        #[derive(Deserialize)]
        struct Invited {
            id: i64,
            username: String,
            #[serde(deserialize_with = "flag")]
            friend: bool,
            #[serde(deserialize_with = "flag")]
            blocked: bool,
        }
        let name = trimmed(&group.name, 80);
        if name.is_empty() {
            return Err(Fail::new(400, "empty_name", "The group needs a name."));
        }
        // Friends only, all checked before anything is kept, in one query.
        let names: Vec<&String> = group.invite.iter().take(20).collect();
        let found: HashMap<String, Invited> = if names.is_empty() {
            HashMap::new()
        } else {
            let list = serde_json::to_string(&names).map_err(|_| server_error())?;
            self.many::<Invited>(
                "SELECT u.id, u.username,
                        EXISTS (SELECT 1 FROM friends WHERE a = ?1 AND b = u.id) AS friend,
                        EXISTS (SELECT 1 FROM blocks WHERE (user = ?1 AND blocked = u.id) OR (user = u.id AND blocked = ?1)) AS blocked
                 FROM users u WHERE u.username IN (SELECT value FROM json_each(?2))",
                params![me.0, list],
            )
            .await?
            .into_iter()
            .map(|i| (i.username.clone(), i))
            .collect()
        };
        let mut invited = Vec::new();
        for username in names {
            match found.get(username) {
                Some(i) if i.id == me.0 || !i.blocked => {
                    if !i.friend || i.id == me.0 {
                        return Err(Fail::new(403, "not_friends", "You can invite friends."));
                    }
                    invited.push(User(i.id));
                }
                _ => return Err(Fail::new(404, "not_found", "There's no reader with that name.")),
            }
        }
        let (book, keep) = keep_book(&group.book);
        let t = self.now();
        let made = self
            .db
            .batch(&[
                keep,
                Statement::new(
                    "INSERT INTO reading_groups (name, book, owner, created) VALUES (?1, ?2, ?3, ?4)",
                    params![name.as_str(), book.as_str(), me.0, t],
                ),
            ])
            .await?;
        let id = made.last().ok_or_else(server_error)?.last_id;
        let mut writes = vec![Statement::new(
            "INSERT INTO members (grp, user, joined, updated) VALUES (?1, ?2, 1, ?3)",
            params![id, me.0, t],
        )];
        for other in invited {
            writes.push(Statement::new(
                "INSERT OR IGNORE INTO members (grp, user, joined, updated) VALUES (?1, ?2, 0, ?3)",
                params![id, other.0, t],
            ));
        }
        writes.push(self.event(me, "grouped", &book, &name, None));
        self.batch(&writes).await?;
        self.group(me, id).await
    }

    /// Whether the reader joined the group; not found when not invited.
    async fn member(&self, me: User, id: i64) -> Result<bool, Fail> {
        #[derive(Deserialize)]
        struct Joined {
            #[serde(deserialize_with = "flag")]
            joined: bool,
        }
        self.one::<Joined>("SELECT joined FROM members WHERE grp = ?1 AND user = ?2", params![id, me.0])
            .await?
            .map(|j| j.joined)
            .ok_or_else(no_group)
    }

    /// The reader's groups, or the one numbered `only`, in two queries.
    async fn groups_of(&self, me: User, only: Option<i64>) -> Result<Vec<Group>, Fail> {
        #[derive(Deserialize)]
        struct GroupRow {
            gid: i64,
            name: String,
            owner: String,
            target: Option<f32>,
            target_day: Option<String>,
            #[serde(deserialize_with = "flag")]
            me_joined: bool,
            #[serde(flatten)]
            book: BookRow,
        }
        #[derive(Deserialize)]
        struct MemberRow {
            gid: i64,
            #[serde(flatten)]
            person: PersonRow,
            progress: f32,
            #[serde(deserialize_with = "flag")]
            joined: bool,
            updated: i64,
        }
        let groups = self
            .many::<GroupRow>(
                &format!(
                    "SELECT g.id AS gid, g.name, g.target, g.target_day, o.username AS owner, m.joined AS me_joined, {BOOK}
                     FROM members m JOIN reading_groups g ON g.id = m.grp JOIN books b ON b.id = g.book
                     JOIN users o ON o.id = g.owner
                     WHERE m.user = ?1 AND (?2 IS NULL OR g.id = ?2) ORDER BY m.updated DESC"
                ),
                params![me.0, only],
            )
            .await?;
        if groups.is_empty() {
            return Ok(Vec::new());
        }
        let mut members: HashMap<i64, Vec<Member>> = HashMap::new();
        for m in self
            .many::<MemberRow>(
                &format!(
                    "SELECT m.grp AS gid, {PERSON}, m.progress, m.joined, m.updated
                     FROM members m JOIN users u ON u.id = m.user
                     WHERE m.grp IN (SELECT grp FROM members WHERE user = ?1) AND (?2 IS NULL OR m.grp = ?2)
                     ORDER BY m.joined DESC, m.progress DESC"
                ),
                params![me.0, only],
            )
            .await?
        {
            members.entry(m.gid).or_default().push(Member {
                person: m.person.into(),
                progress: m.progress,
                joined: m.joined,
                updated: m.updated,
            });
        }
        Ok(groups
            .into_iter()
            .map(|g| Group {
                id: g.gid,
                name: g.name,
                book: g.book.into(),
                owner: g.owner,
                members: members.remove(&g.gid).unwrap_or_default(),
                target: g.target,
                target_day: g.target_day,
                joined: g.me_joined,
            })
            .collect())
    }

    pub async fn group(&self, me: User, id: i64) -> Result<Group, Fail> {
        self.groups_of(me, Some(id)).await?.into_iter().next().ok_or_else(no_group)
    }

    pub async fn groups(&self, me: User) -> Result<Vec<Group>, Fail> {
        self.groups_of(me, None).await
    }

    pub async fn join_group(&self, me: User, id: i64) -> Result<Group, Fail> {
        self.member(me, id).await?;
        self.run(
            "UPDATE members SET joined = 1, updated = ?3 WHERE grp = ?1 AND user = ?2",
            params![id, me.0, self.now()],
        )
        .await?;
        self.group(me, id).await
    }

    pub async fn leave_group(&self, me: User, id: i64) -> Result<(), Fail> {
        self.member(me, id).await?;
        self.batch(&[
            Statement::new("DELETE FROM members WHERE grp = ?1 AND user = ?2", params![id, me.0]),
            // The last one out closes it.
            Statement::new(
                "DELETE FROM reading_groups WHERE id = ?1 AND NOT EXISTS (SELECT 1 FROM members WHERE grp = ?1)",
                params![id],
            ),
        ])
        .await
    }

    pub async fn group_progress(&self, me: User, id: i64, progress: f32) -> Result<Group, Fail> {
        self.member(me, id).await?;
        self.run(
            "UPDATE members SET progress = ?3, joined = 1, updated = ?4 WHERE grp = ?1 AND user = ?2",
            params![id, me.0, progress.clamp(0.0, 1.0), self.now()],
        )
        .await?;
        self.group(me, id).await
    }

    pub async fn group_target(&self, me: User, id: i64, target: &GroupTarget) -> Result<Group, Fail> {
        self.member(me, id).await?;
        let day = target.target_day.as_deref().filter(|d| valid_day(d));
        self.run(
            "UPDATE reading_groups SET target = ?2, target_day = ?3 WHERE id = ?1",
            params![id, target.target.map(|t| t.clamp(0.0, 1.0)), day],
        )
        .await?;
        self.group(me, id).await
    }

    // Recommendations.

    pub async fn signals(&self, me: User) -> Result<Signals, Fail> {
        #[derive(Deserialize)]
        struct FriendFavorite {
            uid: i64,
            by_name: String,
            #[serde(flatten)]
            book: BookRow,
        }
        #[derive(Deserialize)]
        struct FriendRating {
            uid: i64,
            by_name: String,
            #[serde(flatten)]
            book: BookRow,
            stars: u8,
        }
        let mut mine: HashMap<String, Signal> = HashMap::new();
        let add = |map: &mut HashMap<String, Signal>, book: BookRef, weight: f32, by: Option<String>| {
            let entry = map.entry(book.id.clone()).or_insert(Signal { book, weight: 0.0, by });
            entry.weight += weight;
        };
        for f in self.favorites(me).await? {
            add(&mut mine, f.book, 5.0, None);
        }
        let mut disliked = HashSet::new();
        for r in self.ratings(me).await? {
            match r.stars {
                5 => add(&mut mine, r.book, 4.0, None),
                4 => add(&mut mine, r.book, 3.0, None),
                3 => add(&mut mine, r.book, 1.0, None),
                _ => {
                    disliked.insert(r.book.id);
                }
            }
        }
        let progress = self.progress(me).await?;
        let known: Vec<String> =
            progress.iter().flat_map(|p| [p.book.id.clone(), p.book.key.clone()]).collect();
        for p in progress {
            if disliked.contains(&p.book.id) {
                continue;
            }
            add(&mut mine, p.book, if p.finished { 2.0 } else { 1.0 }, None);
        }
        // Friends' favorites and loved books, one friend after another.
        let favorites = self
            .many::<FriendFavorite>(
                &format!(
                    "SELECT f.user AS uid, u.username AS by_name, {BOOK}
                     FROM favorites f JOIN users u ON u.id = f.user JOIN books b ON b.id = f.book
                     WHERE f.user IN (SELECT b FROM friends WHERE a = ?1) ORDER BY f.user, f.rank"
                ),
                params![me.0],
            )
            .await?;
        let loved = self
            .many::<FriendRating>(
                &format!(
                    "SELECT r.user AS uid, u.username AS by_name, {BOOK}, r.stars
                     FROM ratings r JOIN users u ON u.id = r.user JOIN books b ON b.id = r.book
                     WHERE r.user IN (SELECT b FROM friends WHERE a = ?1) AND r.stars >= 4
                     ORDER BY r.user, r.updated DESC"
                ),
                params![me.0],
            )
            .await?;
        let mut by_friend: BTreeMap<i64, (Vec<FriendFavorite>, Vec<FriendRating>)> = BTreeMap::new();
        for f in favorites {
            by_friend.entry(f.uid).or_default().0.push(f);
        }
        for r in loved {
            by_friend.entry(r.uid).or_default().1.push(r);
        }
        let mut friends: HashMap<String, Signal> = HashMap::new();
        for (favorites, loved) in by_friend.into_values() {
            for f in favorites {
                add(&mut friends, f.book.into(), 3.0, Some(f.by_name));
            }
            for r in loved {
                add(&mut friends, r.book.into(), f32::from(r.stars) - 2.0, Some(r.by_name));
            }
        }
        // What friends recommended to the reader counts most.
        for e in self.feed(me).await?.into_iter().filter(|e| e.kind == EventKind::Recommended) {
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

    pub async fn export(&self, me: User) -> Result<Export, Fail> {
        Ok(Export {
            me: self.me(me).await?,
            progress: self.progress(me).await?,
            days: self.days(me).await?,
            favorites: self.favorites(me).await?,
            ratings: self.ratings(me).await?,
            friends: self.friends(me).await?.friends.into_iter().map(|f| f.person).collect(),
            groups: self.groups(me).await?,
        })
    }
}

/// Wrong tries before a username is refused for a while.
const MOST_FAILURES: u32 = 8;
/// How long, in seconds.
const FAILURE_WINDOW: i64 = 15 * 60;

fn server_error() -> Fail {
    Fail::new(500, "server", "Something went wrong on the server.")
}

fn no_group() -> Fail {
    Fail::new(404, "not_found", "There's no such group.")
}

/// Ends a friendship or a request, both ways.
fn part(me: User, other: User) -> [Statement; 2] {
    [
        Statement::new(
            "DELETE FROM friends WHERE (a = ?1 AND b = ?2) OR (a = ?2 AND b = ?1)",
            params![me.0, other.0],
        ),
        Statement::new(
            "DELETE FROM requests WHERE (asker = ?1 AND asked = ?2) OR (asker = ?2 AND asked = ?1)",
            params![me.0, other.0],
        ),
    ]
}

/// An account, as signing in and getting it back need it.
#[derive(Deserialize)]
struct Account {
    id: i64,
    salt: String,
    secret: String,
    totp: Option<String>,
    totp_step: i64,
}

/// Letters and digits in a backup code, without its dash.
const BACKUP_CODE_LEN: usize = 10;

/// What the server keeps of a backup code: SHA-256 of the reader and the
/// code, which has enough chance in it to need no salt.
fn backup_hash(user: i64, code: &str) -> String {
    hex(&sha256(&[b"colophon-connect/backup/", &user.to_le_bytes(), code.as_bytes()]))
}

fn sealing_mask(key: &[u8], user: i64, nonce: &[u8]) -> [u8; 32] {
    sha256(&[b"colophon-connect/totp/", key, &user.to_le_bytes(), nonce])
}

fn no_sealing_key() -> Fail {
    log::error!("no sealing key: the authenticator can't be turned on");
    Fail::new(503, "no_authenticator", "This server can't use authenticators yet.")
}

fn hash_token(token: &str) -> String {
    hex(&sha256(&[token.as_bytes()]))
}

/// What the server keeps of a key: SHA-256 of the reader's salt and the
/// key, both as bytes, in hex.
fn secret_of(salt: &str, key: &str) -> String {
    hex(&sha256(&[&unhex(salt), &unhex(key)]))
}

fn unhex(text: &str) -> Vec<u8> {
    text.as_bytes()
        .chunks(2)
        .map(|pair| std::str::from_utf8(pair).ok().and_then(|p| u8::from_str_radix(p, 16).ok()).unwrap_or(0))
        .collect()
}

/// Whether two strings are the same, taking as long whatever they hold.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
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
