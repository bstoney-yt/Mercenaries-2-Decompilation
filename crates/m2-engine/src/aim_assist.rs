//! The on-foot camera's aim assist, as the 360 does it: a sticky pull of
//! the camera's yaw toward the person she is aiming at. No round is bent.
//!
//! # Provenance
//!
//! From the 360 code:
//!
//! - **The sets** ([`SETS`], `CameraOnFoot_Defaults` 0x824C6150): close
//!   and far strengths and the stick strengths. The held gun picks one
//!   ([`crate::weapons::AimAssist::set`]).
//! - **The stick strength** ([`Strength`], `CameraOnFoot_AimAssistStrength`
//!   0x824C5098): with a target, the set's "still" value with the look
//!   stick (its curved values' length, 0x824C5200) under 0.05, "full"
//!   over 0.98, else "moving"; in the first 3 s of aiming in, 1 with it
//!   still and 0.7 moving instead. Without a target, 0. It eases there
//!   at once going up and keeping 0.9 a sixtieth going down (0x824BB050).
//! - **The pull** ([`StickyYaw`], `AimAssist_StickyYaw` 0x824BAB40): time
//!   on the target counts up to 0.25 s (the fade-in, times 4), time since
//!   it was lost up to 0.5 s (the fade-out, 1 less twice it); a new
//!   target starts over. On the first step with both fades it keeps the
//!   target's yaw offset from the camera. When the offset after this
//!   step's stick turn grows past the kept one (the same side; crossing
//!   over keeps 0), the camera turns by the excess times the range
//!   strength (`lerp(close, far, (d - 5) x 0.05)`, held to 0..1), the
//!   stick strength and both fades, held to 1. The kept offset follows
//!   the offset left. Yaw only.
//! - **The target** (0x824C42E0): a person other than her whose point
//!   0.875 m over his origin lies within acos 0.95 (18.2 degrees) of the
//!   camera's forward and in clear sight; of those, the one the screen
//!   test scores best.
//!
//! **Inferred**: the screen test (0x824C4150, margins from the crosshair
//! by the person's size on screen) taken as the least angle from the
//! camera's forward; living people only; sight against the world. **Open**
//! (not ported): the "flagged" stick strength (0.8) and the target the
//! camera keeps from a lock (0x83657FA8).

use m2_math::glam::Vec3;

/// A set's six assist values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AssistSet {
    /// Range strength at 5 m or nearer and from 25 m.
    pub close: f32,
    pub far: f32,
    /// Stick strengths: moving, still, full over.
    pub moving: f32,
    pub still: f32,
    pub full: f32,
}

/// The camera's three assist sets (0x824C6150).
pub const SETS: [AssistSet; 3] = [
    AssistSet {
        close: 1.0,
        far: 1.0,
        moving: 0.7,
        still: 0.7,
        full: 0.2,
    },
    AssistSet {
        close: 1.0,
        far: 0.25,
        moving: 0.7,
        still: 0.7,
        full: 0.2,
    },
    AssistSet {
        close: 1.0,
        far: 1.0,
        moving: 0.0,
        still: 0.0,
        full: 0.0,
    },
];

/// The cosine of the widest angle from the camera's forward a target may
/// be at (0x82DE8C28).
pub const TARGET_COS: f32 = 0.95;

/// How far over a person's origin the point aimed at lies (0x82DE8C24).
pub const TARGET_RISE: f32 = 0.875;

/// The stick strength, eased.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Strength {
    pub value: f32,
}

impl Strength {
    /// A step of `dt` s: `stick` the look stick's curved values
    /// ([`crate::pad_camera::curves`]' first), a target or not, aiming in
    /// for `aimed` s (`None`: not aiming).
    pub fn step(
        &mut self,
        set: &AssistSet,
        stick: [f32; 2],
        target: bool,
        aimed: Option<f32>,
        dt: f32,
    ) -> f32 {
        let over = stick[0].hypot(stick[1]);
        let mut want = 0.0;
        if target {
            want = if over > 0.98 {
                set.full
            } else if over >= 0.05 {
                set.moving
            } else {
                set.still
            };
            if aimed.is_some_and(|t| t < 3.0) {
                want = if over >= 0.05 { 0.7 } else { 1.0 };
            }
        }
        let keep = if want < self.value { 0.9 } else { 0.0 };
        self.value = crate::pad_camera::approach(self.value, want, keep, dt);
        self.value
    }
}

/// The yaw pull's state.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StickyYaw {
    target: Option<u32>,
    lost: f32,
    on: f32,
    kept: Option<f32>,
    at: Vec3,
}

/// The signed angle (radians) from yaw `a` to yaw `b`, within +-pi.
fn wrap(a: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    (a + PI).rem_euclid(TAU) - PI
}

