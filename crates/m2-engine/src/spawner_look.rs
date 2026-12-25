//! A live spawner's looks: when a `PopulationSimpleSpawner` sends the
//! next one from its list.
//!
//! From the 360 code (`SpawnerB_Update` 0x82240FC8, the free-standing
//! spawners' frame loop; the other three kinds run the same steps):
//!
//! - **The wait** (`Spawner_TickDue` 0x82240078): a spawner is looked at
//!   only when its wait has run out, the time gathered since its last look
//!   being that look's step; the wait then starts again at
//!   0.1 + random x 3.0 s (0x820BB468, 0x820C7A20). A new spawner's wait
//!   is 0: it is looked at on its first frame.
//! - A spawner in state 0 (off) is freed; one whose place is gone too.
//! - **The occupant** (`Spawner_OccupantGone` 0x82243320): with the one
//!   it sent still out, nothing more happens. `SpawnerType` 1 never waits
//!   for it; types 2 and 5 wait for ever (they spawn once). The one sent
//!   counts as gone when deleted, at no health, or (with a leash over
//!   1e-4, field 56) as far as the leash from the spawner, which lets it
//!   go ([`Look::Release`]; not one that joined traffic).
//! - State 5 (used up) frees it.
//! - **The radius test** (`Spawner_InRadius` 0x82243200): type 0 always;
//!   1 to 4 within `ActiveRadius`; 5 and 6 at or beyond it.
//! - **The damage gate** (`Spawner_DamageGate` 0x822404D0), the owner's
//!   health fraction `fraction` (1 for a free-standing spawner): state 2
//!   holds while it is over 0, state 4 while it is 1, state 3 while the
//!   owner's health component is at its most (none: no hold).
//! - **The start delay** (field 97 + random x field 98, s): counts down a
//!   look's step at a time; the look that ends it starts the start
//!   template (if any) and goes no further.
//! - **The cycle** (`Spawner_CycleCountdown` 0x82240780): a new
//!   spawner's is 0; while over 0 it counts down, and a look that leaves
//!   it over 0 goes no further. Past it, it restarts at
//!   `SecondsPerCycle`.
//! - **The skip roll** (`Spawner_SkipRoll` 0x82241F98): skip when the
//!   spawns in a row have reached their limit (field 94, over 0); else,
//!   while the skips in a row are under their limit (field 93; 0 none),
//!   skip when `SkipPercentChance` is over 0 and *under* a random
//!   number. So the field is the chance to spawn, not to skip: 0.42 on
//!   229 records spawns 42 % of cycles (the code's comparison, read off
//!   the disassembly; the name is the data's). A skip counts a skip in a
//!   row (with a limit) and clears the spawns in a row; a spawn the other
//!   way round.
//! - **After a spawn** (`Spawner_DeactivateRoll` 0x82241F10): state 5
//!   (used up) with `ChanceToDeactivate` over 0 and a random number
//!   under it, and always for `SpawnerType` 2 and 5.
//!
//! - **Hardpoint and seat spawners** (`SpawnerA_Update` 0x82240918,
//!   `SpawnerD_Update` 0x822418A8, neither free-standing nor a path
//!   group): they send from their owner's hardpoint named by field 36
//!   ([`place`]; the start fails where the owner has none), and are freed
//!   once their owner's health fraction is 0 or less. Free-standing ones
//!   pass a fraction of 1.
//!
//! **Inferred**: the radius test's four distance measures (0x82266D38,
//! 0x822669F8, 0x822668A0, 0x822666F8) are all taken as the distance
//! from the player.

use m2_math::glam::{Quat, Vec3};

use crate::population::Looks;

/// A spawner's settings for its looks: its record's [`Looks`] and the
/// rest of its record they need.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rules {
    pub looks: Looks,
    /// `SpawnerType`.
    pub kind: u32,
    /// `SecondsPerCycle`.
    pub cycle: f32,
    /// `ActiveRadius`, m.
    pub radius: f32,
    /// Field 56, m: the one sent is let go this far from the spawner.
    pub leash: Option<f32>,
    /// Its `UnitList` (a `PopulationList` template id): the key of pick
    /// mode 4's deck.
    pub list: u32,
    /// A hardpoint or seat spawner (neither free-standing nor a path
    /// group): it spawns at its owner's hardpoint ([`place`]) and lives
    /// by its owner's health ([`Owner::of`]).
    pub attached: bool,
}

/// Where a rise-in spawner's one starts, on its hardpoint (0x820F984C,
/// 0x820F9848, 0x820DABDC, set as the live spawner's place by
/// `Spawner_InitFromRecord`).
pub const RISE_IN_OFFSET: [f32; 3] = [0.35, -0.65, 0.25];

