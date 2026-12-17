//! How the chase camera keeps clear of what lies between it and the one it
//! follows: the 360's camera clearance (0x824BDE40, with its sweep
//! 0x824BCDE8).
//!
//! From the 360 code:
//! - **The point it sweeps from** (0x824BDE40). For a person, a point
//!   above their feet along their up: 1.5 m (0x820BB6AC), 1.1 m when the
//!   controller's +0x414 is 1 (0x82DE8C20) and 0.4 m when it is 3
//!   (0x820C7734). +0x414 = 1 is taken as crouched, as for the binocular
//!   camera ([`crate::binocular_camera`]; inferred). For anything else,
//!   the middle of its box (kind 4) or a point on its body
//!   ([`body_point`], 0x824BDB00). Every camera class shares this
//!   clearance (it is the base class's, in all twelve camera vtables from
//!   0x820EC824 to 0x820F03CC): the car, helicopter, tank and turret
//!   cameras too. The one followed is the camera's owner, except a
//!   vehicle (kind 2) whose drive (+0x158) is missing or has fewer than
//!   three wheels (its +0x208): then the first rider of kind 1 that
//!   answers its +0x30 test (0x824BDD50) ([`follows_rider`]). Only the
//!   car class builds that drive (0x821897F8, the only store to a vehicle
//!   body's +0x158: a 0x284-byte car action, once the car is awake), and
//!   its set-up counts one wheel per `_CarWheel` node into +0x208
//!   (0x8219B5A0). The rider's +0x30 (0x8217DC30) is its byte +0x40, set
//!   through +0x2C (0x8217DC38) by 0x82185408 when one of its rider links
//!   (0x836540FC) is to a player's character (0x824675F0, the player pool
//!   0x83657FA8): her. So in a car with wheels the car's body is followed;
//!   in a tank, boat or helicopter, she is, 1.5 m over her seat.
//! - **The point on a body** (0x824BDB00). From the camera toward the
//!   body's centre of mass (+0x130 of its rigid body; without one, the
//!   middle of its box, 0x8216F9C0): a point 1.5 x the distance along the
//!   camera's forward axis is walked toward the centre in tenths
//!   (0x820BB468); the first line from the camera to one of those points
//!   that enters the body's box (0x8216E6F0, the box in the body's frame)
//!   gives the point where it enters. None does: the middle of its box.
//!   Inferred: 0x8216E6F0 is a segment's first entry into that box (its
//!   test is vector code that does not decompile).
//! - **The sweep** (0x824BCDE8). Nine rays, all against everything but
//!   the one followed and what rides on it (the list from 0x824BC938);
//!   no layer mask is set on the query (0x82168828 fills in only that
//!   list), so leaves stop it too (inferred: the cast itself, 0x82167200,
//!   is vector code that does not decompile). The rays are [`rays`]:
//!   from the point to the eye; from the point to each corner of the
//!   view's frustum 1 m in front of the eye (the eye plus its forward
//!   axis plus half the frustum's width along its right and half its
//!   height along its up); and from each of those corners to the eye.
//!   Where a ray strikes, its distance along the line from the point to
//!   the eye (none behind the point: 0) is a candidate. The clear length
//!   is the least of them and the whole length.
//! - **The frustum's size** (+0x4C4, +0x4C8). Kept by 0x824BC878 as the
//!   largest width and height the renderer's frustum has had (from the
//!   block at 0x82DE7A20 + 0xEC8). That they are the frustum's at 1 m is
//!   inferred: the binocular camera's own sweep (0x824BC9C0) sets its
//!   corners 1 m out along the forward axis too.
//! - **Not into the body** (0x824BCDE8, its last part). The clear length
//!   is never under a body distance that starts at 0.2 m (0x820B8054);
//!   when it would be, the camera is flagged as pressed against the body
//!   ([`Sweep::pressed`]).
//! - **The pull** (0x824BDE40, +0x4CC). The camera is moved from where its
//!   rig put it toward the point by the length the sweep found blocked.
//!   The pull eases there by sixtieths of a second (0.016666668,
//!   0x820EB668), keeping 0.875 of the gap a sixtieth as it pulls in
//!   (0x82DE8C24) and 0.95 as it lets out (0x82DE8C28), with what is left
//!   of the step taken as its share of one more (× 59.999996,
//!   0x820F8BAC). Pressed against the body and letting out, it moves at
//!   once (keep 0); a gap under keep × 1e-5 (0x820F8BB8) ends the easing
//!   at once; a step over 16.666668 s (0x820F8BB4) jumps there unless the
//!   keep is over 0.9999 (0x820F8BB0).
//!
//! Not ported: the body distance's own rays against the one followed
//! (nine points round the sweep's start, against its shape alone, 0.5 m
//! apart looking down at it and 0.02 m looking up, 0x82184C10; what they
//! add is scaled by a value not identified), so the body distance here is
//! its starting 0.2 m; the hold on a fixed obstacle struck before
//! (+0x4D0..+0x4DC, kept while it stays within the frustum's corners'
//! headings); and the value it sets from the clear length (+0x5D0 of the
//! camera: `(clear - body)² / 2` held to 0.2..`1 - min(pull, 0.8)`), whose
//! reader was not found.