impl StickyYaw {
    /// A step of `dt` s: `seen` the target and his point if in view, the
    /// camera at `eye` with yaw `yaw` (forward `(sin yaw, cos yaw)`
    /// across the ground), the stick turning it `turn` radians to the
    /// right this step, the stick strength `strength`, the set's range
    /// strengths. The extra turn to the right, radians.
    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        seen: Option<(u32, Vec3)>,
        eye: Vec3,
        yaw: f32,
        turn: f32,
        strength: f32,
        set: &AssistSet,
        dt: f32,
    ) -> f32 {
        match seen {
            Some((id, at)) => {
                self.lost = 0.0;
                self.on = if self.target == Some(id) {
                    (self.on + dt).min(0.25)
                } else {
                    0.0
                };
                self.at = at;
            }
            None => {
                self.lost = (self.lost + dt).min(0.5);
                self.on = (self.on - dt).max(0.0);
            }
        }
        let fade_out = 1.0 - (self.lost * 2.0).clamp(0.0, 1.0);
        let fade_in = (self.on * 4.0).clamp(0.0, 1.0);
        if fade_in * fade_out <= 0.0 {
            self.target = seen.map(|s| s.0);
            self.kept = None;
            return 0.0;
        }
        let to = self.at - eye;
        // The target's angle to the right of the camera's forward.
        let rel = wrap(yaw - to.x.atan2(to.z));
        let err = wrap(rel - turn);
        let mut out = 0.0;
        let kept = match self.kept {
            None => err,
            Some(mut k) => {
                if k * k < err * err {
                    if k * err < 0.0 {
                        k = 0.0;
                    }
                    let side = if err < 0.0 { -1.0 } else { 1.0 };
                    let want = wrap(rel - k.abs() * side);
                    let t = ((to.length() - 5.0) * 0.05).min(1.0);
                    let range = ((1.0 - t) * set.close + t * set.far).clamp(0.0, 1.0);
                    let k = (range * strength * fade_in * fade_out).clamp(0.0, 1.0);
                    out = k * (want - turn);
                }
                wrap(rel - out - turn)
            }
        };
        self.kept = Some(kept);
        if let Some((id, _)) = seen {
            self.target = Some(id);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With the rifle's set and the stick still, a soldier crossing at
    /// 10 m is followed at 0.7 of his drift once on him 0.25 s; full
    /// stick over cuts it to 0.2; a machine pistol at 25 m follows at
    /// 0.25 x 0.7 (round 84's check).
    #[test]
    fn the_camera_follows_a_share_of_the_targets_drift() {
        let follow = |set: &AssistSet, d: f32, strength: f32| {
            let mut s = StickyYaw::default();
            // He crosses to her right (-x, the camera's forward +z).
            let (dt, speed) = (1.0 / 60.0, -1.0);
            let mut yaw = 0.0f32;
            let mut x = 0.0;
            let mut turned = 0.0;
            for k in 0..120 {
                x += speed * dt;
                let at = Vec3::new(x, 0.0, d);
                let out = s.step(Some((7, at)), Vec3::ZERO, yaw, 0.0, strength, set, dt);
                // A turn to the right lowers the yaw.
                yaw -= out;
                if k >= 60 {
                    turned += out;
                }
            }
            // His drift in that second, as an angle.
            turned / (-speed / d)
        };
        let r = follow(&SETS[0], 10.0, 0.7);
        assert!((r - 0.7).abs() < 0.05, "{r}");
        let r = follow(&SETS[0], 10.0, 0.2);
        assert!((r - 0.2).abs() < 0.05, "{r}");
        let r = follow(&SETS[1], 25.0, 0.7);
        assert!((r - 0.25 * 0.7).abs() < 0.05, "{r}");
        // Set 2: nothing.
        assert_eq!(follow(&SETS[2], 10.0, 0.0), 0.0);
    }

    /// The fades: nothing in the first step on a target, full after
    /// 0.25 s; lost, it fades out over 0.5 s.
    #[test]
    fn the_pull_fades_in_and_out() {
        let mut s = StickyYaw::default();
        let set = &SETS[0];
        let dt = 0.05;
        let at = Vec3::new(0.0, 0.0, 10.0);
        assert_eq!(
            s.step(Some((1, at)), Vec3::ZERO, 0.0, 0.0, 1.0, set, dt),
            0.0
        );
        for _ in 0..5 {
            s.step(Some((1, at)), Vec3::ZERO, 0.0, 0.0, 1.0, set, dt);
        }
        assert_eq!(s.on, 0.25);
        for _ in 0..10 {
            s.step(None, Vec3::ZERO, 0.0, 0.0, 1.0, set, dt);
        }
        assert_eq!(s.kept, None);
    }

    /// The stick strength: still, moving, full over; aiming in early, 1
    /// and 0.7; no target, 0, eased down.
    #[test]
    fn the_stick_picks_the_strength() {
        let set = &SETS[0];
        let mut s = Strength::default();
        assert_eq!(s.step(set, [0.0, 0.0], true, None, 0.1), 0.7);
        // Full over: down to 0.2 keeping 0.9 a sixtieth.
        let full = s.step(set, [1.0, 0.0], true, None, 1.0 / 60.0);
        assert!((full - 0.65).abs() < 1e-4, "{full}");
        let mut s = Strength::default();
        assert_eq!(s.step(set, [0.0, 0.0], true, Some(1.0), 0.1), 1.0);
        let down = s.step(set, [0.0, 0.0], false, None, 1.0 / 60.0);
        assert!((down - 0.9).abs() < 1e-4, "{down}");
    }
}
