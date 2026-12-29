//! Stimuli: what the world offers the AI's minds to see and hear.
//!
//! From the 360 code (`docs/fidelity/stimuli.md`):
//!
//! - **Event stimuli** (`Stimulus_PumpEvents` 0x822F2F90) are made at a
//!   point with fixed radii ([`EventKind`]):
//!   - a round's impact: heard from 30 m, seen from 20 m;
//!   - a gunshot or throw: heard from the weapon's `Audibility`, else
//!     30 m, seen from its `Visibility`, else 40 m;
//!   - a physics contact (`Stimulus_FromCollision` 0x822F2AE0) of size
//!     `s`: heard from `min(50, 10 + 2 s)`, seen from four times the
//!     body's box diagonal, times `0.1 s` under size 10, at least 1 m
//!     ([`crash_radii`]);
//!   - an object event: heard from at least 40 m;
//!   - getting into a vehicle: 1 m above it, lasting 5 s.
//! - **Ageing** (`Stimulus_Age` 0x822F1720): each gains `dt` and goes
//!   once its age reaches its lifetime.
//! - **Refresh** (`Stimulus_SetTier` 0x822F1198): a tier by speed, up to
//!   1.5 m/s 3, to 9 m/s 2, faster 1 (one more frequent for a changed
//!   state, at most 1 under 0.3 s old), and a full refresh every
//!   `(r + tier + 1) x 0.5` s ([`refresh_period`]); a tier-3 stimulus
//!   waits a gate of `0.3 + 0.2 r` s ([`tier3_gate`]). The port's minds
//!   already look over subjects by the same tiers
//!   ([`crate::ai_target::lane`]).
//! - **Disguise** (`Stimulus_Refresh` 0x822F4178): a person whose faction
//!   record carries flag 0x1000000 has both radii 0 ([`hidden_radii`]).
//! - **Noise classes** (`NoiseClass_Set` 0x822F1A60, `NoiseClass_Decay`
//!   0x822F1930): eight timers an object keeps of the noise it made
//!   ([`NoiseClass`], [`Noise`]).
//!
//! Inferred or invented here:
//!
//! - A stimulus made once (lifetime kind 0) lives [`ONCE`] s, the
//!   shortest lifetime the 360's records take, so every mind's next
//!   looks find it.
//! - Contacts under the crash floor make none (the 360 caps its queue
//!   instead: over 20 queued, only objects with a `Stimulus`).

use std::collections::HashMap;

use m2_math::glam::Vec3;

/// A round's impact: heard from, seen from (metres).
pub const IMPACT_HEARD: f32 = 30.0;
pub const IMPACT_SEEN: f32 = 20.0;
/// A gunshot's, where its weapon's `Stimulus` gives none.
pub const SHOT_HEARD: f32 = 30.0;
pub const SHOT_SEEN: f32 = 40.0;
/// The loudest a contact is heard from, and its base and slope.
pub const CRASH_HEARD_MAX: f32 = 50.0;
/// The box diagonal a crash's body is taken to have, metres (invented: a
/// car's; the bodies' own boxes are not passed).
pub const CRASH_DIAGONAL: f32 = 5.0;
/// An object event is heard from at least this far.
pub const OBJECT_EVENT_HEARD: f32 = 40.0;
/// Getting into a vehicle: how long, and how far above it.
pub const ENTRY_SECONDS: f32 = 5.0;
pub const ENTRY_LIFT: f32 = 1.0;
/// The lifetime of a stimulus made once (inferred).
pub const ONCE: f32 = 0.3;
/// Speed bands of the tiers, m/s.
pub const TIER_SLOW: f32 = 1.5;
pub const TIER_FAST: f32 = 9.0;

/// What made an event stimulus (the record's kind number on the 360).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EventKind {
    /// 11.
    Impact,
    /// 19.
    Shot,
    /// 35.
    Crash,
    /// 43.
    ObjectEvent,
    /// 7.
    VehicleEntry,
}

impl EventKind {
    pub fn kind_number(self) -> u32 {
        match self {
            Self::Impact => 11,
            Self::Shot => 19,
            Self::Crash => 35,
            Self::ObjectEvent => 43,
            Self::VehicleEntry => 7,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Impact => "impact",
            Self::Shot => "gunshot",
            Self::Crash => "crash",
            Self::ObjectEvent => "object event",
            Self::VehicleEntry => "vehicle entry",
        }
    }
}

