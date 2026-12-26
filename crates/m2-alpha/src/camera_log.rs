//! What the log says of the scripts' camera: where the node it is on
//! stands, which way it looks and who is in view. For play tests, as no
//! test here has the game's clips; nothing acts on it.
//! A hijack's camera has a line of its own ([`HijackShot`]).
//!
//! A line comes when the camera is put on a node or its clip changes,
//! when the node jumps (a cut inside a clip) and every few seconds
//! between. The distances and times are the port's own (invented).

use std::collections::HashMap;

use m2_math::glam::{Mat4, Vec3, Vec4};

/// A move or a turn in one frame that counts as a cut.
const CUT_METRES: f32 = 0.5;
const CUT_DEGREES: f32 = 15.0;
/// Seconds between lines while nothing cuts, and the least between two of
/// one node's cuts.
const EVERY: f32 = 5.0;
const CUT_WAIT: f32 = 0.25;
/// What is looked for of a person: this far over their feet.
const CHEST: f32 = 1.3;

/// A node in the world: its place and all three of its axes, as which one
/// the camera looks down is inferred (z).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Node {
    pub position: Vec3,
    pub axes: [Vec3; 3],
}

/// Where a node was, or why it could not be placed.
type At = Result<Node, &'static str>;

struct Said {
    clip: Option<u32>,
    at: At,
    since: f32,
}

/// What was last said, by object and node.
#[derive(Default)]
pub struct CameraLog {
    said: HashMap<(u32, u32), Said>,
}

impl CameraLog {
    pub fn tick(&mut self, dt: f32) {
        for s in self.said.values_mut() {
            s.since += dt;
        }
    }

    /// Whether `node` (object and bone), in `clip` and now `at`, is worth
    /// a line, and why.
    pub fn due(&mut self, node: (u32, u32), clip: Option<u32>, at: At) -> Option<&'static str> {
        let Some(s) = self.said.get_mut(&node) else {
            let since = 0.0;
            self.said.insert(node, Said { clip, at, since });
            return Some("new");
        };
        let why = match (s.at, at) {
            _ if s.clip != clip => Some("new clip"),
            (Ok(was), Ok(now)) => {
                let cut = was.position.distance(now.position) > CUT_METRES
                    || (0..3).any(|i| degrees(was.axes[i], now.axes[i]) > CUT_DEGREES);
                if cut && s.since >= CUT_WAIT {
                    Some("cut")
                } else {
                    (s.since >= EVERY).then_some("still")
                }
            }
            (Err(was), Err(now)) => (was != now).then_some("changed"),
            _ => Some("changed"),
        };
        s.clip = clip;
        s.at = at;
        if why.is_some() {
            s.since = 0.0;
        }
        why
    }
}

fn degrees(a: Vec3, b: Vec3) -> f32 {
    a.angle_between(b).to_degrees()
}

impl Node {
    /// The node whose transform in the world is `at`.
    pub fn new(at: Mat4) -> Self {
        let axis = |a: Vec4| a.truncate().normalize_or_zero();
        Self {
            position: at.w_axis.truncate(),
            axes: [axis(at.x_axis), axis(at.y_axis), axis(at.z_axis)],
        }
    }

    /// Each of `cast` (guid and feet) within 30 m: how far, and which way
    /// by the node's own x, y and z. The axis the camera truly looks down
    /// is the one near 1 (or -1) for whoever a shot is of.
    pub fn cast(&self, cast: &[(u32, Vec3)]) -> String {
        let seen: Vec<String> = cast
            .iter()
            .map(|&(g, feet)| (g, feet + Vec3::Y * CHEST - self.position))
            .filter(|(_, to)| to.length() <= 30.0)
            .map(|(g, to)| {
                let way = Vec3::from(self.axes.map(|a| a.dot(to.normalize_or_zero())));
                format!("{g:#x} {:.1} m {way:.2}", to.length())
            })
            .collect();
        if seen.is_empty() {
            "nobody near".into()
        } else {
            seen.join("; ")
        }
    }

    /// How far `ray` (from, along) meets something solid down each axis,
    /// both ways.
    pub fn solids(&self, ray: impl Fn(Vec3, Vec3) -> Option<f32>) -> String {
        let told: Vec<String> = ["x", "y", "z"]
            .into_iter()
            .zip(self.axes)
            .flat_map(|(name, a)| [(format!("+{name}"), a), (format!("-{name}"), -a)])
            .map(|(name, along)| match ray(self.position, along) {
                Some(d) => format!("{name} {d:.1}"),
                None => format!("{name} none"),
            })
            .collect();
        told.join(", ")
    }
}

