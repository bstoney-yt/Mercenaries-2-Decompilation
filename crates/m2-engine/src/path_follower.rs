//! How a vehicle's mind follows a path: the point its driver steers at,
//! how far ahead it looks, and how long it has gone without getting on
//! (the 360's path follower, `PathFollower_Update` 0x822E2770, kept in the
//! mind at +0x2C4).
//!
//! From the 360 code:
//! - **The reach `L`** (follower +0x80, the mind's +0x344) is written by the
//!   vehicle's own driver each think:
//!   - a car's (0x822AC008): `1.5 x w x clamp(3 + (M - 3) x 0.025 x s, 3,
//!     M)`, `w` the width of its box (+0x2AC less +0x2A0), `s` its speed
//!     along its heading, `M` 8 with the mind's +0x1C bit 0x200000, else
//!     6.5; 3 m while the mind's +0x320 is under 0.5 ([`car_reach`]);
//!   - a tank's (0x822B5B98): `1.5 x w x clamp(1 + 0.04 x 2 x s, 1, 3)`
//!     ([`tank_reach`]);
//!   - a boat's (0x822A7C30): its length times `clamp(1.5 + s / max(asked,
//!     25), 1.5, 2)` ([`boat_reach`]).
//! - **The window** `R0 = max(3, half the box's largest side, speed x
//!   dt)` ([`window`]).
//! - **The nearest point** (0x822E5B40): from the last one (the path's
//!   start the first time), its place along that stretch; the stretches
//!   before it are dropped once passed (0x822E5D28), so it never goes
//!   back. The next stretch it reaches (through any wholly passed) takes
//!   over when it is within the window along the way and its flat
//!   distance squared is under 1.1 times the present one's.
//! - **Off the path, a shorter reach**: `d` the flat distance to the
//!   nearest point less the stretch's half-width (its +0x20); above 0,
//!   `L' = L x k / (d^2 + k)`, `k = (0.5 L)^2`.
//! - **The point**: stepped on from the nearest point (0x822E24C0) by
//!   `L'`, then by `L'` plus `max(0.7 L' - e, 0.1 L)` each time while its
//!   flat distance `e` is under `0.7 L'`, the step is under `2 L` and the
//!   path has not ended; the last point stepped to is taken.
//! - **No going back** (its flags +0x9C): with 0x80 (set when the mind is
//!   made, 0x822E2318, and kept), 0x40 (a nearest point was found last
//!   think) and not 0x10 (the mind's goal moved, 0x822BF5E0), a point on
//!   the same stretch and not further on, or on the stretch just before,
//!   is refused and the last one kept.
//! - **The stuck time** (+0x64, the mind's +0x328): a refused point adds
//!   `dt`; a taken one takes off `5 x dt`, not below 0.
//! - `MindPathMove` (0x822B4538) fails its task (4) once the stuck time is
//!   over its request's +0x28, the scripts' `Timeout` (0x8230EB48 puts it
//!   there; 0 for none), when that is over 0 ([`stuck_out`]). A goal whose
//!   task fails calls its script callback with 0 in place of 1 (0x822D94D8
//!   → 0x822D95F0 → 0x822D05C8 → 0x822CF1A0).
//! - **The end** (0x822BECB0): no point of a path is waited for. A mover has
//!   arrived once less of its path is left, from its nearest point on
//!   (`PathCursor_HasDistance` 0x822E2F30), than half the larger of its
//!   box's width and length (the mind's +0x2C0) and 0.4 m (its +0x2BC,
//!   0x822BE240) ([`end_margin`]); one sent to a place, also once it is
//!   that near it, flat.
//!
//! Inferred: the path here is the straight lines between its points (the
//! 360 follows Hermite curves through them, 0x822E6020), and a stretch is
//! passed at the end of its line. A found way's and a path entity's
//! stretches have no half-width (their +0x20 isn't traced), so there the
//! reach shortens as soon as the vehicle is off the line. A road's have half
//! their lane's strip (recovered code: 0x822E5308 gives it, 0x822E49D0
//! stores it at +0x20; [`Follower::update_in_lane`]). The mind's +0x320 is taken
//! as at least 0.5 and its +0x1C bit 0x200000 as clear (their writers
//! aren't found).
//!
//! Not ported: the follower's forward ray (0x822BED80 reads it, and only
//! asks for it while the top byte of the mind's +0x14 is 0; inferred: for
//! those on foot), its sideways offset (+0x90, 0 from both its set-ups) and the stop at a
//! marked node of the way (a stretch's +0x44, within `0.4 R0`, 0x822E24C0:
//! what marks one isn't traced).