/// A contact of `size` against a body whose box diagonal is `diagonal`:
/// heard from, seen from.
pub fn crash_radii(size: f32, diagonal: f32) -> (f32, f32) {
    let heard = (10.0 + 2.0 * size).min(CRASH_HEARD_MAX);
    let mut seen = 4.0 * diagonal;
    if size < 10.0 {
        seen *= size * 0.1;
    }
    (heard, seen.max(1.0))
}

/// A stimulus's tier by its speed (m/s), its age (s), whether its state
/// just changed, and whether it is a point event of a person's kind.
pub fn tier(speed: f32, age: f32, changed: bool, point: Option<bool>) -> u32 {
    if let Some(person) = point {
        return if person { 0 } else { 1 };
    }
    let mut t = if speed <= TIER_SLOW {
        3
    } else if speed <= TIER_FAST {
        2
    } else {
        1
    };
    if changed && t > 1 {
        t -= 1;
    }
    if age < ONCE && t > 1 {
        t = 1;
    }
    t
}

/// Seconds to a stimulus's next full refresh, at tier `tier` and random
/// `r` in 0..1.
pub fn refresh_period(tier: u32, r: f32) -> f32 {
    (r + tier as f32 + 1.0) * 0.5
}

/// A tier-3 stimulus's gate, seconds.
pub fn tier3_gate(r: f32) -> f32 {
    0.3 + 0.2 * r
}

/// A person's radii (seen, heard) as the 360 keeps them: both 0 when their
/// faction hides them (a disguise).
pub fn hidden_radii(hidden: bool, seen: f32, heard: f32) -> (f32, f32) {
    if hidden { (0.0, 0.0) } else { (seen, heard) }
}

/// An event stimulus.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Event {
    /// Its id (negative on the 360; counted up here from 1).
    pub id: u32,
    pub kind: EventKind,
    pub at: Vec3,
    pub seen: f32,
    pub heard: f32,
    pub age: f32,
    pub lifetime: f32,
    /// Who made it (a shooter, a driver), as the caller numbers them.
    pub by: Option<u32>,
    /// The weapon of a gunshot (one stimulus a weapon, refreshed).
    pub weapon: Option<u32>,
}

/// The events alive now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Store {
    pub events: Vec<Event>,
    next: u32,
    /// Made since the start, by kind, for the log.
    pub made: HashMap<EventKind, u32>,
}

impl Store {
    fn push(
        &mut self,
        kind: EventKind,
        at: Vec3,
        (seen, heard): (f32, f32),
        lifetime: f32,
        by: Option<u32>,
    ) -> u32 {
        self.next += 1;
        *self.made.entry(kind).or_default() += 1;
        self.events.push(Event {
            id: self.next,
            kind,
            at,
            seen,
            heard,
            age: 0.0,
            lifetime,
            by,
            weapon: None,
        });
        self.next
    }

    /// A round struck at `at`, fired by `by`.
    pub fn impact(&mut self, at: Vec3, by: Option<u32>) -> u32 {
        self.push(EventKind::Impact, at, (IMPACT_SEEN, IMPACT_HEARD), ONCE, by)
    }

    /// `by` fired `weapon` from `at`; `radii` its `Stimulus` (seen,
    /// heard) where it has one. A weapon keeps one stimulus, made new by
    /// each shot.
    pub fn shot(
        &mut self,
        at: Vec3,
        by: Option<u32>,
        weapon: u32,
        radii: Option<(f32, f32)>,
    ) -> u32 {
        let (seen, heard) = radii.unwrap_or((SHOT_SEEN, SHOT_HEARD));
        if let Some(e) = self
            .events
            .iter_mut()
            .find(|e| e.kind == EventKind::Shot && e.weapon == Some(weapon))
        {
            e.at = at;
            e.age = 0.0;
            e.by = by;
            *self.made.entry(EventKind::Shot).or_default() += 1;
            return e.id;
        }
        let id = self.push(EventKind::Shot, at, (seen, heard), ONCE, by);
        if let Some(e) = self.events.last_mut() {
            e.weapon = Some(weapon);
        }
        id
    }

    /// A contact of `size` at `at` against a body of box diagonal
    /// `diagonal`.
    pub fn crash(&mut self, at: Vec3, size: f32, diagonal: f32, by: Option<u32>) -> u32 {
        let (heard, seen) = crash_radii(size, diagonal);
        self.push(EventKind::Crash, at, (seen, heard), ONCE, by)
    }

    /// An object event at `at`, heard from `heard` (at least 40 m) and
    /// seen from `seen`.
    pub fn object_event(&mut self, at: Vec3, seen: f32, heard: f32) -> u32 {
        self.push(
            EventKind::ObjectEvent,
            at,
            (seen, heard.max(OBJECT_EVENT_HEARD)),
            ONCE,
            None,
        )
    }