/// Where a hardpoint or seat spawner sends its one from
/// (`Spawner_SpawnPlace` 0x82243740): its owner's hardpoint (`at`,
/// world place and turn), moved by the spawner's own place turned by the
/// hardpoint (0x82856130): [`RISE_IN_OFFSET`] for a rise-in spawner,
/// none for the rest.
pub fn place(at: (Vec3, Quat), rise_in: bool) -> (Vec3, Quat) {
    let (p, q) = at;
    if rise_in {
        (p + q * Vec3::from(RISE_IN_OFFSET), q)
    } else {
        (p, q)
    }
}

/// Where a rise-in spawner's one starts in its seat, before it slides
/// into place (`SpawnerA_Update` 0x82240918: the occupant's link offset is
/// this times 1 − the spawner's progress, +0x84).
pub const RISE_IN_SLIDE: [f32; 3] = [0.0, -0.2, -0.75];

/// How fast the rise-in slide goes, of the whole a second (0x820BB644):
/// 0.8 s.
pub const RISE_IN_RATE: f32 = 1.25;

/// A spawner's one held in its seat ([`seated`]): a seat spawner's in its
/// owner's seat, a rise-in spawner's in the helper's (`Ride_SpawnFindSeat`
/// 0x822439C0), sliding up into it first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seat {
    /// The seat's place and turn.
    pub at: Vec3,
    pub turn: Quat,
    /// The slide's progress, 0 to 1 (1 for none: a seat spawner's).
    pub progress: f32,
}

impl Seat {
    /// Steps the slide `dt` seconds on; where the one is now.
    pub fn step(&mut self, dt: f32) -> Vec3 {
        if self.progress < 1.0 {
            self.progress = (self.progress + dt * RISE_IN_RATE).min(1.0);
        }
        self.place()
    }

    /// Where the one is: the seat, less what is left of the slide.
    pub fn place(&self) -> Vec3 {
        self.at + self.turn * (Vec3::from(RISE_IN_SLIDE) * (1.0 - self.progress))
    }
}

/// The seat a spawner of `list` (0 free-standing, 1 rise-in, 2 seat,
/// 3 path group) and `SpawnerType` `kind` puts its one in at `at`, the
/// place [`place`] gives:
/// - a seat spawner, its owner's seat (`Spawner_OnSpawn` 0x82240E80 seats
///   the one in the seat `SpawnerD_Start` found, +0x4C);
/// - a rise-in spawner of `SpawnerType` 0, the seat of the helper it makes
///   (template 0x2A8EFC41), sliding up into it over 0.8 s;
/// - any other, none: they stand where they are made.
pub fn seated(list: usize, kind: u32, at: (Vec3, Quat)) -> Option<Seat> {
    let (at, turn) = at;
    match (list, kind) {
        (2, _) => Some(Seat {
            at,
            turn,
            progress: 1.0,
        }),
        (1, 0) => Some(Seat {
            at,
            turn,
            progress: 0.0,
        }),
        _ => None,
    }
}

/// The least spawn wait and its random spread (0x820BB468, 0x820C7A20).
pub const LOOK_WAIT: (f32, f32) = (0.1, 3.0);

/// A leash this short or less is none (0x820B7A44).
pub const NO_LEASH: f32 = 1e-4;

/// The radius test (`Spawner_InRadius` 0x82243200): whether a spawner of
/// radius type `kind` and `ActiveRadius` `radius` may send with the player
/// `player` metres from it: 0 always, 5 and 6 at or beyond the radius, the
/// rest within it.
pub fn in_radius(kind: u8, radius: f32, player: f32) -> bool {
    match kind {
        0 => true,
        5 | 6 => radius * radius <= player * player,
        _ => player * player <= radius * radius,
    }
}

/// The one a spawner sent, as it stands at a look.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Occupant {
    /// None out (never sent, deleted, or let go).
    None,
    /// Out: whether alive, and how far from the spawner (m).
    Out { alive: bool, distance: f32 },
}

/// The owner's health as the damage gate reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Owner {
    /// The health fraction the spawner's kind gives (1 for a
    /// free-standing one).
    pub fraction: f32,
    /// Whether the owner's health is under its most; `None` where it has
    /// no health.
    pub hurt: Option<bool>,
    /// For a `SpawnerType` 3 spawner, whether one of its owner's squads
    /// has room ([`pick_squad`]); true for the rest.
    pub squad: bool,
}

