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

/// How two cars meet, seen from the first's facing: their speeds (m/s) at
/// contact and the courses they hold them on (degrees), whether both hold the
/// throttle wide open from the start (as in the original's hits), where the
/// second is to the side (m) and how far ahead some 0.15 s before contact,
/// how far it is turned and how far its nose is up (degrees).
#[derive(Clone, Copy, Debug)]
struct Way {
    speeds: [f32; 2],
    courses: [f32; 2],
    held: bool,
    aside: f32,
    ahead: f32,
    turn: f32,
    nose: f32,
}

/// Straight at each other, closing at `v`.
fn square(v: f32, held: bool) -> Way {
    Way {
        speeds: [v / 2.0; 2],
        courses: [0.0, 180.0],
        held,
        aside: 0.0,
        ahead: 15.0,
        turn: 180.0,
        nose: 0.0,
    }
}

/// One of the original's hits off line: the cars `aside` and `ahead` of each
/// other the step before they touched, taken back 0.15 s along their courses.
fn measured(speeds: [f32; 2], courses: [f32; 2], at: [f32; 2], turn: f32, held: bool) -> Way {
    let back = |i: usize| course(courses[i]) * speeds[i] * 0.15;
    let from = Vec3::new(at[0], 0.0, at[1]) + back(0) - back(1);
    Way {
        speeds,
        courses,
        held,
        aside: from.x,
        ahead: from.z,
        turn,
        nose: 0.0,
    }
}

/// The original's five level hits off line, all traffic cars: closing speed
/// (m/s), how far off line (m), how high one rose (m), and how they met.
fn off_line() -> [(f32, f32, f32, Way); 5] {
    [
        (
            9.8,
            2.05,
            0.04,
            measured([11.1, 7.8], [0.0, 133.6], [2.05, 2.73], 127.1, false),
        ),
        (
            22.0,
            1.92,
            0.15,
            measured([11.4, 11.7], [-2.8, 170.9], [-1.92, 4.54], 172.3, false),
        ),
        (
            31.6,
            1.77,
            0.21,
            measured([15.9, 16.5], [-5.9, 150.8], [-1.77, 4.26], 146.4, false),
        ),
        (
            31.5,
            2.84,
            0.33,
            measured([16.5, 16.7], [-5.4, 153.5], [-2.84, 4.67], 149.9, false),
        ),
        (
            31.0,
            2.96,
            0.79,
            measured([16.1, 17.7], [10.1, -148.1], [2.96, 3.25], -147.3, true),
        ),
    ]
}

/// The way of this many degrees from the first car's facing.
fn course(degrees: f32) -> Vec3 {
    Quat::from_rotation_y(degrees.to_radians()) * Vec3::Z
}

/// A flat floor and the two cars on it, settled.
fn placed(spec: &VehicleSpec, way: Way, start: usize, off: bool) -> (Physics, [VehicleId; 2]) {
    let mut p = Physics::new();
    p.head_ons.off = off;
    let h = 800.0;
    let v = [(-h, -h), (h, -h), (h, h), (-h, h)].map(|(x, z)| Vec3::new(x, 0.0, z));
    let shape = CollisionShape::mesh(&v, &[[0, 1, 2], [0, 2, 3]]).unwrap();
    p.add_static(StaticKey::Cell(1), &shape, Vec3::ZERO, Quat::IDENTITY);
    let on = start as f32 * way.speeds.iter().sum::<f32>() * DT / STARTS as f32;
    let turn = way.turn.to_radians();
    let a = p.add_vehicle(spec, Vec3::new(0.0, 0.1, 0.0), 0.0);
    let b = p.add_vehicle(spec, Vec3::new(way.aside, 0.1, way.ahead + on), turn);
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
    (p, [a, b])
}

