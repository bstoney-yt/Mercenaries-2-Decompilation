//! How a contract ended over her tries at it: finished first try, finished
//! after dying, or never. The bot may die (so that real faults show), and
//! m2-alpha's autoplay answers the failed contract's fanfare with the
//! game's Retry: up to three tries that end in her death, more where the
//! scripts cancel it themselves (`retry_or_continue` in m2-alpha's
//! `main.rs`). Everything here is read from its log and the exit; the
//! limits are m2-alpha's.

use serde::{Deserialize, Serialize};

use m2_runsum::Summary;

use crate::detect::{Exit, Killed};

/// Whether the contract was finished, and what it took.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HowEnded {
    /// Completed with no death and no cancel before.
    FinishedFirstTry,
    /// Completed, and she died at least once before.
    FinishedAfterDying,
    /// Completed after the scripts cancelled it (a timer up, a target
    /// lost), without a death.
    FinishedAfterCancel,
    /// Played and not completed; [`StoppedBy`] says why.
    NeverFinished,
    /// Not started, or stopped by the night's window before it was done.
    NotJudged,
}

impl HowEnded {
    pub const ALL: [HowEnded; 5] = [
        HowEnded::FinishedFirstTry,
        HowEnded::FinishedAfterDying,
        HowEnded::FinishedAfterCancel,
        HowEnded::NeverFinished,
        HowEnded::NotJudged,
    ];

    /// The name used in JSON.
    pub fn name(self) -> &'static str {
        match self {
            HowEnded::FinishedFirstTry => "finished-first-try",
            HowEnded::FinishedAfterDying => "finished-after-dying",
            HowEnded::FinishedAfterCancel => "finished-after-cancel",
            HowEnded::NeverFinished => "never-finished",
            HowEnded::NotJudged => "not-judged",
        }
    }

    /// The report's words for it.
    pub fn words(self) -> &'static str {
        match self {
            HowEnded::FinishedFirstTry => "finished first try",
            HowEnded::FinishedAfterDying => "finished after dying",
            HowEnded::FinishedAfterCancel => "finished after a script's cancel",
            HowEnded::NeverFinished => "never finished",
            HowEnded::NotJudged => "not judged",
        }
    }
}

/// What ended the play. Where several fit, the first in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StoppedBy {
    /// The contract was completed (whatever came after).
    Completed,
    /// Her deaths used up her tries.
    DeathTries,
    /// The night's window closed.
    WindowClosed,
    /// The wall-clock limit.
    WallLimit,
    /// No log output for too long.
    Hang,
    /// No headway for too long.
    Stuck,
    Panic,
    /// m2-alpha's own error (exit code 1).
    Error,
    /// Any other exit code but 0.
    Crash,
    /// The contract's play time limit (`--mission-seconds`).
    TimeLimit,
    /// It ended before that with none of the above in the log.
    EndedEarly,
    /// Never started.
    NotRun,
}

impl StoppedBy {
    pub const ALL: [StoppedBy; 12] = [
        StoppedBy::Completed,
        StoppedBy::DeathTries,
        StoppedBy::WindowClosed,
        StoppedBy::WallLimit,
        StoppedBy::Hang,
        StoppedBy::Stuck,
        StoppedBy::Panic,
        StoppedBy::Error,
        StoppedBy::Crash,
        StoppedBy::TimeLimit,
        StoppedBy::EndedEarly,
        StoppedBy::NotRun,
    ];

    /// The name used in JSON.
    pub fn name(self) -> &'static str {
        match self {
            StoppedBy::Completed => "completed",
            StoppedBy::DeathTries => "death-tries",
            StoppedBy::WindowClosed => "window-closed",
            StoppedBy::WallLimit => "wall-limit",
            StoppedBy::Hang => "hang",
            StoppedBy::Stuck => "stuck",
            StoppedBy::Panic => "panic",
            StoppedBy::Error => "error",
            StoppedBy::Crash => "crash",
            StoppedBy::TimeLimit => "time-limit",
            StoppedBy::EndedEarly => "ended-early",
            StoppedBy::NotRun => "not-run",
        }
    }
}

/// Her tries at the contract, summed up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tries {
    pub how_ended: HowEnded,
    /// Times she died, whether or not it cancelled the contract.
    pub deaths: usize,
    /// Fanfares answered with Retry, whatever cancelled the contract.
    pub retries: usize,
    pub stopped_by: StoppedBy,
}

