//! The app's client against a real server: a new axum server on a free
//! port of this computer, or, with `COLOPHON_CONNECT_TEST_URL` set, the
//! server at that address (the Cloudflare Worker under `wrangler dev`, for
//! one). Every test runs against either: an outside server keeps its
//! readers between runs, so there each test names its readers apart.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use colophon_connect::store::Store;
use colophon_connect::{Server, serve};
use colophon_connect_api::client::{Client, Error};
use colophon_connect_api::*;

/// A server to test, and how this test names its readers there.
struct Place {
    base: String,
    tag: String,
}

impl Place {
    /// A reader's username in this test.
    fn name(&self, name: &str) -> String {
        format!("{}{name}", self.tag)
    }
}

fn start() -> Place {
    if let Ok(base) = std::env::var("COLOPHON_CONNECT_TEST_URL") {
        // Six letters or digits, new for each test of each run.
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let seed = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos() as u64
            ^ (u64::from(std::process::id()) << 20)
            ^ (u64::from(COUNT.fetch_add(1, Ordering::Relaxed)) << 40);
        let mut n = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 20;
        let tag: String = (0..6)
            .map(|_| {
                let c = b"abcdefghijklmnopqrstuvwxyz0123456789"[(n % 36) as usize] as char;
                n /= 36;
                c
            })
            .collect();
        // A dot, not an underscore: searching for people drops underscores.
        return Place { base, tag: format!("{tag}.") };
    }
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async move {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            send.send(listener.local_addr().unwrap()).unwrap();
            serve(listener, Server::new(Store::open(":memory:").unwrap())).await.unwrap();
        });
    });
    Place { base: format!("http://{}", receive.recv().unwrap()), tag: String::new() }
}

fn account(place: &Place, name: &str) -> Client {
    let mut client = Client::new(&place.base, None);
    client.sign_up(&place.name(name), &name.to_uppercase(), "a long password").unwrap();
    client
}

fn book(title: &str, author: &str, work: Option<&str>) -> BookRef {
    let key = format!("{}|{}", title.to_lowercase(), author.to_lowercase());
    BookRef::new(title, author, &key, work, None)
}

#[test]
fn an_account_signs_up_in_and_out_and_goes() {
    let place = start();
    let base = place.base.as_str();
    let name = place.name("ana");
    let mut ana = account(&place, "ana");
    assert_eq!(ana.me().unwrap().display_name, "ANA");
    let again = Client::new(base, None).sign_up(&name, "x", "a long password");
    assert_eq!(again.unwrap_err().code(), "taken");
    let short = Client::new(base, None).sign_up(&place.name("bea"), "x", "short");
    assert_eq!(short.unwrap_err().code(), "short_password");

    let mut other = Client::new(base, None);
    let wrong = other.log_in(&name, "nope nope");
    assert_eq!(wrong.unwrap_err().code(), "wrong_password");
    other.log_in(&name.to_uppercase(), "a long password").unwrap();
    other.change_me(&MeChange { bio: Some("Reads at night.".into()), ..MeChange::default() }).unwrap();
    assert_eq!(ana.me().unwrap().bio, "Reads at night.");

    ana.log_out().unwrap();
    assert_eq!(Client::new(base, Some("made up".into())).me().unwrap_err(), Error::SignedOut);
    assert!(other.export().unwrap().contains("Reads at night."));
    assert_eq!(other.delete_account("wrong one").unwrap_err().code(), "wrong_password");
    other.delete_account("a long password").unwrap();
    let gone = Client::new(base, None).log_in(&name, "a long password");
    assert_eq!(gone.unwrap_err().code(), "wrong_password");
}

#[test]
fn guessing_a_password_is_slowed_down() {
    let place = start();
    account(&place, "dora");
    let name = place.name("dora");
    for _ in 0..8 {
        let wrong = Client::new(&place.base, None).log_in(&name, "not the password");
        assert_eq!(wrong.unwrap_err().code(), "wrong_password");
    }
    // Even the right password waits now.
    let blocked = Client::new(&place.base, None).log_in(&name, "a long password");
    assert_eq!(blocked.unwrap_err().code(), "too_many");
    // Another reader is not held up.
    account(&place, "eva");
    Client::new(&place.base, None).log_in(&place.name("eva"), "a long password").unwrap();
}

