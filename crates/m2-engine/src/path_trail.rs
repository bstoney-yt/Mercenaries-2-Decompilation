//! A mind's path trail: the nodes a person moves along, as a Hermite
//! spline, and the closest place on a piece.
//!
//! From the 360 code (`docs/fidelity/mind-path-trail.md`):
//!
//! - A point closer than √[`SPACING_SQ`] m to the last node is not added
//!   (`PathList_Append` 0x822E4BF8).
//! - A node's tangent is the unit sum of the unit legs in and out; when
//!   that sum's squared length is at most [`CORNER_SQ`] the node is a
//!   corner: it keeps the outgoing leg, and the piece coming into it uses
//!   the incoming leg (`PathNode_RefreshTangent` 0x822E6248,
//!   `PathNode_Tangent` 0x822E61A0). End nodes use their one leg.
//! - A piece's length is measured over 8 points (`PathNode_UpdateLength`
//!   0x822E2258, the measure of 0x821B3728).
//! - A point on a piece is the Hermite blend with each tangent scaled by
//!   the piece's length × 2(1 − k) (`PathSpline_Eval` 0x822E6020; k is
//!   the caller's, inferred a tension).
//! - The closest fraction on a piece to a point, flat, starts from 0, 0.5
//!   and 1 and narrows by a parabola fit for up to [`CLOSEST_ROUNDS`]
//!   rounds (`PathSpline_ClosestT` 0x822E5878).

use m2_math::glam::Vec3;

use crate::path_curve::{hermite, piece_length};

/// A point this near the last node, squared, is not added, m².
pub const SPACING_SQ: f32 = 0.3;
/// A tangent sum this short, squared, makes a corner.
pub const CORNER_SQ: f32 = 0.2;
/// The most rounds of the closest point search.
pub const CLOSEST_ROUNDS: usize = 20;
/// The closest point search is done within this many metres.
pub const CLOSEST_WITHIN: f32 = 0.05;

fn unit(v: Vec3) -> Vec3 {
    v.try_normalize().unwrap_or(Vec3::ZERO)
}

/// A trail node.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Node {
    pub at: Vec3,
    /// The tangent out of it (and in, unless a corner).
    pub tangent: Vec3,
    /// The tangent the piece coming into it ends with.
    pub tangent_in: Vec3,
    pub corner: bool,
    /// The piece to the next node's measured length.
    pub length: f32,
}

/// A trail of nodes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Trail {
    pub nodes: Vec<Node>,
}

impl Trail {
    /// Adds `at` as the new tail unless it is too near the last node;
    /// whether it was added. The tail and the old tail are refreshed.
    pub fn append(&mut self, at: Vec3) -> bool {
        if let Some(last) = self.nodes.last()
            && last.at.distance_squared(at) < SPACING_SQ
        {
            return false;
        }
        self.nodes.push(Node {
            at,
            tangent: Vec3::ZERO,
            tangent_in: Vec3::ZERO,
            corner: false,
            length: 0.0,
        });
        let n = self.nodes.len();
        for i in n.saturating_sub(3)..n {
            self.refresh(i);
        }
        for i in n.saturating_sub(3)..n.saturating_sub(1) {
            self.measure(i);
        }
        true
    }

    fn refresh(&mut self, i: usize) {
        let n = self.nodes.len();
        let into = (i > 0).then(|| unit(self.nodes[i].at - self.nodes[i - 1].at));
        let out = (i + 1 < n).then(|| unit(self.nodes[i + 1].at - self.nodes[i].at));
        let node = &mut self.nodes[i];
        match (into, out) {
            (Some(a), Some(b)) => {
                let sum = a + b;
                node.corner = sum.length_squared() <= CORNER_SQ;
                if node.corner {
                    node.tangent = b;
                    node.tangent_in = a;
                } else {
                    node.tangent = unit(sum);
                    node.tangent_in = node.tangent;
                }
            }
            (Some(a), None) | (None, Some(a)) => {
                node.corner = false;
                node.tangent = a;
                node.tangent_in = a;
            }
            (None, None) => {}
        }
    }

    fn measure(&mut self, i: usize) {
        let (a, b) = (self.nodes[i], self.nodes[i + 1]);
        self.nodes[i].length = piece_length(a.at, b.at, a.tangent, b.tangent_in, 8);
    }

    /// The point a fraction `t` along piece `i` (node `i` to `i + 1`),
    /// with tension `k`.
    pub fn point(&self, i: usize, t: f32, k: f32) -> Vec3 {
        let (a, b) = (self.nodes[i], self.nodes[i + 1]);
        let s = a.length * 2.0 * (1.0 - k);
        hermite(t, a.at, b.at, a.tangent * s, b.tangent_in * s)
    }

