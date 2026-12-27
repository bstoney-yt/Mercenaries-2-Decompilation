//! Names in the log what is drawn as a line from one vehicle to another
//! (#1648: a white line seen between vehicles, not traced).
//!
//! The port's own, and a log only: nothing here changes what is drawn.
//! What it is told of, and what it is not, is listed in
//! `docs/fidelity/gaps/white-line-between-vehicles.md`.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use m2_math::glam::{Mat4, Vec3};

/// The shortest thing named, metres.
const LEAST: f32 = 2.0;
/// How near a vehicle's origin an end counts as at that vehicle, metres.
const NEAR: f32 = 8.0;
/// How far from where it belongs a model's node counts as pulled away,
/// metres.
const PULLED: f32 = 4.0;
/// How long the same thing is not named again.
const AGAIN: Duration = Duration::from_secs(10);

/// Something drawn long and thin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    /// What draws it.
    pub kind: &'static str,
    /// Which one: a model's hash, a load's guid, a vehicle's index.
    pub what: u64,
    pub from: Vec3,
    pub to: Vec3,
}

/// What was named lately.
#[derive(Debug, Default)]
pub struct LineLog {
    named: HashMap<(&'static str, u64), Instant>,
}

impl LineLog {
    /// The log's line for `line`, if its ends are at two different ones of
    /// `vehicles` (name, place) and it was not named in the last
    /// [`AGAIN`].
    pub fn note(
        &mut self,
        line: &Line,
        vehicles: &[(String, Vec3)],
        eye: Vec3,
        now: Instant,
    ) -> Option<String> {
        let length = line.from.distance(line.to);
        if length.is_nan() || length < LEAST {
            return None;
        }
        let key = (line.kind, line.what);
        if (self.named.get(&key)).is_some_and(|&t| now.duration_since(t) < AGAIN) {
            return None;
        }
        let nearest = |at: Vec3| {
            (vehicles.iter().enumerate())
                .map(|(i, v)| (i, v.1.distance(at)))
                .filter(|&(_, d)| d <= NEAR)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i)
        };
        let (a, b) = (nearest(line.from)?, nearest(line.to)?);
        if a == b {
            return None;
        }
        self.named.insert(key, now);
        Some(format!(
            "line between vehicles: {} {:#x}, {length:.1} m, from {} at {:.1} to {} at {:.1}, {:.0} m from the camera",
            line.kind,
            line.what,
            vehicles[a].0,
            line.from,
            vehicles[b].0,
            line.to,
            ((line.from + line.to) * 0.5).distance(eye)
        ))
    }
}

/// Where a person's nodes belong, for [`pulled`]: at their body.
pub fn at_body(_: usize) -> Option<Vec3> {
    Some(Vec3::ZERO)
}

/// The node of `nodes` (in `body`'s space) furthest over [`PULLED`] from
/// where it belongs (`home`), as a [`Line`] from there to it: its skin or
/// piece is drawn stretched or thrown that far. A node hidden by a zero
/// matrix is passed over.
pub fn pulled(
    kind: &'static str,
    what: u64,
    body: Mat4,
    nodes: &[Mat4],
    home: impl Fn(usize) -> Option<Vec3>,
) -> Option<Line> {
    (nodes.iter().enumerate())
        .filter(|(_, n)| n.w_axis.w != 0.0)
        .filter_map(|(i, n)| {
            let (home, at) = (home(i)?, n.w_axis.truncate());
            Some((home, at, home.distance(at)))
        })
        .filter(|&(_, _, d)| d > PULLED)
        .max_by(|a, b| a.2.total_cmp(&b.2))
        .map(|(home, at, _)| Line {
            kind,
            what,
            from: body.transform_point3(home),
            to: body.transform_point3(at),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cars() -> Vec<(String, Vec3)> {
        vec![
            ("jeep".into(), Vec3::ZERO),
            ("truck".into(), Vec3::X * 30.0),
        ]
    }

    #[test]
    fn a_line_from_one_vehicle_to_another_is_named_once_in_a_while() {
        let mut log = LineLog::default();
        let t = Instant::now();
        let line = Line {
            kind: "winch cable",
            what: 0x2a,
            from: Vec3::Y,
            to: Vec3::new(29.0, 1.0, 0.0),
        };
        let said = log.note(&line, &cars(), Vec3::Z * 10.0, t).unwrap();
        for part in ["winch cable 0x2a", "29.0 m", "jeep", "truck"] {
            assert!(said.contains(part), "{said}");
        }
        assert_eq!(log.note(&line, &cars(), Vec3::ZERO, t), None);
        // Another thing is, and the same one later.
        let other = Line { what: 3, ..line };
        assert!(log.note(&other, &cars(), Vec3::ZERO, t).is_some());
        assert!(log.note(&line, &cars(), Vec3::ZERO, t + AGAIN).is_some());
    }

    #[test]
    fn what_does_not_join_two_vehicles_is_not_named() {
        let mut log = LineLog::default();
        let mut said = |from, to| {
            let line = Line {
                kind: "round",
                what: 1,
                from,
                to,
            };
            log.note(&line, &cars(), Vec3::ZERO, Instant::now())
        };
        // Within one vehicle, into the open, and too short to be a line.
        assert_eq!(said(Vec3::ZERO, Vec3::X * 5.0), None);
        assert_eq!(said(Vec3::ZERO, Vec3::Z * 30.0), None);
        assert_eq!(said(Vec3::X * 14.5, Vec3::X * 15.5), None);
        assert_eq!(said(Vec3::ZERO, Vec3::NAN), None);
    }

    #[test]
    fn a_node_pulled_away_is_found_and_a_hidden_one_is_not() {
        let body = Mat4::from_translation(Vec3::X * 100.0);
        let mut nodes = vec![Mat4::IDENTITY, Mat4::from_translation(Vec3::Y), Mat4::ZERO];
        let home = |i: usize| Some(if i == 2 { Vec3::Y * 9.0 } else { Vec3::ZERO });
        assert_eq!(pulled("rider", 7, body, &nodes, home), None);
        nodes[1] = Mat4::from_translation(Vec3::Z * 20.0);
        let line = pulled("rider", 7, body, &nodes, home).unwrap();
        assert_eq!(
            (line.from, line.to),
            (Vec3::X * 100.0, Vec3::new(100.0, 0.0, 20.0))
        );
    }
}
