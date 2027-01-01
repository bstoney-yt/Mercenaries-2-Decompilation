//! Her hands on a motorbike's handlebars, and the log line that names what
//! of the bike steers (issue 1758,
//! `docs/fidelity/gaps/motorbike-handlebars.md` and
//! `motorbike-hands-scale.md`). Only what is drawn: no bike steers by any
//! of this.
//!
//! The fork and handlebars are the bike's own nodes, turned with its front
//! wheel ([`VehicleSpec::posed_nodes`]). Her hands follow them by the seat's
//! `SteerSweep` clip, held at a point through it. Both go by one angle.
//!
//! - From the 360 code: that angle is the front wheel's +0x84, which follows
//!   the wheel's own and at speed goes past it
//!   ([`Handling::steer_drawn`]). The bone track takes it for each wheel
//!   (0x824157E0), the rider's seat from the first that steers (0x822A6538).
//! - From the 360 code (0x8229BC50 with the sweep flag): the point through
//!   the clip is it clamped to 45 degrees either way, over 45 degrees, plus
//!   1, halved.
//! - The original does so for every car. Here only a motorbike does
//!   ([`wheels_drawn`]): any other vehicle still goes by its wheel's own
//!   angle.
//! - Inferred: which end of the clip is a left turn, since the notes don't
//!   agree on the angle's sign: the same function's banded clips have
//!   positive to the left, the bike's balance (0x8219D800) to the right. So
//!   it is measured from the clip ([`hands_turn`]): the end where the hands
//!   have the bars turned left is the left turn's.

use m2_engine::hand_ik;
use m2_engine::tuning::Handling;
use m2_engine::{BoundClip, Physics, Pose, Skeleton, VehicleId, VehicleSpec};
use m2_math::glam::Vec3;
use std::f32::consts::{FRAC_PI_4, PI, TAU};

/// Hands turned less than this from one end of a clip to the other,
/// radians, say nothing of which way it goes (invented).
const LEAST_TURN: f32 = 0.09;

/// Where a vehicle's front wheels point, radians, left positive.
pub fn front_wheel(physics: &Physics, id: VehicleId) -> f32 {
    steered(&physics.vehicle_wheels(id))
}

/// The angle of the first of `wheels` that is turned.
fn steered(wheels: &[(f32, f32)]) -> f32 {
    (wheels.iter().map(|w| w.0))
        .find(|a| *a != 0.0)
        .unwrap_or(0.0)
}

/// Each of a `spec`'s wheels' steering and spin as it is drawn, for
/// [`VehicleSpec::posed_nodes`]: a motorbike's front wheel, with the fork
/// and bars on it, at the angle the original draws it at, any other
/// vehicle's as they are.
pub fn wheels_drawn(spec: &VehicleSpec, physics: &Physics, id: VehicleId) -> Vec<(f32, f32)> {
    if spec.is_bike() {
        physics.vehicle_wheels_drawn(id)
    } else {
        physics.vehicle_wheels(id)
    }
}

/// How far the line through her hands turns about the vertical from pose
/// `a` to pose `b`, radians, left positive (as the wheels'); `None` without
/// both hands, or if it hardly turns.
fn turn_between(skeleton: &Skeleton, a: &Pose, b: &Pose) -> Option<f32> {
    hands_between(skeleton, a, b).filter(|t| t.abs() >= LEAST_TURN)
}

