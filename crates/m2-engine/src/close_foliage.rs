//! Names foliage drawn large close to the camera, for play reports of huge
//! flat leaves in the jungle (#1554). It only looks: nothing here changes
//! what is drawn.
//!
//! What the port may draw there, and what is known of the 360's, is in
//! `docs/fidelity/gaps/leaves-at-the-camera.md`.
//!
//! **Invented:** all of it: what counts as large ([`LARGE`]), how often it
//! looks and how soon it names the same thing again.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use m2_math::glam::{Mat4, Vec3};

use crate::foliage_push::{STILL, SWAYING};
use crate::model::GpuModel;

/// Foliage is large when it is this many times as wide or high as it is
/// far off: at 2 it spans 90 degrees seen square on.
pub const LARGE: f32 = 2.0;

/// How far off foliage is looked at, metres: a thing [`LARGE`] at this
/// distance is 40 m across.
pub const REACH: f32 = 20.0;

/// How often it looks.
const EVERY: Duration = Duration::from_secs(2);

/// How long the same thing is not named again.
const AGAIN: Duration = Duration::from_secs(30);

/// What draws the foliage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// A tree's flat stand-in, turned to the camera.
    StandIn,
    /// Grass and bushes strewn on the ground.
    Scatter,
    /// A tree's, bush's or plant's own model.
    Model,
}

/// Foliage drawn large close to the camera.
#[derive(Clone, Debug, PartialEq)]
pub struct Close {
    pub kind: Kind,
    /// Its model, or a scatter's texture.
    pub what: u32,
    /// How large it is ([`fill`]).
    pub fill: f32,
    pub line: String,
}

/// How many times as large (`size`, metres) a thing is as it is far
/// (`distance`, metres; counted from 0.1).
pub fn fill(size: f32, distance: f32) -> f32 {
    size / distance.max(0.1)
}

/// How far `eye` is from the box `lo`..`hi` placed by `at` (0 inside it),
/// and the box's longest side there, metres. `at` turns, moves and scales
/// evenly.
pub fn box_from(at: Mat4, (lo, hi): (Vec3, Vec3), eye: Vec3) -> (f32, f32) {
    let within = at.inverse().transform_point3(eye).clamp(lo, hi);
    let scale = at.x_axis.truncate().length();
    (
        at.transform_point3(within).distance(eye),
        (hi - lo).max_element() * scale,
    )
}

/// Whether `model` has the two sets of leaves a wind part swaps
/// ([`crate::foliage_push`]).
pub fn has_wind_sets(model: &GpuModel) -> bool {
    let has = |name| model.hardpoints.iter().any(|h| h.0 == name);
    has(STILL) && has(SWAYING)
}

/// When it last looked, and what it has named.
#[derive(Debug, Default)]
pub struct CloseLog {
    looked: Option<Instant>,
    named: HashMap<(Kind, u32), Instant>,
}

impl CloseLog {
    /// Whether it is time to look again.
    pub fn due(&mut self, now: Instant) -> bool {
        let due = (self.looked).is_none_or(|t| now.duration_since(t) >= EVERY);
        if due {
            self.looked = Some(now);
        }
        due
    }

    /// The lines to log of `found`: the largest of each kind not named
    /// lately.
    pub fn lines(&mut self, mut found: Vec<Close>, now: Instant) -> Vec<String> {
        (self.named).retain(|_, t| now.duration_since(*t) < AGAIN);
        found.retain(|c| !self.named.contains_key(&(c.kind, c.what)));
        found.sort_by(|a, b| a.kind.cmp(&b.kind).then(b.fill.total_cmp(&a.fill)));
        found.dedup_by_key(|c| c.kind);
        (found.into_iter())
            .map(|c| {
                self.named.insert((c.kind, c.what), now);
                c.line
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_is_as_far_as_its_nearest_side() {
        let bounds = (Vec3::new(-1.0, 0.0, -1.0), Vec3::new(1.0, 3.0, 1.0));
        // Twice its size, 10 m along x: its near side is at 8 m.
        let at = Mat4::from_translation(Vec3::X * 10.0) * Mat4::from_scale(Vec3::splat(2.0));
        let (d, size) = box_from(at, bounds, Vec3::new(0.0, 1.0, 0.0));
        assert!((d - 8.0).abs() < 1e-4 && (size - 6.0).abs() < 1e-4);
        assert!(fill(size, d) < LARGE);
        let (d, size) = box_from(at, bounds, Vec3::new(6.0, 1.0, 0.0));
        assert!((d - 2.0).abs() < 1e-4);
        assert!(fill(size, d) >= LARGE);
        assert_eq!(box_from(at, bounds, Vec3::new(10.0, 1.0, 0.0)).0, 0.0);
    }

    #[test]
    fn the_largest_of_each_kind_is_named_and_not_again_for_a_while() {
        let of = |kind, what, fill| Close {
            kind,
            what,
            fill,
            line: format!("{what}"),
        };
        let found = || {
            vec![
                of(Kind::Model, 1, 3.0),
                of(Kind::Model, 2, 9.0),
                of(Kind::StandIn, 3, 4.0),
            ]
        };
        let mut log = CloseLog::default();
        let start = Instant::now();
        assert_eq!(log.lines(found(), start), ["3", "2"]);
        let next = start + EVERY;
        assert_eq!(log.lines(found(), next), ["1"]);
        assert!(log.lines(found(), next + EVERY).is_empty());
        assert_eq!(log.lines(found(), start + AGAIN), ["3", "2"]);
    }

    #[test]
    fn it_looks_every_two_seconds() {
        let mut log = CloseLog::default();
        let start = Instant::now();
        assert!(log.due(start));
        assert!(!log.due(start + Duration::from_millis(1900)));
        assert!(log.due(start + EVERY));
    }
}
