//! Colophon Connect: an optional account that syncs reading progress
//! between devices, keeps the statistics, a profile with favorite books,
//! friends and their activity, reading a book together, and the signals
//! that Discover picks books from.
//!
//! This crate holds what the app and the server say to each other, as
//! JSON, and with the `client` feature the app's side of it.

use serde::{Deserialize, Serialize};

#[cfg(feature = "client")]
pub mod client;

#[cfg(feature = "client")]
pub use client::stretch;

pub mod totp;

/// The version of the API, in every path: `/v1/...`.
pub const VERSION: &str = "v1";

/// A book, as both sides name it. `id` is how the server tells books
/// apart: the Open Library work when it is known, otherwise title and
/// author reduced (see [`BookRef::new`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BookRef {
    pub id: String,
    /// Title and author reduced: the same for two copies of a book.
    pub key: String,
    pub title: String,
    pub author: String,
    /// Open Library's work key, "/works/OL…W".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<String>,
    /// Open Library's cover id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<u64>,
}

impl BookRef {
    /// A book named by its Open Library work when there is one, else by
    /// `key`, its title and author reduced to what two copies share.
    pub fn new(title: &str, author: &str, key: &str, work: Option<&str>, cover: Option<u64>) -> Self {
        Self {
            id: match work {
                Some(work) => work.to_string(),
                None => format!("m:{key}"),
            },
            key: key.to_string(),
            title: title.to_string(),
            author: author.to_string(),
            work: work.map(str::to_string),
            cover,
        }
    }
}

// Accounts.

// Passwords never leave the device. The app stretches each one with
// Argon2id into a key (see [`stretch`] with the `client` feature) and sends
// that; the server keeps only a salted SHA-256 of the key. Stretching on
// the device lets a server with little time per request (Cloudflare
// Workers' free plan gives 10 ms) keep passwords safe all the same: whoever
// steals the database still has to run Argon2 for every guess.
//
// The key is Argon2id (version 0x13) of the password, 32 bytes, written as
// 64 lowercase hex digits. The salt is [`STRETCH_SALT`] followed by the
// username, trimmed and lowercased, so every device gets the same key for
// the same account. Usernames cannot change; if they ever can, renaming
// must send a key made with the new name.

/// Memory Argon2id uses to stretch a password, in KiB: 64 MiB.
pub const STRETCH_MEMORY_KIB: u32 = 64 * 1024;
/// Passes over that memory.
pub const STRETCH_PASSES: u32 = 3;
/// Lanes.
pub const STRETCH_LANES: u32 = 1;
/// What goes before the username in the salt. Changing it, or any of the
/// numbers above, changes every key: every reader would have to sign up
/// again.
pub const STRETCH_SALT: &str = "colophon-connect/v1/";

/// Whether `key` looks like a stretched password: 64 lowercase hex digits.
pub fn valid_key(key: &str) -> bool {
    key.len() == 64 && key.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignUp {
    pub username: String,
    pub display_name: String,
    /// The password stretched on the device.
    pub key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogIn {
    pub username: String,
    /// The password stretched on the device.
    pub key: String,
    /// With the authenticator on: its six digits, or a backup code. Without
    /// it the server answers 403 `code_needed` once the password is right.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

/// A new session: the token goes in `Authorization: Bearer …`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub token: String,
    pub me: Me,
    /// Only when the account is new: its backup codes, shown once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub backup_codes: Vec<String>,
}

// Getting the account back, and the authenticator.
//
// Connect asks for no email. A reader who forgets the password gets the
// account back with the authenticator's code or one of the backup codes
// they were given when they made it, each good once. With the
// authenticator on, signing in asks for its code too.

/// A new password, by proving the account is the reader's.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recover {
    pub username: String,
    /// The authenticator's six digits, or a backup code.
    pub code: String,
    /// The new password, stretched on the device.
    pub key: String,
}

/// To add to an authenticator app: the secret, and the link (or QR code)
/// with it. It is on only once a code from it is confirmed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthenticatorSetup {
    /// Base32, to type into the app by hand.
    pub secret: String,
    /// `otpauth://…`: opens the app, or goes in the QR code.
    pub uri: String,
}

