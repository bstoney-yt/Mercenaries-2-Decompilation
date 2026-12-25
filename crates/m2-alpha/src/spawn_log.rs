//! What each spawner asked for, what was made for it and why nothing is
//! out: one line a spawner when that changes, and a line for them all.
//! The port's own, for reading play tests (2026-12-24: a log that never
//! said how many were asked for could not say why a place stood empty).

use std::collections::HashMap;

/// Seconds between two reports.
const EVERY: f32 = 10.0;

/// One spawner's tally.
#[derive(Clone, Debug, Default, PartialEq)]
struct Row {
    name: String,
    /// How many the data has it keep out at once.
    wants: u32,
    /// How many it has asked for, and how many came into play.
    asked: u32,
    made: u32,
    why: &'static str,
    /// The tally as last reported.
    said: Option<(u32, u32, &'static str)>,
}

/// The spawners' tallies ([`Self::report`]).
#[derive(Debug, Default)]
pub struct SpawnLog {
    rows: HashMap<u32, Row>,
    since: f32,
}

impl SpawnLog {
    /// Spawner `id`, called `name`, is looked at: `why` is where it
    /// stands. `wants` is how many it keeps out.
    pub fn stands(&mut self, id: u32, name: &str, wants: u32, why: &'static str) {
        let row = self.rows.entry(id).or_default();
        if row.name.is_empty() {
            row.name = name.to_owned();
        }
        (row.wants, row.why) = (wants, why);
    }

    /// Spawner `id` asked for `n` more.
    pub fn asked(&mut self, id: u32, n: u32) {
        self.rows.entry(id).or_default().asked += n;
    }

    /// One of spawner `id`'s came into play.
    pub fn made(&mut self, id: u32) {
        self.rows.entry(id).or_default().made += 1;
    }

    /// Where spawner `id` stands.
    pub fn why(&self, id: u32) -> Option<&'static str> {
        self.rows.get(&id).map(|r| r.why)
    }

    /// (asked for, made, why) of spawner `id`.
    #[cfg(test)]
    pub fn of(&self, id: u32) -> Option<(u32, u32, &'static str)> {
        self.rows.get(&id).map(|r| (r.asked, r.made, r.why))
    }

    /// A load begins: each spawner is reported once more at the next
    /// report, changed or not. The nightly's `traffic-no-room` alarm
    /// (crates/m2-nightly/src/alarms.rs) times each afresh from the load's
    /// line, so one still without room has to say so again.
    pub fn tell_again(&mut self) {
        for row in self.rows.values_mut() {
            row.said = None;
        }
    }

    /// The lines due after `dt` more seconds: a line for each spawner
    /// whose tally changed since the last, by id, then one for them all.
    /// `what` heads each.
    pub fn report(&mut self, what: &str, dt: f32) -> Vec<String> {
        self.since += dt;
        if self.since < EVERY {
            return Vec::new();
        }
        self.since = 0.0;
        let mut changed: Vec<(&u32, &mut Row)> = self
            .rows
            .iter_mut()
            .filter(|(_, r)| r.said != Some((r.asked, r.made, r.why)))
            .collect();
        if changed.is_empty() {
            return Vec::new();
        }
        changed.sort_by_key(|(id, _)| **id);
        let mut lines: Vec<String> = changed
            .into_iter()
            .map(|(id, r)| {
                r.said = Some((r.asked, r.made, r.why));
                format!(
                    "spawner {what} {id:#x} ({}): keeps {}, asked for {}, made {}: {}",
                    r.name, r.wants, r.asked, r.made, r.why
                )
            })
            .collect();
        let mut whys: HashMap<&'static str, usize> = HashMap::new();
        let (mut asked, mut made) = (0, 0);
        for r in self.rows.values() {
            *whys.entry(r.why).or_default() += 1;
            asked += r.asked;
            made += r.made;
        }
        let mut whys: Vec<_> = whys.into_iter().collect();
        whys.sort_by_key(|&(why, n)| (std::cmp::Reverse(n), why));
        let whys: Vec<String> = whys.iter().map(|(why, n)| format!("{n} {why}")).collect();
        lines.push(format!(
            "spawners {what}: {} seen, asked for {asked}, made {made}; {}",
            self.rows.len(),
            whys.join(", ")
        ));
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spawner_is_reported_when_its_tally_changes() {
        let mut log = SpawnLog::default();
        log.stands(0x10, "Roadblock", 1, "no room");
        assert!(log.report("vehicle", 1.0).is_empty(), "not due");
        assert_eq!(
            log.report("vehicle", EVERY),
            [
                "spawner vehicle 0x10 (Roadblock): keeps 1, asked for 0, made 0: no room",
                "spawners vehicle: 1 seen, asked for 0, made 0; 1 no room"
            ]
        );
        assert!(log.report("vehicle", EVERY).is_empty(), "nothing new");
        log.asked(0x10, 1);
        log.made(0x10);
        log.stands(0x10, "Roadblock", 1, "out");
        assert_eq!(
            log.report("vehicle", EVERY)[0],
            "spawner vehicle 0x10 (Roadblock): keeps 1, asked for 1, made 1: out"
        );
        // A load: told again as it stands, once.
        log.tell_again();
        assert_eq!(
            log.report("vehicle", EVERY)[0],
            "spawner vehicle 0x10 (Roadblock): keeps 1, asked for 1, made 1: out"
        );
        assert!(log.report("vehicle", EVERY).is_empty(), "once");
    }
}
