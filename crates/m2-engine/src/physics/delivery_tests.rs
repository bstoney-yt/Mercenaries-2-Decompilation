//! Deliveries flown end to end: an AI pilot with a load on its winch
//! cable over plain ground, through [`Physics`] and the pilot's own
//! sight, as m2-alpha flies them. Regression tests for the ways a
//! delivery has failed (VzaCon001: a helicopter dragged to the ground by
//! its own cable, 2026-12-11; a careless drop flown into the ground).
//!
//! The helicopter is a hand-written stand-in for the game's `Alouette3
//! Transport (VZ)` (its hull box, 1500 kg, its flight, AI flight and
//! pilot records' values, numbers only), the slung vehicle one for the `M151
//! Softtop (VZ)` (its hull box, 1000 kg). No game data is read.

use super::*;
use crate::heli_pilot::{
    CARELESS_REACH, HeliPilot, PilotStick, Sight, Slung, careless_landing, hangs_steady,
    slung_below,
};
use crate::tuning::{FlightTuning, PilotTuning};

const DT: f32 = 1.0 / 60.0;
/// The longest a delivery may take here, s (m2-alpha lets go late at
/// its `INBOUND_LONGEST`; none of these needs half of it).
const LONGEST: f32 = 90.0;

pub(super) fn alouette() -> VehicleSpec {
    let hull = (Vec3::new(-6.74, 0.0, -7.79), Vec3::new(7.69, 3.70, 7.18));
    VehicleSpec {
        kind: crate::vehicle::HELICOPTER.into(),
        wheels: Vec::new(),
        bounds: hull,
        hull,
        mass: 1500.0,
        tuning: crate::VehicleTuning {
            mass: Some(1500.0),
            flight: Some(FlightTuning {
                climb: 20.0,
                forward: 30.0,
                sideways: 30.0,
                forward_accel: 1.2,
                sideways_accel: 1.2,
                yaw: 3.0,
                yaw_accel: 4.0,
                yaw_damp: 0.0,
                pitch: 0.6,
                pitch_accel: 1.5,
                roll_forward: 0.3,
                roll_side: 0.4,
                roll_accel: 1.0,
                low_speed_yaw: 4.0,
                low_speed: 15.0,
                high_speed_yaw_loss: 0.2,
                bank_speed: 25.0,
                roll_bank: 0.2,
                bank_yaw: 4.0,
                no_input_inertia: 0.6,
            }),
            flight_ai: Some(FlightTuning {
                climb: 25.0,
                forward: 30.0,
                sideways: 10.0,
                forward_accel: 0.5,
                sideways_accel: 1.0,
                yaw: 2.0,
                yaw_accel: 20.0,
                yaw_damp: 15.0,
                pitch: 0.5,
                pitch_accel: 1.5,
                roll_forward: 0.0,
                roll_side: 0.0,
                roll_accel: 1.0,
                low_speed_yaw: 1.5,
                low_speed: 0.0,
                high_speed_yaw_loss: 0.0,
                bank_speed: 0.0,
                roll_bank: 0.0,
                bank_yaw: 0.0,
                no_input_inertia: 0.0,
            }),
            pilot: Some(PilotTuning {
                min_altitude: 10.0,
                attack_radius: 100.0,
                attack_height: 20.0,
                search_radius: 100.0,
                search_height: 20.0,
                search_time: 5.0,
                landing_slope: 4.0,
                outer_height: -1.0,
                flyover_rate: 20.0,
                rotors: [0; 4],
            }),
            ..Default::default()
        },
        ..super::tests::car()
    }
}

fn m151() -> VehicleSpec {
    let hull = (Vec3::new(-0.88, 0.0, -1.81), Vec3::new(0.88, 2.10, 1.97));
    VehicleSpec {
        bounds: hull,
        hull,
        mass: 1000.0,
        ..super::tests::car()
    }
}

#[derive(Clone, Copy, Debug)]
enum Cargo {
    /// A 150 kg crate as a body of its own on the cable.
    Crate,
    /// A vehicle on the cable.
    Vehicle,
}

#[derive(Debug)]
struct Drop {
    /// When it let go, s, and its load's place then.
    let_go: Option<(f32, Vec3)>,
    /// The reckoned landing of a careless drop as it let go.
    lands: Option<Vec3>,
    /// The least height of its underside over the ground before it let
    /// go, m.
    least: f32,
    /// How far it had come after 5 s, m.
    after_5_s: f32,
    /// How far it turned, in all, while within 7 m of the point, degrees.
    turned_near: f32,
}

