//! Hibernation: which objects are awake (simulated) and how they wake, as
//! the 360's hibernation grid and frame update do
//! ([`docs/fidelity/hibernation.md`](../../../docs/fidelity/hibernation.md)).
//!
//! **From the 360 code:**
//! - An object is awake while the flat (x, z) distance from it to the
//!   player is under its radius, 1.2 x its template's `HibernationControl`
//!   `Distance` (default 100 m) in single player (`Hib_RadiusFor`
//!   0x8227A4D8, scale 0x820C9BB8). It goes back to sleep only once
//!   [`RESLEEP_MARGIN`] (7 m) past it (`HibGrid_TestCellSlots` 0x8285B030,
//!   0x820D329C).
//! - Objects the player has left are hibernated at once. Objects she has
//!   come near are queued and woken first in, first out, each only once it
//!   is ready (`Hib_UpdateFrame` 0x8225AE18, `Hib_CanWake` 0x8225A368),
//!   while the frame's time is under its budget: 1000 units, 300 more each
//!   frame that leaves ready work behind, back to 1000 once the queue is
//!   done (0x82BD21A4).
//! - The first queued object that isn't ready is watched: the same one
//!   for 8 frames is checked again with "force"; for 32 it is dropped and
//!   hibernated (the counter, 64 a frame with the streaming reader idle,
//!   at 0x200 and 0x800).
//! - Attached objects leave the grid and follow what they are attached to
//!   (`HibLink_OnAttach0..4` 0x8227B4B0..).
//!
//! **Inferred:** the budget's unit is a microsecond of the frame's time
//! (0x82E80678 ticks per unit), so 1 ms a frame. The grid's quantised
//! positions are not ported: the distance is taken from the object's own
//! place. A forced check wakes the object here, because the parts
//! "ready" stands for have no forced form in the port.
//!
//! **Not ported:** split-screen radii, the 10,000 m radius of store
//! 0x83655EA4, the Q0-Q2 distances, the wake order by distance (mode
//! 0x8313418A), and the streaming reader's slower watchdog count.

use std::collections::{HashSet, VecDeque};

/// `HibernationControl` `Distance` without a record, metres.
pub const DEFAULT_DISTANCE: f32 = m2_engine::population::HIBERNATION_DEFAULT;
/// The radius's scale in single player (0x820C9BB8).
pub const RADIUS_SCALE: f32 = m2_engine::population::HIBERNATION_WAKE;
/// The frame's wake budget, microseconds (inferred unit), and what each
/// frame that leaves ready work behind adds to it (0x82BD21A4).
pub const BUDGET: f32 = 1000.0;
pub const BUDGET_GROWTH: f32 = 300.0;
/// Frames the same first object may wait unready before it is checked
/// with "force" (0x200 / 64), and before it is dropped (0x800 / 64).
pub const FORCE_AFTER: u32 = 8;
pub const DROP_AFTER: u32 = 32;

/// How far past its radius an awake (or queued) object must be to go
/// back to sleep, metres (0x820D329C).
pub const RESLEEP_MARGIN: f32 = 7.0;

/// The radius an object is awake within, metres: 1.2 x its `Distance`.
pub fn radius(distance: Option<u16>) -> f32 {
    distance.map_or(DEFAULT_DISTANCE, f32::from) * RADIUS_SCALE
}

/// Whether an object at `at` is within its radius of the player at
/// `player`, flat; one `held` (awake or queued to wake) stays within till
/// [`RESLEEP_MARGIN`] past it.
pub fn within(at: [f32; 3], player: [f32; 3], distance: Option<u16>, held: bool) -> bool {
    let (dx, dz) = (at[0] - player[0], at[2] - player[2]);
    let r = radius(distance) + if held { RESLEEP_MARGIN } else { 0.0 };
    dx * dx + dz * dz < r * r
}

/// What a frame of the queue did.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frame {
    /// Woken this frame.
    pub woke: usize,
    /// Dropped by the watchdog this frame.
    pub dropped: usize,
}

/// The objects waiting to wake, first in, first out, and the frame budget.
#[derive(Clone, Debug)]
pub struct WakeQueue {
    pending: VecDeque<u32>,
    queued: HashSet<u32>,
    /// This frame's budget, microseconds.
    pub budget: f32,
    /// The first unready object last frame, and how many frames running.
    watched: Option<(u32, u32)>,
}

impl Default for WakeQueue {
    fn default() -> Self {
        Self {
            pending: VecDeque::new(),
            queued: HashSet::new(),
            budget: BUDGET,
            watched: None,
        }
    }
}

impl WakeQueue {
    /// Queues `guid` to wake, unless it is queued already.
    pub fn push(&mut self, guid: u32) {
        if self.queued.insert(guid) {
            self.pending.push_back(guid);
        }
    }

    /// Takes `guid` off the queue (it was hibernated, or removed).
    pub fn remove(&mut self, guid: u32) {
        if self.queued.remove(&guid) {
            self.pending.retain(|&g| g != guid);
        }
    }

    pub fn contains(&self, guid: u32) -> bool {
        self.queued.contains(&guid)
    }

