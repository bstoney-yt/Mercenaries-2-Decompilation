//! What her motorbike is asked and how it turns, for the log (issue 1752,
//! `docs/fidelity/gaps/motorbike-steering.md`): one line of its data as she
//! starts riding it, then a line four times a second while she steers it
//! or it turns. Only a log: it changes nothing.

use m2_engine::physics::frame_steps;
use m2_engine::{Physics, VehicleId, VehicleSpec};
use m2_math::glam::Vec3;

/// Seconds between two lines.
const EVERY: f32 = 0.25;
/// Turning slower than this, radians a second, with nothing asked, it is
/// not worth a line.
const TURNING: f32 = 0.2;

#[derive(Debug, Default)]
pub struct BikeLog {
    on: Option<VehicleId>,
    wait: f32,
}

/// One moment of a ride. Right is positive throughout.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Moment {
    /// The steering asked for, -1..=1, as the pad's handler posts it: the
    /// physics shapes it once more ([`m2_engine::tuning::PlayerCar::steering`]).
    asked: f32,
    /// The left stick's part of it; the rest is the keys'.
    stick: f32,
    throttle: f32,
    /// Its speed ahead, m/s.
    speed: f32,
    /// Its front wheel's angle, radians.
    wheel: f32,
    /// How fast it turns about the vertical, radians a second.
    turn: f32,
    /// How far it leans, radians.
    lean: f32,
    /// The game's tick, seconds: its wheel is worked once in each, for one
    /// physics step ([`Physics::drive`]), so they must be one to one.
    tick: f32,
}

impl Moment {
    fn line(&self) -> String {
        let by = match (self.asked != 0.0, self.stick != 0.0) {
            (false, _) => "none",
            (true, true) if (self.asked - self.stick).abs() < 1e-3 => "stick",
            (true, true) => "stick and keys",
            (true, false) => "keys",
        };
        let (steps, each) = frame_steps(self.tick);
        format!(
            "bike steer: asked {:+.2} by {by} (stick {:+.2}), throttle {:+.2}, {:.0} km/h, \
             wheel {:+.1} deg, turning {:+.0} deg/s, leaning {:+.0} deg (right positive), \
             {steps} step of {:.1} ms",
            self.asked,
            self.stick,
            self.throttle,
            self.speed * 3.6,
            self.wheel.to_degrees(),
            self.turn.to_degrees(),
            self.lean.to_degrees(),
            each * 1000.0,
        )
    }
}

impl BikeLog {
    /// She drives nothing: whatever she gets on next, the same bike too,
    /// has its data told again.
    pub fn leave(&mut self) {
        self.on = None;
    }

    /// Whether she has just got on `id`.
    fn gets_on(&mut self, id: VehicleId) -> bool {
        let new = self.on != Some(id);
        if new {
            self.on = Some(id);
            self.wait = 0.0;
        }
        new
    }

    /// After a tick of `dt` seconds with her driving `id`, a `spec`,
    /// asked to steer `steer` (left positive) and `throttle`, `stick` the
    /// left stick's across (right positive).
    pub fn watch(
        &mut self,
        physics: &Physics,
        id: VehicleId,
        spec: &VehicleSpec,
        (steer, stick, throttle): (f32, f32, f32),
        dt: f32,
    ) {
        if !spec.is_bike() {
            self.leave();
            return;
        }
        if self.gets_on(id) {
            eprintln!("{}", data_line(spec, physics.ai_handling(id)));
        }
        self.wait -= dt;
        let Some(at) = physics.vehicle_transform(id) else {
            return;
        };
        let wheel = (physics.vehicle_wheels(id).iter())
            .map(|w| w.0)
            .find(|a| *a != 0.0)
            .unwrap_or(0.0);
        let now = Moment {
            asked: -steer,
            stick,
            throttle,
            speed: physics.vehicle_speed(id),
            wheel: -wheel,
            turn: -physics.vehicle_spin(id).y,
            // Its +x is its left side: up as it leans right.
            lean: at.transform_vector3(Vec3::X).y.clamp(-1.0, 1.0).asin(),
            tick: dt,
        };
        if self.wait <= 0.0 && (now.asked != 0.0 || now.turn.abs() > TURNING) {
            self.wait = EVERY;
            eprintln!("{}", now.line());
        }
    }
}

