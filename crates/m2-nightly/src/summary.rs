//! The public results summary: one GitHub issue, labelled
//! `nightly-summary`, that keeps every night's counts in a hidden JSON
//! block and a readable table above it. `m2-nightly summary` rewrites it
//! after each night; the progress site (`tools/progress-site/build.py`)
//! reads the block when it builds, and its workflow rebuilds when the issue
//! is edited, so the site follows the nightly with no hand edits.
//!
//! Text only: dates, commit ids, contract ids, failure kinds and counts.
//! No log lines, game text, footage or paths on the VM.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::issues::gh;
use crate::night::{Night, Outcome, short};

pub const LABEL: &str = "nightly-summary";
pub const TITLE: &str = "Nightly autoplay results";
pub const DATA_OPEN: &str = "<!-- nightly-summary-data";
pub const DATA_CLOSE: &str = "-->";
/// Nights kept in full; older ones keep only their counts.
pub const FULL_NIGHTS: usize = 30;
/// GitHub refuses issue bodies over 65,536 characters.
pub const BODY_LIMIT: usize = 60_000;

/// One night, all of its runners' results together.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Entry {
    /// The night's stamp (`20261215-0602Z`), shared by its runners' folders.
    pub night: String,
    /// `2026-12-15`.
    pub date: String,
    /// The commit the exe was built from (10 characters).
    pub head: String,
    /// Contracts in the install.
    pub listed: usize,
    /// Contracts started (pass, fail or stopped by the window).
    pub played: usize,
    pub passed: usize,
    pub failed: usize,
    pub aborted: usize,
    /// The contracts completed (empty once the night is trimmed).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pass: Vec<String>,
    /// Each contract not completed, with its failure kinds (empty once trimmed).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fail: BTreeMap<String, Vec<String>>,
}

/// The whole record kept in the issue.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct History {
    /// Oldest first.
    pub nights: Vec<Entry>,
    /// The night each contract was first completed (never trimmed).
    #[serde(default)]
    pub first_pass: BTreeMap<String, String>,
}

/// `20261215-0602Z-gpu0s` -> `20261215-0602Z`.
pub fn night_stamp(run_id: &str) -> &str {
    &run_id[..run_id.len().min(14)]
}

fn date_of(stamp: &str) -> String {
    if stamp.len() >= 8 && stamp[..8].bytes().all(|b| b.is_ascii_digit()) {
        format!("{}-{}-{}", &stamp[..4], &stamp[4..6], &stamp[6..8])
    } else {
        stamp.to_string()
    }
}

/// The runners' nights grouped by their stamp, one entry each, oldest first.
pub fn entries(nights: &[Night]) -> Vec<Entry> {
    let mut by: BTreeMap<String, Vec<&Night>> = BTreeMap::new();
    for n in nights {
        by.entry(night_stamp(&n.run_id).to_string())
            .or_default()
            .push(n);
    }
    by.into_iter()
        .map(|(stamp, ns)| {
            // A contract is counted once, by its last word: a played
            // outcome beats skipped.
            let mut seen: BTreeMap<&str, (Outcome, Vec<String>)> = BTreeMap::new();
            for n in &ns {
                for r in &n.results {
                    let kinds = r.issue_kinds.iter().map(|k| k.name().to_string()).collect();
                    match seen.get(r.contract.as_str()) {
                        Some((o, _)) if r.outcome == Outcome::Skipped && *o != Outcome::Skipped => {
                        }
                        _ => {
                            seen.insert(&r.contract, (r.outcome, kinds));
                        }
                    }
                }
            }
            let listed_max = ns.iter().map(|n| n.contracts_listed).max().unwrap_or(0);
            let mut e = Entry {
                night: stamp.clone(),
                date: date_of(&stamp),
                head: short(&ns[0].head).to_string(),
                listed: seen.len().max(listed_max),
                ..Entry::default()
            };
            for (id, (o, kinds)) in seen {
                match o {
                    Outcome::Pass => e.pass.push(id.to_string()),
                    Outcome::Fail => {
                        e.fail.insert(id.to_string(), kinds);
                    }
                    Outcome::Aborted => e.aborted += 1,
                    Outcome::Skipped => {}
                }
            }
            e.passed = e.pass.len();
            e.failed = e.fail.len();
            e.played = e.passed + e.failed + e.aborted;
            e
        })
        .collect()
}

impl History {
    /// Puts these nights in (a night already kept is replaced), records
    /// first completions, and trims the oldest nights' lists.
    pub fn add(&mut self, new: Vec<Entry>) {
        for e in new {
            self.nights.retain(|x| x.night != e.night);
            self.nights.push(e);
        }
        self.nights.sort_by(|a, b| a.night.cmp(&b.night));
        let old = std::mem::take(&mut self.first_pass);
        for e in &self.nights {
            for id in &e.pass {
                self.first_pass
                    .entry(id.clone())
                    .or_insert_with(|| e.date.clone());
            }
        }
        self.merge_first(&old);
        self.trim(FULL_NIGHTS);
    }

    fn trim(&mut self, keep: usize) {
        let n = self.nights.len();
        for e in self.nights.iter_mut().take(n.saturating_sub(keep)) {
            e.pass.clear();
            e.fail.clear();
        }
    }

