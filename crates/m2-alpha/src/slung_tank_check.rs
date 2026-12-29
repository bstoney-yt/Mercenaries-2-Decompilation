//! `--slung-tank-check` (it turns on `--drive`; with `--vehicle AMX30`):
//! the game's own tank is made some way under a winch's hook and hooked as
//! a delivery hooks it ([`crate::winches::Winches::attach_under`]), in a
//! world of its own with nothing else in it, and let fall the length of its
//! cable. However far it was brought, it must go no faster than one made at
//! the hook. VzaCon001's AMX30, made 1.8 m under it, was doing 41 m/s a
//! second later (2026-12-29). What holds the winch is another such tank,
//! held still: no helicopter flies here. One line `slung-tank-check: PASS`
//! or `FAIL`. A test driver: nothing in play depends on it.

use crate::game::Game;
use crate::winches::{Cargo, Load, Winches};
use m2_engine::winch::{ConnectPoint, WinchParams, WinchState};
use m2_engine::{Physics, VehicleSpec};
use m2_math::glam::Vec3;

const DT: f32 = 1.0 / 60.0;
/// How far under the hook it is made, metres.
const UNDER: [f32; 8] = [0.5, 0.75, 1.0, 1.25, 1.5, 1.8, 2.0, 2.5];
/// How long each hangs, steps.
const STEPS: u32 = 120;
/// The fastest a tank made at the hook may go, m/s: 5 m of cable at three
/// times the world's pull (its gravity scale of 2 and its tracks' own) is
/// 16.4.
const FALL: f32 = 20.0;

/// The fastest the hull of a tank of `spec` goes, made `under` metres under
/// the hook and hooked by one of its `points`, or where it has none its
/// box's face; `None` when it was not hooked or came off.
fn fastest(spec: &VehicleSpec, points: &[(ConnectPoint, Option<Vec3>)], under: f32) -> Option<f32> {
    let mut p = Physics::new();
    let holder = p.add_vehicle(spec, Vec3::Y * 500.0, 0.0);
    p.hold_vehicle(holder, true);
    let mut winches = Winches::default();
    let params = WinchParams {
        length: 5.0,
        ..WinchParams::default()
    };
    // Clear of what holds it.
    winches.add(holder, params, Vec3::Y * -5.0);
    winches.set_state(holder, WinchState::Deployed);
    winches.step(&mut p, DT, &[]);
    p.step_frame(DT);
    let hook = winches.hook(&p, holder)?;
    let nearest = points.iter().filter_map(|(_, at)| *at);
    let top = nearest.max_by(|a, b| a.y.total_cmp(&b.y));
    let top = top.unwrap_or(Vec3::Y * spec.bounds.1.y);
    let load = p.add_vehicle(spec, hook - top - Vec3::Y * under, 0.0);
    let cargo = Cargo {
        id: Load::Vehicle(load),
        points: points.to_vec(),
        carriable: true,
    };
    if !winches.attach_under(&mut p, holder, &cargo) {
        return None;
    }
    let mut most = 0.0f32;
    for _ in 0..STEPS {
        winches.step(&mut p, DT, &[]);
        p.step_frame(DT);
        most = most.max(p.vehicle_velocity(load).length());
    }
    (winches.carrier_of(load) == Some(holder)).then_some(most)
}

pub fn run(game: &mut Game, want: Option<&str>) {
    let pick = game.scene.vehicles.iter().position(|v| {
        let named = want.is_none_or(|w| v.spec.label.to_ascii_lowercase().contains(w));
        named && v.id.is_some() && v.spec.turret_mass.is_some() && v.spec.gun_body.is_some()
    });
    let Some(i) = pick else {
        eprintln!(
            "slung-tank-check: FAIL no {} with a turret and gun of its own is parked",
            want.unwrap_or("tank")
        );
        return;
    };
    let id = game.scene.vehicles[i].id.map(Load::Vehicle);
    let points = (game.winch_cargo().into_iter())
        .find(|c| Some(c.id) == id)
        .map_or(Vec::new(), |c| c.points);
    let spec = &game.scene.vehicles[i].spec;
    let label = &spec.label;
    let Some(base) = fastest(spec, &points, 0.0) else {
        eprintln!("slung-tank-check: FAIL the {label} made at the hook did not hang");
        return;
    };
    eprintln!("slung-tank-check: the {label} made at the hook: {base:.1} m/s at most");
    let mut worst = (0.0, base);
    for under in UNDER {
        let went = fastest(spec, &points, under);
        eprintln!("slung-tank-check: made {under} m under it: {went:.1?} m/s at most");
        let went = went.unwrap_or(f32::INFINITY);
        if went > worst.1 {
            worst = (under, went);
        }
    }
    let good = base < FALL && worst.1 < base * 1.25 + 1.0;
    eprintln!(
        "slung-tank-check: {} the {label} made {} m under the hook went {:.1} m/s, made at it {base:.1}",
        if good { "PASS" } else { "FAIL" },
        worst.0,
        worst.1
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_engine::vehicle::{Chassis, GunBody};
    use m2_math::glam::Mat3;

    /// A stand-in for the AMX30, no wheels: 32 t, its turret and gun on
    /// bodies of their own.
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
        m2_engine::VehicleSpec {
            wheels: Vec::new(),
            tracked: false,
            hull,
            bounds: hull,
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

    // VzaCon001's AMX30 (2026-12-29), made where its delivery reckons it
    // hangs and brought 1.8 m up to the hook: its turret and gun stayed
    // behind and it was thrown.
    #[test]
    fn a_tank_brought_up_to_the_hook_goes_no_faster_than_one_made_at_it() {
        let points = [(ConnectPoint { name: 1, bone: 2 }, Some(Vec3::Y * 2.4))];
        let base = fastest(&tank(), &points, 0.0).unwrap();
        // 5 m down at 9 m/s².
        assert!((8.0..11.0).contains(&base), "{base} m/s");
        for under in UNDER {
            let went = fastest(&tank(), &points, under);
            assert!(
                went.is_some_and(|v| (v - base).abs() < 0.5),
                "made {under} m under it: {went:?} m/s, at it {base}"
            );
        }
    }
}
