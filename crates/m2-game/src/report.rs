//! Witnesses reporting the player to their faction: the scripts' `Report`
//! library and the AI manager's pick of who reports
//! ([`docs/fidelity/reporters.md`](../../../docs/fidelity/reporters.md)).
//!
//! The faction manager (`MrxFactionManager.Setup`) gives the engine its
//! callback with `Report.Init({ Callback = HandleReporter,
//! SimultaneousReporters = 1, LossThreshold = 1, GoalPriority = 10 })`.
//! The callback hears a reporter start (state 0), get through (1, when
//! the faction manager starts its 10 s HUD timer) and get stopped (2).
//! When its timer runs out the manager reads `Report.GetInfractions`,
//! docks the PMC's standing and calls `Report.Completed`.
//!
//! **From the 360 code:**
//! - Every agent keeps a tally of what it saw the player do: seven kinds
//!   ([`KINDS`]), each an amount and a count (`AiInfractions_Add`
//!   0x822D1DB8). Its total is the sum of the amounts of the kinds seen at
//!   least once (`AiInfractions_Total` 0x822D1EA8).
//! - Each frame (`AiMgr_UpdateReporters` 0x822F7158, [`Reports::update`]):
//!   slots' timers run down, and a slot's reporter that died or can no
//!   longer report is lost (state 2). While fewer than
//!   `SimultaneousReporters` are busy, every live agent not reporting with
//!   a player within [`REPORT_REACH`] on the ground and [`REPORT_HEIGHT`]
//!   in height, a goal priority under `GoalPriority` and a total over
//!   `LossThreshold` is scored total / (priority² + 16) × 16. Each faction
//!   has one slot (at most [`SLOTS`]); a candidate takes its faction's
//!   slot once the slot's timer has run out and it scores higher. A slot
//!   whose timer has run out starts its candidate (state 0) and waits
//!   [`BETWEEN_REPORTS`] before the faction's next.
//! - `Report.Completed` and `Report.Failed` free the slot; on Completed
//!   every agent of the faction forgets its tally (`AiMgr_EndReport`
//!   0x822F6E18). `Report.SetDelay(reporter, seconds)` sets the slot's
//!   timer (default 15 s).
//! - `GetInfractions` answers each kind as `{ count, amount }`.
//! - The feeling penalty of an infraction ([`feeling_penalty`],
//!   0x822DD4D8) is scaled by the faction's multiplier
//!   (`Ai.SetInfractionMultiplier`); the tally is not.
//!
//! - Getting through: goal 0x25 (`report`) runs action state 0xC, whose
//!   begin (`AiState_Report_Begin` 0x822C5078) calls back state 1, with
//!   no travel: the reporter turns to the player and plays the call-in
//!   animation [`CALL_IN_ANIMATION`], then idles.
//!
//! **Inferred:** state 1 comes on the update after state 0 (the planner
//! pass after the goal is given; the pass itself was not read).
//! **Invented:** the port's agents have no goal priorities (each counts
//! as 0), and its `Ai_CanReport` is "alive with a guid". **Not ported:** agent flags
//! 0x17DC bit 0 and 0x1367 bit 7, byte 0xC6C, and the player state that
//! allows 90 m.

use std::collections::HashMap;

use mlua::{Function, Lua, MultiValue, Table, Value};

/// The tally's kinds, in the 360's order (kind 6 is `SpecialEvent`, what
/// `Ai.AddInfraction` adds).
pub const KINDS: [&str; 7] = [
    "DamagePerson",
    "DamageObject",
    "DestroyPerson",
    "DestroyObject",
    "Hijack",
    "Trespassing",
    "SpecialEvent",
];

/// The index of kind `name` in [`KINDS`].
pub fn kind_index(name: &str) -> Option<usize> {
    KINDS.iter().position(|k| *k == name)
}

/// What an infraction of kind `kind` (a [`KINDS`] index) of `amount` takes
/// from a witness's feeling for the player, before the faction's
/// multiplier (0x822DD4D8).
pub fn feeling_penalty(kind: usize, amount: f32) -> f32 {
    match kind {
        0 | 3 => 80.0,
        1 | 6 => amount * 80.0,
        2 => 160.0,
        4 => 40.0,
        _ => 0.0,
    }
}

/// How near a player a reporter must be on the ground, and in height,
/// metres.
pub const REPORT_REACH: f32 = 60.0;
pub const REPORT_HEIGHT: f32 = 20.0;
/// How far off the player a report is aimed at may be, metres.
pub const TARGET_REACH: f32 = 1000.0;
/// Seconds from a faction's report starting to its next.
pub const BETWEEN_REPORTS: f32 = 120.0;
/// `Report.SetDelay`'s seconds when left out.
pub const DEFAULT_DELAY: f32 = 15.0;
/// The most slots (factions) at once.
pub const SLOTS: usize = 16;
/// The call-in animation a reporter plays as he gets through, facing the
/// player (name hash; `AiState_Report_Begin` 0x822C5078).
pub const CALL_IN_ANIMATION: u32 = 0x7F12_4A6E;

