//! Time for async code: Dioxus Native's executor has no timers of its own
//! without tokio, so one thread wakes the sleepers when their time comes;
//! and the frames the window draws, to wait for the next one as a browser's
//! `requestAnimationFrame` does.

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::future::Future;
use std::pin::Pin;
use std::sync::OnceLock;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

/// A future that completes after `duration`.
pub fn sleep(duration: Duration) -> Sleep {
    Sleep { at: Instant::now() + duration }
}

#[derive(Debug)]
pub struct Sleep {
    at: Instant,
}

impl Future for Sleep {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if Instant::now() >= self.at {
            return Poll::Ready(());
        }
        // Again at each poll: the waker may have changed. An extra wake is
        // only an extra poll.
        if timers().send(Alarm { at: self.at, waker: cx.waker().clone() }).is_err() {
            return Poll::Ready(());
        }
        Poll::Pending
    }
}

struct Alarm {
    at: Instant,
    waker: Waker,
}

impl PartialEq for Alarm {
    fn eq(&self, other: &Self) -> bool {
        self.at == other.at
    }
}

impl Eq for Alarm {}

impl PartialOrd for Alarm {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Alarm {
    /// The earliest first, in a max-heap.
    fn cmp(&self, other: &Self) -> Ordering {
        other.at.cmp(&self.at)
    }
}

fn timers() -> &'static Sender<Alarm> {
    static TIMERS: OnceLock<Sender<Alarm>> = OnceLock::new();
    TIMERS.get_or_init(|| {
        let (sender, alarms) = mpsc::channel::<Alarm>();
        std::thread::Builder::new()
            .name("timers".into())
            .spawn(move || {
                let mut pending = BinaryHeap::new();
                loop {
                    let now = Instant::now();
                    while pending.peek().is_some_and(|alarm: &Alarm| alarm.at <= now) {
                        if let Some(alarm) = pending.pop() {
                            alarm.waker.wake();
                        }
                    }
                    let next = match pending.peek() {
                        Some(alarm) => alarms.recv_timeout(alarm.at - now),
                        None => alarms.recv().map_err(|_| RecvTimeoutError::Disconnected),
                    };
                    match next {
                        Ok(alarm) => pending.push(alarm),
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
            })
            .expect("a thread for timers");
        sender
    })
}

thread_local! {
    static FRAMES: Cell<u64> = const { Cell::new(0) };
    static WAITING: RefCell<Vec<Waker>> = const { RefCell::new(Vec::new()) };
}

/// The window drew a frame: wakes those waiting for one.
pub fn frame_drawn() {
    FRAMES.set(FRAMES.get() + 1);
    for waker in WAITING.take() {
        waker.wake();
    }
}

/// A future that completes once the window has drawn the next frame: the
/// styles set before it are on screen, so a CSS transition can start from
/// them. Something must ask for that frame, such as a change to the page.
pub fn next_frame() -> NextFrame {
    NextFrame { after: FRAMES.get() }
}

#[derive(Debug)]
pub struct NextFrame {
    after: u64,
}

impl Future for NextFrame {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if FRAMES.get() > self.after {
            return Poll::Ready(());
        }
        WAITING.with_borrow_mut(|waiting| waiting.push(cx.waker().clone()));
        Poll::Pending
    }
}

/// Waits for the next frame, but no longer than `limit`: a window that is
/// not drawing (minimized, or before its surface exists) never draws it.
pub async fn next_frame_or(limit: Duration) {
    let frame = next_frame();
    let timeout = sleep(limit);
    FirstOf(frame, timeout).await;
}

struct FirstOf<A, B>(A, B);

impl<A: Future<Output = ()> + Unpin, B: Future<Output = ()> + Unpin> Future for FirstOf<A, B> {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if Pin::new(&mut self.0).poll(cx).is_ready() {
            return Poll::Ready(());
        }
        Pin::new(&mut self.1).poll(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alarms_come_out_earliest_first() {
        let now = Instant::now();
        let waker = Waker::noop().clone();
        let mut heap = BinaryHeap::new();
        for ms in [30, 10, 20] {
            heap.push(Alarm { at: now + Duration::from_millis(ms), waker: waker.clone() });
        }
        let order: Vec<u128> = std::iter::from_fn(|| heap.pop()).map(|a| (a.at - now).as_millis()).collect();
        assert_eq!(order, [10, 20, 30]);
    }
}
