//! What a mind senses of each subject: the 360's sensing records. From
//! the 360 code unless a line says otherwise.
//!
//! A mind's sense query (0x822E89B0) measures a subject from the mind's
//! sense origin (its body, or its task's vehicle's, 0x822D9C10) and keeps
//! the result only if it sees or hears it well enough ([`sense`]). A kept
//! result is merged into the mind's record of that subject (0x822D6030),
//! one of at most [`RECORDS`] ([`SenseTable`]), which the mind rates at
//! each think (0x822DDF50).
//!
//! One of those per-think steps (0x822DF988, entry 4, mask bit 0x10, of the table at
//! 0x82B77DE8) is where the disguise meter is fed: a mind fresh on a
//! vehicle a player drives, in sight and within her range ([`feeds_disguise`]) offers itself
//! to her watchers (0x82445EC8, ported in `vehicle_disguise`),
//! and if it was taken raises one of two events ([`SeenOutcome`]).
//!
//! When a mind is reset or goes, both players' watchers drop it
//! (0x822F8A10 calling 0x82446008): [`SenseTable::forget_all`] and the
//! caller's "mind dropped" signal stand for that.

use m2_math::glam::Vec3;

/// The most records a mind keeps (0x822D5EF0 makes no more past 0x50;
/// its +0x820 table hashes them in 0x80 slots).
pub const RECORDS: usize = 0x50;

/// How long a record outlives its last update, seconds (+0x94, set by
/// 0x822D51E8; 0x822DE240 frees it once +0x8C passes it).
pub const RECORD_LIFETIME: f32 = 30.0;

/// The same for a plain object's record (its flags bit 0).
pub const OBJECT_RECORD_LIFETIME: f32 = 3.0;

/// Within this distance a subject counts as in sight whatever way the
/// mind faces, metres.
pub const NEAR_SIGHT: f32 = 2.0;

/// Share of the sight reach in the record's likelihood (+0x68).
pub const LIKELY_SHARE: f32 = 0.75;

/// Reach multiplier for an urgent query (the subject in the mind's slot).
pub const URGENT_REACH: f32 = 1.5;

/// A record is fresh enough to feed the disguise meter below this age,
/// seconds (its +0x8C, 0x822DF988).
pub const FRESH: f32 = 0.5;

/// Strength of the two disguise events.
pub const EVENT_STRENGTH: f32 = 50.0;

/// The chatter event of a mind that sees her while she is disguised: it
/// asks who that is, her vehicle the line's third object.
pub const SEEN_THROUGH_DISGUISE: u32 = 0x4E1A_2D0D;

/// The chatter event of a mind that sees her just after her disguise wore
/// off. It has no third object.
pub const SEEN_UNDISGUISED: u32 = 0x2E16_ACCD;

/// Within this many seconds of her disguise ending (the player's +0x3B0,
/// her disguise block's [6],
/// [`since_ended`](crate::vehicle_disguise::VehicleDisguise::since_ended)) an undisguised
/// sighting raises [`SEEN_UNDISGUISED`].
pub const UNDISGUISED_BELOW: f32 = 5.0;

/// A mind's senses (its +0x7E0 block).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SenseBlock {
    /// Where it senses from.
    pub origin: Vec3,
    /// Which way it faces (unit).
    pub facing: Vec3,
    /// Its `Hearing` and `Vision` (block +0x18, +0x1C).
    pub hearing: f32,
    pub vision: f32,
    /// Cosine of half its view cone (+0x20).
    pub cone_cos: f32,
    /// Scale on both reaches (+0x24).
    pub scale: f32,
    /// The least sight plus hearing a result needs to be kept (+0x28).
    pub threshold: f32,
}

/// What is sensed of: where, and how visible and audible it is (its
/// `Visibility` and `Audibility`: the subject's +0x58 and +0x5C).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Subject {
    pub position: Vec3,
    pub visibility: f32,
    pub audibility: f32,
    /// A person, as against a vehicle or other object.
    pub person: bool,
    /// A plain object (flags bit 0), as against a person or vehicle.
    pub object: bool,
    /// Being forgotten (its flags bit 36): kept at full strength.
    pub forgotten: bool,
}