/// The squad a `SpawnerType` 3 spawner feeds (`SquadSource_PickSquad`
/// 0x822405A8): of its owner's squads, (id, size, members), the one with
/// the fewest members under its size, the first of those tied; `None`
/// with none under (`Spawner_SquadReady` 0x82240718 then holds it).
pub fn pick_squad(squads: impl IntoIterator<Item = (u32, u32, u32)>) -> Option<u32> {
    let mut best: Option<(u32, u32)> = None;
    for (id, size, members) in squads {
        if members < size && best.is_none_or(|(_, m)| members < m) {
            best = Some((id, members));
        }
    }
    best.map(|(id, _)| id)
}

impl Owner {
    /// A hardpoint or seat spawner's owner (`Spawner_OwnerHealthFraction`
    /// 0x82243868) with health `most` and `left`: the fraction left, 0 to
    /// 1 (0 with a most under 1e-4); hurt while under its most (the damage
    /// gate's state 3 holds while the most is at or under what is left).
    /// `None` (the port doesn't know its health): taken as whole, and
    /// with no health (inferred; the 360's is 0 there, which frees it).
    pub fn of(health: Option<(f32, f32)>) -> Self {
        match health {
            Some((most, left)) => Self {
                fraction: if most >= NO_LEASH {
                    (left / most).clamp(0.0, 1.0)
                } else {
                    0.0
                },
                hurt: Some(most > left),
                squad: true,
            },
            None => Self::default(),
        }
    }
}

impl Default for Owner {
    fn default() -> Self {
        Self {
            fraction: 1.0,
            hurt: None,
            squad: true,
        }
    }
}

/// What a look comes to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Look {
    /// Not looked at this frame, or nothing to do.
    Wait,
    /// The one sent is past the leash: it is no longer the spawner's.
    Release,
    /// The start delay ended: the start template (if any) comes now.
    Started,
    /// It sends one now.
    Spawn,
    /// It is done for good (off or used up): free it.
    Freed,
}

/// A live spawner's state (the 360's live record, 0x94 bytes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Live {
    /// +0x64: seconds to its next look.
    pub wait: f32,
    /// +0x68: time gathered since its last look.
    pub gathered: f32,
    /// +0x60: start delay left.
    pub delay: f32,
    /// +0x5C: cycle left.
    pub cycle: f32,
    /// +0x91, +0x92: skips and spawns in a row.
    pub skips: u8,
    pub spawns: u8,
    /// +0x89: 0 off, 1 on, 2-4 gated, 5 used up.
    pub state: u8,
    /// A `SpawnerType` 3 spawner's one was handed to its squad at the
    /// last look (`Spawner_OccupantGone` 0x82243320): for the caller to
    /// give them the squad's goal and anchor, and clear.
    pub to_squad: bool,
}

impl Live {
    /// A spawner taking its record (`Spawner_InitFromRecord`
    /// 0x82242048): its start delay from `roll` (0 to 1), its wait and
    /// cycle 0.
    pub fn new(rules: &Rules, roll: f32) -> Self {
        let (base, spread) = rules.looks.delay;
        Self {
            wait: 0.0,
            gathered: 0.0,
            delay: roll * spread + base,
            cycle: 0.0,
            skips: 0,
            spawns: 0,
            state: rules.looks.state,
            to_squad: false,
        }
    }

