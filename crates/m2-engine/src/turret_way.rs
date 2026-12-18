//! Which way round a turret turns, so its barrel does not swing through
//! a wall. From the 360 code (`docs/fidelity/turrets-and-lights.md`):
//!
//! - `Turret_Step` 0x82275608 moves the yaw wanted toward the aim point at
//!   the turret's own speed, and its body is driven after that. So the two
//!   are apart only by the body's lag, and the test below is made only for
//!   a body held back.
//! - `Turret_PickTurnWay` 0x82275198: when the yaw wanted is more than
//!   [`SNAP`] from where it points, it tries the short way round, then the
//!   long way. A way is clear when the barrel's arc and the back's arc
//!   (turned by half a turn, at the back's reach) both are. The short way
//!   turns straight to the yaw wanted; the long way is asked as a quarter
//!   turn ([`LONG_STEP`]) on from where it points, that way round, again
//!   each update; with both blocked it sets its blocked flag (0x4 at
//!   +0x74) and still turns to the yaw wanted.
//! - All of it is in the hull's own frame (the arcs' points go through the
//!   hull's transform), so the arcs lie level with the hull, not the world.
//! - `Turret_SweepClear` 0x82274E10: the arc from the pivot is cut into
//!   pieces of at most [`MOST_STEP`], at the barrel's length less
//!   [`BARREL_SLACK`] (its pitch going from now to wanted with it), and
//!   each piece between two points on it is tested; one that meets
//!   something blocks (unless the body carries material 0x2003, which the
//!   port's world does not keep).
//! - The back's reach is [`BACK_SHARE`] of the diagonal of the turret's
//!   box (+0x4C, measured once).

use m2_math::glam::Vec3;
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

/// A turn wanted under this is made straight, radians (15 x 0x82DBF044).
pub const SNAP: f32 = 15.0 * PI / 180.0;
/// The arc is tested in pieces of at most this, radians (0x82DBF040).
pub const MOST_STEP: f32 = FRAC_PI_4;
/// The barrel's arc is this short of its length, metres (0x820BB468).
pub const BARREL_SLACK: f32 = 0.1;
/// The back's reach, as a share of the turret box's diagonal (0x820F8E30).
pub const BACK_SHARE: f32 = 0.55;
/// The long way is asked this far on from where it points (0x82DBF03C).
pub const LONG_STEP: f32 = FRAC_PI_2;

/// How the turret turns this update.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Way {
    /// Within [`SNAP`]: straight to it, untested.
    Near,
    Short,
    Long,
    /// Both ways blocked: it pushes on the short way.
    Blocked,
}

/// What a sweep needs: the pivot (hull space), the barrel's and the back's
/// reach, and the barrel's pitch now and wanted (radians, up positive).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sweep {
    pub pivot: Vec3,
    pub barrel: f32,
    pub back: f32,
    pub pitch: (f32, f32),
}

/// `a` wrapped into -pi..pi.
fn wrap(a: f32) -> f32 {
    let a = a.rem_euclid(TAU);
    if a > PI { a - TAU } else { a }
}

/// The way along yaw `yaw` (anticlockwise from above, 0 along +z) and
/// pitch `pitch`.
fn along(yaw: f32, pitch: f32) -> Vec3 {
    Vec3::new(
        yaw.sin() * pitch.cos(),
        pitch.sin(),
        yaw.cos() * pitch.cos(),
    )
}

/// The points of the arc from `yaw.0` to `yaw.1` (pitch going from
/// `pitch.0` to `pitch.1`) at `reach` from `pivot`: one more than its
/// pieces, each piece at most [`MOST_STEP`].
pub fn arc(pivot: Vec3, yaw: (f32, f32), pitch: (f32, f32), reach: f32) -> Vec<Vec3> {
    let turn = yaw.1 - yaw.0;
    let pieces = (turn.abs() / MOST_STEP) as usize + 1;
    (0..=pieces)
        .map(|i| {
            let f = i as f32 / pieces as f32;
            pivot + along(yaw.0 + turn * f, pitch.0 + (pitch.1 - pitch.0) * f) * reach
        })
        .collect()
}