    /// The fraction along piece `i` nearest `to`, measured flat; `rand`
    /// gives a fraction when a fit falls outside 0..1.
    pub fn closest(&self, i: usize, to: Vec3, k: f32, rand: &mut dyn FnMut() -> f32) -> f32 {
        let length = self.nodes[i].length.max(1e-4);
        let within = CLOSEST_WITHIN / length;
        let f = |t: f32| {
            let p = self.point(i, t, k) - to;
            p.x * p.x + p.z * p.z
        };
        let mut s: [(f32, f32); 3] = [(0.0, f(0.0)), (0.5, f(0.5)), (1.0, f(1.0))];
        let mut wild = 0;
        for _ in 0..CLOSEST_ROUNDS {
            s.sort_by(|a, b| a.0.total_cmp(&b.0));
            let gap = (s[1].0 - s[0].0).min(s[2].0 - s[1].0);
            if gap < within * 0.02 || s[2].0 - s[0].0 < within {
                break;
            }
            let [(a, fa), (b, fb), (c, fc)] = s;
            let den = (b - a) * (fb - fc) - (b - c) * (fb - fa);
            let mut t = if den.abs() > f32::EPSILON {
                b - 0.5 * ((b - a).powi(2) * (fb - fc) - (b - c).powi(2) * (fb - fa)) / den
            } else {
                f32::NAN
            };
            if !(0.0..=1.0).contains(&t) {
                wild += 1;
                if wild > 3 {
                    return if f(0.0) <= f(1.0) { 0.0 } else { 1.0 };
                }
                t = rand().clamp(0.0, 1.0);
            }
            // The fit replaces the worst of the three.
            let worst = (0..3)
                .max_by(|&x, &y| s[x].1.total_cmp(&s[y].1))
                .unwrap_or(0);
            s[worst] = (t, f(t));
        }
        s.iter()
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map_or(0.0, |b| b.0)
    }
}

/// The points of a path as a mover's trail keeps them: each one closer
/// than √[`SPACING_SQ`] to the last kept is left out. `MindPathMove`'s
/// way (0x822C1390) puts a path entity's nodes in the mover's list one by
/// one through `PathList_Append` (0x822E53C0, a loop from the first node
/// to the last, either way).
pub fn spaced(points: &[Vec3]) -> Vec<Vec3> {
    let mut t = Trail::default();
    for &p in points {
        t.append(p);
    }
    t.nodes.into_iter().map(|n| n.at).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_paths_points_too_close_together_are_left_out() {
        let pts = [
            Vec3::ZERO,
            Vec3::new(0.3, 0.0, 0.0),
            Vec3::new(4.0, 0.0, 0.0),
            Vec3::new(4.0, 0.0, 0.5),
            Vec3::new(4.0, 0.0, 0.6),
        ];
        assert_eq!(
            spaced(&pts),
            [
                Vec3::ZERO,
                Vec3::new(4.0, 0.0, 0.0),
                Vec3::new(4.0, 0.0, 0.6)
            ]
        );
    }

    #[test]
    fn points_too_close_are_not_added_and_a_turn_back_is_a_corner() {
        let mut t = Trail::default();
        assert!(t.append(Vec3::ZERO));
        assert!(!t.append(Vec3::new(0.5, 0.0, 0.0)));
        assert!(t.append(Vec3::new(0.6, 0.0, 0.0)));
        assert!(t.append(Vec3::new(5.0, 0.0, 0.0)));
        // Straight on: a smooth node.
        assert!(!t.nodes[1].corner);
        assert!(t.nodes[1].tangent.abs_diff_eq(Vec3::X, 1e-5));
        // Back the way it came: a corner keeping the outgoing leg.
        assert!(t.append(Vec3::new(1.0, 0.0, 0.3)));
        let c = t.nodes[2];
        assert!(c.corner);
        assert!(c.tangent.x < -0.9);
        assert!(c.tangent_in.abs_diff_eq(Vec3::X, 1e-5));
        assert_eq!(t.nodes.len(), 4);
        // A straight piece measures its chord; the ends are its nodes.
        assert!((t.nodes[0].length - 0.6).abs() < 1e-3);
        assert!(t.point(2, 0.0, 0.5).abs_diff_eq(t.nodes[2].at, 1e-5));
        assert!(t.point(2, 1.0, 0.5).abs_diff_eq(t.nodes[3].at, 1e-5));
    }

    #[test]
    fn the_closest_place_on_a_piece_is_found_flat() {
        let mut t = Trail::default();
        t.append(Vec3::ZERO);
        t.append(Vec3::new(10.0, 0.0, 0.0));
        let mut r = || 0.5;
        // Height does not count.
        let u = t.closest(0, Vec3::new(3.0, 7.0, 2.0), 0.5, &mut r);
        assert!(
            t.point(0, u, 0.5).distance(Vec3::new(3.0, 0.0, 0.0)) < 0.1,
            "{u}"
        );
        assert_eq!(t.closest(0, Vec3::new(-4.0, 0.0, 0.0), 0.5, &mut r), 0.0);
    }
}
