//! The camera while a hijack plays: the vehicle seat's own view, brought
//! up to her and turned where she can be seen.
//!
//! What is known of the 360's (`docs/fidelity/gaps/hijack-camera.md`):
//! - From the 360 code: her player's human mode (0x82443AC8) answers the
//!   seat-entering message by the enter-seat mode (0x82443D00), whose
//!   camera is the seat's, from the vehicle's records (0x8243EAC0), and
//!   the seated mode (0x824440B0) keeps it.
//! - **Inferred**: that a hijack sends that message as it starts. The
//!   code read of the hijack's start (0x822A3098) does not show it.
//! - From samples: `MrxActionHijack` places no camera. It sets the focus,
//!   `SetFocusParams(0, 0, 0.1, 4, 6, 1)`: what is over 4 m from the
//!   camera goes soft, and past 6 m it is wholly blurred.
//!
//! The last two disagree: a tank seat's camera is some 10 m off, where she
//! would be a blur all through. So which camera a hijack has on the 360 is
//! **Unknown**, and only the seat's heading, pitch and following are taken
//! from the code here ([`Player::chase`], as when she drives).
//!
//! **Invented**, so that she is seen:
//! - it looks at her chest, eased, from no further than the focus is sharp
//!   ([`SHARP`]; that the number is the scripts' is from samples, that the
//!   camera stands there is not);
//! - it looks the seat's way unless the vehicle, or something round it,
//!   hides her from there; then it cuts to the nearest way that doesn't
//!   ([`TURNS`], [`PITCHES`]) and holds it. It never swings after her
//!   clips: the camera before 2026-12-01 did, and looked wrong in play;
//! - its clearance ([`m2_engine::camera_clear`], every camera's on the
//!   360) runs from her chest, for any vehicle.
//!
//! Every stage's camera and her place are logged
//! ([`crate::camera_log::HijackShot`]), beside where the seat's own camera
//! would have been. `--hijack-camera-log` adds a line a frame
//! ([`crate::hijack_camera_log`]).

use std::f32::consts::PI;

use m2_engine::Physics;
use m2_engine::pad_camera::{TurretLookTuning, approach, turret_clamp};
use m2_engine::physics::VehicleId;
use m2_math::glam::{Mat4, Vec2, Vec3};

use crate::camera_log::HijackShot;
use crate::player::{ChaseDrive, ChaseRig, Player};
use crate::scene::ParkedVehicle;

/// How far from her chest the camera stands at most, metres: where the
/// scripts' focus starts to go soft (`SetFocusParams`, from samples).
pub const SHARP: f32 = 4.0;
/// Of the gap from what it looks at to her chest, kept a sixtieth: the
/// on-foot camera's (0x824C3158); its use here is invented.
const LOOK_KEEP: f32 = 0.85;
/// The ways round her it tries, degrees off the seat's, and the pitches
/// besides the seat's own, radians up. Invented.
const TURNS: [f32; 12] = [
    0.0, 30.0, -30.0, 60.0, -60.0, 90.0, -90.0, 120.0, -120.0, 150.0, -150.0, 180.0,
];
const PITCHES: [Option<f32>; 3] = [None, Some(-0.35), Some(-0.7)];
/// She counts as seen with this much of the line to her behind something,
/// metres (her own half width, and what she holds or leans on). Invented.
pub const SEEN: f32 = 0.5;
/// How long she is hidden before it cuts, and the least between two cuts,
/// seconds; and how much more of the line a cut must clear, metres.
/// Invented.
const HIDDEN_FOR: f32 = 0.3;
const HELD_FOR: f32 = 1.0;
const WORTH: f32 = 0.3;
/// A stage's second line comes this far into it, seconds. Invented.
const LATER: f32 = 1.0;

/// The seat camera's view as it was left last tick.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SeatView {
    target: (Vec3, f32),
    yaw: f32,
    pitch: f32,
}

/// Which way it looks at her: the turn off the seat's yaw, radians, and
/// its pitch, the seat's if none.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Way {
    turn: f32,
    pitch: Option<f32>,
}