use m2_math::glam::Vec3;

/// Whether the clearance follows her rather than the vehicle she rides
/// (0x824BDD50): `car_wheels` is the wheel count of a car's drive, `None`
/// for a vehicle with none (tank, boat, helicopter). Fewer than three
/// wheels, or no drive: her.
pub fn follows_rider(car_wheels: Option<usize>) -> bool {
    car_wheels.is_none_or(|n| n < 3)
}

/// How far past the body's centre the walk starts, a share of the
/// camera's distance to it (0x820BB6AC), and the walk's step (0x820BB468).
pub const BODY_REACH: f32 = 1.5;
pub const BODY_WALK: f32 = 0.1;

/// The point on a body the clearance sweeps from (0x824BDB00): `camera`
/// and its `forward` axis, the body's `centre` of mass, `enters(from,
/// to)` where a line first enters its box (0..1, 1 for never) and
/// `middle` its box's middle.
pub fn body_point(
    camera: Vec3,
    forward: Vec3,
    centre: Vec3,
    middle: Vec3,
    enters: impl Fn(Vec3, Vec3) -> f32,
) -> Vec3 {
    let start = camera + forward * (centre - camera).length() * BODY_REACH;
    let mut t = 0.0f32;
    while t <= 1.0 {
        let to = start * (1.0 - t) + centre * t;
        let f = enters(camera, to);
        if f < 1.0 {
            return camera * (1.0 - f) + to * f;
        }
        t += BODY_WALK;
    }
    middle
}

/// Where the line `from` to `to` first enters the box `lo`..`hi` in the
/// frame `world_to_box` puts it in, as a share of the line (0..1), or 1 if
/// it never does (or starts inside).
pub fn enters_box(
    from: Vec3,
    to: Vec3,
    world_to_box: m2_math::glam::Mat4,
    lo: Vec3,
    hi: Vec3,
) -> f32 {
    let a = world_to_box.transform_point3(from);
    let d = world_to_box.transform_point3(to) - a;
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for i in 0..3 {
        if d[i].abs() < 1e-9 {
            if a[i] < lo[i] || a[i] > hi[i] {
                return 1.0;
            }
            continue;
        }
        let (mut n, mut f) = ((lo[i] - a[i]) / d[i], (hi[i] - a[i]) / d[i]);
        if n > f {
            std::mem::swap(&mut n, &mut f);
        }
        t0 = t0.max(n);
        t1 = t1.min(f);
        if t0 > t1 {
            return 1.0;
        }
    }
    if t0 > 0.0 { t0 } else { 1.0 }
}

/// The sweep's start above a person's feet, metres: standing, crouched.
pub const POINT_STANDING: f32 = 1.5;
pub const POINT_CROUCHED: f32 = 1.1;
/// How far in front of the eye the frustum's corners are taken, metres.
pub const CORNER_DEPTH: f32 = 1.0;
/// The least clear length: the body distance's start, metres.
pub const BODY: f32 = 0.2;
/// The pull's keep a sixtieth: pulling in, letting out.
pub const KEEP_IN: f32 = 0.875;
pub const KEEP_OUT: f32 = 0.95;
/// The pull's step, seconds, and its inverse as the 360 holds it.
pub const STEP: f32 = 0.016_666_668;
const PER_STEP: f32 = 59.999_996;
/// Gap under keep × this ends the easing.
const SETTLED: f32 = 1e-5;
/// A frame longer than this jumps there (unless the keep is near 1).
const LONG_FRAME: f32 = 16.666_668;
const KEEP_HELD: f32 = 0.9999;

/// The camera's axes: its forward (the way it looks), right and up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axes {
    pub forward: Vec3,
    pub right: Vec3,
    pub up: Vec3,
}

impl Axes {
    /// Axes looking along `forward`, level (up as near world up as it
    /// can be).
    pub fn looking(forward: Vec3) -> Self {
        let forward = forward.normalize_or(Vec3::Z);
        let right = forward.cross(Vec3::Y).normalize_or(Vec3::X);
        let up = right.cross(forward);
        Self { forward, right, up }
    }
}

