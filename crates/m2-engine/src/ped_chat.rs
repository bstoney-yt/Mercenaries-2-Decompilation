//! Two pedestrians who meet stop to chat (the pedestrian brain's
//! `StopAndChat`, part of `WalkTheSidewalks`).
//!
//! From the 360 code (`AIPed_StopAndChat` enter 0x82302D90, its step and
//! exit):
//! - Two walkers within [`REACH`] of each other, walking towards each
//!   other (their velocities' dot product at most 0), both free, stop.
//! - They stand [`GAP_LEAST`] + a random share of [`GAP_SPREAD`] apart,
//!   eased back to that by half the gap's error, held to
//!   ±[`EASE_MOST`], for the first [`EASE_SECONDS`].
//! - Every 2 to 3 s each picks a point to look at, 5 to 20 m away at
//!   1.6 m up.
//! - One remarks (`Idle` chatter) after 1 s, the other after 6 s, each
//!   once.
//! - The chat ends after [`CHAT_SECONDS`]. A walker can chat again once
//!   a random 0 to 20 s has passed, and not within 10 s of the last.
//!
//! Inferred: the ease is a speed (m/s) towards the gap; the look's
//! bearing is random all round.

use m2_math::glam::Vec3;

/// How near two walkers come to stop and chat, m.
pub const REACH: f32 = 2.0;
/// How long a chat runs, s.
pub const CHAT_SECONDS: f32 = 10.0;
/// The gap they keep: the least, and the random spread over it, m.
pub const GAP_LEAST: f32 = 0.75;
pub const GAP_SPREAD: f32 = 0.45;
/// How long the gap is eased to, s, and the most the ease takes, m/s.
pub const EASE_SECONDS: f32 = 5.0;
pub const EASE_MOST: f32 = 0.5;
/// How often each picks a new point to look at, s (least, spread).
pub const LOOK_EVERY: (f32, f32) = (2.0, 1.0);
/// How far that point is, m (least, spread), and how high.
pub const LOOK_REACH: (f32, f32) = (5.0, 15.0);
pub const LOOK_HEIGHT: f32 = 1.6;
/// When the first and the second of the two remarks, s.
pub const REMARK_AT: [f32; 2] = [1.0, 6.0];
/// After a chat: the random wait's spread, and the least wait, s.
pub const AGAIN_SPREAD: f32 = 20.0;
pub const AGAIN_LEAST: f32 = 10.0;

/// Whether walkers at `a` and `b` going at `va` and `vb` stop to chat.
pub fn meet(a: Vec3, va: Vec3, b: Vec3, vb: Vec3) -> bool {
    a.distance(b) <= REACH && va.dot(vb) <= 0.0
}

/// One side of a chat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chat {
    /// Who they chat with (an index the caller keeps).
    pub with: usize,
    /// The gap kept, m.
    pub gap: f32,
    /// How long it has run, s.
    pub time: f32,
    /// When they remark ([`REMARK_AT`]), and whether they have.
    pub remark_at: f32,
    pub remarked: bool,
    /// Where they look, and how long till they look elsewhere.
    pub look: Vec3,
    pub look_in: f32,
}

/// A step of a chat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChatStep {
    /// Their speed to keep the gap, m/s (flat).
    pub ease: Vec3,
    /// The way they face (to the other), and where they look.
    pub face: Vec3,
    pub look: Vec3,
    /// They remark now.
    pub remark: bool,
    /// The chat is over.
    pub over: bool,
}

impl Chat {
    /// A chat with `with`, as its `first` (remarks at 1 s) or second
    /// (at 6 s); `rand` gives numbers in 0..1.
    pub fn new(with: usize, first: bool, rand: &mut dyn FnMut() -> f32) -> Self {
        Self {
            with,
            gap: GAP_LEAST + rand() * GAP_SPREAD,
            time: 0.0,
            remark_at: REMARK_AT[usize::from(!first)],
            remarked: false,
            look: Vec3::ZERO,
            look_in: 0.0,
        }
    }

