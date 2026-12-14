//! Hibernation's frame update: the pending wake queue and its budget, the
//! watchdog for objects that never get ready, and attached objects taking
//! their parent's state.
//!
//! From the 360 code (`docs/fidelity/hibernation.md`):
//!
//! - An object leaving every viewer's wake radius hibernates at once; one
//!   entering it joins the **pending queue** (`Hib_UpdateFrame` 0x8225AE18,
//!   `Hib_QueuePendingWake` 0x8225AD38), which is taken first in, first
//!   out (`Hib_SortPending` 0x8225B6E8).
//! - Each frame the entries that can wake (`Hib_CanWake` 0x8225A368) are
//!   woken while the frame's time is under the **budget**: it starts at
//!   [`BUDGET_START`] units, grows by [`BUDGET_STEP`] each frame that leaves
//!   ready work behind and goes back to [`BUDGET_START`] when a frame
//!   finishes the queue. A unit is read as a microsecond (inferred).
//! - **Watchdog:** the first pending object that is not ready is watched.
//!   The same one as last frame counts up by 1 while the streaming reader
//!   is busy, else to the next multiple of 64. At [`WATCH_FORCE`] it is
//!   checked again with force; at [`WATCH_DROP`] it is taken off the queue
//!   and hibernated.
//! - **Attached objects** (`HibLink_OnAttach0..4` 0x8227B4B0..) leave the
//!   grid and take their parent's state; they wake and hibernate with it
//!   (`Hib_WakeObject` 0x8225A6F0, `Hib_HibernateObject` 0x82259B78).
//! - A viewer wakes an object inside its radius; it sleeps only past the
//!   radius plus 7 m for every viewer (`HibGrid_TestCellSlots`
//!   0x8285B030, up to 4 viewers).

use std::collections::VecDeque;

use m2_math::glam::Vec3;

/// The frame's starting budget, in timebase units (0x82BD21A4).
pub const BUDGET_START: f32 = 1000.0;
/// How much the budget grows each frame that leaves ready work behind.
pub const BUDGET_STEP: f32 = 300.0;
/// The watchdog's count at which the object is checked again with force.
pub const WATCH_FORCE: u32 = 0x200;
/// The watchdog's count at which the object is given up on.
pub const WATCH_DROP: u32 = 0x800;
/// How much farther than its radius every viewer must be before it
/// sleeps, m (0x820D329C).
pub const SLEEP_MARGIN: f32 = 7.0;

/// Whether an object of wake `radius` is awake next, `awake` now, with
/// `viewers` (the players): any viewer inside the radius wakes it; it
/// sleeps only when every viewer is past the radius plus [`SLEEP_MARGIN`].
/// Measured flat.
pub fn wanted(awake: bool, at: Vec3, radius: f32, viewers: &[Vec3]) -> bool {
    viewers.iter().any(|v| {
        let d = (at - *v).with_y(0.0).length();
        if awake {
            d <= radius + SLEEP_MARGIN
        } else {
            d <= radius
        }
    })
}

/// What a frame of the queue did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    /// Woken, in order.
    pub woken: Vec<u32>,
    /// Given up on by the watchdog: they hibernate.
    pub dropped: Vec<u32>,
}

/// The pending wake queue.
#[derive(Clone, Debug, PartialEq)]
pub struct WakeQueue {
    pending: VecDeque<u32>,
    /// This frame's budget, units.
    pub budget: f32,
    watch: Option<(u32, u32)>,
}

impl Default for WakeQueue {
    fn default() -> Self {
        Self {
            pending: VecDeque::new(),
            budget: BUDGET_START,
            watch: None,
        }
    }
}

impl WakeQueue {
    /// `who` is to wake: it joins the back of the queue (once).
    pub fn request(&mut self, who: u32) {
        if !self.pending.contains(&who) {
            self.pending.push_back(who);
        }
    }

    /// `who` hibernates: it leaves the queue.
    pub fn cancel(&mut self, who: u32) {
        self.pending.retain(|&p| p != who);
    }

    /// Whether `who` is waiting to wake.
    pub fn is_pending(&self, who: u32) -> bool {
        self.pending.contains(&who)
    }

    /// Those waiting, first first.
    pub fn pending(&self) -> impl Iterator<Item = u32> + '_ {
        self.pending.iter().copied()
    }

    /// How many wait.
    pub fn len(&self) -> usize {
        self.pending.len()
    }

    /// Whether none wait.
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    /// A frame: `can_wake(who, force)` says whether an object is ready;
    /// `spent()` gives the units used so far this frame; `reader_busy`
    /// whether the streaming reader has bytes outstanding.
    pub fn frame(
        &mut self,
        mut can_wake: impl FnMut(u32, bool) -> bool,
        mut spent: impl FnMut() -> f32,
        reader_busy: bool,
    ) -> Frame {
        let mut out = Frame::default();
        let ready: Vec<bool> = self.pending.iter().map(|&p| can_wake(p, false)).collect();
        // The watchdog, on the first one not ready.
        let first = self
            .pending
            .iter()
            .zip(&ready)
            .find(|(_, r)| !**r)
            .map(|(&p, _)| p);
        let mut forced = None;
        match first {
            Some(p) => {
                let count = match self.watch {
                    Some((w, c)) if w == p => {
                        if reader_busy {
                            c + 1
                        } else {
                            (c / 64 + 1) * 64
                        }
                    }
                    _ => 0,
                };
                self.watch = Some((p, count));
                if count >= WATCH_DROP {
                    out.dropped.push(p);
                    self.watch = None;
                } else if count >= WATCH_FORCE && can_wake(p, true) {
                    forced = Some(p);
                }
            }
            None => self.watch = None,
        }
        let mut left_behind = false;
        let mut keep = VecDeque::new();
        for (p, r) in std::mem::take(&mut self.pending).into_iter().zip(ready) {
            if out.dropped.contains(&p) {
                continue;
            }
            let ready = r || forced == Some(p);
            if ready && spent() < self.budget {
                out.woken.push(p);
            } else {
                left_behind |= ready;
                keep.push_back(p);
            }
        }
        self.pending = keep;
        if left_behind {
            self.budget += BUDGET_STEP;
        } else if self.pending.is_empty() {
            self.budget = BUDGET_START;
        }
        out
    }
}

