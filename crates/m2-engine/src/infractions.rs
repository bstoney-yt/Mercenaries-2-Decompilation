//! What an AI agent holds against the player: its infraction tally.
//!
//! From the 360 code (`docs/fidelity/reporters.md`):
//!
//! - Each agent keeps, at +0x1624, seven (amount, count) pairs for the
//!   player's side, in [`Kind`] order (`AiInfractions_Add` 0x822D1DB8 adds
//!   the amount and 1 to the count, the count stopping at `i32::MAX`).
//! - Its total is the sum of the amounts of the kinds whose count is
//!   above 0 (`AiInfractions_Total` 0x822D1EA8), which the reporter
//!   picker compares with `LossThreshold` and scores by.
//! - `Report.GetInfractions` (0x823406B8) answers each kind as
//!   `{ count, amount }`, read straight from the tally: the faction's
//!   `Ai.SetInfractionMultiplier` (table 0x8363A2D8) is not applied to it
//!   (that table scales only the agent's feeling penalty, 0x822DD4D8).
//! - What the agent perceives (`PerceptHandler_Sounds` 0x822DF388) feeds
//!   `AiPercept_RecordInfraction` 0x822DEFC0 with an event and an amount
//!   ([`Deed`]):
//!   - a physics contact (stimulus kind 35) is event 0, the contact's
//!     size x 0.01, at most 1 ([`crash_amount`]); a contact of type 3
//!     with a person counts as size 100 (`Stimulus_FromCollision`
//!     0x822F2AE0), so 1;
//!   - an object's death (kind 43, from the death queue 0x831B21C0) is
//!     event 1, amount 1, the killer as the attacker;
//!   - a rider event (kind 59, `Stimulus_FromRiderEvent` 0x822F2EC8) is
//!     event 2, or 3 with its flag 0x8000000, amount 1, the rider as the
//!     attacker and the vehicle as the victim;
//!   - nothing sends event 4 (`Trespassing`); `Ai.AddInfraction` adds a
//!     `SpecialEvent` (0x822F6FB8).
//!
//!   0x822DEFC0 is its only caller, so rounds that hurt without killing
//!   make no deed (their impacts, kind 11, are handled without it).
//! - The amount is at least [`AMOUNT_FLOOR`], times the victim's
//!   `FactionValue` (store 0x83653DC4) when it has one. One without (no
//!   person has one; the 164 in the data are buildings and vehicles, each
//!   worth 1) whose percept is a vehicle-like kind (bits 0x1E of 4 or 0xC) and
//!   carries no rider counts only its destruction, at x
//!   [`UNVALUED_DESTROY`] (0x822F0DE0). It is recorded when the victim is
//!   of the agent's faction and the attacker of another, and the amount
//!   is over [`RECORD_OVER`].
//!
//! Inferred or invented here: the tally is kept for the player alone
//! (the 360's subject list holds one entry, the player's side).

use std::collections::HashMap;

use m2_assets::Layer;

/// Every template's `FactionValue` (its one float), by its name in lower
/// case: the victim value the 360 reads from store 0x83653DC4.
pub fn faction_values(db: &Layer<'_>) -> HashMap<String, f32> {
    let table = crate::tuning::Table::new(db, "FactionValue");
    let Some(field) = table.fields().first().copied() else {
        return HashMap::new();
    };
    let names = db.names();
    table
        .templates()
        .filter_map(|id| {
            let v = table.float(table.of_template(id).first()?, field)?;
            Some((names.get(&id)?.to_ascii_lowercase(), v))
        })
        .collect()
}

/// The kinds of deed, in the tally's order (the strings 0x823406B8
/// pushes them by, +0x1624 onward).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    DamagePerson,
    DamageObject,
    DestroyPerson,
    DestroyObject,
    Hijack,
    Trespassing,
    SpecialEvent,
}

