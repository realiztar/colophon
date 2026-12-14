//! The reading assistant's panel: its settings, the approval of what is
//! sent, and the conversation. The providers' side is in
//! `colophon_spike_ui::assistant`; the keys are in `secrets`.
//!
//! Nothing leaves the computer until the reader presses Send under the
//! exact text that goes.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;

use colophon_spike_ui::assistant::{
    self as ai, BookInfo, Config, Conversation, DEFAULT_ANTHROPIC_MODEL, DEFAULT_OPENAI_BASE, Event, Failure,
    Provider, Role, Task,
};
use colophon_spike_ui::worker::PageCommand;
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::secrets;
use crate::ui::{App, Assistant, ChatLine};
use crate::with_state;

/// The book up to here: about 15 000 words at most, the latest.
const SO_FAR: usize = 90_000;
/// The pages on screen.
const PAGES: usize = 12_000;

/// A request waiting for the reader's approval.
struct Pending {
    task: Task,
    question: String,
    /// The book's text, for a new conversation; `None` for a follow-up.
    context: Option<String>,
    /// The context is a passage the reader selected, not the pages.
    selection: bool,
}

#[derive(Default)]
struct State {
    conversation: Option<Conversation>,
    pending: Option<Pending>,
    cancel: Option<Arc<AtomicBool>>,
    chat: Option<std::rc::Rc<VecModel<ChatLine>>>,
    /// Bumped by each answer and each new conversation: what arrives for
    /// an older one is dropped.
    generation: u64,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// The secret's name for a provider.
fn key_name(provider: i32) -> &'static str {
    if provider == 0 { "anthropic" } else { "openai-compatible" }
}

fn spanish() -> bool {
    with_state(|s| s.lang.is_spanish()).unwrap_or(true)
}

/// The settings as the panel holds them, with the kept key.
fn config(app: &App) -> Option<Config> {
    let a = app.global::<Assistant>();
    let provider = a.get_provider();
    let key = secrets::load(key_name(provider)).unwrap_or_default();
    let model = a.get_model().trim().to_string();
    match provider {
        0 => (!key.is_empty()).then(|| Config {
            provider: Provider::Anthropic,
            model: if model.is_empty() { DEFAULT_ANTHROPIC_MODEL.to_string() } else { model },
            key,
        }),
        _ => {
            let base = a.get_base_url().trim().to_string();
            // A local server may need no key, but it needs a model.
            (!model.is_empty()).then(|| Config {
                provider: Provider::OpenAiCompatible {
                    base_url: if base.is_empty() { DEFAULT_OPENAI_BASE.to_string() } else { base },
                },
                model,
                key,
            })
        }
    }
}

/// Whether the panel can ask, and what the settings say.
fn refresh(app: &App) {
    let a = app.global::<Assistant>();
    let has_key = secrets::load(key_name(a.get_provider())).is_some();
    a.set_has_key(has_key);
    a.set_ready(config(app).is_some());
    a.set_kept_where(secrets::where_kept(spanish()).into());
}

fn chat_model() -> std::rc::Rc<VecModel<ChatLine>> {
    STATE.with(|s| s.borrow_mut().chat.get_or_insert_with(|| std::rc::Rc::new(VecModel::default())).clone())
}

/// A book opened or closed: a new conversation.
pub fn reset(app: &App) {
    stop();
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.conversation = None;
        s.pending = None;
        s.generation += 1;
    });
    chat_model().clear();
    let a = app.global::<Assistant>();
    a.set_confirming(false);
    a.set_busy(false);
    a.set_error("".into());
    refresh(app);
}

fn stop() {
    STATE.with(|s| {
        if let Some(cancel) = s.borrow_mut().cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
    });
}

/// What the reader asked for, in words, for the approval.
fn describe(task: Task, question: &str, spanish: bool) -> String {
    match (task, spanish) {
        (Task::Explain, true) => "Explicar las páginas que estás leyendo.".into(),
        (Task::Explain, false) => "Explain the pages you are on.".into(),
        (Task::Recap, true) => "Resumir la historia hasta esta página, sin adelantar nada.".into(),
        (Task::Recap, false) => "Recap the story up to this page, with no spoilers.".into(),
        (Task::Translate, true) => "Traducir las páginas que estás leyendo al español.".into(),
        (Task::Translate, false) => "Translate the pages you are on into English.".into(),
        (Task::Ask, true) => format!("Tu pregunta: “{question}”"),
        (Task::Ask, false) => format!("Your question: “{question}”"),
    }
}