/// A hijack's camera, from its start to its end.
#[derive(Clone, Debug, Default)]
pub struct HijackCamera {
    seat: Option<SeatView>,
    way: Way,
    look: Vec3,
    hidden: f32,
    held: f32,
    /// Her action playing, how many she has had, and how long ago it
    /// began; which of its lines are told.
    stage: String,
    count: u32,
    age: f32,
    told: u8,
}

/// What a tick of it takes.
pub struct Scene<'a> {
    pub physics: &'a Physics,
    pub vehicle: &'a ParkedVehicle,
    pub id: VehicleId,
    /// Her chest, in the world.
    pub chest: Vec3,
    /// Whether the scripts show her.
    pub shown: bool,
}

/// The driver's seat's camera on `v` at `at`, as she would drive it: its
/// rig, and a turret camera's limits with the yaw they are about
/// (0x824C9198), as `Game::step` has them for the seat she is in.
fn seat_rig(v: &ParkedVehicle, at: Mat4) -> (ChaseRig, Option<(TurretLookTuning, f32)>) {
    let rig = ChaseRig::of(&v.spec);
    let Some(camera) = crate::ride::seat_camera(crate::ride::Ride::of(v), None) else {
        return (rig, None);
    };
    let look = TurretLookTuning::from(&camera);
    let (yaw, pitch) = crate::ride::seat_camera_base(&v.spec, &camera, at);
    let (low, high) = look.pitch_up();
    let rig = rig.turret_seat(&v.spec, (low + pitch, high + pitch));
    (rig, Some((look, yaw)))
}

fn forward(yaw: f32, pitch: f32) -> Vec3 {
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    Vec3::new(sy * cp, sp, cy * cp)
}

/// How much of the line from `eye` to `chest` is lost, metres: from where it
/// first meets the vehicle on to her, and from the first thing in the world
/// met going out from her back to the eye (what the clearance pulls in by).
pub fn lost(physics: &Physics, id: VehicleId, eye: Vec3, chest: Vec3) -> f32 {
    let length = eye.distance(chest);
    let own = physics
        .strike_vehicle(eye, chest, id)
        .map_or(0.0, |share| (1.0 - share) * length);
    let world = physics
        .strike_camera_past(chest, eye, id)
        .map_or(0.0, |at| at.distance(eye));
    own + world
}

impl HijackCamera {
    /// Her next action, `name`, starts.
    pub fn stage(&mut self, name: &str) {
        self.stage = name.to_owned();
        self.count += 1;
        self.age = 0.0;
        self.told = 0;
    }

    /// Her action playing: how many she has had, from 1 (0 before her
    /// first), and its name.
    pub fn now(&self) -> (u32, &str) {
        (self.count, &self.stage)
    }

    /// One tick of `dt` seconds: puts `p`'s camera where the hijack has it
    /// (`p` stays where she is), and gives a line for the log when one is
    /// due.
    pub fn step(&mut self, p: &mut Player, s: &Scene<'_>, dt: f32) -> Option<HijackShot> {
        let at = s.physics.vehicle_transform(s.id)?;
        let first = self.seat.is_none();
        let seat = self.seat_view(p, s, at, dt);
        self.seat = Some(seat);
        self.look = if first {
            s.chest
        } else {
            let ease = |now, to| approach(now, to, LOOK_KEEP, dt);
            Vec3::new(
                ease(self.look.x, s.chest.x),
                ease(self.look.y, s.chest.y),
                ease(self.look.z, s.chest.z),
            )
        };
        let reach = seat.target.1.min(SHARP);
        let cut = s.shown && self.turn(s, &seat, reach, first, dt);

        let (yaw, pitch) = self.way.angles(&seat);
        p.yaw = yaw;
        p.pitch = pitch;
        p.chase_target = Some((self.look, reach));
        p.keep_hijack_clear(s.physics, s.id, first || cut, dt);

        self.age += dt;
        let why = if cut {
            "cut"
        } else if self.told == 0 {
            "start"
        } else if self.told == 1 && self.age >= LATER {
            "later"
        } else {
            return None;
        };
        self.told = if self.age >= LATER { 2 } else { 1 };
        Some(HijackShot {
            stage: self.count,
            action: self.stage.clone(),
            why,
            eye: p.eye(),
            look: self.look,
            chest: s.chest,
            shown: s.shown,
            turn: self.way.turn.to_degrees(),
            pitch,
            lost: lost(s.physics, s.id, p.eye(), s.chest),
            seat_eye: seat.eye(),
            seat_look: seat.target.0,
            seat_lost: lost(s.physics, s.id, seat.eye(), s.chest),
            vehicle: at,
        })
    }