    /// One frame of `dt` s: whether it is looked at, and what that look
    /// comes to. `occupant` is the one it sent, `player` the player's
    /// distance from it (m), `owner` its owner's health; `rand` gives
    /// random numbers from 0 to 1.
    pub fn look(
        &mut self,
        rules: &Rules,
        dt: f32,
        (occupant, player, owner): (Occupant, f32, Owner),
        rand: &mut impl FnMut() -> f32,
    ) -> Look {
        // Off; or a hardpoint or seat spawner whose owner is destroyed
        // (`SpawnerA_Update` 0x82240918, `SpawnerD_Update` 0x822418A8).
        if self.state == 0 || (rules.attached && owner.fraction <= 0.0) {
            return Look::Freed;
        }
        // The wait.
        let step = if self.wait <= 0.0 {
            let step = self.gathered + dt;
            self.gathered = 0.0;
            self.wait = LOOK_WAIT.0 + rand() * LOOK_WAIT.1;
            step
        } else {
            self.wait -= dt;
            self.gathered += dt;
            return Look::Wait;
        };
        // The occupant.
        match (rules.kind, occupant) {
            (1, _) | (_, Occupant::None) => {}
            (2 | 5, Occupant::Out { .. }) => return Look::Wait,
            (_, Occupant::Out { alive: false, .. }) => {}
            (kind, Occupant::Out { distance, .. }) => {
                let leash = rules.leash.filter(|&l| l > NO_LEASH);
                match leash {
                    Some(l) if distance >= l && !rules.looks.traffic => return Look::Release,
                    // `SpawnerType` 3: handed to its squad, and gone.
                    _ if kind == 3 => self.to_squad = true,
                    _ => return Look::Wait,
                }
            }
        }
        if self.state == 5 {
            return Look::Freed;
        }
        // The radius test.
        let near = in_radius(rules.looks.radius_type, rules.radius, player);
        // The damage gate; then for `SpawnerType` 3 a squad with room.
        if !near || self.held(owner) || (rules.kind == 3 && !owner.squad) {
            return Look::Wait;
        }
        // The start delay.
        if self.delay > 0.0 {
            self.delay -= step;
            return if self.delay <= 0.0 {
                Look::Started
            } else {
                Look::Wait
            };
        }
        // The cycle.
        if self.cycle > 0.0 {
            self.cycle -= step;
            if self.cycle > 0.0 {
                return Look::Wait;
            }
        }
        self.cycle = rules.cycle;
        // The skip roll.
        let l = &rules.looks;
        let skip = (l.spawn_limit > 0 && self.spawns >= l.spawn_limit)
            || ((l.skip_limit == 0 || self.skips < l.skip_limit)
                && l.skip_chance > 0.0
                && l.skip_chance < rand());
        if skip {
            if l.skip_limit > 0 {
                self.skips = self.skips.saturating_add(1);
            }
            self.spawns = 0;
            return Look::Wait;
        }
        if l.spawn_limit > 0 {
            self.spawns = self.spawns.saturating_add(1);
        }
        self.skips = 0;
        // After the spawn: the deactivate roll.
        let deactivate = (l.deactivate_chance > 0.0 && rand() < l.deactivate_chance)
            || matches!(rules.kind, 2 | 5);
        if deactivate {
            self.state = 5;
        }
        Look::Spawn
    }

    /// What keeps it from sending with none out, in words for the log, in
    /// the order a look tests them.
    pub fn waits_for(&self, rules: &Rules, player: f32, owner: Owner) -> &'static str {
        if self.state == 5 {
            "used up"
        } else if !in_radius(rules.looks.radius_type, rules.radius, player) {
            "she isn't in its radius"
        } else if self.held(owner) {
            "held by its owner's health"
        } else if rules.kind == 3 && !owner.squad {
            "its squad has no room"
        } else if self.delay > 0.0 {
            "its start delay"
        } else if self.cycle > 0.0 {
            "its cycle"
        } else {
            "its next look"
        }
    }

    /// The damage gate: whether the owner's health holds it back.
    fn held(&self, owner: Owner) -> bool {
        match self.state {
            2 => owner.fraction > 0.0,
            3 => owner.hurt == Some(false),
            4 => owner.fraction == 1.0,
            _ => false,
        }
    }
}

/// What a spawner's pick from its list (field 72) comes to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pick {
    /// The entry at this index.
    Entry(usize),
    /// Nothing this time.
    Nothing,
    /// Nothing for good: the spawner is freed (mode 3's empty deck).
    UsedUp,
}

/// Pick modes 5 to 8 (`SpawnList_PickByHealth` 0x822499B0), over the
/// list sorted by weight, least first (as 0x82248E60 keeps it), each
/// entry's weight (a whole number) against `h`, the owner's health
/// fraction x [`HEALTH_SCALE`]:
///
/// - 5: of the entries up to the last whose weight is at most `h`, one
///   at random below that last (the last itself only when it is the
///   first); none at most `h`: nothing.
/// - 6: one at random of those whose weight is over `h`; none: nothing.
/// - 7 (0x822493F0): of the greatest weight at most `h`, one of the
///   entries of that weight at random; none: nothing.
/// - 8 (0x82249508): of the least weight over `h`, one of the entries of
///   that weight at random; none: nothing.
pub fn by_health(mode: u8, weights: &[f32], h: f32, below: &mut impl FnMut(u32) -> u32) -> Pick {
    let n = weights.len();
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by_key(|&i| weights[i] as i32);
    let w = |k: usize| (weights[order[k]] as i32) as f32;
    let entry = |k: usize| Pick::Entry(order[k]);
    // The last entry at most `h`, and the first over it.
    let last_at_most = (0..n).rev().find(|&k| w(k) <= h);
    let first_over = (0..n).find(|&k| w(k) > h);
    let random = |below: &mut dyn FnMut(u32) -> u32, from: usize, count: usize| {
        if count <= 1 {
            from
        } else {
            from + (below(count as u32) as usize).min(count - 1)
        }
    };
    match mode {
        5 => match last_at_most {
            None => Pick::Nothing,
            Some(0) => entry(0),
            Some(k) => entry(random(below, 0, k)),
        },
        6 => match first_over {
            None => Pick::Nothing,
            Some(k) => entry(random(below, k, n - k)),
        },
        7 => match last_at_most {
            None => Pick::Nothing,
            Some(k) => {
                let from = (0..=k)
                    .rev()
                    .take_while(|&j| w(j) == w(k))
                    .last()
                    .unwrap_or(k);
                entry(random(below, from, k - from + 1))
            }
        },
        8 => match first_over {
            None => Pick::Nothing,
            Some(k) => {
                let to = (k..n).take_while(|&j| w(j) == w(k)).last().unwrap_or(k);
                entry(random(below, k, to - k + 1))
            }
        },
        _ => Pick::Nothing,
    }
}

