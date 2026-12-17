//! People are solid to each other.
//!
//! From the 360 code: a person on foot is a Havok character proxy on
//! collision layer 21 ([`crate::gunner_aim::PERSON_LAYER`]), and that
//! layer meets itself ([`crate::collision_layers`]). The proxy's contact
//! callback (0x82176830) keeps another person among the surfaces a walk is
//! solved against, unless they ride something or are held (their human
//! physics' skip flag, +0x224). So a walk stops at a person, or slides
//! round them, as at a wall, and moves nobody. `HumanPhys_Ctor`
//! (0x82176F38) gives the proxy its keep distance, 0.05 m, and the speed
//! it is put out of what it stands inside of, 1 m/s.
//!
//! Inferred: a person met counts as standing still (the library's own
//! behaviour for a phantom, not read in the program).

use m2_math::glam::Vec3;

/// A person others can't walk through.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SolidPerson {
    /// Whose body it is ([`crate::physics::Character::person`]): nobody
    /// meets their own.
    pub id: u32,
    /// Feet.
    pub at: Vec3,
    pub radius: f32,
    pub height: f32,
}

/// How far from a person another is kept, metres: the proxy's keep
/// distance (0x82176F38).
pub const KEEP: f32 = 0.05;

/// How fast a person standing inside another is put out, m/s: the proxy's
/// penetration recovery speed (0x82176F38, its settings' +0x68).
pub const RECOVERY: f32 = 1.0;

/// How far apart on the level two capsules' middles are when they touch;
/// `None` one clear over the other.
fn touching(a: (Vec3, f32, f32), b: &SolidPerson) -> Option<f32> {
    let (feet, radius, height) = a;
    // The straight parts of the two, and the gap between them upwards.
    let span = |y: f32, r: f32, h: f32| (y + r, y + (h - r).max(r));
    let (low, high) = span(feet.y, radius, height);
    let (other_low, other_high) = span(b.at.y, b.radius, b.height);
    let gap = (other_low - high).max(low - other_high).max(0.0);
    let reach = radius + b.radius;
    (gap < reach).then(|| (reach * reach - gap * gap).sqrt())
}

/// What the walk `walk` (m/s) of `person`, standing at `feet`, `radius`
/// round and `height` tall, comes to among `people` in a step of `dt`:
/// the walk they leave, and the push (m/s) that puts one standing inside
/// another out of them.
pub fn walk_among(
    person: Option<u32>,
    (feet, radius, height): (Vec3, f32, f32),
    walk: Vec3,
    people: &[SolidPerson],
    dt: f32,
) -> (Vec3, Vec3) {
    let mut left = walk.with_y(0.0);
    let mut push = Vec3::ZERO;
    if dt <= 0.0 {
        return (left, push);
    }
    let within = left.length() * dt + KEEP;
    // Those the step could reach: which way they are, and how fast it may
    // go at them.
    let mut near: Vec<(Vec3, f32)> = Vec::new();
    for other in people {
        if person == Some(other.id) {
            continue;
        }
        let to = (other.at - feet).with_y(0.0);
        let Some(reach) = touching((feet, radius, height), other) else {
            continue;
        };
        let apart = to.length();
        if apart - reach > within {
            continue;
        }
        // In the very same place, each goes their own way.
        let way = to.try_normalize().unwrap_or_else(|| {
            if person.is_none_or(|p| p < other.id) {
                Vec3::X
            } else {
                Vec3::NEG_X
            }
        });
        let gap = apart - reach;
        near.push((way, (gap - KEEP).max(0.0) / dt));
        if gap < 0.0 {
            push -= way * RECOVERY.min(-gap / dt);
        }
    }
    // Each takes the part of the walk into it away; twice round, as one
    // may turn it into another, and where that leaves a walk into one
    // still (a corner of them), it stops.
    for _ in 0..2 {
        for &(way, most) in &near {
            let into = left.dot(way);
            if into > most {
                left -= way * (into - most);
            }
        }
    }
    if near.iter().any(|&(way, most)| left.dot(way) > most + 1e-3) {
        left = Vec3::ZERO;
    }
    (left, push.clamp_length_max(RECOVERY))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;
    const BODY: (f32, f32) = (0.35, 1.8);

    fn other(at: Vec3) -> SolidPerson {
        SolidPerson {
            id: 2,
            at,
            radius: BODY.0,
            height: BODY.1,
        }
    }

    /// Where a walk of `walk` from `from` ends after `seconds`.
    fn walked(from: Vec3, walk: Vec3, people: &[SolidPerson], seconds: f32) -> Vec3 {
        let mut at = from;
        for _ in 0..(seconds / DT) as usize {
            let (left, push) = walk_among(Some(1), (at, BODY.0, BODY.1), walk, people, DT);
            at += (left + push) * DT;
        }
        at
    }

    #[test]
    fn a_walk_stops_at_a_person() {
        let end = walked(Vec3::ZERO, Vec3::X * 5.0, &[other(Vec3::X * 3.0)], 2.0);
        assert!((end.x - (3.0 - 0.7 - KEEP)).abs() < 0.01, "{end}");
        // And slides round one it meets off the middle.
        let aside = other(Vec3::new(3.0, 0.0, 0.2));
        let end = walked(Vec3::ZERO, Vec3::X * 5.0, &[aside], 2.0);
        assert!(end.x > 4.0 && end.z < 0.0, "{end}");
    }

    #[test]
    fn one_inside_another_is_put_out_at_a_metre_a_second() {
        let people = [other(Vec3::X * 0.2)];
        let end = walked(Vec3::ZERO, Vec3::ZERO, &people, 0.25);
        assert!((end.x + 0.25).abs() < 0.02, "{end}");
        let end = walked(Vec3::ZERO, Vec3::ZERO, &people, 3.0);
        assert!((end.x + 0.5).abs() < 0.01, "{end}");
        // Two in the very same place part.
        let same = other(Vec3::ZERO);
        assert!(walked(Vec3::ZERO, Vec3::ZERO, &[same], 3.0).length() > 0.69);
    }

    #[test]
    fn nobody_meets_themselves_or_someone_a_floor_away() {
        let me = SolidPerson {
            id: 1,
            ..other(Vec3::ZERO)
        };
        let over = other(Vec3::new(1.0, 2.5, 0.0));
        let end = walked(Vec3::ZERO, Vec3::X * 2.0, &[me, over], 1.0);
        assert!((end.x - 2.0).abs() < 0.05, "{end}");
    }
}
