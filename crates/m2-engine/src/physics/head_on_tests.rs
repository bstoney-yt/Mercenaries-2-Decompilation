//! Two cars meeting head on, beside hits measured in the original (Xenia,
//! 2026-12-26, docs/fidelity/gaps/head-on-crashes.md). The cars are made up.
use super::tests::car;
use super::*;
use crate::tuning::EngineTuning;
use crate::vehicle::VehicleSpec;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

const DT: f32 = 1.0 / 60.0;
/// Where in a step two cars first touch decides much, so every hit is run
/// from this many starts, a share of a step's way further apart each.
const STARTS: usize = 12;

/// The points of a hull `half` wide each way with this side (height, along).
fn hull(half: f32, side: &[(f32, f32)]) -> Vec<Vec3> {
    [-half, half]
        .into_iter()
        .flat_map(|x| side.iter().map(move |&(y, z)| Vec3::new(x, y, z)))
        .collect()
}

/// A car this long, with the engine every driven car but the player's gets
/// (docs/fidelity/vehicle-physics.md, EngineTorque 300).
fn made_up(length: f32, mass: f32, shapes: Vec<Vec<Vec3>>) -> VehicleSpec {
    let mut s = car();
    let end = length / 2.0;
    for (i, w) in s.wheels.iter_mut().enumerate() {
        w.centre.z = if i < 2 { end } else { -end } * 0.62;
    }
    s.bounds = (Vec3::new(-0.9, 0.0, -end), Vec3::new(0.9, 1.5, end));
    s.hull = s.bounds;
    s.mass = mass;
    s.shapes = shapes.into();
    s.tuning.engine = Some(EngineTuning {
        torque: 300.0,
        primary: 5.0,
        gears: [2.0, 1.4, 1.0, 0.6, 0.4],
        ..EngineTuning::DEFAULT
    });
    s.tuning.tyres = Some(Tyres::DEFAULT);
    s.tuning.springs = Some(Springs::DEFAULT);
    s
}