/// The data that sets how a bike turns, as read from its template.
fn data_line(spec: &VehicleSpec, ai: bool) -> String {
    let t = &spec.tuning;
    format!(
        "bike data: {}: on the {} handling, {:?}, {:?}, {:?}, {:?}, top {:?} m/s, wheels at {:?}",
        spec.label,
        if ai { "AI" } else { "player's" },
        t.handling,
        t.tyres,
        t.bike,
        t.player_car,
        t.max_speed,
        (spec.ground_wheels().iter())
            .map(|w| (w.centre.z, w.steers))
            .collect::<Vec<_>>(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::CameraConfig;
    use crate::input::{Action, Input};
    use crate::pad::{Mode, Pad};
    use crate::player::Intent;
    use m2_sys::xinput::PadState;

    /// The stick's across reaches a car's steering as the original's pad
    /// handler gives it ([`crate::car_pad`]), a boat's as it is pushed; a
    /// key asks for the whole of it at once.
    #[test]
    fn the_stick_steers_as_the_pad_handler_has_it_and_a_key_steers_fully() {
        use crate::drive_controls::{Kind, asked};
        let steer = |i: &Intent, kind| -asked(i, None, kind, 0.0, 0.016).steer;
        let config = CameraConfig::default();
        for push in [-1.0f32, -0.5, -0.1, 0.0, 0.1, 0.25, 0.5, 1.0] {
            let (mut pad, mut input) = (Pad::default(), Input::default());
            let s = PadState {
                left: [push, 0.0],
                left_raw: [push, 0.0],
                ..PadState::default()
            };
            pad.feed(&mut input, s, Mode::Car, 0.016);
            let i = Intent::from_input(&mut input, &config, false);
            let car = crate::car_pad::steer(push, 0.0);
            assert_eq!((i.car_steer, i.steer_stick), (Some(car), car));
            assert_eq!((steer(&i, Kind::Car), steer(&i, Kind::Boat)), (car, push));
        }
        for (key, way) in [(Action::MoveLeft, -1.0), (Action::MoveRight, 1.0)] {
            // With a pad there or not.
            for pad in [false, true] {
                let mut input = Input::default();
                if pad {
                    Pad::default().feed(&mut input, PadState::default(), Mode::Car, 0.016);
                }
                input.button(key, true);
                let i = Intent::from_input(&mut input, &config, false);
                assert_eq!((steer(&i, Kind::Car), i.steer_stick), (way, 0.0));
            }
        }
    }

    /// Play runs in ticks of [`crate::TICK`] however often it draws, and a
    /// tick is one physics step: the wheel and the balance, worked once a
    /// tick for one step's time, miss none.
    #[test]
    fn a_tick_of_the_game_is_one_physics_step() {
        let tick = crate::TICK.as_secs_f32();
        assert_eq!(frame_steps(tick), (1, tick));
    }

    #[test]
    fn getting_back_on_tells_the_data_again() {
        let mut p = Physics::new();
        let spec = crate::npc::tests::tank(Default::default());
        let id = p.add_vehicle(&spec, Vec3::ZERO, 0.0);
        let mut log = BikeLog::default();
        assert!(log.gets_on(id));
        assert!(!log.gets_on(id));
        log.leave();
        assert!(log.gets_on(id));
    }

    #[test]
    fn a_line_says_who_asked_and_how_it_turns() {
        let m = Moment {
            asked: 0.1,
            stick: 0.1,
            throttle: 1.0,
            speed: 20.0,
            wheel: 0.1,
            turn: 1.0,
            lean: -0.1,
            tick: 1.0 / 60.0,
        };
        assert_eq!(
            m.line(),
            "bike steer: asked +0.10 by stick (stick +0.10), throttle +1.00, 72 km/h, \
             wheel +5.7 deg, turning +57 deg/s, leaning -6 deg (right positive), \
             1 step of 16.7 ms"
        );
        let by = |asked, stick| Moment { asked, stick, ..m }.line();
        assert!(by(1.0, 0.0).contains("by keys"));
        assert!(by(1.0, 0.3).contains("by stick and keys"));
        assert!(by(0.0, 0.0).contains("by none"));
    }
}