/// A mind's record of one subject.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SenseRecord {
    /// From the mind to it (+0x50..+0x58).
    pub offset: Vec3,
    /// How far, metres (+0x5C), and how far across the ground (+0x60).
    pub distance: f32,
    pub flat_distance: f32,
    /// How likely it is seen (+0x68).
    pub likelihood: f32,
    /// How well heard and how well seen, 0 to 1 (+0x6C, +0x70).
    pub hearing: f32,
    pub sight: f32,
    /// Perceived on this query (+0x74 bit 31).
    pub perceived: bool,
    /// Seconds since last merged (+0x8C).
    pub since_update: f32,
    /// A person, as against a vehicle or other object.
    pub person: bool,
    /// Its lifetime after an update ([`RECORD_LIFETIME`] or
    /// [`OBJECT_RECORD_LIFETIME`]).
    pub lifetime: f32,
}

/// One sense query of `subject` (0x822E89B0): `None` when neither seen
/// nor heard well enough to keep. `urgent` reaches [`URGENT_REACH`]
/// further; `perceive` is what the perceived bit takes where it is set.
pub fn sense(
    block: &SenseBlock,
    subject: &Subject,
    urgent: bool,
    perceive: bool,
) -> Option<SenseRecord> {
    let k = if urgent { URGENT_REACH } else { 1.0 };
    let offset = subject.position - block.origin;
    let distance = offset.length();
    let flat_distance = offset.with_y(0.0).length();
    let mut rec = SenseRecord {
        offset,
        distance,
        flat_distance,
        likelihood: 0.0,
        hearing: 0.0,
        sight: 0.0,
        perceived: false,
        since_update: 0.0,
        person: subject.person,
        lifetime: if subject.object {
            OBJECT_RECORD_LIFETIME
        } else {
            RECORD_LIFETIME
        },
    };
    if subject.audibility > 0.0 {
        let reach = block.hearing * block.scale * k * subject.audibility;
        if distance < reach {
            rec.perceived = perceive;
            rec.hearing = 1.0 - distance / reach;
        }
    }
    if subject.visibility > 0.0 {
        let reach = block.vision * block.scale * k * subject.visibility;
        let r = reach * LIKELY_SHARE;
        rec.likelihood = r * r / (r * r + distance * distance);
        let in_cone = block.cone_cos * distance < block.facing.dot(offset);
        if distance < NEAR_SIGHT || (in_cone && distance < reach) {
            rec.perceived = perceive;
            rec.sight = 1.0 - distance / reach;
        }
    }
    if subject.forgotten {
        rec.sight = 1.0;
        rec.hearing = 1.0;
        rec.perceived = false;
        return Some(rec);
    }
    (rec.hearing + rec.sight > block.threshold).then_some(rec)
}

/// A mind's records, by the caller's subject number (its +0x820 table),
/// each with whether its last look found it (ours: what it rates as in
/// sight between looks).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SenseTable {
    records: Vec<(u32, SenseRecord, bool)>,
    /// Those another mind's sighting call told it of
    /// ([`SenseTable::tell_seen`]), with the seconds left that they count
    /// as in sight (the percept's +0x64).
    told: Vec<(u32, f32)>,
}

/// How long a sighting call makes its hearers count its target as in
/// sight, seconds (0x822DE528's kind 0x18: the percept's +0x64 set to
/// 0x820D3254, 0.9; while +0x64 is above 0 the percept's visibility is
/// held at 1, 0x822DDF50).
pub const TOLD_SEEN: f32 = 0.9;