/// Where a flight starts from and what its pilot is told of its load.
#[derive(Clone, Copy, Debug)]
struct From {
    /// The heading it starts at, degrees (0 facing the point).
    yaw: f32,
    /// How far ahead of its start the point is, m.
    ahead: f32,
    /// As m2-alpha tells it: the underside reckoned by the winch and the
    /// load's size ([`slung_below`]), the winch's place (the cable hangs
    /// from the helicopter's origin here) and the load steady by
    /// [`hangs_steady`]. Else no winch is told, the load's underside is
    /// where it is, and it is steady while under the helicopter.
    as_the_game: bool,
    /// How long it is flown before it is given up, s.
    longest: f32,
}

const FACING: From = From {
    yaw: 0.0,
    ahead: 150.0,
    as_the_game: false,
    longest: LONGEST,
};

/// Ground at 0 up to `z` 100, then `lower` m under it; the helicopter at
/// `start` over the origin facing +z, `cargo` on 7 links of cable; the
/// point 150 m ahead on the low ground.
fn fly(cargo: Cargo, careless: bool, lower: f32, start: f32) -> Drop {
    fly_on(MIN_LINKS_TO_HOOK, cargo, careless, lower, start)
}

/// [`fly`] with `links` of cable out.
fn fly_on(links: usize, cargo: Cargo, careless: bool, lower: f32, start: f32) -> Drop {
    fly_from(FACING, links, cargo, careless, lower, start)
}

/// [`fly_on`] starting as `from` says.
fn fly_from(
    from: From,
    links: usize,
    cargo: Cargo,
    careless: bool,
    lower: f32,
    start: f32,
) -> Drop {
    let mut p = Physics::new();
    for (key, top, z0, z1) in [(1, 0.0, -500.0, 100.0), (2, -lower, 100.0, 800.0)] {
        p.add_static(
            StaticKey::Cell(key),
            &CollisionShape::cuboid(Vec3::new(500.0, 5.0, (z1 - z0) * 0.5)),
            Vec3::new(0.0, top - 5.0, (z0 + z1) * 0.5),
            Quat::IDENTITY,
        );
    }
    p.step(DT);
    let ground_at = |z: f32| if z < 100.0 { 0.0 } else { -lower };
    let spec = alouette();
    let turn = Quat::from_rotation_y(from.yaw.to_radians());
    let heli = p.add_vehicle_turned(&spec, Vec3::new(0.0, start, 0.0), turn);
    p.set_ai_pilot(heli, true);
    p.start_rotor(heli);
    let mut pilot = HeliPilot::new(spec.tuning.pilot.unwrap(), &spec.tuning.flight_ai.unwrap());
    let (lo, hi) = spec.hull;
    let size = (hi.y - lo.y, (hi.x - lo.x).max(hi.z - lo.z));
    let cable = p.add_cable(heli, Vec3::ZERO, LINK_RADIUS).unwrap();
    p.cable_pay_out(cable, links);
    let hook = p.cable_hook(cable).unwrap();
    let crate_half = Vec3::new(0.6, 0.5, 0.6);
    // The load's body and how far its underside is under its origin.
    enum Hung {
        Crate(DebrisId),
        Vehicle(VehicleId),
    }
    let (hung, under, mass) = match cargo {
        Cargo::Crate => {
            let piece = LoosePiece::block(None, Vec3::ZERO, crate_half, 150.0);
            let at = hook - Vec3::Y * (crate_half.y + 0.4);
            let d = p.add_prop_body(&piece, Mat4::from_translation(at), false);
            assert!(p.cable_attach_debris(cable, d, Vec3::Y * crate_half.y));
            (Hung::Crate(d), crate_half.y, 150.0)
        }
        Cargo::Vehicle => {
            let car = m151();
            let at = hook - Vec3::Y * (car.hull.1.y + 0.4);
            let v = p.add_vehicle_turned(&car, at, turn);
            assert!(p.cable_attach(cable, v, Vec3::Y * car.hull.1.y));
            (Hung::Vehicle(v), 0.0, car.mass)
        }
    };
    // Let it settle, the load lying on the ground when it starts there.
    for _ in 0..30 {
        p.step(DT);
    }
    let target = Vec3::new(0.0, -lower, from.ahead);
    let reckoned = slung_below(5.0, m151().hull.1 - m151().hull.0);
    let mut drop = Drop {
        let_go: None,
        lands: None,
        least: f32::INFINITY,
        after_5_s: 0.0,
        turned_near: 0.0,
    };
    let mut heading = None;
    for i in 0..(from.longest / DT) as usize {
        let m = p.vehicle_transform(heli).unwrap();
        let (_, turn, at) = m.to_scale_rotation_translation();
        let v = p.vehicle_velocity(heli);
        let load_at = match hung {
            Hung::Crate(d) => p.debris_place(d).unwrap().w_axis.truncate(),
            Hung::Vehicle(c) => p.vehicle_transform(c).unwrap().w_axis.truncate(),
        };
        let going = match hung {
            Hung::Crate(d) => p.debris_velocity(d).unwrap().0,
            Hung::Vehicle(c) => p.vehicle_velocity(c),
        };
        pilot.winch = from.as_the_game.then_some(at);
        let load = Slung {
            at: load_at,
            below: if from.as_the_game {
                reckoned
            } else {
                at.y - (load_at.y - under)
            },
            under: if from.as_the_game {
                hangs_steady(load_at, at, going, v)
            } else {
                (load_at - at).with_y(0.0).length() < 2.0
            },
            velocity: v,
            mass,
        };
        pilot.load = Some(load);
        pilot.airborne = p.helicopter_airborne(heli).unwrap_or(true);
        let ground = p.ground_under(heli, at);
        pilot.sense(at, turn, v, ground, DT);
        if let Some(h) = heading
            && (target - at).with_y(0.0).length() < 7.0
        {
            let turned: f32 = pilot.heading - h;
            drop.turned_near += turned.sin().asin().abs().to_degrees();
        }
        heading = Some(pilot.heading);
        if i as f32 * DT <= 5.0 {
            drop.after_5_s = at.z;
        }
        if i > 120 {
            drop.least = drop.least.min(at.y + lo.y - ground_at(at.z));
        }
        let (stick, gone) = {
            let mut sight = Sight {
                physics: &p,
                own: heli,
                trees: None,
            };
            pilot.deliver(target, 0.5, careless, size.1 * 0.5, size, &mut sight, DT)
        };
        if gone {
            drop.let_go = Some((i as f32 * DT, load_at));
            drop.lands = careless.then(|| careless_landing(load, target));
            return drop;
        }
        p.pilot_helicopter(heli, stick);
        p.step(DT);
    }
    drop
}

