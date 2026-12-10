//! Which line a person barks for a chatter event: the sets of their
//! chatter table ([`m2_assets::chatter`]) that match the event and its
//! objects, then one line of them.
//!
//! From the 360 code:
//! - `Chatter_PlayEntry` (0x82253F10) takes the speaker's chatter table
//!   (their `ChatterSet` component's asset, type 0xFA0B8DBC) and keeps the
//!   sets that match the bark (0x821AC370): the set's event is the bark's
//!   (0x821AC6F8), and each key it uses holds. Key 1 tests the bark's
//!   target, keys 2 and 3 two more objects the bark may name, key 4 how
//!   the speaker stands to the target (`Hostile`, `Friendly`), key 5 the
//!   speaker (a faction tag such as `VZ`). A key the test does not know
//!   (`Chatter_TargetMatches` 0x82254450 answers 0) rejects the set.
//! - `Chatter_TryPlay` (0x82253B70) starts at a random matching set and
//!   tries each in turn until one gives a line (`ChatterSet_PickLine`
//!   0x821AC400): a line may be chosen if its flag 0x10 is set, it is not
//!   waiting, its weight is not negative and its mission gates allow it;
//!   with lines of weight 0 among them, a roll under 5 in 1,000 picks one
//!   of those evenly, otherwise the pick is weighted.
//!
//! The words are found by their name hashes (`Merc`, `Soldier`, `Tank`,
//! ...: [`m2_assets::name_hash`] of each matches the keys the tables
//! hold). Ours knows the target words of [`TargetWord`] only, and no
//! second or third object (keys 2 and 3 reject); lines with any mission
//! gate are passed over (the port keeps no mission states for chatter).

use std::collections::HashMap;

use m2_assets::Layer;
use m2_assets::chatter::{ChatterSet, ChatterTable};

/// Each template's chatter table, by its lower-case name: the one word of
/// its `ChatterSet` component (0x949A1E44; from samples, the table's
/// asset hash: `VZ Soldier` names 0x974BA750). Templates that give 0 are
/// left out.
pub fn chatter_sets(db: &Layer<'_>) -> HashMap<String, u32> {
    let names = db.names();
    db.component("ChatterSet")
        .and_then(|c| c.records())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(id, r)| {
            let w = u32::from_le_bytes(r.get(..4)?.try_into().ok()?);
            (w != 0).then(|| names.get(&id).map(|n| (n.to_ascii_lowercase(), w)))?
        })
        .collect()
}

/// What a bark is about, as the keys test it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    /// The words true of the target (name hashes: [`TargetWord`]).
    pub target: Vec<u32>,
    /// How the speaker stands to the target: hostile, friendly, or
    /// neither known.
    pub hostile: Option<bool>,
    /// The speaker's faction tag (`VZ`, `Allied`, ...), as a name hash.
    pub speaker_tag: Option<u32>,
}

/// The target words ours can tell, by name hash (`Chatter_TargetMatches`
/// and the tag tests of table 0x8326ED30).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetWord {
    Merc,
    Hero,
    Jen,
    Chris,
    Mattias,
    Soldier,
    Tank,
    Apc,
    Helicopter,
    Car,
    Boat,
    Plane,
    Motorcycle,
}

impl TargetWord {
    /// Its name hash.
    pub fn hash(self) -> u32 {
        m2_assets::name_hash(match self {
            Self::Merc => "Merc",
            Self::Hero => "Hero",
            Self::Jen => "Jen",
            Self::Chris => "Chris",
            Self::Mattias => "Mattias",
            Self::Soldier => "Soldier",
            Self::Tank => "Tank",
            Self::Apc => "APC",
            Self::Helicopter => "Helicopter",
            Self::Car => "Car",
            Self::Boat => "Boat",
            Self::Plane => "Plane",
            Self::Motorcycle => "Motorcycle",
        })
    }
}

/// Whether `set` answers `event` with `facts` (0x821AC6F8).
pub fn matches(set: &ChatterSet, event: u32, facts: &Facts) -> bool {
    if set.event() != event {
        return false;
    }
    let hostile = m2_assets::name_hash("Hostile");
    let friendly = m2_assets::name_hash("Friendly");
    set.tests().all(|(place, key)| match place {
        1 => facts.target.contains(&key),
        4 if key == hostile => facts.hostile == Some(true),
        4 if key == friendly => facts.hostile == Some(false),
        5 => facts.speaker_tag == Some(key),
        _ => false,
    })
}

/// Chance of the zero-weight pool, when the set has one (5 in 1,000).
pub const ZERO_POOL: f32 = 0.005;