/// A step of the two cars before they touch: kept to their speeds and courses,
/// so that they meet at them, throttle held or not.
fn step_together(p: &mut Physics, ids: [VehicleId; 2], way: Way) {
    for (i, id) in ids.into_iter().enumerate() {
        let fall = p.vehicle_velocity(id).y;
        let on = course(way.courses[i]) * way.speeds[i];
        p.set_vehicle_velocity(id, on.with_y(fall));
    }
    step_on(p, ids, way);
}

/// A step of the two cars, the throttle held or not.
fn step_on(p: &mut Physics, ids: [VehicleId; 2], way: Way) {
    let go = VehicleControls {
        throttle: if way.held { 1.0 } else { 0.0 },
        ..Default::default()
    };
    for id in ids {
        p.drive(id, go);
    }
    p.step(DT);
}

/// The most either car rose (m) in the 4 s after they touched, from where it
/// was the step before.
fn rise(spec: &VehicleSpec, way: Way, start: usize, off: bool) -> f32 {
    let (mut p, ids) = placed(spec, way, start, off);
    let heights = |p: &Physics| ids.map(|id| p.vehicle_transform(id).unwrap().w_axis.y);
    for _ in 0..200 {
        let before = heights(&p);
        step_together(&mut p, ids, way);
        if p.vehicle_bumps(ids[0]).is_empty() {
            continue;
        }
        // They met at the speed asked for, not at one the throttle or the
        // tyres made of it on the way.
        let [a, b] = ids.map(|id| p.vehicle_velocity_before(id).with_y(0.0));
        let want = [0, 1].map(|i| course(way.courses[i]) * way.speeds[i]);
        assert!(
            (a - b).distance(want[0] - want[1]) < 0.5,
            "{way:?}: {a} {b}"
        );
        let mut rose = 0.0f32;
        for _ in 0..240 {
            let now = heights(&p);
            rose = rose.max(now[0] - before[0]).max(now[1] - before[1]);
            step_on(&mut p, ids, way);
        }
        return rose;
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

// The original's rose 0.04 to 0.79 m, 1.8 to 3 m off line and at an angle.
#[test]
fn the_originals_hits_off_line_stay_down() {
    stay_under(1.0, &off_line().map(|(.., way)| way));
}

// Not measured in the original: nearer to square than its hits off line.
#[test]
fn hits_a_little_off_line_up_to_37_stay_down() {
    let ways = [18.0, 35.0].map(|v| {
        [0.4, 0.9, 1.6].map(|aside| Way {
            aside,
            ..square(v, false)
        })
    });
    stay_under(1.0, ways.as_flattened());
}

// The original's were all thrown from 45 m/s: 4 to 26 m. The port's are as
// often and as high as before the rule and the wheels, to the last bit.
#[test]
fn hits_from_45_throw_a_car_as_they_did() {
    let cars = cars();
    let ways = [45.0, 49.0, 69.0].map(|v| {
        let aside = Way {
            aside: 0.9,
            ..square(v, false)
        };
        [square(v, false), square(v, true), aside]
    });
    let ways = ways.as_flattened();
    let mut hits = Vec::new();
    for (_, spec) in &cars {
        for &way in ways {
            hits.extend([(spec, way, false), (spec, way, true)]);
        }
    }
    let rises = rises(&hits);
    for (pair, hit) in rises.chunks(2).zip(hits.chunks(2)) {
        assert_eq!(pair[0], pair[1], "{:?}", hit[0].1);
    }
    // The low nose, which stands for the traffic cars measured, and the sloped
    // hull each throw one.
    for (r, hit) in rises.iter().zip(&hits).skip(ways.len() * 2) {
        assert!(r[STARTS - 1] > 1.0, "{:?}: {r:?}", hit.1);
    }
}

// Coasting, neither the rule nor the wheels change a hit with a nose up or into a parked car at 35: the same to the last bit.
#[test]
fn noses_up_and_rams_are_as_they_were() {
    let cars = cars();
    let parked = |turn| Way {
        speeds: [35.0, 0.0],
        turn,
        courses: [0.0; 2],
        ..square(0.0, false)
    };
    let nose = |nose| Way {
        nose,
        ..square(35.0, false)
    };
    let overtaken = Way {
        speeds: [35.0, 10.0],
        turn: 0.0,
        courses: [0.0; 2],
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
        let (mut p, ids) = placed(spec, way, 0, false);
        let mut how = None;
        for _ in 0..60 {
            step_together(&mut p, ids, way);
            how = how.or(p.head_ons.pairs.values().next().map(|h| h.0));
            if !p.vehicle_bumps(ids[0]).is_empty() {
                break;
            }
        }
        how
    };
    assert_eq!(marked(square(35.0, false)), Some(HeadOn::Level));
    assert_eq!(marked(square(49.0, false)), Some(HeadOn::Fast));
    assert_eq!(marked(square(9.0, false)), None, "too slow");
    let way = square(35.0, false);
    assert_eq!(marked(Way { nose: 8.0, ..way }), None, "a nose up");
    assert_eq!(
        marked(Way {
            courses: [0.0, 90.0],
            turn: 90.0,
            ..way
        }),
        None,
        "across"
    );
    let parked = Way {
        speeds: [35.0, 0.0],
        ..way
    };
    assert_eq!(marked(parked), None, "a parked car");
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
        let (mut p, ids) = placed(spec, way, 0, off);
        let v = [(0.0, 8.0), (0.5, 11.0), (0.0, 14.0)];
        let v: Vec<Vec3> = (v.iter())
            .flat_map(|&(y, z)| [-1.8, 1.8].map(|x| Vec3::new(x, y, z)))
            .collect();
        let faces = [[0, 2, 1], [1, 2, 3], [2, 4, 3], [3, 4, 5]];
        let ridge = CollisionShape::mesh(&v, &faces).unwrap();
        p.add_static(StaticKey::Cell(2), &ridge, Vec3::ZERO, Quat::IDENTITY);
        let mut path = Vec::new();
        for _ in 0..120 {
            step_together(&mut p, ids, way);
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
            let way = square(35.0, false);
            let (mut p, [a, b]) = placed(spec, way, start, false);
            let felt = (0..90).find_map(|_| {
                step_together(&mut p, [a, b], way);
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
        let (mut p, [a, b]) = placed(spec, square(0.0, false), 0, off);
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

/// The port's side of the tables in docs/fidelity/gaps/head-on-crashes.md:
/// for each hit, without the fix and with it, the starts of twelve that lift
/// a car over 1 m, the middle rise and the most.
#[test]
#[ignore = "prints a table"]
fn table() {
    let cars = cars();
    let [jeep, traffic, _] = &cars;
    let mut hits = Vec::new();
    // Each level hit measured in the original, by its own pair.
    for (held, speeds) in [
        (
            false,
            &[16.4, 17.8, 32.9, 34.1, 45.4, 49.0, 68.7, 68.9, 69.1][..],
        ),
        (true, &[31.3, 34.2, 35.8]),
    ] {
        for &v in speeds {
            let name = format!("original's traffic {v} held {held}");
            hits.push((name, &traffic.1, square(v, held)));
        }
    }
    for (held, speeds) in [(false, &[20.3, 24.8, 34.3, 35.1][..]), (true, &[36.5])] {
        for &v in speeds {
            let name = format!("original's jeeps {v} held {held}");
            hits.push((name, &jeep.1, square(v, held)));
        }
    }
    for (v, held, nose) in [(36.0, true, 8.0), (35.3, false, 16.0)] {
        let way = Way {
            nose,
            ..square(v, held)
        };
        hits.push((format!("original's jeeps {v} nose {nose} up"), &jeep.1, way));
    }
    for (v, aside, _, way) in off_line() {
        let name = format!("original's traffic {v}, {aside} m aside");
        hits.push((name, &traffic.1, way));
    }
    for (name, spec) in &cars {
        for v in [18.0, 25.0, 35.0, 37.0, 41.0, 45.0, 49.0, 69.0] {
            let way = square(v, false);
            let into = |turn: f32| Way {
                speeds: [v, 0.0],
                courses: [0.0, turn],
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
