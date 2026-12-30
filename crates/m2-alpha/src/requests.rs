//! Models asked for one at a time while the game runs (the scripts'
//! vehicles, traffic, people, chunks), each read on a thread of its own and
//! taken in by [`crate::scene::Scene::update`].
//!
//! Each is counted from the asking until it is taken in or given up, so the
//! scripts' streaming wait can last until none is under way
//! ([`crate::game::Game::place_loading`]), and how many are taken in goes by
//! the ticks that have passed, not the frames drawn ([`Requests::due`]).
//!
//! # Provenance
//!
//! - From the 360 code: `WaitForStreaming` (update 0x8220F0D0) goes on while
//!   the resource manager has anything waiting or under way, whatever kind.
//! - Invented: a thread a model, one model taken in a tick (it was one a
//!   frame), and at most [`MOST_A_FRAME`]. The 360 has no such count: it
//!   commits every read that has finished (`ResMgr_CommitReady` 0x828473E0,
//!   docs/fidelity/streaming.md) and wakes objects by a budget of time a
//!   frame (0x82BD21A4, docs/fidelity/hibernation.md).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

/// The most taken in by one frame, however many ticks it lasted (invented):
/// each uploads a model, and after a hitch the 15 ticks a frame may catch up
/// would otherwise bring as many uploads and make the next frame long too.
/// Down to 10 frames a second it cuts nothing off.
const MOST_A_FRAME: usize = 6;

/// Takes its request off the count when the last holder lets go of it.
#[derive(Debug)]
struct Ticket(Arc<AtomicUsize>);

impl Drop for Ticket {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

/// Where a request's thread sends what it read. Dropped with nothing sent,
/// the request is given up.
pub struct Reply<T> {
    tx: Sender<(T, Arc<Ticket>)>,
    ticket: Arc<Ticket>,
}

impl<T> Reply<T> {
    pub fn send(&self, what: T) {
        // With nobody left to take it the game has closed.
        let _ = self.tx.send((what, self.ticket.clone()));
    }
}

pub struct Requests<T> {
    tx: Sender<(T, Arc<Ticket>)>,
    rx: Receiver<(T, Arc<Ticket>)>,
    count: Arc<AtomicUsize>,
    /// Ticks since models were last taken in.
    ticks: usize,
}

impl<T> std::fmt::Debug for Requests<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (f.debug_struct("Requests"))
            .field("waiting", &self.waiting())
            .finish_non_exhaustive()
    }
}

impl<T> Default for Requests<T> {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self {
            tx,
            rx,
            count: Arc::default(),
            ticks: 0,
        }
    }
}

impl<T> Requests<T> {
    /// One more is asked for.
    pub fn ask(&self) -> Reply<T> {
        self.count.fetch_add(1, Ordering::Relaxed);
        Reply {
            tx: self.tx.clone(),
            ticket: Arc::new(Ticket(self.count.clone())),
        }
    }

    /// How many are still being read, or read and not taken in.
    pub fn waiting(&self) -> usize {
        self.count.load(Ordering::Acquire)
    }

    /// The next that has been read.
    pub fn take(&self) -> Option<T> {
        self.rx.try_recv().ok().map(|(what, _)| what)
    }

    /// A tick of the game has passed.
    pub fn tick(&mut self) {
        self.ticks = self.ticks.saturating_add(1);
    }

    /// How many may be taken in this frame: one for each tick since the
    /// last, up to [`MOST_A_FRAME`], and one in a frame without a tick.
    pub fn due(&mut self) -> usize {
        std::mem::take(&mut self.ticks).clamp(1, MOST_A_FRAME)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_counts_until_it_is_taken_or_given_up() {
        let r = Requests::<u32>::default();
        let (a, b) = (r.ask(), r.ask());
        assert_eq!(r.waiting(), 2);
        a.send(7);
        drop(a);
        assert_eq!(r.waiting(), 2, "read, not taken in");
        assert_eq!(r.take(), Some(7));
        assert_eq!(r.waiting(), 1);
        // Its model could not be read.
        drop(b);
        assert_eq!((r.waiting(), r.take()), (0, None));
    }

    #[test]
    fn as_many_are_due_as_ticks_have_passed_up_to_the_most() {
        let mut r = Requests::<u32>::default();
        assert_eq!(r.due(), 1);
        for (ticks, due) in [(1, 1), (4, 4), (6, 6), (15, 6)] {
            for _ in 0..ticks {
                r.tick();
            }
            assert_eq!((r.due(), r.due()), (due, 1));
        }
    }
}