/// The start and the end of `text`, `chars` of each.
fn ends(text: &str, chars: usize) -> (String, String) {
    let count = text.chars().count();
    if count <= chars * 2 {
        return (text.to_string(), String::new());
    }
    let start: String = text.chars().take(chars).collect();
    let end: String = text.chars().skip(count - chars).collect();
    (start, end)
}

/// Shows what `pending` would send, and keeps it until Send or Cancel.
fn confirm(app: &App, pending: Pending) {
    let spanish = spanish();
    let a = app.global::<Assistant>();
    let Some(config) = config(app) else { return };
    let provider = match &config.provider {
        Provider::Anthropic => "Anthropic".to_string(),
        Provider::OpenAiCompatible { base_url } => base_url.clone(),
    };
    let what = match (pending.selection, pending.task, spanish) {
        (true, Task::Translate, true) => "Traducir el pasaje que elegiste al español.".to_string(),
        (true, Task::Translate, false) => "Translate the passage you selected into English.".to_string(),
        (true, _, true) => "Explicar el pasaje que elegiste.".to_string(),
        (true, _, false) => "Explain the passage you selected.".to_string(),
        (false, task, _) => describe(task, &pending.question, spanish),
    };
    a.set_confirm_what(what.into());
    a.set_confirm_to(format!("{provider} · {}", config.model).into());
    match &pending.context {
        Some(context) => {
            let words = context.split_whitespace().count();
            let size = match (pending.task.needs_book_so_far() && !pending.selection, spanish) {
                _ if pending.selection && spanish => format!("Y las {words} palabras que elegiste:"),
                _ if pending.selection => format!("And the {words} words you selected:"),
                (true, true) => format!("Y {words} palabras del libro, hasta la página en la que estás:"),
                (true, false) => format!("And {words} words of the book, up to the page you are on:"),
                (false, true) => format!("Y las {words} palabras de estas páginas:"),
                (false, false) => format!("And the {words} words of these pages:"),
            };
            let (start, end) = ends(context, 360);
            a.set_confirm_size(size.into());
            a.set_confirm_start(start.into());
            a.set_confirm_end(end.into());
            a.set_confirm_all(context.as_str().into());
        }
        None => {
            // A follow-up: the book's text went with the first question.
            a.set_confirm_size("".into());
            a.set_confirm_all("".into());
        }
    }
    STATE.with(|s| s.borrow_mut().pending = Some(pending));
    a.set_error("".into());
    a.set_confirming(true);
}

/// The reader chose a task: fetch the text it needs, then ask to approve.
fn act(app: &App, task: Task, question: String) {
    if config(app).is_none() {
        app.global::<Assistant>().set_setup(true);
        return;
    }
    // A question in a conversation reuses the text the reader already
    // approved, and adds only what they typed: no second approval.
    let follow_up = task == Task::Ask && STATE.with(|s| s.borrow().conversation.is_some());
    if follow_up {
        STATE.with(|s| {
            s.borrow_mut().pending = Some(Pending { task, question, context: None, selection: false })
        });
        send(app);
        return;
    }
    let (reply, answer) = channel();
    let so_far = task.needs_book_so_far();
    let sent = with_state(|s| {
        if s.reading.is_none() {
            return false;
        }
        s.pages.send(PageCommand::Text { so_far, limit: if so_far { SO_FAR } else { PAGES }, reply });
        true
    });
    if sent != Some(true) {
        return;
    }
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let context = answer.recv().unwrap_or_default();
        let _ = weak.upgrade_in_event_loop(move |app| {
            if context.trim().is_empty() {
                let text = if spanish() {
                    "Estas páginas no tienen texto para enviar."
                } else {
                    "These pages have no text to send."
                };
                app.global::<Assistant>().set_error(text.into());
                return;
            }
            confirm(&app, Pending { task, question, context: Some(context), selection: false });
        });
    });
}

/// Translates or explains a passage the reader selected: the assistant's
/// panel opens, to approve what would be sent.
pub fn act_on_passage(app: &App, translate: bool, passage: String) {
    if passage.trim().is_empty() {
        return;
    }
    app.set_reader_panel(4);
    if config(app).is_none() {
        app.global::<Assistant>().set_setup(true);
        return;
    }
    let task = if translate { Task::Translate } else { Task::Explain };
    confirm(app, Pending { task, question: String::new(), context: Some(passage), selection: true });
}

