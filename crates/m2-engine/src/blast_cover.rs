//! What stands between a blast and a person: the rays the 360 casts
//! before a blast hurts someone, and the share of its damage that gets
//! through.
//!
//! From the 360 code:
//! - A blast's first step (0x82291B88) finds its targets (a box search of
//!   the physics world, ±radius) and, unless its template's `Detail` is 2,
//!   hurts people and vehicles only after casting rays at them (0x8215A0F8,
//!   filter 0x2009BFD8). The step after (0x82292778) reads the rays: a ray
//!   that meets nothing, or the target itself, is clear; the damage is the
//!   falloff's times the clear rays' share ([`share`]).
//! - `Detail` is the `Explosive` template's word at +0x20 (schema 0x823EF9F0:
//!   `Radius`, `Effect`, `MaxAge`, `MaxForce`, `MinForceFalloff`, `Damage`,
//!   `Arc`, `Detail`), copied to the blast at +0x34 (0x82291440): 0 casts two
//!   rays, 1 one, 2 none ([`Rays`]). With more than 8 targets found, a 0 or 1
//!   casts one ray (0x82291B88: `max(Detail - 1, 1)`).
//! - At a person (actor type 1, 0x8241E538 for the hardpoints): one ray
//!   from the blast to hardpoint 0x4C7733ED; two rays, from the blast to
//!   hardpoint 0xA76C9842 and from 0.5 m over the blast to 0x705C4508
//!   ([`rays`]).
//!
//! From samples: the three hardpoints are nodes of every person model read
//! (six checked), at rest 1.23 m up (0x4C7733ED, the chest), 0.49 m up and
//! 0.17 m to the side (0xA76C9842, a leg) and 1.66 m up (0x705C4508, the
//! head) ([`CHEST`], [`LEG`], [`HEAD`]). `Detail` over the data's 90
//! `Explosive` records: 57 at 0, 17 at 1, 16 at 2.

use m2_math::glam::{Quat, Vec3};

/// How many rays a blast casts at a person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rays {
    /// `Detail` 0.
    Two,
    /// `Detail` 1.
    One,
    /// `Detail` 2: hurt at once, nothing in the way counts.
    None,
}

/// More targets than this found at once cut two rays to one.
pub const MANY_TARGETS: usize = 8;

/// How far over the blast the second of two rays starts, metres.
pub const SECOND_RAY_LIFT: f32 = 0.5;

/// Hardpoint 0x4C7733ED at rest, model space (from samples).
pub const CHEST: Vec3 = Vec3::new(0.0, 1.23, -0.03);
/// Hardpoint 0xA76C9842 at rest.
pub const LEG: Vec3 = Vec3::new(0.17, 0.49, 0.01);
/// Hardpoint 0x705C4508 at rest.
pub const HEAD: Vec3 = Vec3::new(0.0, 1.66, -0.04);

/// The rays a blast of `detail` casts with `targets` found (0x82291440,
/// 0x82291B88).
pub fn mode(detail: u32, targets: usize) -> Rays {
    match detail {
        2 => Rays::None,
        0 if targets <= MANY_TARGETS => Rays::Two,
        _ => Rays::One,
    }
}

/// The rays (from, to) at a person standing at `feet` facing `facing`
/// (radians about +y) from a blast at `blast`.
pub fn rays(mode: Rays, blast: Vec3, feet: Vec3, facing: f32) -> Vec<(Vec3, Vec3)> {
    let at = |p: Vec3| feet + Quat::from_rotation_y(facing) * p;
    match mode {
        Rays::None => Vec::new(),
        Rays::One => vec![(blast, at(CHEST))],
        Rays::Two => vec![
            (blast, at(LEG)),
            (blast + Vec3::Y * SECOND_RAY_LIFT, at(HEAD)),
        ],
    }
}

/// The share of the damage that gets through, `clear` each ray's result
/// (0x82292778): every clear ray counts 1, halved when two were cast.
pub fn share(mode: Rays, clear: &[bool]) -> f32 {
    let n = clear.iter().filter(|&&c| c).count() as f32;
    match mode {
        Rays::None => 1.0,
        Rays::One => n.min(1.0),
        Rays::Two => n * 0.5,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detail_sets_the_rays_and_many_targets_cut_them() {
        assert_eq!(mode(0, 3), Rays::Two);
        assert_eq!(mode(0, 9), Rays::One);
        assert_eq!(mode(1, 1), Rays::One);
        assert_eq!(mode(2, 20), Rays::None);
    }

    #[test]
    fn two_rays_go_to_the_leg_and_from_over_the_blast_to_the_head() {
        let r = rays(Rays::Two, Vec3::ZERO, Vec3::new(5.0, 0.0, 0.0), 0.0);
        assert_eq!(r[0], (Vec3::ZERO, Vec3::new(5.17, 0.49, 0.01)));
        assert_eq!(r[1], (Vec3::Y * 0.5, Vec3::new(5.0, 1.66, -0.04)));
        let one = rays(Rays::One, Vec3::ZERO, Vec3::ZERO, 0.0);
        assert_eq!(one, vec![(Vec3::ZERO, CHEST)]);
        assert!(rays(Rays::None, Vec3::ZERO, Vec3::ZERO, 0.0).is_empty());
    }

    #[test]
    fn the_clear_rays_share_is_what_gets_through() {
        assert_eq!(share(Rays::Two, &[true, true]), 1.0);
        assert_eq!(share(Rays::Two, &[true, false]), 0.5);
        assert_eq!(share(Rays::Two, &[false, false]), 0.0);
        assert_eq!(share(Rays::One, &[false]), 0.0);
        assert_eq!(share(Rays::One, &[true]), 1.0);
        assert_eq!(share(Rays::None, &[]), 1.0);
    }
}