/// The sweep's nine rays, each from and to (0x824BCDE8): the point to the
/// eye, the point to each frustum corner `CORNER_DEPTH` in front of the
/// eye, and each corner to the eye. `frustum` is the frustum's width and
/// height at 1 m.
pub fn rays(point: Vec3, eye: Vec3, axes: Axes, frustum: (f32, f32)) -> [(Vec3, Vec3); 9] {
    let (w, h) = (frustum.0 * 0.5, frustum.1 * 0.5);
    let ahead = eye + axes.forward * CORNER_DEPTH;
    let corner = |a: f32, b: f32| ahead + axes.right * (a * w) + axes.up * (b * h);
    let c = [
        corner(1.0, 1.0),
        corner(1.0, -1.0),
        corner(-1.0, 1.0),
        corner(-1.0, -1.0),
    ];
    [
        (point, eye),
        (point, c[0]),
        (point, c[1]),
        (point, c[2]),
        (point, c[3]),
        (c[0], eye),
        (c[1], eye),
        (c[2], eye),
        (c[3], eye),
    ]
}

/// What a sweep found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sweep {
    /// How far from the point toward the eye is clear, metres.
    pub clear: f32,
    /// The whole length from the point to the eye.
    pub length: f32,
    /// Held off the body: the clear length was under [`BODY`].
    pub pressed: bool,
}

impl Sweep {
    /// How far the camera is to be pulled in toward the point.
    pub fn blocked(&self) -> f32 {
        self.length - self.clear
    }
}

/// Sweeps from `point` to `eye` (0x824BCDE8): `strike(from, to)` gives
/// where a ray first meets something, if it does.
pub fn sweep(
    point: Vec3,
    eye: Vec3,
    axes: Axes,
    frustum: (f32, f32),
    mut strike: impl FnMut(Vec3, Vec3) -> Option<Vec3>,
) -> Sweep {
    let length = (eye - point).length();
    let along = (eye - point).normalize_or_zero();
    let mut clear = length;
    for (from, to) in rays(point, eye, axes, frustum) {
        if let Some(at) = strike(from, to) {
            let d = (at - point).dot(along).max(0.0);
            clear = clear.min(d);
        }
    }
    let pressed = clear < BODY;
    Sweep {
        clear: clear.max(BODY),
        length,
        pressed,
    }
}

/// Eases the pull `now` toward `wanted` over `dt` seconds (0x824BDE40).
pub fn ease(now: f32, wanted: f32, pressed: bool, dt: f32) -> f32 {
    let keep = if pressed && wanted < now {
        0.0
    } else if wanted < now {
        KEEP_OUT
    } else {
        KEEP_IN
    };
    if dt > LONG_FRAME {
        return if keep <= KEEP_HELD { wanted } else { now };
    }
    let mut now = now;
    let mut dt = dt;
    let settled = (keep * SETTLED) * (keep * SETTLED);
    while dt > STEP {
        let gap = wanted - now;
        if gap * gap < settled {
            return wanted;
        }
        dt -= STEP;
        now += gap * (1.0 - keep);
    }
    let share = dt * PER_STEP;
    ((wanted - now) * (1.0 - keep) + now) * share + (1.0 - share) * now
}

#[cfg(test)]
mod tests {
    use super::*;

    fn behind(eye_back: f32) -> (Vec3, Vec3, Axes) {
        let point = Vec3::new(0.0, 1.5, 0.0);
        let axes = Axes::looking(Vec3::Z);
        (point, point - Vec3::Z * eye_back, axes)
    }

    // 0x824BCDE8: nine rays; the corners are the frustum's 1 m in front
    // of the eye, and the last four run from them to the eye.
    #[test]
    fn the_sweep_casts_to_the_eye_and_the_frustum_corners_a_metre_ahead() {
        let (point, eye, axes) = behind(4.0);
        let r = rays(point, eye, axes, (2.0, 1.0));
        assert_eq!(r[0], (point, eye));
        let ahead = eye + Vec3::Z;
        for (from, to) in &r[1..5] {
            assert_eq!(*from, point);
            assert!((to.z - ahead.z).abs() < 1e-5);
            assert!((to.x.abs() - 1.0).abs() < 1e-5 && ((to.y - ahead.y).abs() - 0.5).abs() < 1e-5);
        }
        for i in 0..4 {
            assert_eq!(r[5 + i], (r[1 + i].1, eye));
        }
    }

    // A wall 1 m behind her: the camera is pulled to it, its distance
    // taken along the line from the point to the eye.
    #[test]
    fn a_wall_between_pulls_the_camera_to_where_it_is_met() {
        let (point, eye, axes) = behind(4.0);
        // A wall across z = -1.
        let wall = |from: Vec3, to: Vec3| {
            let (a, b) = (from.z + 1.0, to.z + 1.0);
            (a * b < 0.0).then(|| from + (to - from) * (a / (a - b)))
        };
        let s = sweep(point, eye, axes, (1.2, 0.7), wall);
        assert!((s.clear - 1.0).abs() < 1e-4, "{s:?}");
        assert!((s.blocked() - 3.0).abs() < 1e-4);
        assert!(!s.pressed);
        // Nothing in the way: all clear.
        let s = sweep(point, eye, axes, (1.2, 0.7), |_, _| None);
        assert_eq!(s.clear, 4.0);
        assert_eq!(s.blocked(), 0.0);
    }