    /// The seat's own camera this tick, run by [`Player::chase`] from where
    /// it was left; her place, which that takes to the vehicle, is put back.
    fn seat_view(&self, p: &mut Player, s: &Scene<'_>, at: Mat4, dt: f32) -> SeatView {
        let here = (p.character.position, p.character.velocity);
        let (rig, limits) = seat_rig(s.vehicle, at);
        p.chase_target = self.seat.map(|v| v.target);
        match self.seat {
            Some(v) => (p.yaw, p.pitch) = (v.yaw, v.pitch),
            // Behind it, as a car's (0x824BFBA8) and a tank's start.
            None => {
                let f = at.transform_vector3(Vec3::Z);
                p.yaw = f.x.atan2(f.z);
            }
        }
        let velocity = s.physics.vehicle_velocity(s.id);
        // She turns nothing: her sticks are the scripts' meanwhile.
        p.chase(at, rig, Vec2::ZERO, velocity, ChaseDrive::default(), dt);
        if let Some((look, base)) = limits {
            p.yaw = turret_clamp(p.yaw, base, look.yaw).0;
        }
        (p.character.position, p.character.velocity) = here;
        SeatView {
            target: p.chase_target.unwrap_or((s.chest, SHARP)),
            yaw: p.yaw,
            pitch: p.pitch,
        }
    }

    /// Whether it cuts to another way of looking at her this tick: at the
    /// start, or once she has been hidden a while.
    fn turn(&mut self, s: &Scene<'_>, seat: &SeatView, reach: f32, first: bool, dt: f32) -> bool {
        let lost_from = |way: Way| {
            let (yaw, pitch) = way.angles(seat);
            let eye = s.chest - forward(yaw, pitch) * reach;
            (lost(s.physics, s.id, eye, s.chest) - SEEN).max(0.0)
        };
        let now = lost_from(self.way);
        self.held += dt;
        self.hidden = if now > 0.0 { self.hidden + dt } else { 0.0 };
        if now == 0.0 || !(first || self.hidden >= HIDDEN_FOR && self.held >= HELD_FOR) {
            return false;
        }
        // Looked for once a while, not every tick she can't be seen.
        self.held = 0.0;
        let cost = |(way, lost): &(Way, f32)| {
            let steeper = PITCHES.iter().position(|&p| p == way.pitch).unwrap_or(0);
            lost * 10.0 + way.turn.abs() / PI + steeper as f32 * 0.1
        };
        let best = TURNS
            .iter()
            .flat_map(|&t| PITCHES.map(|pitch| (t.to_radians(), pitch)))
            .map(|(turn, pitch)| Way { turn, pitch })
            .map(|way| (way, lost_from(way)))
            .min_by(|a, b| cost(a).total_cmp(&cost(b)));
        match best {
            Some((way, l)) if l == 0.0 || l + WORTH < now => {
                self.way = way;
                self.hidden = 0.0;
                !first
            }
            _ => false,
        }
    }
}

impl Way {
    fn angles(&self, seat: &SeatView) -> (f32, f32) {
        (seat.yaw + self.turn, self.pitch.unwrap_or(seat.pitch))
    }
}

