//! Colophon Connect in the app: the optional account. Signing in and out,
//! syncing each book's progress and the time read each day, the profile
//! and its favorites, stars, friends and what they do, reading a book
//! together, and the statistics.
//!
//! Nothing here runs unless the reader signs in. The session's token is
//! kept in the system's safe, like the assistant's keys; the books
//! themselves never leave the device, only their titles and authors with
//! how far each one is. Calls to the server run on a thread of their own,
//! one after the other; their answers come back to the interface's thread.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::time::Duration;

use chrono::{Datelike, Local, NaiveDate, Utc};
use colophon_connect_api::client::{Client, Error, NewAccount};
use colophon_connect_api::{
    BookRef, Day, Event, EventKind, Favorite, Friends, Group, GroupTarget, MAX_FAVORITES, MAX_NOTE,
    MAX_REVIEW, MIN_PASSWORD, Me, MeChange, NewGroup, Person, Profile, Progress, Rating, Reading, Recommend,
    Relation, Report, Shared, Signals, Stats, Sync, valid_username,
};
use colophon_spike_ui::discover::{self as found, Cache, Work};
use slint::{
    ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer, TimerMode, VecModel,
};

use crate::ui::{
    App, Connect, Fav, FeedLine, Finds, GroupRow, MemberRow, PersonRow, Pick, Rated, ReadingRow, SharedRow,
    YearBar,
};
use crate::{home, secrets, with_state};

/// The name the session's token is kept under in the system's safe.
const TOKEN: &str = "connect-token";
/// How often to sync while the app is open and signed in.
const SYNC_EVERY: Duration = Duration::from_secs(5 * 60);
/// Covers of books not in the library, as tall as the cards need.
const COVER_HEIGHT: u32 = 240;
/// Days of reading time sent: the server keeps them all, a year is plenty
/// to catch up.
const DAYS_SENT: usize = 400;

type Job = Box<dyn FnOnce(&mut Client) + Send>;

struct Conn {
    /// The library's folder: the account as last seen, for when the server
    /// can't be reached.
    data: PathBuf,
    cache: Cache,
    server: String,
    worker: Sender<Job>,
    spanish: bool,
    /// Signed in.
    me: Option<Me>,
    favorites: Vec<Favorite>,
    ratings: Vec<Rating>,
    /// The reader's own books in progress and finished, as the server
    /// shows them to others.
    reading: Vec<Reading>,
    finished: u32,
    /// The library's size when the covers of the way in were chosen.
    showcase_for: Option<usize>,
    friends: Friends,
    found: Vec<Person>,
    searched: bool,
    search: u64,
    feed: Vec<Event>,
    /// The feed was asked for since signing in.
    feed_asked: bool,
    groups: Vec<Group>,
    /// The group whose page is open.
    group: Option<i64>,
    /// The group being read, while the reader is open for it.
    reading_group: Option<i64>,
    /// The profile open, and the books both have read.
    person: Option<String>,
    profile: Option<Profile>,
    shared: Vec<Shared>,
    picked_friends: Vec<bool>,
    stats: Option<Stats>,
    synced_at: Option<i64>,
    syncing: bool,
    /// The library's book on the detail screen.
    detail: Option<usize>,
    avatars: HashMap<String, Image>,
    avatars_asked: HashSet<String>,
    /// Covers by the book's key.
    covers: HashMap<String, Image>,
    covers_asked: HashSet<String>,
    _every: Timer,
    soon: Timer,
    search_timer: Timer,
}

thread_local! {
    static CONN: RefCell<Option<Conn>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Conn) -> R) -> Option<R> {
    CONN.with(|c| match c.try_borrow_mut() {
        Ok(mut c) => c.as_mut().map(f),
        Err(_) => {
            log::error!("connect: state already in use");
            None
        }
    })
}

/// Runs `work` with the client on Connect's thread, then `then` with its
/// answer on the interface's.
fn ask<T: Send + 'static>(
    app: &App,
    work: impl FnOnce(&mut Client) -> T + Send + 'static,
    then: impl FnOnce(&App, T) + Send + 'static,
) {
    let Some(worker) = with(|c| c.worker.clone()) else { return };
    let weak = app.as_weak();
    let job: Job = Box::new(move |client| {
        let answer = work(client);
        let _ = weak.upgrade_in_event_loop(move |app| then(&app, answer));
    });
    let _ = worker.send(job);
}

fn spawn_worker(server: &str, token: Option<String>) -> Sender<Job> {
    let (send, receive) = mpsc::channel::<Job>();
    let server = server.to_string();
    let spawned = std::thread::Builder::new().name("connect".into()).spawn(move || {
        let mut client = Client::new(&server, token);
        while let Ok(job) = receive.recv() {
            job(&mut client);
        }
    });
    if let Err(e) = spawned {
        log::error!("connect: {e}");
    }
    send
}

fn spanish() -> bool {
    with_state(|s| s.lang.is_spanish()).unwrap_or(true)
}

fn tr(spanish: bool, es: &str, en: &str) -> String {
    if spanish { es.to_string() } else { en.to_string() }
}

/// A book as Connect names it: by its title and author reduced, so that
/// the same book is the same in the library, in Discover and on another
/// device; Open Library's work and cover go along when they are known.
fn book_ref(title: &str, author: &str, work: Option<&str>, cover: Option<u64>) -> BookRef {
    let key = found::match_key(title, author);
    BookRef {
        id: format!("m:{key}"),
        key,
        title: title.trim().to_string(),
        author: author.trim().to_string(),
        work: work.map(str::to_string),
        cover,
    }
}

/// Book `index` of the library, as Connect knows it: by the file's title
/// and author, or by the book the reader picked for it.
fn library_book(index: usize) -> Option<BookRef> {
    let key = with_state(|s| s.books.get(index).map(|b| b.key.clone())).flatten()?;
    let (title, author, work, cover) = crate::curate::identity(&key)?;
    Some(book_ref(&title, &author, work.as_deref(), cover))
}

fn work_book(work: &Work) -> BookRef {
    book_ref(&work.title, work.authors.first().map_or("", String::as_str), Some(&work.key), work.cover)
}

/// The library's books by their Connect key.
fn library_keys() -> HashMap<String, usize> {
    let books = with_state(|s| s.books.iter().map(|b| b.key.clone()).collect::<Vec<_>>()).unwrap_or_default();
    let mut keys = HashMap::new();
    for (i, key) in books.iter().enumerate() {
        if let Some((title, author, _, _)) = crate::curate::identity(key) {
            // Two copies of a book: the first one added.
            keys.entry(found::match_key(&title, &author)).or_insert(i);
        }
    }
    keys
}

/// The reader's message for what went wrong.
fn problem_text(e: &Error, spanish: bool) -> String {
    let t = |es: &str, en: &str| tr(spanish, es, en);
    match e {
        Error::Offline(_) => t(
            "No se pudo hablar con el servidor de Connect. ¿Tenés conexión?",
            "Couldn't reach the Connect server. Are you online?",
        ),
        Error::SignedOut => t("La sesión terminó: entrá de nuevo.", "Your session ended: sign in again."),
        Error::Refused { code, message, .. } => match code.as_str() {
            "taken" => t("Ese usuario ya existe: elegí otro.", "That username is taken: choose another."),
            "username" => t(
                "El usuario lleva de 3 a 24 letras minúsculas, números, puntos o guiones bajos.",
                "A username has 3 to 24 lowercase letters, digits, dots or underscores.",
            ),
            "short_password" => {
                t("La contraseña necesita 8 caracteres o más.", "The password needs 8 characters or more.")
            }
            "empty_name" => t("Escribí tu nombre.", "Write your name."),
            "wrong_password" => {
                t("El usuario y la contraseña no coinciden.", "That username and password don't match.")
            }
            "too_many" => {
                t("Demasiados intentos. Esperá unos minutos.", "Too many tries. Wait a few minutes.")
            }
            "code_needed" => t(
                "Tu cuenta tiene autenticador: escribí el código que muestra, o uno de respaldo.",
                "Your account has an authenticator: write the code it shows, or a backup code.",
            ),
            "wrong_code" => t(
                "Ese código no sirve. Fijate que sea el de ahora; cada código sirve una sola vez.",
                "That code doesn't work. Check it's the current one; each code works only once.",
            ),
            "no_setup" => {
                t("Empezá de nuevo a agregar el autenticador.", "Start adding the authenticator again.")
            }
            "no_authenticator" => t(
                "Este servidor todavía no puede usar autenticadores.",
                "This server can't use authenticators yet.",
            ),
            "picture" => t(
                "La foto tiene que ser un JPEG de hasta 256 KB.",
                "The picture must be a JPEG of up to 256 KB.",
            ),
            "not_friends" => t("Eso es solo entre amigos.", "That's only between friends."),
            "not_found" => t("No se encontró.", "Not found."),
            _ => message.clone(),
        },
    }
}

/// A call failed: signed out elsewhere means signed out here too; the rest
/// is told in a notice.
fn failed(app: &App, e: &Error, quiet: bool) {
    log::warn!("connect: {e}");
    if *e == Error::SignedOut {
        forget(app);
        crate::notify(app, problem_text(e, spanish()));
    } else if !quiet {
        crate::notify(app, problem_text(e, spanish()));
    }
}