/// One line of a hijack's camera ([`crate::hijack_camera`]): where it is
/// and where she is, in the world and on the vehicle, and where the seat's
/// own camera would be.
#[derive(Clone, Debug, PartialEq)]
pub struct HijackShot {
    /// Which of her actions this is, from 1, and its name.
    pub stage: u32,
    pub action: String,
    /// `start`, `later` or `cut`.
    pub why: &'static str,
    pub eye: Vec3,
    pub look: Vec3,
    /// Her chest, and whether the scripts show her.
    pub chest: Vec3,
    pub shown: bool,
    /// Degrees round from the seat's camera; its pitch, radians up.
    pub turn: f32,
    pub pitch: f32,
    /// Metres of the line to her behind something, from it and from the
    /// seat's camera ([`crate::hijack_camera::lost`]).
    pub lost: f32,
    pub seat_eye: Vec3,
    pub seat_look: Vec3,
    pub seat_lost: f32,
    /// The vehicle's place.
    pub vehicle: Mat4,
}

impl std::fmt::Display for HijackShot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let on = self.vehicle.inverse();
        let on = |p: Vec3| on.transform_point3(p);
        write!(
            f,
            "stage {} ({}) {}: eye {:.2}, looks at {:.2}, her chest {:.2}{}; on the vehicle: \
             eye {:.2}, chest {:.2}; {:.2} m off, {:.0} deg round from the seat's, pitch {:.2}, \
             {:.2} m of the line hidden; the seat's own: eye {:.2} looks at {:.2}, {:.2} m off, \
             {:.2} m hidden",
            self.stage,
            self.action,
            self.why,
            self.eye,
            self.look,
            self.chest,
            if self.shown {
                ""
            } else {
                " (hidden by the scripts)"
            },
            on(self.eye),
            on(self.chest),
            self.eye.distance(self.chest),
            self.turn,
            self.pitch,
            self.lost,
            self.seat_eye,
            self.seat_look,
            self.seat_eye.distance(self.chest),
            self.seat_lost,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_math::glam::Quat;

    fn at(x: f32, forward: Vec3) -> At {
        let turn = Quat::from_rotation_arc(Vec3::Z, forward);
        let place = Vec3::new(x, 1.5, 0.0);
        Ok(Node::new(Mat4::from_rotation_translation(turn, place)))
    }

    #[test]
    fn a_line_comes_for_a_new_clip_a_cut_and_now_and_then() {
        let mut log = CameraLog::default();
        let node = (1, 2);
        assert_eq!(log.due(node, None, at(0.0, Vec3::Z)), Some("new"));
        log.tick(0.1);
        assert_eq!(log.due(node, None, at(0.1, Vec3::Z)), None);
        assert_eq!(log.due(node, Some(9), at(0.1, Vec3::Z)), Some("new clip"));
        log.tick(1.0);
        assert_eq!(log.due(node, Some(9), at(3.0, Vec3::Z)), Some("cut"));
        log.tick(1.0);
        assert_eq!(log.due(node, Some(9), at(3.0, Vec3::X)), Some("cut"));
        log.tick(EVERY);
        assert_eq!(log.due(node, Some(9), at(3.0, Vec3::X)), Some("still"));
        assert_eq!(log.due(node, Some(9), Err("gone")), Some("changed"));
        log.tick(EVERY);
        assert_eq!(log.due(node, Some(9), Err("gone")), None);
    }

    /// Someone down the node's x and someone down its -y must not read the
    /// same, as an angle off its z would have them.
    #[test]
    fn who_is_near_is_told_by_the_nodes_own_axes() {
        let turn = Quat::from_rotation_y(0.7) * Quat::from_rotation_x(0.3);
        let eye = Vec3::new(5.0, 2.0, -3.0);
        let node = Node::new(Mat4::from_rotation_translation(turn, eye));
        let feet = |own: Vec3| eye + turn * own - Vec3::Y * CHEST;
        let cast = [
            (1, feet(Vec3::X * 4.0)),
            (7, feet(Vec3::Y * -3.0)),
            (8, feet(Vec3::Z * 80.0)),
        ];
        let told = node.cast(&cast).replace("-0.00", "0.00");
        assert_eq!(
            told,
            "0x1 4.0 m [1.00, 0.00, 0.00]; 0x7 3.0 m [0.00, -1.00, 0.00]"
        );
        assert_eq!(node.cast(&[]), "nobody near");
        // A wall down its -x alone.
        let wall = |from: Vec3, along: Vec3| {
            (from == eye && along.dot(turn * Vec3::X) < -0.9).then_some(1.25)
        };
        assert_eq!(
            node.solids(wall),
            "+x none, -x 1.2, +y none, -y none, +z none, -z none"
        );
    }

    #[test]
    fn a_turn_about_the_nodes_z_is_a_cut_too() {
        let mut log = CameraLog::default();
        let turned = |by: f32| Ok(Node::new(Mat4::from_rotation_z(by)));
        log.due((1, 2), None, turned(0.0));
        log.tick(1.0);
        assert_eq!(log.due((1, 2), None, turned(1.0)), Some("cut"));
    }
}
