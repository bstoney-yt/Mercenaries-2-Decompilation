//! The grapple's aim sub-graph: the 360's animation driver plays it for
//! animation handle 0xD6FE195E, which the stance and action table gives
//! the `Grapple` action (and action 0x332B0F74) of the grappling stances.
//! Three clips are held at one point along their length and mixed by a
//! second number, both from the direction of the grapple's line, with a
//! fourth clip laid over them as a difference.
//!
//! # Provenance
//!
//! From the 360 code (traced 2026-12-10):
//!
//! - `AnimGroundWater_Create` 0x827FFA70 (kind 0x10) picks a clip set by
//!   the character's controller (component 0x836571D4) state at +0x170
//!   (read by 0x82171AC0): state 0 plays set A as mode 1, states 4 and 5
//!   play set A as mode 2, any other state plays set B as mode 3
//!   ([`ClipSet`]). It builds a four-track blend: three tracks of weights
//!   0, 0.75 and 0 for the three clips, and a fourth, additive (mode 1,
//!   0x827FA550), of weight 1 for a difference node (`AnimPair`
//!   0x8280FD50) of two samplers of the fourth clip.
//! - Its step (`AnimNodeA_Update` 0x82800308, vtable 0x8206ECF0) runs while
//!   the person's grapple record (`HumanPhys_GrappleOf`) is on. It takes
//!   the direction `d` from the position of the record's transform at
//!   +0x34 to that of its transform at +0x54, normalised, and two angles
//!   against the +0x34 transform's axes: `side`, acos(d . x) - 90 degrees,
//!   and `fore`, acos(d . z) - 90 degrees, at least -30 degrees
//!   ([`line_angles`]). Their fractions are (fore + 90) / 120 and (side +
//!   45) / 90, each clamped to 0..1; in modes 1 and 2 the first is turned
//!   over (1 - it) and the two swap ([`targets`]). The statics (90, -30
//!   and 45 degrees, the degree) are set by the initializers at 0x82A29DC8
//!   to 0x82A29E20.
//! - The first frame takes the two at once; after that each moves toward
//!   its target by min(12 dt, 1) of the way (0x82003CF0 = 12) ([`Smooth`]).
//! - The three clips are held at the first number's fraction of their
//!   length; the second, `p`, weights them ([`weights`]): from 0 to 0.5
//!   the third fades into the second, from 0.5 to 1 the second into the
//!   first. The additive track's weight is set to 0.75 (0x8206EBA0) each
//!   step, and its first sampler plays on by the step's time.
//!
//! - The two transforms are two of her own physics bodies: `Grapple_
//!   Snapshot` 0x82174208 copies them from the grapple record's links at
//!   +0x8C and at +0x84 (or +0x88), which `Grapple_Release` matches
//!   against her body list, and the rope constraint is made on the +0x84
//!   (or +0x8C) body (`Grapple_Attach` 0x82174408).
//! - The controller state is the physics proxy's ground state
//!   (`Function_8217C4A8`): 0 on the ground, 2 or 3 in the air (rising or
//!   falling), 4 and 5 two more proxy states; letting go turns 2 into 3
//!   (`Grapple_Release`). On the line she is in the air, so set B plays.
//!
//! **Inferred:** which bones the two bodies are (`Grapple_Start` picks
//! them in vector code that does not decompile); the port measures from
//! her chest to the hook, the way the rope pulls her held body.
//! **Open:** whether the difference clip loops; what states 1, 4 and 5
//! are; what the names `Ground` and `Water` beside the code refer to.

use m2_math::glam::{Quat, Vec3};

/// The grapple sub-graph's animation handle.
pub const HANDLE: u32 = 0xd6fe_195e;

/// A clip set: the three blended clips' handles, in track order (+0x48,
/// +0x4C, +0x50), and the difference clip's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClipSet {
    pub blended: [u32; 3],
    pub difference: u32,
    /// The mode the step works in (1, 2 or 3).
    pub mode: u8,
}

/// Set A (physics states 0, 4 and 5, [`clip_set`]).
const SET_A: ([u32; 3], u32) = ([0xcf41_12f7, 0x6521_3f9b, 0xbf5e_c7c3], 0x7f92_258e);
/// Set B.
const SET_B: ([u32; 3], u32) = ([0x0c29_aa2e, 0x786c_14d6, 0xd1b0_8a0f], 0x5ca0_1ab4);

/// The clip set for a character whose controller's state (+0x170) is
/// `state` (0x827FFA70).
pub fn clip_set(state: i32) -> ClipSet {
    let (set, mode) = match state {
        0 => (SET_A, 1),
        4 | 5 => (SET_A, 2),
        _ => (SET_B, 3),
    };
    ClipSet {
        blended: set.0,
        difference: set.1,
        mode,
    }
}