use m2_math::glam::Vec3;

use crate::path_search::Way;

/// The shortest reach and window, metres (0x820C7A20).
pub const LEAST: f32 = 3.0;
/// A car's longest reach in widths, before the 1.5 (0x820F96C0; 8 with
/// the mind's +0x1C bit 0x200000, 0x820CA19C).
pub const CAR_MOST: f32 = 6.5;
/// The point is taken at this part of the reach (0x82DE8C3C).
pub const TAKE: f32 = 0.7;
/// A step is at least this part of the reach (0x820BB468).
pub const LEAST_STEP: f32 = 0.1;
/// Steps go no further than this many reaches (0x820C77A4).
pub const FURTHEST: f32 = 2.0;
/// A taken point takes this many times the think off the stuck time
/// (0x820BAF84).
pub const UNSTICK: f32 = 5.0;
/// A mover has arrived with this and half its wider side left, metres
/// (0x822BE240: 0x820C7734).
pub const END: f32 = 0.4;
/// The next stretch takes over under this many times the present one's
/// distance squared (0x82DE8C20).
pub const NEXT_BIAS: f32 = 1.1;

/// A car's reach (0x822AC008): its box's width `width`, its speed along
/// its heading `along` (m/s), its longest reach in widths `most`
/// ([`CAR_MOST`]).
pub fn car_reach(width: f32, along: f32, most: f32) -> f32 {
    let widths = (LEAST + (most - LEAST) * (along * 0.025))
        .min(most)
        .max(LEAST);
    widths * width * 1.5
}

/// A tank's reach (0x822B5B98).
pub fn tank_reach(width: f32, along: f32) -> f32 {
    let widths = (along * 0.04 * 2.0 + 1.0).clamp(1.0, 3.0);
    widths * width * 1.5
}

/// A boat's reach (0x822A7C30): its box's length, its speed along its
/// heading and the speed asked of it, m/s.
pub fn boat_reach(length: f32, along: f32, asked: f32) -> f32 {
    (along / asked.max(25.0) + 1.5).clamp(1.5, 2.0) * length
}

/// How little is left of its path when a mover with a box of sides `side`
/// has arrived, metres (0x822BECB0).
pub fn end_margin(side: Vec3) -> f32 {
    side.x.max(side.z) * 0.5 + END
}

/// The window for the nearest point: the larger of 3 m, half the
/// vehicle's box's largest side and how far it goes this think.
pub fn window(largest_side: f32, speed: f32, dt: f32) -> f32 {
    LEAST.max(largest_side * 0.5).max(speed.abs() * dt)
}

/// Whether a `MindPathMove` with the scripts' `timeout` has been stuck too
/// long (0x822B4538: only with a timeout over 0).
pub fn stuck_out(stuck: f32, timeout: f32) -> bool {
    timeout > 0.0 && stuck > timeout
}

/// A place on a way: the stretch from point `seg` to the next, and how far
/// along it (0 to 1; past 1 beyond its end).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub seg: usize,
    pub t: f32,
}