impl SeatView {
    fn eye(&self) -> Vec3 {
        self.target.0 - forward(self.yaw, self.pitch) * self.target.1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_engine::pad_camera::CarPreset;
    use m2_engine::tuning::{TankCamera, VehicleTuning};
    use m2_engine::{CollisionShape, StaticKey};
    use m2_math::glam::Quat;

    const DT: f32 = 1.0 / 60.0;

    /// A hijack of a made-up vehicle on level ground, turned `heading`:
    /// its hull (`npc::tests::tank`) is 3 m wide, 2 m high and 6 m long.
    struct Play {
        physics: Physics,
        vehicle: ParkedVehicle,
        id: VehicleId,
        camera: HijackCamera,
        player: Player,
        lines: Vec<HijackShot>,
        cuts: usize,
    }

    impl Play {
        fn new(tracked: bool, tuning: VehicleTuning, heading: f32) -> Self {
            let mut physics = Physics::new();
            physics.add_static(
                StaticKey::Cell(1),
                &CollisionShape::cuboid(Vec3::new(100.0, 0.5, 100.0)),
                Vec3::new(0.0, -0.5, 0.0),
                Quat::IDENTITY,
            );
            let mut vehicle = crate::hijack::tests::truck(0x50, &[]);
            vehicle.spec = crate::npc::tests::tank(tuning);
            vehicle.spec.tracked = tracked;
            if !tracked {
                vehicle.spec.kind = "car".into();
            }
            let id = physics.add_vehicle(&vehicle.spec, Vec3::ZERO, heading);
            vehicle.id = Some(id);
            for _ in 0..60 {
                physics.step(DT);
            }
            Self {
                physics,
                vehicle,
                id,
                camera: HijackCamera::default(),
                player: Player::new(0.0, 0.0, 0.0, None),
                lines: Vec::new(),
                cuts: 0,
            }
        }

        fn tank(heading: f32) -> Self {
            let camera = Some(TankCamera {
                rig: m2_engine::pad_camera::TankRig {
                    distance: 11.5,
                    scale: (1.0, 1.0),
                    focus: [0.0, 1.4, 0.0],
                    focus_rise: 0.0,
                },
                driver: true,
                pitch: -0.15,
                pitch_range: (-0.4, 0.45),
                look: None,
            });
            let tuning = VehicleTuning {
                camera,
                ..Default::default()
            };
            Self::new(true, tuning, heading)
        }

        fn truck(heading: f32) -> Self {
            let car_camera = Some(CarPreset {
                yaw_reset_time: 1.0,
                default_pitch: -0.2,
                spring_strength: 0.3,
                spring_dampening: 0.4,
                first_person: None,
            });
            let tuning = VehicleTuning {
                car_camera,
                ..Default::default()
            };
            Self::new(false, tuning, heading)
        }

        fn world(&self, local: Vec3) -> Vec3 {
            let at = self.physics.vehicle_transform(self.id).unwrap();
            at.transform_point3(local)
        }

        /// Her chest at `local` (the vehicle's space) for `seconds`, as her
        /// game's ticks leave the camera in between.
        fn stay(&mut self, local: Vec3, shown: bool, seconds: f32) {
            let chest = self.world(local);
            let feet = chest - Vec3::Y * 1.3;
            for _ in 0..(seconds / DT).round() as usize {
                self.physics.step(DT);
                // On foot, as `Game::step` has her: no chase camera.
                self.player.chase_target = None;
                self.player.character.position = feet;
                let s = Scene {
                    physics: &self.physics,
                    vehicle: &self.vehicle,
                    id: self.id,
                    chest,
                    shown,
                };
                if let Some(line) = self.camera.step(&mut self.player, &s, DT) {
                    self.cuts += usize::from(line.why == "cut");
                    self.lines.push(line);
                }
                assert_eq!(self.player.character.position, feet, "she stays put");
            }
        }

        /// Stage `name` with her chest at `local`: the camera looks at it,
        /// near, with nothing between.
        fn sees(&mut self, name: &str, local: Vec3) {
            self.camera.stage(name);
            self.stay(local, true, 2.0);
            let (chest, eye) = (self.world(local), self.player.eye());
            let (look, _) = self.player.chase_target.unwrap();
            assert!(look.distance(chest) < 0.05, "{name}: {look} {chest}");
            let far = eye.distance(chest);
            assert!((1.0..=SHARP + 0.05).contains(&far), "{name}: {far}");
            let hidden = lost(&self.physics, self.id, eye, chest);
            assert!(hidden <= SEEN, "{name}: {hidden} m of the line hidden");
            assert!(eye.y > 0.2, "{name}: over the ground, {eye}");
            // In the picture's middle.
            let fov = m2_engine::projection::FOV.to_degrees();
            let v = self.player.view(fov, 16.0 / 9.0);
            let c = v.projection * v.view * chest.extend(1.0);
            assert!(c.w > 0.0, "{name}: ahead of it");
            assert!((c.x / c.w).abs() < 0.05 && (c.y / c.w).abs() < 0.05);
        }

        /// Through every stage; then in through the hatch, hidden: held.
        fn hijack(&mut self, stages: &[(&str, Vec3)]) {
            for &(name, local) in stages {
                self.sees(name, local);
            }
            let (yaw, cuts) = (self.player.yaw, self.cuts);
            self.camera.stage("in");
            self.stay(Vec3::new(0.5, 1.0, 1.0), false, 3.0);
            assert_eq!(self.cuts, cuts, "no cut for one who isn't drawn");
            assert!((self.player.yaw - yaw).abs() < 0.05);
            // Each stage has its line as it starts, and one later.
            for stage in 1..=self.camera.count {
                let told = |why| (self.lines.iter()).any(|l| l.stage == stage && l.why == why);
                assert!(told("start") && told("later"), "stage {stage}");
            }
        }
    }

    /// Up over the front, as a tank's clips go, to the hatch on the roof.
    const TANK: [(&str, Vec3); 4] = [
        ("ahead on the ground", Vec3::new(0.0, 1.3, 4.2)),
        ("on the front deck", Vec3::new(0.4, 3.3, 2.2)),
        ("by the hatch", Vec3::new(-0.8, 3.3, -0.5)),
        ("over the back", Vec3::new(0.0, 3.2, -2.4)),
    ];

    #[test]
    fn a_tanks_hijack_is_seen_through_its_stages() {
        for heading in [0.0, 2.0, -1.2] {
            Play::tank(heading).hijack(&TANK);
        }
    }

    #[test]
    fn a_trucks_hijack_is_seen_through_its_stages() {
        let stages = [
            ("at the left door", Vec3::new(2.1, 1.3, 1.2)),
            ("on the step", Vec3::new(1.9, 2.0, 1.2)),
            ("round the front", Vec3::new(0.0, 1.3, 4.0)),
            ("at the right door", Vec3::new(-2.1, 1.3, 1.2)),
        ];
        for heading in [0.0, 2.0, -1.2] {
            Play::truck(heading).hijack(&stages);
        }
    }

    /// The report (#1742): from the seat's own camera, over 11 m back, the
    /// hull stands before her as she starts up the front. The log says so.
    #[test]
    fn the_seats_own_camera_does_not_see_her_ahead_of_a_tank() {
        let mut p = Play::tank(0.7);
        p.sees(TANK[0].0, TANK[0].1);
        let line = &p.lines[0];
        assert!(line.seat_lost > SEEN, "{}", line.seat_lost);
        assert!(line.seat_eye.distance(line.chest) > 11.0);
        // The seat's: behind the hull, over its middle.
        let look = p.world(Vec3::new(0.0, 1.4, 0.0));
        assert!((line.seat_look - look).length() < 0.05);
        let said = line.to_string();
        assert!(
            said.contains("stage 1 (ahead on the ground) start"),
            "{said}"
        );
    }

    /// Where the seat's way shows her it is kept, and she climbs about in
    /// view of it with no cut and no swing.
    #[test]
    fn the_seats_way_is_held_while_she_is_seen() {
        let mut p = Play::tank(0.5);
        p.sees("roof", Vec3::new(0.0, 3.3, 0.0));
        assert!((p.player.yaw - 0.5).abs() < 0.02, "{}", p.player.yaw);
        assert!((p.player.pitch + 0.15).abs() < 0.02);
        for x in [-0.8, 0.8, -0.8] {
            p.sees("about", Vec3::new(x, 3.3, 0.3));
        }
        assert_eq!(p.cuts, 0);
        assert!((p.player.yaw - 0.5).abs() < 0.02);
    }

    /// A wall close behind her: the camera stays on her side of it.
    #[test]
    fn what_stands_round_the_vehicle_does_not_come_between() {
        let mut p = Play::truck(0.0);
        p.physics.add_static(
            StaticKey::Cell(2),
            &CollisionShape::cuboid(Vec3::new(4.0, 3.0, 0.5)),
            // Clear of the hull, which is 1.5 m out.
            Vec3::new(5.7, 3.0, -1.0),
            Quat::IDENTITY,
        );
        p.physics.step(DT);
        let door = Vec3::new(2.1, 1.3, 1.2);
        p.sees("at the left door", door);
        assert!(p.player.eye().z > -0.5, "{}", p.player.eye());
    }
}
