//! The chatter manager (`PgSysChatter`): which barks are heard, in what
//! order, and how long a line waits before it may play again.
//!
//! From the 360 code (`docs/fidelity/chatter-manager.md`):
//!
//! - A bark joins a player's list only when its speaker is within the
//!   bark's radius of that player, [`RADIUS`] by default
//!   (`ChatterList_AddInRange` 0x82253888); a list holds at most
//!   [`LIST_MAX`] (`ChatterList_Ctor` 0x82251B78).
//! - Each frame (`Chatter_Flush` 0x82253FC0) the list is played in
//!   priority order, forced (3) first, then 2, 1 and 0, stopping as soon
//!   as someone is talking; then it is emptied, so the losers are
//!   dropped.
//! - A line that played may not play again until its wait runs out; a
//!   wait of 0 or less is [`DEFAULT_WAIT`] (`Chatter_StartCooldown`
//!   0x82253808); at most [`WAITS_MAX`] lines wait at once
//!   (`Cooldowns_Ctor` 0x82255698).
//! - A bark that plays takes a talker slot for [`HOLD`] (0x820B7B44, set
//!   by `Chatter_TryPlay` 0x82253B70); while any slot is held, someone
//!   is talking. When the hold runs out (`Chatter_TickTalking`
//!   0x82253A58) the slot's stimulus, if it has one, goes to the
//!   speaker's mind (0x822F9260), and the slot is freed ([`Talkers`]).

use m2_math::glam::Vec3;

/// A bark's radius when it gives none, m.
pub const RADIUS: f32 = 50.0;
/// The most barks a player's list holds.
pub const LIST_MAX: usize = 500;
/// A line's wait when it gives none, s.
pub const DEFAULT_WAIT: f32 = 5.0;
/// The most lines waiting at once.
pub const WAITS_MAX: usize = 256;
/// A forced bark's priority.
pub const FORCED: u8 = 3;
/// How long a bark holds its talker slot, s.
pub const HOLD: f32 = 15.0;

/// The barks now held as talking, each with what its hold's end brings.
#[derive(Clone, Debug)]
pub struct Talkers<T> {
    held: Vec<(f32, T)>,
}

impl<T> Default for Talkers<T> {
    fn default() -> Self {
        Self { held: Vec::new() }
    }
}

impl<T> Talkers<T> {
    /// A bark played: held for [`HOLD`].
    pub fn start(&mut self, item: T) {
        self.held.push((HOLD, item));
    }

    /// Whether anyone is talking.
    pub fn talking(&self) -> bool {
        !self.held.is_empty()
    }

    /// `dt` s pass: the holds that ran out, freed.
    pub fn tick(&mut self, dt: f32) -> Vec<T> {
        let mut ended = Vec::new();
        let mut kept = Vec::new();
        for (left, item) in self.held.drain(..) {
            if left - dt > 0.0 {
                kept.push((left - dt, item));
            } else {
                ended.push(item);
            }
        }
        self.held = kept;
        ended
    }
}

/// A player's pending barks.
#[derive(Clone, Debug)]
pub struct Chatter<T> {
    list: Vec<(u8, T)>,
}

impl<T> Default for Chatter<T> {
    fn default() -> Self {
        Self { list: Vec::new() }
    }
}

impl<T> Chatter<T> {
    /// A bark `item` of `priority` said at `at`, heard by a player at
    /// `player` within `radius` (or [`RADIUS`]): whether it joined.
    pub fn add(
        &mut self,
        player: Vec3,
        at: Vec3,
        radius: Option<f32>,
        priority: u8,
        item: T,
    ) -> bool {
        let r = radius.unwrap_or(RADIUS);
        if self.list.len() >= LIST_MAX || player.distance_squared(at) > r * r {
            return false;
        }
        self.list.push((priority.min(FORCED), item));
        true
    }

    /// The frame's flush: the barks in the order they are tried (forced,
    /// then 2, 1, 0; in each, as they came), none if someone is talking.
    /// The caller plays them in turn until one plays. The list is empty
    /// afterwards.
    pub fn flush(&mut self, talking: bool) -> Vec<T> {
        let mut list = std::mem::take(&mut self.list);
        if talking {
            return Vec::new();
        }
        list.sort_by_key(|b| std::cmp::Reverse(b.0));
        list.into_iter().map(|b| b.1).collect()
    }
}

/// The lines waiting before they may play again.
#[derive(Clone, Debug, Default)]
pub struct Waits {
    waiting: Vec<(u32, f32)>,
}

impl Waits {
    /// Line `line` played: it waits `wait` s (0 or less: [`DEFAULT_WAIT`]).
    /// Ignored once [`WAITS_MAX`] are waiting (inferred).
    pub fn start(&mut self, line: u32, wait: f32) {
        let wait = if wait <= 0.0 { DEFAULT_WAIT } else { wait };
        if let Some(w) = self.waiting.iter_mut().find(|w| w.0 == line) {
            w.1 = wait;
        } else if self.waiting.len() < WAITS_MAX {
            self.waiting.push((line, wait));
        }
    }

    /// Whether `line` is still waiting.
    pub fn waiting(&self, line: u32) -> bool {
        self.waiting.iter().any(|w| w.0 == line)
    }

    /// `dt` s pass.
    pub fn tick(&mut self, dt: f32) {
        self.waiting.retain_mut(|w| {
            w.1 -= dt;
            w.1 > 0.0
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_near_barks_are_heard_forced_first_and_losers_dropped() {
        let mut c = Chatter::default();
        let me = Vec3::ZERO;
        assert!(c.add(me, Vec3::new(10.0, 0.0, 0.0), None, 0, "low"));
        assert!(!c.add(me, Vec3::new(60.0, 0.0, 0.0), None, 2, "far"));
        assert!(c.add(me, Vec3::new(60.0, 0.0, 0.0), Some(80.0), 1, "wide"));
        assert!(c.add(me, Vec3::new(5.0, 0.0, 0.0), None, 2, "high"));
        assert!(c.add(me, Vec3::new(5.0, 0.0, 0.0), None, FORCED, "forced"));
        assert_eq!(c.flush(false), ["forced", "high", "wide", "low"]);
        assert!(c.flush(false).is_empty());
        // Someone talking: the frame's barks are dropped, not kept.
        c.add(me, me, None, 2, "lost");
        assert!(c.flush(true).is_empty());
        assert!(c.flush(false).is_empty());
    }

    #[test]
    fn a_talker_holds_15_s_then_hands_back_its_stimulus() {
        let mut t = Talkers::default();
        t.start("callout");
        assert!(t.talking());
        assert!(t.tick(14.9).is_empty());
        assert_eq!(t.tick(0.2), ["callout"]);
        assert!(!t.talking());
    }

    #[test]
    fn a_line_waits_its_time_or_5_s_before_playing_again() {
        let mut w = Waits::default();
        w.start(7, 0.0);
        w.start(8, 2.0);
        w.tick(1.9);
        assert!(w.waiting(7) && w.waiting(8));
        w.tick(0.2);
        assert!(w.waiting(7) && !w.waiting(8));
        w.tick(3.0);
        assert!(!w.waiting(7));
        for l in 0..300 {
            w.start(l, 1.0);
        }
        assert!(!w.waiting(299));
    }
}