    pub fn len(&self) -> usize {
        self.pending.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    /// One frame: wakes the ready objects in the order they were queued
    /// while `elapsed()` (microseconds since the frame's wakes began) is
    /// under the budget. `ready(guid, force)` says whether one may wake;
    /// `set(guid, true)` wakes it, `set(guid, false)` hibernates one the
    /// watchdog gives up on.
    pub fn run(
        &mut self,
        mut ready: impl FnMut(u32, bool) -> bool,
        mut set: impl FnMut(u32, bool),
        mut elapsed: impl FnMut() -> f32,
    ) -> Frame {
        let mut frame = Frame::default();
        // The first unready one, watched across frames.
        let first_unready = self.pending.iter().copied().find(|&g| !ready(g, false));
        let mut forced = None;
        self.watched = match (first_unready, self.watched) {
            (Some(g), Some((w, n))) if g == w => Some((g, n + 1)),
            (Some(g), _) => Some((g, 1)),
            (None, _) => None,
        };
        if let Some((g, n)) = self.watched {
            if n >= DROP_AFTER {
                self.remove(g);
                set(g, false);
                self.watched = None;
                frame.dropped += 1;
            } else if n >= FORCE_AFTER && ready(g, true) {
                forced = Some(g);
            }
        }
        let mut left_ready = false;
        let mut i = 0;
        while i < self.pending.len() {
            let g = self.pending[i];
            if !(Some(g) == forced || ready(g, false)) {
                i += 1;
                continue;
            }
            if elapsed() >= self.budget {
                left_ready = true;
                break;
            }
            self.pending.remove(i);
            self.queued.remove(&g);
            if self.watched.is_some_and(|(w, _)| w == g) {
                self.watched = None;
            }
            set(g, true);
            frame.woke += 1;
        }
        self.budget = if left_ready {
            self.budget + BUDGET_GROWTH
        } else if self.pending.is_empty() {
            BUDGET
        } else {
            self.budget
        };
        frame
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_radius_is_a_fifth_more_than_the_distance_flat_and_sleep_is_7_m_past_it() {
        // 1.2 as a float, as the 360 keeps it: 120.00001.
        assert!((radius(None) - 120.0).abs() < 1e-3);
        assert!((radius(Some(250)) - 300.0).abs() < 1e-3);
        let her = [0.0, 0.0, 0.0];
        assert!(within([119.9, 0.0, 0.0], her, None, false));
        assert!(!within([120.01, 0.0, 0.0], her, None, false));
        // Flat: height doesn't count.
        assert!(within([0.0, 500.0, 119.0], her, None, false));
        assert!(within([70.0, 0.0, 70.0], her, Some(85), false));
        assert!(!within([70.0, 0.0, 70.0], her, Some(80), false));
        // Awake, it stays so till 127 m.
        assert!(within([126.9, 0.0, 0.0], her, None, true));
        assert!(!within([127.01, 0.0, 0.0], her, None, true));
    }

    /// A clock that costs `each` microseconds a wake.
    fn costing(each: f32, woke: &std::cell::Cell<u32>) -> impl FnMut() -> f32 + '_ {
        move || woke.get() as f32 * each
    }

    #[test]
    fn wakes_go_first_in_first_out_within_the_budget_which_grows_while_work_is_left() {
        let mut q = WakeQueue::default();
        for g in 1..=10 {
            q.push(g);
        }
        q.push(3);
        assert_eq!(q.len(), 10, "queued once");
        let woke = std::cell::Cell::new(0);
        let mut order = Vec::new();
        // 400 us a wake: 3 fit in 1000 (0, 400, 800).
        let f = q.run(
            |_, _| true,
            |g, _| {
                order.push(g);
                woke.set(woke.get() + 1);
            },
            costing(400.0, &woke),
        );
        assert_eq!(f.woke, 3);
        assert_eq!(order, [1, 2, 3]);
        assert_eq!(q.budget, 1300.0);
        woke.set(0);
        let f = q.run(
            |_, _| true,
            |g, _| {
                order.push(g);
                woke.set(woke.get() + 1);
            },
            costing(400.0, &woke),
        );
        assert_eq!(f.woke, 4, "0, 400, 800, 1200 under 1300");
        assert_eq!(q.budget, 1600.0);
        woke.set(0);
        q.run(
            |_, _| true,
            |g, _| {
                order.push(g);
                woke.set(woke.get() + 1);
            },
            costing(400.0, &woke),
        );
        assert_eq!(order, (1..=10).collect::<Vec<_>>());
        assert!(q.is_empty());
        assert_eq!(q.budget, BUDGET, "back to 1000 once done");
    }

    #[test]
    fn an_object_wakes_only_once_ready_and_others_go_past_it() {
        let mut q = WakeQueue::default();
        q.push(1);
        q.push(2);
        let mut order = Vec::new();
        q.run(|g, _| g != 1, |g, _| order.push(g), || 0.0);
        assert_eq!(order, [2]);
        assert!(q.contains(1));
        q.run(|_, _| true, |g, _| order.push(g), || 0.0);
        assert_eq!(order, [2, 1]);
    }

    #[test]
    fn one_never_ready_is_forced_after_8_frames_and_dropped_after_32() {
        let mut q = WakeQueue::default();
        q.push(7);
        let mut woke = Vec::new();
        for _ in 0..7 {
            q.run(|_, force| force, |g, _| woke.push(g), || 0.0);
        }
        assert!(woke.is_empty(), "not before the 8th frame");
        q.run(|_, force| force, |g, _| woke.push(g), || 0.0);
        assert_eq!(woke, [7], "forced on the 8th");
        // One that even force can't wake is dropped on the 32nd.
        q.push(9);
        let mut dropped = Vec::new();
        for _ in 0..31 {
            q.run(|_, _| false, |g, _| dropped.push(g), || 0.0);
        }
        assert!(dropped.is_empty());
        q.run(|_, _| false, |g, _| dropped.push(g), || 0.0);
        assert_eq!(dropped, [9]);
        assert!(q.is_empty());
    }

    #[test]
    fn a_hibernated_object_leaves_the_queue() {
        let mut q = WakeQueue::default();
        q.push(1);
        q.push(2);
        q.remove(1);
        let mut order = Vec::new();
        q.run(|_, _| true, |g, _| order.push(g), || 0.0);
        assert_eq!(order, [2]);
    }
}