/// A vehicle's path follower.
#[derive(Clone, Debug, Default)]
pub struct Follower {
    nearest: Option<Place>,
    /// The point taken and its place.
    point: Option<(Vec3, Place)>,
    /// Seconds without getting on (+0x64).
    pub stuck: f32,
    /// A nearest point was found last think (flag 0x40).
    found: bool,
    /// The goal moved: going back is let through once (flag 0x10).
    moved: bool,
    /// How far it is from its nearest point, flat, metres (+0x58).
    pub off: f32,
    /// The way the path runs there, a unit vector (+0x3C).
    pub along: Vec3,
}

fn flat(v: Vec3) -> Vec3 {
    v.with_y(0.0)
}

impl Follower {
    /// A new way to follow (0x822E23B8): from its start again, with no
    /// point and no stuck time.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The goal moved (0x822BF5E0 sets the mind's +0x360 bit 0x10): the
    /// next point may lie behind the last.
    pub fn goal_moved(&mut self) {
        self.moved = true;
    }

    /// The point it last took, if any.
    pub fn point(&self) -> Option<Vec3> {
        self.point.map(|(p, _)| p)
    }

    /// The place of the way it was nearest to at the last think, if any.
    pub fn nearest(&self) -> Option<Place> {
        self.nearest
    }

    /// One think at `at`: the point the driver steers at on `way`, with
    /// reach `reach` and window `window`, `dt` seconds on.
    pub fn update(
        &mut self,
        way: &Way,
        at: Vec3,
        reach: f32,
        window: f32,
        dt: f32,
    ) -> Option<Vec3> {
        self.update_wide(way, at, reach, window, 0.0, dt)
    }

    /// As [`update`](Self::update), on a way whose stretches are
    /// `half_width` metres wide to each side (their +0x20): the reach
    /// shortens only past it.
    pub fn update_wide(
        &mut self,
        way: &Way,
        at: Vec3,
        reach: f32,
        window: f32,
        half_width: f32,
        dt: f32,
    ) -> Option<Vec3> {
        self.think(way, |_| half_width, at, reach, window, dt)
    }

    /// As [`update_wide`](Self::update_wide), each stretch with its own
    /// half-width: `halves`, by the point it starts from (0 past its end).
    pub fn update_in_lane(
        &mut self,
        way: &Way,
        halves: &[f32],
        at: Vec3,
        reach: f32,
        window: f32,
        dt: f32,
    ) -> Option<Vec3> {
        let half = |seg: usize| halves.get(seg).copied().unwrap_or(0.0);
        self.think(way, half, at, reach, window, dt)
    }

    /// One think, `half` giving a stretch's half-width.
    fn think(
        &mut self,
        way: &Way,
        half: impl Fn(usize) -> f32,
        at: Vec3,
        reach: f32,
        window: f32,
        dt: f32,
    ) -> Option<Vec3> {
        let p = &way.points;
        let found = p.len() >= 2;
        if found {
            let nearest = nearest(
                p,
                self.nearest.unwrap_or(Place { seg: 0, t: 0.0 }),
                at,
                window,
            );
            self.nearest = Some(nearest);
            let on = place_at(p, nearest);
            self.off = flat(on).distance(flat(at));
            self.along = (p[nearest.seg + 1] - p[nearest.seg]).normalize_or_zero();
            let off = self.off - half(nearest.seg);
            let mut short = reach;
            if off > 0.0 {
                let k = (reach * 0.5) * (reach * 0.5);
                short = k / (off * off + k) * reach;
            }
            let take = short * TAKE;
            let mut along = short;
            let (pos, place) = loop {
                let (pos, place, end) = step(p, nearest, along);
                let e = flat(pos).distance(flat(at));
                along += (take - e).max(reach * LEAST_STEP);
                if !(e < take && along < reach * FURTHEST && !end) {
                    break (pos, place);
                }
            };
            let back = self.found
                && !self.moved
                && self.point.is_some_and(|(_, old)| {
                    if place.seg == old.seg {
                        place.t <= old.t
                    } else {
                        place.seg + 1 == old.seg
                    }
                });
            if back {
                self.stuck += dt;
            } else {
                self.point = Some((pos, place));
                if self.stuck > 0.0 {
                    self.stuck = (self.stuck - dt * UNSTICK).max(0.0);
                }
            }
        }
        self.found = found;
        self.moved = false;
        self.point()
    }

