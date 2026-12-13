//! Covers on demand: threads that decode the thumbnails the grid shows, and
//! the policy that decides which to ask for and which to drop, so memory
//! stays bounded however far the user scrolls.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;

use crate::covers::{Pixels, Thumbnails};

/// Threads that decode thumbnails, newest requests first.
#[derive(Debug)]
pub struct CoverLoader {
    shared: Arc<Shared>,
    threads: Vec<JoinHandle<()>>,
}

#[derive(Debug, Default)]
struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
}

#[derive(Debug, Default)]
struct Queue {
    wanted: VecDeque<usize>,
    closed: bool,
}

impl CoverLoader {
    /// `on_cover` runs on the loader's threads with each decoded cover.
    pub fn spawn(
        thumbnails: Thumbnails,
        threads: usize,
        on_cover: impl Fn(usize, Pixels) + Send + Sync + 'static,
    ) -> Self {
        let shared = Arc::new(Shared::default());
        let on_cover = Arc::new(on_cover);
        let threads = (0..threads.max(1))
            .map(|n| {
                let shared = Arc::clone(&shared);
                let thumbnails = thumbnails.clone();
                let on_cover = Arc::clone(&on_cover);
                std::thread::Builder::new()
                    .name(format!("covers-{n}"))
                    .spawn(move || {
                        while let Some(id) = next(&shared) {
                            match thumbnails.decode(id) {
                                Ok(pixels) => on_cover(id, pixels),
                                // Not made yet: asked again once it is.
                                Err(e) => log::debug!("cover {id}: {e}"),
                            }
                        }
                    })
                    .expect("a thread for covers")
            })
            .collect();
        Self { shared, threads }
    }

    /// Replaces what is pending with `ids`, in this order.
    pub fn request(&self, ids: &[usize]) {
        let mut queue = self.shared.queue.lock().unwrap_or_else(PoisonError::into_inner);
        queue.wanted.clear();
        queue.wanted.extend(ids);
        drop(queue);
        self.shared.wake.notify_all();
    }
}

fn next(shared: &Shared) -> Option<usize> {
    let mut queue = shared.queue.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        if queue.closed {
            return None;
        }
        if let Some(id) = queue.wanted.pop_front() {
            return Some(id);
        }
        queue = shared.wake.wait(queue).unwrap_or_else(PoisonError::into_inner);
    }
}

impl Drop for CoverLoader {
    fn drop(&mut self) {
        self.shared.queue.lock().unwrap_or_else(PoisonError::into_inner).closed = true;
        self.shared.wake.notify_all();
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    Empty,
    Requested,
    Loaded,
}

/// Which covers to hold: those on screen, a screen below and half a screen
/// above, within a limit that grows with how many fit on screen.
///
/// The grid may show the books in another order than their ids, or only
/// some of them: `set_order` tells which, and "below" and "above" follow
/// the grid.
#[derive(Debug)]
pub struct CoverWindow {
    slots: Vec<Slot>,
    /// The ids the grid shows, in its order.
    order: Vec<usize>,
    /// Where each id is in the grid; `HIDDEN` when the grid leaves it out.
    rank: Vec<usize>,
    loaded: usize,
    first: usize,
    last: usize,
    min_capacity: usize,
    capacity: usize,
}

const HIDDEN: usize = usize::MAX;

impl CoverWindow {
    pub fn new(books: usize, min_capacity: usize) -> Self {
        Self {
            slots: vec![Slot::Empty; books],
            order: (0..books).collect(),
            rank: (0..books).collect(),
            loaded: 0,
            first: 0,
            last: 0,
            min_capacity,
            capacity: min_capacity,
        }
    }

    /// The grid shows `order` (ids), in that order.
    pub fn set_order(&mut self, order: &[usize]) {
        self.order = order.iter().copied().filter(|&id| id < self.slots.len()).collect();
        self.rank = vec![HIDDEN; self.slots.len()];
        for (at, &id) in self.order.iter().enumerate() {
            self.rank[id] = at;
        }
    }

    /// The grid shows its places `first..=last`: the covers to ask for,
    /// most needed first.
    pub fn show(&mut self, first: usize, last: usize) -> Vec<usize> {
        if self.order.is_empty() {
            return Vec::new();
        }
        let last = last.min(self.order.len() - 1);
        let first = first.min(last);
        self.first = first;
        self.last = last;
        let count = last - first + 1;
        self.capacity = (count * 3).max(self.min_capacity);
        let below = (last + 1)..(last + 1 + count).min(self.order.len());
        let above = first.saturating_sub(count / 2)..first;
        let wanted: Vec<usize> =
            (first..=last).chain(below).chain(above.rev()).map(|at| self.order[at]).collect();
        // What was asked for and is no longer wanted will not come.
        for slot in &mut self.slots {
            if *slot == Slot::Requested {
                *slot = Slot::Empty;
            }
        }
        let ask: Vec<usize> = wanted.into_iter().filter(|&id| self.slots[id] == Slot::Empty).collect();
        for &id in &ask {
            self.slots[id] = Slot::Requested;
        }
        ask
    }

