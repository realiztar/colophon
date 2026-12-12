//! The window, opened as `dioxus_native::launch` opens it, with two
//! additions: the frames are timed, and the covers come from the thumbnail
//! files through a `cover://ID` scheme of the document's own.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use blitz_dom::StyleThreading;
use blitz_shell::{BlitzShellProxy, WindowConfig, create_default_event_loop};
use blitz_traits::net::{NetHandler, NetProvider, Request};
use colophon_spike_ui::covers::Thumbnails;
use dioxus_native::prelude::{Element, VirtualDom};
use dioxus_native::{
    DioxusDocument, DioxusNativeApplication, DioxusNativeWindowRenderer, DocumentConfig, RendererOptions,
};
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, StartCause, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::window::{WindowAttributes, WindowId};

use dioxus_native::winit;

/// Opens the window with `root` in it and runs until it closes.
pub fn launch(root: fn() -> Element, attributes: WindowAttributes, covers: Thumbnails) {
    let event_loop = create_default_event_loop();
    let (proxy, events) = BlitzShellProxy::new(event_loop.create_proxy());
    let vdom = VirtualDom::new(root);
    let document = DioxusDocument::new(
        vdom,
        DocumentConfig {
            net_provider: Some(Arc::new(CoverProvider::new(covers, 2)) as Arc<dyn NetProvider>),
            style_threading: StyleThreading::Parallel,
            ..Default::default()
        },
    );
    let renderer = DioxusNativeWindowRenderer::with_options(RendererOptions::default());
    let config = WindowConfig::with_attributes(Box::new(document) as _, renderer, attributes);
    let app = DioxusNativeApplication::new(proxy, events, config);
    if let Err(e) = event_loop.run_app(Box::new(Timed { inner: app })) {
        log::error!("event loop: {e}");
    }
}

static QUIT: AtomicBool = AtomicBool::new(false);

/// Ends the event loop at the end of its current turn.
pub fn quit() {
    QUIT.store(true, Ordering::Relaxed);
}

/// Dioxus Native's application, with each frame timed: from the start to the
/// end of drawing it, which is styles, layout, painting and presenting.
struct Timed<A> {
    inner: A,
}

impl<A: ApplicationHandler> ApplicationHandler for Timed<A> {
    fn new_events(&mut self, event_loop: &dyn ActiveEventLoop, cause: StartCause) {
        self.inner.new_events(event_loop, cause);
    }

    fn resumed(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.inner.resumed(event_loop);
    }

    fn can_create_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.inner.can_create_surfaces(event_loop);
    }

    fn proxy_wake_up(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.inner.proxy_wake_up(event_loop);
    }

    fn window_event(&mut self, event_loop: &dyn ActiveEventLoop, window_id: WindowId, event: WindowEvent) {
        if matches!(event, WindowEvent::RedrawRequested) {
            let start = Instant::now();
            self.inner.window_event(event_loop, window_id, event);
            crate::frame_drawn(start, Instant::now());
        } else {
            self.inner.window_event(event_loop, window_id, event);
        }
    }

    fn device_event(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        device_id: Option<DeviceId>,
        event: DeviceEvent,
    ) {
        self.inner.device_event(event_loop, device_id, event);
    }

    fn about_to_wait(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.inner.about_to_wait(event_loop);
        if QUIT.load(Ordering::Relaxed) {
            event_loop.exit();
        }
    }

    fn suspended(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.inner.suspended(event_loop);
    }

    fn destroy_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.inner.destroy_surfaces(event_loop);
    }

    fn memory_warning(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.inner.memory_warning(event_loop);
    }
}

/// Serves `cover://ID` from the thumbnail files, on threads of its own:
/// Blitz decodes the JPEG in the handler, on the thread that calls it. The
/// newest requests go first, the covers on screen after a fast scroll; the
/// oldest ones are dropped past a limit, since their cells are long gone.
struct CoverProvider {
    queue: Arc<Queue>,
}

/// A cover to read: its book, its URL and who waits for it.
type CoverRequest = (usize, String, Box<dyn NetHandler>);

struct Queue {
    pending: Mutex<VecDeque<CoverRequest>>,
    ready: Condvar,
}

/// Requests waiting beyond this many: about three phone screens of covers.
const MAX_PENDING: usize = 64;

impl CoverProvider {
    fn new(thumbnails: Thumbnails, threads: usize) -> Self {
        let queue = Arc::new(Queue { pending: Mutex::new(VecDeque::new()), ready: Condvar::new() });
        for i in 0..threads {
            let queue = Arc::clone(&queue);
            let thumbnails = thumbnails.clone();
            let spawned = std::thread::Builder::new().name(format!("covers-{i}")).spawn(move || {
                loop {
                    let (id, url, handler) = {
                        let mut pending = queue.pending.lock().unwrap_or_else(|e| e.into_inner());
                        loop {
                            if let Some(next) = pending.pop_back() {
                                break next;
                            }
                            pending = queue.ready.wait(pending).unwrap_or_else(|e| e.into_inner());
                        }
                    };
                    match std::fs::read(thumbnails.path(id)) {
                        Ok(bytes) => handler.bytes(url, bytes::Bytes::from(bytes)),
                        Err(e) => handler.error(url, e.to_string()),
                    }
                }
            });
            if let Err(e) = spawned {
                log::error!("no thread for covers: {e}");
            }
        }
        Self { queue }
    }
}

impl NetProvider for CoverProvider {
    fn fetch(&self, _doc_id: usize, request: Request, handler: Box<dyn NetHandler>) {
        let url = request.url.to_string();
        let id = (request.url.scheme() == "cover")
            .then(|| request.url.host_str()?.parse::<usize>().ok())
            .flatten();
        let Some(id) = id else {
            handler.error(url, "only cover:// URLs here".into());
            return;
        };
        let mut pending = self.queue.pending.lock().unwrap_or_else(|e| e.into_inner());
        pending.push_back((id, url, handler));
        while pending.len() > MAX_PENDING {
            if let Some((_, url, handler)) = pending.pop_front() {
                handler.error(url, "scrolled away".into());
            }
        }
        drop(pending);
        self.queue.ready.notify_one();
    }
}
