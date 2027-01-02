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
//! - With none of a person's rays clear no hit is sent: no damage, and
//!   nothing for the stagger picker. Otherwise the average of the clear
//!   ones, each from its start to the point aimed at, is what the hit goes
//!   by (0x82292778): its length is the distance the damage falls off over,
//!   its way the hit's ([`reached`]; 0x82291640, a person's case).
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

/// What of a blast gets to a person by its `rays`, `clear` each one's
/// result (0x82292778): the share of its damage, and the average of the
/// clear rays, whose length is the distance and whose way is the hit's
/// (0x82291640). `None` when none is clear: no hit at all. Not for a blast
/// that casts none ([`Rays::None`]), which hurts whatever it finds.
pub fn reached(rays: &[(Vec3, Vec3)], clear: &[bool]) -> Option<(f32, Vec3)> {
    let (mut n, mut sum) = (0.0, Vec3::ZERO);
    for (&(from, to), _) in rays.iter().zip(clear).filter(|&(_, &c)| c) {
        n += 1.0;
        sum += to - from;
    }
    (n > 0.0).then(|| (n / rays.len() as f32, sum / n))
}

/// The rays (from, to) at a body that is not a person (a vehicle) whose
/// world box is `lo`..`hi` (0x82291B88, the actor's box at +0x94): one
/// ray to the box's middle; two, from the blast to a quarter of its height
/// under the middle and from [`SECOND_RAY_LIFT`] over the blast to a
/// quarter over it.
pub fn box_rays(mode: Rays, blast: Vec3, lo: Vec3, hi: Vec3) -> Vec<(Vec3, Vec3)> {
    let mid = (lo + hi) * 0.5;
    let quarter = Vec3::Y * ((hi.y - lo.y) * 0.25);
    match mode {
        Rays::None => Vec::new(),
        Rays::One => vec![(blast, mid)],
        Rays::Two => vec![
            (blast, mid - quarter),
            (blast + Vec3::Y * SECOND_RAY_LIFT, mid + quarter),
        ],
    }
}

/// The heading of `v` across the ground, radians, as the 360 takes it
/// (0x82855048: `atan2(x, z)`).
pub fn heading(v: Vec3) -> f32 {
    v.x.atan2(v.z)
}

/// Whether a blast of `arc` degrees facing `facing` (a heading) reaches
/// `to` from `at` (0x82291B88): `arc` 0 all round; else when the heading
/// to it is within half the arc of its facing, wrapped (0x82854068). Its
/// facing is its object's forward (+z) across the ground (0x82854E20).
pub fn in_arc(arc: f32, facing: f32, at: Vec3, to: Vec3) -> bool {
    if arc <= 0.0 {
        return true;
    }
    let d = (facing - heading(to - at) + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
        - std::f32::consts::PI;
    d.abs() <= arc.to_radians() * 0.5
}

/// Whether a blast at `at` reaching `radius` finds a body whose world box
/// is `lo`..`hi` (0x82291B88's search, 0x82153988: the box ±`radius`
/// about it overlaps the body's).
pub fn found(at: Vec3, radius: f32, lo: Vec3, hi: Vec3) -> bool {
    let (a, b) = (at - Vec3::splat(radius), at + Vec3::splat(radius));
    lo.cmple(b).all() && hi.cmpge(a).all()
}

/// The damage a blast does a body it found `d` metres off (0x82291640):
/// `max(least, damage x clamp(1 - d / radius, 0, 1))`. Found past
/// `radius` (in the search box's corners), it does `least`.
pub fn found_damage(damage: f32, least: f32, radius: f32, d: f32) -> f32 {
    let falloff = (1.0 - d / radius.max(0.01)).clamp(0.0, 1.0);
    (damage * falloff).max(least)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tank's muzzle blast (180 degrees) reaches ahead of the barrel,
    /// not behind it; 0 reaches all round.
    #[test]
    fn a_muzzle_blast_reaches_only_its_arc() {
        let facing = heading(Vec3::Z);
        assert!(in_arc(180.0, facing, Vec3::ZERO, Vec3::new(3.0, 0.0, 1.0)));
        assert!(!in_arc(
            180.0,
            facing,
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, -2.0)
        ));
        assert!(!in_arc(120.0, facing, Vec3::ZERO, Vec3::new(3.0, 0.0, 1.0)));
        assert!(in_arc(0.0, facing, Vec3::ZERO, Vec3::new(0.0, 0.0, -2.0)));
    }

    #[test]
    fn a_vehicle_is_aimed_at_its_middle_or_a_quarter_under_and_over() {
        let (lo, hi) = (Vec3::new(-1.0, 0.0, -2.0), Vec3::new(1.0, 2.0, 2.0));
        assert_eq!(
            box_rays(Rays::One, Vec3::X * 9.0, lo, hi),
            vec![(Vec3::X * 9.0, Vec3::Y)]
        );
        let two = box_rays(Rays::Two, Vec3::ZERO, lo, hi);
        assert_eq!(two[0], (Vec3::ZERO, Vec3::Y * 0.5));
        assert_eq!(two[1], (Vec3::Y * 0.5, Vec3::Y * 1.5));
    }

    /// The search is a box: a body past the radius but inside the box's
    /// corner is found, and takes the template's least.
    #[test]
    fn the_search_box_corners_take_the_least() {
        let body = |c: Vec3| (c - Vec3::splat(0.4), c + Vec3::splat(0.4));
        let corner = Vec3::new(6.0, 0.0, 6.0);
        let (lo, hi) = body(corner);
        assert!(found(Vec3::ZERO, 7.0, lo, hi));
        let (lo, hi) = body(Vec3::new(9.0, 0.0, 0.0));
        assert!(!found(Vec3::ZERO, 7.0, lo, hi));
        assert_eq!(found_damage(160.0, 150.0, 7.0, corner.length()), 150.0);
        assert_eq!(found_damage(100.0, 0.0, 10.0, 5.0), 50.0);
    }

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

    /// The distance is the average clear ray's: for a blast on the ground,
    /// both clear, to about 0.8 m over her feet; with one clear that one's;
    /// with none there is no hit.
    #[test]
    fn a_hit_goes_by_the_average_of_the_clear_rays() {
        let r = rays(Rays::Two, Vec3::ZERO, Vec3::X * 3.0, 0.0);
        let (share, way) = reached(&r, &[true, true]).expect("a hit");
        assert_eq!(share, 1.0);
        assert!((way - Vec3::new(3.085, 0.825, -0.015)).length() < 1e-4);
        let (share, way) = reached(&r, &[true, false]).expect("a hit");
        assert_eq!((share, way), (0.5, r[0].1));
        let (share, way) = reached(&r, &[false, true]).expect("a hit");
        assert_eq!((share, way), (0.5, r[1].1 - r[1].0));
        assert_eq!(reached(&r, &[false, false]), None);
        let one = rays(Rays::One, Vec3::ZERO, Vec3::X * 3.0, 0.0);
        assert_eq!(reached(&one, &[true]), Some((1.0, one[0].1)));
        assert_eq!(reached(&one, &[false]), None);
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
