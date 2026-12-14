//! The on-foot aim assist: a sticky pull on the camera's yaw toward the
//! person in the crosshair, as the 360's on-foot camera runs it. It turns
//! the camera only; the rounds are never bent.
//!
//! # Provenance
//!
//! From the 360 code (round 84's research, `docs/fidelity/
//! player-weapons-aim-assist.md`, read again for this port):
//!
//! - **The set** ([`pick`], `CameraOnFoot_PickFeel` 0x824C3E98): the held
//!   gun's `HumanCameraModifier` `AimAssist` 3 picks set 1 when its
//!   `HorizontalAimAssistClose` is 1 or more and its
//!   `HorizontalAimAssistFar` under 0.1 (0x820BB468), set 2 when both are
//!   under 0.1, else set 0; any other value is the set itself.
//! - **The sets** ([`SETS`], `CameraOnFoot_Defaults` 0x824C6150): close
//!   and far range strengths and the stick strengths moving, still, full
//!   over and flagged. The camera springs its working copy toward the
//!   picked set keeping 0.5 a sixtieth (`CameraOnFoot_BlendFeel`
//!   0x824C4038 through 0x824BB050, [`crate::pad_camera::approach`]).
//! - **The aimed time** (+0x980, 0x824C5520): set to 0 the frame she aims
//!   in, otherwise counting up.
//! - **The stick strength** ([`AimAssist::strength`], 0x824C5098): with
//!   a target, full over when the look stick's length is over 0.98
//!   (0x82DE8B2C), still under 0.05 (0x820B8170), moving between; in the
//!   first 3 s aimed in (0x820C7A20) 0.7 moving (0x82DE8C3C) and 1 still
//!   instead. No target: 0. The strength springs toward it keeping 0.9
//!   a sixtieth while falling (0x820D3254), and with what 0x8380EE8C
//!   holds while rising (0 as read: at once).
//! - **The pull** ([`StickyYaw`], `AimAssist_StickyYaw` 0x824BAB40):
//!   - Seen (the target's object found, 0x823F8370): the time lost is 0;
//!     the time on target counts up to 0.25 s (0x820DABDC) while it is
//!     the same target as last frame, else starts at 0; its place is
//!     kept. Not seen: the time lost counts up to 0.5 s (0x820D9EDC) and
//!     the time on target down to 0.
//!   - The fade in is the time on target x 4 and the fade out 1 less the
//!     time lost x 2, each held to 0..1. With nothing left of their
//!     product, the kept offset is let go.
//!   - Otherwise the error is the target's bearing from the eye less the
//!     camera's yaw and the player's own turn this frame. With no kept
//!     offset, the error is kept. When the error has grown past the kept
//!     offset (by its square), the offset is first set to 0 if the error
//!     crossed to the other side; the turn that would hold the offset is
//!     taken, and the correction is that less her own turn, times the
//!     range strength (close to far as the target is 5 m (0x820BAF84) to
//!     25 m off, `(d - 5) x 0.05`), the stick strength and both fades,
//!     held to 0..1. The error left after it is kept as the offset.
//!   - It is the yaw only; the correction is added to her turn
//!     (0x824C5098's return).
//!
//! - **The flagged case** (0x824C5098, its stack byte from the camera's
//!   +0x98C, 0x824C54CC): with the look stick not full over, the flagged
//!   strength (0.8) is taken instead of the still or moving one. +0x98C is
//!   a one-frame flag (cleared at the end of 0x824C5520) that message
//!   0x7DC67A95 sets (0x824C5E18). The on-foot input (0x824333E0) sends it
//!   every frame its pad's action 20 is held (bit 0x00100000 of the held
//!   mask +0x20). `PadInput_Update` 0x8225D188 sets bit n while byte n of
//!   the pad's 25 is over 0x80, and 0x8285A0E8 fills byte 20 from XInput's
//!   right trigger (`(t - 30) x 255 / 225` from 31 up): the fire trigger,
//!   held past half its travel. Here: fire held.
//!
//! The camera's +0x984 (message 0x48CE9E56, sent by the on-foot input
//! with the left stick's across, axes 9 and 10) is passed to 0x824C5098
//! in f5 and overwritten there before any use (`fmr f5,f1` at
//! 0x824C50BC): it has no effect, so nothing is ported for it.

use m2_math::glam::Vec3;

use crate::pad_camera::approach;