/// Whether every piece of `points` is clear by `clear(from, to)`.
pub fn arc_clear(points: &[Vec3], clear: &dyn Fn(Vec3, Vec3) -> bool) -> bool {
    points.windows(2).all(|w| clear(w[0], w[1]))
}

/// Which way a turret pointing along `now` (yaw on its hull) turns toward
/// `want`, and the yaw to ask it for this update. `clear` takes points in
/// the hull's space.
pub fn pick(now: f32, want: f32, s: &Sweep, clear: &dyn Fn(Vec3, Vec3) -> bool) -> (Way, f32) {
    let short = wrap(want - now);
    if short * short < SNAP * SNAP {
        return (Way::Near, want);
    }
    let long = short - TAU.copysign(short);
    let swings = |turn: f32| {
        let barrel = arc(s.pivot, (now, now + turn), s.pitch, s.barrel);
        let back = arc(s.pivot, (now + PI, now + PI + turn), (0.0, 0.0), s.back);
        arc_clear(&barrel, clear) && arc_clear(&back, clear)
    };
    if swings(short) {
        (Way::Short, want)
    } else if swings(long) {
        (Way::Long, now + LONG_STEP.copysign(long))
    } else {
        (Way::Blocked, want)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sweep() -> Sweep {
        Sweep {
            pivot: Vec3::new(0.0, 2.0, 0.0),
            barrel: 5.0 - BARREL_SLACK,
            back: 2.0,
            pitch: (0.0, 0.0),
        }
    }

    #[test]
    fn the_arc_is_cut_into_pieces_of_at_most_45_degrees() {
        let a = arc(Vec3::ZERO, (0.0, PI), (0.0, 0.0), 4.0);
        assert_eq!(a.len(), 6, "180 degrees: 5 pieces");
        assert!(a[0].distance(Vec3::new(0.0, 0.0, 4.0)) < 1e-5);
        assert!(a[5].distance(Vec3::new(0.0, 0.0, -4.0)) < 1e-4);
        assert!(a.iter().all(|p| (p.length() - 4.0).abs() < 1e-4));
        assert_eq!(arc(Vec3::ZERO, (0.0, 0.1), (0.0, 0.0), 1.0).len(), 2);
    }

    #[test]
    fn a_small_turn_is_made_straight() {
        let (way, yaw) = pick(0.0, 0.2, &sweep(), &|_, _| false);
        assert_eq!((way, yaw), (Way::Near, 0.2));
    }

    // A wall to the turret's left (+x, across z = 0): turning 135 degrees
    // left would swing the barrel through it, so it goes the long way
    // round, asked a quarter turn at a time.
    #[test]
    fn a_wall_on_the_short_side_sends_it_the_long_way() {
        let wall =
            |a: Vec3, b: Vec3| !(a.x.max(b.x) > 3.0 && a.z.max(b.z) > -1.0 && a.z.min(b.z) < 1.0);
        let want = 0.75 * PI;
        let (way, yaw) = pick(0.0, want, &sweep(), &wall);
        assert_eq!(way, Way::Long);
        assert!((yaw + LONG_STEP).abs() < 1e-6, "{yaw}");
        // Nothing in the way: the short way, straight to it.
        assert_eq!(pick(0.0, want, &sweep(), &|_, _| true), (Way::Short, want));
    }

    // The back swings too, at its own reach: a post close behind on the
    // right blocks the short way even with the barrel's arc clear; with
    // everything blocked it still asks for what it wants.
    #[test]
    fn the_back_is_swept_at_its_own_reach() {
        let post = |a: Vec3, b: Vec3| {
            let m = (a + b) * 0.5;
            !(m.with_y(0.0).length() < 2.5 && m.z < -1.0 && m.x < -0.5)
        };
        let (way, _) = pick(0.0, FRAC_PI_2, &sweep(), &post);
        assert_eq!(way, Way::Long);
        assert_eq!(
            pick(0.0, FRAC_PI_2, &sweep(), &|_, _| false),
            (Way::Blocked, FRAC_PI_2)
        );
    }
}