/// How long after it last saw or heard its subject a percept is still
/// strong, seconds: its strength (+0xAC) is 1 while sensed and fades by
/// dt / 15 (0x822DDF50), and once strong it stays so down to 0.01
/// (0x822D5370). Only a strong percept makes a mind hostile (0x822CED18),
/// and counts it for the music (0x822DD7C8).
pub const STRONG_TIME: f32 = 15.0 * (1.0 - 0.01);

impl SenseTable {
    /// Its record of `who`.
    pub fn get(&self, who: u32) -> Option<&SenseRecord> {
        self.records.iter().find(|r| r.0 == who).map(|r| &r.1)
    }

    /// Whether it has a record of `who`.
    pub fn knows(&self, who: u32) -> bool {
        self.get(who).is_some()
    }

    /// Whether its last look at `who` found it, or a sighting call has
    /// told it of `who` within [`TOLD_SEEN`].
    pub fn in_sight(&self, who: u32) -> bool {
        self.records.iter().any(|r| r.0 == who && r.2) || self.told(who)
    }

    /// Whether a sighting call has told it of `who` within [`TOLD_SEEN`].
    pub fn told(&self, who: u32) -> bool {
        self.told.iter().any(|t| t.0 == who)
    }

    /// Another mind's sighting call names `who`, as `rec` from here
    /// (0x822DE528, kind 0x18): its record of `who` is made if it has
    /// none (0x822DBD60), and `who` counts as in sight for [`TOLD_SEEN`].
    pub fn tell_seen(&mut self, who: u32, rec: SenseRecord) {
        if !self.knows(who) {
            self.merge(who, rec);
            self.lose(who);
        } else if let Some(r) = self.records.iter_mut().find(|r| r.0 == who) {
            r.1.since_update = 0.0;
        }
        if !self.knows(who) {
            return;
        }
        match self.told.iter_mut().find(|t| t.0 == who) {
            Some(t) => t.1 = TOLD_SEEN,
            None => self.told.push((who, TOLD_SEEN)),
        }
    }

    /// Merges a query's result into its record of `who`, new or not
    /// (0x822D6030): its age starts again. A full table takes no new one.
    pub fn merge(&mut self, who: u32, rec: SenseRecord) {
        let rec = SenseRecord {
            since_update: 0.0,
            ..rec
        };
        if let Some(r) = self.records.iter_mut().find(|r| r.0 == who) {
            r.1 = rec;
            r.2 = true;
        } else if self.records.len() < RECORDS {
            self.records.push((who, rec, true));
        }
    }

    /// Marks `who` not found by the last look: its record stays, ageing.
    pub fn lose(&mut self, who: u32) {
        for r in self.records.iter_mut().filter(|r| r.0 == who) {
            r.2 = false;
        }
    }

    /// Ages every record by `dt` and frees those past their lifetime
    /// (0x822DE240).
    pub fn tick(&mut self, dt: f32) {
        for r in &mut self.records {
            r.1.since_update += dt;
        }
        self.records.retain(|r| r.1.since_update <= r.1.lifetime);
        for t in &mut self.told {
            t.1 -= dt;
        }
        let records = &self.records;
        self.told
            .retain(|t| t.1 > 0.0 && records.iter().any(|r| r.0 == t.0));
    }

    /// Drops them all, as when the mind is reset (0x822F8A10).
    pub fn forget_all(&mut self) {
        self.records.clear();
        self.told.clear();
    }

    /// Whom it has records of.
    pub fn subjects(&self) -> impl Iterator<Item = u32> + '_ {
        self.records.iter().map(|r| r.0)
    }

    /// Whom its last looks found, and whom a sighting call has told it
    /// of ([`SenseTable::told`]).
    pub fn sighted(&self) -> impl Iterator<Item = u32> + '_ {
        self.records
            .iter()
            .filter(|r| r.2 || self.told(r.0))
            .map(|r| r.0)
    }
}