pub fn connect(app: &App, data: &Path, cache: PathBuf, own_library: bool) {
    let c = app.global::<Connect>();
    if c.get_server().trim().is_empty()
        && let Some(server) = option_env!("COLOPHON_CONNECT_URL")
    {
        c.set_server(server.into());
    }
    let server = c.get_server().trim().to_string();
    // The test library is for measurements: no account there.
    let token = if own_library { secrets::load(TOKEN) } else { None };
    let worker = spawn_worker(&server, token.clone());
    let every = Timer::default();
    let weak = app.as_weak();
    every.start(TimerMode::Repeated, SYNC_EVERY, move || {
        if let Some(app) = weak.upgrade() {
            sync(&app);
        }
    });
    CONN.with(|conn| {
        *conn.borrow_mut() = Some(Conn {
            data: data.to_path_buf(),
            cache: Cache::new(cache),
            server,
            worker,
            spanish: spanish(),
            me: None,
            favorites: Vec::new(),
            ratings: Vec::new(),
            reading: Vec::new(),
            finished: 0,
            showcase_for: None,
            friends: Friends::default(),
            found: Vec::new(),
            searched: false,
            search: 0,
            feed: Vec::new(),
            feed_asked: false,
            groups: Vec::new(),
            group: None,
            reading_group: None,
            person: None,
            profile: None,
            shared: Vec::new(),
            picked_friends: Vec::new(),
            stats: None,
            synced_at: None,
            syncing: false,
            detail: None,
            avatars: HashMap::new(),
            avatars_asked: HashSet::new(),
            covers: HashMap::new(),
            covers_asked: HashSet::new(),
            _every: every,
            soon: Timer::default(),
            search_timer: Timer::default(),
        });
    });
    wire(app);
    show_showcase(app);
    if token.is_some() {
        // Signed in before: the account as last seen at once, then fresh.
        let cached = std::fs::read_to_string(data.join("connect-account.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<Me>(&text).ok());
        signed_in(app, cached.unwrap_or_default());
        ask(
            app,
            |c| c.me(),
            |app, me| match me {
                Ok(me) => {
                    keep_me(&me);
                    with(|c| c.me = Some(me));
                    show_me(app);
                }
                Err(e) => failed(app, &e, true),
            },
        );
    }
}

/// The language changed: the texts made here.
pub fn language_changed(app: &App) {
    with(|c| {
        c.spanish = spanish();
        // The classics among the covers have their names in each language.
        c.showcase_for = None;
    });
    repaint(app);
    show_showcase(app);
}

fn wire(app: &App) {
    let c = app.global::<Connect>();

    let weak = app.as_weak();
    c.on_sign_in(move |username, password, code| {
        if let Some(app) = weak.upgrade() {
            let way = if code.trim().is_empty() { Way::SignIn } else { Way::Code(code.to_string()) };
            sign_in(&app, &username, &password, way);
        }
    });
    let weak = app.as_weak();
    c.on_sign_up(move |username, name, password| {
        if let Some(app) = weak.upgrade() {
            sign_in(&app, &username, &password, Way::SignUp(name.to_string()));
        }
    });
    let weak = app.as_weak();
    c.on_recover(move |username, code, password| {
        if let Some(app) = weak.upgrade() {
            if code.trim().is_empty() {
                app.global::<Connect>().set_problem(
                    tr(
                        spanish(),
                        "Escribí el código de tu autenticador o uno de respaldo.",
                        "Write your authenticator's code or a backup code.",
                    )
                    .into(),
                );
                return;
            }
            sign_in(&app, &username, &password, Way::Recover(code.to_string()));
        }
    });
    wire_security(app);
    let weak = app.as_weak();
    c.on_server_edited(move |server| {
        let Some(app) = weak.upgrade() else { return };
        let server = server.trim().to_string();
        app.global::<Connect>().set_problem(SharedString::default());
        if !server.is_empty() && !Client::address_ok(&server) {
            app.global::<Connect>().set_problem(
                tr(
                    spanish(),
                    "La dirección tiene que empezar con https://",
                    "The address must start with https://",
                )
                .into(),
            );
        }
        with(|c| c.server = server.clone());
        ask(&app, move |c| *c = Client::new(&server, None), |_, ()| {});
    });
    let weak = app.as_weak();
    c.on_sign_out(move || {
        let Some(app) = weak.upgrade() else { return };
        ask(
            &app,
            |c| {
                let _ = c.log_out();
            },
            |_, ()| {},
        );
        forget(&app);
    });
    let weak = app.as_weak();
    c.on_sync_now(move || {
        if let Some(app) = weak.upgrade() {
            sync(&app);
            section_shown(&app, app.global::<Connect>().get_section());
        }
    });
    let weak = app.as_weak();
    c.on_section_shown(move |section| {
        if let Some(app) = weak.upgrade() {
            section_shown(&app, section);
        }
    });
    // A part of Connect turned on or off: the friends' page shows a part
    // that is on, and what turned on loads.
    let weak = app.as_weak();
    c.on_parts_changed(move || {
        let Some(app) = weak.upgrade() else { return };
        let connect = app.global::<Connect>();
        let section = connect.get_section();
        if (1..=3).contains(&section) && !part_on(&app, section) {
            connect.set_section(if connect.get_any_social() { connect.get_first_social() } else { 0 });
        }
        if with(|c| c.me.is_some()).unwrap_or(false) {
            section_shown(&app, connect.get_section());
            if part_on(&app, 1) {
                load_friends(&app);
            }
        }
    });
    let weak = app.as_weak();
    app.on_connect_shown(move |shown| {
        let Some(app) = weak.upgrade() else { return };
        if shown && !with(|c| c.me.is_some()).unwrap_or(false) {
            show_showcase(&app);
        }
        if shown && with(|c| c.me.is_some()).unwrap_or(false) {
            section_shown(&app, app.global::<Connect>().get_section());
            // Not more than once a minute just for looking.
            let stale =
                with(|c| c.synced_at.is_none_or(|at| Utc::now().timestamp() - at > 60)).unwrap_or(false);
            if stale {
                sync(&app);
            }
        }
    });

    // The profile.
    let weak = app.as_weak();
    c.on_save_profile(move |name, bio| {
        let Some(app) = weak.upgrade() else { return };
        let change = MeChange {
            display_name: Some(name.trim().to_string()),
            bio: Some(bio.trim().chars().take(colophon_connect_api::MAX_BIO).collect()),
            ..MeChange::default()
        };
        change_me(&app, change);
    });
    let weak = app.as_weak();
    c.on_public_changed(move |public| {
        if let Some(app) = weak.upgrade() {
            change_me(&app, MeChange { public: Some(public), ..MeChange::default() });
        }
    });
    let weak = app.as_weak();
    c.on_ranked_changed(move |ranked| {
        if let Some(app) = weak.upgrade() {
            change_me(&app, MeChange { ranked: Some(ranked), ..MeChange::default() });
        }
    });
    let weak = app.as_weak();
    c.on_pick_avatar(move || {
        if let Some(app) = weak.upgrade() {
            pick_avatar(&app);
        }
    });
    let weak = app.as_weak();
    c.on_note_edited(move |index, note| {
        let Some(app) = weak.upgrade() else { return };
        let note: String = note.trim().chars().take(MAX_NOTE).collect();
        let changed = with(|c| match c.favorites.get_mut(index.max(0) as usize) {
            Some(f) if f.note != note => {
                f.note = note;
                true
            }
            _ => false,
        })
        .unwrap_or(false);
        if changed {
            send_favorites(&app);
        }
    });
    let weak = app.as_weak();
    c.on_move_favorite(move |index, step| {
        let Some(app) = weak.upgrade() else { return };
        let moved = with(|c| {
            let from = index.max(0) as usize;
            let to = from as i64 + i64::from(step);
            if from >= c.favorites.len() || to < 0 || to as usize >= c.favorites.len() {
                return false;
            }
            c.favorites.swap(from, to as usize);
            true
        })
        .unwrap_or(false);
        if moved {
            show_favorites(&app);
            send_favorites(&app);
        }
    });
    let weak = app.as_weak();
    c.on_remove_favorite(move |index| {
        let Some(app) = weak.upgrade() else { return };
        with(|c| {
            let index = index.max(0) as usize;
            if index < c.favorites.len() {
                c.favorites.remove(index);
            }
        });
        show_favorites(&app);
        send_favorites(&app);
        detail_changed(&app);
    });
    let weak = app.as_weak();
    c.on_export_data(move || {
        let Some(app) = weak.upgrade() else { return };
        ask(
            &app,
            |c| c.export(),
            |app, answer| match answer {
                Ok(text) => {
                    let Some(dir) = with(|c| c.data.clone()) else { return };
                    let path = dir.join("colophon-connect-export.json");
                    let spanish = spanish();
                    match std::fs::write(&path, text) {
                        Ok(()) => crate::notify(
                            app,
                            format!("{} {}", tr(spanish, "Guardado en", "Saved in"), path.display()),
                        ),
                        Err(e) => crate::notify(app, e.to_string()),
                    }
                }
                Err(e) => failed(app, &e, false),
            },
        );
    });
    let weak = app.as_weak();
    c.on_delete_account(move |password| {
        let Some(app) = weak.upgrade() else { return };
        let password = password.to_string();
        app.global::<Connect>().set_busy(true);
        ask(
            &app,
            move |c| c.delete_account(&password),
            |app, answer| {
                app.global::<Connect>().set_busy(false);
                match answer {
                    Ok(()) => {
                        forget(app);
                        crate::notify(
                            app,
                            tr(
                                spanish(),
                                "Tu cuenta de Connect se borró.",
                                "Your Connect account was deleted.",
                            ),
                        );
                    }
                    Err(e) => failed(app, &e, false),
                }
            },
        );
    });

    // Friends.
    let weak = app.as_weak();
    c.on_search_people(move |text| {
        let Some(app) = weak.upgrade() else { return };
        search_people(&app, text.trim().to_string());
    });
    let weak = app.as_weak();
    c.on_befriend(move |username| {
        let Some(app) = weak.upgrade() else { return };
        let username = username.to_string();
        ask(
            &app,
            move |c| c.befriend(&username),
            |app, answer| match answer {
                Ok(_) => people_changed(app),
                Err(e) => failed(app, &e, false),
            },
        );
    });
    let weak = app.as_weak();
    c.on_unfriend(move |username| {
        let Some(app) = weak.upgrade() else { return };
        let username = username.to_string();
        ask(
            &app,
            move |c| c.unfriend(&username),
            |app, answer| match answer {
                Ok(()) => people_changed(app),
                Err(e) => failed(app, &e, false),
            },
        );
    });
    let weak = app.as_weak();
    c.on_open_person(move |username| {
        if let Some(app) = weak.upgrade() {
            open_person(&app, username.to_string());
        }
    });
    let weak = app.as_weak();
    c.on_close_person(move || {
        let Some(app) = weak.upgrade() else { return };
        with(|c| {
            c.person = None;
            c.profile = None;
            c.shared.clear();
        });
        let connect = app.global::<Connect>();
        connect.set_recommend_open(false);
        connect.set_person_open(false);
    });
    let weak = app.as_weak();
    c.on_block(move |username| {
        let Some(app) = weak.upgrade() else { return };
        let username = username.to_string();
        ask(
            &app,
            move |c| c.block(&username),
            |app, answer| match answer {
                Ok(()) => {
                    app.global::<Connect>().set_person_open(false);
                    crate::notify(
                        app,
                        tr(
                            spanish(),
                            "Bloqueado: no te va a ver ni escribir.",
                            "Blocked: they won't see you or reach you.",
                        ),
                    );
                    people_changed(app);
                }
                Err(e) => failed(app, &e, false),
            },
        );
    });
    let weak = app.as_weak();
    c.on_report(move |username, reason| {
        let Some(app) = weak.upgrade() else { return };
        let report = Report { username: username.to_string(), reason: reason.trim().to_string() };
        ask(
            &app,
            move |c| c.report(&report),
            |app, answer| match answer {
                Ok(()) => crate::notify(
                    app,
                    tr(spanish(), "Gracias: el aviso llegó.", "Thank you: the report was sent."),
                ),
                Err(e) => failed(app, &e, false),
            },
        );
    });
    let weak = app.as_weak();
    c.on_open_recommend(move || {
        let Some(app) = weak.upgrade() else { return };
        let connect = app.global::<Connect>();
        connect.set_pick_books(ModelRc::new(VecModel::from(library_picks())));
        connect.set_recommend_open(true);
    });
    let weak = app.as_weak();
    c.on_recommend(move |book, note| {
        let Some(app) = weak.upgrade() else { return };
        let (Some(book), Some(to)) =
            (library_book(book.max(0) as usize), with(|c| c.person.clone()).flatten())
        else {
            return;
        };
        let recommend = Recommend { to, book, note: note.trim().chars().take(MAX_NOTE).collect() };
        app.global::<Connect>().set_recommend_open(false);
        ask(
            &app,
            move |c| c.recommend(&recommend),
            |app, answer| match answer {
                Ok(()) => crate::notify(app, tr(spanish(), "Recomendación enviada.", "Recommendation sent.")),
                Err(e) => failed(app, &e, false),
            },
        );
    });

    // Reading together.
    let weak = app.as_weak();
    c.on_open_group(move |id| {
        if let Some(app) = weak.upgrade() {
            open_group(&app, i64::from(id));
        }
    });
    let weak = app.as_weak();
    c.on_close_group(move || {
        let Some(app) = weak.upgrade() else { return };
        with(|c| c.group = None);
        app.global::<Connect>().set_group_open(false);
    });
    let weak = app.as_weak();
    c.on_join_group(move |id| {
        let Some(app) = weak.upgrade() else { return };
        let id = i64::from(id);
        ask(
            &app,
            move |c| c.join_group(id),
            |app, answer| match answer {
                Ok(group) => group_arrived(app, group),
                Err(e) => failed(app, &e, false),
            },
        );
    });
    let weak = app.as_weak();
    c.on_leave_group(move |id| {
        let Some(app) = weak.upgrade() else { return };
        let id = i64::from(id);
        ask(
            &app,
            move |c| c.leave_group(id),
            move |app, answer| match answer {
                Ok(()) => {
                    with(|c| {
                        c.groups.retain(|g| g.id != id);
                        c.group = None;
                    });
                    app.global::<Connect>().set_group_open(false);
                    show_groups(app);
                }
                Err(e) => failed(app, &e, false),
            },
        );
    });
    let weak = app.as_weak();
    c.on_set_target(move |target, days| {
        let Some(app) = weak.upgrade() else { return };
        let Some(id) = with(|c| c.group).flatten() else { return };
        let goal = if target < 0.0 {
            GroupTarget::default()
        } else {
            let day = Local::now().date_naive() + chrono::Days::new(days.max(1) as u64);
            GroupTarget { target: Some(target.clamp(0.0, 1.0)), target_day: Some(day.to_string()) }
        };
        ask(
            &app,
            move |c| c.group_target(id, &goal),
            |app, answer| match answer {
                Ok(group) => group_arrived(app, group),
                Err(e) => failed(app, &e, false),
            },
        );
    });
    let weak = app.as_weak();
    c.on_read_group(move || {
        if let Some(app) = weak.upgrade() {
            read_group(&app);
        }
    });
    let weak = app.as_weak();
    c.on_new_group(move || {
        let Some(app) = weak.upgrade() else { return };
        let connect = app.global::<Connect>();
        connect.set_problem(SharedString::default());
        connect.set_pick_books(ModelRc::new(VecModel::from(library_picks())));
        with(|c| c.picked_friends = vec![false; c.friends.friends.len()]);
        show_friend_picks(&app);
        connect.set_new_group_open(true);
    });
    let weak = app.as_weak();
    c.on_toggle_friend(move |index| {
        let Some(app) = weak.upgrade() else { return };
        with(|c| {
            if let Some(p) = c.picked_friends.get_mut(index.max(0) as usize) {
                *p = !*p;
            }
        });
        show_friend_picks(&app);
    });
    let weak = app.as_weak();
    c.on_create_group(move |name, book| {
        let Some(app) = weak.upgrade() else { return };
        let Some(book) = library_book(book.max(0) as usize) else { return };
        let invite = with(|c| {
            c.friends
                .friends
                .iter()
                .zip(&c.picked_friends)
                .filter(|(_, picked)| **picked)
                .map(|(f, _)| f.person.username.clone())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
        let group = NewGroup { name: name.trim().to_string(), book, invite };
        let connect = app.global::<Connect>();
        connect.set_busy(true);
        connect.set_problem(SharedString::default());
        ask(
            &app,
            move |c| c.new_group(&group),
            |app, answer| {
                let connect = app.global::<Connect>();
                connect.set_busy(false);
                match answer {
                    Ok(group) => {
                        connect.set_new_group_open(false);
                        let id = group.id;
                        group_arrived(app, group);
                        open_group(app, id);
                    }
                    Err(e) => connect.set_problem(problem_text(&e, spanish()).into()),
                }
            },
        );
    });

    // Stars and favorites, from the library's detail and Discover's.
    let weak = app.as_weak();
    c.on_rate(move |index, stars| {
        let Some(app) = weak.upgrade() else { return };
        if let Some(book) = library_book(index.max(0) as usize) {
            rate(&app, book, stars);
        }
    });
    let weak = app.as_weak();
    c.on_review(move |index, text| {
        let Some(app) = weak.upgrade() else { return };
        if let Some(book) = library_book(index.max(0) as usize) {
            review(&app, book, &text);
        }
    });
    let weak = app.as_weak();
    c.on_favorite(move |index, on| {
        let Some(app) = weak.upgrade() else { return };
        if let Some(book) = library_book(index.max(0) as usize) {
            favorite(&app, book, on);
        }
    });
    let finds = app.global::<Finds>();
    let weak = app.as_weak();
    finds.on_rate(move |stars| {
        let Some(app) = weak.upgrade() else { return };
        if let Some(work) = crate::discover::detail_work() {
            rate(&app, work_book(&work), stars);
        }
    });
    let weak = app.as_weak();
    finds.on_favorite(move |on| {
        let Some(app) = weak.upgrade() else { return };
        if let Some(work) = crate::discover::detail_work() {
            favorite(&app, work_book(&work), on);
        }
    });
    let weak = app.as_weak();
    finds.on_connect(move || {
        if let Some(app) = weak.upgrade() {
            app.set_tab(6);
        }
    });
}

// Signing in and out.

/// How the reader comes in.
enum Way {
    SignIn,
    /// Signing in with the authenticator's code or a backup code.
    Code(String),
    /// A new account, with the name others see.
    SignUp(String),
    /// A new password, with the authenticator's code or a backup code.
    Recover(String),
}

fn sign_in(app: &App, username: &str, password: &str, way: Way) {
    let spanish = spanish();
    let connect = app.global::<Connect>();
    let username = username.trim().to_lowercase();
    let problem = if with(|c| c.server.is_empty()).unwrap_or(true) {
        Some(tr(
            spanish,
            "Falta la dirección del servidor de Connect.",
            "The Connect server's address is missing.",
        ))
    } else if !valid_username(&username) {
        Some(tr(
            spanish,
            "El usuario lleva de 3 a 24 letras minúsculas, números, puntos o guiones bajos.",
            "A username has 3 to 24 lowercase letters, digits, dots or underscores.",
        ))
    } else if password.chars().count() < MIN_PASSWORD {
        Some(tr(
            spanish,
            "La contraseña necesita 8 caracteres o más.",
            "The password needs 8 characters or more.",
        ))
    } else if matches!(&way, Way::SignUp(name) if name.trim().is_empty()) {
        Some(tr(spanish, "Escribí tu nombre.", "Write your name."))
    } else {
        None
    };
    if let Some(problem) = problem {
        connect.set_problem(problem.into());
        return;
    }
    connect.set_problem(SharedString::default());
    connect.set_busy(true);
    let password = password.to_string();
    let recovering = matches!(way, Way::Recover(_));
    ask(
        app,
        move |c| {
            let made = match way {
                Way::SignIn => c.log_in(&username, &password).map(|me| (me, Vec::new())),
                Way::Code(code) => c.log_in_with_code(&username, &password, &code).map(|me| (me, Vec::new())),
                Way::SignUp(name) => c
                    .sign_up(&username, name.trim(), &password)
                    .map(|NewAccount { me, backup_codes }| (me, backup_codes)),
                Way::Recover(code) => c.recover(&username, &code, &password).map(|me| (me, Vec::new())),
            };
            made.map(|made| (made, c.token().map(str::to_string)))
        },
        move |app, answer| {
            let connect = app.global::<Connect>();
            connect.set_busy(false);
            match answer {
                Ok(((me, backup_codes), token)) => {
                    if let Some(token) = token {
                        secrets::save(TOKEN, &token);
                    }
                    connect.set_code_needed(false);
                    keep_me(&me);
                    signed_in(app, me);
                    if !backup_codes.is_empty() {
                        // A new account: offer the authenticator at once.
                        show_backup_codes(app, &backup_codes);
                        connect.set_secure_new(true);
                        connect.set_secure_step(0);
                        connect.set_secure_open(true);
                    } else if recovering {
                        crate::notify(
                            app,
                            tr(
                                self::spanish(),
                                "Listo: tu contraseña cambió y las demás sesiones se cerraron.",
                                "Done: your password changed, and your other sessions ended.",
                            ),
                        );
                    }
                }
                Err(e) => {
                    if e.code() == "code_needed" {
                        connect.set_code_needed(true);
                    }
                    connect.set_problem(problem_text(&e, self::spanish()).into());
                }
            }
        },
    );
}

/// The backup codes, ready for the last step of the sheet.
fn show_backup_codes(app: &App, codes: &[String]) {
    let connect = app.global::<Connect>();
    let shown: Vec<SharedString> = codes.iter().map(|c| c.as_str().into()).collect();
    connect.set_backup_codes(ModelRc::new(VecModel::from(shown)));
    connect.set_backup_codes_text(codes.join("\n").into());
}

/// The sheet that protects the account, and the account's security settings.
fn wire_security(app: &App) {
    let c = app.global::<Connect>();

    let weak = app.as_weak();
    c.on_start_authenticator(move || {
        let Some(app) = weak.upgrade() else { return };
        let connect = app.global::<Connect>();
        // From the settings, not right after making the account.
        if !connect.get_secure_open() {
            connect.set_secure_new(false);
        }
        connect.set_problem(SharedString::default());
        connect.set_busy(true);
        ask(
            &app,
            |c| c.start_authenticator(),
            |app, answer| {
                let connect = app.global::<Connect>();
                connect.set_busy(false);
                match answer {
                    Ok(setup) => {
                        connect.set_totp_secret(grouped(&setup.secret).into());
                        connect.set_totp_qr(qr_image(&setup.uri).unwrap_or_default());
                        connect.set_secure_step(1);
                        connect.set_secure_open(true);
                    }
                    Err(e) => failed(app, &e, false),
                }
            },
        );
    });

    let weak = app.as_weak();
    c.on_confirm_authenticator(move |code| {
        let Some(app) = weak.upgrade() else { return };
        let code = code.to_string();
        let connect = app.global::<Connect>();
        connect.set_problem(SharedString::default());
        connect.set_busy(true);
        ask(
            &app,
            move |c| c.confirm_authenticator(&code),
            |app, answer| {
                let connect = app.global::<Connect>();
                connect.set_busy(false);
                match answer {
                    Ok(me) => {
                        account_changed(app, me);
                        connect.set_totp_secret(SharedString::default());
                        connect.set_totp_qr(Image::default());
                        if connect.get_secure_new() {
                            connect.set_secure_step(3);
                        } else {
                            connect.set_secure_open(false);
                        }
                        crate::notify(
                            app,
                            tr(spanish(), "El autenticador quedó activado.", "The authenticator is on."),
                        );
                    }
                    Err(Error::SignedOut) => failed(app, &Error::SignedOut, false),
                    Err(e) => connect.set_problem(problem_text(&e, spanish()).into()),
                }
            },
        );
    });

    let weak = app.as_weak();
    c.on_secure_done(move || {
        let Some(app) = weak.upgrade() else { return };
        let connect = app.global::<Connect>();
        connect.set_secure_open(false);
        connect.set_secure_new(false);
        connect.set_problem(SharedString::default());
        connect.set_totp_secret(SharedString::default());
        connect.set_totp_qr(Image::default());
        show_backup_codes(&app, &[]);
    });

    let weak = app.as_weak();
    c.on_remove_authenticator(move |password| {
        let Some(app) = weak.upgrade() else { return };
        let password = password.to_string();
        app.global::<Connect>().set_busy(true);
        ask(
            &app,
            move |c| c.remove_authenticator(&password),
            |app, answer| {
                app.global::<Connect>().set_busy(false);
                match answer {
                    Ok(me) => {
                        account_changed(app, me);
                        crate::notify(
                            app,
                            tr(spanish(), "Quitaste el autenticador.", "The authenticator was removed."),
                        );
                    }
                    Err(e) => failed(app, &e, false),
                }
            },
        );
    });

    let weak = app.as_weak();
    c.on_new_backup_codes(move |password| {
        let Some(app) = weak.upgrade() else { return };
        let password = password.to_string();
        app.global::<Connect>().set_busy(true);
        ask(
            &app,
            move |c| c.new_backup_codes(&password).and_then(|codes| Ok((codes, c.me()?))),
            |app, answer| {
                let connect = app.global::<Connect>();
                connect.set_busy(false);
                match answer {
                    Ok((codes, me)) => {
                        account_changed(app, me);
                        show_backup_codes(app, &codes);
                        connect.set_secure_new(false);
                        connect.set_secure_step(3);
                        connect.set_secure_open(true);
                    }
                    Err(e) => failed(app, &e, false),
                }
            },
        );
    });

    let weak = app.as_weak();
    c.on_copied(move || {
        if let Some(app) = weak.upgrade() {
            crate::notify(&app, tr(spanish(), "Copiado.", "Copied."));
        }
    });
}

/// The account as the server says it is now.
fn account_changed(app: &App, me: Me) {
    keep_me(&me);
    with(|c| c.me = Some(me));
    show_me(app);
}

/// The key in groups of four, easier to type.
fn grouped(secret: &str) -> String {
    secret.as_bytes().chunks(4).map(|g| String::from_utf8_lossy(g).into_owned()).collect::<Vec<_>>().join(" ")
}

/// A QR code as an image, four pixels a module, with a quiet border.
fn qr_image(text: &str) -> Option<Image> {
    let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
    let width = code.width();
    let colors = code.to_colors();
    const SCALE: usize = 4;
    const BORDER: usize = 4;
    let side = (width + 2 * BORDER) * SCALE;
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(side as u32, side as u32);
    let pixels = buffer.make_mut_slice();
    for (i, pixel) in pixels.iter_mut().enumerate() {
        let (x, y) = (i % side / SCALE, i / side / SCALE);
        let dark = x >= BORDER
            && y >= BORDER
            && x < width + BORDER
            && y < width + BORDER
            && colors[(y - BORDER) * width + (x - BORDER)] == qrcode::Color::Dark;
        let v = if dark { 0 } else { 255 };
        *pixel = Rgba8Pixel { r: v, g: v, b: v, a: 255 };
    }
    Some(Image::from_rgba8(buffer))
}

/// The account as last seen, for when the server can't be reached.
fn keep_me(me: &Me) {
    let Some(dir) = with(|c| c.data.clone()) else { return };
    if let Ok(text) = serde_json::to_string(me) {
        let _ = std::fs::write(dir.join("connect-account.json"), text);
    }
}

fn signed_in(app: &App, me: Me) {
    with(|c| c.me = Some(me));
    let connect = app.global::<Connect>();
    connect.set_signed_in(true);
    connect.set_problem(SharedString::default());
    app.global::<Finds>().set_signed_in(true);
    show_me(app);
    sync(app);
    load_mine(app);
    if part_on(app, 1) {
        load_friends(app);
    }
    crate::discover::signed_in_changed(app);
    home::refresh(app);
}

/// Signed out: everything of the account goes from this device, the
/// reading stays.
fn forget(app: &App) {
    secrets::forget(TOKEN);
    let server = with(|c| {
        let _ = std::fs::remove_file(c.data.join("connect-account.json"));
        c.me = None;
        c.favorites.clear();
        c.ratings.clear();
        c.reading.clear();
        c.finished = 0;
        c.friends = Friends::default();
        c.found.clear();
        c.feed.clear();
        c.feed_asked = false;
        c.groups.clear();
        c.group = None;
        c.person = None;
        c.profile = None;
        c.stats = None;
        c.synced_at = None;
        c.server.clone()
    })
    .unwrap_or_default();
    ask(app, move |c| *c = Client::new(&server, None), |_, ()| {});
    let connect = app.global::<Connect>();
    connect.set_signed_in(false);
    connect.set_code_needed(false);
    connect.set_secure_open(false);
    connect.set_edit_open(false);
    connect.set_person_open(false);
    connect.set_group_open(false);
    connect.set_new_group_open(false);
    connect.set_section(0);
    app.global::<Finds>().set_signed_in(false);
    repaint(app);
    show_showcase(app);
    crate::discover::signed_in_changed(app);
    home::refresh(app);
}

fn change_me(app: &App, change: MeChange) {
    ask(
        app,
        move |c| c.change_me(&change),
        |app, answer| match answer {
            Ok(me) => {
                keep_me(&me);
                with(|c| c.me = Some(me));
                show_me(app);
                crate::notify(app, tr(spanish(), "Guardado.", "Saved."));
            }
            Err(e) => {
                failed(app, &e, false);
                show_me(app);
            }
        },
    );
}

// Syncing.

/// What this device knows: each library book's progress and when it
/// changed, and the time read each day.
/// Whether a part of the friends' page is on: 1 friends, 2 activity, 3
/// reading together.
fn part_on(app: &App, section: i32) -> bool {
    let c = app.global::<Connect>();
    c.get_social()
        && match section {
            1 => c.get_friends_on(),
            2 => c.get_activity_on(),
            3 => c.get_together_on(),
            _ => true,
        }
}

/// What this device has to tell the server: the progress and the reading
/// days, each only if it is synced.
fn local_changes(app: &App) -> Sync {
    let connect = app.global::<Connect>();
    let (send_progress, send_days) = (connect.get_sync_progress(), connect.get_sync_time());
    let books: Vec<String> =
        with_state(|s| s.books.iter().map(|b| b.key.clone()).collect()).unwrap_or_default();
    let progress = books
        .iter()
        .filter(|key| send_progress && crate::curate::synced(key))
        .filter_map(|key| {
            let (progress, updated) = home::progress_stamped(key)?;
            let (title, author, work, cover) = crate::curate::identity(key)?;
            (progress > 0.0).then(|| Progress {
                book: book_ref(&title, &author, work.as_deref(), cover),
                progress,
                finished: progress >= home::FINISHED,
                updated,
            })
        })
        .collect();
    let mut days = if send_days { home::days() } else { Vec::new() };
    days.reverse();
    days.truncate(DAYS_SENT);
    let days = days
        .into_iter()
        .filter(|(_, seconds)| *seconds > 0)
        .map(|(day, seconds)| Day { day: day.to_string(), seconds: seconds.min(u64::from(u32::MAX)) as u32 })
        .collect();
    Sync { progress, days }
}

pub fn sync(app: &App) {
    let ready = with(|c| {
        if c.me.is_none() || c.syncing {
            return false;
        }
        c.syncing = true;
        true
    })
    .unwrap_or(false);
    if !ready {
        return;
    }
    let changes = local_changes(app);
    app.global::<Connect>().set_syncing(true);
    ask(
        app,
        move |c| c.sync(&changes),
        |app, answer| {
            with(|c| c.syncing = false);
            app.global::<Connect>().set_syncing(false);
            match answer {
                Ok(answer) => {
                    merge(app, answer);
                    with(|c| c.synced_at = Some(Utc::now().timestamp()));
                    show_synced(app);
                    if app.global::<Connect>().get_section() == 4 {
                        load_stats(app);
                    }
                }
                Err(e) => failed(app, &e, true),
            }
        },
    );
}

/// The server's answer: where another device read further, later, the
/// library follows it.
fn merge(app: &App, answer: Sync) {
    let keys = library_keys();
    let mut moved = Vec::new();
    let connect = app.global::<Connect>();
    let (take_progress, take_days) = (connect.get_sync_progress(), connect.get_sync_time());
    for p in answer.progress.iter().filter(|_| take_progress) {
        let Some(&index) = keys.get(&p.book.key) else { continue };
        let Some(key) = with_state(|s| s.books.get(index).map(|b| b.key.clone())).flatten() else { continue };
        if !crate::curate::synced(&key) {
            continue;
        }
        let (mine, at) = home::progress_stamped(&key).unwrap_or((0.0, 0));
        if p.updated > at && (p.progress - mine).abs() > 0.0005 {
            home::adopt(&key, p.progress, p.updated);
            moved.push((index, p.progress));
        }
    }
    let days: Vec<(NaiveDate, u64)> = answer
        .days
        .iter()
        .filter(|_| take_days)
        .filter_map(|d| Some((d.day.parse().ok()?, u64::from(d.seconds))))
        .collect();
    home::merge_days(&days);
    if !moved.is_empty() {
        let model = with_state(|s| {
            for (index, progress) in &moved {
                if let Some(b) = s.books.get_mut(*index) {
                    b.progress = *progress;
                }
            }
            s.model.clone()
        });
        if let Some(model) = model {
            use slint::Model;
            for (index, progress) in moved {
                if let Some(mut item) = model.row_data(index) {
                    item.progress = progress;
                    model.set_row_data(index, item);
                }
            }
        }
    }
    home::refresh(app);
}

/// The reader closed a book of its own: sync in a moment.
pub fn reading_closed(app: &App) {
    let weak = app.as_weak();
    with(|c| {
        c.soon.start(TimerMode::SingleShot, Duration::from_secs(2), move || {
            if let Some(app) = weak.upgrade() {
                sync(&app);
            }
        });
    });
}

fn show_synced(app: &App) {
    let text = with(|c| match c.synced_at {
        Some(at) => format!(
            "{} {}",
            tr(c.spanish, "Sincronizado", "Synced"),
            when_text(at, Utc::now().timestamp(), c.spanish)
        ),
        None => String::new(),
    })
    .unwrap_or_default();
    app.global::<Connect>().set_synced(text.into());
}

fn section_shown(app: &App, section: i32) {
    if !part_on(app, section) {
        return;
    }
    match section {
        0 => load_mine(app),
        1 => load_friends(app),
        2 => load_feed(app),
        3 => load_groups(app),
        4 => load_stats(app),
        _ => {}
    }
    show_synced(app);
}

// The profile.

fn load_mine(app: &App) {
    let Some(username) = with(|c| c.me.as_ref().map(|m| m.username.clone())).flatten() else { return };
    if username.is_empty() {
        return;
    }
    ask(
        app,
        move |c| c.profile(&username),
        |app, answer| match answer {
            Ok(profile) => {
                with(|c| {
                    c.favorites = profile.favorites;
                    c.ratings = profile.ratings;
                    c.reading = profile.reading;
                    c.finished = profile.finished;
                });
                show_favorites(app);
                detail_changed(app);
            }
            Err(e) => failed(app, &e, true),
        },
    );
}

fn send_favorites(app: &App) {
    let Some(list) = with(|c| c.favorites.clone()) else { return };
    show_favorites(app);
    ask(
        app,
        move |c| c.set_favorites(&list),
        |app, answer| match answer {
            Ok(()) => crate::discover::taste_changed(app),
            Err(e) => {
                failed(app, &e, false);
                load_mine(app);
            }
        },
    );
}

fn rate(app: &App, book: BookRef, stars: i32) {
    if with(|c| c.me.is_none()).unwrap_or(true) {
        return;
    }
    let stars = stars.clamp(0, 5) as u8;
    // New stars keep the review written with the old ones.
    let review = with(|c| {
        let review =
            c.ratings.iter().find(|r| r.book.key == book.key).map(|r| r.review.clone()).unwrap_or_default();
        c.ratings.retain(|r| r.book.key != book.key);
        if stars > 0 {
            c.ratings.insert(0, Rating { book: book.clone(), stars, review: review.clone() });
        }
        review
    })
    .unwrap_or_default();
    show_favorites(app);
    detail_changed(app);
    ask(
        app,
        move |c| {
            if stars == 0 { c.unrate(&book.id) } else { c.rate(&Rating { book, stars, review }) }
        },
        |app, answer| match answer {
            Ok(()) => crate::discover::taste_changed(app),
            Err(e) => {
                failed(app, &e, false);
                load_mine(app);
            }
        },
    );
}

/// The review of a book the reader gave stars to; an empty one takes it
/// away.
fn review(app: &App, book: BookRef, text: &str) {
    if with(|c| c.me.is_none()).unwrap_or(true) {
        return;
    }
    let review: String = text.trim().chars().take(MAX_REVIEW).collect();
    let stars = with(|c| c.ratings.iter().find(|r| r.book.key == book.key).map(|r| r.stars)).flatten();
    let Some(stars) = stars else {
        crate::notify(
            app,
            tr(
                spanish(),
                "Poné las estrellas primero: la reseña va con ellas.",
                "Give it stars first: the review goes with them.",
            ),
        );
        return;
    };
    with(|c| {
        if let Some(r) = c.ratings.iter_mut().find(|r| r.book.key == book.key) {
            r.review.clone_from(&review);
        }
    });
    detail_changed(app);
    let posted = !review.is_empty();
    ask(
        app,
        move |c| c.rate(&Rating { book, stars, review }),
        move |app, answer| match answer {
            Ok(()) if posted => crate::notify(app, tr(spanish(), "Reseña publicada.", "Review posted.")),
            Ok(()) => {}
            Err(e) => {
                failed(app, &e, false);
                load_mine(app);
            }
        },
    );
}

fn favorite(app: &App, book: BookRef, on: bool) {
    if with(|c| c.me.is_none()).unwrap_or(true) {
        return;
    }
    let full = with(|c| {
        let had = c.favorites.iter().any(|f| f.book.key == book.key);
        if on && !had {
            if c.favorites.len() >= MAX_FAVORITES {
                return true;
            }
            c.favorites.push(Favorite { book, note: String::new() });
        } else if !on {
            c.favorites.retain(|f| f.book.key != book.key);
        }
        false
    })
    .unwrap_or(false);
    if full {
        crate::notify(
            app,
            tr(
                spanish(),
                "Ya tenés 12 favoritos: sacá uno en tu perfil de Connect para sumar este.",
                "You have 12 favorites already: take one out on your Connect profile to add this one.",
            ),
        );
        detail_changed(app);
        return;
    }
    detail_changed(app);
    send_favorites(app);
}

/// The library's heart for book `index`: Connect's profile shows it too,
/// while it has room.
pub fn favorite_from_library(app: &App, index: usize, on: bool) {
    let room = with(|c| c.me.is_some() && (!on || c.favorites.len() < MAX_FAVORITES)).unwrap_or(false);
    if room && let Some(book) = library_book(index) {
        favorite(app, book, on);
    }
}

/// Recommends book `index` of the library to `to`, with `note`.
pub fn recommend_to(app: &App, index: usize, to: &str, note: &str) {
    let Some(book) = library_book(index) else { return };
    let recommend =
        Recommend { to: to.to_string(), book, note: note.trim().chars().take(MAX_NOTE).collect() };
    ask(
        app,
        move |c| c.recommend(&recommend),
        |app, answer| match answer {
            Ok(()) => crate::notify(app, tr(spanish(), "Recomendación enviada.", "Recommendation sent.")),
            Err(e) => failed(app, &e, false),
        },
    );
}

/// The friends, for a dialog that picks one.
pub fn load_friends_for(app: &App) {
    if with(|c| c.me.is_some()).unwrap_or(false) {
        load_friends(app);
    }
}

/// A book of the library was renamed: its stars and heart, again.
pub fn library_renamed(app: &App) {
    detail_changed(app);
}

/// A library book's detail opened: its stars, heart and review, and what
/// friends did with it.
pub fn detail_opened(app: &App, index: usize) {
    with(|c| c.detail = Some(index));
    detail_changed(app);
    feed_wanted(app);
}

/// A screen shows the friends' activity: it is asked for once after
/// signing in, quietly; the Activity tab asks again each time.
pub fn feed_wanted(app: &App) {
    let ask_feed = with(|c| {
        let ask = c.me.is_some() && !c.feed_asked;
        c.feed_asked |= ask;
        ask
    })
    .unwrap_or(false);
    if ask_feed {
        ask(
            app,
            |c| c.feed(),
            |app, answer| {
                if let Ok(feed) = answer {
                    with(|c| c.feed = feed);
                    show_feed(app);
                }
            },
        );
    }
}

/// Discover's book page opened: its stars and heart.
pub fn found_opened(app: &App, work: &Work) {
    let book = work_book(work);
    let (stars, favorite) = with(|c| marks_of(c, &book.key)).unwrap_or((0, false));
    let finds = app.global::<Finds>();
    finds.set_detail_stars(stars);
    finds.set_detail_favorite(favorite);
}

fn marks_of(c: &Conn, key: &str) -> (i32, bool) {
    let stars = c.ratings.iter().find(|r| r.book.key == key).map_or(0, |r| i32::from(r.stars));
    (stars, c.favorites.iter().any(|f| f.book.key == key))
}

/// The stars and hearts on screen, again.
fn detail_changed(app: &App) {
    let detail = with(|c| c.detail).flatten();
    if let Some(book) = detail.and_then(library_book) {
        let now = Utc::now().timestamp();
        let Some((stars, favorite, review, feed)) = with(|c| {
            let (stars, favorite) = marks_of(c, &book.key);
            let review = c
                .ratings
                .iter()
                .find(|r| r.book.key == book.key)
                .map(|r| r.review.clone())
                .unwrap_or_default();
            let feed: Vec<FeedLine> = c
                .feed
                .iter()
                .filter(|e| e.book.key == book.key)
                .take(8)
                .map(|e| feed_line(c, e, now))
                .collect();
            (stars, favorite, review, feed)
        }) else {
            return;
        };
        let connect = app.global::<Connect>();
        connect.set_detail_stars(stars);
        connect.set_detail_favorite(favorite);
        connect.set_detail_review(review.into());
        connect.set_detail_feed(ModelRc::new(VecModel::from(feed)));
    }
    if let Some(work) = crate::discover::detail_work() {
        found_opened(app, &work);
    }
}

fn pick_avatar(app: &App) {
    #[cfg(not(target_os = "android"))]
    {
        let spanish = spanish();
        let weak = app.as_weak();
        std::thread::spawn(move || {
            let picked = rfd::FileDialog::new()
                .set_title(if spanish { "Elegí tu foto" } else { "Choose your picture" })
                .add_filter(if spanish { "Imágenes" } else { "Pictures" }, &["jpg", "jpeg", "png", "webp"])
                .pick_file();
            let Some(path) = picked else { return };
            let jpeg = std::fs::read(&path).map_err(|e| e.to_string()).and_then(|bytes| square_jpeg(&bytes));
            let _ = weak.upgrade_in_event_loop(move |app| match jpeg {
                Ok(jpeg) => send_avatar(&app, jpeg),
                Err(e) => crate::notify(&app, e),
            });
        });
    }
    #[cfg(target_os = "android")]
    crate::notify(app, tr(spanish(), "Pronto, también en Android.", "Soon on Android, too."));
}

/// A picture cut square in the middle, 256 px, as JPEG.
#[cfg_attr(target_os = "android", allow(dead_code))]
fn square_jpeg(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let picture = image::load_from_memory(bytes).map_err(|e| e.to_string())?;
    let (width, height) = (picture.width(), picture.height());
    let side = width.min(height);
    let square = picture
        .crop_imm((width - side) / 2, (height - side) / 2, side, side)
        .resize_exact(256, 256, image::imageops::FilterType::Lanczos3)
        .to_rgb8();
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 86)
        .encode_image(&square)
        .map_err(|e| e.to_string())?;
    Ok(jpeg)
}

#[cfg_attr(target_os = "android", allow(dead_code))]
fn send_avatar(app: &App, jpeg: Vec<u8>) {
    let username = with(|c| c.me.as_ref().map(|m| m.username.clone())).flatten().unwrap_or_default();
    // Shown at once, while it goes.
    if let Ok(buffer) = decode(&jpeg) {
        let image = Image::from_rgba8(buffer);
        with(|c| {
            c.avatars.insert(username.clone(), image);
            if let Some(me) = c.me.as_mut() {
                me.has_avatar = true;
            }
        });
        repaint(app);
    }
    ask(
        app,
        move |c| c.set_avatar(jpeg),
        |app, answer| {
            if let Err(e) = answer {
                failed(app, &e, false);
            }
        },
    );
}

fn decode(bytes: &[u8]) -> Result<SharedPixelBuffer<Rgba8Pixel>, String> {
    let picture = image::load_from_memory(bytes).map_err(|e| e.to_string())?.to_rgba8();
    Ok(SharedPixelBuffer::clone_from_slice(picture.as_raw(), picture.width(), picture.height()))
}

// Friends.

fn load_friends(app: &App) {
    ask(
        app,
        |c| c.friends(),
        |app, answer| match answer {
            Ok(friends) => {
                with(|c| c.friends = friends);
                show_friends(app);
            }
            Err(e) => failed(app, &e, true),
        },
    );
}

/// Someone was added, accepted, declined or blocked: the lists again.
fn people_changed(app: &App) {
    load_friends(app);
    let (open, query) = with(|c| (c.person.clone(), c.searched)).unwrap_or((None, false));
    if let Some(username) = open {
        open_person(app, username);
    }
    if query {
        // The search's buttons follow the lists, once they are in.
        let weak = app.as_weak();
        Timer::single_shot(Duration::from_millis(600), move || {
            if let Some(app) = weak.upgrade() {
                show_friends(&app);
            }
        });
    }
}

fn search_people(app: &App, text: String) {
    if text.chars().count() < 2 {
        with(|c| {
            c.search += 1;
            c.found.clear();
            c.searched = false;
        });
        show_friends(app);
        return;
    }
    // A moment after the last key.
    let weak = app.as_weak();
    with(|c| {
        c.search_timer.start(TimerMode::SingleShot, Duration::from_millis(280), move || {
            let Some(app) = weak.upgrade() else { return };
            let Some(search) = with(|c| {
                c.search += 1;
                c.search
            }) else {
                return;
            };
            let text = text.clone();
            ask(
                &app,
                move |c| c.find_people(&text),
                move |app, answer| {
                    if with(|c| c.search != search).unwrap_or(true) {
                        return;
                    }
                    match answer {
                        Ok(people) => {
                            with(|c| {
                                c.found = people;
                                c.searched = true;
                            });
                            show_friends(app);
                        }
                        Err(e) => failed(app, &e, true),
                    }
                },
            );
        });
    });
}

fn open_person(app: &App, username: String) {
    let connect = app.global::<Connect>();
    let same = with(|c| c.person.as_deref() == Some(username.as_str())).unwrap_or(false);
    if !same {
        with(|c| {
            c.person = Some(username.clone());
            c.profile = None;
            c.shared.clear();
        });
        connect.set_recommend_open(false);
    }
    connect.set_person_loading(true);
    show_person(app);
    connect.set_person_open(true);
    let wanted = username.clone();
    ask(
        app,
        move |c| {
            let profile = c.profile(&username)?;
            let shared = if profile.relation == Relation::Friend {
                c.compare(&username).unwrap_or_default()
            } else {
                Vec::new()
            };
            Ok((profile, shared))
        },
        move |app, answer: Result<(Profile, Vec<Shared>), Error>| {
            if with(|c| c.person.as_deref() != Some(wanted.as_str())).unwrap_or(true) {
                return;
            }
            app.global::<Connect>().set_person_loading(false);
            match answer {
                Ok((profile, shared)) => {
                    with(|c| {
                        c.profile = Some(profile);
                        c.shared = shared;
                    });
                    show_person(app);
                }
                Err(e) => failed(app, &e, false),
            }
        },
    );
}

fn load_feed(app: &App) {
    app.global::<Connect>().set_loading(true);
    ask(
        app,
        |c| c.feed(),
        |app, answer| {
            app.global::<Connect>().set_loading(false);
            match answer {
                Ok(feed) => {
                    with(|c| {
                        c.feed = feed;
                        c.feed_asked = true;
                    });
                    show_feed(app);
                }
                Err(e) => failed(app, &e, true),
            }
        },
    );
}

// Reading together.

fn load_groups(app: &App) {
    ask(
        app,
        |c| c.groups(),
        |app, answer| match answer {
            Ok(groups) => {
                with(|c| c.groups = groups);
                show_groups(app);
            }
            Err(e) => failed(app, &e, true),
        },
    );
}

fn group_arrived(app: &App, group: Group) {
    with(|c| match c.groups.iter_mut().find(|g| g.id == group.id) {
        Some(g) => *g = group,
        None => c.groups.insert(0, group),
    });
    show_groups(app);
}

fn open_group(app: &App, id: i64) {
    with(|c| c.group = Some(id));
    show_groups(app);
    app.global::<Connect>().set_group_open(true);
    ask(
        app,
        move |c| c.group(id),
        |app, answer| match answer {
            Ok(group) => group_arrived(app, group),
            Err(e) => failed(app, &e, true),
        },
    );
}

/// "Read with the group": the book opens at the reader's place in the
/// group's reading, which is its own.
fn read_group(app: &App) {
    let Some((id, key, place)) = with(|c| {
        let id = c.group?;
        let group = c.groups.iter().find(|g| g.id == id)?;
        let me = c.me.as_ref()?.username.clone();
        let place = group.members.iter().find(|m| m.person.username == me).map_or(0.0, |m| m.progress);
        Some((id, group.book.key.clone(), place))
    })
    .flatten() else {
        return;
    };
    let Some(&index) = library_keys().get(&key) else { return };
    app.global::<Connect>().set_group_open(false);
    with(|c| c.reading_group = Some(id));
    crate::open_reader_as(app, index, Some(place));
}

/// The reader's title: the book's, and the group's name while reading
/// with one.
pub fn reader_title(title: String) -> String {
    let group = with(|c| {
        let id = c.reading_group?;
        c.groups.iter().find(|g| g.id == id).map(|g| g.name.clone())
    })
    .flatten();
    match group {
        Some(name) => format!("{title} · {name}"),
        None => title,
    }
}

/// The reader closed. True if it was a group's reading: its place goes to
/// the group.
pub fn group_reading_closed(app: &App, progress: f32) -> bool {
    let Some(id) = with(|c| c.reading_group.take()).flatten() else { return false };
    let progress = progress.clamp(0.0, 1.0);
    ask(
        app,
        move |c| c.group_progress(id, progress),
        |app, answer| match answer {
            Ok(group) => group_arrived(app, group),
            Err(e) => failed(app, &e, false),
        },
    );
    true
}

/// A book opened for the reader's own reading.
pub fn personal_reading() {
    with(|c| c.reading_group = None);
}

// Statistics.

fn load_stats(app: &App) {
    let today = Local::now().date_naive().to_string();
    ask(
        app,
        move |c| c.stats(&today),
        |app, answer| match answer {
            Ok(stats) => {
                with(|c| c.stats = Some(stats));
                show_stats(app);
            }
            Err(e) => failed(app, &e, true),
        },
    );
}

// Discover's picks.

/// What Connect knows of the reader's taste, for Discover's first row.
pub fn signals(app: &App, then: impl FnOnce(&App, Option<Signals>) + Send + 'static) {
    if with(|c| c.me.is_none()).unwrap_or(true) {
        then(app, None);
        return;
    }
    ask(
        app,
        |c| c.signals(),
        move |app, answer| match answer {
            Ok(signals) => then(app, Some(signals)),
            Err(e) => {
                failed(app, &e, true);
                then(app, None);
            }
        },
    );
}

// What the screen shows.

fn repaint(app: &App) {
    show_me(app);
    show_favorites(app);
    show_friends(app);
    show_feed(app);
    show_groups(app);
    show_person(app);
    show_stats(app);
    show_synced(app);
}

fn initial(name: &str) -> SharedString {
    name.chars().next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default().into()
}

fn tint(username: &str) -> slint::Color {
    let [r, g, b] = found::placeholder(username);
    slint::Color::from_rgb_u8(r, g, b)
}

fn show_me(app: &App) {
    let Some((me, avatar)) = with(|c| {
        let me = c.me.clone().unwrap_or_default();
        let avatar = c.avatars.get(&me.username).cloned();
        (me, avatar)
    }) else {
        return;
    };
    let connect = app.global::<Connect>();
    connect.set_name(me.display_name.as_str().into());
    connect.set_username(me.username.as_str().into());
    connect.set_bio(me.bio.as_str().into());
    connect.set_initial(initial(if me.display_name.is_empty() { &me.username } else { &me.display_name }));
    connect.set_tint(tint(&me.username));
    connect.set_public(me.public);
    connect.set_ranked(me.ranked);
    connect.set_plus(colophon_connect_api::supporter(me.plus));
    connect.set_authenticator(me.authenticator);
    connect.set_backup_codes_left(me.backup_codes_left as i32);
    connect.set_has_avatar(avatar.is_some());
    connect.set_avatar(avatar.unwrap_or_default());
    if me.has_avatar {
        ask_avatars(app, vec![me.username]);
    }
}

fn person_row(c: &Conn, person: &Person, line: String, progress: f32, state: i32) -> PersonRow {
    let avatar = c.avatars.get(&person.username).cloned();
    PersonRow {
        username: person.username.as_str().into(),
        name: if person.display_name.is_empty() {
            person.username.as_str().into()
        } else {
            person.display_name.as_str().into()
        },
        initial: initial(if person.display_name.is_empty() {
            &person.username
        } else {
            &person.display_name
        }),
        tint: tint(&person.username),
        has_avatar: avatar.is_some(),
        avatar: avatar.unwrap_or_default(),
        plus: colophon_connect_api::supporter(person.plus),
        line: line.into(),
        progress,
        state,
    }
}

/// How the reader and `username` are related: 0 friends, 1 they asked,
/// 2 the reader asked, 3 neither, 4 the reader.
fn state_of(c: &Conn, username: &str) -> i32 {
    if c.me.as_ref().is_some_and(|m| m.username == username) {
        4
    } else if c.friends.friends.iter().any(|f| f.person.username == username) {
        0
    } else if c.friends.incoming.iter().any(|p| p.username == username) {
        1
    } else if c.friends.outgoing.iter().any(|p| p.username == username) {
        2
    } else {
        3
    }
}

fn show_friends(app: &App) {
    let Some((friends, incoming, outgoing, found, searched, wanted)) = with(|c| {
        let spanish = c.spanish;
        let friends: Vec<PersonRow> = c
            .friends
            .friends
            .iter()
            .map(|f| match &f.reading {
                Some(r) => person_row(
                    c,
                    &f.person,
                    format!("{} {}", tr(spanish, "Leyendo", "Reading"), r.book.title),
                    r.progress,
                    0,
                ),
                None => person_row(c, &f.person, String::new(), -1.0, 0),
            })
            .collect();
        let asked = tr(spanish, "Quiere ser tu amigo", "Wants to be your friend");
        let incoming =
            c.friends.incoming.iter().map(|p| person_row(c, p, asked.clone(), -1.0, 1)).collect::<Vec<_>>();
        let outgoing =
            c.friends.outgoing.iter().map(|p| person_row(c, p, String::new(), -1.0, 2)).collect::<Vec<_>>();
        let found = c
            .found
            .iter()
            .map(|p| person_row(c, p, String::new(), -1.0, state_of(c, &p.username)))
            .collect::<Vec<_>>();
        let wanted: Vec<String> = c
            .friends
            .friends
            .iter()
            .map(|f| &f.person)
            .chain(&c.friends.incoming)
            .chain(&c.friends.outgoing)
            .chain(&c.found)
            .filter(|p| p.has_avatar)
            .map(|p| p.username.clone())
            .collect();
        (friends, incoming, outgoing, found, c.searched, wanted)
    }) else {
        return;
    };
    let connect = app.global::<Connect>();
    connect.set_friends(ModelRc::new(VecModel::from(friends)));
    connect.set_incoming(ModelRc::new(VecModel::from(incoming)));
    connect.set_outgoing(ModelRc::new(VecModel::from(outgoing)));
    connect.set_found(ModelRc::new(VecModel::from(found)));
    connect.set_searched(searched);
    ask_avatars(app, wanted);
}

fn show_friend_picks(app: &App) {
    let picks = with(|c| {
        c.friends
            .friends
            .iter()
            .zip(c.picked_friends.iter().chain(std::iter::repeat(&false)))
            .map(|(f, picked)| Pick {
                label: f.person.display_name.as_str().into(),
                sub: format!("@{}", f.person.username).into(),
                picked: *picked,
            })
            .collect::<Vec<_>>()
    })
    .unwrap_or_default();
    app.global::<Connect>().set_pick_friends(ModelRc::new(VecModel::from(picks)));
}

fn library_picks() -> Vec<Pick> {
    with_state(|s| {
        s.books
            .iter()
            .map(|b| Pick { label: b.title.as_str().into(), sub: b.author.as_str().into(), picked: false })
            .collect()
    })
    .unwrap_or_default()
}

/// A book's cover, if it is in yet; and its color until then.
fn art(c: &Conn, book: &BookRef) -> (Image, bool, slint::Color) {
    let [r, g, b] = found::placeholder(&book.key);
    match c.covers.get(&book.key) {
        Some(image) => (image.clone(), true, slint::Color::from_rgb_u8(r, g, b)),
        None => (Image::default(), false, slint::Color::from_rgb_u8(r, g, b)),
    }
}

fn fav_item(c: &Conn, f: &Favorite) -> Fav {
    let (art, has_art, placeholder) = art(c, &f.book);
    Fav {
        title: f.book.title.as_str().into(),
        author: f.book.author.as_str().into(),
        note: f.note.as_str().into(),
        art,
        has_art,
        placeholder,
    }
}

fn rated_item(c: &Conn, r: &Rating) -> Rated {
    let (art, has_art, placeholder) = art(c, &r.book);
    Rated {
        title: r.book.title.as_str().into(),
        author: r.book.author.as_str().into(),
        stars: i32::from(r.stars),
        art,
        has_art,
        placeholder,
    }
}

fn reading_item(c: &Conn, r: &Reading) -> ReadingRow {
    let (art, has_art, placeholder) = art(c, &r.book);
    ReadingRow {
        title: r.book.title.as_str().into(),
        author: r.book.author.as_str().into(),
        progress: r.progress,
        art,
        has_art,
        placeholder,
    }
}

fn show_favorites(app: &App) {
    let Some((favorites, ratings, reading, finished, noted, books)) = with(|c| {
        let favorites: Vec<Fav> = c.favorites.iter().map(|f| fav_item(c, f)).collect();
        let ratings: Vec<Rated> = c.ratings.iter().map(|r| rated_item(c, r)).collect();
        let reading: Vec<ReadingRow> = c.reading.iter().map(|r| reading_item(c, r)).collect();
        let noted = c.favorites.iter().any(|f| !f.note.trim().is_empty());
        let books: Vec<BookRef> = c
            .favorites
            .iter()
            .map(|f| f.book.clone())
            .chain(c.reading.iter().map(|r| r.book.clone()))
            .chain(c.ratings.iter().map(|r| r.book.clone()))
            .collect();
        (favorites, ratings, reading, c.finished, noted, books)
    }) else {
        return;
    };
    let connect = app.global::<Connect>();
    connect.set_favorites(ModelRc::new(VecModel::from(favorites)));
    connect.set_favorites_noted(noted);
    connect.set_ratings(ModelRc::new(VecModel::from(ratings)));
    connect.set_my_reading(ModelRc::new(VecModel::from(reading)));
    connect.set_my_finished(i32::try_from(finished).unwrap_or(i32::MAX));
    ask_covers(app, books);
}

fn feed_line(c: &Conn, e: &Event, now: i64) -> FeedLine {
    let row = person_row(c, &e.person, String::new(), -1.0, 0);
    FeedLine {
        username: row.username,
        name: row.name,
        initial: row.initial,
        tint: row.tint,
        avatar: row.avatar,
        has_avatar: row.has_avatar,
        action: action_text(e.kind, c.spanish).into(),
        title: e.book.title.as_str().into(),
        when: when_text(e.at, now, c.spanish).into(),
        stars: if e.kind == EventKind::Rated { e.detail.parse().unwrap_or(0) } else { 0 },
        note: match e.kind {
            EventKind::Recommended => e.detail.as_str().into(),
            EventKind::Rated => e.review.as_str().into(),
            _ => SharedString::default(),
        },
    }
}

fn show_feed(app: &App) {
    let now = Utc::now().timestamp();
    let Some((lines, wanted)) = with(|c| {
        let lines: Vec<FeedLine> = c.feed.iter().map(|e| feed_line(c, e, now)).collect();
        let wanted = c
            .feed
            .iter()
            .filter(|e| e.person.has_avatar)
            .map(|e| e.person.username.clone())
            .collect::<Vec<_>>();
        (lines, wanted)
    }) else {
        return;
    };
    app.global::<Connect>().set_feed(ModelRc::new(VecModel::from(lines)));
    detail_changed(app);
    ask_avatars(app, wanted);
}

fn action_text(kind: EventKind, spanish: bool) -> String {
    match kind {
        EventKind::Started => tr(spanish, "empezó", "started"),
        EventKind::Finished => tr(spanish, "terminó", "finished"),
        EventKind::Rated => tr(spanish, "calificó", "rated"),
        EventKind::Favorited => tr(spanish, "sumó a sus favoritos", "added to their favorites"),
        EventKind::Recommended => tr(spanish, "te recomienda", "recommends you"),
        EventKind::Grouped => tr(spanish, "lee en grupo", "reads with a group"),
    }
}

fn show_groups(app: &App) {
    let readable = library_keys();
    let Some((rows, page, books, wanted)) = with(|c| {
        let spanish = c.spanish;
        let me = c.me.as_ref().map(|m| m.username.clone()).unwrap_or_default();
        let row = |g: &Group| {
            let (art, has_art, placeholder) = art(c, &g.book);
            GroupRow {
                id: g.id as i32,
                name: g.name.as_str().into(),
                title: g.book.title.as_str().into(),
                author: g.book.author.as_str().into(),
                art,
                has_art,
                placeholder,
                members: members_text(g, &me, spanish).into(),
                mine: g.members.iter().find(|m| m.person.username == me).map_or(0.0, |m| m.progress),
                joined: g.joined,
            }
        };
        let rows: Vec<GroupRow> = c.groups.iter().map(row).collect();
        let page = c.group.and_then(|id| c.groups.iter().find(|g| g.id == id)).map(|g| {
            let members: Vec<MemberRow> = g
                .members
                .iter()
                .map(|m| {
                    let p = person_row(c, &m.person, String::new(), m.progress, 0);
                    MemberRow {
                        username: p.username,
                        name: p.name,
                        initial: p.initial,
                        tint: p.tint,
                        avatar: p.avatar,
                        has_avatar: p.has_avatar,
                        progress: m.progress,
                        me: m.person.username == me,
                        joined: m.joined,
                    }
                })
                .collect();
            (row(g), members, target_text(g, spanish), g.book.key.clone())
        });
        let books = c.groups.iter().map(|g| g.book.clone()).collect::<Vec<_>>();
        let wanted = c
            .groups
            .iter()
            .flat_map(|g| g.members.iter())
            .filter(|m| m.person.has_avatar)
            .map(|m| m.person.username.clone())
            .collect::<Vec<_>>();
        (rows, page, books, wanted)
    }) else {
        return;
    };
    let connect = app.global::<Connect>();
    let invitations = rows.iter().filter(|g| !g.joined).count();
    connect.set_invitations(i32::try_from(invitations).unwrap_or(i32::MAX));
    connect.set_groups(ModelRc::new(VecModel::from(rows)));
    if let Some((row, members, target, key)) = page {
        connect.set_group(row);
        connect.set_members(ModelRc::new(VecModel::from(members)));
        connect.set_target_text(target.into());
        connect.set_group_readable(readable.contains_key(&key));
    }
    ask_covers(app, books);
    ask_avatars(app, wanted);
}

/// "Ana, Leo and you".
fn members_text(group: &Group, me: &str, spanish: bool) -> String {
    let others: Vec<&str> = group
        .members
        .iter()
        .filter(|m| m.joined && m.person.username != me)
        .map(|m| {
            if m.person.display_name.is_empty() {
                m.person.username.as_str()
            } else {
                m.person.display_name.as_str()
            }
        })
        .collect();
    let you = tr(spanish, "vos", "you");
    match others.len() {
        0 => tr(spanish, "Solo vos, por ahora", "Just you, for now"),
        _ => format!("{} {} {you}", others.join(", "), tr(spanish, "y", "and")),
    }
}

/// "Goal: 40 % by Dec 20".
fn target_text(group: &Group, spanish: bool) -> String {
    let Some(target) = group.target else { return String::new() };
    let percent = (target * 100.0).round();
    match group.target_day.as_deref().and_then(|d| d.parse::<NaiveDate>().ok()) {
        Some(day) => {
            if spanish {
                format!("Meta: {percent} % para el {}", day.format("%d/%m"))
            } else {
                format!("Goal: {percent} % by {}", day.format("%b %-d"))
            }
        }
        None => tr(spanish, &format!("Meta: {percent} %"), &format!("Goal: {percent} %")),
    }
}

fn show_person(app: &App) {
    let Some(view) = with(|c| {
        let username = c.person.clone()?;
        let state = state_of(c, &username);
        let Some(profile) = &c.profile else {
            let person = Person { username: username.clone(), ..Person::default() };
            return Some((person_row(c, &person, String::new(), -1.0, state), None, Vec::new(), Vec::new()));
        };
        let row = person_row(c, &profile.person, String::new(), -1.0, state);
        let finished = if profile.visible { i32::try_from(profile.finished).unwrap_or(i32::MAX) } else { 0 };
        let noted = profile.favorites.iter().any(|f| !f.note.trim().is_empty());
        let reading: Vec<ReadingRow> = profile.reading.iter().map(|r| reading_item(c, r)).collect();
        let favorites: Vec<Fav> = profile.favorites.iter().map(|f| fav_item(c, f)).collect();
        let ratings: Vec<Rated> = profile.ratings.iter().map(|r| rated_item(c, r)).collect();
        let shared: Vec<SharedRow> = c
            .shared
            .iter()
            .map(|s| SharedRow {
                title: s.book.title.as_str().into(),
                mine: s.mine,
                theirs: s.theirs,
                my_stars: s.my_stars.map_or(0, i32::from),
                their_stars: s.their_stars.map_or(0, i32::from),
            })
            .collect();
        let books: Vec<BookRef> = profile
            .favorites
            .iter()
            .map(|f| f.book.clone())
            .chain(profile.reading.iter().map(|r| r.book.clone()))
            .chain(profile.ratings.iter().map(|r| r.book.clone()))
            .collect();
        let wanted =
            if profile.person.has_avatar { vec![profile.person.username.clone()] } else { Vec::new() };
        Some((
            row,
            Some((
                profile.bio.clone(),
                profile.visible,
                profile.ranked,
                finished,
                noted,
                reading,
                favorites,
                ratings,
                shared,
            )),
            books,
            wanted,
        ))
    })
    .flatten() else {
        return;
    };
    let (row, details, books, wanted) = view;
    let connect = app.global::<Connect>();
    connect.set_person(row);
    match details {
        Some((bio, visible, ranked, finished, noted, reading, favorites, ratings, shared)) => {
            connect.set_person_bio(bio.into());
            connect.set_person_visible(visible);
            connect.set_person_ranked(ranked);
            connect.set_person_finished(finished);
            connect.set_person_noted(noted);
            connect.set_person_reading(ModelRc::new(VecModel::from(reading)));
            connect.set_person_favorites(ModelRc::new(VecModel::from(favorites)));
            connect.set_person_ratings(ModelRc::new(VecModel::from(ratings)));
            connect.set_person_shared(ModelRc::new(VecModel::from(shared)));
        }
        None => {
            connect.set_person_bio(SharedString::default());
            connect.set_person_visible(true);
            connect.set_person_finished(0);
            connect.set_person_noted(false);
            connect.set_person_reading(ModelRc::default());
            connect.set_person_favorites(ModelRc::default());
            connect.set_person_ratings(ModelRc::default());
            connect.set_person_shared(ModelRc::default());
        }
    }
    ask_covers(app, books);
    ask_avatars(app, wanted);
}

fn show_stats(app: &App) {
    let Some(Some((stats, spanish))) = with(|c| c.stats.clone().map(|s| (s, c.spanish))) else { return };
    let connect = app.global::<Connect>();
    let minutes = |seconds: u64| seconds / 60;
    let this_week: u64 = stats.week.iter().map(|s| u64::from(*s)).sum();
    connect.set_stats_total(home::duration_text(minutes(stats.total_seconds)).into());
    connect.set_stats_week(home::duration_text(minutes(this_week)).into());
    connect.set_stats_week_note(
        home::week_note(spanish, minutes(this_week), minutes(stats.last_week_seconds)).into(),
    );
    connect.set_stats_days(ModelRc::new(VecModel::from(
        stats.week.iter().map(|s| (s / 60) as i32).collect::<Vec<_>>(),
    )));
    connect.set_stats_today(Local::now().weekday().num_days_from_monday() as i32);
    let letters: [&str; 7] =
        if spanish { ["L", "M", "M", "J", "V", "S", "D"] } else { ["M", "T", "W", "T", "F", "S", "S"] };
    connect.set_stats_letters(ModelRc::new(VecModel::from(
        letters.iter().map(|&l| SharedString::from(l)).collect::<Vec<_>>(),
    )));
    connect.set_stats_streak(stats.streak as i32);
    connect.set_stats_streak_text(home::streak_text(spanish, stats.streak as i32).into());
    connect.set_stats_best_streak(days_text(stats.best_streak, spanish).into());
    connect.set_stats_daily(format!("{:.0} min", stats.daily_minutes).into());
    connect.set_stats_year(stats.finished_this_year.to_string().into());
    connect.set_stats_started(stats.started.to_string().into());
    connect.set_stats_finished(stats.finished.to_string().into());
    connect.set_stats_best_day(
        stats
            .best_day
            .as_ref()
            .and_then(|d| {
                let day: NaiveDate = d.day.parse().ok()?;
                let date = if spanish {
                    day.format("%d/%m/%Y").to_string()
                } else {
                    day.format("%b %-d, %Y").to_string()
                };
                Some(format!("{} · {date}", home::duration_text(u64::from(d.seconds) / 60)))
            })
            .unwrap_or_default()
            .into(),
    );
    let years: Vec<YearBar> =
        stats.by_year.iter().map(|(y, n)| YearBar { year: y.to_string().into(), count: *n as i32 }).collect();
    connect.set_stats_years_max(stats.by_year.iter().map(|(_, n)| *n as i32).max().unwrap_or(1));
    connect.set_stats_years(ModelRc::new(VecModel::from(years)));
}

fn days_text(days: u32, spanish: bool) -> String {
    match (days, spanish) {
        (1, true) => "1 día".into(),
        (n, true) => format!("{n} días"),
        (1, false) => "1 day".into(),
        (n, false) => format!("{n} days"),
    }
}

/// "3 h ago", "yesterday", "Dec 3".
fn when_text(at: i64, now: i64, spanish: bool) -> String {
    let ago = (now - at).max(0);
    match ago {
        0..60 => tr(spanish, "recién", "just now"),
        60..3600 => {
            if spanish {
                format!("hace {} min", ago / 60)
            } else {
                format!("{} min ago", ago / 60)
            }
        }
        3600..86_400 => {
            if spanish {
                format!("hace {} h", ago / 3600)
            } else {
                format!("{} h ago", ago / 3600)
            }
        }
        86_400..172_800 => tr(spanish, "ayer", "yesterday"),
        172_800..604_800 => {
            if spanish {
                format!("hace {} días", ago / 86_400)
            } else {
                format!("{} days ago", ago / 86_400)
            }
        }
        _ => match chrono::DateTime::from_timestamp(at, 0) {
            Some(t) => {
                let t = t.with_timezone(&Local);
                if spanish { t.format("%d/%m").to_string() } else { t.format("%b %-d").to_string() }
            }
            None => String::new(),
        },
    }
}

// Pictures: readers' and books'.

fn ask_avatars(app: &App, usernames: Vec<String>) {
    let wanted: Vec<String> = with(|c| {
        usernames.into_iter().filter(|u| !u.is_empty() && c.avatars_asked.insert(u.clone())).collect()
    })
    .unwrap_or_default();
    for username in wanted {
        let name = username.clone();
        ask(
            app,
            move |c| c.avatar(&name).map_err(|e| e.to_string()).and_then(|bytes| decode(&bytes)),
            move |app, answer| match answer {
                Ok(buffer) => {
                    with(|c| c.avatars.insert(username, Image::from_rgba8(buffer)));
                    repaint_people(app);
                }
                Err(e) => log::debug!("avatar of {username}: {e}"),
            },
        );
    }
}

/// The lists with pictures of readers, again.
fn repaint_people(app: &App) {
    show_me(app);
    show_friends(app);
    show_feed(app);
    show_groups(app);
    show_person(app);
}

fn ask_covers(app: &App, books: Vec<BookRef>) {
    let keys = library_keys();
    let Some((wanted, cache)) = with(|c| {
        let wanted: Vec<(BookRef, Option<usize>)> = books
            .into_iter()
            .filter(|b| !c.covers.contains_key(&b.key) && c.covers_asked.insert(b.key.clone()))
            .map(|b| {
                let index = keys.get(&b.key).copied();
                (b, index)
            })
            .filter(|(b, index)| index.is_some() || b.cover.is_some())
            .collect();
        (wanted, c.cache.clone())
    }) else {
        return;
    };
    if wanted.is_empty() {
        return;
    }
    let Some(thumbnails) = with_state(|s| s.thumbnails.clone()) else { return };
    let weak = app.as_weak();
    std::thread::spawn(move || {
        for (book, index) in wanted {
            let pixels = match (index, book.cover) {
                (Some(index), _) => thumbnails.decode(index).map_err(|e| e.to_string()),
                (None, Some(cover)) => cache.cover(
                    &format!("https://covers.openlibrary.org/b/id/{cover}-M.jpg?default=false"),
                    COVER_HEIGHT,
                ),
                (None, None) => continue,
            };
            let Ok(pixels) = pixels else { continue };
            let buffer = crate::pixel_buffer(&pixels);
            let key = book.key;
            let _ = weak.upgrade_in_event_loop(move |app| {
                with(|c| c.covers.insert(key, Image::from_rgba8_premultiplied(buffer)));
                show_favorites(&app);
                show_groups(&app);
                show_person(&app);
            });
        }
    });
}

/// Classics in the public domain, for the covers of the way in while the
/// library has fewer than five books.
fn classics(spanish: bool) -> [(&'static str, &'static str); 5] {
    if spanish {
        [
            ("Moby Dick", "Herman Melville"),
            ("Orgullo y prejuicio", "Jane Austen"),
            ("Don Quijote de la Mancha", "Miguel de Cervantes"),
            ("Frankenstein", "Mary Shelley"),
            ("La Odisea", "Homero"),
        ]
    } else {
        [
            ("Moby Dick", "Herman Melville"),
            ("Pride and Prejudice", "Jane Austen"),
            ("Don Quixote", "Miguel de Cervantes"),
            ("Frankenstein", "Mary Shelley"),
            ("The Odyssey", "Homer"),
        ]
    }
}

/// Where each of five covers goes in the model, from the one shown most:
/// the screen draws the last on top, in the middle.
fn fanned<T>(mut chosen: Vec<T>) -> Vec<T> {
    if chosen.len() != 5 {
        return chosen;
    }
    // Ranks 3, 4, 1, 2 and 0, left to right under the middle one.
    let order = [3, 4, 1, 2, 0];
    let mut slots: Vec<Option<T>> = chosen.drain(..).map(Some).collect();
    order.iter().filter_map(|&rank| slots[rank].take()).collect()
}

/// Covers for the way in: the library's, the books being read first, and
/// classics while there are fewer than five.
fn show_showcase(app: &App) {
    let Some(Some((chosen, size, thumbnails))) = with_state(|s| {
        let size = s.books.len();
        if with(|c| c.showcase_for == Some(size)).unwrap_or(false) {
            return None;
        }
        let reading = s.books.iter().filter(|b| b.progress > 0.0 && b.progress < 1.0);
        let rest = s.books.iter().filter(|b| b.progress <= 0.0 || b.progress >= 1.0);
        let chosen: Vec<(usize, String, String)> =
            reading.chain(rest).take(5).map(|b| (b.id, b.title.clone(), b.author.clone())).collect();
        Some((chosen, size, s.thumbnails.clone()))
    }) else {
        return;
    };
    let spanish = with(|c| c.spanish).unwrap_or(true);
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let mut all_there = true;
        let mut books: Vec<(String, String, Option<SharedPixelBuffer<Rgba8Pixel>>)> = chosen
            .into_iter()
            .map(|(id, title, author)| {
                let art = thumbnails.decode(id).ok().map(|pixels| crate::pixel_buffer(&pixels));
                all_there &= art.is_some();
                (title, author, art)
            })
            .collect();
        for (title, author) in classics(spanish).into_iter().take(5 - books.len()) {
            books.push((title.to_string(), author.to_string(), None));
        }
        let _ = weak.upgrade_in_event_loop(move |app| {
            let covers: Vec<Fav> = fanned(books)
                .into_iter()
                .map(|(title, author, art)| {
                    let [r, g, b] = found::placeholder(&found::match_key(&title, &author));
                    Fav {
                        has_art: art.is_some(),
                        art: art.map(Image::from_rgba8_premultiplied).unwrap_or_default(),
                        title: title.into(),
                        author: author.into(),
                        note: SharedString::default(),
                        placeholder: slint::Color::from_rgb_u8(r, g, b),
                    }
                })
                .collect();
            app.global::<Connect>().set_showcase(ModelRc::new(VecModel::from(covers)));
            if all_there {
                with(|c| c.showcase_for = Some(size));
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use colophon_connect_api::Member;

    #[test]
    fn books_are_named_the_same_everywhere() {
        let library = book_ref("Rayuela", "Julio Cortázar", None, None);
        let discover = book_ref("Rayuela", "Cortázar, Julio", Some("/works/OL1W"), Some(7));
        assert_eq!(library.id, "m:rayuela|cortazar");
        assert_eq!(library.key, found::match_key("Rayuela", "Julio Cortázar"));
        assert_eq!(discover.work.as_deref(), Some("/works/OL1W"));
    }

    #[test]
    fn times_read_like_a_person_says_them() {
        let now = 1_800_000_000;
        assert_eq!(when_text(now - 20, now, true), "recién");
        assert_eq!(when_text(now - 300, now, true), "hace 5 min");
        assert_eq!(when_text(now - 7200, now, false), "2 h ago");
        assert_eq!(when_text(now - 90_000, now, true), "ayer");
        assert_eq!(when_text(now - 3 * 86_400, now, false), "3 days ago");
    }

    #[test]
    fn groups_say_who_is_in() {
        let member = |name: &str, joined: bool| Member {
            person: Person { username: name.to_lowercase(), display_name: name.into(), ..Person::default() },
            progress: 0.2,
            joined,
            updated: 0,
        };
        let mut group = Group { members: vec![member("Ana", true), member("Me", true)], ..Group::default() };
        assert_eq!(members_text(&group, "me", true), "Ana y vos");
        group.members.push(member("Leo", false));
        assert_eq!(members_text(&group, "me", false), "Ana and you");
        group.members.retain(|m| m.person.username == "me");
        assert_eq!(members_text(&group, "me", true), "Solo vos, por ahora");
        group.target = Some(0.4);
        group.target_day = Some("2026-12-20".into());
        assert_eq!(target_text(&group, true), "Meta: 40 % para el 20/12");
        assert_eq!(target_text(&group, false), "Goal: 40 % by Dec 20");
    }

    #[test]
    fn the_book_shown_most_lies_in_the_middle() {
        assert_eq!(fanned(vec![0, 1, 2, 3, 4]), vec![3, 4, 1, 2, 0]);
        assert_eq!(fanned(vec![7, 8]), vec![7, 8]);
    }

    #[test]
    fn pictures_go_square_and_small() {
        let mut png = Vec::new();
        let picture = image::RgbImage::from_pixel(640, 400, image::Rgb([200, 120, 40]));
        picture.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let jpeg = square_jpeg(&png).unwrap();
        assert!(jpeg.starts_with(&[0xff, 0xd8]));
        assert!(jpeg.len() < colophon_connect_api::MAX_AVATAR);
        let back = image::load_from_memory(&jpeg).unwrap();
        assert_eq!((back.width(), back.height()), (256, 256));
    }
}
