//! Where the HUD draws a script marker's blip (`Marker.AddBlip`), and
//! which of a group it draws.
//!
//! From the 360 code (the blip drawer 0x82375DB0, the blip list
//! 0x82377B08, `Gui._MarkerAdd` 0x8231AEE8):
//!
//! - A blip is drawn only while its projected point is within -1..1
//!   across and up and its depth within 0..1. Its icon's box is centred
//!   its half-size above the point.
//! - Within its edge distance (over the ground, from the camera's place),
//!   its point is held within ±0.85 up and down, so one above or below
//!   the view stays on the screen, and its box is kept between 7.5 % and
//!   92.5 % of the screen's height (less its half-size). Left out (-1),
//!   or 0, it never is. Only the vertical is held: one off to the side
//!   or behind isn't drawn.
//! - Held past the top it gets an arrow up, past the bottom an arrow
//!   down, bobbing with the pulse timer. The arrow's texture is not
//!   established, so it isn't drawn here.
//! - Of each group only the [`DEFAULT_LIMIT`] nearest to her are drawn
//!   (`_MarkerSetBlipLimit`, at most [`MAX_LIMIT`]); ungrouped ones
//!   always.
//! - A pulsing one (`Marker.Pulse`) draws a ring under it: its size times
//!   `1 + t`, in the pulse's colour at alpha `1 - t`, `t` gaining 2 a
//!   second and wrapping at 1. Inferred: the ring is the blip's own icon
//!   (the drawer binds no other texture between the two).

use m2_math::glam::Vec3;

/// The blips drawn of each group by default, and the most allowed (from
/// the 360 code: the HUD's init, 0x82374FB0, and `_MarkerSetBlipLimit`).
pub const DEFAULT_LIMIT: usize = 5;
pub const MAX_LIMIT: usize = 10;

/// How far up and down a held blip's point may go (0x82375DB0).
pub const HELD: f32 = 0.85;

/// A held blip's box stays between these shares of the screen's height.
pub const TOP: f32 = 0.075;
pub const BOTTOM: f32 = 0.925;

/// Where a blip goes on a `w` x `h` screen: its box's centre in pixels,
/// and its arrow (+1 up, -1 down, 0 none).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub x: f32,
    pub y: f32,
    pub arrow: i8,
}

/// A blip at `ndc` (x, y in -1..1, depth z) of half-size `half` pixels,
/// `ground2` its squared distance over the ground from the camera and
/// `edge` its edge distance (metres): where it is drawn, or `None`.
pub fn place(ndc: Vec3, ground2: f32, edge: f32, half: f32, (w, h): (f32, f32)) -> Option<Place> {
    let held = edge > 0.0 && ground2 <= edge * edge;
    let (mut y, mut arrow) = (ndc.y, 0);
    if held {
        arrow = if y > HELD {
            1
        } else if y < -HELD {
            -1
        } else {
            0
        };
        y = y.clamp(-HELD, HELD);
    }
    let shown =
        (-1.0..=1.0).contains(&ndc.x) && (-1.0..=1.0).contains(&y) && (0.0..=1.0).contains(&ndc.z);
    if !shown {
        return None;
    }
    let mut py = (1.0 - y) * h * 0.5 - half;
    if held {
        py = py.min(h * BOTTOM - half).max(h * TOP + half);
    }
    Some(Place {
        x: (ndc.x + 1.0) * w * 0.5,
        y: py,
        arrow,
    })
}

/// Which blips are drawn: of each group the `limit` nearest (by squared
/// distance `d2` from her), every ungrouped one.
pub fn within_limit(blips: &[(Option<&str>, f32)], limit: usize) -> Vec<bool> {
    let limit = limit.min(MAX_LIMIT);
    blips
        .iter()
        .map(|&(group, d2)| match group {
            None => true,
            Some(g) => {
                blips
                    .iter()
                    .enumerate()
                    .filter(|(_, (o, e))| *o == Some(g) && *e < d2)
                    .count()
                    < limit
            }
        })
        .collect()
}

/// The pulse ring's growth and alpha at time `seconds` (`t` gains 2 a
/// second, wrapping at 1): its size factor `1 + t` and alpha `1 - t`.
pub fn pulse(seconds: f64) -> (f32, f32) {
    let t = (seconds * 2.0).fract() as f32;
    (1.0 + t, 1.0 - t)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: (f32, f32) = (1280.0, 720.0);

    #[test]
    fn a_blip_in_view_sits_its_half_size_over_its_point() {
        let p = place(Vec3::new(0.0, 0.0, 0.5), 100.0 * 100.0, 50.0, 16.0, SCREEN).unwrap();
        assert_eq!((p.x, p.y, p.arrow), (640.0, 360.0 - 16.0, 0));
    }

    /// Above the view within its edge distance: held at 0.85 with an arrow
    /// up; beyond it, or without one, not drawn.
    #[test]
    fn a_blip_above_the_view_is_held_only_within_its_edge_distance() {
        let above = Vec3::new(0.2, 1.6, 0.5);
        let p = place(above, 40.0 * 40.0, 50.0, 16.0, SCREEN).unwrap();
        assert_eq!(p.arrow, 1);
        assert!((p.y - (0.15f32 * 360.0 - 16.0).max(0.075 * 720.0 + 16.0)).abs() < 1e-3);
        assert_eq!(place(above, 60.0 * 60.0, 50.0, 16.0, SCREEN), None);
        assert_eq!(place(above, 40.0 * 40.0, -1.0, 16.0, SCREEN), None);
        let below = place(Vec3::new(0.0, -3.0, 0.5), 1.0, 50.0, 16.0, SCREEN).unwrap();
        assert_eq!(below.arrow, -1);
        assert!(below.y <= 720.0 * BOTTOM - 16.0);
    }

    /// Only up and down are held: one off to the side or behind isn't
    /// drawn.
    #[test]
    fn a_blip_to_the_side_or_behind_is_not_drawn() {
        assert_eq!(
            place(Vec3::new(1.4, 0.0, 0.5), 1.0, 50.0, 16.0, SCREEN),
            None
        );
        assert_eq!(
            place(Vec3::new(0.0, 0.0, 1.2), 1.0, 50.0, 16.0, SCREEN),
            None
        );
    }

    #[test]
    fn only_the_nearest_of_a_group_are_drawn() {
        let mut blips: Vec<(Option<&str>, f32)> =
            (0..7).map(|i| (Some("gates"), (7 - i) as f32)).collect();
        blips.push((None, 1000.0));
        let drawn = within_limit(&blips, DEFAULT_LIMIT);
        assert_eq!(drawn, [false, false, true, true, true, true, true, true]);
        assert_eq!(within_limit(&blips, 50).iter().filter(|d| **d).count(), 8);
    }

    #[test]
    fn the_pulse_ring_grows_and_fades_twice_a_second() {
        assert_eq!(pulse(0.0), (1.0, 1.0));
        assert_eq!(pulse(0.25), (1.5, 0.5));
        assert_eq!(pulse(0.5), (1.0, 1.0));
    }
}
