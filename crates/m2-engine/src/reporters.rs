//! Who reports the player to their faction, and when (the AI manager's
//! reporter slots, `AiMgr_UpdateReporters` 0x822F7158).
//!
//! From the 360 code (`docs/fidelity/reporters.md`), each frame:
//!
//! 1. Every slot's timer runs down. A slot whose reporter is gone, dead
//!    or can no longer report loses him (the scripts hear state 2). A
//!    slot with a reporter and time left is busy; the free places are
//!    `SimultaneousReporters` less the busy slots.
//! 2. While a place is free, every agent that may report and has a
//!    player within [`NEAR_FLAT`] m across and [`NEAR_HEIGHT`] m up, a
//!    goal under `GoalPriority` and a tally over `LossThreshold` is a
//!    candidate, scored `total / (priority² + 16) × 16`. Each faction has
//!    one slot (at most [`SLOTS`]): a faction without one gets one for
//!    the candidate; one with a slot takes the candidate only when its
//!    timer is out and he scores higher than the one it holds.
//! 3. Each slot with its timer out and a candidate, while a place is
//!    free, starts its report (state 0) unless his total is no longer
//!    above 0 (the slot is cleared); its timer is set to
//!    [`SLOT_SECONDS`].
//!
//! `Report.Completed` and `Report.Failed` free the slot's reporter; its
//! timer runs on, so the faction waits out the 120 s.

/// How long a faction's slot waits from the start of a report, s.
pub const SLOT_SECONDS: f32 = 120.0;
/// The most slots (factions) at once.
pub const SLOTS: usize = 16;
/// How near a player a candidate must be, across and up, m.
pub const NEAR_FLAT: f32 = 60.0;
pub const NEAR_HEIGHT: f32 = 20.0;

/// The library's settings (`Report.Init`); the engine's own defaults.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Config {
    pub simultaneous: usize,
    pub loss_threshold: f32,
    pub goal_priority: f32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            simultaneous: 1,
            loss_threshold: 0.3,
            goal_priority: 3.5,
        }
    }
}

/// An agent that may report this frame (alive, not reporting, able to).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Candidate {
    pub who: u32,
    pub faction: u32,
    /// A player within [`NEAR_FLAT`] across and [`NEAR_HEIGHT`] up.
    pub near: bool,
    /// His current goal's priority.
    pub priority: f32,
    /// His tally's total against the player.
    pub total: f32,
}

/// A candidate's score.
pub fn score(total: f32, priority: f32) -> f32 {
    total / (priority * priority + 16.0) * 16.0
}

/// A faction's slot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    pub faction: u32,
    /// Its reporter or candidate, his score and his total.
    pub reporter: Option<(u32, f32, f32)>,
    pub timer: f32,
}

/// What the scripts hear.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportEvent {
    /// A report starts (state 0).
    Start { who: u32, faction: u32 },
    /// A reporter was lost before he was done (state 2).
    Lost { who: u32 },
}

/// The AI manager's reporter slots.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reporters {
    pub config: Config,
    pub slots: Vec<Slot>,
}

impl Reporters {
    /// A frame of `dt` s: `fit(who)` says whether a reporter is still
    /// there, alive and able to report; `candidates` are this frame's.
    pub fn update(
        &mut self,
        dt: f32,
        fit: impl Fn(u32) -> bool,
        candidates: &[Candidate],
    ) -> Vec<ReportEvent> {
        let mut out = Vec::new();
        // 1.
        let mut busy = 0;
        for s in &mut self.slots {
            s.timer -= dt;
            if let Some((who, ..)) = s.reporter
                && !fit(who)
            {
                out.push(ReportEvent::Lost { who });
                s.reporter = None;
            }
            if s.reporter.is_some() && s.timer > 0.0 {
                busy += 1;
            }
        }
        let mut free = self.config.simultaneous.saturating_sub(busy);
        // 2.
        if free > 0 {
            for c in candidates {
                if !c.near
                    || c.priority >= self.config.goal_priority
                    || c.total <= self.config.loss_threshold
                {
                    continue;
                }
                let sc = score(c.total, c.priority);
                match self.slots.iter().position(|s| s.faction == c.faction) {
                    None if self.slots.len() < SLOTS => self.slots.push(Slot {
                        faction: c.faction,
                        reporter: Some((c.who, sc, c.total)),
                        timer: 0.0,
                    }),
                    None => {}
                    Some(i) => {
                        let s = &mut self.slots[i];
                        if s.timer <= 0.0 && s.reporter.is_none_or(|(_, best, _)| sc > best) {
                            s.reporter = Some((c.who, sc, c.total));
                        }
                    }
                }
            }
        }
        // 3.
        for s in &mut self.slots {
            if free == 0 {
                break;
            }
            let Some((who, _, total)) = s.reporter else {
                continue;
            };
            if s.timer > 0.0 {
                continue;
            }
            if total <= 0.0 {
                s.reporter = None;
                continue;
            }
            s.timer = SLOT_SECONDS;
            free -= 1;
            out.push(ReportEvent::Start {
                who,
                faction: s.faction,
            });
        }
        out
    }