/// A short car with a flat nose, a longer one with a low sloped one, and one
/// whose only hull slopes from the bonnet to the roof, the worst.
fn cars() -> [(&'static str, VehicleSpec); 3] {
    let body = [(0.4, -1.95), (0.4, 1.95), (0.95, 1.95), (1.0, -1.95)];
    let screen = [(1.0, -1.7), (1.0, 0.7), (1.5, 0.5), (1.5, -1.6)];
    let low = [
        (0.3, -2.35),
        (0.3, 2.35),
        (0.65, 2.35),
        (0.9, 1.0),
        (0.9, -2.35),
    ];
    let cab = [(0.9, -2.0), (0.9, 1.0), (1.4, 0.3), (1.4, -1.4)];
    let whole = [
        (0.4, -2.2),
        (0.4, 2.2),
        (0.7, -2.2),
        (0.7, 2.2),
        (1.3, -2.0),
        (1.3, 0.5),
    ];
    let jeep = vec![hull(0.8, &body), hull(0.7, &screen)];
    let traffic = vec![hull(0.85, &low), hull(0.75, &cab)];
    [
        ("flat nose", made_up(3.9, 1000.0, jeep)),
        ("low nose", made_up(4.7, 1050.0, traffic)),
        (
            "one sloped hull",
            made_up(4.4, 1400.0, vec![hull(0.9, &whole)]),
        ),
    ]
}

/// How two cars meet: their speeds (m/s), whether both hold the throttle
/// wide open, how far the second is off line (m), how far it is turned from
/// the first and how far its nose is up (degrees).
#[derive(Clone, Copy, Debug)]
struct Way {
    speeds: [f32; 2],
    held: bool,
    aside: f32,
    turn: f32,
    nose: f32,
}

/// Straight at each other, closing at `v`.
fn square(v: f32, held: bool) -> Way {
    Way {
        speeds: [v / 2.0; 2],
        held,
        aside: 0.0,
        turn: 180.0,
        nose: 0.0,
    }
}

/// A flat floor and the two cars on it, settled and set going.
fn sent(spec: &VehicleSpec, way: Way, start: usize, off: bool) -> (Physics, [VehicleId; 2]) {
    let mut p = Physics::new();
    p.head_ons.off = off;
    let h = 800.0;
    let v = [(-h, -h), (h, -h), (h, h), (-h, h)].map(|(x, z)| Vec3::new(x, 0.0, z));
    let shape = CollisionShape::mesh(&v, &[[0, 1, 2], [0, 2, 3]]).unwrap();
    p.add_static(StaticKey::Cell(1), &shape, Vec3::ZERO, Quat::IDENTITY);
    let on = start as f32 * way.speeds.iter().sum::<f32>() * DT / STARTS as f32;
    let turn = way.turn.to_radians();
    let a = p.add_vehicle(spec, Vec3::new(0.0, 0.1, 0.0), 0.0);
    let b = p.add_vehicle(spec, Vec3::new(way.aside, 0.1, 15.0 + on), turn);
    for _ in 0..90 {
        p.step(DT);
    }
    if way.nose != 0.0 {
        // Up on its rear wheels, a step or two before they meet.
        let (_, q, at) = p
            .vehicle_transform(b)
            .unwrap()
            .to_scale_rotation_translation();
        let up = way.nose.to_radians();
        let y = at.y + spec.wheels[2].centre.z.abs() * up.sin();
        p.place_vehicle(
            b,
            Vec3::new(at.x, y, 6.5 + on),
            q * Quat::from_rotation_x(-up),
        );
    }
    p.set_vehicle_velocity(a, Vec3::Z * way.speeds[0]);
    let ahead = Quat::from_rotation_y(turn) * Vec3::Z;
    p.set_vehicle_velocity(b, ahead * way.speeds[1]);
    (p, [a, b])
}

/// The most either car rose (m) in the 4 s after they touched, from where it
/// was the step before.
fn rise(spec: &VehicleSpec, way: Way, start: usize, off: bool) -> f32 {
    let (mut p, ids) = sent(spec, way, start, off);
    let heights = |p: &Physics| ids.map(|id| p.vehicle_transform(id).unwrap().w_axis.y);
    let (mut before, mut rose, mut left) = (heights(&p), 0.0f32, None);
    for _ in 0..500 {
        for id in ids {
            let throttle = if way.held { 1.0 } else { 0.0 };
            p.drive(
                id,
                VehicleControls {
                    throttle,
                    ..Default::default()
                },
            );
        }
        p.step(DT);
        let now = heights(&p);
        if left.is_none() && !p.vehicle_bumps(ids[0]).is_empty() {
            left = Some(240);
        }
        match &mut left {
            None => before = now,
            Some(0) => return rose,
            Some(n) => {
                *n -= 1;
                rose = rose.max(now[0] - before[0]).max(now[1] - before[1]);
            }
        }
    }
    panic!("they never met: {way:?} from {start}");
}

/// Each hit's rises over all starts, lowest first, run side by side.
fn rises(hits: &[(&VehicleSpec, Way, bool)]) -> Vec<Vec<f32>> {
    let next = AtomicUsize::new(0);
    let out = Mutex::new(vec![vec![0.0; STARTS]; hits.len()]);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let k = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&(spec, way, off)) = hits.get(k / STARTS) else {
                        break;
                    };
                    let r = rise(spec, way, k % STARTS, off);
                    out.lock().unwrap()[k / STARTS][k % STARTS] = r;
                }
            });
        }
    });
    let mut out = out.into_inner().unwrap();
    for r in &mut out {
        r.sort_by(f32::total_cmp);
    }
    out
}

/// That no start of any of `ways` lifts any car `most` metres.
fn stay_under(most: f32, ways: &[Way]) {
    let cars = cars();
    let hits: Vec<_> = (cars.iter())
        .flat_map(|(_, spec)| ways.iter().map(move |&w| (spec, w, false)))
        .collect();
    for (i, r) in rises(&hits).iter().enumerate() {
        let (name, _) = cars[i / ways.len()];
        let top = r[STARTS - 1];
        assert!(top < most, "{name}, {:?}: rose {top} m", hits[i].1);
    }
}

// The original's rose 0.06 to 0.65 m at 16 to 35 m/s (but once 2.4 m, at 25).
#[test]
fn level_square_hits_up_to_37_stay_down() {
    stay_under(1.0, &[18.0, 25.0, 35.0, 37.0].map(|v| square(v, false)));
}

// The original's rose 0.09 to 0.80 m at 31 to 37 m/s.
#[test]
fn level_square_hits_up_to_37_stay_down_with_the_throttles_held() {
    stay_under(1.0, &[18.0, 25.0, 35.0, 37.0].map(|v| square(v, true)));
}

// The original's rose 0.04 to 0.79 m.
#[test]
fn hits_off_line_up_to_37_stay_down() {
    let ways = [18.0, 35.0].map(|v| {
        [0.4, 0.9, 1.6].map(|aside| Way {
            aside,
            ..square(v, false)
        })
    });
    stay_under(1.0, ways.as_flattened());
}

// The original's were all thrown from 45 m/s: 4 to 26 m.
#[test]
fn hits_at_49_and_69_still_throw_a_car() {
    let cars = cars();
    let (_, sloped) = &cars[2];
    let ways = [
        square(49.0, false),
        square(49.0, true),
        square(69.0, false),
        square(69.0, true),
    ];
    for (r, way) in rises(&ways.map(|w| (sloped, w, false))).iter().zip(ways) {
        assert!(r[STARTS - 1] > 10.0, "{way:?}: {r:?}");
    }
}

