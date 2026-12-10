//! The curve a path's points make: the 360 does not join a path's nodes
//! by straight lines but by cubic Hermite pieces, and anything asking a
//! path for "the point this fraction along" (a path spawner placing its
//! people, 0x822413A0 through 0x8223B8C8) gets a point on that curve.
//!
//! From the 360 code:
//! - Set-up (0x821B1970), for nodes `P[0..n]`:
//!   - each piece's chord, `|P[i+1] - P[i]|` (path +0x28; 0 for the last
//!     node);
//!   - each node's direction (+0x30): the first and last along their one
//!     leg, every other the unit sum of the unit legs in and out;
//!   - each piece's length (+0x2C), measured by 0x821B3728 as 7 straight
//!     steps over 8 points of the piece drawn with the nodes' *unit*
//!     directions (not scaled by the chord), and the whole length (+0x38);
//!   - each piece's share of the whole (+0x34).
//! - Lookup (0x821B1D50): the fraction, clamped to 0..1, falls in the first
//!   piece whose running share reaches it; the place within that piece is
//!   linear in its share. Past the end it is the last piece's end.
//! - Point (0x8216D6D8 with 0x8216D818): the Hermite blend of the piece's
//!   two nodes and their directions, each direction scaled by the piece's
//!   chord.

use m2_math::glam::Vec3;

/// A path's curve, set up from its nodes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PathCurve {
    points: Vec<Vec3>,
    /// Each node's direction.
    dirs: Vec<Vec3>,
    /// Each piece's chord.
    chords: Vec<f32>,
    /// Each piece's share of the whole length.
    shares: Vec<f32>,
    /// The whole length.
    pub length: f32,
}

fn unit(v: Vec3) -> Vec3 {
    let l = v.length();
    if l != 0.0 { v / l } else { Vec3::ZERO }
}

/// The cubic Hermite blend at `u` of `p0`, `p1` with directions `m0`,
/// `m1` (0x8216D818).
pub fn hermite(u: f32, p0: Vec3, p1: Vec3, m0: Vec3, m1: Vec3) -> Vec3 {
    let u2 = u * u;
    let h11 = u2 * u - u2;
    let h01 = u2 - h11 - h11;
    let h10 = h11 + u - u2;
    p0 * (1.0 - h01) + m0 * h10 + p1 * h01 + m1 * h11
}

impl PathCurve {
    /// Sets the curve up through `points` (0x821B1970).
    pub fn new(points: &[Vec3]) -> Self {
        let n = points.len();
        let mut c = Self {
            points: points.to_vec(),
            dirs: vec![Vec3::ZERO; n],
            chords: vec![0.0; n],
            shares: vec![0.0; n.saturating_sub(1)],
            length: 0.0,
        };
        if n < 2 {
            return c;
        }
        for i in 0..n - 1 {
            c.chords[i] = points[i].distance(points[i + 1]);
        }
        c.dirs[0] = unit(points[1] - points[0]);
        for i in 1..n - 1 {
            let into = unit(points[i] - points[i - 1]);
            let out = unit(points[i + 1] - points[i]);
            c.dirs[i] = unit(into + out);
        }
        c.dirs[n - 1] = unit(points[n - 1] - points[n - 2]);
        let pieces: Vec<f32> = (0..n - 1)
            .map(|i| piece_length(points[i], points[i + 1], c.dirs[i], c.dirs[i + 1], 8))
            .collect();
        c.length = pieces.iter().sum();
        let whole = c.length;
        for (s, l) in c.shares.iter_mut().zip(&pieces) {
            *s = l * (1.0 / whole);
        }
        c
    }

    /// The piece a fraction `t` of the way along falls in, and the place
    /// within it (0x821B1D50).
    pub fn piece_at(&self, t: f32) -> (usize, f32) {
        let t = t.clamp(0.0, 1.0);
        let mut before = 0.0;
        for (i, &share) in self.shares.iter().enumerate() {
            if t <= share + before {
                let u = if share != 0.0 {
                    (t - before) / share
                } else {
                    0.0
                };
                return (i, u);
            }
            before += share;
        }
        (self.points.len().saturating_sub(2), 1.0)
    }