/// Across from the point, m.
fn across(at: Vec3) -> f32 {
    (Vec3::new(0.0, 0.0, 150.0) - at).with_y(0.0).length()
}

/// The 360's careless release (0x822AFA18): the helicopter within 30 m
/// across and its load's reckoned landing within 15 m.
fn careless_kept(d: &Drop) {
    let (t, at) = d.let_go.unwrap_or_else(|| panic!("never let go: {d:?}"));
    let lands = d.lands.unwrap();
    assert!(across(at) < CARELESS_REACH.0 + 2.0, "{t} s, {d:?}");
    assert!(across(lands) < CARELESS_REACH.1, "{t} s, {d:?}");
}

/// A careful drop lets go within 2 m across.
fn careful_kept(d: &Drop) {
    let (t, at) = d.let_go.unwrap_or_else(|| panic!("never let go: {d:?}"));
    assert!(across(at) <= 2.0, "{t} s, {d:?}");
}

#[test]
fn a_careless_crate_drop_80_m_down_lets_go_over_the_point() {
    let d = fly(Cargo::Crate, true, 80.0, 60.0);
    careless_kept(&d);
    assert!(d.least > 1.0, "{d:?}");
}

#[test]
fn a_careless_crate_drop_10_m_down_keeps_off_the_ground() {
    let d = fly(Cargo::Crate, true, 10.0, 60.0);
    careless_kept(&d);
    assert!(d.least > 1.0, "{d:?}");
}

// VzaCon001's crate (#1524, #1525: "it's flying so slow"): on the 360 its
// Alouette comes 149 m and 83 m down, is 56 m on after 5 s, within 5 m of
// the point after 11.6 s and its crate rests at 12.7 s (Xenia, read every
// 0.25 s). With all of the cable's 31 links at the hook's 320 kg ours flew
// at 1.6 m/s.
#[test]
fn a_delivery_on_its_whole_cable_takes_as_long_as_the_360_s() {
    let links = crate::winch::Winch::new(&Default::default()).max_links;
    for cargo in [Cargo::Crate, Cargo::Vehicle] {
        let d = fly_on(links, cargo, false, 22.6, 60.0);
        eprintln!("{links} links: {d:?}");
        careful_kept(&d);
        if matches!(cargo, Cargo::Crate) {
            let (t, _) = d.let_go.unwrap();
            assert!((11.5..14.0).contains(&t), "{t} s, {d:?}");
            assert!((50.0..60.0).contains(&d.after_5_s), "{d:?}");
        } else {
            // The 1,000 kg jeep: no 360 figure; the pilot's stick is less
            // (0x822BCDC8).
            assert!(d.let_go.unwrap().0 < 25.0, "{d:?}");
        }
    }
}

#[test]
fn a_careful_crate_drop_lets_go_within_2_m() {
    let d = fly(Cargo::Crate, false, 10.0, 60.0);
    careful_kept(&d);
}

#[test]
fn a_careful_vehicle_drop_lets_go_within_2_m() {
    let d = fly(Cargo::Vehicle, false, 69.0, 60.0);
    careful_kept(&d);
}

// Started on the ground with its crate lying beside it, it lifts it and
// delivers it (VzaCon001: the helicopter sat on the ground, lift 1.0).
#[test]
fn a_delivery_from_the_ground_lifts_its_crate() {
    let d = fly(Cargo::Crate, true, 80.0, 0.5);
    careless_kept(&d);
}

