//! How the 360's road traffic driver (0x822AAD80) picks its speed and when
//! it stops: for a car ahead in its lane, and for anything a box just
//! ahead of it meets.
//!
//! From the 360 code: each think it asks 0x822B9440 for a speed, then
//! drives toward its follower's point at it by 0x822AC008; under 0.5 m/s
//! it brakes and holds instead (0x822D3058, 0x822D3148).
//! - **A car ahead** (reason 4): 0x822B8710 takes, of what the road
//!   registry (store 0x8365739C, filled by 0x82265540 from each vehicle's
//!   and each player's road, lane and way) has on its road, lane and way,
//!   the nearest ahead; 0x822B90A0 then, by the gap `d` and its own speed
//!   `v` ([`follow`]): half speed when that car isn't within 0.7 (the
//!   cosine) of straight ahead; a stop when `d` is under the smaller of
//!   `2 v + 8` and 30 m, or under 8 m; between 8 and 30 m the speed asked
//!   times `3 f^2 - 2 f^3`, `f = (d - 8) / 27.5`; past 30 m no limit.
//! - **Something in the way** (reason 3, 0x822B8C68): every 0.15 s, or
//!   0.15 to 0.4 s (random) while it is partway along its road
//!   ([`probe_every`]), it puts a box just ahead of it (0x822E3558: 0.6 m
//!   across, 1 m high, 3 m long) and stops while that meets something;
//!   it counts the seconds it has been blocked so.
//!
//! - **Its speed** starts at 20 m/s, 10 within 100 m of its road's end,
//!   and 7 where it is off its road's ends ([`base_speed`]), and it stops
//!   within 10 m of an end that leads nowhere ([`DEAD_END`]).
//! - **Its turn at a junction** is laid from its lane's end on the one road
//!   to its lane's start on the next, by the junction's middle
//!   ([`turn_path`], 0x822E4D48), and joined to that road's own points for
//!   its path follower (0x822C0958, 0x822C1240).
//!
//! Not ported: the junctions' stop lines and slow-downs by their flow
//! control (0x822B9210, 0x82234B38). They act only for a road linked to an
//! `RtFlowControl` entity (0x822B81A0, store 0x8365778C, its record's +0x14
//! the kind, +0x1C the sub-kind), and no layer the alpha reads holds one.
//! Nor what 0x822AAAE8 does under a stop request: 0x822BB270 (from 0x822C0958) sets
//! the follower's +0x1B8 bit 3 and a 2 s timer (+0x1C0) that runs down;
//! while it is set it brakes, its wheel jiggled at random. What asks it to
//! stop so isn't traced.

use m2_math::glam::Vec3;

/// Lane choice (`RoadDriver_ChooseLane` 0x822AA748): a lane with no car
/// ahead scores this (0x820BB1F8)...
pub const LANE_CLEAR: f32 = 30.0;
/// ...else the gap to the car ahead plus this share of its speed
/// (0x820B8054)...
pub const LANE_SPEED_SHARE: f32 = 0.2;
/// ...and the lane it wants gets this more (0x820CA19C).
pub const LANE_WANTED: f32 = 8.0;
/// No lane choice within this of its road's end ahead, metres
/// (0x820B7B44, through [`near_end`]).
pub const LANE_END: f32 = 15.0;
/// The most lanes scored.
pub const LANES: usize = 4;
/// A neighbour lane is open when no car of it is within
/// [`LANE_MERGE_NEAR`] of the point [`LANE_MERGE_BACK`] back along the road
/// (0x822BA250, 0x822B8430).
pub const LANE_MERGE_BACK: f32 = 8.0;
pub const LANE_MERGE_NEAR: f32 = 15.0;