/// A deck (pick modes 2 to 4): each entry's draws left and its count.
pub type Deck = Vec<(u32, u32)>;

/// A list entry's count in a deck: its weight, at least 1
/// (`SpawnList_BuildDeck` 0x82249628).
fn count(weight: f32) -> u32 {
    (weight as i32).max(1) as u32
}

/// Picks from a list of `weights` by pick mode `mode`, the 360's
/// `Spawner_SpawnOne` 0x82243CA0. `below(n)` gives a random whole number
/// from 0 to `n - 1` (0x821AD4D8); `deck` is the deck the mode keeps (per
/// owner for 2 and 3, per list for 4), built on first use.
///
/// - 0 and 11: any entry, all alike.
/// - 1: by weight (each at least 1), the list sorted by weight, least
///   first (as 0x82248E60 keeps it): a draw under the total, the first
///   entry whose running sum reaches it (so the least gets one draw more
///   than its weight and the greatest one fewer), else the last.
/// - 2 and 4: from the deck (`SpawnList_DrawDeck` 0x82249740): a draw
///   under the draws left, the first entry whose running sum passes it,
///   taking one off; with none left the deck is filled again to its
///   counts. 3 as 2, but an empty draw uses the spawner up.
/// - 5 to 8 pick by the owner's health ([`by_health`]); here with the
///   owner whole ([`pick_with`] takes its fraction).
/// - 9 and 10: nothing.
pub fn pick(
    mode: u8,
    weights: &[f32],
    deck: &mut Option<Deck>,
    below: &mut impl FnMut(u32) -> u32,
) -> Pick {
    pick_with(mode, weights, deck, 1.0, below)
}

/// The owner's health fraction is multiplied by this for pick modes 5
/// to 8 (0x820D9F18).
pub const HEALTH_SCALE: f32 = 100.0;

