//! What the log says of the scripts' camera: where the node it is on
//! stands, which way it looks and who is in view. For play tests, as no
//! test here has the game's clips; nothing acts on it.
//!
//! A line comes when the camera is put on a node or its clip changes,
//! when the node jumps (a cut inside a clip) and every few seconds
//! between. The distances and times are the port's own (invented).

use std::collections::HashMap;

use m2_game::script_camera::BoneAt;
use m2_math::glam::Vec3;

/// A move or a turn in one frame that counts as a cut.
const CUT_METRES: f32 = 0.5;
const CUT_DEGREES: f32 = 15.0;
/// Seconds between lines while nothing cuts, and the least between two of
/// one node's cuts.
const EVERY: f32 = 5.0;
const CUT_WAIT: f32 = 0.25;
/// What is looked for of a person: this far over their feet.
const CHEST: f32 = 1.3;

/// Where a node was, or why it could not be placed.
type At = Result<BoneAt, &'static str>;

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
                    || degrees(was.forward, now.forward) > CUT_DEGREES;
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

/// Each of `cast` (guid and feet) within 30 m of the camera: how far, and
/// how far off the middle of the view.
pub fn in_view(camera: &BoneAt, cast: &[(u32, Vec3)]) -> String {
    let seen: Vec<String> = cast
        .iter()
        .map(|&(g, feet)| (g, feet + Vec3::Y * CHEST - camera.position))
        .filter(|(_, to)| to.length() <= 30.0)
        .map(|(g, to)| {
            let off = degrees(camera.forward, to);
            format!("{g:#x} {:.1} m, {off:.0} deg off", to.length())
        })
        .collect();
    if seen.is_empty() {
        "nobody near".into()
    } else {
        seen.join("; ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, forward: Vec3) -> At {
        Ok(BoneAt {
            position: Vec3::new(x, 1.5, 0.0),
            forward,
        })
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

    #[test]
    fn who_is_in_view_is_told_by_how_far_off_the_middle_they_are() {
        let camera = at(0.0, Vec3::Z).unwrap();
        let ahead = Vec3::new(0.0, 0.2, 4.0);
        let cast = [(1, ahead), (7, Vec3::new(3.0, 0.2, 0.0)), (8, ahead * 20.0)];
        assert_eq!(
            in_view(&camera, &cast),
            "0x1 4.0 m, 0 deg off; 0x7 3.0 m, 90 deg off"
        );
        assert_eq!(in_view(&camera, &[]), "nobody near");
    }
}
