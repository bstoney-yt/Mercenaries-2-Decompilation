//! `--hijack-camera-log`: where the camera is while she hijacks a vehicle,
//! one line a frame, to lay beside the original's (issue 1742, the
//! hijack's camera angles). The line is described in
//! `docs/fidelity/gaps/hijack-camera-log.md`.
//!
//! Only a log, and the port's own (invented): it reads what
//! [`crate::hijack_camera`] left and changes nothing. Off unless asked for.
//! The `hijack camera:` lines ([`crate::camera_log::HijackShot`]), a few a
//! stage, come with it or without.

use m2_math::glam::{Mat4, Vec3};

use crate::hijack_camera::{HijackCamera, Scene};
use crate::player::Player;
use crate::tank_camera_log::{place, rotation};

/// One frame of a hijack.
#[derive(Clone, Debug, PartialEq)]
struct Moment {
    /// The game's clock, seconds ([`m2_engine::Physics::time`]).
    time: f32,
    /// How many actions the scripts have given her, and the latest's name.
    stage: u32,
    action: String,
    eye: Vec3,
    look: Vec3,
    chest: Vec3,
    /// The vehicle's place and rotation.
    vehicle: Mat4,
}

impl std::fmt::Display for Moment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Always one word: the fields are parted by spaces.
        let action = self.action.split_whitespace().collect::<Vec<_>>().join("_");
        let action = if action.is_empty() { "none" } else { &action };
        write!(
            f,
            "hijack frame: time={:.4} stage={} action={action} eye={} look={} chest={} vehicle={} rot={}",
            self.time,
            self.stage,
            place(self.eye),
            place(self.look),
            place(self.chest),
            place(self.vehicle.w_axis.truncate()),
            rotation(&self.vehicle),
        )
    }
}

/// The line for the frame `camera` has just run in `s`, with `player`'s
/// camera as it left it. None if the vehicle is gone from the physics: the
/// camera did not run then.
pub fn line(s: &Scene<'_>, camera: &HijackCamera, player: &Player) -> Option<String> {
    let vehicle = s.physics.vehicle_transform(s.id)?;
    let (look, _) = player.chase_target?;
    let (stage, action) = camera.now();
    let now = Moment {
        time: s.physics.time(),
        stage,
        action: action.to_owned(),
        eye: player.eye(),
        look,
        chest: s.chest,
        vehicle,
    };
    Some(now.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_engine::Physics;
    use m2_math::glam::Quat;

    #[test]
    fn a_line_holds_every_field_in_its_place() {
        let turn = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let m = Moment {
            time: 12.5,
            stage: 2,
            action: "ClimbUp".into(),
            eye: Vec3::new(1.0, 12.25, -3.0),
            look: Vec3::new(1.5, 11.0, 0.5),
            chest: Vec3::new(1.5, 11.25, 0.75),
            vehicle: Mat4::from_rotation_translation(turn, Vec3::new(1.0, 10.0, 7.0)),
        };
        let rest = "eye=1.000,12.250,-3.000 look=1.500,11.000,0.500 chest=1.500,11.250,0.750 \
                    vehicle=1.000,10.000,7.000 rot=0.00000,0.70711,0.00000,0.70711";
        let start = "hijack frame: time=12.5000";
        assert_eq!(
            m.to_string(),
            format!("{start} stage=2 action=ClimbUp {rest}")
        );
        let action = "Climb up ".to_owned();
        let spaced = Moment {
            action,
            ..m.clone()
        };
        assert_eq!(
            spaced.to_string(),
            format!("{start} stage=2 action=Climb_up {rest}")
        );
        let (stage, action) = (0, String::new());
        let before = Moment { stage, action, ..m };
        assert_eq!(
            before.to_string(),
            format!("{start} stage=0 action=none {rest}")
        );
    }

    /// The fields are the scene's own, and `look` is on the middle line of
    /// the view, as the note says.
    #[test]
    fn the_line_tells_the_camera_as_it_was_left() {
        let mut physics = Physics::new();
        let mut truck = crate::hijack::tests::truck(0x50, &[]);
        let at = Vec3::new(4.0, 10.0, -2.0);
        let id = physics.add_vehicle(&truck.spec, at, 0.6);
        truck.id = Some(id);
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        let mut camera = HijackCamera::default();
        camera.stage("ClimbUp");
        let s = Scene {
            physics: &physics,
            vehicle: &truck,
            id,
            chest: at + Vec3::new(2.5, 1.5, 1.0),
            shown: true,
        };
        camera.step(&mut p, &s, 1.0 / 60.0);
        let (look, _) = p.chase_target.unwrap();
        assert_eq!(
            line(&s, &camera, &p).unwrap(),
            format!(
                "hijack frame: time={:.4} stage=1 action=ClimbUp eye={} look={} chest={} vehicle={} rot={}",
                physics.time(),
                place(p.eye()),
                place(look),
                place(s.chest),
                place(at),
                rotation(&Mat4::from_rotation_y(0.6)),
            )
        );
        let way = (look - p.eye()).normalize();
        assert!(way.dot(p.camera_forward()) > 0.99999, "{way}");
        // The vehicle gone: the camera did not run, and there is no line.
        let gone = Physics::new();
        let s = Scene {
            physics: &gone,
            ..s
        };
        assert_eq!(line(&s, &camera, &p), None);
    }
}
