//! The window: winit for events and softbuffer to show the frames the app
//! paints, the same on desktop and on Android.

use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, Touch, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};
use winit::window::{Window, WindowId};

use crate::app::{App, Command, Input, Notify};
use crate::bench::{BenchEvent, BookSource};
use crate::platform::DeviceInfo;

/// Runs the app until its window closes. `started`: when the process started,
/// to report the time to the first frame.
pub fn run(
    event_loop: EventLoop<BenchEvent>,
    books: Vec<BookSource>,
    device: DeviceInfo,
    started: Instant,
) -> Result<(), winit::error::EventLoopError> {
    let proxy = Mutex::new(event_loop.create_proxy());
    let notify: Notify = Arc::new(move |event| {
        if let Ok(proxy) = proxy.lock() {
            let _ = proxy.send_event(event);
        }
    });
    let mut shell = Shell {
        app: App::new(books, device, Some(notify), started),
        window: None,
        surface: None,
        cursor: PhysicalPosition::new(0.0, 0.0),
        press: None,
        last: None,
    };
    event_loop.run_app(&mut shell)
}

/// Pointer id of the mouse, next to touch ids.
const MOUSE: u64 = u64::MAX;
/// Movement under which a press is a tap, in window pixels.
const SLOP: f64 = 24.0;

struct Shell {
    app: App,
    window: Option<Rc<Window>>,
    surface: Option<softbuffer::Surface<Rc<Window>, Rc<Window>>>,
    cursor: PhysicalPosition<f64>,
    /// The pointer pressed and where it went down.
    press: Option<(u64, PhysicalPosition<f64>)>,
    /// Where the pressed pointer was last, to scroll while dragging.
    last: Option<PhysicalPosition<f64>>,
}

impl ApplicationHandler<BenchEvent> for Shell {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let attributes = Window::default_attributes()
            .with_title("Colophon · prueba A")
            .with_inner_size(LogicalSize::new(420.0, 860.0));
        let window = match event_loop.create_window(attributes) {
            Ok(window) => Rc::new(window),
            Err(e) => {
                log::error!("no window: {e}");
                return event_loop.exit();
            }
        };
        let surface = softbuffer::Context::new(window.clone())
            .and_then(|context| softbuffer::Surface::new(&context, window.clone()));
        match surface {
            Ok(surface) => self.surface = Some(surface),
            Err(e) => {
                log::error!("no surface: {e}");
                return event_loop.exit();
            }
        }
        let size = window.inner_size();
        log::info!("window {}×{} at {}", size.width, size.height, window.scale_factor());
        self.app.resize(size.width, size.height, window.scale_factor() as f32);
        window.request_redraw();
        self.window = Some(window);
    }

    fn suspended(&mut self, _: &ActiveEventLoop) {
        // Android destroys the native window: let go of what refers to it.
        self.surface = None;
        self.window = None;
    }

    /// Leaves when the system destroys the activity, which comes after its
    /// window: winit says nothing of it, and Android waits for the app.
    #[cfg(target_os = "android")]
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        use winit::platform::android::ActiveEventLoopExtAndroid;
        if self.window.is_none() && crate::platform::android::activity_destroyed(event_loop.android_app()) {
            log::info!("activity destroyed");
            event_loop.exit();
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, event: BenchEvent) {
        self.app.bench_event(event);
        self.redraw();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                log::info!("resized to {}×{}", size.width, size.height);
                self.fit();
                self.redraw();
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                self.fit();
                self.redraw();
            }
            WindowEvent::RedrawRequested => self.paint(),
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = position;
                if self.press.is_some_and(|(id, _)| id == MOUSE) {
                    self.drag(position);
                }
            }
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => match state {
                ElementState::Pressed => self.start(MOUSE, self.cursor),
                ElementState::Released => self.end(MOUSE, self.cursor),
            },
            WindowEvent::Touch(Touch { phase, location, id, .. }) => match phase {
                TouchPhase::Started => self.start(id, location),
                TouchPhase::Moved if self.press.is_some_and(|(p, _)| p == id) => self.drag(location),
                TouchPhase::Moved => {}
                TouchPhase::Ended => self.end(id, location),
                TouchPhase::Cancelled => self.press = None,
            },
            WindowEvent::MouseWheel { delta, .. } => {
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y * 60.0,
                    MouseScrollDelta::PixelDelta(p) => -p.y as f32,
                };
                self.input(Input::Scroll { dy });
            }
            WindowEvent::KeyboardInput {
                event: KeyEvent { logical_key, physical_key, state: ElementState::Pressed, .. },
                ..
            } => {
                let command = command(&logical_key).or_else(|| key_command(physical_key));
                log::info!("key {logical_key:?} ({physical_key:?}): {command:?}");
                match command {
                    // Android's back on the first screen leaves the app.
                    Some(Command::Back) if cfg!(target_os = "android") && self.app.at_root() => {
                        event_loop.exit()
                    }
                    Some(command) => self.input(Input::Command(command)),
                    None => {}
                }
            }
            WindowEvent::DroppedFile(path) => match std::fs::read(&path) {
                Ok(bytes) => {
                    let name =
                        path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                    self.input(Input::Open(BookSource::new(&name, bytes, 0.0)));
                }
                Err(e) => log::error!("{}: {e}", path.display()),
            },
            _ => {}
        }
    }
}