/// A code from the authenticator, to confirm it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Code {
    pub code: String,
}

/// New backup codes; the old ones stop working.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupCodes {
    pub codes: Vec<String>,
}

/// Backup codes an account gets each time.
pub const BACKUP_CODES: usize = 10;

/// What a code the reader typed is: the authenticator's six digits, or a
/// backup code (ten letters and digits, dashes and spaces aside).
pub fn normalize_code(code: &str) -> String {
    code.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect()
}

/// The signed-in reader's own account.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Me {
    pub username: String,
    pub display_name: String,
    pub bio: String,
    pub has_avatar: bool,
    /// Anyone can see the profile; otherwise friends only.
    pub public: bool,
    /// Favorites are a top, in order; otherwise in no order.
    pub ranked: bool,
    /// Supporter of Colophon (Connect+).
    #[serde(default)]
    pub plus: bool,
    /// Signing in asks for the authenticator's code.
    #[serde(default)]
    pub authenticator: bool,
    /// Backup codes not used yet.
    #[serde(default)]
    pub backup_codes_left: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MeChange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bio: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ranked: Option<bool>,
}

/// The password again, to confirm something (deleting the account).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Password {
    /// The password stretched on the device.
    pub key: String,
}

// Sync.

/// Where the reader is in a book. `updated` (seconds since 1970) decides
/// which side's is newer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Progress {
    pub book: BookRef,
    /// 0 to 1.
    pub progress: f32,
    pub finished: bool,
    pub updated: i64,
}

/// Seconds read in a day ("2026-12-13").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Day {
    pub day: String,
    pub seconds: u32,
}

/// Both ways: the app sends what changed, the server answers with all it
/// has, newest wins.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Sync {
    pub progress: Vec<Progress>,
    pub days: Vec<Day>,
}

/// The statistics, only with Connect.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    pub total_seconds: u64,
    /// Monday to Sunday of this week.
    pub week: [u32; 7],
    pub last_week_seconds: u64,
    /// Days in a row with some reading, up to today or yesterday.
    pub streak: u32,
    pub best_streak: u32,
    /// Average of the last 30 days, in minutes.
    pub daily_minutes: f32,
    pub started: u32,
    pub finished: u32,
    pub finished_this_year: u32,
    /// Books finished each year, oldest first.
    pub by_year: Vec<(i32, u32)>,
    /// The day with the most reading, and how long.
    pub best_day: Option<Day>,
}

// The profile.

/// A favorite book, with why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Favorite {
    pub book: BookRef,
    pub note: String,
}

/// From 1 to 5 stars, and an optional review.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rating {
    pub book: BookRef,
    pub stars: u8,
    pub review: String,
}

/// Another reader, in a list.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Person {
    pub username: String,
    pub display_name: String,
    pub has_avatar: bool,
    #[serde(default)]
    pub plus: bool,
}

/// What a reader is reading, and how far.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    pub book: BookRef,
    pub progress: f32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Relation {
    /// The reader's own profile.
    Me,
    Friend,
    /// The reader asked them to be friends.
    Asked,
    /// They asked the reader.
    AskedMe,
    #[default]
    None,
}

/// A reader's profile, as another sees it. Friends-only profiles show
/// strangers the name alone.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub person: Person,
    pub bio: String,
    pub relation: Relation,
    /// False when the profile is for friends only and they are not.
    pub visible: bool,
    pub ranked: bool,
    pub favorites: Vec<Favorite>,
    pub reading: Vec<Reading>,
    pub finished: u32,
    pub ratings: Vec<Rating>,
}

// Friends.

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Friends {
    pub friends: Vec<Friend>,
    /// Asked by others, to answer.
    pub incoming: Vec<Person>,
    /// Asked by the reader, waiting.
    pub outgoing: Vec<Person>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Friend {
    pub person: Person,
    pub reading: Option<Reading>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    pub username: String,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Started,
    Finished,
    Rated,
    Favorited,
    /// Recommended a book to the reader.
    Recommended,
    /// Started reading a book together.
    Grouped,
}

/// A friend did something.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub person: Person,
    pub kind: EventKind,
    pub book: BookRef,
    /// Stars for `Rated`, the note for `Recommended`.
    pub detail: String,
    pub at: i64,
    /// The review that goes with a `Rated` event's stars, as it reads now.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub review: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recommend {
    pub to: String,
    pub book: BookRef,
    pub note: String,
}

