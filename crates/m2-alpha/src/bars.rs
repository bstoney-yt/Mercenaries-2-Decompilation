//! Her hands on a motorbike's handlebars, and the log line that names what
//! of the bike steers (issue 1758,
//! `docs/fidelity/gaps/motorbike-handlebars.md`). Only what is drawn: no
//! bike steers by any of this.
//!
//! The fork and handlebars are the bike's own nodes, turned with its front
//! wheel ([`VehicleSpec::posed_nodes`]). Her hands follow them by the seat's
//! `SteerSweep` clip, held at a point through it.
//!
//! - From the 360 code (0x8229BC50 with the sweep flag, traced earlier and
//!   not read again here): that point is the car's steering wheel's angle
//!   (+0x84) clamped to 45 degrees either way, over 45 degrees, plus 1,
//!   halved.
//! - Inferred: that our front wheel's angle, as it has swung, stands for that
//!   one. What sets +0x84 is not in the notes: it could be on another scale,
//!   or follow the stick.
//! - Inferred: which end of the clip is a left turn, since the notes don't
//!   agree on the angle's sign: the same function's banded clips have
//!   positive to the left, the bike's balance (0x8219D800) to the right. So
//!   it is measured from the clip ([`hands_turn`]): the end where the hands
//!   have the bars turned left is the left turn's.

use m2_engine::hand_ik;
use m2_engine::{BoundClip, Physics, Pose, Skeleton, VehicleId, VehicleSpec};
use m2_math::glam::Vec3;
use std::f32::consts::FRAC_PI_4;

/// Hands turned less than this from one end of a clip to the other,
/// radians, say nothing of which way it goes (invented).
const LEAST_TURN: f32 = 0.09;

/// Where a vehicle's front wheels point, radians, left positive.
pub fn front_wheel(physics: &Physics, id: VehicleId) -> f32 {
    (physics.vehicle_wheels(id).iter())
        .map(|w| w.0)
        .find(|a| *a != 0.0)
        .unwrap_or(0.0)
}

/// How far the line through her hands turns about the vertical from pose
/// `a` to pose `b`, radians, left positive (as the wheels'); `None` without
/// both hands, or if it hardly turns.
fn turn_between(skeleton: &Skeleton, a: &Pose, b: &Pose) -> Option<f32> {
    let hand = |arm: [u32; 3]| hand_ik::arm(skeleton, arm).map(|a| a[2]);
    let (left, right) = (hand(hand_ik::LEFT)?, hand(hand_ik::RIGHT)?);
    let across = |p: &Pose| {
        let m = skeleton.model_matrices(p);
        let v: Vec3 = (m[left].w_axis - m[right].w_axis).truncate();
        v.with_y(0.0).try_normalize()
    };
    let (a, b) = (across(a)?, across(b)?);
    let turn = a.cross(b).y.atan2(a.dot(b));
    (turn.abs() >= LEAST_TURN).then_some(turn)
}

/// [`turn_between`] a `SteerSweep` clip's first and last frames.
pub fn hands_turn(skeleton: &Skeleton, clip: &BoundClip) -> Option<f32> {
    turn_between(
        skeleton,
        &clip.sample(skeleton, 0.0),
        &clip.sample(skeleton, clip.info.duration),
    )
}

/// How far through its `SteerSweep` clip she is held, 0 to 1, with the front
/// wheel at `wheel` radians (left positive) and the clip's hands turning
/// `turn` over it ([`hands_turn`]; unknown, its end is taken as the left's).
pub fn sweep_at(wheel: f32, turn: Option<f32>) -> f32 {
    let s = wheel / FRAC_PI_4;
    crate::hijack::sweep_weight(if turn.is_some_and(|t| t < 0.0) { -s } else { s })
}

