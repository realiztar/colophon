//! The app's client against a real server, on a free port of this computer.

use colophon_connect::store::Store;
use colophon_connect::{Server, serve};
use colophon_connect_api::client::{Client, Error};
use colophon_connect_api::*;

fn start() -> String {
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async move {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            send.send(listener.local_addr().unwrap()).unwrap();
            serve(listener, Server::new(Store::open(":memory:").unwrap())).await.unwrap();
        });
    });
    format!("http://{}", receive.recv().unwrap())
}

fn account(base: &str, name: &str) -> Client {
    let mut client = Client::new(base, None);
    client
        .sign_up(&SignUp {
            username: name.into(),
            display_name: name.to_uppercase(),
            password: "a long password".into(),
        })
        .unwrap();
    client
}

fn book(title: &str, author: &str, work: Option<&str>) -> BookRef {
    let key = format!("{}|{}", title.to_lowercase(), author.to_lowercase());
    BookRef::new(title, author, &key, work, None)
}

#[test]
fn an_account_signs_up_in_and_out_and_goes() {
    let base = start();
    let mut ana = account(&base, "ana");
    assert_eq!(ana.me().unwrap().display_name, "ANA");
    let again = Client::new(&base, None).sign_up(&SignUp {
        username: "ana".into(),
        display_name: "x".into(),
        password: "a long password".into(),
    });
    assert_eq!(again.unwrap_err().code(), "taken");
    let short = Client::new(&base, None).sign_up(&SignUp {
        username: "bea".into(),
        display_name: "x".into(),
        password: "short".into(),
    });
    assert_eq!(short.unwrap_err().code(), "short_password");

    let mut other = Client::new(&base, None);
    let wrong = other.log_in(&LogIn { username: "ana".into(), password: "nope nope".into() });
    assert_eq!(wrong.unwrap_err().code(), "wrong_password");
    other.log_in(&LogIn { username: "Ana".into(), password: "a long password".into() }).unwrap();
    other.change_me(&MeChange { bio: Some("Reads at night.".into()), ..MeChange::default() }).unwrap();
    assert_eq!(ana.me().unwrap().bio, "Reads at night.");

    ana.log_out().unwrap();
    assert_eq!(Client::new(&base, Some("made up".into())).me().unwrap_err(), Error::SignedOut);
    assert!(other.export().unwrap().contains("Reads at night."));
    assert_eq!(other.delete_account("wrong one").unwrap_err().code(), "wrong_password");
    other.delete_account("a long password").unwrap();
    let gone = Client::new(&base, None)
        .log_in(&LogIn { username: "ana".into(), password: "a long password".into() });
    assert_eq!(gone.unwrap_err().code(), "wrong_password");
}

#[test]
fn progress_syncs_both_ways_and_makes_the_statistics() {
    let base = start();
    let laptop = account(&base, "cata");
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
    let phone = Client::new(&base, laptop.token().map(str::to_string));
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
}

#[test]
fn friends_see_each_other_and_strangers_do_not() {
    let base = start();
    let ana = account(&base, "ana");
    let beto = account(&base, "beto");
    let caro = account(&base, "caro");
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
    let seen = beto.profile("ana").unwrap();
    assert!(!seen.visible && seen.favorites.is_empty());
    assert_eq!(beto.befriend("ana").unwrap(), Relation::Asked);
    assert_eq!(ana.friends().unwrap().incoming[0].username, "beto");
    assert_eq!(ana.befriend("beto").unwrap(), Relation::Friend);
    let seen = beto.profile("ana").unwrap();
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
    let shared = ana.compare("beto").unwrap();
    assert_eq!((shared[0].mine, shared[0].theirs, shared[0].my_stars), (0.5, 0.2, Some(5)));
    let aleph = book("El Aleph", "Jorge Luis Borges", Some("/works/OL3W"));
    ana.recommend(&Recommend { to: "beto".into(), book: aleph.clone(), note: "After Ficciones".into() })
        .unwrap();
    assert!(caro.recommend(&Recommend { to: "beto".into(), book: aleph, note: String::new() }).is_err());
    let signals = beto.signals().unwrap();
    assert_eq!(signals.friends[0].book.title, "El Aleph");

    // Blocking ends it all, both ways.
    beto.block("ana").unwrap();
    assert!(ana.profile("beto").is_err());
    assert!(ana.friends().unwrap().friends.is_empty());
    assert!(ana.find_people("be").unwrap().is_empty());
    assert_eq!(caro.find_people("be").unwrap()[0].username, "beto");
    caro.report(&Report { username: "beto".into(), reason: "spam".into() }).unwrap();
}

#[test]
fn a_group_reads_a_book_together() {
    let base = start();
    let ana = account(&base, "ana");
    let beto = account(&base, "beto");
    let caro = account(&base, "caro");
    beto.befriend("ana").unwrap();
    ana.befriend("beto").unwrap();
    let book = book("Rayuela", "Julio Cortázar", None);
    assert!(
        ana.new_group(&NewGroup { name: "Rayuela".into(), book: book.clone(), invite: vec!["caro".into()] })
            .is_err()
    );
    let group = ana.new_group(&NewGroup { name: "Club".into(), book, invite: vec!["beto".into()] }).unwrap();
    assert_eq!(group.members.len(), 2);
    assert!(!beto.group(group.id).unwrap().joined);
    beto.join_group(group.id).unwrap();
    ana.group_progress(group.id, 0.3).unwrap();
    let seen = beto.group_progress(group.id, 0.1).unwrap();
    assert!(seen.joined);
    assert_eq!(seen.members.iter().find(|m| m.person.username == "ana").unwrap().progress, 0.3);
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
    let base = start();
    let ana = account(&base, "ana");
    assert!(ana.set_avatar(b"not a jpeg".to_vec()).is_err());
    let jpeg = vec![0xff, 0xd8, 0xff, 0xe0, 1, 2, 3];
    ana.set_avatar(jpeg.clone()).unwrap();
    assert!(ana.me().unwrap().has_avatar);
    assert_eq!(ana.avatar("ana").unwrap(), jpeg);
}