    /// `by` got into the vehicle at `at`. Its radii are not traced; it is
    /// seen as a person is (`seen`).
    pub fn vehicle_entry(&mut self, at: Vec3, seen: f32, by: Option<u32>) -> u32 {
        self.push(
            EventKind::VehicleEntry,
            at + Vec3::Y * ENTRY_LIFT,
            (seen, 0.0),
            ENTRY_SECONDS,
            by,
        )
    }

    /// Ages them all, dropping those whose lifetime is up.
    pub fn age(&mut self, dt: f32) {
        for e in &mut self.events {
            e.age += dt;
        }
        self.events.retain(|e| e.age < e.lifetime);
    }
}

/// The eight noise classes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoiseClass {
    Bullet,
    BulletLarge,
    Rocket,
    Throw,
    Charge,
    /// Owning ordnance a script launches (0x82391B88).
    Five,
    /// A player's melee bash (0x8222A828).
    Six,
    Driving,
}

impl NoiseClass {
    /// Its timer, seconds.
    pub fn seconds(self) -> f32 {
        [1.0, 2.0, 6.0, 6.0, 2.0, 15.0, 1.0, 3.0][self as usize]
    }

    /// The class firing a weapon of damage key `key` sets: `Bullet`,
    /// `BulletLarge`, `Rocket` or `RocketLarge`.
    pub fn of_weapon(key: u32) -> Option<Self> {
        let h = m2_assets::name_hash;
        if key == h("Bullet") {
            Some(Self::Bullet)
        } else if key == h("BulletLarge") {
            Some(Self::BulletLarge)
        } else if key == h("Rocket") || key == h("RocketLarge") {
            Some(Self::Rocket)
        } else {
            None
        }
    }
}

/// Driving faster than this sets the driver's [`NoiseClass::Driving`].
pub const DRIVING_NOISE: f32 = 4.0;

/// The objects' noise timers; an object's record goes when all are 0.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Noise {
    timers: HashMap<u32, [f32; 8]>,
}

impl Noise {
    pub fn set(&mut self, who: u32, class: NoiseClass) {
        let t = self.timers.entry(who).or_default();
        t[class as usize] = class.seconds();
    }

    pub fn decay(&mut self, dt: f32) {
        for t in self.timers.values_mut() {
            for v in t.iter_mut() {
                *v = (*v - dt).max(0.0);
            }
        }
        self.timers.retain(|_, t| t.iter().any(|&v| v > 0.0));
    }

    /// Whether `who` made `class` of noise within its time.
    pub fn making(&self, who: u32, class: NoiseClass) -> bool {
        self.timers
            .get(&who)
            .is_some_and(|t| t[class as usize] > 0.0)
    }

    pub fn len(&self) -> usize {
        self.timers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.timers.is_empty()
    }
}

/// How much of a sound's strength is heard at `distance` metres
/// (`Mind_PickLoudestSound` 0x822DAB78): all of it to 2 m, 0.75 to 5 m,
/// 0.5 to 10 m, 0.25 beyond.
pub fn heard_share(distance: f32) -> f32 {
    match distance * distance {
        d if d > 100.0 => 0.25,
        d if d > 25.0 => 0.5,
        d if d > 4.0 => 0.75,
        _ => 1.0,
    }
}

/// How long a mind keeps the sound it picked, s (0x822DAB78: 5.0).
pub const LOUDEST_HOLD: f32 = 5.0;

/// The sound a mind last picked as the loudest (the mind's +0x1660 to
/// +0x1678).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Loudest {
    /// The pick's timer (+0x166C): no new pick till it runs out.
    pub hold: f32,
    /// What it picked, and how strong it was heard (+0x1678, +0x1668).
    pub picked: Option<(u32, f32)>,
}