    /// `Report.Completed` or `Report.Failed` for `who`: his slot is freed,
    /// its timer left running.
    pub fn end(&mut self, who: u32) {
        for s in &mut self.slots {
            if s.reporter.is_some_and(|r| r.0 == who) {
                s.reporter = None;
            }
        }
    }

    /// `Report.SetDelay`: his slot's timer.
    pub fn set_delay(&mut self, who: u32, seconds: f32) {
        for s in &mut self.slots {
            if s.reporter.is_some_and(|r| r.0 == who) {
                s.timer = seconds;
            }
        }
    }

    /// Whether `who` holds a slot.
    pub fn holds(&self, who: u32) -> bool {
        self.slots
            .iter()
            .any(|s| s.reporter.is_some_and(|r| r.0 == who))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(who: u32, faction: u32, priority: f32, total: f32) -> Candidate {
        Candidate {
            who,
            faction,
            near: true,
            priority,
            total,
        }
    }

    #[test]
    fn the_best_scorer_of_a_faction_reports_then_it_waits_120_s() {
        let mut r = Reporters {
            config: Config {
                simultaneous: 1,
                loss_threshold: 1.0,
                goal_priority: 10.0,
            },
            ..Default::default()
        };
        // Busy (priority 9 > the idle one's 0) scores lower; one over the
        // goal priority, too far, or under the threshold is no candidate.
        let mut far = cand(5, 1, 0.0, 9.0);
        far.near = false;
        let cs = [
            cand(1, 1, 9.0, 3.0),
            cand(2, 1, 0.0, 2.0),
            cand(3, 1, 10.0, 9.0),
            cand(4, 1, 0.0, 1.0),
            far,
        ];
        assert!(score(2.0, 0.0) > score(3.0, 9.0));
        let ev = r.update(0.1, |_| true, &cs);
        // The slot made for the first takes the better second.
        assert_eq!(ev, [ReportEvent::Start { who: 2, faction: 1 }]);
        assert!(r.holds(2));
        // Done: the slot is freed, but the faction waits out its 120 s.
        r.end(2);
        let mut t = 0.1;
        loop {
            let ev = r.update(0.5, |_| true, &cs);
            t += 0.5;
            if !ev.is_empty() {
                assert_eq!(ev, [ReportEvent::Start { who: 2, faction: 1 }]);
                break;
            }
            assert!(t < 200.0);
        }
        assert!((119.9..=120.6).contains(&t), "{t}");
    }

    #[test]
    fn a_reporter_lost_is_told_and_one_place_serves_one_faction_at_a_time() {
        let mut r = Reporters {
            config: Config {
                simultaneous: 1,
                loss_threshold: 1.0,
                goal_priority: 10.0,
            },
            ..Default::default()
        };
        let cs = [cand(1, 1, 0.0, 2.0), cand(7, 2, 0.0, 2.0)];
        let ev = r.update(0.1, |_| true, &cs);
        // One place: the first faction's starts, the second waits.
        assert_eq!(ev, [ReportEvent::Start { who: 1, faction: 1 }]);
        let ev = r.update(0.1, |w| w != 1, &cs);
        assert_eq!(ev[0], ReportEvent::Lost { who: 1 });
        // The place freed, the second faction's goes.
        assert_eq!(ev[1..], [ReportEvent::Start { who: 7, faction: 2 }]);
    }
}