#[test]
fn a_delivery_from_the_ground_lifts_its_vehicle() {
    let d = fly(Cargo::Vehicle, false, 69.0, 0.5);
    careful_kept(&d);
}

// Coming in without a heading to face, it was sent no more turns and kept
// the last one, spinning as it came down (without the hold, these starts,
// 20 m from the point, turn 144 to 195 degrees within 7 m of it). Reproduced in
// synthetic starts only: not confirmed as what Brendan saw of the
// VzaCon001 jeep delivery (2026-12-24), whose start is not known.
#[test]
fn a_careful_drop_does_not_spin_over_the_point() {
    let links = crate::winch::Winch::new(&Default::default()).max_links;
    for yaw in [105.0, 120.0, 195.0, 210.0, 225.0] {
        let from = From {
            yaw,
            ahead: 20.0,
            as_the_game: true,
            longest: LONGEST,
        };
        let d = fly_from(from, links, Cargo::Vehicle, false, 0.0, 30.0);
        assert!(d.let_go.is_some(), "{from:?}: {d:?}");
        assert!(d.turned_near < 90.0, "{from:?}: {d:?}");
    }
}

/// Every 15 degrees of starting heading, five distances and two heights,
/// the jeep on its whole cable, flown to m2-alpha's late release: how many
/// starts never let go, how many turned over 90 degrees within 7 m of the
/// point and the most any turned, by distance. It asserts nothing: the
/// figures in docs/fidelity/gaps/helicopter-delivery.md come from it (`cargo test -p m2-engine
/// --release sweep_of_delivery_starts -- --ignored --nocapture`).
#[test]
#[ignore = "a measurement: 480 flights"]
fn sweep_of_delivery_starts() {
    let links = crate::winch::Winch::new(&Default::default()).max_links;
    for careless in [false, true] {
        let (mut all_never, mut all_over, mut all_worst) = (0, 0, 0.0f32);
        for ahead in [20.0, 40.0, 70.0, 150.0, 300.0] {
            let (mut never, mut over, mut worst) = (0, 0, 0.0f32);
            for k in 0..24 {
                for start in [30.0, 60.0] {
                    let from = From {
                        yaw: k as f32 * 15.0,
                        ahead,
                        as_the_game: true,
                        longest: 180.0,
                    };
                    let d = fly_from(from, links, Cargo::Vehicle, careless, 0.0, start);
                    let t = d.let_go.map_or(-1.0, |l| l.0);
                    eprintln!(
                        "start careless {careless} yaw {} ahead {ahead} height {start}: let go {t:.1}, turned {:.0}",
                        from.yaw, d.turned_near
                    );
                    never += u32::from(d.let_go.is_none());
                    over += u32::from(d.turned_near > 90.0);
                    worst = worst.max(d.turned_near);
                }
            }
            eprintln!(
                "sum careless {careless} ahead {ahead}: of 48, never {never}, over 90 {over}, worst {worst:.0}"
            );
            all_never += never;
            all_over += over;
            all_worst = all_worst.max(worst);
        }
        eprintln!(
            "sum careless {careless} all: of 240, never {all_never}, over 90 {all_over}, worst {all_worst:.0}"
        );
    }
}

// A hung vehicle is passed whole by its helicopter's own sweep: its
// chassis and its turret and gun bodies (0x82195E58 puts the whole cargo
// in the cargo's group; a turret is a body of its own here).
#[test]
fn a_hung_vehicle_with_a_turret_is_passed_whole() {
    let mut p = Physics::new();
    let spec = alouette();
    let heli = p.add_vehicle_turned(&spec, Vec3::new(0.0, 60.0, 0.0), Quat::IDENTITY);
    let cable = p.add_cable(heli, Vec3::ZERO, LINK_RADIUS).unwrap();
    p.cable_pay_out(cable, MIN_LINKS_TO_HOOK);
    let hook = p.cable_hook(cable).unwrap();
    let tank = super::tests::gun_tank();
    let top = tank.hull.1.y;
    let v = p.add_vehicle_turned(&tank, hook - Vec3::Y * (top + 0.4), Quat::IDENTITY);
    assert!(p.cable_attach(cable, v, Vec3::Y * top));
    p.step(DT);
    let chassis = |id: VehicleId| p.vehicles[id.0].as_ref().unwrap().controller.chassis;
    let hung = p.hung_from(chassis(heli));
    let own = p.vehicle_bodies(v);
    assert!(own.len() > 1, "the test tank has no turret body: {own:?}");
    assert!(
        own.iter().all(|b| hung.contains(b)),
        "{own:?} not all in {hung:?}"
    );
    // Straight down through it from the helicopter, its sweep meets nothing.
    let at = p.vehicle_transform(heli).unwrap().w_axis.truncate();
    assert_eq!(
        p.cast_box_pilot(
            at,
            Quat::IDENTITY,
            Vec3::splat(0.5),
            Vec3::NEG_Y,
            30.0,
            Some(heli)
        ),
        None
    );
}