/// Attached objects take their parent's state: `parent_of(child)` gives
/// a child's parent; each child in `children` gets the awake state of the
/// root of its chain through `awake`.
pub fn follow_parents(
    children: &[u32],
    parent_of: impl Fn(u32) -> Option<u32>,
    awake: impl Fn(u32) -> Option<bool>,
) -> Vec<(u32, bool)> {
    children
        .iter()
        .filter_map(|&c| {
            let mut root = parent_of(c)?;
            for _ in 0..8 {
                match parent_of(root) {
                    Some(p) if p != c => root = p,
                    _ => break,
                }
            }
            Some((c, awake(root)?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // A vehicle riding itself, or two riding each other, ends: each child
    // takes the state at most 8 links up, never round to itself.
    #[test]
    fn a_chain_of_parents_that_loops_still_ends() {
        let parent = |c: u32| match c {
            1 => Some(50),
            50 => Some(50),
            2 => Some(3),
            3 => Some(2),
            _ => None,
        };
        let awake = |r: u32| Some(r == 50 || r == 3);
        let got = follow_parents(&[1, 50, 2, 3], parent, awake);
        assert_eq!(got, vec![(1, true), (50, true), (2, true), (3, false)]);
    }

    #[test]
    fn a_viewer_wakes_inside_the_radius_and_all_must_be_7_m_past_it() {
        let o = Vec3::ZERO;
        let near = Vec3::new(50.0, 300.0, 0.0);
        let edge = Vec3::new(105.0, 0.0, 0.0);
        let far = Vec3::new(200.0, 0.0, 0.0);
        assert!(wanted(false, o, 100.0, &[far, near]));
        assert!(!wanted(false, o, 100.0, &[edge]));
        assert!(wanted(true, o, 100.0, &[edge]));
        assert!(!wanted(true, o, 100.0, &[far]));
        assert!(!wanted(true, o, 100.0, &[]));
    }

    #[test]
    fn ready_wakes_go_first_in_first_out_within_the_budget() {
        let mut q = WakeQueue::default();
        for i in 1..=5 {
            q.request(i);
        }
        q.request(3);
        assert_eq!(q.len(), 5);
        // Each wake costs 400 units: two fit under 1000, the rest wait and
        // the budget grows.
        let mut used = 0.0;
        let f = q.frame(
            |_, _| true,
            || {
                let u = used;
                used += 400.0;
                u
            },
            false,
        );
        assert_eq!(f.woken, [1, 2, 3]);
        assert_eq!(q.budget, BUDGET_START + BUDGET_STEP);
        let mut used = 0.0;
        let f = q.frame(
            |_, _| true,
            || {
                let u = used;
                used += 400.0;
                u
            },
            false,
        );
        assert_eq!(f.woken, [4, 5]);
        assert_eq!(q.budget, BUDGET_START);
        // A hibernating one leaves the queue.
        q.request(9);
        q.cancel(9);
        assert!(q.is_empty());
    }

    #[test]
    fn one_never_ready_is_forced_then_given_up() {
        let mut q = WakeQueue::default();
        q.request(7);
        q.request(8);
        // Reader idle: 0, 64, ..., 512 forces (still not ready), 2048 drops.
        let mut frames = 0;
        let dropped = loop {
            frames += 1;
            let f = q.frame(|p, _| p != 7, || 0.0, false);
            if frames == 1 {
                assert_eq!(f.woken, [8]);
            }
            if !f.dropped.is_empty() {
                break f.dropped;
            }
            assert!(frames < 100);
        };
        assert_eq!(dropped, [7]);
        assert_eq!(frames, 33);
        // Ready on force: woken at 512 (9 frames with the reader idle).
        q.request(5);
        let mut frames = 0;
        loop {
            frames += 1;
            let f = q.frame(|_, force| force, || 0.0, false);
            if f.woken == [5] {
                break;
            }
            assert!(frames < 100);
        }
        assert_eq!(frames, 9);
    }

    #[test]
    fn attached_objects_take_their_roots_state() {
        // A weapon (3) carried by a rider (2) of a vehicle (1).
        let parent = |c: u32| match c {
            3 => Some(2),
            2 => Some(1),
            _ => None,
        };
        let out = follow_parents(&[3, 2], parent, |r| (r == 1).then_some(false));
        assert_eq!(out, [(3, false), (2, false)]);
    }
}