/// A lane choice (0x822AA748): the lane it is in, the lane it wants, its
/// lane-change flag (mind +0x70F bit 0x20), which other lanes are open,
/// the car ahead in each lane (the gap and its speed), how far along its
/// road it is (0 to 1) and whether it is within [`LANE_END`] of the end.
/// The lane to change to and the flag after, when it changes.
///
/// Lanes are scored in order 0 to 3 (the current, the wanted and the open
/// ones), the first best kept. The best being the wanted lane changes to
/// it only while the flag is set (and clears it); another best but the
/// current lane changes to it and sets the flag.
#[allow(clippy::too_many_arguments)]
pub fn choose_lane(
    current: usize,
    wanted: usize,
    changing: bool,
    open: [bool; LANES],
    ahead: impl Fn(usize) -> Option<(f32, f32)>,
    progress: f32,
    near_its_end: bool,
) -> Option<(usize, bool)> {
    if !(1.0e-4..=0.9999).contains(&progress) || near_its_end {
        return None;
    }
    let mut best = None;
    let mut top = -1.0;
    for (i, &open) in open.iter().enumerate() {
        if i != current && i != wanted && !open {
            continue;
        }
        let bonus = if i == wanted { LANE_WANTED } else { 0.0 };
        let score = match ahead(i) {
            None => bonus + LANE_CLEAR,
            Some((gap, speed)) => speed * LANE_SPEED_SHARE + (gap + bonus),
        };
        if score > top {
            top = score;
            best = Some(i);
        }
    }
    match best? {
        b if b == wanted => changing.then_some((wanted, false)),
        b if b != current => Some((b, true)),
        _ => None,
    }
}

/// Which way a car turns at a junction, as its choice of lane sees it
/// (`RoadFollower_TurnChoices` 0x822B7DB8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    /// The 360's type 0, straight on, and 3, the only road there is.
    On,
    /// Type 1. The 360 offers it only to a car with no lane of traffic
    /// further in than its own.
    Left,
    /// Type 2, only with none further out.
    Right,
}

/// The turn from the road a car comes in on to another, by which way each
/// lies from the junction's middle, x and z (0x8223D180, 0x8223D340, an
/// arm's heading by 0x8223D608): straight on from 135 degrees apart, back
/// the way it came under 45 (the 360's kind 4, which it never picks, here
/// [`Turn::On`]), else to a side.
pub fn turn(from: [f32; 2], to: [f32; 2]) -> Turn {
    use std::f32::consts::{FRAC_PI_4, PI, TAU};
    let mut d = to[0].atan2(to[1]) - from[0].atan2(from[1]);
    if d > PI {
        d -= TAU;
    } else if d < -PI {
        d += TAU;
    }
    if !(FRAC_PI_4..3.0 * FRAC_PI_4).contains(&d.abs()) {
        Turn::On
    } else if d < 0.0 {
        Turn::Left
    } else {
        Turn::Right
    }
}

/// The lane a car takes on its next road (`Mover_PickTurnSide`
/// 0x822C0FD8), of the numbers of that road's lanes of traffic, inner
/// first: the lowest turning left, the highest turning right, else its own
/// lane's number, or the highest when there is none such. Its place among
/// `lanes`.
pub fn lane_after(turn: Turn, own: usize, lanes: &[usize]) -> usize {
    let last = lanes.len().saturating_sub(1);
    match turn {
        Turn::Left => 0,
        Turn::Right => last,
        Turn::On => lanes.iter().position(|&n| n == own).unwrap_or(last),
    }
}

/// Roads this near one line (a cosine) are driven straight across
/// (0x820B8034).
const TURN_STRAIGHT: f32 = 0.8;
/// A left turn sharper than this (the sine to the right) goes by the
/// junction's middle (0x820F8ACC).
const TURN_LEFT: f32 = -0.5;
/// How far out of a corner its last point lies, metres, and the ends nearer
/// than its square root need no path (both 0x820BAF84).
const TURN_OUT: f32 = 5.0;
/// Roads whose ends are nearer than this need no path either, metres (its
/// square, 0x820BAEE8).
const TURN_ENDS: f32 = 1.0;
/// How far each side of the junction's middle a left turn's points lie,
/// metres (0x820DABDC).
const TURN_MIDDLE: f32 = 0.25;
/// How far to the corner a turn's middle point lies (0x820CAF1C).
const TURN_IN: f32 = 0.75;

