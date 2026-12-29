//! The disposer: what the 360 keeps of the loose objects about (those a
//! blast threw, and placed ones that came loose), and which it takes
//! away once there are too many.
//!
//! **From the 360 code** (`PgDebrisManager`, set up by 0x822085A8):
//!
//! - Five pools of objects, each holding at most 40, 64, 8, 40 and 20.
//!   They take at most 16 (the first pool) and 32 (the second) new ones
//!   between two updates (+0xDD8, counted by +0xDDC and reset by the
//!   update 0x822466E0).
//! - Every object a blast pushes goes into the first pool (0x82289F40,
//!   by 0x82246A08), when the disposer is on (bit 0x40 of its settings).
//!   The scripts' `Object.AddToDisposer` puts an object into one of three
//!   other pools (`PgSysDisposer`, 0x82C2A5E4) by the kind of thing it is
//!   (0x822572C0): not ported (docs/fidelity/gaps/vehicle-count-climbs.md).
//! - A placed object that is to come loose (its physics object made,
//!   0x8220A9A8) first asks for a place (0x822099B8, [`pool_for`]): one
//!   labelled 0x4AD655B0 goes to the fourth pool, a tree to the fifth,
//!   a light one to the first and a heavy one to the second. One no pool
//!   takes in is marked refused (state 2, 0x8220A928) and stays as it
//!   stands, for good. So at most [`MOST_HELD`] loose objects are about.
//! - Each entry has a weight (0x822470E0, [`priority`]). Half of it is
//!   how young the entry is: 1 when it comes in, down to 0 over 5 s at
//!   0.2 a second. The other half is how big the object looks from the
//!   nearest camera that sees it (0x82246C08, [`seen_size`]): its
//!   radius over its distance, from 0.005 (nothing) to 0.2 (all).
//! - The pool keeps its entries lightest first (0x82247230). A new one
//!   that comes into a full pool takes the place of the lightest, which
//!   is disposed of (0x822480A8: the object is removed). If the new one
//!   is lighter than the lightest, it is not taken in.
//! - Each update weighs every entry again and drops those whose object
//!   has gone (0x822466E0).
//!
//! **Not ported:** a disposed object still in view is handed to a queue
//! (0x822567D0) instead of being removed at once; here it is removed.
//! The pools' other per-update rules (+0xDD0 -> 0x822475A8, +0xDD1 ->
//! 0x82247EC0, +0xDD2, +0xDD3 -> 0x82247870, +0xDD4 -> 0x82247A28) are
//! unread. The camera's facing (an object behind the camera, more than
//! its radius plus a little off, counts as unseen) is not ported: the one
//! eye given sees all round.

/// How many objects a blast threw the first pool keeps (0x822085A8).
pub const BLAST_CAP: usize = 40;
/// How many it takes in between two updates (+0xDD8 = 0x10).
pub const BLAST_PER_UPDATE: usize = 16;

/// The five pools, as the set-up 0x822085A8 leaves them: how many each
/// keeps (+0xDCC: 40, 64, 8, 40, 20) and how many it takes in between
/// two updates (+0xDD8: 16 and 32 for the first two). The set-up leaves
/// the last three's +0xDD8 as it finds it; 0x82246A08 reads a negative
/// one as no limit, which is taken here for them (inferred: the pools'
/// constructor is not read).
pub const POOLS: [(usize, Option<usize>); 5] = [
    (BLAST_CAP, Some(BLAST_PER_UPDATE)),
    (64, Some(32)),
    (8, None),
    (40, None),
    (20, None),
];

/// The most loose objects the five pools hold together (40 + 64 + 8 +
/// 40 + 20).
pub const MOST_HELD: usize = 172;

/// The label (a template's `Label` record, or one an object is given)
/// that sends an object to the fourth pool (0x822099B8 asks the label
/// table 0x83653C4C for 0x4AD655B0). Its name is not known; in the PC
/// data only `Fuel Pickup (Small)` and `Fuel Pickup (Large)` carry it.
pub const FOURTH_POOL_LABEL: u32 = 0x4ad6_55b0;

