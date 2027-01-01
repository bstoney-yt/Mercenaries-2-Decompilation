//! What her controls ask of the vehicle she drives, and what they tell its
//! camera: the step between an [`Intent`] and the vehicle's physics.
//!
//! From the 360 code (`docs/fidelity/player-slot.md`):
//! - **A tank** (`TankInputCtl_PostPadInput` 0x82430CD8): the throttle is
//!   the larger of the left stick's along and the A/X axis, but the camera
//!   hears of the A/X axis alone (message 0x35924710 on its queue
//!   0x831BAAE0). So driving on the stick never lines the view up behind
//!   the hull ([`m2_engine::pad_camera::TankView`]); driving on A or X does.
//! - **A helicopter** (0x824307C0): ahead and across from the left stick
//!   turned by the camera, and its turn from the right stick's across. Its
//!   camera takes the right stick's up and down only (0x824C2480), and its
//!   yaw trails the helicopter's
//!   ([`m2_engine::pad_camera::HeliFollow`]). So the right stick across
//!   turns the view by turning the helicopter.
//!
//! **Invented** (what the original does is unknown,
//! `docs/fidelity/gaps/look-while-steering.md`):
//! - The keys that drive a tank stand for the left stick, not for A and X, as
//!   far as the camera goes, so that the mouse's look stays while they are
//!   held.
//! - How the right stick's across becomes the helicopter's turn: the camera's
//!   dead zone ([`m2_engine::pad_camera::stick`]), then straight.
//! - The mouse turns the helicopter by its turn this tick over the fastest
//!   turn.

use m2_engine::tuning::FlightTuning;
use m2_math::glam::Mat4;

use crate::player::Intent;

/// The drive axis a tank's camera hears of (message 0x35924710), -1..=1.
/// Only [`asked`] makes one other than none, so that the throttle, which the
/// left stick is in, can't be handed to the camera in its place.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CameraDrive(f32);

impl CameraDrive {
    pub fn axis(self) -> f32 {
        self.0
    }
}

/// What kind she drives, as the original's pad handlers part them (a
/// helicopter goes by its flight tuning instead).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Car,
    Boat,
    Tank,
}

impl Kind {
    pub fn of(spec: &m2_engine::VehicleSpec) -> Self {
        if spec.tracked {
            Kind::Tank
        } else if spec.is_boat() {
            Kind::Boat
        } else {
            Kind::Car
        }
    }
}

/// The stick look of the driver's seat's tank camera on `spec`, if it has
/// one. The 360 picks a seat's camera by the seat's own records (0x8243EAC0),
/// its `CameraTank` first, however the vehicle drives: so a ZBD2000, whose
/// wheels the port drives as a car's, looks round as a tank. A vehicle that
/// is not tracked and has the camera for its gunner alone (a LAV III) keeps
/// the car's look for its driver.
pub fn tank_look(spec: &m2_engine::VehicleSpec) -> Option<m2_engine::pad_camera::TankLookTuning> {
    let camera = spec.tuning.camera?;
    (spec.tracked || camera.driver).then_some(camera.look)?
}

/// What the vehicle is asked, each -1..=1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Asked {
    /// Ahead (the throttle).
    pub ahead: f32,
    /// Across to the right: a helicopter's slide.
    pub across: f32,
    /// The steering, left positive; a car's as the original's pad handler
    /// posts it ([`crate::car_pad`]).
    pub steer: f32,
    /// The throttle the engine's sound and the rest of the game go by.
    pub throttle: f32,
    /// What a tank's camera hears of it.
    pub camera_drive: CameraDrive,
}

