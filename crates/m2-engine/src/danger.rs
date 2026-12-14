//! A person's danger sectors: eight compass sectors that remember which
//! way something happened, fade, and turn a person at ease to face the
//! nearest of them. From the 360 code (`docs/fidelity/ai-behaviour-flags-and-actions.md`)
//! unless a line says otherwise.
//!
//! - **The sector of a way** (`Sector_FromDir` 0x822D6EE0): by the signs
//!   of x and z and which is larger, eight sectors of 45°.
//! - **Noting** (`DangerSectors_Note` 0x822D6AD8, called by the percept
//!   handlers 0x822DE380, 0x822DE528, 0x822DF988 and 0x822E02A0): the
//!   sector of the way to what happened keeps that way, its strength
//!   becomes `1 - (1 - a)(1 - b)` and it is flagged. The handlers note
//!   0.4 ([`NOTE`]) for a sighting or an event, 0.5 for a vehicle whose
//!   way to him is clear, and the sound's own strength while he idles.
//! - **Fading** (`DangerSectors_Decay` 0x822D6DE8, each mind update):
//!   each flagged strength times [`FADE`]; the timer counts down, held
//!   to 0 to [`HOLD`] s.
//! - **Merging** (`DangerSectors_Merge` 0x822D6F68): strengths combine
//!   the same way, flags join, a flagged way is copied, the timer takes
//!   the larger.
//! - **Facing** (`DangerSectors_Look` 0x822D6B60, from the mind update
//!   0x822D9688): from the sector he faces, the nearest flagged one,
//!   looking up to three either way (wrapping by 7, as the 360 does). It
//!   is cleared; if its heading differs from his by more than
//!   [`SAME_WAY`] he is given a `face` goal ([`LOOK_PRIORITY`], decay 1)
//!   at his place plus [`REACH`] times its way, and the timer is set to
//!   [`HOLD`].

use m2_math::glam::Vec3;

/// A sector's strength is multiplied by this each update (0x820F922C).
pub const FADE: f32 = 0.986;
/// The timer's longest, and what a look sets it to, seconds (0x820BAF84).
pub const HOLD: f32 = 5.0;
/// He looks again once the timer is under this (0x820B7A44).
pub const READY_BELOW: f32 = 1.0e-4;
/// What a sighting or an event notes (0x820C7734).
pub const NOTE: f32 = 0.4;
/// What a vehicle whose way to him is clear notes (0x820D9EDC).
pub const NOTE_VEHICLE: f32 = 0.5;
/// How far along a sector's way the `face` goal's point is (0x820B7FB8):
/// times the way as noted (not made unit).
pub const REACH: f32 = 50.0;
/// The `face` goal's priority (0x820C7734).
pub const LOOK_PRIORITY: f32 = 0.4;
/// Headings this close are the same way, radians (0x820B8170).
pub const SAME_WAY: f32 = 0.05;
/// The mind's update is skipped for this when the step is this long or
/// longer, seconds (0x820D9EDC).
pub const LONGEST_STEP: f32 = 0.5;

/// One sector.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sector {
    /// The way to what was noted last (from him).
    pub way: Vec3,
    pub strength: f32,
    pub flagged: bool,
}

/// A person's eight sectors and their timer.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DangerSectors {
    pub sectors: [Sector; 8],
    pub timer: f32,
}

/// The sector of way `d` (`Sector_FromDir` 0x822D6EE0).
pub fn sector_of(d: Vec3) -> usize {
    let (x, z) = (d.x, d.z);
    let same = (z > 0.0) == (x > 0.0);
    let flip = (z.abs() < x.abs()) != same;
    flip as usize + same as usize * 2 + if x > 0.0 { 4 } else { 0 }
}

/// `1 - (1 - a)(1 - b)`, as the 360 works it.
fn combine(a: f32, b: f32) -> f32 {
    let (hi, lo) = if a < b { (b, a) } else { (a, b) };
    (1.0 - hi) * lo + hi
}

/// The heading of `v` about y.
fn heading(v: Vec3) -> f32 {
    v.x.atan2(v.z)
}

impl DangerSectors {
    /// Notes something `strength` strong along `way` from him.
    pub fn note(&mut self, way: Vec3, strength: f32) {
        let s = &mut self.sectors[sector_of(way)];
        s.way = way;
        s.strength = combine(s.strength, strength);
        s.flagged = true;
    }

    /// One mind update `dt` seconds on.
    pub fn fade(&mut self, dt: f32) {
        for s in self.sectors.iter_mut().filter(|s| s.flagged) {
            s.strength *= FADE;
        }
        let t = (self.timer - dt).min(HOLD);
        self.timer = if t < 0.0 { 0.0 } else { t };
    }

    /// Takes in `other`'s sectors.
    pub fn merge(&mut self, other: &DangerSectors) {
        for (s, o) in self.sectors.iter_mut().zip(&other.sectors) {
            s.strength = combine(s.strength, o.strength);
            s.flagged |= o.flagged;
            if o.flagged {
                s.way = o.way;
            }
        }
        self.timer = self.timer.max(other.timer);
    }