/// How far through its `SteerSweep` clip she is held on a `spec`: by the
/// front wheel of what she rides (inferred, see the module's notes), on a
/// boat by `steer`, what she asks (-1 to 1, left positive).
pub fn hands_at(
    spec: &VehicleSpec,
    ridden: Option<(&Physics, VehicleId)>,
    steer: f32,
    turn: Option<f32>,
) -> f32 {
    match ridden.filter(|_| !spec.is_boat()) {
        Some((physics, id)) => sweep_at(front_wheel(physics, id), turn),
        None => crate::hijack::sweep_weight(steer),
    }
}

/// What of a bike she got on steers, and the clip her hands go by: one line.
/// `sweep` is the seat's `SteerSweep` clip, `turn` its [`hands_turn`];
/// `banded` are the clips a seat without one takes, by
/// [`STEER_ACTIONS`](crate::hijack::STEER_ACTIONS).
pub fn line(
    spec: &VehicleSpec,
    sweep: Option<u32>,
    turn: Option<f32>,
    banded: [Option<u32>; 4],
) -> String {
    let steered = spec.steered_nodes();
    let name = |i: usize| spec.node_names.get(i).copied().unwrap_or(0);
    let nodes: Vec<String> = steered
        .iter()
        .map(|&i| {
            let up = spec.rest[i].y_axis.truncate().normalize_or(Vec3::Y);
            format!(
                "{:08x} ({}, its y axis {:.0} deg off upright)",
                name(i),
                if spec.spins(i) {
                    "rolls"
                } else {
                    "only steers"
                },
                up.angle_between(Vec3::Y).to_degrees()
            )
        })
        .collect();
    // What the front wheel hangs from: a fork here would stay still.
    let mut above = Vec::new();
    let mut at = steered.first().copied();
    while let Some(p) = at.and_then(|i| spec.node_parents.get(i).copied().flatten()) {
        let p = usize::from(p);
        if above.contains(&p) || above.len() > 16 {
            break;
        }
        at = Some(p);
        if !steered.contains(&p) {
            above.push(p);
        }
    }
    let above: Vec<String> = above.iter().map(|&i| format!("{:08x}", name(i))).collect();
    let springs = match &spec.spring_wheels {
        None => "the drawn wheels".to_owned(),
        Some(w) => format!(
            "{:.2?}",
            w.iter().map(|w| (w.centre.z, w.steers)).collect::<Vec<_>>()
        ),
    };
    let clip = match (sweep, turn) {
        (None, _) if banded.iter().any(Option::is_some) => {
            let clips: Vec<String> = (crate::hijack::STEER_ACTIONS.iter().zip(banded))
                .filter_map(|(action, clip)| Some(format!("{action} {:08x}", clip?)))
                .collect();
            format!("none, but {}", clips.join(", "))
        }
        (None, _) => "none".to_owned(),
        (Some(c), Some(t)) => format!(
            "{c:08x}, its hands turning {:.0} deg {} from start to end",
            t.abs().to_degrees(),
            if t > 0.0 { "left" } else { "right" }
        ),
        (Some(c), None) => format!("{c:08x}, which way its hands turn not known"),
    };
    format!(
        "bike steering parts: {} ({:08x}): with the front wheel [{}], still above it [{}]; \
         springs at {springs}; SteerSweep clip {clip}",
        spec.label,
        spec.model,
        nodes.join(", "),
        above.join(", "),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_assets::animation::{Clip, Transform};
    use m2_engine::VehicleControls;
    use m2_engine::anim::Local;
    use m2_engine::vehicle::WheelSpec;
    use m2_math::glam::{Mat4, Quat};

    const DT: f32 = 1.0 / 60.0;

    /// A made-up bike: node 1 its raked fork, with the bars (2) and the
    /// tyre (3) under it, and its back wheel (4).
    fn bike() -> VehicleSpec {
        let mut s = crate::npc::tests::tank(Default::default());
        let wheel = |z: f32| WheelSpec {
            centre: Vec3::new(0.0, 0.3, z),
            radius: 0.3,
            width: 0.15,
            steers: z > 0.0,
        };
        s.kind = "car".into();
        s.label = "Made-up Bike".into();
        s.tracked = false;
        s.road_wheels = Vec::new();
        s.wheels = vec![wheel(0.7), wheel(-0.75)];
        s.mass = 250.0;
        s.bounds = (Vec3::new(-0.45, 0.0, -1.1), Vec3::new(0.45, 1.3, 1.1));
        s.hull = s.bounds;
        s.node_names = vec![0x10, 0x11, 0x12, 0x13, 0x14];
        s.node_parents = vec![None, Some(0), Some(1), Some(1), Some(0)];
        s.rest = [
            Vec3::ZERO,
            Vec3::new(0.0, 0.3, 0.7),
            Vec3::new(0.0, 1.0, 0.4),
            Vec3::new(0.0, 0.3, 0.7),
            Vec3::new(0.0, 0.3, -0.75),
        ]
        .map(Mat4::from_translation)
        .to_vec();
        s.node_wheel = vec![None, Some(0), Some(0), Some(0), Some(1)];
        s.node_rolls = vec![true, false, false, true, true];
        s.turret = vec![false; 5];
        s.gun = vec![false; 5];
        s
    }

    /// A rider's two hands on bars, and a clip that turns them from `from`
    /// to `to` radians (left positive), facing `facing` in her own space.
    fn rider(from: f32, to: f32, facing: f32) -> (Skeleton, BoundClip) {
        let (l, r) = (hand_ik::LEFT, hand_ik::RIGHT);
        let names = vec![1, l[0], l[1], l[2], r[0], r[1], r[2]];
        let skeleton = Skeleton {
            name_hashes: names.clone(),
            parents: vec![None, Some(0), Some(1), Some(2), Some(0), Some(4), Some(5)],
            rest: vec![
                Local {
                    translation: Vec3::ZERO,
                    rotation: Quat::IDENTITY,
                    scale: Vec3::ONE,
                };
                7
            ],
            inverse_bind: vec![Mat4::IDENTITY; 7],
        };
        let frame = |turn: f32| -> Vec<Transform> {
            let grip = Quat::from_rotation_y(facing + turn) * (Vec3::X * 0.35);
            (0..7)
                .map(|i| {
                    let at = match i {
                        3 => Vec3::Y + grip,
                        6 => Vec3::Y - grip,
                        _ => Vec3::ZERO,
                    };
                    Transform {
                        translation: at.into(),
                        ..Transform::default()
                    }
                })
                .collect()
        };
        let clip = Clip::from_frames(
            1.0,
            names,
            &[frame(from), frame(0.5 * (from + to)), frame(to)],
        );
        let clip = BoundClip::bind(7, clip, &skeleton).unwrap();
        (skeleton, clip)
    }

    /// How far `m` has turned what pointed ahead, left positive.
    fn turned(m: Mat4) -> f32 {
        let z = m.transform_vector3(Vec3::Z);
        z.x.atan2(z.z)
    }

    /// Steered each way on the ground: the front wheel, the fork, the bars
    /// and her hands all turn the way it is steered, as far as each other,
    /// whichever way round the clip was made and whichever way she faces
    /// in it. The back wheel does not.
    #[test]
    fn the_bars_and_her_hands_turn_with_the_front_wheel() {
        let spec = bike();
        assert!(spec.is_bike());
        for steer in [1.0f32, -1.0, 0.3, -0.3] {
            let mut p = Physics::new();
            let id = p.add_vehicle(&spec, Vec3::new(0.0, 0.2, 0.0), 0.0);
            for _ in 0..3 {
                let c = VehicleControls {
                    steer,
                    ..Default::default()
                };
                p.drive(id, c);
                p.step(DT);
            }
            let wheel = front_wheel(&p, id);
            assert!(wheel * steer > 0.0, "{steer} asked, {wheel}");
            let nodes = spec.posed_nodes(&p.vehicle_wheels(id), 0.0, 0.0, 0.0);
            for fork in [1, 2] {
                assert!((turned(nodes[fork]) - wheel).abs() < 1e-4);
            }
            // The tyre by its axle, which its rolling leaves alone.
            let axle = nodes[3].transform_vector3(Vec3::X);
            assert!(((-axle.z).atan2(axle.x) - wheel).abs() < 1e-4);
            assert!(turned(nodes[1]) * steer > 0.0);
            assert!(nodes[4].transform_vector3(Vec3::X).distance(Vec3::X) < 1e-4);

            for (from, to) in [(-FRAC_PI_4, FRAC_PI_4), (FRAC_PI_4, -FRAC_PI_4)] {
                for facing in [0.0, 2.0] {
                    let (skeleton, clip) = rider(from, to, facing);
                    let turn = hands_turn(&skeleton, &clip);
                    assert_eq!(turn.map(|t| t > 0.0), Some(to > from));
                    let at = hands_at(&spec, Some((&p, id)), steer, turn) * clip.info.duration;
                    let (rest, now) = (clip.sample(&skeleton, 0.5), clip.sample(&skeleton, at));
                    let hands = turn_between(&skeleton, &rest, &now);
                    let want = wheel.clamp(-FRAC_PI_4, FRAC_PI_4);
                    if want.abs() > 0.15 {
                        let hands = hands.expect("they turn");
                        assert!(hands * wheel > 0.0, "hands {hands}, wheel {wheel}");
                        // The made-up clip goes straight between its frames.
                        assert!((hands - want).abs() < 0.1, "hands {hands}, wheel {wheel}");
                    }
                }
            }
        }
    }

    /// Before, her hands went by the stick: pushed over the other way they
    /// were there at once, with the wheel still turned the first way.
    #[test]
    fn her_hands_wait_for_the_wheel_when_the_stick_is_thrown_over() {
        let spec = bike();
        let mut p = Physics::new();
        let id = p.add_vehicle(&spec, Vec3::new(0.0, 0.2, 0.0), 0.0);
        p.set_vehicle_velocity(id, Vec3::Z * 5.0);
        let mut drive = |steer: f32, steps: usize| {
            for _ in 0..steps {
                let c = VehicleControls {
                    steer,
                    ..Default::default()
                };
                p.drive(id, c);
            }
            let hands = hands_at(&spec, Some((&p, id)), steer, Some(1.0));
            (front_wheel(&p, id), hands)
        };
        assert!(drive(1.0, 30).1 > 0.9);
        let (wheel, hands) = drive(-1.0, 1);
        assert!(wheel > 0.0, "still to the left: {wheel}");
        assert!(hands > 0.5, "and so are they: {hands}");
        // A boat's go by the steer, as before.
        let mut boat = bike();
        boat.kind = m2_engine::vehicle::BOAT.into();
        assert_eq!(hands_at(&boat, Some((&p, id)), -1.0, Some(1.0)), 0.0);
    }

    #[test]
    fn a_clip_whose_hands_keep_still_says_nothing() {
        let (skeleton, clip) = rider(0.01, -0.01, 0.0);
        assert_eq!(hands_turn(&skeleton, &clip), None);
        assert_eq!(sweep_at(0.0, None), 0.5);
        assert_eq!(sweep_at(FRAC_PI_4, None), 1.0);
        assert_eq!(sweep_at(2.0, Some(-1.0)), 0.0);
    }

    #[test]
    fn one_line_names_a_bikes_steering_nodes_and_clip() {
        let l = line(&bike(), Some(0xfaa7_ad70), Some(-1.0), [None; 4]);
        assert!(!l.contains('\n'));
        for part in [
            "Made-up Bike",
            "00000011 (only steers, its y axis 0 deg off upright)",
            "00000013 (rolls",
            "still above it [00000010]",
            "springs at the drawn wheels",
            "faa7ad70, its hands turning 57 deg right",
        ] {
            assert!(l.contains(part), "{part:?} not in {l}");
        }
        let l = line(&bike(), None, None, [None; 4]);
        assert!(l.ends_with("SteerSweep clip none"), "{l}");
        let l = line(&bike(), None, None, [Some(1), None, Some(3), None]);
        assert!(
            l.ends_with("none, but SteerLeft45 00000001, SteerRight45 00000003"),
            "{l}"
        );
    }
}