/// One of the camera's built-in aim-assist sets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Feel {
    /// Range strength at 5 m or nearer, and from 25 m.
    pub close: f32,
    pub far: f32,
    /// Stick strength with the stick moving, still, full over and in the
    /// flagged case.
    pub moving: f32,
    pub still: f32,
    pub full: f32,
    pub flagged: f32,
}

/// The three sets (0x824C6150).
pub const SETS: [Feel; 3] = [
    Feel {
        close: 1.0,
        far: 1.0,
        moving: 0.7,
        still: 0.7,
        full: 0.2,
        flagged: 0.8,
    },
    Feel {
        close: 1.0,
        far: 0.25,
        moving: 0.7,
        still: 0.7,
        full: 0.2,
        flagged: 0.8,
    },
    Feel {
        close: 1.0,
        far: 1.0,
        moving: 0.0,
        still: 0.0,
        full: 0.0,
        flagged: 0.8,
    },
];

/// The set a gun's `HumanCameraModifier` picks from its `AimAssist` and
/// its horizontal close and far values (0x824C3E98).
pub fn pick(assist: u32, close: f32, far: f32) -> usize {
    match assist {
        0..=2 => assist as usize,
        _ if close >= 1.0 && far < 0.1 => 1,
        _ if close < 0.1 && far < 0.1 => 2,
        _ => 0,
    }
}

/// The ranges of the pull's strength, metres: close at or under, far
/// from (5 + 1 / 0.05).
pub const CLOSE: f32 = 5.0;
pub const FAR: f32 = 25.0;

/// The pull's own state (+0x774 of the camera).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StickyYaw {
    /// The target last frame.
    pub target: Option<u32>,
    /// Seconds since the target was lost (to 0.5) and on it (to 0.25).
    pub lost: f32,
    pub on: f32,
    /// The yaw offset kept, radians (`None`: let go).
    pub kept: Option<f32>,
    /// Where the target was last seen.
    pub at: Vec3,
}

fn wrap(a: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    (a + PI).rem_euclid(TAU) - PI
}

impl StickyYaw {
    /// One frame of `dt` s: the camera's yaw correction, radians, given
    /// the target (its id and place, `None` unseen), the eye, the
    /// camera's yaw (bearings as `x.atan2(z)`), her own turn this frame,
    /// the stick strength and the range strengths close and far.
    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        target: Option<(u32, Vec3)>,
        eye: Vec3,
        yaw: f32,
        turn: f32,
        strength: f32,
        (close, far): (f32, f32),
        dt: f32,
    ) -> f32 {
        match target {
            None => {
                self.lost = (self.lost + dt).min(0.5);
                self.on = (self.on - dt).max(0.0);
            }
            Some((id, at)) => {
                self.lost = 0.0;
                self.on = if self.target == Some(id) {
                    (self.on + dt).min(0.25)
                } else {
                    0.0
                };
                self.at = at;
            }
        }
        let id = target.map(|t| t.0);
        let fade_out = 1.0 - (self.lost * 2.0).clamp(0.0, 1.0);
        let fade_in = (self.on * 4.0).clamp(0.0, 1.0);
        if fade_in * fade_out <= 0.0 {
            self.target = id;
            self.kept = None;
            return 0.0;
        }
        let to = self.at - eye;
        let bearing = to.x.atan2(to.z);
        let off = bearing - yaw;
        let mut error = wrap(off - turn);
        let mut out = 0.0;
        if let Some(mut kept) = self.kept {
            if kept * kept < error * error {
                if kept * error < 0.0 {
                    kept = 0.0;
                }
                let side = if error < 0.0 { -1.0 } else { 1.0 };
                let hold = wrap(bearing - kept.abs() * side - yaw);
                let mut t = (to.length() - CLOSE) * 0.05;
                if 1.0 - t < 0.0 {
                    t = 1.0;
                }
                let range = ((1.0 - t) * close + t * far).clamp(0.0, 1.0);
                let k = (range * strength * fade_in * fade_out).clamp(0.0, 1.0);
                out = k * (hold - turn);
            }
            error = wrap(off - out - turn);
        }
        self.kept = Some(error);
        self.target = id;
        out
    }
}

/// The on-foot camera's aim assist: its working set, the stick strength,
/// the aimed time and the pull.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AimAssist {
    /// The working set, sprung toward the held gun's.
    pub feel: Feel,
    /// The stick strength as sprung (+0x770).
    pub strength: f32,
    /// Seconds aimed in (+0x980), and whether she was aimed last frame.
    pub aimed: f32,
    was_aiming: bool,
    pub pull: StickyYaw,
}