/// [`turn_between`], however little it turns.
fn hands_between(skeleton: &Skeleton, a: &Pose, b: &Pose) -> Option<f32> {
    let hand = |arm: [u32; 3]| hand_ik::arm(skeleton, arm).map(|a| a[2]);
    let (left, right) = (hand(hand_ik::LEFT)?, hand(hand_ik::RIGHT)?);
    let across = |p: &Pose| {
        let m = skeleton.model_matrices(p);
        let v: Vec3 = (m[left].w_axis - m[right].w_axis).truncate();
        v.with_y(0.0).try_normalize()
    };
    let (a, b) = (across(a)?, across(b)?);
    Some(a.cross(b).y.atan2(a.dot(b)))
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
/// wheel drawn at `wheel` radians (left positive) and the clip's hands turning
/// `turn` over it ([`hands_turn`]; unknown, its end is taken as the left's).
pub fn sweep_at(wheel: f32, turn: Option<f32>) -> f32 {
    let s = wheel / FRAC_PI_4;
    crate::hijack::sweep_weight(if turn.is_some_and(|t| t < 0.0) { -s } else { s })
}

/// How far through its `SteerSweep` clip she is held on a `spec`: by the
/// front wheel of what she rides, as it is drawn ([`wheels_drawn`]), on a
/// boat by `steer`, what she asks (-1 to 1, left positive).
pub fn hands_at(
    spec: &VehicleSpec,
    ridden: Option<(&Physics, VehicleId)>,
    steer: f32,
    turn: Option<f32>,
) -> f32 {
    match ridden.filter(|_| !spec.is_boat()) {
        Some((physics, id)) => sweep_at(steered(&wheels_drawn(spec, physics, id)), turn),
        None => crate::hijack::sweep_weight(steer),
    }
}

/// How far a `SteerSweep` clip has her hands turned at `at` through it (0 to
/// 1) from where its middle has them, radians, left positive.
pub fn hands_from_middle(skeleton: &Skeleton, clip: &BoundClip, at: f32) -> Option<f32> {
    let pose = |at: f32| clip.sample(skeleton, at * clip.info.duration);
    hands_between(skeleton, &pose(0.5), &pose(at))
}

/// How far a bike's handlebars are drawn turned about their own axis, radians,
/// left positive: the node its front record names
/// ([`VehicleSpec::steering_column`]), else the highest that steers with the
/// front wheel without rolling, posed as it is drawn. `None` if only the wheel
/// itself steers.
pub fn bars_drawn(spec: &VehicleSpec, wheels: &[(f32, f32)]) -> Option<f32> {
    let highest = || {
        (spec.steered_nodes().into_iter())
            .filter(|&i| !spec.spins(i))
            .max_by(|&a, &b| spec.rest[a].w_axis.y.total_cmp(&spec.rest[b].w_axis.y))
    };
    let bars = spec.steering_column().or_else(highest)?;
    let turn = spec.posed_nodes(wheels, 0.0, 0.0, 0.0)[bars] * spec.rest[bars].inverse();
    let (axis, angle) = turn.to_scale_rotation_translation().1.to_axis_angle();
    let up = spec.rest[bars].y_axis.truncate();
    let angle = if angle > PI { angle - TAU } else { angle };
    Some(if axis.dot(up) < 0.0 { -angle } else { angle })
}

/// What her hands and the handlebars are held at. Angles in radians; left is
/// positive, as the wheels'.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Held {
    /// What she asks, -1 to 1.
    steer: f32,
    /// Its speed ahead, m/s.
    speed: f32,
    /// Its front wheel's angle, and that over its record's `SteerMaxAngle`.
    wheel: f32,
    share: f32,
    /// The angle the hands and bars go by ([`wheels_drawn`]).
    drawn: f32,
    /// How far the bars are drawn turned ([`bars_drawn`]).
    bars: Option<f32>,
    /// How far through the clip she is held.
    at: f32,
    /// How far the clip has her hands turned there ([`hands_from_middle`]).
    hands: Option<f32>,
    /// The record's `SteerMaxVisualAngle`, as it stands there.
    visual_lock: Option<f32>,
}

impl Held {
    /// For her on `id`, a `spec`, held `at` through a clip that has her hands
    /// at `hands`.
    pub fn now(
        spec: &VehicleSpec,
        physics: &Physics,
        id: VehicleId,
        steer: f32,
        at: f32,
        hands: Option<f32>,
    ) -> Self {
        let wheel = front_wheel(physics, id);
        let lock = (spec.tuning.handling.unwrap_or(Handling::DEFAULT)).steer_lock;
        let share = if lock > 0.0 { wheel / lock } else { 0.0 };
        let wheels = wheels_drawn(spec, physics, id);
        Self {
            steer,
            speed: physics.vehicle_speed(id),
            wheel,
            share,
            drawn: steered(&wheels),
            bars: bars_drawn(spec, &wheels),
            at,
            hands,
            visual_lock: spec.tuning.visual_lock,
        }
    }