/// Under this the object counts as light and goes to the first pool,
/// otherwise to the second (0x8220A9A8 against 4.0 at 0x820B7B6C; 10.0,
/// 0x820BAEEC, when the setting at 0x82DE698D is on, which is not
/// ported). What it is measured in: 0x8220A760 asks the object's
/// physics resource (0x8216D388) and takes a thousandth of the answer;
/// 1 when the object has none. Inferred: the answer is its mass in
/// kilograms, so this reads tonnes.
pub const LIGHT_BELOW_TONNES: f32 = 4.0;

/// Which pool ([`POOLS`]) an object that is to come loose goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pool {
    /// Light ones ([`LIGHT_BELOW_TONNES`]), and every object a blast
    /// throws (0x82289F40).
    Light = 0,
    /// Heavy ones.
    Heavy = 1,
    /// The third pool: not picked by 0x822099B8.
    Third = 2,
    /// Those labelled [`FOURTH_POOL_LABEL`].
    Labelled = 3,
    /// Trees (labelled `tree`, [`crate::world::TREE_LABEL`]).
    Trees = 4,
}

/// The pool a placed object that is to come loose goes to, as 0x822099B8
/// picks it: one labelled [`FOURTH_POOL_LABEL`] the fourth, a tree the
/// fifth, else by how heavy it is, `tonnes` ([`LIGHT_BELOW_TONNES`]).
/// From the 360 code. Not ported: an object whose record has bit 0x20
/// set is removed outright when the setting at 0x82DE698F is on.
pub fn pool_for(fourth_label: bool, tree: bool, tonnes: f32) -> Pool {
    if fourth_label {
        Pool::Labelled
    } else if tree {
        Pool::Trees
    } else if tonnes < LIGHT_BELOW_TONNES {
        Pool::Light
    } else {
        Pool::Heavy
    }
}

/// Seconds over which an entry's youth goes from 1 to 0 (0x820B8054 =
/// 0.2 a second).
const AGE_RATE: f32 = 0.2;
/// The radius over distance below which an object counts as unseen
/// (0x820F8C6C), and at which it counts as wholly seen (0x820B8054).
const SEEN_LEAST: f32 = 0.005;
const SEEN_MOST: f32 = 0.2;
/// The least a seen object's size counts (0x820B7A44).
const SEEN_FLOOR: f32 = 1.0e-4;

/// How big a sphere of `radius` looks from `distance` off (0x82246C08):
/// 0 when its radius over its distance is under 0.005, 1 from 0.2.
pub fn seen_size(radius: f32, distance: f32) -> f32 {
    let d2 = distance * distance;
    let r = if d2 < SEEN_FLOOR {
        f32::MAX
    } else {
        (radius * radius / d2).sqrt()
    };
    if r <= 0.0 {
        return 0.0;
    }
    ((r - SEEN_LEAST) / (SEEN_MOST - SEEN_LEAST)).clamp(SEEN_FLOOR, 1.0)
}