/// The points of a turn through a junction with its middle at `middle`,
/// from the port `from` of the road it comes by, its lane `from_right`
/// metres right of that road's line, to the port `to` of the road it goes
/// by, `to_right` right of that one's (`RtJunction_TurnPath` 0x822E4D48).
///
/// Straight on (within some 37 degrees): a quarter, half and three quarters
/// of the way across. Left by more than 30 degrees: past the junction's
/// middle, in the lane it comes by, then in the lane it goes by. Else (right,
/// or a little left): its own lane's end, three quarters of the way to the
/// corner its lane makes with where it goes, and 5 m on from the corner. None
/// where the roads' ends or the lanes' all but meet. Its U-turn, onto the same road, is
/// left out: the port's traffic makes none at a junction.
///
/// `from_half` and `to_half` are half the widths of the two lanes' strips.
/// Each point comes with the one it is given there: the lane it comes by,
/// but at both ends of a right turn the lane it goes by. Its follower keeps
/// its whole reach within that of the way
/// ([`crate::path_follower::Follower::update_in_lane`]).
pub fn turn_path(
    from: Vec3,
    (from_right, from_half): (f32, f32),
    middle: Vec3,
    to: Vec3,
    (to_right, to_half): (f32, f32),
) -> Vec<(Vec3, f32)> {
    if from.distance_squared(to) < TURN_ENDS {
        return Vec::new();
    }
    let right = |d: Vec3| Vec3::new(-d.z, 0.0, d.x);
    let dir_in = (middle - from).normalize_or_zero();
    let dir_out = (to - middle).normalize_or_zero();
    let a = from + right(dir_in) * from_right;
    let b = to + right(dir_out) * to_right;
    if a.distance_squared(b) < TURN_OUT {
        return Vec::new();
    }
    if dir_in.dot(dir_out) > TURN_STRAIGHT {
        return [0.25, 0.5, 0.75]
            .map(|t| (a.lerp(b, t), from_half))
            .to_vec();
    }
    if dir_out.dot(right(dir_in)) < TURN_LEFT {
        return vec![
            (
                middle + right(dir_in) * from_right - dir_in * TURN_MIDDLE,
                from_half,
            ),
            (
                middle + right(dir_out) * to_right + dir_out * TURN_MIDDLE,
                from_half,
            ),
        ];
    }
    let corner = a + dir_in * (b - a).dot(dir_in);
    vec![
        (a, to_half),
        (a.lerp(corner, TURN_IN), from_half),
        (corner + dir_out * TURN_OUT, to_half),
    ]
}

/// A road is laid out for its follower with a point each so many metres
/// (0x820B7B44; 0x822C0958, 0x822C1240), in at least so many steps
/// (0x822E55A0), and the road after a turn from so far in, metres, or a
/// tenth of it if that is less (0x820BAF84, 0x820BB468).
pub const ROUTE_STEP: f32 = 15.0;
pub const ROUTE_LEAST: usize = 5;
pub const ROUTE_IN: f32 = 5.0;
/// Those points lie this much further right of the road's line than the
/// lane's middle, whichever way it goes, metres (0x820D9EDC times the way's
/// sign; 0x822E55A0). A turn's points do not (0x822E4D48).
pub const ROUTE_RIGHT: f32 = 0.5;
/// Out of the lane it wants, its way reaches the other lane its speed's
/// metres and this many further on (0x820BAEEC; 0x822C0958), and till then
/// has this half-width, metres (0x820B7B44).
pub const LANE_LEAD: f32 = 10.0;
pub const LANE_LEAD_HALF: f32 = 15.0;

/// Under this it brakes and holds, m/s (0x822AAD80's 0.5).
pub const HOLD: f32 = 0.5;
/// A car ahead nearer than this stops it, metres (0x822B90A0's 8).
pub const NEAREST: f32 = 8.0;
/// No car ahead further than this slows it, metres (0x822B90A0's 30).
pub const FURTHEST: f32 = 30.0;
/// A car ahead counts as ahead of it within this cosine of straight
/// ahead (0x822B90A0's 0.7).
pub const AHEAD_COS: f32 = 0.7;
/// The box it puts ahead of itself: half its width and height, and its
/// length (0x822B8C68's 0.6 by 1 by 3 m, to 0x822E3558).
pub const PROBE_HALF: [f32; 2] = [0.3, 0.5];
pub const PROBE_LENGTH: f32 = 3.0;

/// Whether it is within `within` metres of its road's end ahead, with
/// `remaining` metres of its road of `length` left (0x822B8138: `within`
/// of the length, that share capped at 0.75 once it is over 0.9).
pub fn near_end(remaining: f32, length: f32, within: f32) -> bool {
    let length = length.max(1e-3);
    let mut share = within / length;
    if share > 0.9 {
        share = 0.75;
    }
    remaining / length < share
}

/// The speed it starts from, m/s (0x822AAD80): 10 (0x820BAEEC) within
/// 100 m of its road's end ([`near_end`]); else 7 (0x820D329C) when it is
/// off its road's ends (`off_ends`: its follower's fraction, +0x18, is
/// exactly 0 or 1, which 0x822B9A30 clamps the road registry's place of
/// it to, so before its road's start, or past its end, in the junction it
/// is crossing); else 20 (0x820BB204).
pub fn base_speed(remaining: f32, length: f32, off_ends: bool) -> f32 {
    if near_end(remaining, length, 100.0) {
        10.0
    } else if off_ends {
        7.0
    } else {
        20.0
    }
}