    /// Cover `id` arrived: the covers to drop to stay within the limit.
    pub fn arrived(&mut self, id: usize) -> Vec<usize> {
        let Some(slot) = self.slots.get_mut(id) else { return Vec::new() };
        if *slot != Slot::Loaded {
            *slot = Slot::Loaded;
            self.loaded += 1;
        }
        let mut drop = Vec::new();
        if self.loaded > self.capacity {
            let (first, last) = (self.first, self.last);
            let rank = &self.rank;
            // Books the grid leaves out are the farthest of all.
            let distance = |i: usize| match rank[i] {
                HIDDEN => HIDDEN,
                at if at < first => first - at,
                at => at.saturating_sub(last),
            };
            let mut far: Vec<usize> =
                (0..self.slots.len()).filter(|&i| self.slots[i] == Slot::Loaded && distance(i) > 0).collect();
            far.sort_by_key(|&i| std::cmp::Reverse(distance(i)));
            for i in far.into_iter().take(self.loaded - self.capacity) {
                self.slots[i] = Slot::Empty;
                self.loaded -= 1;
                drop.push(i);
            }
        }
        drop
    }

    /// The library now holds `books`: new books at the end start empty, and
    /// the grid shows them all in order until `set_order` says otherwise.
    pub fn resize(&mut self, books: usize) {
        if books < self.slots.len() {
            self.loaded -= self.slots[books..].iter().filter(|s| **s == Slot::Loaded).count();
        }
        self.slots.resize(books, Slot::Empty);
        self.order = (0..books).collect();
        self.rank = (0..books).collect();
        self.first = self.first.min(books.saturating_sub(1));
        self.last = self.last.min(books.saturating_sub(1));
    }

    /// Book `id`'s cover changed: it is asked for again.
    pub fn forget(&mut self, id: usize) {
        if let Some(slot) = self.slots.get_mut(id) {
            if *slot == Slot::Loaded {
                self.loaded -= 1;
            }
            *slot = Slot::Empty;
        }
    }

    /// The thumbnails were (re)made: ask again for what is missing.
    pub fn forget_requests(&mut self) {
        for slot in &mut self.slots {
            if *slot == Slot::Requested {
                *slot = Slot::Empty;
            }
        }
    }

    pub fn loaded(&self) -> usize {
        self.loaded
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_for_the_screen_first_and_keeps_memory_bounded() {
        let mut window = CoverWindow::new(500, 10);
        let ask = window.show(0, 8);
        assert_eq!(&ask[..9], &(0..=8).collect::<Vec<_>>()[..]);
        assert_eq!(ask.len(), 18, "a screen below, nothing above the top");
        for id in ask {
            assert!(window.arrived(id).is_empty());
        }
        // Far down: the new screen first, then what is around it.
        let ask = window.show(300, 308);
        assert_eq!(ask[0], 300);
        let mut dropped = Vec::new();
        for id in ask {
            dropped.extend(window.arrived(id));
        }
        assert_eq!(window.loaded(), 27, "at most three screens");
        assert!(dropped.iter().all(|&i| i < 100), "the old screens go first");
        // Back up: what was dropped is asked for again.
        assert!(window.show(0, 8).contains(&0));
    }

    #[test]
    fn follows_the_grid_order() {
        let mut window = CoverWindow::new(100, 4);
        // Newest first, and only the even books.
        let order: Vec<usize> = (0..100).rev().filter(|i| i % 2 == 0).collect();
        window.set_order(&order);
        let ask = window.show(0, 1);
        assert_eq!(&ask[..2], &[98, 96], "the grid's first places");
        assert!(ask.iter().all(|i| i % 2 == 0), "nothing the grid leaves out");
        for id in ask {
            window.arrived(id);
        }
        // Far down the grid: the places near the top go first.
        let ask = window.show(40, 41);
        assert_eq!(&ask[..2], &[order[40], order[41]]);
        let mut dropped = Vec::new();
        for id in ask {
            dropped.extend(window.arrived(id));
        }
        assert!(dropped.contains(&98));
    }
}