#[test]
fn a_backup_code_gets_the_account_back_once() {
    let place = start();
    let base = place.base.as_str();
    let name = place.name("flor");
    let mut flor = Client::new(base, None);
    let made = flor.sign_up(&name, "Flor", "a long password").unwrap();
    assert_eq!(made.backup_codes.len(), BACKUP_CODES);
    assert_eq!(made.me.backup_codes_left, BACKUP_CODES as u32);
    assert!(!made.me.authenticator);
    let code = made.backup_codes[0].clone();

    let wrong = Client::new(base, None).recover(&name, "abcde-fghjk", "a new password");
    assert_eq!(wrong.unwrap_err().code(), "wrong_code");
    let nobody = Client::new(base, None).recover(&place.name("nadie"), &code, "a new password");
    assert_eq!(nobody.unwrap_err().code(), "wrong_code");

    // Spaces and capitals as the reader may type them.
    let typed = code.to_uppercase().replace('-', " ");
    let mut again = Client::new(base, None);
    let me = again.recover(&name, &typed, "a new password").unwrap();
    assert_eq!(me.backup_codes_left, BACKUP_CODES as u32 - 1);
    // The old session ends, and so does the old password.
    assert_eq!(flor.me().unwrap_err(), Error::SignedOut);
    let old = Client::new(base, None).log_in(&name, "a long password");
    assert_eq!(old.unwrap_err().code(), "wrong_password");
    Client::new(base, None).log_in(&name, "a new password").unwrap();
    // Each code works once.
    let used = Client::new(base, None).recover(&name, &code, "a third password");
    assert_eq!(used.unwrap_err().code(), "wrong_code");

    // New codes need the password, and the old ones stop working.
    assert_eq!(again.new_backup_codes("a long password").unwrap_err().code(), "wrong_password");
    let fresh = again.new_backup_codes("a new password").unwrap();
    assert_eq!(fresh.len(), BACKUP_CODES);
    assert!(!fresh.contains(&made.backup_codes[1]));
    let stale = Client::new(base, None).recover(&name, &made.backup_codes[1], "a third password");
    assert_eq!(stale.unwrap_err().code(), "wrong_code");
    Client::new(base, None).recover(&name, &fresh[0], "a third password").unwrap();
}