impl Loudest {
    /// Runs its timer down by `dt`; once it has run out, picks among
    /// `sounds` (each a key, its strength and how far it is, m) the one
    /// heard strongest ([`heard_share`]): the key picked now, if any.
    ///
    /// From the 360 code: a sound replaces the pick only when stronger
    /// than it while a pick stands; a pick holds [`LOUDEST_HOLD`] s.
    /// Inferred: the pick stands only while its time runs (the flag the
    /// 360 tests, +0x1671, is cleared elsewhere, not traced).
    pub fn pick(
        &mut self,
        sounds: impl IntoIterator<Item = (u32, f32, f32)>,
        dt: f32,
    ) -> Option<u32> {
        if self.hold > 0.0 {
            self.hold -= dt;
            return None;
        }
        self.picked = None;
        let mut now = None;
        for (key, strength, distance) in sounds {
            let heard = strength * heard_share(distance);
            if heard == 0.0 {
                continue;
            }
            if self.picked.is_none_or(|(_, best)| best < heard) {
                self.picked = Some((key, heard));
                self.hold = LOUDEST_HOLD;
                now = Some(key);
            }
        }
        now
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 0x822DAB78: strength cut to 1, 0.75, 0.5, 0.25 past 2, 5 and 10 m;
    // the strongest picked and held 5 s.
    #[test]
    fn the_loudest_sound_is_picked_by_strength_cut_by_distance_and_held() {
        assert_eq!(heard_share(1.5), 1.0);
        assert_eq!(heard_share(4.0), 0.75);
        assert_eq!(heard_share(8.0), 0.5);
        assert_eq!(heard_share(30.0), 0.25);
        let mut l = Loudest::default();
        // A strong sound far off (1 x 0.25) loses to a weaker one near
        // (0.6 x 0.75).
        let got = l.pick([(1, 1.0, 30.0), (2, 0.6, 4.0), (3, 0.1, 1.0)], 0.1);
        assert_eq!(got, Some(2));
        assert_eq!(l.picked, Some((2, 0.6 * 0.75)));
        // Held: nothing new for 5 s, however loud.
        let mut ticks = 0;
        while l.pick([(4, 1.0, 1.0)], 0.1).is_none() {
            ticks += 1;
            assert!(ticks < 100);
        }
        assert!((49..=51).contains(&ticks), "{ticks}");
        assert_eq!(l.picked.map(|p| p.0), Some(4));
    }

    #[test]
    fn events_take_the_360s_radii_and_go_with_age() {
        let mut s = Store::default();
        s.impact(Vec3::ZERO, Some(1));
        let e = s.events[0];
        assert_eq!((e.heard, e.seen, e.kind.kind_number()), (30.0, 20.0, 11));
        s.shot(Vec3::ZERO, Some(1), 77, None);
        s.shot(Vec3::X, Some(1), 77, None);
        let shots: Vec<_> = s
            .events
            .iter()
            .filter(|e| e.kind == EventKind::Shot)
            .collect();
        assert_eq!(shots.len(), 1, "one a weapon");
        assert_eq!(
            (shots[0].heard, shots[0].seen, shots[0].at),
            (30.0, 40.0, Vec3::X)
        );
        s.vehicle_entry(Vec3::ZERO, 10.0, None);
        s.object_event(Vec3::ZERO, 5.0, 10.0);
        assert_eq!(s.events.last().unwrap().heard, 40.0);
        s.age(0.31);
        assert_eq!(s.events.len(), 1, "the entry lasts 5 s");
        assert_eq!(s.events[0].at, Vec3::Y);
        s.age(5.0);
        assert!(s.events.is_empty());
    }

    #[test]
    fn a_crash_is_heard_by_its_size() {
        assert_eq!(crash_radii(5.0, 4.0), (20.0, 8.0));
        assert_eq!(crash_radii(30.0, 4.0), (50.0, 16.0));
        assert_eq!(crash_radii(0.5, 1.0).1, 1.0);
    }

    #[test]
    fn tiers_and_refreshes() {
        assert_eq!(tier(0.0, 10.0, false, None), 3);
        assert_eq!(tier(5.0, 10.0, false, None), 2);
        assert_eq!(tier(20.0, 10.0, false, None), 1);
        assert_eq!(tier(5.0, 10.0, true, None), 1);
        assert_eq!(tier(0.0, 0.1, false, None), 1);
        assert_eq!(tier(0.0, 10.0, false, Some(true)), 0);
        assert_eq!(refresh_period(3, 0.0), 2.0);
        assert_eq!(refresh_period(3, 1.0), 2.5);
        assert_eq!(refresh_period(1, 0.0), 1.0);
        assert!((tier3_gate(1.0) - 0.5).abs() < 1e-6);
        assert_eq!(hidden_radii(true, 40.0, 10.0), (0.0, 0.0));
    }

    #[test]
    fn noise_classes_run_out() {
        let mut n = Noise::default();
        n.set(
            1,
            NoiseClass::of_weapon(m2_assets::name_hash("Rocket")).unwrap(),
        );
        n.set(2, NoiseClass::Bullet);
        n.decay(1.5);
        assert!(n.making(1, NoiseClass::Rocket));
        assert!(!n.making(2, NoiseClass::Bullet));
        assert_eq!(n.len(), 1);
        n.decay(5.0);
        assert!(n.is_empty());
        assert_eq!(NoiseClass::Driving.seconds(), 3.0);
    }
}