    /// A path is set again on what it follows (0x822C1390 clears flag 0x40):
    /// going back along it is let through at its next think.
    pub fn path_set(&mut self) {
        self.found = false;
    }

    /// How far it is yet from its nearest point along `way` to its end,
    /// metres (`PathCursor_HasDistance` 0x822E2F30); `None` before it has
    /// a nearest point. Past a stretch's end none of it is left (the 360's
    /// place on one is kept to 0..1, 0x822E5878), but all of the next is.
    pub fn left(&self, way: &Way) -> Option<f32> {
        let n = self.nearest?;
        let p = &way.points;
        let segs = p.len().checked_sub(1)?;
        let rest: f32 = (n.seg + 1..segs).map(|s| seg_len(p, s)).sum();
        (n.seg < segs).then(|| seg_len(p, n.seg) * (1.0 - n.t).max(0.0) + rest)
    }

    /// Drops the stretches of `way` it has passed (0x822E5D28).
    pub fn trim(&mut self, way: &mut Way) {
        let Some(n) = self.nearest.as_mut() else {
            return;
        };
        let passed = std::mem::take(&mut n.seg);
        way.points.drain(..passed);
        if let Some((_, at)) = self.point.as_mut() {
            *at = match at.seg.checked_sub(passed) {
                Some(seg) => Place { seg, t: at.t },
                None => Place { seg: 0, t: 0.0 },
            };
        }
    }
}

/// Where along the stretch from `a` to `b` the flat place `at` falls (not
/// kept to 0..1).
fn along_of(a: Vec3, b: Vec3, at: Vec3) -> f32 {
    let ab = flat(b - a);
    flat(at - a).dot(ab) / ab.length_squared().max(1e-6)
}

fn place_at(p: &[Vec3], at: Place) -> Vec3 {
    p[at.seg] + (p[at.seg + 1] - p[at.seg]) * at.t
}

fn seg_len(p: &[Vec3], seg: usize) -> f32 {
    (p[seg + 1] - p[seg]).length()
}

/// 0x822E5B40: from `last`, the nearest place of the way to `at`.
fn nearest(p: &[Vec3], last: Place, at: Vec3, window: f32) -> Place {
    let segs = p.len() - 1;
    let cur = last.seg.min(segs - 1);
    // The stretches before the last are dropped (0x822E5D28), so it can
    // look back only on the first think, from the start: none before it.
    let mut t = along_of(p[cur], p[cur + 1], at);
    if t <= 0.0 {
        t = 0.0;
    }
    if cur + 1 < segs {
        let mut next = cur + 1;
        let mut t2 = along_of(p[next], p[next + 1], at);
        while t2 >= 1.0 {
            if next + 1 >= segs {
                t2 = 1.0;
                break;
            }
            next += 1;
            t2 = along_of(p[next], p[next + 1], at);
        }
        if t2 >= 0.0 && (1.0 - t) * seg_len(p, cur) + seg_len(p, next) * t2 < window {
            let d_next = flat(place_at(p, Place { seg: next, t: t2 })).distance_squared(flat(at));
            let d_cur = flat(place_at(p, Place { seg: cur, t })).distance_squared(flat(at));
            if d_next < d_cur * NEXT_BIAS {
                return Place { seg: next, t: t2 };
            }
        }
    }
    Place { seg: cur, t }
}