/// It stops within this of a road's end that leads nowhere, metres
/// (0x822B9440: 0x822B8138 with 10, and 0x8223D270 finding no road out
/// of the junction there).
pub const DEAD_END: f32 = 10.0;

/// Where its look ahead starts and how far it reaches (0x822B8C68): from
/// its origin 0.6 m up and 2 m along the way it is going (ahead, or behind
/// when its follower's point is behind it), 3 m on that way.
pub const PROBE_UP: f32 = 0.6;
pub const PROBE_OUT: f32 = 2.0;

/// The speed it asks for a car ahead `gap` metres off going the way it
/// does when `aligned` (within [`AHEAD_COS`]), its own speed `v` and the
/// speed it would ask `want` (0x822B90A0): `None` with no limit, `Some(0)`
/// to stop.
pub fn follow(gap: f32, v: f32, want: f32, aligned: bool) -> Option<f32> {
    if !aligned {
        return Some(want * 0.5);
    }
    let room = (2.0 * v + NEAREST).min(FURTHEST);
    if gap < room || gap < NEAREST {
        return Some(0.0);
    }
    if gap >= FURTHEST {
        return None;
    }
    let f = (gap - NEAREST) / 27.5;
    Some((f * -2.0 + 3.0) * f * f * want)
}

/// Seconds to its next look ahead (0x822B8C68): 0.15, plus up to 0.25 at
/// random (`roll`, 0..1) while it is partway along its road (`t` strictly
/// between 0 and 1).
pub fn probe_every(t: f32, roll: f32) -> f32 {
    if t > 0.0 && t < 1.0 {
        0.15 + roll * 0.25
    } else {
        0.15
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 0x822E4D48, on a junction at the origin, coming up from the south
    // (+z ahead, +x to its left), its lane 4 m right of its road's line.
    #[test]
    fn a_turn_is_laid_through_the_junction() {
        let near = |got: Vec<(Vec3, f32)>, want: &[(f32, f32)], halves: &[f32]| {
            assert_eq!(got.len(), want.len(), "{got:?}");
            assert!(got.iter().map(|g| &g.1).eq(halves), "{got:?}");
            for ((g, _), &(x, z)) in got.iter().zip(want) {
                assert!(g.distance(Vec3::new(x, 0.0, z)) < 1e-3, "{got:?}");
            }
        };
        let from = Vec3::new(0.0, 0.0, -20.0);
        let to = |x, z| {
            turn_path(
                from,
                (4.0, 3.0),
                Vec3::ZERO,
                Vec3::new(x, 0.0, z),
                (4.0, 2.0),
            )
        };
        // Straight on: across in quarters.
        near(
            to(0.0, 20.0),
            &[(-4.0, -10.0), (-4.0, 0.0), (-4.0, 10.0)],
            &[3.0; 3],
        );
        // Left: by the junction's middle, out of one lane into the other.
        near(to(20.0, 0.0), &[(-4.0, -0.25), (0.25, 4.0)], &[3.0; 2]);
        // Right: from its lane's end, round the corner the lanes make.
        near(
            to(-20.0, 0.0),
            &[(-4.0, -20.0), (-4.0, -8.0), (-9.0, -4.0)],
            &[2.0, 3.0, 2.0],
        );
        // Lanes that all but meet need no turn.
        let close = Vec3::new(0.0, 0.0, 1.0);
        assert!(turn_path(-close, (4.0, 3.0), Vec3::ZERO, close, (4.0, 3.0)).is_empty());
        // Nor do roads whose ends do, however far apart their lanes lie.
        let (a, b) = (Vec3::new(0.0, 0.0, -0.4), Vec3::new(0.4, 0.0, 0.0));
        assert!(turn_path(a, (4.0, 3.0), Vec3::ZERO, b, (-4.0, 3.0)).is_empty());
    }

    // 0x8223D340, coming up from the south (+z ahead, +x to its left).
    #[test]
    fn a_turn_is_told_by_how_far_apart_the_roads_lie() {
        let to = |degrees: f32| {
            let (x, z) = degrees.to_radians().sin_cos();
            turn([0.0, -1.0], [x, z])
        };
        assert_eq!([to(0.0), to(44.0), to(-44.0)], [Turn::On; 3]);
        assert_eq!([to(46.0), to(90.0), to(134.0)], [Turn::Left; 3]);
        assert_eq!([to(-46.0), to(-90.0), to(-134.0)], [Turn::Right; 3]);
        assert_eq!([to(136.0), to(180.0), to(-136.0)], [Turn::On; 3]);
    }

    // 0x822C0FD8's three cases.
    #[test]
    fn a_turning_car_takes_the_lane_of_its_side() {
        assert_eq!(lane_after(Turn::Left, 2, &[1, 2]), 0);
        assert_eq!(lane_after(Turn::Right, 1, &[1, 2]), 1);
        assert_eq!(lane_after(Turn::On, 1, &[1, 2]), 0);
        assert_eq!(lane_after(Turn::On, 2, &[1, 2]), 1);
        // From a one-way road (lane 0) onto a wide one: none such.
        assert_eq!(lane_after(Turn::On, 0, &[1, 2]), 1);
        assert_eq!(lane_after(Turn::On, 2, &[1]), 0);
    }

    // 0x822B90A0: stops inside its room (2 v + 8, at most 30), eases in
    // between 8 and 30 m, nothing past 30 m, half speed for one off line.
    #[test]
    fn a_car_ahead_slows_or_stops_it_as_on_the_360() {
        assert_eq!(follow(5.0, 0.0, 20.0, true), Some(0.0));
        assert_eq!(follow(15.0, 5.0, 20.0, true), Some(0.0));
        assert_eq!(follow(40.0, 30.0, 20.0, true), None);
        let eased = follow(20.0, 2.0, 20.0, true).unwrap();
        let f = 12.0f32 / 27.5;
        assert!((eased - (3.0 - 2.0 * f) * f * f * 20.0).abs() < 1e-4);
        assert!(eased > 0.0 && eased < 20.0);
        assert_eq!(follow(20.0, 2.0, 20.0, false), Some(10.0));
    }

    // 0x822B8138 and 0x822AAD80's start: 20 m/s, 10 within 100 m of the
    // end; on a road under 111 m long, within 0.75 of its length.
    #[test]
    fn it_slows_toward_its_roads_end() {
        assert_eq!(base_speed(400.0, 1000.0, false), 20.0);
        assert_eq!(base_speed(90.0, 1000.0, false), 10.0);
        // Still behind its new road's start, crossing the junction.
        assert_eq!(base_speed(1003.0, 1000.0, true), 7.0);
        // Past its end: near the end wins.
        assert_eq!(base_speed(0.0, 1000.0, true), 10.0);
        assert!(near_end(70.0, 100.0, 100.0));
        assert!(!near_end(80.0, 100.0, 100.0));
        assert!(near_end(5.0, 300.0, DEAD_END));
        assert!(!near_end(15.0, 300.0, DEAD_END));
    }

    // 0x822AA748: two lanes, wanting the inner (0), in it behind a car
    // 10 m ahead at 5 m/s (10 + 1 + 8 = 19) with the outer clear (30): it
    // moves out and sets its flag; clear ahead again (38 against 30) it
    // moves back and clears it. Near its road's ends it keeps its lane.
    #[test]
    fn it_changes_lane_round_a_slow_car_and_back() {
        let open = [false, true, false, false];
        let slow = |i: usize| (i == 0).then_some((10.0, 5.0));
        assert_eq!(
            choose_lane(0, 0, false, open, slow, 0.5, false),
            Some((1, true))
        );
        let clear = |_: usize| None;
        let back = [true, false, false, false];
        assert_eq!(
            choose_lane(1, 0, true, back, clear, 0.5, false),
            Some((0, false))
        );
        // In the wanted lane, the flag clear: nothing to do.
        assert_eq!(choose_lane(0, 0, false, open, clear, 0.5, false), None);
        // Its road's ends.
        assert_eq!(choose_lane(0, 0, false, open, slow, 0.0, false), None);
        assert_eq!(choose_lane(0, 0, false, open, slow, 0.99995, false), None);
        assert_eq!(choose_lane(0, 0, false, open, slow, 0.5, true), None);
        // The outer lane closed: it stays behind.
        assert_eq!(choose_lane(0, 0, false, [false; 4], slow, 0.5, false), None);
    }

    #[test]
    fn it_looks_ahead_every_so_often() {
        assert_eq!(probe_every(0.0, 0.9), 0.15);
        assert!((probe_every(0.5, 1.0) - 0.4).abs() < 1e-6);
    }
}