// Coasting, neither the rule nor the wheels change a hit too fast for it, nor
// one with a nose up or into a parked car at 35: the same to the last bit.
#[test]
fn faster_hits_noses_up_and_rams_are_as_they_were() {
    let cars = cars();
    let parked = |turn| Way {
        speeds: [35.0, 0.0],
        turn,
        ..square(0.0, false)
    };
    let nose = |nose| Way {
        nose,
        ..square(35.0, false)
    };
    let overtaken = Way {
        speeds: [35.0, 10.0],
        turn: 0.0,
        ..square(0.0, false)
    };
    let ways = [nose(8.0), nose(16.0), parked(180.0), parked(0.0), overtaken];
    let mut hits = Vec::new();
    for (_, spec) in &cars {
        for way in ways {
            hits.extend([(spec, way, false), (spec, way, true)]);
        }
    }
    for (pair, hit) in rises(&hits).chunks(2).zip(hits.chunks(2)) {
        assert_eq!(pair[0], pair[1], "{:?}", hit[0].1);
    }
    let into_the_side = |off| (&cars[0].1, parked(90.0), off);
    let side = rises(&[into_the_side(false), into_the_side(true)]);
    assert!(
        side[0][STARTS - 1] <= side[1][STARTS - 1],
        "in the side: {side:?}"
    );
}

#[test]
fn only_two_level_cars_driving_at_each_other_meet_head_on() {
    let (_, spec) = &cars()[0];
    let marked = |way: Way| {
        let (mut p, _) = sent(spec, way, 0, false);
        (0..90).any(|_| {
            p.step(DT);
            !p.head_ons.pairs.is_empty()
        })
    };
    assert!(marked(square(35.0, false)));
    assert!(!marked(square(49.0, false)), "too fast");
    assert!(!marked(square(9.0, false)), "too slow");
    let way = square(35.0, false);
    assert!(!marked(Way { nose: 8.0, ..way }), "a nose up");
    assert!(!marked(Way { turn: 90.0, ..way }), "across");
    let parked = Way {
        speeds: [35.0, 0.0],
        ..way
    };
    assert!(!marked(parked), "a parked car");
}

// Two cars a lane apart, one over a ridge: as without the rule.
#[test]
fn a_ridge_is_driven_over_as_it_was_beside_an_oncoming_car() {
    let (_, spec) = &cars()[0];
    let run = |off: bool| {
        let way = Way {
            aside: 4.0,
            ..square(36.0, false)
        };
        let (mut p, ids) = sent(spec, way, 0, off);
        let v = [(0.0, 8.0), (0.5, 11.0), (0.0, 14.0)];
        let v: Vec<Vec3> = (v.iter())
            .flat_map(|&(y, z)| [-1.8, 1.8].map(|x| Vec3::new(x, y, z)))
            .collect();
        let faces = [[0, 2, 1], [1, 2, 3], [2, 4, 3], [3, 4, 5]];
        let ridge = CollisionShape::mesh(&v, &faces).unwrap();
        p.add_static(StaticKey::Cell(2), &ridge, Vec3::ZERO, Quat::IDENTITY);
        let mut path = Vec::new();
        for _ in 0..120 {
            p.step(DT);
            path.push(ids.map(|id| p.vehicle_transform(id).unwrap()));
        }
        path
    };
    let path = run(false);
    let top = path.iter().map(|p| p[0].w_axis.y).fold(0.0, f32::max);
    assert!(top > 0.4, "it went over the ridge: {top}");
    assert_eq!(path, run(true));
}

// What each takes of a crash goes by the closing speed along the contact's
// normal (0x82162BB8): head on, nearly all of it.
#[test]
fn a_head_on_is_felt_at_its_closing_speed() {
    for (name, spec) in &cars() {
        for start in 0..STARTS {
            let (mut p, [a, b]) = sent(spec, square(35.0, false), start, false);
            let felt = (0..90).find_map(|_| {
                p.step(DT);
                let (_, _, normal) = *p.vehicle_bumps(a).first()?;
                let closing = p.vehicle_velocity_before(a) - p.vehicle_velocity_before(b);
                Some(closing.dot(normal).abs())
            });
            let felt = felt.expect("they never met");
            assert!(felt > 30.0, "{name} from {start}: felt at {felt} m/s");
        }
    }
}