/// The reader approved: send, and stream the answer into the chat.
fn send(app: &App) {
    let Some(config) = config(app) else { return };
    let Some(pending) = STATE.with(|s| s.borrow_mut().pending.take()) else { return };
    let spanish = spanish();
    let book = with_state(|s| {
        let b = s.reading.and_then(|i| s.books.get(i))?;
        Some(BookInfo { title: b.title.clone(), author: b.author.clone() })
    })
    .flatten()
    .unwrap_or_default();
    let language = if spanish { "Spanish" } else { "English" };
    let request = match (pending.selection, pending.task) {
        (true, Task::Translate) => format!(
            "Translate this passage into {language}. Keep its tone, and add nothing else. If it is a \
             single word, give its meanings in this context."
        ),
        (true, _) => "Explain this passage for someone reading it now: hard or old words, references, \
                      and context that is easy to miss. Be brief."
            .to_string(),
        (false, task) => ai::task_prompt(task, &pending.question, spanish),
    };
    let shown = match (pending.selection, pending.task) {
        (true, Task::Translate) if spanish => "Traducir el pasaje elegido.".to_string(),
        (true, Task::Translate) => "Translate the selected passage.".to_string(),
        (true, _) if spanish => "Explicar el pasaje elegido.".to_string(),
        (true, _) => "Explain the selected passage.".to_string(),
        (false, Task::Ask) => pending.question.clone(),
        (false, task) => describe(task, "", spanish),
    };
    let conversation = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let conversation = match (pending.context, s.conversation.take()) {
            (Some(context), _) => Conversation {
                system: ai::system_prompt(&book, spanish),
                context,
                turns: vec![(Role::Reader, request)],
                quick: matches!(pending.task, Task::Explain | Task::Translate),
            },
            (None, Some(mut conversation)) => {
                conversation.turns.push((Role::Reader, request));
                conversation.quick = false;
                conversation
            }
            (None, None) => return None,
        };
        s.conversation = Some(conversation.clone());
        Some(conversation)
    });
    let Some(conversation) = conversation else { return };
    let a = app.global::<Assistant>();
    a.set_confirming(false);
    a.set_error("".into());
    a.set_busy(true);
    let chat = chat_model();
    // A new conversation starts a new chat.
    if conversation.turns.len() == 1 {
        chat.clear();
    }
    chat.push(ChatLine { mine: true, text: shown.into() });
    chat.push(ChatLine { mine: false, text: "".into() });

    let cancel = Arc::new(AtomicBool::new(false));
    let generation = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.cancel = Some(cancel.clone());
        s.generation += 1;
        s.generation
    });
    let weak = app.as_weak();
    std::thread::Builder::new()
        .name("assistant".into())
        .spawn(move || {
            ai::ask(&config, &conversation, &cancel, |event| {
                let weak = weak.clone();
                let _ = weak.upgrade_in_event_loop(move |app| {
                    if STATE.with(|s| s.borrow().generation) == generation {
                        answered(&app, event);
                    }
                });
            });
        })
        .expect("a thread for the assistant");
}

/// More of the answer, or its end.
fn answered(app: &App, event: Event) {
    let chat = chat_model();
    let last = chat.row_count().saturating_sub(1);
    let a = app.global::<Assistant>();
    let spanish = spanish();
    match event {
        Event::Text(text) => {
            if let Some(mut line) = chat.row_data(last) {
                line.text = format!("{}{text}", line.text).into();
                chat.set_row_data(last, line);
            }
        }
        Event::Done => {
            a.set_busy(false);
            let answer = chat.row_data(last).map(|l| l.text.to_string()).unwrap_or_default();
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.cancel = None;
                if let Some(conversation) = &mut s.conversation {
                    conversation.turns.push((Role::Assistant, answer));
                }
            });
        }
        Event::Refused | Event::Error(_) => {
            a.set_busy(false);
            let message = match event {
                Event::Error(failure) => failure_text(&failure, spanish),
                _ if spanish => "El asistente prefirió no responder a esto.".to_string(),
                _ => "The assistant declined to answer this.".to_string(),
            };
            a.set_error(message.into());
            let partial = chat.row_data(last).map(|l| l.text.to_string()).unwrap_or_default();
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.cancel = None;
                let Some(conversation) = &mut s.conversation else { return };
                if partial.is_empty() {
                    // The question went unanswered: take it back out.
                    conversation.turns.pop();
                    if conversation.turns.is_empty() {
                        s.conversation = None;
                    }
                } else {
                    // Cut short: what came stays, as after Stop.
                    conversation.turns.push((Role::Assistant, partial.clone()));
                }
            });
            // The chat shows what the conversation holds.
            if partial.is_empty() && last > 0 {
                chat.remove(last);
                chat.remove(last - 1);
            }
        }
    }
}