// A box that starts a little inside a wall is stopped at once going
// further in, and not at all going out or along it (0x8261CEA8, #1753).
#[test]
fn a_pilots_sweep_is_stopped_only_going_further_in() {
    let mut p = Physics::new();
    let wall = CollisionShape::cuboid(Vec3::new(20.0, 20.0, 5.0));
    let at = Vec3::new(0.0, 0.0, 5.9);
    p.add_static(StaticKey::Object(1), &wall, at, Quat::IDENTITY);
    p.step(DT);
    let sweep =
        |way: Vec3| p.cast_box_pilot(Vec3::ZERO, Quat::IDENTITY, Vec3::ONE, way, 15.0, None);
    let into = sweep(Vec3::Z).expect("the wall it is in");
    assert!(into < 1e-3, "{into}");
    assert!(sweep(Vec3::new(0.0, 1.0, 1.0).normalize()).expect("up and in") < 1e-3);
    assert_eq!(sweep(Vec3::NEG_Z), None);
    assert_eq!(sweep(Vec3::new(0.0, 1.0, -0.1).normalize()), None);
}

// Out of what the sweep's box starts inside (a building's part, a tree)
// nothing stops it but what lies ahead.
#[test]
fn a_pilots_sweep_passes_what_it_starts_inside() {
    let mut p = Physics::new();
    let block = CollisionShape::cuboid(Vec3::splat(5.0));
    p.add_static(StaticKey::Member(1, 2), &block, Vec3::ZERO, Quat::IDENTITY);
    p.add_static(
        StaticKey::Object(3),
        &block,
        Vec3::new(0.0, 0.0, 30.0),
        Quat::IDENTITY,
    );
    p.step(DT);
    let half = Vec3::splat(1.0);
    let hit = p.cast_box_pilot_met(Vec3::ZERO, Quat::IDENTITY, half, Vec3::Z, 50.0, None);
    let (t, what) = hit.expect("the block ahead");
    assert!((t - 24.0).abs() < 0.1, "{t} {what}");
    assert_eq!(what, "Object(3)");
    // Nothing ahead but what it is in: clear.
    assert_eq!(
        p.cast_box_pilot(Vec3::ZERO, Quat::IDENTITY, half, Vec3::NEG_Z, 20.0, None),
        None
    );
}

/// A helicopter (`ai` flying it or the player) climbing for 4 s with
/// its winch half a metre under its belly, its cable starting in a thin
/// slab of ground: its height and its hook's.
fn lift_from_under(ai: bool) -> (f32, Vec3) {
    let mut p = Physics::new();
    p.add_static(
        StaticKey::Cell(1),
        &CollisionShape::cuboid(Vec3::new(100.0, 0.1, 100.0)),
        Vec3::new(0.0, -0.1, 0.0),
        Quat::IDENTITY,
    );
    let spec = alouette();
    let heli = p.add_vehicle_turned(&spec, Vec3::new(0.0, 0.5, 0.0), Quat::IDENTITY);
    p.set_ai_pilot(heli, ai);
    p.start_rotor(heli);
    let cable = p
        .add_cable(heli, Vec3::new(0.0, -0.55, 0.0), LINK_RADIUS)
        .unwrap();
    p.cable_pay_out(cable, MIN_LINKS_TO_HOOK);
    for _ in 0..240 {
        p.pilot_helicopter(
            heli,
            PilotStick {
                lift: 0.3,
                ..PilotStick::default()
            },
        );
        p.step(DT);
    }
    let y = p.vehicle_transform(heli).unwrap().w_axis.y;
    (y, p.cable_hook(cable).unwrap())
}

// An AI's link dragged under the ground rises back up through it
// (invented, #1363: a landed delivery helicopter's hook at the ground left
// its links held under it, its load with them).
#[test]
fn an_ai_helicopters_cable_link_under_the_ground_rises_through_it() {
    let (y, hook) = lift_from_under(true);
    assert!(y > 5.0 && hook.y > 2.0, "held at {y}, hook {hook}");
}

// The player's helicopter and cable keep the ground's ordinary contact:
// the one-way rule is the AI's alone.
#[test]
fn the_players_helicopter_keeps_ordinary_ground_contact() {
    let (y, hook) = lift_from_under(false);
    assert!(hook.y < 0.0, "rose to {y}, hook {hook}");
}

