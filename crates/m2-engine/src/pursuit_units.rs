//! The pursuit's units once out (`docs/fidelity/pursuit-units-and-sm-instances.md`).
//!
//! From the 360 code:
//!
//! - **Leash** (`Pursuer_CheckRange` 0x82236588): a pursuer more than
//!   [`LEASH`] from the nearest player ([`LEASH_FAR`] for spawn types 3
//!   and 4, boats and helicopters) is taken off the pursuit and removed.
//! - **Unseen** (`PursuitWaiting_Prune` 0x82236D40, `Pursuer_CanDespawn`
//!   0x82236718): a waiting pursuer no player sees is cleared beyond
//!   [`UNSEEN_CLEAR`]; at any distance when its list (of
//!   [`WAITING_LIST`]) is full (0x82236E08).
//! - **Hunt** (`Pursuers_Tick` 0x82236F80): each pursuer in range gets the
//!   goal [`HUNT_GOAL`] (`attack`) at the pursued player, its feeling
//!   toward them [`HUNT_FEELING`].
//! - **Placement** (`Pursuit_GroundSpawnPoint` 0x82238CA8,
//!   `Pursuit_AirSpawnPoint` 0x82238D98): [`Sweep`].

use m2_math::glam::{Quat, Vec3};

/// A pursuer's spawn type (the counts table's `Spawn Type`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Human,
    Car,
    Tank,
    Boat,
    Heli,
}

pub const LEASH: f32 = 200.0;
pub const LEASH_FAR: f32 = 400.0;
pub const UNSEEN_CLEAR: f32 = 100.0;
pub const WAITING_LIST: usize = 64;
/// The goal kind `attack` (0x15).
pub const HUNT_GOAL: u32 = 0x15;
pub const HUNT_FEELING: f32 = -100.0;
pub const GROUND_OUT: f32 = 125.0;
pub const AIR_OUT: f32 = 200.0;

/// How far a pursuer of `kind` may be from the nearest player.
pub fn leash(kind: Kind) -> f32 {
    match kind {
        Kind::Boat | Kind::Heli => LEASH_FAR,
        _ => LEASH,
    }
}

/// Whether a pursuer `distance` from the nearest player is taken away.
pub fn off_leash(kind: Kind, distance: f32) -> bool {
    distance > leash(kind)
}

/// Whether a waiting pursuer is cleared: unseen, and beyond
/// [`UNSEEN_CLEAR`] or its list full.
pub fn cleared_unseen(seen: bool, distance: f32, list_full: bool) -> bool {
    !seen && (distance > UNSEEN_CLEAR || list_full)
}

/// The turning direction new pursuers are placed along: a value up 0.1
/// a unit and back to 0 past pi, one for ground units, one for air.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sweep {
    ground: f32,
    air: f32,
}

fn step(s: f32) -> f32 {
    if s < std::f32::consts::PI {
        s + 0.1
    } else {
        0.0
    }
}

/// `dir` (the caller's direction; which one is Open) at `out` metres,
/// turned `angle` radians about the vertical, from `from`.
fn place(from: Vec3, dir: Vec3, out: f32, angle: f32) -> Vec3 {
    let d = dir * out;
    let turned = Quat::from_rotation_y(-angle) * Vec3::new(d.x, 0.0, d.z);
    from + Vec3::new(turned.x, d.y, turned.z)
}

impl Sweep {
    /// The next ground unit's place: 125 m, at `0.942 + 1.4 s`.
    pub fn ground(&mut self, from: Vec3, dir: Vec3) -> Vec3 {
        self.ground = step(self.ground);
        place(from, dir, GROUND_OUT, 0.942_477_9 + 1.4 * self.ground)
    }

    /// The next air unit's place: 200 m, at `0.628 - 0.4 s`.
    pub fn air(&mut self, from: Vec3, dir: Vec3) -> Vec3 {
        self.air = step(self.air);
        place(from, dir, AIR_OUT, 0.628_318_5 - 0.4 * self.air)
    }
}

#[cfg(test)]
mod tests {
    use super::{self as units, Kind, Sweep};
    use m2_math::glam::Vec3;

    #[test]
    fn pursuers_are_leashed_and_unseen_ones_cleared() {
        assert!(!units::off_leash(Kind::Human, 200.0));
        assert!(units::off_leash(Kind::Human, 200.5));
        assert!(units::off_leash(Kind::Car, 300.0));
        assert!(!units::off_leash(Kind::Heli, 300.0));
        assert!(units::off_leash(Kind::Boat, 401.0));
        assert!(units::cleared_unseen(false, 101.0, false));
        assert!(!units::cleared_unseen(false, 99.0, false));
        assert!(units::cleared_unseen(false, 10.0, true));
        assert!(!units::cleared_unseen(true, 500.0, true));
    }

    // The 360's sine table: x' = x cos a - z sin a, z' = x sin a + z cos a.
    #[test]
    fn new_pursuers_fan_out_at_125_and_200_m() {
        let mut s = Sweep::default();
        let a = s.ground(Vec3::ZERO, Vec3::Z);
        let b = s.ground(Vec3::ZERO, Vec3::Z);
        assert!((a.length() - 125.0).abs() < 1e-3 && (b.length() - 125.0).abs() < 1e-3);
        let angle = 0.942_477_9_f32 + 1.4 * 0.1;
        assert!((a.x + angle.sin() * 125.0).abs() < 1e-2, "{a}");
        assert!((a.z - angle.cos() * 125.0).abs() < 1e-2, "{a}");
        assert!(a.distance(b) > 10.0, "they fan out");
        let c = s.air(Vec3::ZERO, Vec3::X);
        assert!((c.length() - 200.0).abs() < 1e-3);
        // The sweep runs back to 0 past pi.
        for _ in 0..40 {
            s.ground(Vec3::ZERO, Vec3::Z);
        }
        assert!(s.ground(Vec3::ZERO, Vec3::Z).length() > 124.0);
    }
}