/// Seconds since 1970, away from the edge of a 30-second step, so a code
/// made here is still the server's when it arrives.
fn steady_now() -> i64 {
    loop {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        if (3..totp::STEP - 3).contains(&now.rem_euclid(totp::STEP)) {
            return now;
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

#[test]
fn the_authenticator_guards_signing_in_and_gets_the_account_back() {
    let place = start();
    let base = place.base.as_str();
    let name = place.name("gala");
    let mut gala = Client::new(base, None);
    let made = gala.sign_up(&name, "Gala", "a long password").unwrap();

    let setup = gala.start_authenticator().unwrap();
    assert!(setup.uri.starts_with("otpauth://totp/Colophon:"));
    assert!(setup.uri.contains(&setup.secret));
    assert_eq!(gala.confirm_authenticator("000000").unwrap_err().code(), "wrong_code");
    // Codes from three steps in a row: the one before now confirms it,
    // now's signs in, the next gets the account back.
    let now = steady_now();
    let code = |step: i64| totp::code(&setup.secret, now + step * totp::STEP).unwrap();
    assert!(gala.confirm_authenticator(&code(-1)).unwrap().authenticator);

    // Without the code, only the right password hears that one is needed.
    let wrong = Client::new(base, None).log_in(&name, "not the password");
    assert_eq!(wrong.unwrap_err().code(), "wrong_password");
    let needed = Client::new(base, None).log_in(&name, "a long password");
    assert_eq!(needed.unwrap_err().code(), "code_needed");
    let bad = Client::new(base, None).log_in_with_code(&name, "a long password", "123456");
    assert_eq!(bad.unwrap_err().code(), "wrong_code");
    Client::new(base, None).log_in_with_code(&name, "a long password", &code(0)).unwrap();
    // A code works once.
    let reused = Client::new(base, None).log_in_with_code(&name, "a long password", &code(0));
    assert_eq!(reused.unwrap_err().code(), "wrong_code");
    // A backup code stands in for it.
    let mut backup = Client::new(base, None);
    backup.log_in_with_code(&name, "a long password", &made.backup_codes[0]).unwrap();

    Client::new(base, None).recover(&name, &code(1), "a new password").unwrap();
    let mut back = Client::new(base, None);
    let me = back.log_in_with_code(&name, "a new password", &made.backup_codes[1]).unwrap();
    assert!(me.authenticator);

    assert_eq!(back.remove_authenticator("a long password").unwrap_err().code(), "wrong_password");
    assert!(!back.remove_authenticator("a new password").unwrap().authenticator);
    Client::new(base, None).log_in(&name, "a new password").unwrap();
}

#[test]
fn progress_syncs_both_ways_and_makes_the_statistics() {
    let place = start();
    let laptop = account(&place, "cata");
    let dune = book("Dune", "Frank Herbert", Some("/works/OL1W"));
    let back = laptop
        .sync(&Sync {
            progress: vec![Progress { book: dune.clone(), progress: 0.4, finished: false, updated: 100 }],
            days: vec![
                Day { day: "2026-12-12".into(), seconds: 1200 },
                Day { day: "2026-12-13".into(), seconds: 600 },
            ],
        })
        .unwrap();
    assert_eq!(back.progress.len(), 1);
    // The phone has an older place: the laptop's stays.
    let phone = Client::new(&place.base, laptop.token().map(str::to_string));
    let back = phone
        .sync(&Sync {
            progress: vec![Progress { book: dune.clone(), progress: 0.1, finished: false, updated: 50 }],
            days: vec![Day { day: "2026-12-13".into(), seconds: 300 }],
        })
        .unwrap();
    assert_eq!(back.progress[0].progress, 0.4);
    assert_eq!(back.days.iter().map(|d| d.seconds).sum::<u32>(), 1800);
    phone
        .sync(&Sync {
            progress: vec![Progress { book: dune, progress: 1.0, finished: true, updated: 200 }],
            days: vec![],
        })
        .unwrap();
    let stats = laptop.stats("2026-12-13").unwrap();
    assert_eq!(stats.finished, 1);
    assert_eq!(stats.streak, 2);
    assert_eq!(stats.total_seconds, 1800);

    // A whole library at once, the same book twice: the newer place wins.
    let mut library: Vec<Progress> = (0..150)
        .map(|i| Progress {
            book: book(&format!("Book {i}"), "Somebody", None),
            progress: 0.5,
            finished: false,
            updated: 300,
        })
        .collect();
    library.push(Progress {
        book: book("Book 7", "Somebody", None),
        progress: 0.75,
        finished: false,
        updated: 301,
    });
    let back = laptop.sync(&Sync { progress: library, days: vec![] }).unwrap();
    assert_eq!(back.progress.len(), 151);
    let seventh = back.progress.iter().find(|p| p.book.title == "Book 7").unwrap();
    assert_eq!(seventh.progress, 0.75);
}

#[test]
fn friends_see_each_other_and_strangers_do_not() {
    let place = start();
    let ana = account(&place, "ana");
    let beto = account(&place, "beto");
    let caro = account(&place, "caro");
    let ficciones = book("Ficciones", "Jorge Luis Borges", Some("/works/OL2W"));
    ana.sync(&Sync {
        progress: vec![Progress { book: ficciones.clone(), progress: 0.5, finished: false, updated: 1 }],
        days: vec![],
    })
    .unwrap();
    ana.set_favorites(&[Favorite { book: ficciones.clone(), note: "Every story is a world.".into() }])
        .unwrap();
    ana.rate(&Rating { book: ficciones.clone(), stars: 5, review: String::new() }).unwrap();

    // A friends-only profile shows strangers the name alone.
    let seen = beto.profile(&place.name("ana")).unwrap();
    assert!(!seen.visible && seen.favorites.is_empty());
    assert_eq!(beto.befriend(&place.name("ana")).unwrap(), Relation::Asked);
    assert_eq!(ana.friends().unwrap().incoming[0].username, place.name("beto"));
    assert_eq!(ana.befriend(&place.name("beto")).unwrap(), Relation::Friend);
    let seen = beto.profile(&place.name("ana")).unwrap();
    assert!(seen.visible);
    assert_eq!(seen.favorites[0].note, "Every story is a world.");
    assert_eq!(seen.reading[0].progress, 0.5);
    assert_eq!(beto.friends().unwrap().friends[0].reading.as_ref().unwrap().book.title, "Ficciones");

    // Activity: started, favorited, rated.
    let feed = beto.feed().unwrap();
    assert_eq!(feed.len(), 3);
    assert!(caro.feed().unwrap().is_empty());
    // The rating carries its review as it reads now.
    ana.rate(&Rating { book: ficciones.clone(), stars: 5, review: "Read it twice.".into() }).unwrap();
    let feed = beto.feed().unwrap();
    let rated = feed.iter().find(|e| e.kind == EventKind::Rated).unwrap();
    assert_eq!((rated.detail.as_str(), rated.review.as_str()), ("5", "Read it twice."));
    assert!(feed.iter().filter(|e| e.kind != EventKind::Rated).all(|e| e.review.is_empty()));

    // Comparing, and a recommendation only the friend sees.
    beto.sync(&Sync {
        progress: vec![Progress { book: ficciones.clone(), progress: 0.2, finished: false, updated: 1 }],
        days: vec![],
    })
    .unwrap();
    let shared = ana.compare(&place.name("beto")).unwrap();
    assert_eq!((shared[0].mine, shared[0].theirs, shared[0].my_stars), (0.5, 0.2, Some(5)));
    let aleph = book("El Aleph", "Jorge Luis Borges", Some("/works/OL3W"));
    ana.recommend(&Recommend { to: place.name("beto"), book: aleph.clone(), note: "After Ficciones".into() })
        .unwrap();
    assert!(caro.recommend(&Recommend { to: place.name("beto"), book: aleph, note: String::new() }).is_err());
    let signals = beto.signals().unwrap();
    assert_eq!(signals.friends[0].book.title, "El Aleph");

    // Blocking ends it all, both ways.
    beto.block(&place.name("ana")).unwrap();
    assert!(ana.profile(&place.name("beto")).is_err());
    assert!(ana.friends().unwrap().friends.is_empty());
    assert!(ana.find_people(&place.name("be")).unwrap().is_empty());
    assert_eq!(caro.find_people(&place.name("be")).unwrap()[0].username, place.name("beto"));
    caro.report(&Report { username: place.name("beto"), reason: "spam".into() }).unwrap();
}

#[test]
fn a_group_reads_a_book_together() {
    let place = start();
    let ana = account(&place, "ana");
    let beto = account(&place, "beto");
    let caro = account(&place, "caro");
    beto.befriend(&place.name("ana")).unwrap();
    ana.befriend(&place.name("beto")).unwrap();
    let book = book("Rayuela", "Julio Cortázar", None);
    assert!(
        ana.new_group(&NewGroup {
            name: "Rayuela".into(),
            book: book.clone(),
            invite: vec![place.name("caro")]
        })
        .is_err()
    );
    let group =
        ana.new_group(&NewGroup { name: "Club".into(), book, invite: vec![place.name("beto")] }).unwrap();
    assert_eq!(group.members.len(), 2);
    assert!(!beto.group(group.id).unwrap().joined);
    beto.join_group(group.id).unwrap();
    ana.group_progress(group.id, 0.3).unwrap();
    let seen = beto.group_progress(group.id, 0.1).unwrap();
    assert!(seen.joined);
    assert_eq!(seen.members.iter().find(|m| m.person.username == place.name("ana")).unwrap().progress, 0.3);
    beto.group_target(group.id, &GroupTarget { target: Some(0.5), target_day: Some("2026-12-20".into()) })
        .unwrap();
    assert_eq!(ana.groups().unwrap()[0].target, Some(0.5));
    // Group progress is apart from each one's own.
    assert!(ana.sync(&Sync::default()).unwrap().progress.is_empty());
    assert!(caro.group(group.id).is_err());
    beto.leave_group(group.id).unwrap();
    ana.leave_group(group.id).unwrap();
    assert!(ana.groups().unwrap().is_empty());
}

#[test]
fn a_picture_comes_back_as_it_went() {
    let place = start();
    let ana = account(&place, "ana");
    assert!(ana.set_avatar(b"not a jpeg".to_vec()).is_err());
    let jpeg = vec![0xff, 0xd8, 0xff, 0xe0, 1, 2, 3];
    ana.set_avatar(jpeg.clone()).unwrap();
    assert!(ana.me().unwrap().has_avatar);
    assert_eq!(ana.avatar(&place.name("ana")).unwrap(), jpeg);
    // The largest picture there may be, and one byte more.
    let mut large = vec![0xff, 0xd8];
    large.extend((0..MAX_AVATAR - 2).map(|i| (i * 7 % 251) as u8));
    ana.set_avatar(large.clone()).unwrap();
    assert_eq!(ana.avatar(&place.name("ana")).unwrap(), large);
    large.push(0);
    assert!(ana.set_avatar(large).is_err());
    // Others see it only when they may see the reader at all.
    let beto = account(&place, "beto");
    assert_eq!(beto.avatar(&place.name("ana")).unwrap().len(), MAX_AVATAR);
    ana.block(&place.name("beto")).unwrap();
    assert!(beto.avatar(&place.name("ana")).is_err());
}