/// What `intent` asks this tick of `dt` seconds: of a helicopter (`heli`,
/// its flight tuning and where it is) with the view turned to `yaw`, of a
/// `kind` otherwise. Only a car, motorbikes too, takes the stick through
/// the car's pad handler; a boat takes it as it is (0x824301A0).
pub fn asked(
    intent: &Intent,
    heli: Option<(FlightTuning, Mat4)>,
    kind: Kind,
    yaw: f32,
    dt: f32,
) -> Asked {
    let [across, along] = intent.movement.to_array();
    if let Some((f, at)) = heli {
        let (ahead, right) = crate::game::heli_sticks(intent.movement, yaw, at);
        // A look to the right turns the yaw back, and so does the steering.
        let mouse = intent.look.x / dt.max(1e-3) / f.yaw.max(1e-3);
        return Asked {
            ahead,
            across: right,
            steer: (mouse - intent.heli_turn).clamp(-1.0, 1.0),
            throttle: along,
            camera_drive: CameraDrive::default(),
        };
    }
    if let Some([stick, pedals]) = intent.pedals.filter(|_| kind == Kind::Tank) {
        let (ahead, across) = crate::tank_pad::drive(across, stick, pedals);
        return Asked {
            ahead,
            across,
            steer: -across,
            throttle: ahead,
            camera_drive: CameraDrive(intent.pad_pedals),
        };
    }
    let steer = match (kind, intent.car_steer) {
        (Kind::Car, Some(s)) => s,
        _ => across,
    };
    Asked {
        ahead: along,
        across,
        steer: -steer,
        throttle: along,
        camera_drive: CameraDrive(along),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::CameraConfig;
    use crate::input::{Action, Input};
    use crate::pad::{Mode, Pad};
    use crate::player::{ChaseDrive, ChaseRig, Player};
    use m2_engine::pad_camera::{HeliLookTuning, TankLookTuning};
    use m2_engine::tuning::TankCamera;
    use m2_math::glam::{Quat, Vec3};
    use m2_sys::xinput::{PadState, buttons as xb};

    const DT: f32 = 1.0 / 60.0;

    /// She drives a tank whose hull turns as it is steered, her pad or keys
    /// read, asked and shown to the camera in the order of play (`State` in
    /// main.rs, then `Game::step`).
    struct Tank {
        pad: Pad,
        input: Input,
        player: Player,
        rig: ChaseRig,
        look: TankLookTuning,
        heading: f32,
        camera_drive: CameraDrive,
        throttle: f32,
    }

    impl Tank {
        fn new() -> Self {
            // The LAV III's look: 0.1 and 0.1, keeps 0.975, 0.9 and 0.8.
            let look = TankLookTuning {
                yaw_speed: 0.1,
                pitch_speed: 0.1,
                keep: [0.975, 0.9, 0.8],
            };
            let mut spec = crate::npc::tests::tank(Default::default());
            spec.tracked = true;
            spec.tuning.camera = Some(TankCamera {
                rig: m2_engine::pad_camera::TankRig {
                    distance: 11.5,
                    scale: (1.0, 1.0),
                    focus: [0.0, 2.9, 0.0],
                    focus_rise: 0.0,
                },
                driver: true,
                pitch: -0.15,
                pitch_range: (-0.4, 0.45),
                look: Some(look),
            });
            let mut t = Self {
                pad: Pad::default(),
                input: Input::default(),
                player: Player::new(0.0, 0.0, 0.0, None),
                rig: ChaseRig::of(&spec),
                look,
                heading: 0.0,
                camera_drive: CameraDrive::default(),
                throttle: 0.0,
            };
            t.tick(PadState::default(), (0.0, 0.0), false, DT);
            t
        }

        fn tick(&mut self, s: PadState, mouse: (f64, f64), reset: bool, dt: f32) {
            self.read(s, dt);
            self.input.mouse_motion(mouse.0, mouse.1);
            self.step(reset, dt);
        }

        /// A frame's reading of the pad.
        fn read(&mut self, s: PadState, dt: f32) {
            self.pad
                .drives_tank(Some(self.look), self.camera_drive, Some(&mut self.player));
            self.pad.feed(&mut self.input, s, Mode::Tank, f64::from(dt));
        }

        /// A tick of the game.
        fn step(&mut self, reset: bool, dt: f32) {
            let mut intent = Intent::from_input(&mut self.input, &CameraConfig::default(), true);
            intent.camera_reset = reset;
            let a = asked(&intent, None, Kind::Tank, self.player.yaw, dt);
            self.camera_drive = a.camera_drive;
            self.throttle = a.throttle;
            self.heading += a.steer * 0.8 * dt;
            self.player.chase(
                Mat4::from_rotation_y(self.heading),
                self.rig,
                intent.look,
                Vec3::ZERO,
                ChaseDrive::of(&intent, self.camera_drive),
                dt,
            );
        }

        fn hold(&mut self, s: PadState, seconds: f32) {
            for _ in 0..(seconds / DT).round() as usize {
                self.tick(s, (0.0, 0.0), false, DT);
            }
        }
    }

    /// In a ZBD2000 the view turned at the car camera's 2 rad/s, 115 degrees
    /// a second. By its seat's own camera (0x8243EAC0, 0x824C86E0) it is
    /// 0.04 x 30 rad/s, 68.75, whatever the vehicle drives on.
    #[test]
    fn a_wheeled_one_with_a_tank_camera_looks_round_by_its_seat() {
        let speed = |tracked, driver| {
            let mut t = Tank::new();
            let mut spec = crate::npc::tests::tank(Default::default());
            spec.tracked = tracked;
            let look = TankLookTuning {
                yaw_speed: 0.04,
                pitch_speed: 0.03,
                keep: [0.985, 0.98, 0.95],
            };
            spec.tuning.camera = Some(TankCamera {
                rig: Default::default(),
                driver,
                pitch: -0.2,
                pitch_range: (-0.5, 0.3),
                look: Some(look),
            });
            t.pad.drives_tank(tank_look(&spec), t.camera_drive, None);
            let mode = Mode::of_vehicle(false, tracked);
            let mut turned = 0.0;
            for _ in 0..600 {
                let s = sticks([0.0, 0.0], [1.0, 0.0]);
                t.pad.feed(&mut t.input, s, mode, f64::from(DT));
                turned = t.input.take_pad_turn().0;
            }
            turned.to_degrees() / f64::from(DT)
        };
        for tracked in [true, false] {
            let v = speed(tracked, true);
            assert!((v - 68.75).abs() < 0.5, "{tracked}: {v}");
        }
        // The camera is its gunner's alone: the driver's look stays a car's.
        let v = speed(false, false);
        assert!((v - 114.6).abs() < 0.5, "{v}");
    }

    /// Its seat's camera hears the pad alike on wheels and on tracks: the
    /// inertia, the pitch dropped at a limit, and the line-up on A and on R3.
    #[test]
    fn a_tank_camera_hears_the_pad_alike_on_wheels_and_on_tracks() {
        let run = |mode| {
            let mut t = Tank::new();
            let mut said = Vec::new();
            for frame in 0..120 {
                let mut s = sticks([0.0, 0.0], [0.8, 0.6]);
                s.buttons = match frame {
                    40 => xb::RIGHT_THUMB,
                    80..=90 => xb::A,
                    _ => 0,
                };
                t.player.tank_pitch_held = frame == 60;
                let drive = CameraDrive(f32::from(u8::from(s.buttons == xb::A)));
                t.pad.drives_tank(Some(t.look), drive, Some(&mut t.player));
                t.pad.feed(&mut t.input, s, mode, f64::from(DT));
                said.push((t.input.tank_stick().unwrap(), t.input.take_pad_turn()));
            }
            said
        };
        let wheels = run(Mode::Car);
        assert_eq!(wheels, run(Mode::Tank));
        let eased = |frame: usize| wheels[frame].0;
        // It eases in; the reset, a limit and A each drop what it had.
        assert!(eased(0)[0] < 0.2 && eased(39)[0] > 0.3);
        assert!(eased(40)[0] < 0.2 && eased(40)[1] < 0.2);
        assert!(eased(60)[1] < 0.5 * eased(59)[1] && eased(60)[0] > eased(59)[0]);
        assert!(eased(85)[0] < 0.2);
    }

    fn sticks(left: [f32; 2], right: [f32; 2]) -> PadState {
        PadState {
            left,
            right,
            right_raw: right,
            ..PadState::default()
        }
    }

    /// Play test 2026-12-24 (#1744): in a Puma the view locked as soon as
    /// the left stick moved.
    #[test]
    fn a_tank_driven_on_the_stick_looks_round_as_a_parked_one_does() {
        let mut parked = Tank::new();
        parked.hold(sticks([0.0, 0.0], [1.0, 0.0]), 0.75);
        let mut driven = Tank::new();
        driven.hold(sticks([0.7, 1.0], [1.0, 0.0]), 0.75);
        assert_eq!(driven.throttle, 1.0);
        assert!(driven.heading < -0.2, "it steers: {}", driven.heading);
        assert!(parked.player.yaw < -1.0, "{}", parked.player.yaw);
        assert_eq!(driven.player.yaw, parked.player.yaw);
        // The look let go, still driving and steering: the view stays
        // (the eased input's tail apart), not back behind the hull.
        driven.hold(sticks([0.7, 1.0], [0.0, 0.0]), 0.5);
        let at = driven.player.yaw;
        driven.hold(sticks([0.7, 1.0], [0.0, 0.0]), 1.0);
        assert!((driven.player.yaw - at).abs() < 0.01, "{at}");
        // Up and down while driving too.
        let pitch = driven.player.pitch;
        driven.hold(sticks([-0.7, 1.0], [0.0, 1.0]), 0.25);
        assert!(driven.player.pitch > pitch + 0.1);
    }

    /// 0x824C8AD0: A (or X) held drops the eased input every frame, so a
    /// full stick turns the view at what one frame of the 360's eases in;
    /// at any rate the port draws at. Let go, the view lines up.
    #[test]
    fn a_tank_driven_on_a_looks_slowly_and_lines_up_when_the_look_is_let_go() {
        let a = |right| PadState {
            buttons: xb::A,
            ..sticks([0.0, 0.0], right)
        };
        for rate in [30.0, 60.0, 144.0] {
            let mut t = Tank::new();
            for _ in 0..rate as usize {
                t.tick(a([1.0, 0.0]), (0.0, 0.0), false, 1.0 / rate);
            }
            // 0.1 x 30 x (1 - 0.9^2) = 0.57 rad/s.
            assert!(
                (t.player.yaw + 0.57).abs() < 0.06,
                "{rate}: {}",
                t.player.yaw
            );
            t.hold(a([0.0, 0.0]), 1.0);
            assert!(t.player.yaw.abs() < 0.05, "{rate}: {}", t.player.yaw);
        }
        // Drawn 30 times a second: two ticks of the game to a reading.
        let mut t = Tank::new();
        for _ in 0..30 {
            t.read(a([1.0, 0.0]), DT * 2.0);
            t.step(false, DT);
            t.step(false, DT);
        }
        assert!((t.player.yaw + 0.57).abs() < 0.06, "{}", t.player.yaw);
    }

    #[test]
    fn a_tank_driven_on_the_keys_looks_where_the_mouse_puts_the_view() {
        let mut t = Tank::new();
        t.input.button(Action::MoveForward, true);
        t.input.button(Action::MoveRight, true);
        let per_count = CameraConfig::default().mouse_sensitivity;
        for _ in 0..60 {
            t.tick(PadState::default(), (5.0, 0.0), false, DT);
        }
        let want = -300.0 * per_count;
        assert_eq!(t.throttle, 1.0);
        assert!((t.player.yaw - want).abs() < 1e-3, "{}", t.player.yaw);
        for _ in 0..60 {
            t.tick(PadState::default(), (0.0, 0.0), false, DT);
        }
        assert!((t.player.yaw - want).abs() < 1e-3, "{}", t.player.yaw);
        // The camera reset lines it up; the mouse moved ends that at once,
        // whether or not a pad was read this frame.
        t.tick(PadState::default(), (0.0, 0.0), true, DT);
        let at = t.player.yaw;
        t.tick(PadState::default(), (5.0, 0.0), false, DT);
        assert!((t.player.yaw - (at - 5.0 * per_count)).abs() < 1e-5);
        let at = t.player.yaw;
        t.tick(PadState::default(), (0.0, 0.0), false, DT);
        assert_eq!(t.player.yaw, at);
    }

    /// She flies a helicopter on level ground, by the flight schema's
    /// defaults and an MD-500's camera.
    struct Heli {
        physics: m2_engine::Physics,
        id: m2_engine::physics::VehicleId,
        pad: Pad,
        input: Input,
        player: Player,
        rig: ChaseRig,
        /// The furthest the view trailed the helicopter's heading, and the
        /// heading now.
        trail: f32,
        heading: f32,
    }

    impl Heli {
        fn flying() -> Self {
            let mut physics = m2_engine::Physics::new();
            physics.add_static(
                m2_engine::StaticKey::Object(1),
                &m2_engine::CollisionShape::cuboid(Vec3::new(500.0, 0.5, 500.0)),
                Vec3::new(0.0, -0.5, 0.0),
                Quat::IDENTITY,
            );
            let look = HeliLookTuning {
                pitch_speed: 2.8,
                pitch: (-0.5, 1.0),
                cushion: 1.7,
                keep: [0.7, 0.7, 0.5],
                yaw_lag: 0.9,
                roll_amp: 0.65,
                roll_lag: 0.95,
                pitch_amp: 0.75,
                pitch_lag: 0.95,
            };
            let mut spec = crate::npc::tests::tank(Default::default());
            spec.kind = m2_engine::vehicle::HELICOPTER.to_owned();
            spec.wheels = Vec::new();
            spec.tracked = false;
            spec.tuning.flight = Some(FlightTuning::DEFAULT);
            spec.tuning.chase = Some((12.0, 0.25));
            spec.tuning.heli_camera = Some(look);
            let id = physics.add_vehicle(&spec, Vec3::ZERO, 0.0);
            physics.set_driver(id, Some(m2_engine::Driver::Player));
            let mut pad = Pad::default();
            pad.heli_tuning = Some(look);
            let mut h = Self {
                physics,
                id,
                pad,
                input: Input::default(),
                player: Player::new(0.0, 0.0, 0.0, None),
                rig: ChaseRig::of(&spec),
                trail: 0.0,
                heading: 0.0,
            };
            // A held: the rotor up to speed and off the ground.
            let up = PadState {
                buttons: xb::A,
                ..PadState::default()
            };
            h.hold(up, (0.0, 0.0), 8.0);
            h.hold(PadState::default(), (0.0, 0.0), 1.0);
            h.trail = 0.0;
            h
        }

        fn hold(&mut self, s: PadState, mouse: (f64, f64), seconds: f32) {
            for _ in 0..(seconds / DT).round() as usize {
                self.pad.pitch = self.player.pitch - self.player.heli_lift;
                self.pad
                    .feed(&mut self.input, s, Mode::Helicopter, f64::from(DT));
                self.input.mouse_motion(mouse.0, mouse.1);
                let intent = Intent::from_input(&mut self.input, &CameraConfig::default(), true);
                let at = self.physics.vehicle_transform(self.id).unwrap();
                let heli = Some((FlightTuning::DEFAULT, at));
                let a = asked(&intent, heli, Kind::Car, self.player.yaw, DT);
                self.physics.strafe(self.id, a.across);
                self.physics.drive(
                    self.id,
                    m2_engine::VehicleControls {
                        throttle: a.ahead,
                        steer: a.steer,
                        brake: false,
                        foot_brake: 0.0,
                        parked: false,
                    },
                );
                self.physics
                    .fly(self.id, f32::from(u8::from(intent.hold_jump)));
                self.physics.step_frame(DT);
                let at = self.physics.vehicle_transform(self.id).unwrap();
                self.player.chase(
                    at,
                    self.rig,
                    intent.look,
                    self.physics.vehicle_velocity(self.id),
                    ChaseDrive::of(&intent, a.camera_drive),
                    DT,
                );
                let f = at.transform_vector3(Vec3::Z);
                self.heading = f.x.atan2(f.z);
                self.trail = self.trail.max((self.player.yaw - self.heading).abs());
            }
        }
    }

    /// Play test 2026-12-24 (#1744): in a Kestrel the right stick across did
    /// nothing at all. The 360 turns the helicopter with it (0x824307C0),
    /// and the view trails the turn (0x824C1EB0).
    #[test]
    fn a_helicopter_turns_by_the_right_stick_with_its_view_trailing_it() {
        let mut h = Heli::flying();
        let (heading, pitch) = (h.heading, h.player.pitch - h.player.heli_lift);
        // Flying ahead and to the left, looking right and down at once.
        h.hold(sticks([-0.5, 1.0], [0.75, -0.75]), (0.0, 0.0), 2.0);
        assert!(h.heading < heading - 0.2, "to the right: {}", h.heading);
        assert!(h.player.pitch - h.player.heli_lift < pitch - 0.1);
        assert!(h.trail > 0.02 && h.trail < 0.5, "{}", h.trail);
        // Let go, the view comes back behind it: the 360 has no look of its
        // own to the side.
        h.hold(sticks([0.0, 0.0], [0.0, 0.0]), (0.0, 0.0), 2.0);
        assert!((h.player.yaw - h.heading).abs() < 0.02);
        // The left stick alone slides it and does not turn it.
        let heading = h.heading;
        h.hold(sticks([1.0, 0.0], [0.0, 0.0]), (0.0, 0.0), 1.0);
        assert!((h.heading - heading).abs() < 0.05, "{}", h.heading);
    }

    #[test]
    fn a_helicopter_turns_by_the_mouse_the_way_the_stick_turns_it() {
        let mut h = Heli::flying();
        let heading = h.heading;
        h.input.button(Action::MoveForward, true);
        h.hold(PadState::default(), (5.0, 0.0), 2.0);
        assert!(h.heading < heading - 0.2, "to the right: {}", h.heading);
        assert!(h.trail > 0.02 && h.trail < 0.5, "{}", h.trail);
    }

    /// The other ways of driving are as they were: a car, and an intent not
    /// read from the controls (the autoplay's), whose tank's view lines up
    /// as it drives.
    #[test]
    fn a_car_and_the_autoplay_s_tank_go_by_the_movement() {
        let intent = Intent {
            movement: m2_math::glam::Vec2::new(0.5, 1.0),
            ..Intent::default()
        };
        for kind in [Kind::Car, Kind::Boat, Kind::Tank] {
            let a = asked(&intent, None, kind, 0.0, DT);
            assert_eq!((a.ahead, a.steer, a.throttle), (1.0, -0.5, 1.0));
            assert_eq!(a.camera_drive.axis(), 1.0);
        }
    }
}
