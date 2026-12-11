//! The scripts' `Report` library: witnesses reporting the player.
//!
//! The faction manager (`MrxFactionManager.Setup`) gives the engine its
//! reporter callback, `Report.Init({ Callback = HandleReporter,
//! SimultaneousReporters = 1, LossThreshold = 1, GoalPriority = 10 })`.
//! When the player wrongs a faction (hurts or kills one of theirs) the
//! game picks a witness of that faction and offers him to the callback
//! (`HandleReporter(reporter, 0)`): the manager either turns him down
//! (`Report.Failed`) or has him call in (`HandleReporter0`, his
//! `Reporting.CallIn` line). Once he gets through (state 1,
//! `HandleReporter1`) it starts the HUD's reporting timer
//! (`Hud.FactionDisplay:StartTimer { nDuration = 10, fCallback =
//! FinishedReporting }`); when that runs out the manager asks
//! `Report.GetInfractions(reporter)` for what he saw, docks the PMC's
//! standing with that faction by it (`DamagePerson` 3, `DestroyPerson` 50,
//! `DamageObject` 1, `DestroyObject` 25, `Trespassing` 20, `Hijack` 10
//! each; the loss has no cap, as the script's -60 floor only limits a
//! gain) and calls `Report.Completed`. A reporter stopped
//! before then is state 2 (`HandleReporter2`, which takes the display
//! down; `DisableReporting(true)` sends it too, as the HQ does on entry).
//!
//! # Provenance
//!
//! From the scripts (`MrxFactionManager`'s `Setup`, `HandleReporter`,
//! `HandleReporter0/1/2`, `ValidateReporter`, `DisableReporting` and
//! `FinishedReporting`): the calls and what each state does. From the 360
//! code (`Report.GetInfractions` 0x823406B8): each kind's value is the
//! reporter's own tally, `{ count, amount }`
//! ([`m2_engine::infractions::Tally`]), with no multiplier;
//! `Report.Completed` clears the tallies of his whole faction
//! (0x822F6E18), which the game does on [`Reports::take_ended`]. Invented
//! (by the alpha, which drives it): how long he takes to get through.

use std::collections::HashMap;

use m2_engine::infractions::{Kind, Tally};
use mlua::{Function, Lua, MultiValue, Table, Value};

/// The reporting under way and what each faction has against her.
#[derive(Debug, Default)]
pub struct Reports {
    /// The faction manager's reporter callback (`Report.Init`).
    pub callback: Option<Function>,
    /// Reporters reporting, each with his tally against her (kept up to
    /// date by the game while he reports: [`Reports::update`]).
    pub reporting: HashMap<u32, Tally>,
    /// Each faction's `Ai.SetInfractionMultiplier`, by its label in lower
    /// case (0.2 for a faction while the PMC holds a contract of theirs,
    /// 0.1 or 0 in three missions); 1 if never set. From the 360 code
    /// (table 0x8363A2D8): it scales how much an infraction costs the
    /// agents' feeling for her (0x822DD4D8), not the tally
    /// `GetInfractions` answers.
    pub multipliers: HashMap<String, f32>,
    /// Reporters the manager said were done or turned down, since the
    /// game last asked ([`Reports::take_ended`]): whether completed.
    pub ended: Vec<(u32, bool)>,
    /// `Report.Init`'s `SimultaneousReporters`, `LossThreshold` and
    /// `GoalPriority`, as given (`None` for one left out).
    pub init: (Option<i64>, Option<f32>, Option<f32>),
    /// `Report.SetDelay` calls since the game last asked: reporter, s.
    pub delays: Vec<(u32, f32)>,
}

impl Reports {
    /// Reporters turned down or done since the last call.
    pub fn take_ended(&mut self) -> Vec<(u32, bool)> {
        std::mem::take(&mut self.ended)
    }

    /// What a reporter reports, as `GetInfractions` answers it: each kind
    /// `{ count, amount }` (0x823406B8; the faction manager reads the
    /// amount).
    pub fn infractions(&self, lua: &Lua, reporter: u32) -> mlua::Result<Table> {
        let t = lua.create_table()?;
        let tally = self.reporting.get(&reporter).copied().unwrap_or_default();
        for kind in Kind::ALL {
            let (count, amount) = tally.get(kind);
            t.set(
                kind.name(),
                lua.create_sequence_from([
                    Value::Integer(count as mlua::Integer),
                    Value::Number(f64::from(amount)),
                ])?,
            )?;
        }
        Ok(t)
    }

    /// Reporter `reporter` is offered with his tally.
    pub fn offer(&mut self, reporter: u32, tally: Tally) {
        self.reporting.insert(reporter, tally);
    }

    /// A reporter's tally as it stands now (he goes on perceiving while
    /// he reports).
    pub fn update(&mut self, reporter: u32, tally: Tally) {
        if let Some(t) = self.reporting.get_mut(&reporter) {
            *t = tally;
        }
    }
}

/// Calls the reporter callback for `reporter` with `state` (0 offered,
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