impl Default for AimAssist {
    fn default() -> Self {
        Self {
            feel: SETS[0],
            strength: 0.0,
            aimed: 0.0,
            was_aiming: false,
            pull: StickyYaw::default(),
        }
    }
}

impl AimAssist {
    /// The stick strength's target for a look stick of length `stick`,
    /// with fire held or not (the camera's flag +0x98C) (0x824C5098).
    pub fn strength(&self, target: bool, stick: f32, aiming: bool, fire: bool) -> f32 {
        if !target {
            return 0.0;
        }
        let f = &self.feel;
        let mut s = if stick > 0.98 {
            f.full
        } else if fire {
            f.flagged
        } else if stick >= 0.05 {
            f.moving
        } else {
            f.still
        };
        if aiming && self.aimed < 3.0 {
            s = if stick >= 0.05 { 0.7 } else { 1.0 };
        }
        s
    }

    /// One frame of `dt` s with the held gun's `set`: the camera's yaw
    /// correction, radians, to add to her `turn` (see [`StickyYaw::step`]
    /// for the rest). `fire`: fire held this frame (the flag +0x98C).
    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        set: usize,
        target: Option<(u32, Vec3)>,
        eye: Vec3,
        yaw: f32,
        turn: f32,
        stick: f32,
        aiming: bool,
        fire: bool,
        dt: f32,
    ) -> f32 {
        if aiming && !self.was_aiming {
            self.aimed = 0.0;
        } else {
            self.aimed += dt;
        }
        self.was_aiming = aiming;
        let want = SETS[set.min(2)];
        let f = &mut self.feel;
        for (v, w) in [
            (&mut f.close, want.close),
            (&mut f.far, want.far),
            (&mut f.moving, want.moving),
            (&mut f.still, want.still),
            (&mut f.full, want.full),
            (&mut f.flagged, want.flagged),
        ] {
            *v = approach(*v, w, 0.5, dt);
        }
        let s = self.strength(target.is_some(), stick, aiming, fire);
        let keep = if s < self.strength { 0.9 } else { 0.0 };
        self.strength = approach(self.strength, s, keep, dt);
        let range = (self.feel.close, self.feel.far);
        self.pull
            .step(target, eye, yaw, turn, self.strength, range, dt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    /// A soldier crossing at `d` m, `v` m/s sideways, for `seconds`, the
    /// camera turned only by the pull: the share of his last frame's
    /// drift the camera followed.
    fn follow(set: usize, d: f32, stick: f32, seconds: f32) -> f32 {
        let mut a = AimAssist {
            feel: SETS[set],
            aimed: 10.0,
            ..AimAssist::default()
        };
        let (eye, v) = (Vec3::ZERO, 1.0);
        let mut yaw = 0.0;
        let mut x = 0.0;
        let mut last = (0.0, 0.0);
        for _ in 0..(seconds / DT).round() as usize {
            let before = yaw;
            let drift = (x + v * DT).atan2(d) - f32::atan2(x, d);
            x += v * DT;
            yaw += a.step(
                set,
                Some((7, Vec3::new(x, 0.0, d))),
                eye,
                yaw,
                0.0,
                stick,
                false,
                false,
                DT,
            );
            last = (yaw - before, drift);
        }
        last.0 / last.1
    }

    #[test]
    fn the_gun_picks_its_set() {
        // The rifles' 0.5 close, 1.5 far; the machine pistols' 2 and 0.
        assert_eq!(pick(3, 0.5, 1.5), 0);
        assert_eq!(pick(3, 2.0, 0.0), 1);
        assert_eq!(pick(3, 0.0, 0.05), 2);
        assert_eq!(pick(1, 0.5, 1.5), 1);
    }

    #[test]
    fn a_crossing_soldier_is_followed_by_the_sets_share() {
        // A rifle, the stick still, 10 m: 0.7 of his drift once on him
        // 0.25 s.
        let r = follow(0, 10.0, 0.0, 1.0);
        assert!((r - 0.7).abs() < 0.01, "{r}");
        // The stick full over: 0.2.
        let r = follow(0, 10.0, 1.0, 1.0);
        assert!((r - 0.2).abs() < 0.01, "{r}");
        // A machine pistol at 25 m: 0.25 x 0.7.
        let r = follow(1, 25.0, 0.0, 1.0);
        assert!((r - 0.175).abs() < 0.01, "{r}");
        // At 5 m, its close strength: 0.7 again.
        let r = follow(1, 5.0, 0.0, 1.0);
        assert!((r - 0.7).abs() < 0.01, "{r}");
        // Set 2 gives no pull.
        assert_eq!(follow(2, 10.0, 0.0, 1.0), 0.0);
    }

    #[test]
    fn the_pull_fades_in_over_a_quarter_second() {
        // The first frame on him: nothing kept, nothing pulled. Then the
        // share grows by 4 a second to its full 0.7 at 0.25 s.
        let early = follow(0, 10.0, 0.0, 3.0 * DT);
        assert!(early > 0.0 && early < 0.7 * 0.2, "{early}");
        let mid = follow(0, 10.0, 0.0, 9.0 * DT);
        assert!(mid > 0.25 && mid < 0.5, "{mid}");
    }

    #[test]
    fn lost_it_fades_out_over_half_a_second_then_lets_go() {
        let mut p = StickyYaw::default();
        let at = Vec3::new(0.0, 0.0, 10.0);
        for _ in 0..30 {
            p.step(Some((3, at)), Vec3::ZERO, 0.0, 0.0, 0.7, (1.0, 1.0), DT);
        }
        assert!(p.kept.is_some());
        // Unseen: the camera turns off him and is pulled back, less each
        // frame, toward where he was.
        let mut pulls = Vec::new();
        for _ in 0..40 {
            pulls.push(p.step(None, Vec3::ZERO, 0.0, -0.01, 0.7, (1.0, 1.0), DT));
        }
        assert!(pulls[0] > 0.0);
        assert!(pulls[10] < pulls[0]);
        // Gone after 0.25 s of fading in down (on 0.25 s to 0); let go.
        assert_eq!(*pulls.last().unwrap(), 0.0);
        assert_eq!(p.kept, None);
    }

    #[test]
    fn turning_toward_him_is_not_held_back() {
        // Her own turn closing the offset is not pulled against: the
        // error shrinks, so the kept offset follows it.
        let mut p = StickyYaw::default();
        let at = Vec3::new(2.0, 0.0, 10.0);
        for _ in 0..30 {
            p.step(Some((3, at)), Vec3::ZERO, 0.0, 0.0, 0.7, (1.0, 1.0), DT);
        }
        let out = p.step(Some((3, at)), Vec3::ZERO, 0.0, 0.05, 0.7, (1.0, 1.0), DT);
        assert_eq!(out, 0.0);
        assert!((p.kept.unwrap() - (0.2f32.atan() - 0.05)).abs() < 1e-5);
    }

    #[test]
    fn the_stick_strength_follows_the_stick() {
        let a = AimAssist {
            aimed: 10.0,
            ..AimAssist::default()
        };
        assert_eq!(a.strength(true, 0.0, false, false), 0.7);
        assert_eq!(a.strength(true, 0.5, false, false), 0.7);
        assert_eq!(a.strength(true, 0.99, false, false), 0.2);
        assert_eq!(a.strength(false, 0.0, false, false), 0.0);
        // Fire held (the flag +0x98C, the right trigger): 0.8 unless the
        // stick is full over.
        assert_eq!(a.strength(true, 0.0, false, true), 0.8);
        assert_eq!(a.strength(true, 0.5, false, true), 0.8);
        assert_eq!(a.strength(true, 0.99, false, true), 0.2);
        // In the first 3 s aimed in: 1 still, 0.7 moving, even full over.
        let fresh = AimAssist {
            aimed: 1.0,
            ..AimAssist::default()
        };
        assert_eq!(fresh.strength(true, 0.0, true, false), 1.0);
        assert_eq!(fresh.strength(true, 0.99, true, false), 0.7);
        // The first 3 s aimed in win over fire held too.
        assert_eq!(fresh.strength(true, 0.0, true, true), 1.0);
        // Falling, it eases (keeping 0.9 a sixtieth); rising, at once.
        let mut b = AimAssist {
            aimed: 10.0,
            ..AimAssist::default()
        };
        let at = Some((1, Vec3::Z * 10.0));
        b.step(0, at, Vec3::ZERO, 0.0, 0.0, 0.0, false, false, DT);
        assert!((b.strength - 0.7).abs() < 1e-6);
        b.step(0, at, Vec3::ZERO, 0.0, 0.0, 1.0, false, false, DT);
        assert!(
            (b.strength - (0.7 - 0.5 * 0.1)).abs() < 1e-5,
            "{}",
            b.strength
        );
    }
}
