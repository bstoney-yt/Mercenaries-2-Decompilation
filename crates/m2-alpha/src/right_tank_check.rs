//! `--right-tank-check` (it turns on `--drive`): a tank of the game's own
//! with a turret and a gun on bodies of their own is made lying over at
//! several angles on level ground, in a world with nothing else in it, left
//! for 2 s, or until it is about to come up by itself, and turned back up
//! ([`Physics::right_vehicle`], what her blow and
//! the cheat menu do). It passes when each time its turret and gun are on
//! their hinges as it is turned up, it comes down where it was (not thrown
//! aside or up) and it stands on its tracks 3 s later. One line
//! `right-tank-check: PASS` or `FAIL`. A test driver: nothing in play
//! depends on it.

use crate::game::Game;
use m2_engine::{CollisionShape, Physics, StaticKey, VehicleSpec};
use m2_math::glam::{Quat, Vec3};

const DT: f32 = 1.0 / 60.0;
/// How far over it is laid, degrees about its length: its sides, and its
/// roof from both sides.
const ROLLS: [f32; 6] = [90.0, -90.0, 120.0, -120.0, 150.0, -170.0];
/// The furthest a turret or gun may be off its hinge just turned up, metres.
const OFF: f32 = 0.05;
/// The furthest it may go aside, and rise, once turned up, metres.
const ASIDE: f32 = 1.0;
const RISE: f32 = 0.5;

/// How one went once turned up.
#[derive(Debug)]
struct Went {
    /// Its up as it was turned up: under 0.5, still overturned.
    lay: f32,
    /// Its turret or gun off its hinge, the moment it was turned up.
    off: f32,
    aside: f32,
    rise: f32,
    /// Its up, at the end (1: upright).
    up: f32,
}

impl Went {
    fn good(&self) -> bool {
        self.lay < 0.5 && self.off < OFF && self.aside < ASIDE && self.rise < RISE && self.up > 0.9
    }
}

/// A tank of `spec` laid over by `roll` degrees, left for 2 s and turned up.
fn right(spec: &VehicleSpec, roll: f32) -> Option<Went> {
    let mut p = Physics::new();
    let corner = |x: f32, z: f32| Vec3::new(x * 200.0, 0.0, z * 200.0);
    let v = [
        corner(-1.0, -1.0),
        corner(1.0, -1.0),
        corner(1.0, 1.0),
        corner(-1.0, 1.0),
    ];
    let floor = CollisionShape::mesh(&v, &[[0, 2, 1], [0, 3, 2]])?;
    p.add_static(StaticKey::Cell(1), &floor, Vec3::ZERO, Quat::IDENTITY);
    let over = Quat::from_rotation_z(roll.to_radians());
    // Clear of the ground as it lies.
    let (lo, hi) = spec.bounds;
    let lowest = (0..4)
        .map(|i| {
            let x = if i & 1 == 0 { lo.x } else { hi.x };
            let y = if i & 2 == 0 { lo.y } else { hi.y };
            (over * Vec3::new(x, y, 0.0)).y
        })
        .fold(f32::INFINITY, f32::min);
    let id = p.add_vehicle_turned(spec, Vec3::Y * (0.5 - lowest), over);
    let up = |p: &Physics| Some(p.vehicle_transform(id)?.transform_vector3(Vec3::Y).y);
    for _ in 0..120 {
        if up(&p)? > 0.3 {
            break;
        }
        p.step_frame(DT);
    }
    let lay = up(&p)?;
    p.right_vehicle(id);
    let off = p.hinges_off(id)?;
    let at = |p: &Physics| p.vehicle_transform(id).map(|m| m.w_axis.truncate());
    let from = at(&p)?;
    let (mut aside, mut rise) = (0.0f32, 0.0f32);
    for _ in 0..180 {
        p.step_frame(DT);
        let went = at(&p)? - from;
        aside = aside.max(went.with_y(0.0).length());
        rise = rise.max(went.y);
    }
    let up = up(&p)?;
    Some(Went {
        lay,
        off,
        aside,
        rise,
        up,
    })
}

/// The first tank loaded with a turret and a gun on bodies of their own.
pub fn pick(game: &Game) -> Option<usize> {
    (game.scene.vehicles.iter()).position(|v| {
        v.id.is_some()
            && v.spec.tracked
            && v.spec.turret_mass.is_some()
            && v.spec.gun_body.is_some()
    })
}

pub fn run(game: &Game) {
    let Some(i) = pick(game) else {
        eprintln!("right-tank-check: FAIL no tank with a turret and gun of its own loaded");
        return;
    };
    let spec = &game.scene.vehicles[i].spec;
    let mut bad = 0;
    for roll in ROLLS {
        let went = right(spec, roll);
        let good = went.as_ref().is_some_and(Went::good);
        bad += usize::from(!good);
        eprintln!(
            "right-tank-check: laid over {roll} deg: {went:.2?}{}",
            if good { "" } else { " (bad)" }
        );
    }
    let label = &spec.label;
    if bad == 0 {
        eprintln!(
            "right-tank-check: PASS the {label} came up whole and where it lay, {} times",
            ROLLS.len()
        );
    } else {
        eprintln!(
            "right-tank-check: FAIL the {label}, {bad} of {} times",
            ROLLS.len()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_engine::vehicle::{Chassis, GunBody};
    use m2_math::glam::Mat3;

    /// A stand-in tank: 32 t, its turret and gun on bodies of their own.
    fn tank() -> VehicleSpec {
        let block = |lo: Vec3, hi: Vec3| -> Vec<Vec3> {
            (0..8)
                .map(|i| {
                    let pick = |bit: i32, lo: f32, hi: f32| if i & bit == 0 { lo } else { hi };
                    Vec3::new(
                        pick(1, lo.x, hi.x),
                        pick(2, lo.y, hi.y),
                        pick(4, lo.z, hi.z),
                    )
                })
                .collect()
        };
        let hull = (Vec3::new(-1.5, 0.3, -3.3), Vec3::new(1.5, 1.6, 3.3));
        VehicleSpec {
            hull,
            bounds: (hull.0, hull.1.with_y(2.4)),
            pivot: Some(Vec3::new(0.0, 2.0, 0.0)),
            turret_shapes: vec![block(Vec3::new(-1.0, 1.6, -1.0), Vec3::new(1.0, 2.4, 1.0))].into(),
            turret_mass: Some(Chassis {
                mass: 3000.0,
                inertia: Mat3::from_diagonal(Vec3::new(2000.0, 2500.0, 1000.0)),
                centre_of_mass: Vec3::new(0.0, 2.0, 0.0),
            }),
            gun_pivot: Some(Vec3::new(0.0, 2.0, 1.0)),
            gun_body: Some(GunBody {
                shapes: vec![block(Vec3::new(-0.1, 1.9, 1.1), Vec3::new(0.1, 2.1, 4.0))].into(),
                mass: Chassis {
                    mass: 80.0,
                    inertia: Mat3::from_diagonal(Vec3::new(60.0, 60.0, 0.5)),
                    centre_of_mass: Vec3::new(0.0, 2.0, 2.0),
                },
            }),
            ..crate::npc::tests::tank(Default::default())
        }
    }

    // Its turret and gun stayed 1.5 m under it, upside down, and their
    // hinges threw it.
    #[test]
    fn an_overturned_tank_comes_up_whole_and_where_it_lay() {
        let spec = tank();
        for roll in ROLLS {
            let went = right(&spec, roll).unwrap();
            println!("{roll}: {went:?}");
            assert!(went.good(), "laid over {roll} deg: {went:?}");
        }
    }
}