    /// A first completion found before trimming is never lost.
    pub fn merge_first(&mut self, old: &BTreeMap<String, String>) {
        for (id, d) in old {
            let cur = self
                .first_pass
                .entry(id.clone())
                .or_insert_with(|| d.clone());
            if d < cur {
                *cur = d.clone();
            }
        }
    }
}

/// The JSON block of an issue body, if it has one.
pub fn parse(body: &str) -> Option<History> {
    let i = body.find(DATA_OPEN)? + DATA_OPEN.len();
    let rest = &body[i..];
    let j = rest.find(DATA_CLOSE)?;
    serde_json::from_str(rest[..j].trim()).ok()
}

/// The issue body: a readable summary, then the data block.
pub fn body(h: &History) -> String {
    let mut h = h.clone();
    let mut keep = FULL_NIGHTS;
    loop {
        let s = render(&h);
        if s.len() <= BODY_LIMIT || keep == 0 {
            return s;
        }
        keep = keep.saturating_sub(5);
        h.trim(keep);
    }
}

fn render(h: &History) -> String {
    let mut s = String::from(
        "Every night the autoplayer (the project's automated test player) plays the story \
contracts on the dev machine. **These are a bot's results, not playtests:** a contract it \
didn't complete may be the autoplayer's own limit rather than a bug in the game.\n\n\
This issue is rewritten by `m2-nightly summary` after each night (see \
`docs/nightly-autoplay.md`); the progress site reads the data block at the end. \
Breaks are filed as `nightly-autoplay` issues.\n\n",
    );
    if let Some(e) = h.nights.last() {
        s += &format!(
            "## Last night: {} (build `{}`)\n\n**{} of {} played contracts completed** \
({} contracts in the game",
            e.date, e.head, e.passed, e.played, e.listed
        );
        if e.listed > e.played {
            s += &format!(
                ", {} not reached before the window closed",
                e.listed - e.played
            );
        }
        s += ").\n\n";
        s += &format!(
            "Not tested by the bot (timed races and wagers, played by hand; not counted \
as fails): {}\n\n",
            crate::contracts::NOT_BOT_TESTED.join(", ")
        );
        if !e.pass.is_empty() {
            s += &format!("Completed: {}\n\n", e.pass.join(", "));
        }
        let firsts: Vec<&str> = h
            .first_pass
            .iter()
            .filter(|(_, d)| **d == e.date)
            .map(|(id, _)| id.as_str())
            .collect();
        if !firsts.is_empty() {
            s += &format!("Completed for the first time: {}\n\n", firsts.join(", "));
        }
        if !e.fail.is_empty() {
            s += "| Not completed | Why (failure kinds) |\n|---|---|\n";
            for (id, kinds) in &e.fail {
                s += &format!("| {id} | {} |\n", kinds.join(", "));
            }
            s += "\n";
        }
    }
    s += "## Every night\n\n| Night | Build | Completed | Played | In the game |\n|---|---|---|---|---|\n";
    for e in h.nights.iter().rev() {
        s += &format!(
            "| {} | `{}` | {} | {} | {} |\n",
            e.date, e.head, e.passed, e.played, e.listed
        );
    }
    s += &format!(
        "\n{DATA_OPEN}\n{}\n{DATA_CLOSE}\n",
        serde_json::to_string(h).unwrap_or_default()
    );
    s
}

/// The summary issue: (number, body), open or closed.
pub fn fetch(repo: &str) -> anyhow::Result<Option<(u64, String)>> {
    #[derive(Deserialize)]
    struct I {
        number: u64,
        body: String,
    }
    let out = gh(&[
        "issue",
        "list",
        "--repo",
        repo,
        "--label",
        LABEL,
        "--state",
        "all",
        "--limit",
        "10",
        "--json",
        "number,body",
    ])?;
    let mut is: Vec<I> = serde_json::from_str(&out)?;
    is.sort_by_key(|i| i.number);
    Ok(is.into_iter().next().map(|i| (i.number, i.body)))
}

/// Writes the body to the issue (creating it, and the label, the first
/// time). Returns what was done.
pub fn post(repo: &str, existing: Option<u64>, body: &str, tmp: &Path) -> anyhow::Result<String> {
    let f = tmp.join("summary.md");
    std::fs::write(&f, body).with_context(|| f.display().to_string())?;
    let f = f.display().to_string();
    match existing {
        Some(n) => {
            gh(&[
                "issue",
                "edit",
                &n.to_string(),
                "--repo",
                repo,
                "--body-file",
                &f,
            ])?;
            Ok(format!("edited #{n}"))
        }
        None => {
            gh(&[
                "label",
                "create",
                LABEL,
                "--repo",
                repo,
                "--color",
                "0e8a16",
                "--description",
                "The nightly autoplay's results, read by the progress site",
                "--force",
            ])?;
            let url = gh(&[
                "issue",
                "create",
                "--repo",
                repo,
                "--title",
                TITLE,
                "--label",
                LABEL,
                "--body-file",
                &f,
            ])?;
            Ok(format!("created {}", url.trim()))
        }
    }
}