/// An entry's weight (0x822470E0): half how young it is (`age` seconds
/// since it came in; a negative age counts as old) and half how big it
/// looks ([`seen_size`]).
pub fn priority(age: f32, seen: f32) -> f32 {
    let age = if age < 0.0 { 5.0 } else { age };
    let old = (age * AGE_RATE).clamp(0.0, 1.0);
    ((1.0 - old) * 0.5 + seen * 0.5).clamp(0.0, 1.0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Entry {
    key: u32,
    weight: f32,
    added: f32,
}

/// What became of an object put in ([`Disposer::admit`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admit {
    /// Taken in.
    Taken,
    /// Taken in, and this one, the lightest, disposed of to make room.
    Disposing(u32),
    /// Not taken in: lighter than every entry of a full pool, or more
    /// than it takes between two updates. It stays, untracked.
    Refused,
}

/// One pool.
#[derive(Clone, Debug)]
pub struct Disposer {
    cap: usize,
    per_update: usize,
    taken: usize,
    /// Lightest first.
    entries: Vec<Entry>,
}

impl Default for Disposer {
    /// The pool what a blast throws goes into.
    fn default() -> Self {
        Self::new(BLAST_CAP, BLAST_PER_UPDATE)
    }
}

/// All five pools ([`POOLS`]). An object is held by one at most.
#[derive(Clone, Debug)]
pub struct Pools {
    pools: [Disposer; 5],
}

impl Default for Pools {
    fn default() -> Self {
        Self {
            pools: POOLS.map(|(cap, per)| Disposer::new(cap, per.unwrap_or(usize::MAX))),
        }
    }
}

impl Pools {
    /// Object `key` comes into `pool` ([`Disposer::admit`]); one any
    /// pool already holds stays where it is.
    pub fn admit(&mut self, pool: Pool, key: u32, now: f32, seen: f32) -> Admit {
        if self.holds(key) {
            return Admit::Taken;
        }
        self.pools[pool as usize].admit(key, now, seen)
    }

    /// How many all of them hold.
    pub fn len(&self) -> usize {
        self.pools.iter().map(Disposer::len).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// How many `pool` holds.
    pub fn len_of(&self, pool: Pool) -> usize {
        self.pools[pool as usize].len()
    }

    /// What they hold, pool by pool.
    pub fn keys(&self) -> impl Iterator<Item = u32> + '_ {
        self.pools.iter().flat_map(Disposer::keys)
    }

    pub fn holds(&self, key: u32) -> bool {
        self.pools.iter().any(|p| p.holds(key))
    }

    /// [`Disposer::update`] for each.
    pub fn update(&mut self, now: f32, seen: impl Fn(u32) -> Option<f32>) {
        for p in &mut self.pools {
            p.update(now, &seen);
        }
    }
}

impl Disposer {
    pub fn new(cap: usize, per_update: usize) -> Self {
        Self {
            cap,
            per_update,
            taken: 0,
            entries: Vec::new(),
        }
    }

    /// How many it holds.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// What it holds, lightest first.
    pub fn keys(&self) -> impl Iterator<Item = u32> + '_ {
        self.entries.iter().map(|e| e.key)
    }

    /// Whether it holds `key`.
    pub fn holds(&self, key: u32) -> bool {
        self.entries.iter().any(|e| e.key == key)
    }

    /// Object `key` comes in at `now` (seconds), looking `seen` big
    /// ([`seen_size`]).
    pub fn admit(&mut self, key: u32, now: f32, seen: f32) -> Admit {
        if self.holds(key) {
            return Admit::Taken;
        }
        if self.taken >= self.per_update {
            return Admit::Refused;
        }
        self.taken += 1;
        let new = Entry {
            key,
            weight: priority(0.0, seen),
            added: now,
        };
        let mut out = Admit::Taken;
        if self.entries.len() >= self.cap {
            if new.weight < self.entries[0].weight {
                return Admit::Refused;
            }
            out = Admit::Disposing(self.entries.remove(0).key);
        }
        let at = self.entries.partition_point(|e| e.weight <= new.weight);
        self.entries.insert(at, new);
        out
    }

    /// Weighs every entry again at `now`: `seen` says how big each looks
    /// ([`seen_size`]), `None` for one whose object has gone, which is
    /// dropped. Then it takes new ones again.
    pub fn update(&mut self, now: f32, seen: impl Fn(u32) -> Option<f32>) {
        self.entries.retain_mut(|e| match seen(e.key) {
            Some(s) => {
                e.weight = priority(now - e.added, s);
                true
            }
            None => false,
        });
        self.entries.sort_by(|a, b| a.weight.total_cmp(&b.weight));
        self.taken = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pool_goes_by_label_then_tree_then_weight() {
        assert_eq!(pool_for(true, true, 9.0), Pool::Labelled);
        assert_eq!(pool_for(false, true, 0.1), Pool::Trees);
        assert_eq!(pool_for(false, false, 3.99), Pool::Light);
        assert_eq!(pool_for(false, false, 4.0), Pool::Heavy);
        // No physics resource: 0x8220A760 answers 1.
        assert_eq!(pool_for(false, false, 1.0), Pool::Light);
    }

    #[test]
    fn the_five_pools_hold_172_at_most_each_to_its_cap() {
        assert_eq!(POOLS.iter().map(|p| p.0).sum::<usize>(), MOST_HELD);
        let mut p = Pools::default();
        let pools = [
            Pool::Light,
            Pool::Heavy,
            Pool::Third,
            Pool::Labelled,
            Pool::Trees,
        ];
        let mut key = 0;
        // Many updates' worth, every newcomer as heavy as the last.
        for round in 0..20 {
            for &pool in &pools {
                for _ in 0..40 {
                    key += 1;
                    p.admit(pool, key, round as f32, 1.0);
                }
            }
            p.update(round as f32 + 0.5, |_| Some(1.0));
            assert!(p.len() <= MOST_HELD, "{}", p.len());
        }
        for (&pool, &(cap, _)) in pools.iter().zip(&POOLS) {
            assert_eq!(p.len_of(pool), cap, "{pool:?}");
        }
        assert_eq!(p.len(), MOST_HELD);
    }

    #[test]
    fn a_pool_refuses_past_its_take_and_one_held_is_not_taken_twice() {
        let mut p = Pools::default();
        for k in 0..16 {
            assert_eq!(p.admit(Pool::Light, k, 0.0, 0.0), Admit::Taken);
        }
        // The first pool takes 16 between updates; the second 32.
        assert_eq!(p.admit(Pool::Light, 99, 0.0, 0.0), Admit::Refused);
        assert_eq!(p.admit(Pool::Heavy, 99, 0.0, 0.0), Admit::Taken);
        // Held by the second: the first does not take it as well.
        assert_eq!(p.admit(Pool::Light, 99, 0.0, 0.0), Admit::Taken);
        assert_eq!(p.len(), 17);
        // The trees' pool has no limit on how many it takes between updates.
        for k in 100..120 {
            assert_eq!(p.admit(Pool::Trees, k, 0.0, 0.0), Admit::Taken);
        }
        // Full of fresh ones, it refuses one that weighs less.
        p.update(0.0, |_| Some(1.0));
        assert_eq!(p.admit(Pool::Trees, 200, 0.0, 0.0), Admit::Refused);
    }

    #[test]
    fn how_big_it_looks_runs_from_a_two_hundredth_to_a_fifth() {
        // A 1 m object 300 m off is unseen (as good as).
        assert_eq!(seen_size(1.0, 300.0), SEEN_FLOOR);
        // 5 m off: 0.2, all of it.
        assert_eq!(seen_size(1.0, 5.0), 1.0);
        // 10 m off: 0.1, about half.
        assert!((seen_size(1.0, 10.0) - 0.4872).abs() < 1e-3);
        // On top of the eye.
        assert_eq!(seen_size(1.0, 0.0), 1.0);
    }

    #[test]
    fn its_weight_is_half_youth_and_half_size() {
        assert_eq!(priority(0.0, 1.0), 1.0);
        assert_eq!(priority(0.0, 0.0), 0.5);
        assert_eq!(priority(2.5, 0.0), 0.25);
        assert_eq!(priority(5.0, 0.0), 0.0);
        assert_eq!(priority(9.0, 0.5), 0.25);
        // A negative age counts as old.
        assert_eq!(priority(-1.0, 0.0), 0.0);
    }

    #[test]
    fn a_full_pool_disposes_of_the_lightest_for_a_heavier_one() {
        let mut d = Disposer::new(2, 16);
        assert_eq!(d.admit(1, 0.0, 0.0), Admit::Taken);
        assert_eq!(d.admit(2, 0.0, 0.5), Admit::Taken);
        // Six seconds on, both old: 1 weighs 0, 2 a quarter.
        d.update(6.0, |k| Some(if k == 2 { 0.5 } else { 0.0 }));
        assert_eq!(d.admit(3, 6.0, 0.0), Admit::Disposing(1));
        assert!(d.holds(2) && d.holds(3) && !d.holds(1));
        // A new one far off still outweighs one old and far off.
        d.update(20.0, |_| Some(0.0));
        assert_eq!(d.admit(4, 20.0, 0.0), Admit::Disposing(2));
    }

    #[test]
    fn a_full_pool_refuses_one_lighter_than_all_it_holds() {
        let mut d = Disposer::new(1, 16);
        assert_eq!(d.admit(1, 0.0, 1.0), Admit::Taken);
        // 1 weighs 1; a new one unseen weighs half.
        assert_eq!(d.admit(2, 0.0, 0.0), Admit::Refused);
        assert!(d.holds(1));
    }

    #[test]
    fn it_takes_only_so_many_between_updates_and_drops_the_gone() {
        let mut d = Disposer::new(40, 16);
        for k in 0..20 {
            let a = d.admit(k, 0.0, 0.0);
            assert_eq!(a == Admit::Taken, k < 16, "{k}");
        }
        d.update(0.1, |k| (k % 2 == 0).then_some(0.0));
        assert_eq!(d.len(), 8);
        assert_eq!(d.admit(30, 0.1, 0.0), Admit::Taken);
    }
}