    /// Whether he may look now.
    pub fn ready(&self) -> bool {
        self.timer < READY_BELOW
    }

    /// The nearest flagged sector to the way he `faces`, cleared: the
    /// point to face from `at`, when it is not already his way. Sets the
    /// timer when it gives one.
    pub fn look(&mut self, at: Vec3, faces: Vec3) -> Option<Vec3> {
        let from = sector_of(faces) as i32;
        let found = (0..4).find_map(|k| {
            let down = if from - k < 0 { from - k + 7 } else { from - k };
            let up = if from + k > 7 { from + k - 7 } else { from + k };
            [down, up]
                .into_iter()
                .find(|&i| self.sectors[i as usize].flagged)
        })?;
        let s = &mut self.sectors[found as usize];
        s.strength = 0.0;
        s.flagged = false;
        if (heading(s.way) - heading(faces)).abs() <= SAME_WAY {
            return None;
        }
        self.timer = HOLD;
        Some(at + s.way * REACH)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sectors_split_the_compass_in_eight() {
        let mut seen = std::collections::HashSet::new();
        for i in 0..8 {
            let a = (i as f32 + 0.5) * std::f32::consts::FRAC_PI_4;
            seen.insert(sector_of(Vec3::new(a.sin(), 0.0, a.cos())));
        }
        assert_eq!(seen.len(), 8);
        // Either side of east.
        assert_eq!(sector_of(Vec3::new(1.0, 0.0, 0.1)), 6);
        assert_eq!(sector_of(Vec3::new(1.0, 0.0, -0.1)), 5);
    }

    #[test]
    fn noting_combines_and_fading_takes_0_986_an_update() {
        let mut d = DangerSectors::default();
        d.note(Vec3::Z * 10.0, NOTE);
        d.note(Vec3::Z * 20.0, 0.5);
        let s = d.sectors[sector_of(Vec3::Z)];
        assert!((s.strength - 0.7).abs() < 1e-6 && s.flagged);
        assert_eq!(s.way, Vec3::Z * 20.0);
        d.timer = 9.0;
        d.fade(0.1);
        let s = d.sectors[sector_of(Vec3::Z)];
        assert!((s.strength - 0.7 * FADE).abs() < 1e-6);
        assert_eq!(d.timer, HOLD);
        d.fade(10.0);
        assert_eq!(d.timer, 0.0);
    }

    #[test]
    fn merging_joins_flags_and_takes_the_longer_timer() {
        let (mut a, mut b) = (DangerSectors::default(), DangerSectors::default());
        a.note(Vec3::X, 0.5);
        b.note(Vec3::X * 3.0, 0.5);
        b.note(Vec3::NEG_Z, 0.4);
        b.timer = 2.0;
        a.merge(&b);
        assert!((a.sectors[sector_of(Vec3::X)].strength - 0.75).abs() < 1e-6);
        assert_eq!(a.sectors[sector_of(Vec3::X)].way, Vec3::X * 3.0);
        assert!(a.sectors[sector_of(Vec3::NEG_Z)].flagged);
        assert_eq!(a.timer, 2.0);
    }

    // Facing north, a shot to the east: he faces it (50 times the way)
    // once, and not again until the timer runs out; one straight ahead
    // is cleared without a look.
    #[test]
    fn he_faces_the_nearest_flagged_sector_once() {
        let mut d = DangerSectors::default();
        let at = Vec3::new(5.0, 0.0, 5.0);
        d.note(Vec3::new(10.0, 0.0, 1.0), NOTE);
        assert!(d.ready());
        assert_eq!(
            d.look(at, Vec3::Z),
            Some(at + Vec3::new(10.0, 0.0, 1.0) * REACH)
        );
        assert!(!d.ready() && d.sectors.iter().all(|s| !s.flagged));
        assert_eq!(d.look(at, Vec3::Z), None);
        d.note(Vec3::Z, NOTE);
        d.timer = 0.0;
        assert_eq!(d.look(at, Vec3::Z), None);
        assert!(d.sectors.iter().all(|s| !s.flagged));
    }

    // From sector 0 the search wraps down to 6 (by 7, not 8) and so never
    // reaches 7 going down; 7 is found going up from 4 by 3.
    #[test]
    fn the_search_wraps_by_seven() {
        let mut d = DangerSectors::default();
        d.sectors[7].flagged = true;
        d.sectors[7].way = Vec3::X;
        let faces0 = (0..64)
            .map(|i| {
                let a = i as f32 * std::f32::consts::TAU / 64.0;
                Vec3::new(a.sin(), 0.0, a.cos())
            })
            .find(|v| sector_of(*v) == 0)
            .unwrap();
        // 0 - 1 wraps to 6, 0 + 1..3 are 1..3: 7 is out of reach.
        assert_eq!(d.look(Vec3::ZERO, faces0), None);
        assert!(d.sectors[7].flagged);
    }
}