/// The difference track's weight (0x8206EBA0).
pub const DIFFERENCE_WEIGHT: f32 = 0.75;
/// How fast the two numbers follow their targets, per second
/// (0x82003CF0).
pub const FOLLOW: f32 = 12.0;

const DEG: f32 = std::f32::consts::PI / 180.0;

/// The line's two angles, radians, from `from` (the +0x34 transform: its
/// position and turn) toward `to`: (side, fore). `side` is 0 with the
/// line square to `from`'s x axis and -90 degrees along it; `fore` the
/// same against its z axis, held at -30 degrees or more.
pub fn line_angles(from: (Vec3, Quat), to: Vec3) -> (f32, f32) {
    let d = (to - from.0).normalize_or_zero();
    let angle = |axis: Vec3| d.dot(axis).clamp(-1.0, 1.0).acos() - 90.0 * DEG;
    let side = angle(from.1 * Vec3::X);
    let fore = angle(from.1 * Vec3::Z).max(-30.0 * DEG);
    (side, fore)
}

/// The two numbers' targets for the angles `(side, fore)` in `mode`:
/// (where the clips are held, a fraction of their length; what weights
/// them, [`weights`]).
pub fn targets((side, fore): (f32, f32), mode: u8) -> (f32, f32) {
    let held = ((fore + 90.0 * DEG) / (120.0 * DEG)).clamp(0.0, 1.0);
    let mix = ((side + 45.0 * DEG) / (90.0 * DEG)).clamp(0.0, 1.0);
    if mode == 3 {
        (held, mix)
    } else {
        (mix, 1.0 - held)
    }
}

/// The three blended clips' weights for `p` (track order).
pub fn weights(p: f32) -> [f32; 3] {
    if p >= 0.5 {
        let a = 2.0 * p - 1.0;
        [a, 1.0 - a, 0.0]
    } else {
        let b = 2.0 * p;
        [0.0, b, 1.0 - b]
    }
}

/// The two numbers as the step keeps them (+0x60 where the clips are
/// held, +0x5C what weights them).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Smooth {
    pub now: Option<(f32, f32)>,
}

impl Smooth {
    /// One step of `dt` seconds toward `want`; the first takes it at once.
    pub fn step(&mut self, want: (f32, f32), dt: f32) -> (f32, f32) {
        let next = match self.now {
            None => want,
            Some((a, b)) => {
                let k = (FOLLOW * dt).clamp(0.0, 1.0);
                (a + (want.0 - a) * k, b + (want.1 - b) * k)
            }
        };
        self.now = Some(next);
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_controller_state_picks_the_clip_set_and_mode() {
        assert_eq!(clip_set(0).mode, 1);
        assert_eq!(clip_set(4).blended, clip_set(0).blended);
        assert_eq!(clip_set(5).mode, 2);
        let b = clip_set(2);
        assert_eq!((b.mode, b.difference), (3, 0x5ca0_1ab4));
    }

    #[test]
    fn the_line_square_ahead_and_level_gives_the_middle() {
        // Straight up from her: 0 off x, and along z's square.
        let (side, fore) = line_angles((Vec3::ZERO, Quat::IDENTITY), Vec3::Y);
        assert!(side.abs() < 1e-5 && fore.abs() < 1e-5);
        let (held, mix) = targets((side, fore), 3);
        assert!((held - 0.75).abs() < 1e-5 && (mix - 0.5).abs() < 1e-5);
        assert_eq!(weights(mix), [0.0, 1.0, 0.0]);
        // Straight ahead along z: fore is -90, held at -30.
        let (_, fore) = line_angles((Vec3::ZERO, Quat::IDENTITY), Vec3::Z);
        assert!((fore + 30.0 * DEG).abs() < 1e-5);
        // Modes 1 and 2 swap the two and turn the first over.
        assert_eq!(targets((0.0, 0.0), 1), (0.5, 0.25));
    }

    #[test]
    fn the_weights_go_from_the_third_clip_to_the_first() {
        assert_eq!(weights(0.0), [0.0, 0.0, 1.0]);
        assert_eq!(weights(0.25), [0.0, 0.5, 0.5]);
        assert_eq!(weights(1.0), [1.0, 0.0, 0.0]);
    }

    #[test]
    fn the_numbers_follow_at_twelve_a_second_after_the_first_step() {
        let mut s = Smooth::default();
        assert_eq!(s.step((1.0, 0.0), 0.05), (1.0, 0.0));
        let (a, b) = s.step((0.0, 1.0), 0.05);
        assert!((a - 0.4).abs() < 1e-6 && (b - 0.6).abs() < 1e-6);
        assert_eq!(s.step((0.0, 0.0), 1.0), (0.0, 0.0));
    }
}