/// One line of `set` (`ChatterSet_PickLine` 0x821AC400), passing over
/// those `waiting` says are: `None` if none may be chosen. `roll` and
/// `pick` are 0..1.
pub fn pick_line(
    set: &ChatterSet,
    waiting: &dyn Fn(u32) -> bool,
    roll: f32,
    pick: f32,
) -> Option<u32> {
    let allowed: Vec<_> = set
        .lines
        .iter()
        .filter(|l| l.enabled() && !waiting(l.id) && l.weight >= 0.0 && l.missions == [0, 0, 0])
        .collect();
    let zero: Vec<_> = allowed.iter().filter(|l| l.weight == 0.0).collect();
    if !zero.is_empty() && roll < ZERO_POOL {
        let i = ((pick * zero.len() as f32) as usize).min(zero.len() - 1);
        return Some(zero[i].id);
    }
    let total: f32 = allowed.iter().map(|l| l.weight).sum();
    if total <= 0.0 {
        return None;
    }
    let mut at = pick * total;
    for l in allowed.iter().filter(|l| l.weight > 0.0) {
        if at < l.weight {
            return Some(l.id);
        }
        at -= l.weight;
    }
    allowed.iter().rev().find(|l| l.weight > 0.0).map(|l| l.id)
}

/// A line of `table` for `event` (0x82253F10, 0x82253B70): from a random
/// matching set on, the first that gives one. `roll` gives 0..1 each call.
pub fn choose(
    table: &ChatterTable,
    event: u32,
    facts: &Facts,
    waiting: &dyn Fn(u32) -> bool,
    roll: &mut dyn FnMut() -> f32,
) -> Option<u32> {
    let sets: Vec<_> = table
        .sets
        .iter()
        .filter(|s| matches(s, event, facts))
        .collect();
    if sets.is_empty() {
        return None;
    }
    let start = ((roll() * sets.len() as f32) as usize).min(sets.len() - 1);
    (0..sets.len()).find_map(|k| {
        let s = sets[(start + k) % sets.len()];
        let (a, b) = (roll(), roll());
        pick_line(s, waiting, a, b)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_assets::chatter::{ChatterLine, NO_KEY};

    fn line(id: u32, weight: f32) -> ChatterLine {
        ChatterLine {
            id,
            weight,
            missions: [0; 3],
            flags: 0x19,
            second: 100.0,
        }
    }

    fn set(keys: [u32; 6], lines: Vec<ChatterLine>) -> ChatterSet {
        ChatterSet { keys, lines }
    }

    const SPOT: u32 = 0x7962_caf5;

    // 0x821AC6F8: the event must match; a target word must be true of the
    // target; Hostile needs a hostile target; unknown places reject.
    #[test]
    fn a_set_matches_by_event_target_word_and_stance() {
        let tank = TargetWord::Tank.hash();
        let hostile = m2_assets::name_hash("Hostile");
        let s = set([SPOT, tank, NO_KEY, NO_KEY, hostile, NO_KEY], vec![]);
        let mut facts = Facts {
            target: vec![tank],
            hostile: Some(true),
            speaker_tag: None,
        };
        assert!(matches(&s, SPOT, &facts));
        assert!(!matches(&s, 0xbf0c_1f5d, &facts));
        facts.hostile = Some(false);
        assert!(!matches(&s, SPOT, &facts));
        let plain = set([SPOT, NO_KEY, NO_KEY, NO_KEY, NO_KEY, NO_KEY], vec![]);
        assert!(matches(&plain, SPOT, &Facts::default()));
        let second = set([SPOT, NO_KEY, tank, NO_KEY, NO_KEY, NO_KEY], vec![]);
        assert!(!matches(&second, SPOT, &facts));
        assert_eq!(TargetWord::Merc.hash(), 0xd681_012a);
    }

    // 0x821AC400: disabled, waiting and gated lines are passed over; the
    // pick is weighted; the zero pool needs its roll.
    #[test]
    fn a_line_is_picked_by_weight_from_the_allowed() {
        let mut gated = line(4, 5.0);
        gated.missions[1] = 9;
        let mut off = line(5, 5.0);
        off.flags = 0x9;
        let s = set(
            [SPOT, 0, 0, 0, 0, 0],
            vec![line(1, 1.0), line(2, 3.0), gated, off],
        );
        let none = |_: u32| false;
        assert_eq!(pick_line(&s, &none, 0.5, 0.1), Some(1));
        assert_eq!(pick_line(&s, &none, 0.5, 0.9), Some(2));
        assert_eq!(pick_line(&s, &|id| id == 2, 0.5, 0.9), Some(1));
        let z = set([SPOT, 0, 0, 0, 0, 0], vec![line(7, 0.0), line(8, 1.0)]);
        assert_eq!(pick_line(&z, &none, 0.001, 0.0), Some(7));
        assert_eq!(pick_line(&z, &none, 0.5, 0.0), Some(8));
        let table = ChatterTable {
            version: 3,
            sets: vec![s.clone(), z],
        };
        let mut r = [0.0f32, 0.5, 0.95].into_iter().cycle();
        let got = choose(&table, SPOT, &Facts::default(), &none, &mut || {
            r.next().unwrap()
        });
        assert_eq!(got, Some(2));
        assert_eq!(
            choose(&table, 1, &Facts::default(), &none, &mut || 0.0),
            None
        );
    }
}
