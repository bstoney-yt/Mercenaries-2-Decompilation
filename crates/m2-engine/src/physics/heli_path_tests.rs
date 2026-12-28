//! A helicopter sent along a path ([`crate::heli_path`]), flown through
//! [`Physics`] over plain ground as m2-alpha flies it. The helicopter is
//! the deliveries' stand-in ([`super::delivery_tests::alouette`]); no game
//! data is read.

use super::delivery_tests::alouette;
use super::*;
use crate::heli_path::{AtEnd, HeliPath, Leg, Progress};
use crate::heli_pilot::{HeliPilot, Sight};

const DT: f32 = 1.0 / 60.0;

/// A path with a bend in it, 40 m up.
const BENT: [Vec3; 4] = [
    Vec3::new(0.0, 40.0, 60.0),
    Vec3::new(0.0, 40.0, 160.0),
    Vec3::new(60.0, 45.0, 240.0),
    Vec3::new(160.0, 45.0, 240.0),
];

/// How a flight went.
#[derive(Debug, Default)]
struct Flown {
    /// The tasks it was at, in turn.
    legs: Vec<Leg>,
    /// Where it was as each began.
    from: Vec<Vec3>,
    end: Option<(f32, Progress)>,
    /// Where it was each step along the path.
    along: Vec<Vec3>,
    fastest: f32,
}

/// Flies `path` from `start` for up to `longest` s; `pinned`: something
/// holds it where it is.
fn fly(mut path: HeliPath, start: Vec3, longest: f32, pinned: bool) -> Flown {
    let mut p = Physics::new();
    p.add_static(
        StaticKey::Cell(1),
        &CollisionShape::cuboid(Vec3::new(900.0, 5.0, 900.0)),
        Vec3::new(0.0, -5.0, 0.0),
        Quat::IDENTITY,
    );
    p.step(DT);
    let spec = alouette();
    let heli = p.add_vehicle_turned(&spec, start, Quat::IDENTITY);
    let grounded = start.y < 1.0;
    p.set_ai_pilot(heli, true);
    p.start_rotor(heli);
    let mut pilot = HeliPilot::new(spec.tuning.pilot.unwrap(), &spec.tuning.flight_ai.unwrap());
    let mut out = Flown::default();
    for i in 0..(longest / DT) as usize {
        let m = p.vehicle_transform(heli).unwrap();
        let (_, turn, at) = m.to_scale_rotation_translation();
        let (at, v) = if pinned {
            (start, Vec3::ZERO)
        } else {
            (at, p.vehicle_velocity(heli))
        };
        pilot.airborne = p.helicopter_airborne(heli).unwrap_or(true);
        let ground = p.ground_under(heli, at);
        pilot.sense(at, turn, v, ground, DT);
        let (stick, now) = {
            let mut sight = Sight {
                physics: &p,
                own: heli,
                trees: None,
            };
            path.think(&mut pilot, spec.hull, grounded && i == 0, &mut sight, DT)
        };
        if out.legs.last() != Some(&path.leg()) {
            out.legs.push(path.leg());
            out.from.push(at);
        }
        if path.leg() == Leg::Along {
            out.along.push(at);
            out.fastest = out.fastest.max(v.with_y(0.0).length());
        }
        if now != Progress::Flying {
            out.end = Some((i as f32 * DT, now));
            return out;
        }
        p.pilot_helicopter(heli, stick);
        p.step(DT);
    }
    out
}

fn nearest(way: &[Vec3], to: Vec3) -> f32 {
    way.iter()
        .map(|p| p.distance(to))
        .fold(f32::INFINITY, f32::min)
}