/// One agent's tally against the player: (amount, count) by kind.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tally(pub [(f32, u32); 7]);

impl Tally {
    pub fn add(&mut self, kind: usize, amount: f32) {
        let k = &mut self.0[kind];
        k.0 += amount;
        k.1 += 1;
    }

    /// The amounts of the kinds seen at least once.
    pub fn total(&self) -> f32 {
        self.0.iter().filter(|k| k.1 > 0).map(|k| k.0).sum()
    }
}

/// `Report.Init`'s settings, with the 360's defaults.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub simultaneous: usize,
    pub loss_threshold: f32,
    pub goal_priority: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            simultaneous: 1,
            loss_threshold: 0.3,
            goal_priority: 3.5,
        }
    }
}

/// An agent as the pick sees it this frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Agent {
    pub guid: u32,
    /// Its faction's label (`OC`, `Allied`).
    pub faction: String,
    pub alive: bool,
    pub at: [f32; 3],
    /// Its current goal's priority.
    pub goal_priority: f32,
    /// `Ai_CanReport`.
    pub can_report: bool,
}

/// A faction's slot.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Slot {
    pub faction: String,
    /// The candidate, or the reporter once started.
    pub reporter: Option<u32>,
    pub score: f32,
    pub timer: f32,
    /// Started (state 0 sent), and how long since.
    pub started: Option<f32>,
    /// Got through (state 1 sent).
    pub through: bool,
}

/// The reporting under way and what each agent has against her.
#[derive(Debug, Default)]
pub struct Reports {
    /// The faction manager's reporter callback (`Report.Init`).
    pub callback: Option<Function>,
    pub settings: Settings,
    /// Each agent's tally, by guid.
    pub tallies: HashMap<u32, Tally>,
    /// Each agent's faction label, as last seen.
    pub faction_of: HashMap<u32, String>,
    pub slots: Vec<Slot>,
    /// Each faction's multiplier on the feeling penalty, by its label in
    /// lower case (`Ai.SetInfractionMultiplier`: 0.2 for a faction while
    /// the PMC holds a contract of theirs); 1 if never set.
    pub multipliers: HashMap<String, f32>,
    /// Reporters the manager finished with since the game last asked
    /// ([`Reports::take_ended`]): whether completed.
    pub ended: Vec<(u32, bool)>,
}

impl Reports {
    /// Agent `guid` of faction `faction` saw her do an infraction of kind
    /// `kind` (a [`KINDS`] index) of `amount`.
    pub fn witnessed(&mut self, guid: u32, faction: &str, kind: usize, amount: f32) {
        self.tallies.entry(guid).or_default().add(kind, amount);
        self.faction_of.insert(guid, faction.to_owned());
    }

    /// The faction's multiplier on the feeling penalty.
    pub fn multiplier(&self, faction: &str) -> f32 {
        self.multipliers
            .get(&faction.to_ascii_lowercase())
            .copied()
            .unwrap_or(1.0)
    }

    fn total(&self, guid: u32) -> f32 {
        self.tallies.get(&guid).map_or(0.0, Tally::total)
    }