/// The Huey a pickup comes in, `UH1 Transport (PMC)`: its template's mass
/// and its AI's handling. The [`alouette`] here is too light for it: 32
/// links of cable weigh 10 t.
fn huey() -> VehicleSpec {
    let mut spec = alouette();
    spec.hull = (Vec3::new(-8.8, 0.0, -8.9), Vec3::new(8.7, 5.76, 8.4));
    spec.bounds = spec.hull;
    spec.mass = 8000.0;
    spec.tuning.mass = Some(8000.0);
    spec.tuning.flight_ai = Some(FlightTuning {
        climb: 20.0,
        forward: 30.0,
        sideways: 10.0,
        forward_accel: 0.5,
        sideways_accel: 1.0,
        yaw: 2.0,
        yaw_accel: 20.0,
        yaw_damp: 15.0,
        pitch: 0.5,
        pitch_accel: 1.5,
        roll_forward: 0.0,
        roll_side: 0.0,
        roll_accel: 1.0,
        low_speed_yaw: 1.5,
        low_speed: 0.0,
        high_speed_yaw_loss: 0.0,
        bank_speed: 0.0,
        roll_bank: 0.0,
        bank_yaw: 0.0,
        no_input_inertia: 0.0,
    });
    spec
}

/// Flies a pickup (`HeliPickup`, 0x822AFF88) of a 900 kg crate standing
/// 150 m off, its winch paid out as it goes and its magnet looking by
/// [`crate::winch::magnet`]: when the magnet took it, when the pilot was
/// done, and how far over the ground the crate was then.
fn pick_up(start: Vec3, stands: Vec3) -> (Option<f32>, Option<(f32, f32)>) {
    use crate::heli_pilot::PickUp;
    use crate::winch::{Magnet, MagnetCandidate, Winch, WinchParams, WinchState, magnet};
    let mut p = Physics::new();
    p.add_static(
        StaticKey::Cell(1),
        &CollisionShape::cuboid(Vec3::new(500.0, 5.0, 500.0)),
        Vec3::new(0.0, -5.0, 0.0),
        Quat::IDENTITY,
    );
    let half = Vec3::new(0.6, 0.5, 0.6);
    let middle = stands + Vec3::Y * half.y;
    let key = StaticKey::Entity(7);
    p.add_static(key, &CollisionShape::cuboid(half), middle, Quat::IDENTITY);
    p.step(DT);
    let spec = huey();
    let heli = p.add_vehicle_turned(&spec, start, Quat::IDENTITY);
    p.set_ai_pilot(heli, true);
    p.start_rotor(heli);
    let mut pilot = HeliPilot::new(spec.tuning.pilot.unwrap(), &spec.tuning.flight_ai.unwrap());
    let (lo, hi) = spec.hull;
    let size = (hi.y - lo.y, (hi.x - lo.x).max(hi.z - lo.z));
    let params = WinchParams::default();
    let mut winch = Winch::new(&params);
    winch.state = WinchState::Deployed;
    let cable = p.add_cable(heli, Vec3::ZERO, LINK_RADIUS).unwrap();
    let mut held: Option<(f32, DebrisId)> = None;
    for i in 0..(LONGEST / DT) as usize {
        let t = i as f32 * DT;
        let out = winch.step_state(DT).add;
        if out > 0 {
            p.cable_pay_out(cable, out);
        }
        let m = p.vehicle_transform(heli).unwrap();
        let (_, turn, at) = m.to_scale_rotation_translation();
        let v = p.vehicle_velocity(heli);
        let hook = p.cable_hook(cable);
        if let (None, Some(hook)) = (held, hook) {
            let top = middle + Vec3::Y * half.y;
            let candidate = MagnetCandidate {
                id: 0,
                at: top,
                near: top.distance(hook) <= params.magnet_radius * crate::winch::MAGNET_SEARCH,
                eligible: true,
            };
            let radius = params.magnet_radius;
            let found = magnet(&winch, t, radius, hook, at, &[candidate]);
            if matches!(found, Some(Magnet::Takes(..))) {
                let piece = LoosePiece::block(None, Vec3::ZERO, half, 2000.0);
                let d = p.add_prop_body(&piece, Mat4::from_translation(middle), false);
                assert!(p.cable_attach_debris(cable, d, Vec3::Y * half.y));
                p.remove_static(key);
                winch.cargo = true;
                held = Some((t, d));
            }
        }
        let load_at = held.map(|(_, d)| p.debris_place(d).unwrap().w_axis.truncate());
        pilot.load = load_at.map(|at| Slung {
            at,
            below: crate::heli_pilot::slung_below(params.length, half * 2.0),
            under: true,
            velocity: v,
            mass: 2000.0,
        });
        pilot.cable = hook.filter(|_| held.is_none()).map(|h| (h, params.length));
        pilot.airborne = p.helicopter_airborne(heli).unwrap_or(true);
        let ground = p.ground_under(heli, at);
        pilot.sense(at, turn, v, ground, DT);
        let (stick, how) = {
            let mut sight = Sight {
                physics: &p,
                own: heli,
                trees: None,
            };
            let holding = held.map(|_| true);
            let half_wide = size.1 * 0.5;
            pilot.pick_up(
                middle,
                params.length,
                holding,
                half_wide,
                size,
                &mut sight,
                DT,
            )
        };
        if how == PickUp::Done {
            return (held.map(|h| h.0), load_at.map(|at| (t, at.y - half.y)));
        }
        p.pilot_helicopter(heli, stick);
        p.step(DT);
    }
    (held.map(|h| h.0), None)
}