impl Shell {
    fn input(&mut self, input: Input) {
        self.app.handle(input);
        self.redraw();
    }

    fn redraw(&self) {
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    /// Gives the app the window's size and scale.
    fn fit(&mut self) {
        if let Some(window) = &self.window {
            let size = window.inner_size();
            self.app.resize(size.width, size.height, window.scale_factor() as f32);
        }
    }

    fn start(&mut self, id: u64, at: PhysicalPosition<f64>) {
        self.press = Some((id, at));
        self.last = Some(at);
    }

    fn drag(&mut self, at: PhysicalPosition<f64>) {
        if let Some(last) = self.last {
            let dy = (last.y - at.y) as f32;
            if dy != 0.0 {
                self.input(Input::Scroll { dy });
            }
        }
        self.last = Some(at);
    }

    fn end(&mut self, id: u64, at: PhysicalPosition<f64>) {
        let Some((_, from)) = self.press.take().filter(|(pressed, _)| *pressed == id) else { return };
        self.last = None;
        let (dx, dy) = (at.x - from.x, at.y - from.y);
        if dx.abs() < SLOP && dy.abs() < SLOP {
            self.input(Input::Tap { x: at.x as f32, y: at.y as f32 });
        } else if dx.abs() > dy.abs() {
            self.input(Input::Swipe { dx: dx as f32 });
        }
    }

    fn paint(&mut self) {
        self.fit();
        let (Some(window), Some(surface)) = (&self.window, &mut self.surface) else { return };
        let size = window.inner_size();
        let (Some(width), Some(height)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return;
        };
        if let Err(e) = surface.resize(width, height) {
            return log::error!("resize: {e}");
        }
        let frame = self.app.draw();
        let mut buffer = match surface.buffer_mut() {
            Ok(buffer) => buffer,
            Err(e) => return log::error!("buffer: {e}"),
        };
        // softbuffer takes 0RGB words.
        for (pixel, [r, g, b, _]) in buffer.iter_mut().zip(frame.as_chunks::<4>().0) {
            *pixel = (u32::from(*r) << 16) | (u32::from(*g) << 8) | u32::from(*b);
        }
        if let Err(e) = buffer.present() {
            log::error!("present: {e}");
        }
    }
}

/// Keyboard shortcuts, by the character a key types.
fn command(key: &Key) -> Option<Command> {
    Some(match key {
        Key::Named(NamedKey::ArrowRight | NamedKey::ArrowDown | NamedKey::PageDown | NamedKey::Space) => {
            Command::Next
        }
        Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowUp | NamedKey::PageUp) => Command::Previous,
        Key::Named(NamedKey::Escape | NamedKey::BrowserBack | NamedKey::GoBack) => Command::Back,
        Key::Named(NamedKey::Enter) => Command::Toolbar,
        Key::Character(c) => match c.as_str() {
            "+" | "=" => Command::Bigger,
            "-" => Command::Smaller,
            "t" | "T" => Command::Theme,
            "h" | "H" => Command::Hyphens,
            "j" | "J" => Command::Justify,
            "b" | "B" => Command::NextBook,
            "l" | "L" => Command::Read(0),
            "m" | "M" => Command::Toolbar,
            "r" | "R" => Command::Rerun,
            "g" | "G" => Command::Gpu,
            _ => return None,
        },
        _ => return None,
    })
}

/// The same shortcuts by key position, for keys that type nothing known:
/// Android cannot always tell the character of a key it did not get from a
/// keyboard (`adb shell input keyevent`, which the smoke test uses).
fn key_command(key: PhysicalKey) -> Option<Command> {
    let PhysicalKey::Code(code) = key else { return None };
    Some(match code {
        KeyCode::Equal | KeyCode::NumpadAdd => Command::Bigger,
        KeyCode::Minus | KeyCode::NumpadSubtract => Command::Smaller,
        KeyCode::KeyT => Command::Theme,
        KeyCode::KeyH => Command::Hyphens,
        KeyCode::KeyJ => Command::Justify,
        KeyCode::KeyB => Command::NextBook,
        KeyCode::KeyL => Command::Read(0),
        KeyCode::KeyM => Command::Toolbar,
        KeyCode::KeyR => Command::Rerun,
        KeyCode::KeyG => Command::Gpu,
        _ => return None,
    })
}
