//! `--tank-camera-log`: where her camera is in a tank, one line for each
//! of the game's steps, to lay beside the original's (issue 1550, the
//! camera under the villa's floor). The line is described in
//! `docs/fidelity/gaps/tank-camera-log.md`.
//!
//! Only a log, and the port's own (invented): it reads what the step left
//! and changes nothing. Off unless asked for.

use m2_engine::Physics;
use m2_math::glam::{Mat4, Quat, Vec3};

use crate::player::Player;
use crate::scene::ParkedVehicle;

/// How far down from the camera a floor is looked for, metres (invented).
const FLOOR_REACH: f32 = 1000.0;

/// How far ahead the look-at point is put before the seat's camera has run
/// (the step she sits down in), metres (invented).
const NO_TARGET: f32 = 1.0;

/// One step of the game with her aboard a tank.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Moment {
    /// The game's clock, seconds ([`Physics::time`]).
    time: f32,
    eye: Vec3,
    look: Vec3,
    /// The tank's place and rotation.
    tank: Mat4,
    /// The height of the first fixed surface straight down from the eye.
    floor: Option<f32>,
}

/// A place as the camera logs write it: x,y,z, metres.
pub fn place(p: Vec3) -> String {
    format!("{:.3},{:.3},{:.3}", p.x, p.y, p.z)
}

/// The rotation in `at` as the camera logs write it: a unit quaternion
/// x,y,z,w.
pub fn rotation(at: &Mat4) -> String {
    let q = Quat::from_mat4(at).normalize();
    // A rotation and its negative are the same: always told one way.
    let q = if q.w < 0.0 { -q } else { q };
    format!("{:.5},{:.5},{:.5},{:.5}", q.x, q.y, q.z, q.w)
}

impl std::fmt::Display for Moment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "tank camera: time={:.4} eye={} look={} tank={} rot={} floor=",
            self.time,
            place(self.eye),
            place(self.look),
            place(self.tank.w_axis.truncate()),
            rotation(&self.tank),
        )?;
        match self.floor {
            Some(y) => write!(f, "{y:.3}"),
            None => f.write_str("none"),
        }
    }
}