    /// One line, right positive as the `bike steer:` lines are.
    pub fn line(&self) -> String {
        let deg = |a: Option<f32>| match a {
            Some(a) => format!("{:+.1} deg", -a.to_degrees()),
            None => "not known".to_owned(),
        };
        let visual = match self.visual_lock {
            Some(v) => format!("{v:.3}"),
            None => "not in its record".to_owned(),
        };
        format!(
            "bike hands: asked {:+.2}, {:.0} km/h, wheel {} ({:+.2} of its lock), \
             hands and bars go by {}, bars drawn {}, SteerSweep held {:.2} through, \
             hands {} from its middle (right positive), \
             SteerMaxVisualAngle {visual}",
            -self.steer,
            self.speed * 3.6,
            deg(Some(self.wheel)),
            -self.share,
            deg(Some(self.drawn)),
            deg(self.bars),
            self.at,
            deg(self.hands),
        )
    }
}

/// Seconds between two [`Held`] lines.
const EVERY: f32 = 0.25;

/// When to tell [`Held`]: four times a second while she steers or the front
/// wheel is turned. Only a log: it changes nothing.
#[derive(Debug, Default)]
pub struct HandsLog {
    wait: f32,
}

impl HandsLog {
    /// Whether a line is due, `dt` seconds after the last time asked.
    pub fn due(&mut self, physics: &Physics, id: VehicleId, steer: f32, dt: f32) -> bool {
        self.wait -= dt;
        let due = self.wait <= 0.0 && (steer != 0.0 || front_wheel(physics, id).abs() > 0.01);
        if due {
            self.wait = EVERY;
        }
        due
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
            up: Vec3::Y,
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

    /// Steered each way on the ground: the drawn front wheel, the fork, the
    /// bars and her hands all turn the way it is steered, as far as each
    /// other, whichever way round the clip was made and whichever way she faces
    /// in it. The back wheel does not.
    #[test]
    fn the_bars_and_her_hands_turn_with_the_front_wheel() {
        let spec = bike();
        assert!(spec.is_bike());
        for steer in [1.0f32, -1.0, 0.3, -0.3] {
            let mut p = Physics::new();
            let id = p.add_vehicle(&spec, Vec3::new(0.0, 0.2, 0.0), 0.0);
            for _ in 0..30 {
                let c = VehicleControls {
                    steer,
                    ..Default::default()
                };
                p.drive(id, c);
                p.step(DT);
            }
            assert!(front_wheel(&p, id) * steer > 0.0);
            let wheels = wheels_drawn(&spec, &p, id);
            let wheel = steered(&wheels);
            assert!(wheel * steer > 0.0, "{steer} asked, {wheel}");
            let nodes = spec.posed_nodes(&wheels, 0.0, 0.0, 0.0);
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

    /// The Chopper's steering, as read from the original's memory (`physics.rs`
    /// has the same values), on the made-up bike.
    fn chopper() -> VehicleSpec {
        let mut spec = bike();
        spec.tuning.max_speed = Some(110.0 / 3.6);
        spec.tuning.handling = Some(Handling {
            steer_lock: 0.7,
            steer_speed: 0.75,
            low_speed: 40.0 / 3.6,
            low_steer_speed: 2.0,
            high_speed_loss: 0.73,
            loss_braking: 0.5,
            loss_coasting: 0.72,
            inertia: 0.985,
            no_input_inertia: 0.95,
            diff_sign_inertia: 0.86,
        });
        spec
    }

    /// One frame of a push: the seconds since it began, and how far the bars
    /// are drawn turned and her hands are held, degrees, each the way pushed.
    type Frame = (f32, f32, f32);

    /// The Chopper's front wheel, bars and hands, drawn `fps` times a second
    /// as the game does (a tick of [`crate::TICK`] whenever one is due), from
    /// `side` (1 left, -1 right) pushed fully for `push` seconds and then let
    /// go for one more. The throttle is open and its speed goes evenly from
    /// `kmh.0` to `kmh.1` over the push, then through `after` 0.25, 0.5 and
    /// 1 s from letting go, as measured.
    /// Gives each frame drawn, and the wheel's own most angle.
    fn push(kmh: (f32, f32), after: [f32; 3], push: f32, side: f32, fps: f32) -> (Vec<Frame>, f32) {
        let spec = chopper();
        let mut p = Physics::new();
        let id = p.add_vehicle(&spec, Vec3::new(0.0, 0.2, 0.0), 0.0);
        p.set_player_aboard(id, true);
        let (tick, mut ticks, mut wheel) = (crate::TICK.as_secs_f64(), 0, 0.0f32);
        let speeds = [
            (0.0, kmh.0),
            (push, kmh.1),
            (push + 0.25, after[0]),
            (push + 0.5, after[1]),
            (push + 1.0, after[2]),
        ];
        let mut frames = Vec::new();
        for frame in 1..=((push + 1.0) * fps) as u32 {
            let now = f64::from(frame) / f64::from(fps);
            while f64::from(ticks + 1) * tick <= now + 1e-6 {
                let t = f64::from(ticks) as f32 * DT;
                let v = speeds
                    .windows(2)
                    .find(|w| t < w[1].0)
                    .map_or(after[2], |w| {
                        w[0].1 + (w[1].1 - w[0].1) * (t - w[0].0) / (w[1].0 - w[0].0)
                    });
                p.set_vehicle_velocity(id, Vec3::Z * (v / 3.6));
                let c = VehicleControls {
                    throttle: 1.0,
                    steer: if t < push - 1e-3 { side } else { 0.0 },
                    ..Default::default()
                };
                p.drive(id, c);
                ticks += 1;
                wheel = wheel.max(front_wheel(&p, id) * side);
            }
            let bars = bars_drawn(&spec, &wheels_drawn(&spec, &p, id)).expect("it has bars");
            let at = hands_at(&spec, Some((&p, id)), 0.0, Some(1.0));
            let deg = |a: f32| a.to_degrees() * side;
            let hands = deg((at * 2.0 - 1.0) * FRAC_PI_4);
            frames.push((now as f32, deg(bars), hands));
        }
        (frames, wheel.to_degrees())
    }

    /// The angle drawn nearest to `t` seconds in.
    fn at(frames: &[Frame], t: f32) -> f32 {
        let off = |f: &Frame| (f.0 - t).abs();
        frames
            .iter()
            .min_by(|a, b| off(a).total_cmp(&off(b)))
            .unwrap()
            .1
    }

    /// The pushes measured on the Chopper in the original (issue 1758,
    /// `docs/fidelity/gaps/motorbike-hands-scale.md`): its speed as the stick
    /// is pushed and let go, km/h, and 0.25, 0.5 and 1 s after, for how long
    /// it is pushed, seconds, which way (1 left), the front wheel's +0x84 at
    /// its most, and at moments (seconds from the
    /// push, or from letting go), degrees the way pushed.
    ///
    /// Letting go is timed midway between the last row recorded pushed and
    /// the first not. They are 14 to 32 ms apart, so the angles after it are
    /// uncertain by up to 1 degree either way.
    struct Measured {
        kmh: (f32, f32),
        after: [f32; 3],
        push: f32,
        side: f32,
        most: f32,
        pushed: &'static [(f32, f32)],
        let_go: [(f32, f32); 3],
    }

    const fn measured(
        kmh: (f32, f32),
        after: [f32; 3],
        push: f32,
        side: f32,
        most: f32,
        pushed: &'static [(f32, f32)],
        [a, b, c]: [f32; 3],
    ) -> Measured {
        let let_go = [(0.25, a), (0.5, b), (1.0, c)];
        Measured {
            kmh,
            after,
            push,
            side,
            most,
            pushed,
            let_go,
        }
    }

    const STANDING: [Measured; 2] = [
        measured(
            (0.0, 0.0),
            [0.0; 3],
            6.97,
            -1.0,
            40.0,
            &[(0.5, 13.3), (1.0, 23.0), (2.0, 33.2), (4.0, 39.0)],
            [27.8, 15.8, 4.0],
        ),
        measured(
            (0.0, 0.0),
            [0.0; 3],
            6.98,
            1.0,
            40.0,
            &[(0.5, 12.5), (1.0, 22.6), (2.0, 33.0), (4.0, 38.9)],
            [28.6, 16.2, 4.1],
        ),
    ];

    const RIDING: [Measured; 7] = [
        measured(
            (22.3, 41.9),
            [45.0, 48.0, 55.0],
            1.22,
            1.0,
            25.7,
            &[(0.5, 10.7), (1.0, 22.1)],
            [19.4, 11.2, 2.9],
        ),
        measured(
            (21.5, 39.8),
            [43.0, 47.0, 55.0],
            1.28,
            -1.0,
            28.0,
            &[(0.5, 14.2), (1.0, 23.6)],
            [21.4, 12.1, 3.4],
        ),
        measured(
            (29.1, 44.5),
            [48.0, 52.0, 60.0],
            0.946,
            -1.0,
            24.0,
            &[(0.5, 14.4), (0.75, 20.1)],
            [18.6, 10.9, 3.3],
        ),
        measured(
            (55.5, 63.1),
            [63.0, 44.0, 53.0],
            0.934,
            1.0,
            23.1,
            &[(0.5, 14.3), (0.75, 19.9)],
            [17.8, 9.2, 2.2],
        ),
        measured(
            (55.2, 65.3),
            [62.0, 44.0, 51.0],
            0.93,
            1.0,
            23.1,
            &[(0.5, 14.3), (0.75, 19.7)],
            [17.9, 9.8, 2.2],
        ),
        measured(
            (52.1, 65.3),
            [63.0, 61.0, 64.0],
            1.228,
            -1.0,
            25.3,
            &[(0.5, 10.3), (1.0, 21.6)],
            [19.1, 10.7, 2.9],
        ),
        measured(
            (55.6, 63.3),
            [65.0, 49.0, 56.0],
            0.914,
            -1.0,
            19.3,
            &[(0.5, 10.5), (0.75, 15.9)],
            [15.2, 8.3, 2.0],
        ),
    ];

    /// The Chopper pushed as `m` was, drawn at 30, 60 and 144 frames a
    /// second: bars and hands together, their most within `most` degrees of
    /// the original's and each moment within 4.5. Gives the drawn and the
    /// wheel's own most.
    ///
    /// What is left is the wheel's own angle, which the port has a little
    /// apart from the original's and which nothing here changes: fed the
    /// original's wheel, the rule comes within half a degree of every most.
    fn compare(m: &Measured, most: f32) -> (f32, f32) {
        let mut last = (0.0, 0.0);
        for fps in [30.0, 60.0, 144.0] {
            let (frames, wheel) = push(m.kmh, m.after, m.push, m.side, fps);
            for &(t, bars, hands) in &frames {
                assert!(
                    (bars - hands).abs() < 0.01,
                    "{t}: bars {bars}, hands {hands}"
                );
            }
            let drawn = frames.iter().map(|f| f.1).fold(0.0, f32::max);
            let run = format!("{:?} km/h, side {}, {fps} fps", m.kmh, m.side);
            assert!((drawn - m.most).abs() < most, "{run}: {drawn}, {}", m.most);
            let let_go = m.let_go.iter().map(|&(t, a)| (m.push + t, a));
            for (t, want) in m.pushed.iter().copied().chain(let_go) {
                let now = at(&frames, t);
                assert!((now - want).abs() < 4.5, "{run}, {t} s: {now}, {want}");
            }
            last = (drawn, wheel);
        }
        last
    }

    /// A full push standing still, both ways: up to the lock, 40 degrees.
    #[test]
    fn standing_her_hands_and_the_bars_turn_as_the_originals() {
        for m in &STANDING {
            let (drawn, wheel) = compare(m, 0.2);
            assert!((drawn - wheel).abs() < 0.1, "{drawn}, {wheel}");
        }
    }

    /// Pushed and let go from about 21 and 50 km/h. The wheel's own angle,
    /// which they went by before, falls short of every one.
    #[test]
    fn riding_her_hands_and_the_bars_turn_as_the_originals() {
        for m in &RIDING {
            let (drawn, wheel) = compare(m, 3.0);
            assert!(wheel < drawn - 3.0, "{drawn}, {wheel}");
            assert!(wheel < m.most - 4.0, "{wheel}, {}", m.most);
        }
    }

    /// Anything but a motorbike is drawn, and its driver's hands held, by its
    /// front wheel's own angle as before, though it steers by the same record.
    #[test]
    fn a_car_is_drawn_by_its_wheels_own_angle() {
        let mut car = chopper();
        for i in 0..2 {
            let mut w = car.wheels[i];
            w.centre.x = 0.6;
            car.wheels[i].centre.x = -0.6;
            car.wheels.push(w);
        }
        assert!(!car.is_bike());
        let mut p = Physics::new();
        let id = p.add_vehicle(&car, Vec3::new(0.0, 0.2, 0.0), 0.0);
        for _ in 0..30 {
            let c = VehicleControls {
                steer: 1.0,
                ..Default::default()
            };
            p.drive(id, c);
        }
        let wheels = p.vehicle_wheels(id);
        assert!(wheels[0].0 > 0.1 && wheels != p.vehicle_wheels_drawn(id));
        assert_eq!(wheels_drawn(&car, &p, id), wheels);
        let hands = hands_at(&car, Some((&p, id)), 1.0, Some(1.0));
        assert_eq!(hands, sweep_at(wheels[0].0, Some(1.0)));
    }

    #[test]
    fn one_line_tells_what_her_hands_are_held_at() {
        let mut h = Held {
            steer: -1.0,
            speed: 10.0,
            wheel: -0.35,
            share: -0.5,
            drawn: -0.4,
            bars: Some(-0.4),
            at: 0.28,
            hands: Some(-0.2),
            visual_lock: Some(0.9),
        };
        assert_eq!(
            h.line(),
            "bike hands: asked +1.00, 36 km/h, wheel +20.1 deg (+0.50 of its lock), \
             hands and bars go by +22.9 deg, bars drawn +22.9 deg, SteerSweep held \
             0.28 through, hands +11.5 deg from its middle (right positive), \
             SteerMaxVisualAngle 0.900"
        );
        (h.bars, h.visual_lock) = (None, None);
        assert!(h.line().contains("bars drawn not known"));
        assert!(h.line().ends_with("SteerMaxVisualAngle not in its record"));
        let (skeleton, clip) = rider(-0.6, 0.6, 1.0);
        let at = |at| hands_from_middle(&skeleton, &clip, at).unwrap();
        assert!((at(1.0) - 0.6).abs() < 0.01 && (at(0.0) + 0.6).abs() < 0.01);
        assert!(at(0.5).abs() < 1e-3);
    }

    /// Four lines a second while she steers, none with the wheel straight.
    #[test]
    fn the_hands_line_is_told_only_while_it_steers() {
        let mut p = Physics::new();
        let id = p.add_vehicle(&bike(), Vec3::new(0.0, 0.2, 0.0), 0.0);
        let mut log = HandsLog::default();
        let mut told = |steer: f32| (0..60).filter(|_| log.due(&p, id, steer, DT)).count();
        assert_eq!(told(0.0), 0);
        assert!((3..=4).contains(&told(1.0)));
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