// From the 360 code (0x8260B550): a ray that starts inside a hull doesn't hit
// it. Rapier's did, which pushed the car up from the other's side.
#[test]
fn a_wheel_inside_another_car_does_not_stand_on_it() {
    let (_, spec) = &cars()[0];
    let up = |off: bool| {
        let (mut p, [a, b]) = sent(spec, square(0.0, false), 0, off);
        // Its left wheels 0.2 m into the other's side.
        let at = p.vehicle_transform(b).unwrap().w_axis;
        let wheel = (spec.wheels.iter()).fold(0.0f32, |x, w| x.max(w.centre.x.abs()));
        let beside = Vec3::new(at.x + 0.8 + wheel - 0.2, at.y, at.z);
        p.place_vehicle(a, beside, Quat::IDENTITY);
        p.step(DT);
        let stood = |p: &Physics| {
            let v = p.vehicles[a.0].as_ref().unwrap();
            let other = p.vehicles[b.0].as_ref().unwrap().controller.chassis;
            (v.controller.wheels().iter())
                .filter_map(|w| w.raycast_info().ground_object)
                .filter(|&c| p.world.colliders[c].parent() == Some(other))
                .count()
        };
        stood(&p)
    };
    assert_eq!(up(true), 2, "as rapier has it");
    assert_eq!(up(false), 0);
}

#[test]
fn a_hit_on_a_hill_is_levelled_along_the_hill() {
    let (sin, cos) = 15f32.to_radians().sin_cos();
    let up = Vec3::new(0.0, cos, -sin);
    let along = Vec3::new(0.0, sin, cos);
    assert!((up_from_ground(up, up) - up).length() < 1e-6);
    // 4.4 m apart up the hill is 1.1 m of height, and none is on top.
    let way = level_push(up * 0.9 + along * 0.44, along * 4.4, up).unwrap();
    assert!((way - along).length() < 1e-5, "{way}");
    // One on its side says nothing of the ground.
    assert_eq!(up_from_ground(up, Vec3::X), Vec3::Y);
}

#[test]
fn cars_push_level_unless_one_is_on_top() {
    // Deep in each other, a sloped hull's push is mostly up: along the line
    // between them instead.
    let up = Vec3::new(0.0, 0.94, 0.33).normalize();
    let way = level_push(up, Vec3::new(0.0, 0.2, 3.0), Vec3::Y);
    assert_eq!(way, Some(Vec3::Z));
    // A side's push keeps its own level way.
    let side = Vec3::new(0.8, 0.6, 0.0);
    let way = level_push(side, Vec3::new(1.6, 0.0, 3.0), Vec3::Y);
    assert_eq!(way, Some(Vec3::X));
    // One on top of the other: left as it is.
    assert_eq!(level_push(Vec3::Y, Vec3::new(0.0, 1.2, 0.5), Vec3::Y), None);
    assert_eq!(level_push(Vec3::Y, Vec3::new(0.0, 0.6, 0.2), Vec3::Y), None);
}

/// The port's side of the table in docs/fidelity/gaps/head-on-crashes.md:
/// for each hit, without the fix and with it, the starts of twelve that lift
/// a car over 1 m, the middle rise and the most.
#[test]
#[ignore = "prints a table"]
fn table() {
    let cars = cars();
    let mut hits = Vec::new();
    for (name, spec) in &cars {
        for v in [18.0, 25.0, 35.0, 37.0, 41.0, 45.0, 49.0, 69.0] {
            let way = square(v, false);
            let into = |turn| Way {
                speeds: [v, 0.0],
                turn,
                ..way
            };
            for (what, way) in [
                ("coasting", way),
                ("held", square(v, true)),
                ("0.4 m aside", Way { aside: 0.4, ..way }),
                ("0.9 m aside", Way { aside: 0.9, ..way }),
                ("1.6 m aside", Way { aside: 1.6, ..way }),
                ("nose 8 up", Way { nose: 8.0, ..way }),
                ("nose 16 up", Way { nose: 16.0, ..way }),
                ("parked, nose", into(180.0)),
                ("parked, tail", into(0.0)),
                ("parked, side", into(90.0)),
            ] {
                hits.push((format!("{name} {v} {what}"), spec, way));
            }
        }
    }
    let runs: Vec<_> = (hits.iter())
        .flat_map(|&(_, spec, way)| [(spec, way, true), (spec, way, false)])
        .collect();
    for ((name, ..), r) in hits.iter().zip(rises(&runs).chunks(2)) {
        let [without, with] = [&r[0], &r[1]].map(|r| {
            let thrown = r.iter().filter(|&&r| r > 1.0).count();
            format!("{thrown:2} {:5.2} {:5.2}", r[STARTS / 2], r[STARTS - 1])
        });
        println!("{name:36} | {without} | {with}");
    }
}
