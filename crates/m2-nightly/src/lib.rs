//! The nightly autoplay runner: plays every contract of the user's own
//! install with `m2-alpha --mission --autoplay` on the dev VM, one at a
//! time inside an off-hours window, and flags what broke (panics, crashes,
//! hangs, stuck objectives, falls through the world, frame-time cliffs,
//! contracts not completed, and the faults seen in play that only the log
//! tells of: [`alarms`]). Each run writes `result.json` and
//! `summary.txt`; the night writes `night.json` and a `report.md` under
//! 3 KB; `issues` turns the breaks into one GitHub issue each, and
//! `summary` keeps the public results issue the progress site reads.
//!
//! See `docs/nightly-autoplay.md` for how it is run and scheduled.
//!
//! Provenance: the contract list is read from the install's `vz.wad`
//! index (from samples); every detector threshold is a tooling heuristic
//! (invented). Nothing here encodes a game rule.

pub mod alarms;
pub mod batch;
pub mod check;
pub mod contracts;
pub mod detect;
pub mod gpu;
pub mod issues;
pub mod night;
pub mod run;
pub mod sheets;
pub mod summary;
pub mod tries;

#[cfg(test)]
mod alarm_tests;
#[cfg(test)]
mod tests;