    // A frustum corner crossing a post beside the line pulls it in too,
    // though the line from the point to the eye passes clear.
    #[test]
    fn a_post_in_a_frustum_corner_pulls_it_in() {
        let (point, eye, axes) = behind(4.0);
        // A thin wall at x = 0.3 from z = -3.5 to z = -2.5.
        let post = |from: Vec3, to: Vec3| {
            let (a, b) = (from.x - 0.3, to.x - 0.3);
            if a * b >= 0.0 {
                return None;
            }
            let at = from + (to - from) * (a / (a - b));
            (-3.5..=-2.5).contains(&at.z).then_some(at)
        };
        assert!(post(point, eye).is_none());
        let s = sweep(point, eye, axes, (1.2, 0.7), post);
        assert!(s.clear < 4.0 && s.clear > 2.0, "{s:?}");
    }

    // Right at her: never under 0.2 m, and flagged.
    #[test]
    fn the_camera_keeps_the_body_distance() {
        let (point, eye, axes) = behind(4.0);
        let s = sweep(point, eye, axes, (1.2, 0.7), |from, _| Some(from));
        assert_eq!(s.clear, BODY);
        assert!(s.pressed);
    }

    // 0x824BDE40: 0.875 kept a sixtieth pulling in, 0.95 letting out; at
    // once when pressed and letting out.
    #[test]
    fn the_pull_eases_by_sixtieths() {
        let one = ease(0.0, 1.0, false, STEP);
        assert!((one - (1.0 - KEEP_IN)).abs() < 1e-3, "{one}");
        let out = ease(1.0, 0.0, false, STEP);
        assert!((out - KEEP_OUT).abs() < 1e-3, "{out}");
        assert_eq!(ease(1.0, 0.0, true, STEP), 0.0);
        // Two sixtieths in one step ease as two.
        let two = ease(0.0, 1.0, false, 2.0 * STEP);
        assert!((two - (1.0 - KEEP_IN * KEEP_IN)).abs() < 1e-3, "{two}");
        // Half a sixtieth: half of one step's move.
        let half = ease(0.0, 1.0, false, 0.5 * STEP);
        assert!((half - 0.5 * (1.0 - KEEP_IN)).abs() < 1e-3, "{half}");
        // A second gets nearly there.
        assert!((ease(0.0, 1.0, false, 1.0) - 1.0).abs() < 1e-3);
    }

    #[test]
    fn a_car_is_followed_and_a_tank_rider_is() {
        assert!(!follows_rider(Some(4)));
        assert!(!follows_rider(Some(3)));
        assert!(follows_rider(Some(2)));
        assert!(follows_rider(None));
    }

    #[test]
    fn a_vehicles_point_is_where_the_camera_line_meets_its_box() {
        use m2_math::glam::Mat4;
        // A 4 m box round the origin; the camera 10 m behind, looking at
        // it: the line enters at its back face.
        let lo = Vec3::splat(-2.0);
        let hi = Vec3::splat(2.0);
        let enters = |a, b| enters_box(a, b, Mat4::IDENTITY, lo, hi);
        let camera = Vec3::new(0.0, 0.0, -10.0);
        let p = body_point(camera, Vec3::Z, Vec3::ZERO, Vec3::ZERO, enters);
        assert!((p - Vec3::new(0.0, 0.0, -2.0)).length() < 1e-4, "{p}");
        // Looking well off to the side: the walk toward the centre finds
        // the box at its first tenth that reaches it.
        let p = body_point(camera, Vec3::X, Vec3::ZERO, Vec3::ZERO, enters);
        assert!(p.z <= -2.0 + 1e-4 && p.x.abs() <= 2.0 + 1e-4, "{p}");
        // A line that misses, or starts inside: never.
        assert_eq!(
            enters(Vec3::new(5.0, 0.0, -5.0), Vec3::new(5.0, 0.0, 5.0)),
            1.0
        );
        assert_eq!(enters(Vec3::ZERO, Vec3::new(0.0, 0.0, 9.0)), 1.0);
        // No line meets it: the middle of its box.
        let never = |_: Vec3, _: Vec3| 1.0;
        let middle = Vec3::new(0.0, 1.0, 0.0);
        assert_eq!(
            body_point(camera, Vec3::Z, Vec3::ZERO, middle, never),
            middle
        );
    }
}