impl Kind {
    /// All seven, in the tally's order.
    pub const ALL: [Kind; 7] = [
        Kind::DamagePerson,
        Kind::DamageObject,
        Kind::DestroyPerson,
        Kind::DestroyObject,
        Kind::Hijack,
        Kind::Trespassing,
        Kind::SpecialEvent,
    ];

    /// The key `Report.GetInfractions` gives it.
    pub fn name(self) -> &'static str {
        match self {
            Kind::DamagePerson => "DamagePerson",
            Kind::DamageObject => "DamageObject",
            Kind::DestroyPerson => "DestroyPerson",
            Kind::DestroyObject => "DestroyObject",
            Kind::Hijack => "Hijack",
            Kind::Trespassing => "Trespassing",
            Kind::SpecialEvent => "SpecialEvent",
        }
    }

    /// The kind of event `event` against a person or an object (the jump
    /// table 0x822DEF58).
    pub fn of(event: u32, person: bool) -> Kind {
        match (event, person) {
            (0, true) => Kind::DamagePerson,
            (0, false) => Kind::DamageObject,
            (1, true) => Kind::DestroyPerson,
            (1, false) => Kind::DestroyObject,
            (2 | 3, _) => Kind::Hijack,
            (4, _) => Kind::Trespassing,
            _ => Kind::SpecialEvent,
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// The least amount a deed counts for (0x820BB468).
pub const AMOUNT_FLOOR: f32 = 0.1;
/// A deed is recorded only over this amount (0x820B7AE0).
pub const RECORD_OVER: f32 = 0.01;
/// A rider-less vehicle without a `FactionValue`: only its destruction
/// counts, at this share (0x820B8054).
pub const UNVALUED_DESTROY: f32 = 0.2;
/// A contact's size to amount (0x820B7AE0) and the size a person's
/// type-3 contact takes (0x820D9F18).
pub const CRASH_SCALE: f32 = 0.01;
pub const PERSON_CONTACT_SIZE: f32 = 100.0;

/// The deed events (0x822DEFC0's event argument).
pub const DAMAGE: u32 = 0;
pub const DESTROY: u32 = 1;
pub const HIJACK: u32 = 2;

/// The amount a contact of size `size` gives (0x822DF388).
pub fn crash_amount(size: f32) -> f32 {
    (size * CRASH_SCALE).min(1.0)
}

/// What the victim is, for the amount.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Victim {
    /// A person (no person has a `FactionValue`).
    Person,
    /// An object with a `FactionValue`.
    Valued(f32),
    /// A vehicle-like object without one: whether someone rides it.
    Unvalued { ridden: bool },
}

/// A deed one agent perceived.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Deed {
    pub event: u32,
    pub amount: f32,
    pub victim: Victim,
}

impl Deed {
    /// Its kind and the amount it is recorded with, or `None` if it isn't
    /// (0x822DEFC0, the faction checks aside).
    pub fn recorded(self) -> Option<(Kind, f32)> {
        let mut amount = self.amount.max(AMOUNT_FLOOR);
        match self.victim {
            Victim::Valued(v) => amount *= v,
            Victim::Unvalued { ridden: false } => {
                if self.event != DESTROY {
                    return None;
                }
                amount *= UNVALUED_DESTROY;
            }
            Victim::Person | Victim::Unvalued { ridden: true } => {}
        }
        if amount <= RECORD_OVER {
            return None;
        }
        Some((
            Kind::of(self.event, matches!(self.victim, Victim::Person)),
            amount,
        ))
    }
}

/// One agent's tally against the player.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tally {
    kinds: [(f32, i32); 7],
}

impl Tally {
    /// Adds `amount` of `kind` (0x822D1DB8).
    pub fn add(&mut self, kind: Kind, amount: f32) {
        let k = &mut self.kinds[kind.index()];
        k.0 += amount;
        k.1 = k.1.saturating_add(1);
    }

    /// Records a perceived deed; the kind and amount if it counted.
    pub fn record(&mut self, deed: Deed) -> Option<(Kind, f32)> {
        let (kind, amount) = deed.recorded()?;
        self.add(kind, amount);
        Some((kind, amount))
    }