/// [`pick`] with the owner's health fraction `fraction`
/// (`Spawner_OwnerHealthFraction` 0x82243868; 1 for a free-standing
/// spawner), for modes 5 to 8.
pub fn pick_with(
    mode: u8,
    weights: &[f32],
    deck: &mut Option<Deck>,
    fraction: f32,
    below: &mut impl FnMut(u32) -> u32,
) -> Pick {
    let n = weights.len();
    if n == 0 {
        return Pick::Nothing;
    }
    match mode {
        0 | 11 => Pick::Entry((below(n as u32) as usize).min(n - 1)),
        5..=8 => by_health(mode, weights, fraction * HEALTH_SCALE, below),
        1 => {
            // The list as the 360 keeps it: sorted by weight, least first
            // (0x82248E60 -> 0x8223B6A0), its total the counts' sum.
            let mut order: Vec<usize> = (0..n).collect();
            order.sort_by_key(|&i| weights[i] as i32);
            let total: u32 = weights.iter().map(|&w| count(w)).sum();
            let r = below(total);
            let mut sum = 0;
            for &i in &order {
                sum += count(weights[i]);
                if r <= sum {
                    return Pick::Entry(i);
                }
            }
            Pick::Entry(order[n - 1])
        }
        2..=4 => {
            let d =
                deck.get_or_insert_with(|| weights.iter().map(|&w| (count(w), count(w))).collect());
            let mut left: u32 = d.iter().map(|e| e.0).sum();
            if left == 0 {
                for e in d.iter_mut() {
                    e.0 = e.1;
                }
                left = d.iter().map(|e| e.0).sum();
            }
            if left > 0 {
                let r = below(left);
                let mut sum = 0;
                for (i, e) in d.iter_mut().enumerate() {
                    sum += e.0;
                    if r < sum {
                        e.0 -= 1;
                        return Pick::Entry(i);
                    }
                }
            }
            if mode == 3 {
                Pick::UsedUp
            } else {
                Pick::Nothing
            }
        }
        _ => Pick::Nothing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A rise-in spawner's one (`SpawnerType` 0) starts 0.75 m back and
    // 0.2 m down in the helper's seat, turned with it, and slides up into
    // it in 0.8 s; a seat spawner's sits at once; the rest are not seated.
    #[test]
    fn a_rise_in_one_slides_into_its_seat_in_0_8_s() {
        let turn = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let at = Vec3::new(10.0, 5.0, 0.0);
        let mut seat = seated(1, 0, (at, turn)).unwrap();
        let start = seat.place();
        assert!((start - (at + turn * Vec3::new(0.0, -0.2, -0.75))).length() < 1e-5);
        // Turned a quarter: back is along −x.
        assert!((start - Vec3::new(9.25, 4.8, 0.0)).length() < 1e-5);
        let half = seat.step(0.4);
        assert!((half - Vec3::new(9.625, 4.9, 0.0)).length() < 1e-4);
        assert!((seat.step(0.4) - at).length() < 1e-5);
        assert_eq!(seat.progress, 1.0);
        assert!((seat.step(1.0) - at).length() < 1e-6);
        let sat = seated(2, 1, (at, turn)).unwrap();
        assert_eq!(sat.place(), at);
        assert_eq!(seated(1, 2, (at, turn)), None);
        assert_eq!(seated(0, 0, (at, turn)), None);
        assert_eq!(seated(3, 0, (at, turn)), None);
    }

    // `SpawnerType` 3: it waits for a squad with room; its one, still out
    // at the next look, is handed to the squad and counts as gone, so it
    // sends the next at once (no cycle here).
    #[test]
    fn a_squad_spawner_feeds_the_emptiest_squad_with_room() {
        assert_eq!(
            pick_squad([(1, 4, 4), (2, 4, 3), (3, 6, 1), (4, 6, 1)]),
            Some(3)
        );
        assert_eq!(pick_squad([(1, 4, 4), (2, 0, 0)]), None);
        let rules = Rules {
            looks: Looks {
                state: 1,
                ..Default::default()
            },
            kind: 3,
            ..Default::default()
        };
        let mut live = Live::new(&rules, 0.0);
        let mut rand = || 0.0;
        let full = Owner {
            squad: false,
            ..Owner::default()
        };
        assert_eq!(
            live.look(&rules, 0.1, (Occupant::None, 0.0, full), &mut rand),
            Look::Wait
        );
        live.wait = 0.0;
        let room = Owner::default();
        assert_eq!(
            live.look(&rules, 0.1, (Occupant::None, 0.0, room), &mut rand),
            Look::Spawn
        );
        assert!(!live.to_squad);
        live.wait = 0.0;
        let out = Occupant::Out {
            alive: true,
            distance: 1.0,
        };
        assert_eq!(
            live.look(&rules, 0.1, (out, 0.0, room), &mut rand),
            Look::Spawn
        );
        assert!(live.to_squad);
    }

    // A destroyer's crew spawner (state 3) holds while the ship is whole,
    // sends once it is hurt, and is freed when it is sunk; a rise-in
    // spawner's one starts off its hardpoint by the offset, turned with it.
    #[test]
    fn an_attached_spawner_lives_by_its_owner_s_health() {
        let rules = Rules {
            looks: Looks {
                state: 3,
                ..Default::default()
            },
            cycle: 10.0,
            attached: true,
            ..Default::default()
        };
        let mut live = Live::new(&rules, 0.0);
        let mut rand = || 0.0;
        let whole = Owner::of(Some((1000.0, 1000.0)));
        assert_eq!(whole.fraction, 1.0);
        assert_eq!(
            live.look(&rules, 0.1, (Occupant::None, 0.0, whole), &mut rand),
            Look::Wait
        );
        let hurt = Owner::of(Some((1000.0, 900.0)));
        live.wait = 0.0;
        assert_eq!(
            live.look(&rules, 0.1, (Occupant::None, 0.0, hurt), &mut rand),
            Look::Spawn
        );
        let sunk = Owner::of(Some((1000.0, 0.0)));
        assert_eq!(
            live.look(&rules, 0.1, (Occupant::None, 0.0, sunk), &mut rand),
            Look::Freed
        );
        // Health unknown: whole, never held by state 3.
        assert_eq!(Owner::of(None), Owner::default());
        assert_eq!(Owner::of(Some((0.0, 0.0))).fraction, 0.0);
        let turn = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let (at, q) = place((Vec3::new(10.0, 5.0, 0.0), turn), true);
        assert!(at.distance(Vec3::new(10.25, 4.35, -0.35)) < 1e-5, "{at}");
        assert_eq!(q, turn);
        assert_eq!(place((Vec3::ONE, turn), false).0, Vec3::ONE);
    }

    // Modes 5 to 8 by the owner's health x 100, over weights sorted
    // (10, 20, 20, 60): at 55, 5 takes one below the last at most 55 (the
    // third), 6 the one over (60), 7 one of the 20s, 8 the 60; at 5,
    // nothing is at most it.
    #[test]
    fn the_health_modes_pick_by_the_owner_s_health() {
        let w = [60.0, 20.0, 10.0, 20.0];
        let mut top = |n: u32| n - 1;
        assert_eq!(by_health(5, &w, 55.0, &mut top), Pick::Entry(1));
        assert_eq!(by_health(5, &w, 5.0, &mut top), Pick::Nothing);
        assert_eq!(by_health(5, &w, 10.0, &mut top), Pick::Entry(2));
        assert_eq!(by_health(6, &w, 55.0, &mut top), Pick::Entry(0));
        assert_eq!(by_health(6, &w, 60.0, &mut top), Pick::Nothing);
        assert_eq!(by_health(7, &w, 55.0, &mut top), Pick::Entry(3));
        assert_eq!(by_health(7, &w, 55.0, &mut |_| 0), Pick::Entry(1));
        assert_eq!(by_health(8, &w, 15.0, &mut top), Pick::Entry(3));
        assert_eq!(by_health(8, &w, 60.0, &mut top), Pick::Nothing);
        let mut deck = None;
        assert_eq!(pick_with(6, &w, &mut deck, 0.55, &mut top), Pick::Entry(0));
    }

    // Mode 4's deck: weights 2 and 1 give three draws, two of the first
    // and one of the second, whatever the rolls; then it is filled again.
    #[test]
    fn a_deck_gives_each_entry_its_count_before_it_is_filled_again() {
        let mut deck = None;
        let mut below = |n: u32| n - 1;
        let mut got = Vec::new();
        for _ in 0..6 {
            got.push(pick(4, &[2.0, 1.0], &mut deck, &mut below));
        }
        let firsts = got[..3].iter().filter(|p| **p == Pick::Entry(0)).count();
        assert_eq!(firsts, 2, "{got:?}");
        assert_eq!(got[..3].iter().filter(|p| **p == Pick::Entry(1)).count(), 1);
        assert_eq!(got[3..].iter().filter(|p| **p == Pick::Entry(0)).count(), 2);
        // Modes 0 and 1, and 9 (nothing).
        let mut zero = |_: u32| 0;
        assert_eq!(pick(0, &[5.0, 1.0], &mut None, &mut |_| 1), Pick::Entry(1));
        // Sorted (1, 5): draws 0 and 1 give the light one, 2 to 5 the other.
        assert_eq!(pick(1, &[5.0, 1.0], &mut None, &mut zero), Pick::Entry(1));
        assert_eq!(pick(1, &[5.0, 1.0], &mut None, &mut |_| 1), Pick::Entry(1));
        assert_eq!(
            pick(1, &[5.0, 1.0], &mut None, &mut |n| n - 1),
            Pick::Entry(0)
        );
        assert_eq!(pick(1, &[0.0, 0.0], &mut None, &mut |_| 1), Pick::Entry(0));
        assert_eq!(pick(9, &[1.0], &mut None, &mut zero), Pick::Nothing);
    }

    fn rules(cycle: f32) -> Rules {
        Rules {
            looks: Looks {
                state: 1,
                radius_type: 1,
                ..Looks::default()
            },
            kind: 0,
            cycle,
            radius: 100.0,
            leash: None,
            list: 0,
            attached: false,
        }
    }

    /// Runs `live` frame by frame for `seconds`, returning the times of
    /// each look that came to `want`.
    fn run(
        live: &mut Live,
        rules: &Rules,
        seconds: f32,
        occupant: impl Fn(f32) -> Occupant,
        want: Look,
        rand: &mut impl FnMut() -> f32,
    ) -> Vec<f32> {
        let dt = 1.0 / 30.0;
        let mut out = Vec::new();
        let mut t = 0.0;
        while t < seconds {
            let look = live.look(rules, dt, (occupant(t), 10.0, Owner::default()), rand);
            if look == want {
                out.push(t);
            }
            t += dt;
        }
        out
    }

    // spawners.md's measure: SecondsPerCycle 10, no delay, no skips. Its
    // first one comes on the first frame; with that one killed at once,
    // the next comes at the first look past 10 s (10.1 to 13.1 s), not
    // at 10 s.
    #[test]
    fn the_next_one_comes_at_the_first_look_after_the_cycle() {
        let r = rules(10.0);
        let mut seed = 0.37f32;
        let mut rand = || {
            seed = (seed * 997.0 + 0.13).fract();
            seed
        };
        let mut live = Live::new(&r, 0.0);
        let spawns = run(
            &mut live,
            &r,
            40.0,
            |_| Occupant::Out {
                alive: false,
                distance: 0.0,
            },
            Look::Spawn,
            &mut rand,
        );
        assert_eq!(spawns[0], 0.0);
        let gap = spawns[1] - spawns[0];
        assert!((10.0..=13.2).contains(&gap), "{spawns:?}");
        for w in spawns.windows(2) {
            assert!(w[1] - w[0] >= 10.0 && w[1] - w[0] <= 13.2, "{spawns:?}");
        }
    }

    // While the one sent lives (and no leash lets it go) it sends no
    // other; one past the leash is let go.
    #[test]
    fn a_living_occupant_holds_it_and_the_leash_lets_one_go() {
        let mut r = rules(1.0);
        let mut rand = || 0.5;
        let mut live = Live::new(&r, 0.0);
        let alive = |_| Occupant::Out {
            alive: true,
            distance: 30.0,
        };
        assert!(run(&mut live, &r, 20.0, alive, Look::Spawn, &mut rand).is_empty());
        r.leash = Some(25.0);
        assert!(!run(&mut live, &r, 5.0, alive, Look::Release, &mut rand).is_empty());
        r.leash = Some(40.0);
        assert!(run(&mut live, &r, 5.0, alive, Look::Release, &mut rand).is_empty());
    }

    // The start delay holds the first one back; its end is the start.
    #[test]
    fn the_start_delay_comes_first() {
        let mut r = rules(10.0);
        r.looks.delay = (2.0, 10.0);
        let mut rand = || 0.5;
        let mut live = Live::new(&r, 0.5);
        assert_eq!(live.delay, 7.0);
        let none = |_| Occupant::None;
        let started = run(&mut live, &r, 30.0, none, Look::Started, &mut rand);
        assert_eq!(started.len(), 1);
        assert!((7.0..10.2).contains(&started[0]), "{started:?}");
    }

    // SkipPercentChance is the chance to spawn (the code skips when it is
    // under the roll); the limits cap the runs; ChanceToDeactivate and
    // types 2 and 5 use it up.
    #[test]
    fn the_skip_roll_and_the_deactivate_roll() {
        let mut r = rules(0.0);
        r.looks.skip_chance = 0.42;
        let mut live = Live::new(&r, 0.0);
        let none = || Occupant::None;
        let o = Owner::default();
        let mut high = || 0.9;
        assert_eq!(live.look(&r, 0.0, (none(), 10.0, o), &mut high), Look::Wait);
        let mut low = || 0.1;
        live.wait = 0.0;
        assert_eq!(live.look(&r, 0.0, (none(), 10.0, o), &mut low), Look::Spawn);
        // Two spawns in a row at most: the third look skips.
        r.looks.skip_chance = 0.0;
        r.looks.spawn_limit = 2;
        let mut live = Live::new(&r, 0.0);
        let mut looks = Vec::new();
        for _ in 0..3 {
            live.wait = 0.0;
            looks.push(live.look(&r, 0.0, (none(), 10.0, o), &mut low));
        }
        assert_eq!(looks, [Look::Spawn, Look::Spawn, Look::Wait]);
        // Spawning once: used up, then freed.
        r.kind = 2;
        r.looks.spawn_limit = 0;
        let mut live = Live::new(&r, 0.0);
        assert_eq!(live.look(&r, 0.0, (none(), 10.0, o), &mut low), Look::Spawn);
        assert_eq!(live.state, 5);
        live.wait = 0.0;
        assert_eq!(live.look(&r, 0.0, (none(), 10.0, o), &mut low), Look::Freed);
    }

    // The radius types and the damage gate.
    #[test]
    fn the_radius_test_and_the_damage_gate() {
        let mut r = rules(0.0);
        let mut low = || 0.1;
        let o = Owner::default();
        let mut try_at = |r: &Rules, player: f32, owner: Owner| {
            let mut live = Live::new(r, 0.0);
            live.look(r, 0.0, (Occupant::None, player, owner), &mut low)
        };
        assert_eq!(try_at(&r, 150.0, o), Look::Wait);
        assert_eq!(try_at(&r, 50.0, o), Look::Spawn);
        r.looks.radius_type = 5;
        assert_eq!(try_at(&r, 150.0, o), Look::Spawn);
        assert_eq!(try_at(&r, 50.0, o), Look::Wait);
        r.looks.radius_type = 0;
        r.looks.state = 3;
        let whole = Owner {
            fraction: 1.0,
            hurt: Some(false),
            squad: true,
        };
        assert_eq!(try_at(&r, 50.0, whole), Look::Wait);
        let hurt = Owner {
            hurt: Some(true),
            ..whole
        };
        assert_eq!(try_at(&r, 50.0, hurt), Look::Spawn);
        assert_eq!(try_at(&r, 50.0, o), Look::Spawn);
    }
}