    /// One frame of the pick: the (reporter, state) calls to make, in
    /// order.
    pub fn update(&mut self, dt: f32, agents: &[Agent], players: &[[f32; 3]]) -> Vec<(u32, i64)> {
        let mut calls = Vec::new();
        for a in agents {
            self.faction_of.insert(a.guid, a.faction.clone());
        }
        let by_guid: HashMap<u32, &Agent> = agents.iter().map(|a| (a.guid, a)).collect();
        // 1. The slots' timers, and reporters lost.
        let mut busy = 0;
        for s in &mut self.slots {
            s.timer = (s.timer - dt).max(0.0);
            if let Some(started) = &mut s.started {
                *started += dt;
            }
            if let Some(r) = s.reporter {
                let ok = by_guid.get(&r).is_some_and(|a| a.alive && a.can_report);
                if !ok {
                    calls.push((r, 2));
                    s.reporter = None;
                    s.score = 0.0;
                    s.started = None;
                    s.through = false;
                } else if s.timer > 0.0 {
                    busy += 1;
                }
            }
        }
        // Getting through: the report action begins on the planner pass
        // after the goal is given, so the update after the start.
        for s in &mut self.slots {
            if let (Some(r), Some(_)) = (s.reporter, s.started)
                && !s.through
            {
                s.through = true;
                calls.push((r, 1));
            }
        }
        let mut free = self.settings.simultaneous.saturating_sub(busy);
        if free == 0 {
            return calls;
        }
        // 2. The candidates.
        let reporting: Vec<u32> = self
            .slots
            .iter()
            .filter(|s| s.started.is_some())
            .filter_map(|s| s.reporter)
            .collect();
        for a in agents {
            if !a.alive || !a.can_report || reporting.contains(&a.guid) {
                continue;
            }
            let near = players.iter().any(|p| {
                let (dx, dz) = (p[0] - a.at[0], p[2] - a.at[2]);
                dx * dx + dz * dz < REPORT_REACH * REPORT_REACH
                    && (p[1] - a.at[1]).abs() < REPORT_HEIGHT
            });
            if !near || a.goal_priority >= self.settings.goal_priority {
                continue;
            }
            let total = self.total(a.guid);
            if total <= self.settings.loss_threshold {
                continue;
            }
            let p = a.goal_priority;
            let score = total / (p * p + 16.0) * 16.0;
            let full = self.slots.len() >= SLOTS;
            match self.slots.iter_mut().find(|s| s.faction == a.faction) {
                None if !full => self.slots.push(Slot {
                    faction: a.faction.clone(),
                    reporter: Some(a.guid),
                    score,
                    ..Slot::default()
                }),
                None => {}
                Some(s) if s.timer <= 0.0 && s.started.is_none() && score > s.score => {
                    s.reporter = Some(a.guid);
                    s.score = score;
                }
                Some(_) => {}
            }
        }
        // 3. Start the reports.
        for i in 0..self.slots.len() {
            if free == 0 {
                break;
            }
            let s = &self.slots[i];
            let Some(r) = s.reporter else { continue };
            if s.timer > 0.0 || s.started.is_some() {
                continue;
            }
            if self.total(r) <= 0.0 {
                let s = &mut self.slots[i];
                s.reporter = None;
                s.score = 0.0;
                continue;
            }
            let Some(at) = by_guid.get(&r).map(|a| a.at) else {
                continue;
            };
            let target = players.iter().any(|p| {
                (0..3).map(|k| (p[k] - at[k]).powi(2)).sum::<f32>() < TARGET_REACH * TARGET_REACH
            });
            if !target {
                continue;
            }
            let s = &mut self.slots[i];
            s.timer = BETWEEN_REPORTS;
            s.started = Some(0.0);
            s.through = false;
            free -= 1;
            calls.push((r, 0));
        }
        calls
    }

    /// `Report.Completed` (true) or `Report.Failed`: the reporter's slot is
    /// freed, its timer left running; on Completed every agent of his
    /// faction forgets its tally.
    pub fn end(&mut self, reporter: u32, completed: bool) {
        let Some(s) = self.slots.iter_mut().find(|s| s.reporter == Some(reporter)) else {
            return;
        };
        let started = s.started.is_some();
        s.reporter = None;
        s.score = 0.0;
        s.started = None;
        s.through = false;
        if completed {
            let faction = s.faction.clone();
            let of = &self.faction_of;
            self.tallies
                .retain(|g, _| of.get(g).is_none_or(|f| *f != faction));
        }
        if started {
            self.ended.push((reporter, completed));
        }
    }

    /// `Report.SetDelay(reporter, seconds)`.
    pub fn set_delay(&mut self, reporter: u32, seconds: f32) {
        if let Some(s) = self.slots.iter_mut().find(|s| s.reporter == Some(reporter)) {
            s.timer = seconds;
        }
    }

    /// Reporters ended since the last call.
    pub fn take_ended(&mut self) -> Vec<(u32, bool)> {
        std::mem::take(&mut self.ended)
    }

    /// A reporter's tally as `GetInfractions` answers it: each kind
    /// `{ count, amount }`.
    pub fn infractions(&self, lua: &Lua, reporter: u32) -> mlua::Result<Table> {
        let t = lua.create_table()?;
        let tally = self.tallies.get(&reporter).copied().unwrap_or_default();
        for (kind, (amount, count)) in KINDS.iter().zip(tally.0) {
            t.set(
                *kind,
                lua.create_sequence_from([
                    Value::Integer(mlua::Integer::from(count)),
                    Value::Number(f64::from(amount)),
                ])?,
            )?;
        }
        Ok(t)
    }
}