    /// A step of `dt` s, standing at `me`, the other at `other`.
    pub fn step(
        &mut self,
        me: Vec3,
        other: Vec3,
        rand: &mut dyn FnMut() -> f32,
        dt: f32,
    ) -> ChatStep {
        self.time += dt;
        let apart = (me - other).with_y(0.0);
        let d = apart.length();
        let away = apart.normalize_or(Vec3::X);
        let ease = if self.time <= EASE_SECONDS {
            away * ((self.gap - d) * 0.5).clamp(-EASE_MOST, EASE_MOST)
        } else {
            Vec3::ZERO
        };
        self.look_in -= dt;
        if self.look_in <= 0.0 {
            self.look_in = LOOK_EVERY.0 + rand() * LOOK_EVERY.1;
            let bearing = rand() * std::f32::consts::TAU;
            let reach = LOOK_REACH.0 + rand() * LOOK_REACH.1;
            self.look =
                me + Vec3::new(bearing.sin(), 0.0, bearing.cos()) * reach + Vec3::Y * LOOK_HEIGHT;
        }
        let remark = !self.remarked && self.time >= self.remark_at;
        self.remarked |= remark;
        ChatStep {
            ease,
            face: -away,
            look: self.look,
            remark,
            over: self.time >= CHAT_SECONDS,
        }
    }
}

/// How long after a chat before they can chat again, s: a random 0 to
/// 20 s, at least 10.
pub fn again_after(rand: f32) -> f32 {
    (rand * AGAIN_SPREAD).max(AGAIN_LEAST)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walkers_meet_within_two_metres_coming_towards_each_other() {
        let a = Vec3::ZERO;
        let b = Vec3::new(1.5, 0.0, 0.0);
        assert!(meet(a, Vec3::X, b, -Vec3::X));
        // Side by side, the same way: walk on.
        assert!(!meet(a, Vec3::X, b, Vec3::X));
        // Crossing at right angles: dot 0, they meet.
        assert!(meet(a, Vec3::X, b, Vec3::Z));
        assert!(!meet(a, Vec3::X, Vec3::new(2.5, 0.0, 0.0), -Vec3::X));
    }

    #[test]
    fn a_chat_keeps_its_gap_remarks_once_and_ends_at_ten_seconds() {
        let mut r = 0.5;
        let mut rand = move || {
            r = (r * 7.3_f32).fract();
            r
        };
        let mut c = Chat::new(1, false, &mut || 0.5);
        assert!((c.gap - (0.75 + 0.225)).abs() < 1e-6);
        let other = Vec3::ZERO;
        let mut me = Vec3::new(0.3, 0.0, 0.0);
        let dt = 0.1;
        let mut remarks = Vec::new();
        let mut steps = 0;
        loop {
            let s = c.step(me, other, &mut rand, dt);
            steps += 1;
            if s.remark {
                remarks.push(c.time);
            }
            assert!(s.ease.length() <= EASE_MOST + 1e-6);
            assert!((s.look.y - LOOK_HEIGHT).abs() < 1e-5);
            let reach = (s.look - me).with_y(0.0).length();
            assert!((5.0 - 1e-3..=20.0 + 1e-3).contains(&reach), "{reach}");
            me += s.ease * dt;
            if s.over {
                break;
            }
        }
        // Eased out most of the way to the gap in its 5 s (from 0.3 m,
        // the error falls by e^-2.5 at half a metre a second per metre).
        assert!((me.x - c.gap).abs() < 0.06, "{}", me.x);
        assert_eq!(remarks.len(), 1);
        assert!((remarks[0] - 6.0).abs() < 0.11, "{remarks:?}");
        assert!((99..=101).contains(&steps), "{steps}");
        assert_eq!(again_after(0.1), 10.0);
        assert_eq!(again_after(0.9), 18.0);
    }
}