/// What keeps a mind from feeding the disguise meter (0x822DF988).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DisguiseGate {
    /// A civilian: its entity has the label `Civ` (0xDCC8B14D), the
    /// mind's +0x17DC bit 0, set at its start (0x822D7D50).
    pub civilian: bool,
    /// It has a seat's vehicle (+0xFF4) and that vehicle's driver's seat
    /// (+0xFF0): one at a wheel.
    pub task_object: bool,
    pub aboard: bool,
}

impl DisguiseGate {
    /// Whether the mind may feed the meter.
    pub fn passes(&self) -> bool {
        !self.civilian && !(self.task_object && self.aboard)
    }
}

/// Whether a mind's record `rec` of a player feeds her disguise meter
/// (0x822DF988): fresh, in sight, the gate open and within her range (the
/// player's +0x39C). There it is the record of the **vehicle** she drives
/// (kind 4, its driver +0x48 a player); the port keeps one record for her
/// and her vehicle, a person's.
pub fn feeds_disguise(rec: &SenseRecord, gate: &DisguiseGate, her_range: f32) -> bool {
    rec.person
        && rec.since_update < FRESH
        && rec.sight > 0.0
        && gate.passes()
        && rec.distance <= her_range
}

/// What a mind does once it offered itself to her watchers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeenOutcome {
    /// It watches her disguised ([`SEEN_THROUGH_DISGUISE`]).
    SeenThroughDisguise,
    /// It watches her, her disguise just worn off ([`SEEN_UNDISGUISED`]).
    SeenUndisguised,
}