/// 0x822E24C0: `dist` metres on along the way from `from`, its place, and
/// whether the way ended first (its last point then).
fn step(p: &[Vec3], from: Place, dist: f32) -> (Vec3, Place, bool) {
    let mut seg = from.seg;
    let mut left = seg_len(p, seg) * from.t + dist;
    loop {
        let len = seg_len(p, seg);
        if left <= len {
            let t = if len > 1e-6 { left / len } else { 1.0 };
            let place = Place { seg, t };
            return (place_at(p, place), place, false);
        }
        if seg + 2 >= p.len() {
            let place = Place { seg, t: 1.0 };
            return (p[seg + 1], place, true);
        }
        left -= len;
        seg += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn straight(len: f32) -> Way {
        Way {
            points: vec![Vec3::ZERO, Vec3::new(0.0, 0.0, len)],
        }
    }

    #[test]
    fn a_2_m_car_at_20_m_s_reaches_14_25_m() {
        // 1.5 x 2 x clamp(3 + 3.5 x 0.025 x 20, 3, 6.5) = 3 x 4.75.
        assert!((car_reach(2.0, 20.0, CAR_MOST) - 14.25).abs() < 1e-4);
        // Slow, or backing: 3 widths; fast: capped at 6.5 (40 m/s).
        assert!((car_reach(2.0, 0.0, CAR_MOST) - 9.0).abs() < 1e-5);
        assert!((car_reach(2.0, -5.0, CAR_MOST) - 9.0).abs() < 1e-5);
        assert!((car_reach(2.0, 60.0, CAR_MOST) - 19.5).abs() < 1e-5);
        assert!((car_reach(2.0, 60.0, 8.0) - 24.0).abs() < 1e-5);
    }

    #[test]
    fn a_tank_reaches_one_to_three_widths() {
        assert!((tank_reach(3.0, 0.0) - 4.5).abs() < 1e-5);
        assert!((tank_reach(3.0, 10.0) - 1.8 * 4.5).abs() < 1e-4);
        assert!((tank_reach(3.0, 40.0) - 13.5).abs() < 1e-5);
    }

    #[test]
    fn on_the_line_the_point_is_0_7_of_the_reach_ahead_or_more() {
        // On the line the first step is the whole reach: 14.25 m on.
        let mut f = Follower::default();
        let p = f
            .update(&straight(100.0), Vec3::ZERO, 14.25, 3.0, 0.1)
            .unwrap();
        assert!((p.z - 14.25).abs() < 1e-4, "{p}");
        // The old window-long lookahead gave 3 m.
        assert!((window(4.0, 20.0, 1.0 / 30.0) - 3.0).abs() < 1e-6);
    }

    // Off the line by less than the stretch's half-width, not at all
    // (0x822E2770 takes its +0x20 off the distance first).
    #[test]
    fn within_its_lane_it_looks_as_far_as_on_the_line() {
        let at = Vec3::new(3.0, 0.0, 0.0);
        let z = |half: f32| {
            let mut f = Follower::default();
            f.update_in_lane(&straight(100.0), &[half], at, 10.0, 3.0, 0.1)
                .unwrap()
                .z
        };
        assert!((z(4.0) - 10.0).abs() < 1e-4);
        // 1 m past it: 10 x 25 / (1 + 25).
        assert!((z(2.0) - 250.0 / 26.0).abs() < 1e-4);
        assert!(z(0.0) < z(2.0));
    }

    #[test]
    fn off_the_line_it_looks_closer() {
        // A half-reach off: the reach halves, then it steps until the
        // point is 0.7 of that away.
        let mut f = Follower::default();
        let reach = 10.0;
        let at = Vec3::new(5.0, 0.0, 0.0);
        let p = f.update(&straight(100.0), at, reach, 3.0, 0.1).unwrap();
        let short = reach * 25.0 / (25.0 + 25.0);
        assert!((p.z - short).abs() < 1e-4, "{p}");
        assert!(flat(p).distance(flat(at)) >= short * TAKE);
    }

    #[test]
    fn a_boat_reaches_one_and_a_half_to_two_lengths() {
        assert!((boat_reach(10.0, 0.0, 16.0) - 15.0).abs() < 1e-5);
        // 5 of the 25 m/s a slow one is measured against.
        assert!((boat_reach(10.0, 5.0, 16.0) - 17.0).abs() < 1e-4);
        assert!((boat_reach(10.0, 40.0, 40.0) - 20.0).abs() < 1e-5);
    }

    #[test]
    fn it_has_arrived_half_its_wider_side_and_0_4_m_short() {
        assert!((end_margin(Vec3::new(2.0, 9.0, 6.0)) - 3.4).abs() < 1e-5);
        assert!((end_margin(Vec3::new(8.0, 1.0, 6.0)) - 4.4).abs() < 1e-5);
    }

    /// Run on straight past a corner, the way after it is still all left.
    #[test]
    fn overshooting_a_corner_takes_nothing_off_what_is_left() {
        let way = Way {
            points: vec![
                Vec3::ZERO,
                Vec3::new(0.0, 0.0, 10.0),
                Vec3::new(40.0, 0.0, 10.0),
            ],
        };
        let mut f = Follower::default();
        f.update(&way, Vec3::new(-1.0, 0.0, 60.0), 10.0, 3.0, 0.1);
        assert!(f.left(&way).unwrap() >= 39.9, "{:?}", f.left(&way));
    }

    #[test]
    fn near_the_end_it_takes_the_end() {
        let mut f = Follower::default();
        let p = f
            .update(&straight(5.0), Vec3::ZERO, 10.0, 3.0, 0.1)
            .unwrap();
        assert_eq!(p, Vec3::new(0.0, 0.0, 5.0));
    }

    #[test]
    fn it_gets_stuck_when_it_does_not_get_on_and_unsticks_five_times_faster() {
        let way = straight(100.0);
        let mut f = Follower::default();
        f.update(&way, Vec3::ZERO, 10.0, 3.0, 0.1);
        // Standing still: the same point again is refused.
        for _ in 0..10 {
            f.update(&way, Vec3::ZERO, 10.0, 3.0, 0.1);
        }
        assert!((f.stuck - 1.0).abs() < 1e-4, "{}", f.stuck);
        assert!(stuck_out(f.stuck, 0.9) && !stuck_out(f.stuck, 0.0) && !stuck_out(f.stuck, 2.0));
        // Getting on: 0.5 s off a think of 0.1.
        f.update(&way, Vec3::new(0.0, 0.0, 2.0), 10.0, 3.0, 0.1);
        assert!((f.stuck - 0.5).abs() < 1e-4, "{}", f.stuck);
        f.update(&way, Vec3::new(0.0, 0.0, 4.0), 10.0, 3.0, 0.1);
        f.update(&way, Vec3::new(0.0, 0.0, 6.0), 10.0, 3.0, 0.1);
        assert_eq!(f.stuck, 0.0);
        // A moved goal lets one refused point through.
        f.goal_moved();
        f.update(&way, Vec3::new(0.0, 0.0, 6.0), 10.0, 3.0, 0.1);
        assert_eq!(f.stuck, 0.0);
    }

    #[test]
    fn the_nearest_point_moves_on_to_the_next_stretch_and_not_back() {
        let way = Way {
            points: vec![
                Vec3::ZERO,
                Vec3::new(0.0, 0.0, 10.0),
                Vec3::new(10.0, 0.0, 10.0),
            ],
        };
        let mut f = Follower::default();
        f.update(&way, Vec3::new(0.0, 0.0, 9.0), 4.0, 5.0, 0.1);
        // 3 m round the corner: the second stretch is within the 5 m
        // window along the way (with a 3 m window it would not be yet).
        let p = f
            .update(&way, Vec3::new(3.0, 0.0, 10.0), 4.0, 5.0, 0.1)
            .unwrap();
        assert_eq!(f.nearest.unwrap().seg, 1);
        assert!(p.z == 10.0 && p.x > 3.0, "{p}");
        // Back by the first stretch, it stays on the second.
        f.update(&way, Vec3::new(0.0, 0.0, 5.0), 4.0, 5.0, 0.1);
        assert_eq!(f.nearest.unwrap().seg, 1);
    }
}