impl Tries {
    /// One line for a run's own summary.
    pub fn line(&self) -> String {
        format!(
            "{}: {} deaths, {} retries, stopped by {}",
            self.how_ended.name(),
            self.deaths,
            self.retries,
            self.stopped_by.name()
        )
    }
}

/// What the log says of her deaths and cancels, up to the completion.
#[derive(Debug, Default, PartialEq, Eq)]
struct Counts {
    deaths: usize,
    cancels: usize,
    /// Cancels her death made.
    by_death: usize,
    retries: usize,
    out_of_tries: bool,
}

/// Reads m2-alpha's lines. A cancel is her death's when she died with a
/// script watching for it (`ObjectDeath`, the scripts' `PlayerDied`) and
/// was not back up since; any other is the scripts' own, as a race's timer
/// is.
fn counts(log: &str) -> Counts {
    let mut c = Counts::default();
    let mut dead = false;
    for line in log.lines() {
        if line.starts_with("death: she died (") {
            c.deaths += 1;
            dead = line.contains("a script watches her death: true");
        } else if line.starts_with("death: the scripts revive her")
            || line.starts_with("death: no revive from the scripts in ")
        {
            dead = false;
        } else if line.starts_with("autoplay: contract cancelled (") {
            c.cancels += 1;
            c.by_death += usize::from(std::mem::take(&mut dead));
        } else if line.starts_with("autoplay: she takes Retry") {
            c.retries += 1;
        } else if line.starts_with("autoplay: out of tries: ") {
            c.out_of_tries = true;
        } else if (line.starts_with("autoplay: contract ") && line.contains(" completed after "))
            || (line.starts_with("autoplay: job ") && line.contains(" done after "))
        {
            break;
        }
    }
    c
}

/// How many of the log's cancels her deaths made.
pub fn death_cancels(log: &str) -> usize {
    counts(log).by_death
}