    /// The point a fraction `t` of the way along, and the piece it is on
    /// (0x8223B8C8, 0x8216D6D8). A path of one node is that node.
    pub fn point_at(&self, t: f32) -> (Vec3, usize) {
        match self.points.len() {
            0 => return (Vec3::ZERO, 0),
            1 => return (self.points[0], 0),
            _ => {}
        }
        let (i, u) = self.piece_at(t);
        let c = self.chords[i];
        let p = hermite(
            u,
            self.points[i],
            self.points[i + 1],
            self.dirs[i] * c,
            self.dirs[i + 1] * c,
        );
        (p, i)
    }
}

/// A piece's length as 0x821B3728 measures it: `steps - 1` straight steps
/// between `steps` evenly spaced points of the blend with the unscaled
/// directions.
pub(crate) fn piece_length(p0: Vec3, p1: Vec3, m0: Vec3, m1: Vec3, steps: u32) -> f32 {
    let du = 1.0 / (steps - 1) as f32;
    let mut last = hermite(0.0, p0, p1, m0, m1);
    let mut sum = 0.0;
    for i in 1..steps {
        let p = hermite(i as f32 * du, p0, p1, m0, m1);
        sum += p.distance(last);
        last = p;
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hermite_runs_from_node_to_node() {
        let (p0, p1) = (Vec3::ZERO, Vec3::new(4.0, 0.0, 0.0));
        let m = Vec3::new(4.0, 0.0, 0.0);
        assert_eq!(hermite(0.0, p0, p1, m, m), p0);
        assert!((hermite(1.0, p0, p1, m, m) - p1).length() < 1e-6);
        // Directions equal to the chord make it the straight line.
        assert!((hermite(0.25, p0, p1, m, m) - Vec3::new(1.0, 0.0, 0.0)).length() < 1e-5);
    }

    #[test]
    fn a_straight_path_is_its_line() {
        let c = PathCurve::new(&[
            Vec3::ZERO,
            Vec3::new(10.0, 0.0, 0.0),
            Vec3::new(30.0, 0.0, 0.0),
        ]);
        // The unit-direction length measure undercounts a long piece, so
        // shares are not exactly 1/3, 2/3; the points stay on the line.
        let (p, i) = c.point_at(0.0);
        assert_eq!((p, i), (Vec3::ZERO, 0));
        let (p, i) = c.point_at(1.0);
        assert!(
            (p - Vec3::new(30.0, 0.0, 0.0)).length() < 1e-4 && i == 1,
            "{p} {i}"
        );
        for k in 0..=10 {
            let (p, _) = c.point_at(k as f32 / 10.0);
            assert!(p.y.abs() < 1e-5 && p.z.abs() < 1e-5, "{p}");
        }
    }

    #[test]
    fn a_corner_bows_out_through_its_node() {
        // An L: the curve passes through the corner node with the
        // direction halfway between the legs, so mid-leg points sit off
        // the straight legs.
        let pts = [
            Vec3::ZERO,
            Vec3::new(10.0, 0.0, 0.0),
            Vec3::new(10.0, 0.0, 10.0),
        ];
        let c = PathCurve::new(&pts);
        assert!((c.dirs[1] - unit(Vec3::new(1.0, 0.0, 1.0))).length() < 1e-6);
        let (i, u) = c.piece_at(c.shares[0]);
        assert_eq!(i, 0);
        assert!((u - 1.0).abs() < 1e-6);
        assert!((c.point_at(c.shares[0]).0 - pts[1]).length() < 1e-4);
        let (mid, _) = c.point_at(c.shares[0] * 0.5);
        assert!(mid.z < -0.1, "first leg bows away from the turn: {mid}");
    }

    #[test]
    fn a_fraction_past_either_end_is_clamped() {
        let c = PathCurve::new(&[Vec3::ZERO, Vec3::X]);
        assert_eq!(c.point_at(-1.0).0, Vec3::ZERO);
        assert!((c.point_at(2.0).0 - Vec3::X).length() < 1e-6);
        assert_eq!(PathCurve::new(&[Vec3::Y]).point_at(0.5), (Vec3::Y, 0));
    }
}