/// A book both have started, side by side.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shared {
    pub book: BookRef,
    pub mine: f32,
    pub theirs: f32,
    pub my_stars: Option<u8>,
    pub their_stars: Option<u8>,
}

// Reading together.

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewGroup {
    pub name: String,
    pub book: BookRef,
    /// Friends to invite.
    pub invite: Vec<String>,
}

/// A group reading a book together. Each member's place in it is their
/// own, apart from their personal progress in the same book.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub id: i64,
    pub name: String,
    pub book: BookRef,
    pub owner: String,
    pub members: Vec<Member>,
    /// Where the group agreed to get to, and by when ("2026-12-20").
    pub target: Option<f32>,
    pub target_day: Option<String>,
    /// The reader has accepted the invitation.
    pub joined: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Member {
    pub person: Person,
    pub progress: f32,
    pub joined: bool,
    pub updated: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupProgress {
    pub progress: f32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GroupTarget {
    pub target: Option<f32>,
    pub target_day: Option<String>,
}

// Recommendations.

/// What Discover picks books from: the reader's own taste, weighted, and
/// what friends loved or recommended.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Signals {
    pub mine: Vec<Signal>,
    pub friends: Vec<Signal>,
    /// Books the reader has started or finished: not to recommend.
    pub known: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Signal {
    pub book: BookRef,
    /// How much it says about the reader's taste: a favorite most, then 5
    /// stars, 4 stars, finished, started.
    pub weight: f32,
    /// The friend, for friends' signals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

/// Everything the server keeps about the reader, to take away.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Export {
    pub me: Me,
    pub progress: Vec<Progress>,
    pub days: Vec<Day>,
    pub favorites: Vec<Favorite>,
    pub ratings: Vec<Rating>,
    pub friends: Vec<Person>,
    pub groups: Vec<Group>,
}

/// What the server answers when something is wrong.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Problem {
    /// A word to branch on: "taken", "wrong_password", "not_found"...
    pub code: String,
    pub message: String,
}

/// A username: 3 to 24 lowercase letters, digits, dots or underscores.
pub fn valid_username(name: &str) -> bool {
    (3..=24).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'_')
}

pub const MIN_PASSWORD: usize = 8;
pub const MAX_BIO: usize = 600;
pub const MAX_NOTE: usize = 400;
pub const MAX_REVIEW: usize = 4000;
pub const MAX_FAVORITES: usize = 12;
pub const MAX_AVATAR: usize = 256 * 1024;

/// Whether Connect+, the supporters' plan, is open. It stays closed until
/// Colophon can take payments: the server then reports nobody as a
/// supporter, whatever its database says, and the app shows every reader on
/// the plain Connect plan.
pub const PLUS_OPEN: bool = false;

/// The plan a reader is shown on: Connect+ only while the plan is open.
pub fn supporter(stored: bool) -> bool {
    PLUS_OPEN && stored
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_is_a_supporter_while_the_plan_is_closed() {
        // Opening Connect+ means changing this test too, on purpose.
        assert!(!supporter(true));
        assert!(!supporter(false));
    }

    #[test]
    fn usernames_are_short_and_plain() {
        assert!(valid_username("ana_l.92"));
        assert!(!valid_username("Ana"));
        assert!(!valid_username("an"));
        assert!(!valid_username("ana lópez"));
    }

    #[test]
    fn keys_are_hex() {
        assert!(valid_key(&"0a".repeat(32)));
        assert!(!valid_key(&"0A".repeat(32)));
        assert!(!valid_key("0a0a"));
    }

    #[test]
    fn books_are_named_by_their_work_when_known() {
        assert_eq!(
            BookRef::new("Dune", "Frank Herbert", "dune|herbert", Some("/works/OL1W"), None).id,
            "/works/OL1W"
        );
        assert_eq!(BookRef::new("Dune", "Frank Herbert", "dune|herbert", None, None).id, "m:dune|herbert");
    }
}