    /// The summed amounts of the kinds counted at least once (0x822D1EA8).
    pub fn total(&self) -> f32 {
        self.kinds.iter().filter(|k| k.1 > 0).map(|k| k.0).sum()
    }

    /// The number of deeds of every kind.
    pub fn deeds(&self) -> i64 {
        self.kinds.iter().map(|k| i64::from(k.1)).sum()
    }

    /// `kind`'s count and amount, as `GetInfractions` answers it.
    pub fn get(&self, kind: Kind) -> (i32, f32) {
        let k = self.kinds[kind.index()];
        (k.1, k.0)
    }

    /// Cleared (`Report.Completed`, 0x822F6E18).
    pub fn clear(&mut self) {
        *self = Tally::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kind_comes_from_the_event_and_the_victim() {
        assert_eq!(Kind::of(0, true), Kind::DamagePerson);
        assert_eq!(Kind::of(0, false), Kind::DamageObject);
        assert_eq!(Kind::of(1, true), Kind::DestroyPerson);
        assert_eq!(Kind::of(1, false), Kind::DestroyObject);
        assert_eq!(Kind::of(3, true), Kind::Hijack);
        assert_eq!(Kind::of(4, false), Kind::Trespassing);
        assert_eq!(Kind::of(9, true), Kind::SpecialEvent);
        assert_eq!(Kind::ALL.map(Kind::index), [0, 1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn a_contact_counts_by_its_size_and_a_person_hit_counts_whole() {
        assert!((crash_amount(30.0) - 0.3).abs() < 1e-6);
        assert_eq!(crash_amount(PERSON_CONTACT_SIZE), 1.0);
        assert_eq!(crash_amount(500.0), 1.0);
    }

    #[test]
    fn amounts_have_a_floor_and_take_the_victims_value() {
        let small = Deed {
            event: DAMAGE,
            amount: 0.02,
            victim: Victim::Person,
        };
        assert_eq!(small.recorded(), Some((Kind::DamagePerson, AMOUNT_FLOOR)));
        let valued = Deed {
            event: DESTROY,
            amount: 1.0,
            victim: Victim::Valued(3.0),
        };
        assert_eq!(valued.recorded(), Some((Kind::DestroyObject, 3.0)));
        let worthless = Deed {
            victim: Victim::Valued(0.005),
            ..valued
        };
        assert_eq!(worthless.recorded(), None);
    }

    #[test]
    fn an_empty_unvalued_vehicle_only_counts_its_destruction_at_a_fifth() {
        let empty = Victim::Unvalued { ridden: false };
        let hit = Deed {
            event: DAMAGE,
            amount: 1.0,
            victim: empty,
        };
        assert_eq!(hit.recorded(), None);
        let wreck = Deed {
            event: DESTROY,
            ..hit
        };
        let (kind, amount) = wreck.recorded().unwrap();
        assert_eq!(kind, Kind::DestroyObject);
        assert!((amount - 0.2).abs() < 1e-6);
        let ridden = Deed {
            victim: Victim::Unvalued { ridden: true },
            ..hit
        };
        assert_eq!(ridden.recorded(), Some((Kind::DamageObject, 1.0)));
    }

    #[test]
    fn the_total_sums_the_kinds_counted_and_clearing_empties_it() {
        let mut t = Tally::default();
        t.add(Kind::DamagePerson, 1.0);
        t.add(Kind::DamagePerson, 0.5);
        t.add(Kind::DestroyPerson, 1.0);
        assert_eq!(t.get(Kind::DamagePerson), (2, 1.5));
        assert_eq!(t.total(), 2.5);
        assert_eq!(t.deeds(), 3);
        t.clear();
        assert_eq!(t.total(), 0.0);
        assert_eq!(t.get(Kind::DestroyPerson), (0, 0.0));
    }
}