// Sent for a crate, it brings its hook down on it, the magnet takes it
// and it climbs off with it. With nothing on its winch a delivery flies
// on past (JetCon001's bunker busters, 2026-12-15).
#[test]
fn a_pickup_takes_what_it_came_for_up() {
    for (start, stands) in [
        (Vec3::new(0.0, 60.0, 0.0), Vec3::new(0.0, 0.0, 150.0)),
        (Vec3::new(0.0, 60.0, 0.0), Vec3::new(-100.0, 0.0, -60.0)),
        (Vec3::new(0.0, 12.0, 0.0), Vec3::new(20.0, 0.0, 30.0)),
    ] {
        let (held, done) = pick_up(start, stands);
        let (t, up) = done.unwrap_or_else(|| panic!("to {stands}: held {held:?}, never done"));
        assert!(t < 60.0 && up > 3.0, "to {stands}: {t} s, {up} m up");
    }
}

/// A Huey brings a 5 t load 2.3 m tall on its whole cable, its winch half
/// a metre under it, from `start` to a point 150 m ahead on flat ground, as
/// m2-alpha flies it ([`crate::heli_pilot::hangs_steady`],
/// [`crate::heli_pilot::slung_below`]): when it let go, s, and whether the
/// load hung steady then.
fn tall_drop(start: Vec3) -> Option<(f32, bool)> {
    use crate::winch::{Winch, WinchParams};
    let mut p = Physics::new();
    p.add_static(
        StaticKey::Cell(1),
        &CollisionShape::cuboid(Vec3::new(500.0, 5.0, 500.0)),
        Vec3::new(0.0, -5.0, 150.0),
        Quat::IDENTITY,
    );
    p.step(DT);
    let spec = huey();
    let heli = p.add_vehicle_turned(&spec, start, Quat::IDENTITY);
    p.set_ai_pilot(heli, true);
    p.start_rotor(heli);
    let mut pilot = HeliPilot::new(spec.tuning.pilot.unwrap(), &spec.tuning.flight_ai.unwrap());
    let (lo, hi) = spec.hull;
    let size = (hi.y - lo.y, (hi.x - lo.x).max(hi.z - lo.z));
    let params = WinchParams::default();
    let bone = Vec3::new(0.0, -0.5, 0.0);
    let cable = p.add_cable(heli, bone, LINK_RADIUS).unwrap();
    p.cable_pay_out(cable, Winch::new(&params).max_links);
    let hook = p.cable_hook(cable).unwrap();
    let half = Vec3::new(0.5, 1.15, 0.5);
    let piece = LoosePiece::block(None, Vec3::ZERO, half, 5000.0);
    let at = hook - Vec3::Y * (half.y + 0.1);
    let load = p.add_prop_body(&piece, Mat4::from_translation(at), false);
    assert!(p.cable_attach_debris(cable, load, Vec3::Y * half.y));
    for _ in 0..30 {
        p.step(DT);
    }
    let target = Vec3::new(0.0, 0.0, 150.0);
    for i in 0..(LONGEST / DT) as usize {
        let m = p.vehicle_transform(heli).unwrap();
        let (_, turn, at) = m.to_scale_rotation_translation();
        let v = p.vehicle_velocity(heli);
        let load_at = p.debris_place(load).unwrap().w_axis.truncate();
        let going = p.debris_velocity(load).unwrap().0;
        let winch = m.transform_point3(bone);
        let under = hangs_steady(load_at, winch, going, v);
        pilot.load = Some(Slung {
            at: load_at,
            below: slung_below(params.length, half * 2.0),
            under,
            velocity: v,
            mass: 5000.0,
        });
        pilot.winch = Some(winch);
        pilot.airborne = p.helicopter_airborne(heli).unwrap_or(true);
        let ground = p.ground_under(heli, at);
        pilot.sense(at, turn, v, ground, DT);
        let (stick, gone) = {
            let mut sight = Sight {
                physics: &p,
                own: heli,
                trees: None,
            };
            pilot.deliver(target, 0.5, false, size.1 * 0.5, size, &mut sight, DT)
        };
        if gone {
            return Some((i as f32 * DT, under));
        }
        p.pilot_helicopter(heli, stick);
        p.step(DT);
    }
    None
}

