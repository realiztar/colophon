//! The thread that lays out and paints pages, so the interface never waits
//! for the engine. It owns the fonts and the open book; the apps send it
//! commands and get painted pages back through a callback, on its thread.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use colophon_layout::Settings;

use crate::pages::{BookPages, PageImage, Place};

#[derive(Debug)]
pub enum PageCommand {
    /// At `at`, else at the first page.
    Open {
        path: PathBuf,
        settings: Settings,
        at: Option<Place>,
    },
    /// True forward, false back.
    Turn(bool),
    /// New typography or page size, keeping the position.
    Settings(Settings),
    Close,
}

#[derive(Debug, Clone)]
pub struct PageEvent {
    pub image: PageImage,
    pub title: String,
    /// (document, documents, page, pages), counted from 1.
    pub location: (usize, usize, usize, usize),
    pub progress: f32,
    /// Where the page starts, to come back to it.
    pub place: Option<Place>,
    /// The turn that brought this page, if any: true forward.
    pub forward: Option<bool>,
    /// Layout of the document on screen, when this command laid it out.
    pub layout: Option<Duration>,
    /// From receiving the command to the painted page.
    pub latency: Duration,
}

#[derive(Debug)]
pub struct PageWorker {
    commands: Sender<PageCommand>,
    thread: Option<JoinHandle<()>>,
}

impl PageWorker {
    /// Starts the thread. `on_page` gets each page painted; `on_error`
    /// what failed.
    pub fn spawn(
        on_page: impl Fn(PageEvent) + Send + 'static,
        on_error: impl Fn(String) + Send + 'static,
    ) -> Self {
        let (commands, receiver) = channel();
        let thread = std::thread::Builder::new()
            .name("pages".into())
            .spawn(move || run(&receiver, &on_page, &on_error))
            .expect("a thread for pages");
        Self { commands, thread: Some(thread) }
    }

    pub fn send(&self, command: PageCommand) {
        // The thread only ends when this handle drops.
        let _ = self.commands.send(command);
    }
}

impl Drop for PageWorker {
    fn drop(&mut self) {
        let _ = self.commands.send(PageCommand::Close);
        // Not joined: the app may be leaving, and a page in progress takes
        // a few ms at most.
        drop(self.thread.take());
    }
}

fn run(receiver: &Receiver<PageCommand>, on_page: &dyn Fn(PageEvent), on_error: &dyn Fn(String)) {
    let fonts = crate::font_context();
    let mut book: Option<BookPages> = None;
    while let Ok(first) = receiver.recv() {
        let start = Instant::now();
        // Apply everything queued before painting: several turns or
        // settings in a row paint only the last page.
        let mut next = Some(first);
        let mut forward = None;
        let mut laid_out = None;
        let mut close = false;
        while let Some(command) = next.take() {
            match command {
                PageCommand::Open { path, settings, at } => match match &at {
                    Some(place) => BookPages::open_at(&path, settings, &fonts, place),
                    None => BookPages::open(&path, settings, &fonts),
                } {
                    Ok(pages) => {
                        laid_out = Some(pages.last_layout);
                        forward = None;
                        book = Some(pages);
                    }
                    Err(e) => {
                        book = None;
                        on_error(format!("{}: {e}", path.display()));
                    }
                },
                PageCommand::Turn(ahead) => {
                    if let Some(pages) = &mut book {
                        let moved = if ahead { pages.next(&fonts) } else { pages.previous(&fonts) };
                        match moved {
                            // Animate the last turn that moved.
                            Ok(true) => forward = Some(ahead),
                            Ok(false) => {}
                            Err(e) => on_error(e.to_string()),
                        }
                    }
                }
                PageCommand::Settings(settings) => {
                    if let Some(pages) = &mut book
                        && pages.settings() != &settings
                    {
                        let started = Instant::now();
                        if let Err(e) = pages.set_settings(settings, &fonts) {
                            on_error(e.to_string());
                        }
                        laid_out = Some(started.elapsed());
                    }
                }
                PageCommand::Close => {
                    book = None;
                    close = true;
                }
            }
            next = match receiver.try_recv() {
                Ok(command) => Some(command),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return,
            };
        }
        if close && book.is_none() {
            continue;
        }
        if let Some(pages) = &mut book {
            let image = pages.render();
            on_page(PageEvent {
                image,
                title: pages.title.clone(),
                location: pages.location(),
                progress: pages.progress(),
                place: pages.place(),
                forward,
                layout: laid_out,
                latency: start.elapsed(),
            });
        }
    }
}