/// Calls the reporter callback for `reporter` with `state` (0 started,
/// 1 through and reporting, 2 stopped), with the world released.
pub fn tell(world: &crate::api::Shared, reporter: u32, state: i64) -> mlua::Result<()> {
    let callback = world.borrow().reports.callback.clone();
    if let Some(f) = callback {
        f.call::<()>(MultiValue::from_vec(vec![
            crate::events::guid_value(reporter),
            Value::Integer(state as mlua::Integer),
        ]))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(guid: u32, faction: &str, at: [f32; 3]) -> Agent {
        Agent {
            guid,
            faction: faction.into(),
            alive: true,
            at,
            goal_priority: 0.0,
            can_report: true,
        }
    }

    fn reports() -> Reports {
        Reports {
            settings: Settings {
                simultaneous: 1,
                loss_threshold: 1.0,
                goal_priority: 10.0,
            },
            ..Reports::default()
        }
    }

    #[test]
    fn a_tally_totals_the_kinds_seen_and_its_penalties_are_the_360s() {
        let mut t = Tally::default();
        t.add(0, 1.0);
        t.add(0, 1.0);
        t.add(6, 2.5);
        assert_eq!(t.0[0], (2.0, 2));
        assert_eq!(t.total(), 4.5);
        assert_eq!(
            [0, 1, 2, 3, 4, 5, 6].map(|k| feeling_penalty(k, 2.0)),
            [80.0, 160.0, 160.0, 80.0, 40.0, 0.0, 160.0]
        );
    }

    #[test]
    fn the_best_scoring_witness_near_her_reports_once_per_faction_each_120_s() {
        let mut r = reports();
        let her = [[0.0, 0.0, 0.0]];
        // 7 saw more than 8; 9 is too far; 10 saw only one thing.
        for _ in 0..3 {
            r.witnessed(7, "OC", 0, 1.0);
        }
        r.witnessed(8, "OC", 0, 1.0);
        r.witnessed(8, "OC", 0, 1.0);
        r.witnessed(9, "OC", 2, 1.0);
        r.witnessed(9, "OC", 2, 1.0);
        r.witnessed(10, "Allied", 0, 1.0);
        let agents = vec![
            agent(7, "OC", [30.0, 0.0, 0.0]),
            agent(8, "OC", [5.0, 0.0, 0.0]),
            agent(9, "OC", [61.0, 0.0, 0.0]),
            agent(10, "Allied", [5.0, 0.0, 0.0]),
        ];
        assert_eq!(r.update(0.1, &agents, &her), [(7, 0)]);
        // He gets through on the next update; busy, no one else starts.
        assert_eq!(r.update(0.1, &agents, &her), [(7, 1)]);
        assert!(r.update(3.8, &agents, &her).is_empty());
        // Completed: OC forgets its tallies; the slot's timer runs on.
        r.end(7, true);
        assert_eq!(r.take_ended(), [(7, true)]);
        assert!(!r.tallies.contains_key(&8));
        r.witnessed(8, "OC", 0, 1.0);
        r.witnessed(8, "OC", 0, 1.0);
        assert!(r.update(100.0, &agents, &her).is_empty());
        assert_eq!(r.update(17.0, &agents, &her), [(8, 0)]);
    }

    #[test]
    fn a_reporter_killed_is_lost_and_a_busy_goal_keeps_one_from_reporting() {
        let mut r = reports();
        let her = [[0.0, 0.0, 0.0]];
        r.witnessed(7, "OC", 2, 2.0);
        let mut busy = agent(7, "OC", [5.0, 25.0, 0.0]);
        // Too high above her, then too busy.
        assert!(r.update(0.1, std::slice::from_ref(&busy), &her).is_empty());
        busy.at[1] = 0.0;
        busy.goal_priority = 10.0;
        assert!(r.update(0.1, std::slice::from_ref(&busy), &her).is_empty());
        busy.goal_priority = 2.0;
        assert_eq!(r.update(0.1, std::slice::from_ref(&busy), &her), [(7, 0)]);
        // 2 / (4 + 16) x 16.
        assert!((r.slots[0].score - 1.6).abs() < 1e-6);
        busy.alive = false;
        assert_eq!(r.update(0.1, std::slice::from_ref(&busy), &her), [(7, 2)]);
        assert!(r.slots[0].reporter.is_none());
    }

    #[test]
    fn get_infractions_answers_count_then_amount() {
        let lua = Lua::new();
        let mut r = reports();
        r.witnessed(7, "OC", 0, 1.0);
        r.witnessed(7, "OC", 0, 1.5);
        let t = r.infractions(&lua, 7).unwrap();
        let hurt: Table = t.get("DamagePerson").unwrap();
        assert_eq!(hurt.get::<i64>(1).unwrap(), 2);
        assert_eq!(hurt.get::<f64>(2).unwrap(), 2.5);
        let none: Table = t.get("Hijack").unwrap();
        assert_eq!(none.get::<i64>(1).unwrap(), 0);
    }
}