/// The event after an offer `taken` by her watchers: with vehicle
/// disguises on and her disguised, [`SeenOutcome::SeenThroughDisguise`];
/// undisguised with her +0x3B0 (`her_3b0`, seconds since her disguise
/// ended) under [`UNDISGUISED_BELOW`], [`SeenOutcome::SeenUndisguised`].
pub fn outcome(
    taken: bool,
    disguises_on: bool,
    disguised: bool,
    her_3b0: f32,
) -> Option<SeenOutcome> {
    if !taken {
        return None;
    }
    if disguises_on && disguised {
        Some(SeenOutcome::SeenThroughDisguise)
    } else if (!disguises_on || !disguised) && her_3b0 < UNDISGUISED_BELOW {
        Some(SeenOutcome::SeenUndisguised)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block() -> SenseBlock {
        SenseBlock {
            origin: Vec3::ZERO,
            facing: Vec3::Z,
            hearing: 20.0,
            vision: 100.0,
            cone_cos: 0.5,
            scale: 1.0,
            threshold: 0.0,
        }
    }

    // 0x822DE528 kind 0x18 with 0x822DDF50: a sighting call makes its
    // target count as in sight for 0.9 s, its record made if need be.
    #[test]
    fn a_sighting_call_holds_its_target_in_sight_for_0_9_s() {
        let rec = sense(&block(), &her(Vec3::new(0.0, 0.0, 10.0)), false, true).unwrap();
        let mut t = SenseTable::default();
        t.tell_seen(7, rec);
        assert!(t.knows(7) && t.in_sight(7) && t.told(7));
        assert_eq!(t.sighted().collect::<Vec<_>>(), [7]);
        t.tick(0.5);
        assert!(t.in_sight(7));
        t.tick(0.5);
        assert!(!t.in_sight(7) && t.knows(7));
        t.forget_all();
        assert!(!t.told(7));
    }

    fn her(at: Vec3) -> Subject {
        Subject {
            position: at,
            visibility: 1.0,
            audibility: 1.0,
            person: true,
            object: false,
            forgotten: false,
        }
    }

    // Seen ahead as 1 - d/reach; behind only heard, or within 2 m; the
    // slot's subject half as far again.
    #[test]
    fn a_query_sees_ahead_hears_around_and_keeps_what_counts() {
        let b = block();
        let ahead = sense(&b, &her(Vec3::new(0.0, 0.0, 50.0)), false, true).unwrap();
        assert!((ahead.sight - 0.5).abs() < 1e-5);
        assert_eq!(ahead.hearing, 0.0);
        assert_eq!(ahead.distance, 50.0);
        let r = 75.0f32;
        assert!((ahead.likelihood - r * r / (r * r + 2500.0)).abs() < 1e-5);
        let behind = sense(&b, &her(Vec3::new(0.0, 3.0, -10.0)), false, true).unwrap();
        assert_eq!(behind.sight, 0.0);
        assert!((behind.hearing - (1.0 - behind.distance / 20.0)).abs() < 1e-5);
        assert!((behind.flat_distance - 10.0).abs() < 1e-5);
        let close = sense(&b, &her(Vec3::new(0.0, 0.0, -1.5)), false, true).unwrap();
        assert!(close.sight > 0.0, "within 2 m whatever way");
        assert!(sense(&b, &her(Vec3::new(0.0, 0.0, -50.0)), false, true).is_none());
        let far = her(Vec3::new(0.0, 0.0, 120.0));
        assert!(sense(&b, &far, false, true).is_none());
        assert!(sense(&b, &far, true, true).is_some(), "urgent reaches 150");
    }

    #[test]
    fn the_table_merges_ages_and_is_bounded() {
        let b = block();
        let rec = sense(&b, &her(Vec3::new(0.0, 0.0, 10.0)), false, true).unwrap();
        let mut t = SenseTable::default();
        t.merge(7, rec);
        t.tick(0.4);
        assert!(t.get(7).unwrap().since_update > 0.39);
        t.merge(7, rec);
        assert_eq!(t.get(7).unwrap().since_update, 0.0);
        for k in 0..200 {
            t.merge(100 + k, rec);
        }
        assert_eq!(t.subjects().count(), RECORDS);
        t.lose(7);
        assert!(t.knows(7) && !t.in_sight(7), "lost, still kept");
        t.tick(29.9);
        assert!(t.knows(7));
        t.tick(0.2);
        assert!(!t.knows(7), "freed 30 s on");
        let object = Subject {
            object: true,
            ..her(Vec3::new(0.0, 0.0, 10.0))
        };
        t.merge(9, sense(&b, &object, false, true).unwrap());
        t.tick(3.1);
        assert!(!t.knows(9), "an object's lasts 3 s");
        t.forget_all();
        assert_eq!(t.subjects().count(), 0);
    }

    #[test]
    fn only_a_fresh_sighting_within_her_range_by_a_soldier_feeds_the_meter() {
        let b = block();
        let rec = sense(&b, &her(Vec3::new(0.0, 0.0, 30.0)), false, true).unwrap();
        let soldier = DisguiseGate::default();
        assert!(feeds_disguise(&rec, &soldier, 40.0));
        assert!(!feeds_disguise(&rec, &soldier, 20.0), "out of her range");
        let civ = DisguiseGate {
            civilian: true,
            ..soldier
        };
        assert!(!feeds_disguise(&rec, &civ, 40.0));
        let aboard = DisguiseGate {
            task_object: true,
            aboard: true,
            ..soldier
        };
        assert!(!feeds_disguise(&rec, &aboard, 40.0));
        let going = DisguiseGate {
            task_object: true,
            ..soldier
        };
        assert!(feeds_disguise(&rec, &going, 40.0));
        let stale = SenseRecord {
            since_update: 0.6,
            ..rec
        };
        assert!(!feeds_disguise(&stale, &soldier, 40.0));
        let heard = sense(&b, &her(Vec3::new(0.0, 0.0, -10.0)), false, true).unwrap();
        assert!(!feeds_disguise(&heard, &soldier, 40.0), "heard, not seen");
        assert_eq!(
            outcome(true, true, true, 9.0),
            Some(SeenOutcome::SeenThroughDisguise)
        );
        assert_eq!(
            outcome(true, true, false, 1.0),
            Some(SeenOutcome::SeenUndisguised)
        );
        assert_eq!(outcome(true, false, true, 9.0), None);
        assert_eq!(outcome(false, true, true, 1.0), None);
    }
}