/// The line for the step just run, if she sits in a tank: a vehicle of the
/// kind `tank`, or one whose seat has a `CameraTank`.
pub fn line(physics: &Physics, player: &Player, vehicles: &[ParkedVehicle]) -> Option<String> {
    let v = vehicles.get(player.driving?)?;
    if v.spec.kind != "tank" && v.spec.tuning.camera.is_none() {
        return None;
    }
    let tank = physics.vehicle_transform(v.id?)?;
    let eye = player.eye();
    let ahead = player.chase_target.map_or(NO_TARGET, |(_, d)| d);
    let floor = physics
        .cast_ray_fixed(eye, Vec3::NEG_Y, FLOOR_REACH)
        .map(|(down, _)| eye.y - down);
    let now = Moment {
        time: physics.time(),
        eye,
        look: eye + player.camera_forward() * ahead,
        tank,
        floor,
    };
    Some(now.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::{ChaseDrive, ChaseRig};
    use m2_engine::physics::{CollisionShape, StaticKey};
    use m2_engine::tuning::{TankCamera, VehicleTuning};
    use m2_math::glam::Vec2;

    const DT: f32 = 1.0 / 60.0;
    /// The test floor's height, and nothing is under it.
    const FLOOR: f32 = 10.0;

    #[test]
    fn a_line_holds_every_field_in_its_place() {
        let turn = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let m = Moment {
            time: 12.5,
            eye: Vec3::new(1.0, 12.25, -3.0),
            look: Vec3::new(1.5, 11.0, 8.0),
            tank: Mat4::from_rotation_translation(turn, Vec3::new(1.0, 10.0, 7.0)),
            floor: Some(9.875),
        };
        let start = "tank camera: time=12.5000 eye=1.000,12.250,-3.000 look=1.500,11.000,8.000 \
                     tank=1.000,10.000,7.000 rot=0.00000,0.70711,0.00000,0.70711";
        assert_eq!(m.to_string(), format!("{start} floor=9.875"));
        let bare = Moment { floor: None, ..m };
        assert_eq!(bare.to_string(), format!("{start} floor=none"));
    }

    /// What follows `name=` in a line, as numbers.
    fn field(line: &str, name: &str) -> Vec<f32> {
        let start = format!("{name}=");
        let word = line.split(' ').find_map(|w| w.strip_prefix(&start));
        let numbers = word.unwrap_or_else(|| panic!("no {name} in {line}"));
        numbers.split(',').map(|n| n.parse().unwrap()).collect()
    }

    /// Her in a tank standing on a floor with nothing under it.
    fn aboard(kind: &str, camera: bool) -> (Physics, Player, Vec<ParkedVehicle>) {
        let mut physics = Physics::new();
        let h = 100.0;
        let corners = [(-h, -h), (h, -h), (h, h), (-h, h)].map(|(x, z)| Vec3::new(x, 0.0, z));
        physics.add_static(
            StaticKey::Cell(1),
            &CollisionShape::mesh(&corners, &[[0, 1, 2], [0, 2, 3]]).unwrap(),
            Vec3::Y * FLOOR,
            Quat::IDENTITY,
        );
        // The camera's numbers are made up for the test.
        let mut spec = crate::npc::tests::tank(VehicleTuning {
            camera: camera.then_some(TankCamera {
                rig: m2_engine::pad_camera::TankRig {
                    distance: 11.5,
                    scale: (1.0, 1.0),
                    focus: [0.0, 3.0, 0.0],
                    focus_rise: 0.0,
                },
                driver: true,
                pitch: -0.15,
                pitch_range: (-0.4, 0.45),
                look: None,
            }),
            ..Default::default()
        });
        spec.kind = kind.to_owned();
        let id = physics.add_vehicle(&spec, Vec3::Y * (FLOOR + 0.1), 0.6);
        physics.step(DT);
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        player.driving = Some(0);
        player.seated = true;
        let vehicles = vec![crate::traffic::tests::parked(spec, id, 0x50)];
        (physics, player, vehicles)
    }

    /// The view she is shown (its near plane with it), her camera and the
    /// tank after a frame, to the last bit.
    fn state(physics: &Physics, p: &Player, v: &ParkedVehicle) -> Vec<u32> {
        let tank = physics.vehicle_transform(v.id.unwrap()).unwrap();
        let mut all = tank.to_cols_array().to_vec();
        let view = p.view(60.0, 16.0 / 9.0);
        all.extend(view.view.to_cols_array());
        all.extend(view.projection.to_cols_array());
        for at in [p.eye(), p.camera_forward()] {
            all.extend(at.to_array());
        }
        all.extend([p.yaw, p.pitch, view.near, physics.time()]);
        all.into_iter().map(f32::to_bits).collect()
    }

    /// The tank driven off, the view swung about and, half a second in,
    /// up in one frame so that the eye goes under the floor (issue 1550).
    /// The frames' states, and the lines if they are asked for.
    fn ride(log: bool) -> (Vec<Vec<u32>>, Vec<String>) {
        let (mut physics, mut p, vehicles) = aboard("tank", true);
        let v = &vehicles[0];
        let (id, rig) = (v.id.unwrap(), ChaseRig::of(&v.spec));
        let (mut states, mut lines) = (Vec::new(), Vec::new());
        for frame in 0..150 {
            let controls = m2_engine::VehicleControls {
                throttle: 0.5,
                steer: 0.2,
                ..Default::default()
            };
            physics.drive(id, controls);
            physics.step(DT);
            let at = physics.vehicle_transform(id).unwrap();
            let look = Vec2::new(0.01, if frame == 30 { 1.0 } else { 0.0 });
            let velocity = physics.vehicle_velocity(id);
            p.chase(at, rig, look, velocity, ChaseDrive::default(), DT);
            p.keep_chase_clear(&physics, id, v.spec.bounds, true, DT);
            if log {
                lines.extend(line(&physics, &p, &vehicles));
            }
            states.push(state(&physics, &p, v));
        }
        (states, lines)
    }

    #[test]
    fn the_camera_moves_the_same_with_the_log_on_and_off() {
        let (off, none) = ride(false);
        let (on, lines) = ride(true);
        assert!(none.is_empty());
        assert_eq!(lines.len(), on.len(), "a line each frame");
        assert_eq!(off, on);
        // It did move, or this shows nothing.
        assert!(on.windows(2).all(|w| w[0] != w[1]));
    }

    /// Every field on every frame; the floor's height while the eye is
    /// over it, `none` while it is under it with nothing below.
    #[test]
    fn a_ride_tells_the_floor_and_when_there_is_none() {
        let (_, lines) = ride(true);
        let mut under = 0;
        let mut last = 0.0;
        for l in &lines {
            let time = field(l, "time")[0];
            assert!(time > last, "{l}");
            last = time;
            let [eye, look, tank] = ["eye", "look", "tank"].map(|n| Vec3::from_slice(&field(l, n)));
            assert!((eye.distance(look) - 11.5).abs() < 0.01, "{l}");
            assert!((tank.y - FLOOR).abs() < 0.5, "{l}");
            assert_eq!(field(l, "rot").len(), 4, "{l}");
            if l.ends_with(" floor=none") {
                assert!(eye.y < FLOOR + 0.001, "{l}");
                under += 1;
            } else {
                assert!((field(l, "floor")[0] - FLOOR).abs() < 0.002, "{l}");
                assert!(eye.y > FLOOR - 0.001, "{l}");
            }
        }
        assert!((5..60).contains(&under), "{under} frames under the floor");
    }

    #[test]
    fn only_a_tank_has_lines() {
        let told = |kind, camera| {
            let (physics, p, vehicles) = aboard(kind, camera);
            line(&physics, &p, &vehicles).is_some()
        };
        assert!(told("tank", true) && told("tank", false));
        assert!(told("apc", true), "its seat has a tank's camera");
        assert!(!told("apc", false) && !told("car", false));
        // On foot beside it.
        let (physics, mut p, vehicles) = aboard("tank", true);
        p.driving = None;
        assert_eq!(line(&physics, &p, &vehicles), None);
    }
}