/// Sums up her tries from the log, its summary and the exit.
pub fn judge(log: &str, exit: &Exit, summary: &Summary) -> Tries {
    let c = counts(log);
    let verdict = summary.end.verdict.as_str();
    let stopped_by = if !summary.completed.is_empty() {
        StoppedBy::Completed
    } else if c.out_of_tries {
        StoppedBy::DeathTries
    } else {
        match (exit.killed, exit.code) {
            (Some(Killed::Deadline), _) => StoppedBy::WindowClosed,
            (Some(Killed::Wall), _) => StoppedBy::WallLimit,
            (Some(Killed::Hang), _) => StoppedBy::Hang,
            (Some(Killed::Stuck), _) => StoppedBy::Stuck,
            (_, Some(101)) => StoppedBy::Panic,
            _ if verdict == "panic" => StoppedBy::Panic,
            (_, Some(1)) => StoppedBy::Error,
            (_, Some(code)) if code != 0 => StoppedBy::Crash,
            _ if verdict == "error" => StoppedBy::Error,
            _ if summary.end.time_limit => StoppedBy::TimeLimit,
            _ => StoppedBy::EndedEarly,
        }
    };
    let how_ended = match stopped_by {
        StoppedBy::Completed if c.deaths > 0 => HowEnded::FinishedAfterDying,
        StoppedBy::Completed if c.cancels > 0 => HowEnded::FinishedAfterCancel,
        StoppedBy::Completed => HowEnded::FinishedFirstTry,
        StoppedBy::WindowClosed => HowEnded::NotJudged,
        _ => HowEnded::NeverFinished,
    };
    Tries {
        how_ended,
        deaths: c.deaths,
        retries: c.retries,
        stopped_by,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::{Analysis, Kind, Thresholds, analyse, issue_kinds};
    use crate::night::{Night, Outcome, RunResult, report};

    const DIED: &str = "death: she died (player joined: true; a script watches her death: true)\n";
    const REVIVED: &str =
        "death: the scripts revive her with 100.0 at [1, 2, 3] (the sickbay's RiseFromYourGrave)\n";

    fn play(t: f64) -> String {
        format!("autoplay {t:.1} s: objectives [\"Step at {t:.0}\"]\n")
    }

    /// The `n`th cancel at `t` s, answered with Retry or Continue.
    fn cancel(n: usize, t: f64, retry: bool) -> String {
        let answer = if retry { "Retry" } else { "Continue" };
        format!(
            "autoplay: contract cancelled ({n} so far) after {t:.1} s of play\n\
             autoplay: she takes {answer} on the failed contract's fanfare (HUD call {n}, x)\n"
        )
    }

    fn completed(t: f64) -> String {
        format!(
            "autoplay: contract 1 completed after {t:.1} s of play\nautoplay: {t:.1} s played, 0 hops;\n"
        )
    }

    fn unfinished(t: f64) -> String {
        format!("autoplay: {t:.1} s played, 0 hops; the contract was not completed\n")
    }

    fn clean() -> Exit {
        Exit {
            code: Some(0),
            killed: None,
            wall_seconds: 100.0,
        }
    }

    fn judged(log: &str) -> Analysis {
        analyse(log, &clean(), &Thresholds::default())
    }

    fn tries(how_ended: HowEnded, deaths: usize, retries: usize, stopped_by: StoppedBy) -> Tries {
        Tries {
            how_ended,
            deaths,
            retries,
            stopped_by,
        }
    }

    fn first_try() -> String {
        play(5.0) + &play(60.0) + &completed(100.0)
    }

    fn after_dying() -> String {
        play(5.0) + DIED + &cancel(1, 60.0, true) + &play(70.0) + &completed(200.0)
    }

    fn out_of_tries() -> String {
        let mut s = play(5.0);
        for n in 1..=3 {
            s += DIED;
            s += &cancel(n, n as f64 * 60.0, n < 3);
        }
        s += "autoplay: out of tries: her deaths ended 3 tries at the contract, she stops after 183.0 s of play\n";
        s + &unfinished(183.0)
    }

    #[test]
    fn finished_first_try() {
        let a = judged(&first_try());
        assert!(a.completed);
        assert_eq!(
            a.tries,
            tries(HowEnded::FinishedFirstTry, 0, 0, StoppedBy::Completed)
        );
    }

    #[test]
    fn finished_after_dying_is_still_completed() {
        let a = judged(&after_dying());
        assert!(a.completed);
        assert_eq!(a.failures, vec![]);
        assert_eq!(
            a.tries,
            tries(HowEnded::FinishedAfterDying, 1, 1, StoppedBy::Completed)
        );
        // What comes after the completion is not the contract's.
        assert_eq!(judged(&(after_dying() + DIED)).tries, a.tries);
    }

    #[test]
    fn never_finished_by_tries() {
        let a = judged(&out_of_tries());
        assert!(!a.completed);
        assert_eq!(
            a.tries,
            tries(HowEnded::NeverFinished, 3, 2, StoppedBy::DeathTries)
        );
        assert_eq!(issue_kinds(&a.failures), vec![Kind::ContractCancelled]);
        let detail = &a.failures[0].detail;
        assert!(detail.contains("3 of them by her death"), "{detail}");
    }

    #[test]
    fn never_finished_by_time() {
        let mut log = play(5.0) + DIED + &cancel(1, 60.0, true);
        for t in (100..1500).step_by(100) {
            log += &play(t as f64);
        }
        let a = judged(&(log + &unfinished(1500.0)));
        assert_eq!(
            a.tries,
            tries(HowEnded::NeverFinished, 1, 1, StoppedBy::TimeLimit)
        );
    }

    #[test]
    fn a_timers_cancel_is_no_death() {
        // She lives at every cancel, or was revived before it.
        let mut log = play(5.0);
        for n in 1..=5 {
            log += &cancel(n, n as f64 * 60.0, true);
        }
        assert_eq!(death_cancels(&log), 0);
        let a = judged(&(log + &completed(400.0)));
        assert!(a.completed);
        assert_eq!(
            a.tries,
            tries(HowEnded::FinishedAfterCancel, 0, 5, StoppedBy::Completed)
        );
        let revived = DIED.to_string() + REVIVED + &cancel(1, 60.0, true);
        assert_eq!(death_cancels(&revived), 0);
        // One death makes one cancel, and none where no script heard it.
        let twice = DIED.to_string() + &cancel(1, 60.0, true) + &cancel(2, 90.0, true);
        assert_eq!(death_cancels(&twice), 1);
        let unheard = DIED.replace("death: true", "death: false") + &cancel(1, 60.0, true);
        assert_eq!(death_cancels(&unheard), 0);
        assert_eq!(counts(&unheard).deaths, 1);
    }

    #[test]
    fn a_death_while_invincible_stays_visible_though_she_finishes() {
        let fault =
            "death: FAULT: she died while the scripts hold her invincible (for {\"Fanfare\"})\n";
        let log = after_dying().replace(DIED, &format!("{DIED}{fault}"));
        let a = judged(&log);
        assert!(a.completed);
        assert_eq!(a.tries.how_ended, HowEnded::FinishedAfterDying);
        assert_eq!(issue_kinds(&a.failures), vec![Kind::DiedInvincible]);
        assert!(Kind::DiedInvincible.is_alarm(), "a pass still");
        let text = report(&night(&[("PmcCon001", &log)]), 3000);
        assert!(
            text.contains("- PmcCon001 pass, ALARM died-invincible@5s"),
            "{text}"
        );
    }

    #[test]
    fn the_exit_says_what_stopped_her() {
        let log = play(5.0);
        let stopped = |code, killed| {
            let exit = Exit {
                code,
                killed,
                wall_seconds: 100.0,
            };
            let t = analyse(&log, &exit, &Thresholds::default()).tries;
            (t.how_ended, t.stopped_by)
        };
        let never = HowEnded::NeverFinished;
        assert_eq!(
            stopped(None, Some(Killed::Deadline)),
            (HowEnded::NotJudged, StoppedBy::WindowClosed)
        );
        assert_eq!(
            stopped(None, Some(Killed::Wall)),
            (never, StoppedBy::WallLimit)
        );
        assert_eq!(stopped(None, Some(Killed::Hang)), (never, StoppedBy::Hang));
        assert_eq!(
            stopped(None, Some(Killed::Stuck)),
            (never, StoppedBy::Stuck)
        );
        assert_eq!(stopped(Some(101), None), (never, StoppedBy::Panic));
        assert_eq!(stopped(Some(1), None), (never, StoppedBy::Error));
        assert_eq!(stopped(Some(-5), None), (never, StoppedBy::Crash));
        assert_eq!(stopped(Some(0), None), (never, StoppedBy::EndedEarly));
    }

    /// A night of these logs, each judged as the runner does.
    fn night(runs: &[(&str, &str)]) -> Night {
        let results = runs
            .iter()
            .map(|(id, log)| {
                let a = judged(log);
                let mut r = RunResult::skipped(id, "x");
                r.outcome = if a.completed {
                    Outcome::Pass
                } else {
                    Outcome::Fail
                };
                r.completed = a.completed;
                r.issue_kinds = issue_kinds(&a.failures);
                r.failures = a.failures;
                r.how_ended = Some(a.tries.how_ended);
                r.deaths = a.tries.deaths;
                r.retries = a.tries.retries;
                r.stopped_by = Some(a.tries.stopped_by);
                r
            })
            .collect();
        Night {
            run_id: "20261226-0100Z".into(),
            head: "0123456789abcdef".into(),
            started_unix: 0,
            finished_unix: 3600,
            deadline_unix: None,
            contracts_listed: runs.len(),
            results,
        }
    }

    #[test]
    fn the_report_tells_the_groups_apart() {
        let (first, dying, never) = (first_try(), after_dying(), out_of_tries());
        let n = night(&[
            ("PmcCon001", &first),
            ("PmcCon002", &dying),
            ("PmcCon003", &never),
        ]);
        let text = report(&n, 3000);
        for want in [
            "finished first try 1 | finished after dying 1 | finished after a script's cancel 0 | never finished 1 | not judged 0\n",
            "\nfinished first try: PmcCon001\n",
            "\nfinished after dying: PmcCon002 (died 1x)\n",
            "\nnever finished: PmcCon003 (died 3x)\n",
            "; stopped by death-tries (3 deaths, 2 retries)\n",
        ] {
            assert!(text.contains(want), "{want:?} not in {text}");
        }
    }

    #[test]
    fn a_night_from_before_these_fields_still_reads() {
        let log = first_try();
        let n = night(&[("PmcCon001", &log)]);
        let mut v = serde_json::to_value(&n).unwrap();
        let r = v["results"][0].as_object_mut().unwrap();
        for f in ["how_ended", "deaths", "retries", "stopped_by"] {
            assert!(r.remove(f).is_some(), "{f}");
        }
        let old: Night = serde_json::from_value(v).unwrap();
        assert_eq!(old.results[0].how_ended, None);
        assert!(!report(&old, 3000).contains("finished"));
    }

    #[test]
    fn the_names_are_the_json_ones() {
        for h in HowEnded::ALL {
            assert_eq!(serde_json::to_value(h).unwrap(), h.name());
        }
        for s in StoppedBy::ALL {
            assert_eq!(serde_json::to_value(s).unwrap(), s.name());
        }
    }
}