/// In the air: to the path's start first, within 2 m across, then along
/// it, at the goal's haste, to its end; no point of it is cut by more than
/// the helicopter's own size.
#[test]
fn it_flies_to_the_paths_start_and_along_it_to_the_end() {
    let path = HeliPath::new(&BENT, &BENT, AtEnd::Done, Some(1.0), 0.0).unwrap();
    let f = fly(path, Vec3::new(-50.0, 40.0, 0.0), 60.0, false);
    assert_eq!(f.legs, [Leg::ToStart, Leg::Along], "{:?}", f.end);
    assert!((f.from[1] - BENT[0]).with_y(0.0).length() < 2.5);
    let (t, how) = f.end.expect("it never got there");
    assert_eq!(how, Progress::Done, "{t}");
    for p in &BENT {
        let off = nearest(&f.along, *p);
        assert!(off < 15.0, "{off} m from {p}");
    }
    assert!(f.along.last().unwrap().distance(BENT[3]) < 15.0);
    assert!(f.fastest > 20.0, "{}", f.fastest);
}

/// Standing on the ground it takes off first, 10 m up before it goes.
#[test]
fn on_the_ground_it_takes_off_first() {
    let path = HeliPath::new(&BENT, &BENT, AtEnd::Done, Some(1.0), 0.0).unwrap();
    let f = fly(path, Vec3::new(0.0, 0.1, 0.0), 60.0, false);
    assert_eq!(f.legs, [Leg::TakeOff, Leg::ToStart, Leg::Along]);
    assert!(f.from[1].y >= 9.0, "{}", f.from[1]);
    assert_eq!(f.end.map(|e| e.1), Some(Progress::Done));
}

/// The goal's `Haste` is a share of 50 m/s, 0.4 (20 m/s) without one.
#[test]
fn without_haste_it_goes_slower() {
    let straight = [Vec3::new(0.0, 40.0, 10.0), Vec3::new(0.0, 40.0, 400.0)];
    let run = |haste| {
        let path = HeliPath::new(&straight, &straight, AtEnd::Done, haste, 0.0).unwrap();
        fly(path, Vec3::new(0.0, 40.0, 0.0), 60.0, false).fastest
    };
    let (flat_out, unhurried) = (run(Some(1.0)), run(None));
    assert!(unhurried < 23.0, "{unhurried}");
    assert!(flat_out > unhurried + 4.0, "{flat_out} {unhurried}");
}

/// A `Loop` goes back to the path's first point, a `Bounce` back along it;
/// neither ends.
#[test]
fn a_loop_and_a_bounce_go_on() {
    let out = [
        Vec3::new(0.0, 40.0, 10.0),
        Vec3::new(0.0, 40.0, 110.0),
        Vec3::new(80.0, 40.0, 110.0),
    ];
    for at_end in [AtEnd::Loop, AtEnd::Bounce] {
        let path = HeliPath::new(&out, &out, at_end, Some(0.5), 0.0).unwrap();
        let f = fly(path, Vec3::new(0.0, 40.0, 0.0), 45.0, false);
        assert_eq!(f.end, None, "{at_end:?}");
        let last = (f.along.iter())
            .position(|p| p.distance(out[2]) < 15.0)
            .expect("it never got to the end");
        let after = &f.along[last..];
        let first = (after.iter())
            .position(|p| p.distance(out[0]) < 15.0)
            .expect("it never came back");
        let corner = nearest(&after[..first], out[1]);
        // Straight across for a loop, round the corner for a bounce.
        assert_eq!(corner < 20.0, at_end == AtEnd::Bounce, "{corner}");
    }
}

/// Not getting on for longer than its `Timeout`, it fails; without one it
/// keeps at it.
#[test]
fn it_fails_only_past_the_goals_timeout() {
    let run = |timeout| {
        let path = HeliPath::new(&BENT, &BENT, AtEnd::Done, Some(1.0), timeout).unwrap();
        fly(path, BENT[0], 15.0, true).end
    };
    let (t, how) = run(5.0).expect("it never gave up");
    assert_eq!(how, Progress::Failed);
    assert!((4.9..8.0).contains(&t), "{t}");
    assert_eq!(run(0.0), None);
}