// A tall load grounds before the drop height and drags behind the winch,
// never steady again: it is let go once it has been held so long (invented,
// `UNSTEADY_HOLD`). Without that bound it is never let go here.
#[test]
fn a_careful_drop_of_a_load_that_never_hangs_steady_still_lets_go() {
    // Two of twelve approaches from 100 m round the point that stall.
    for i in [6, 10] {
        let a = i as f32 * std::f32::consts::FRAC_PI_6;
        let height = 35.0 + 7.0 * (i % 4) as f32;
        let start = Vec3::new(a.sin() * 100.0, height, 150.0 - a.cos() * 100.0);
        let (t, under) = tall_drop(start).unwrap_or_else(|| panic!("from {start}: never let go"));
        assert!(!under, "from {start}: the load hung steady at {t} s");
        assert!(t < 30.0, "from {start}: {t} s");
    }
}

/// A stand-in for VzaCon001's AMX30: 32 t, a turret and a gun on bodies of
/// their own, no wheels (it only hangs).
fn slung_tank() -> VehicleSpec {
    let hull = (Vec3::new(-1.5, 0.3, -3.3), Vec3::new(1.5, 1.6, 3.3));
    VehicleSpec {
        wheels: Vec::new(),
        bounds: hull,
        hull,
        mass: 32_000.0,
        ..super::tests::gun_tank()
    }
}

/// Vehicle `id`'s hull, turret and gun bodies.
fn parts(p: &Physics, id: VehicleId) -> [r::RigidBodyHandle; 3] {
    let v = p.vehicles[id.0].as_ref().unwrap();
    let h = v.hinge.as_ref().unwrap();
    [v.controller.chassis, h.body, h.gun.as_ref().unwrap().body]
}

// The 360 moves all of an object's bodies by what its main one was moved
// (0x82181D78).
#[test]
fn a_tank_put_somewhere_takes_its_turret_and_gun_along() {
    let mut p = Physics::new();
    let id = p.add_vehicle(&slung_tank(), Vec3::Y * 50.0, 0.3);
    for _ in 0..30 {
        p.turn_turret(id, 0.5);
        p.step(DT);
    }
    let on_hull = |p: &Physics| {
        let [hull, turret, gun] = parts(p, id).map(|b| *p.world.bodies[b].position());
        [hull.inv_mul(&turret), hull.inv_mul(&gun)]
    };
    let was = on_hull(&p);
    let to = Quat::from_rotation_y(2.0) * Quat::from_rotation_z(0.4);
    p.place_vehicle(id, Vec3::new(30.0, 80.0, -20.0), to);
    for (was, now) in was.iter().zip(on_hull(&p)) {
        let off = vec3(was.translation).distance(vec3(now.translation));
        assert!(off < 1e-3, "{off} m off its place");
        let turned = was.rotation.inverse() * now.rotation;
        assert!(turned.w.abs() > 0.99999, "turned: {turned:?}");
    }
    for b in parts(&p, id) {
        assert_eq!(vec3(p.world.bodies[b].linvel()), Vec3::ZERO);
    }
}

/// `spec` falling free with its hull 1.8 m over its turret and gun, as
/// what it is or a wreck: the fastest its hull goes in half a second, m/s.
fn falls_round_its_gun(spec: &VehicleSpec, wrecked: bool) -> f32 {
    let mut p = Physics::new();
    let id = p.add_vehicle(spec, Vec3::Y * 500.0, 0.0);
    if wrecked {
        p.wreck_vehicle(id);
    }
    let hull = parts(&p, id)[0];
    let up = pose(Vec3::Y * 501.8, Quat::IDENTITY);
    p.world.bodies.get_mut(hull).unwrap().set_position(up, true);
    let mut most = 0.0f32;
    for _ in 0..30 {
        p.step(DT);
        most = most.max(p.vehicle_velocity(id).length());
    }
    most
}

// One object's bodies never meet (0x824CD1A0). Met, a gun inside the hull
// pushed the falling tank to 86 m/s in half a second.
#[test]
fn a_gun_inside_its_own_hull_does_not_drive_the_tank() {
    let v = falls_round_its_gun(&slung_tank(), false);
    assert!(v < 7.0, "{v} m/s");
}

// Nor once it is a wreck, on its wrecked chassis's shapes: an object keeps
// its groups through rebuilds (0x8216C428).
#[test]
fn a_gun_inside_its_own_wreck_does_not_drive_it() {
    let (lo, hi) = slung_tank().hull;
    let corner = |i: i32| {
        let pick = |bit: i32, lo: f32, hi: f32| if i & bit == 0 { lo } else { hi };
        Vec3::new(
            pick(1, lo.x, hi.x),
            pick(2, lo.y, hi.y),
            pick(4, lo.z, hi.z),
        )
    };
    let spec = VehicleSpec {
        wreck: Some(crate::vehicle::WreckBody {
            shapes: vec![(0..8).map(corner).collect()].into(),
            material: BodyMaterial::COMMON,
        }),
        ..slung_tank()
    };
    let v = falls_round_its_gun(&spec, true);
    assert!(v < 7.0, "{v} m/s");
}