/// What went wrong, in the reader's language.
fn failure_text(failure: &Failure, spanish: bool) -> String {
    match (failure, spanish) {
        (Failure::Key, true) => "La clave no fue aceptada. Revisala en los ajustes del asistente.".into(),
        (Failure::Key, false) => "The key was not accepted. Check it in the assistant's settings.".into(),
        (Failure::Busy(_), true) => "Demasiados pedidos por ahora. Probá de nuevo en un rato.".into(),
        (Failure::Busy(_), false) => "Too many requests for now. Try again in a while.".into(),
        (Failure::Unreachable(why), true) => format!("No se pudo llegar al proveedor ({why})."),
        (Failure::Unreachable(why), false) => format!("Could not reach the provider ({why})."),
        (Failure::Cut(why), true) => format!("La respuesta se cortó ({why})."),
        (Failure::Cut(why), false) => format!("The answer was cut off ({why})."),
        (Failure::Provider(message), true) => format!("El proveedor respondió: {message}"),
        (Failure::Provider(message), false) => format!("The provider said: {message}"),
        (Failure::Status(code), true) => format!("El proveedor respondió con un error ({code})."),
        (Failure::Status(code), false) => format!("The provider answered with an error ({code})."),
    }
}

/// Connects the panel.
pub fn connect(app: &App) {
    let a = app.global::<Assistant>();
    a.set_chat(ModelRc::from(chat_model()));

    let weak = app.as_weak();
    a.on_save_setup(move || {
        let Some(app) = weak.upgrade() else { return };
        let a = app.global::<Assistant>();
        let key = a.get_key().trim().to_string();
        if !key.is_empty() {
            secrets::save(key_name(a.get_provider()), &key);
        }
        a.set_key("".into());
        refresh(&app);
        if a.get_ready() {
            a.set_setup(false);
        }
        crate::prefs::save(&app);
    });
    let weak = app.as_weak();
    a.on_forget_key(move || {
        let Some(app) = weak.upgrade() else { return };
        secrets::forget(key_name(app.global::<Assistant>().get_provider()));
        refresh(&app);
    });
    let weak = app.as_weak();
    a.on_act(move |task, question| {
        let Some(app) = weak.upgrade() else { return };
        let task = match task {
            0 => Task::Explain,
            1 => Task::Recap,
            2 => Task::Translate,
            _ => Task::Ask,
        };
        act(&app, task, question.to_string());
    });
    let weak = app.as_weak();
    a.on_send(move || {
        if let Some(app) = weak.upgrade() {
            send(&app);
        }
    });
    let weak = app.as_weak();
    a.on_cancel_send(move || {
        STATE.with(|s| s.borrow_mut().pending = None);
        if let Some(app) = weak.upgrade() {
            app.global::<Assistant>().set_confirming(false);
        }
    });
    let weak = app.as_weak();
    a.on_stop(move || {
        stop();
        STATE.with(|s| s.borrow_mut().generation += 1);
        if let Some(app) = weak.upgrade() {
            app.global::<Assistant>().set_busy(false);
            // What arrived stays; the conversation goes on from it.
            let chat = chat_model();
            let answer = chat
                .row_data(chat.row_count().saturating_sub(1))
                .map(|l| l.text.to_string())
                .unwrap_or_default();
            STATE.with(|s| {
                if let Some(conversation) = &mut s.borrow_mut().conversation {
                    conversation.turns.push((Role::Assistant, answer));
                }
            });
        }
    });
    let weak = app.as_weak();
    a.on_new_chat(move || {
        if let Some(app) = weak.upgrade() {
            reset(&app);
        }
    });
    refresh(app);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_texts_show_their_ends() {
        let (start, end) = ends("abcdefghij", 3);
        assert_eq!((start.as_str(), end.as_str()), ("abc", "hij"));
        let (start, end) = ends("abc", 3);
        assert_eq!((start.as_str(), end.as_str()), ("abc", ""));
    }
}
