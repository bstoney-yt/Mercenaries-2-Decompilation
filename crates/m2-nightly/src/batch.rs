//! `m2-nightly pr-batch`: one runner job checks its own pull request and
//! the other pull requests waiting for a game check, from one build.
//!
//! The job that starts first leads. It merges the waiting PRs' heads into
//! its own checkout (each that merges cleanly), builds m2-alpha once, and
//! runs every PR's checks: the ones that draw one after another under one
//! hold of a GPU slot, the `gpu: none` ones beside them
//! ([`check::run_many`]). A PR whose checks all pass gets its comment and
//! a `done` file; when its own job starts later it finds that file and
//! ends at once, with no build. A PR with a failed check is left to its
//! own job, which checks it alone (the leader runs its own failed checks
//! again alone, from a build of its head only), so a failure is always
//! reported from the PR's own head.
//!
//! Two files per PR and head, in `<out root>\batch\`:
//! - `claim-<pr>-<head>.lock`: held (as the GPU lock is, by a living
//!   process) by the job checking that head, its own or a leader's. A job
//!   whose PR is claimed waits for the claim.
//! - `done-<pr>-<head>.md`: the PASS report a leader posted for it.
//!
//! Only PRs of this repository with the `game-check` label are gathered,
//! and none whose checks play a whole contract: those are long, and would
//! hold the others' verdicts back.
//!
//! Provenance: tooling only (invented); nothing here encodes a game rule.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, bail};

use crate::check::{self, Env, GpuWait, Headless, Item, Outcome, Spec, Verdict};
use crate::gpu;

/// A pull request, as far as a batch needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pr {
    pub number: u64,
    /// The head commit.
    pub head: String,
    /// The repository the head is in (`owner/name`).
    pub from: String,
    pub labels: Vec<String>,
    pub body: String,
}

/// One PR of GitHub's `pulls` API (a list entry or a single PR).
pub fn parse_pr(v: &serde_json::Value) -> Option<Pr> {
    Some(Pr {
        number: v["number"].as_u64()?,
        head: v["head"]["sha"].as_str()?.to_string(),
        from: v["head"]["repo"]["full_name"]
            .as_str()
            .unwrap_or("")
            .to_string(),
        labels: v["labels"]
            .as_array()
            .map(|l| {
                l.iter()
                    .filter_map(|x| x["name"].as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        body: v["body"].as_str().unwrap_or("").to_string(),
    })
}

/// A page of GitHub's `pulls` list.
pub fn parse_prs(json: &str) -> Vec<Pr> {
    serde_json::from_str::<Vec<serde_json::Value>>(json)
        .map(|l| l.iter().filter_map(parse_pr).collect())
        .unwrap_or_default()
}

/// What a batch may gather.
#[derive(Debug, Clone, PartialEq)]
pub struct Limits {
    /// The label a PR must carry.
    pub label: String,
    /// PRs beside the leader's, at most.
    pub max_others: usize,
    /// The others' checks that draw, summed by their `minutes:`, at most
    /// (they run one after another on the leader's GPU).
    pub gpu_minutes: f64,
}

/// A PR's checks, if another PR's job may run them in its batch; else why
/// not.
pub fn gatherable(pr: &Pr, repo: &str, limits: &Limits) -> Result<Vec<Spec>, String> {
    if !pr.from.eq_ignore_ascii_case(repo) {
        return Err("its branch is in another repository".into());
    }
    if !pr.labels.iter().any(|l| l == &limits.label) {
        return Err(format!("no `{}` label", limits.label));
    }
    let specs = check::parse_specs(&pr.body)?;
    if specs.is_empty() {
        return Err("no check block".into());
    }
    if specs.iter().any(Spec::is_contract) {
        return Err("it plays a whole contract".into());
    }
    Ok(specs)
}

/// The minutes of `specs` that hold a GPU.
pub fn gpu_minutes(specs: &[Spec]) -> f64 {
    specs
        .iter()
        .filter(|s| !s.headless)
        .map(|s| s.minutes)
        .sum()
}

/// The PRs to try for a batch, in the order tried (lowest number first,
/// so the longest waiting): the gatherable ones other than the leader's.
/// Claims, earlier verdicts, the GPU minutes left and merging are checked
/// after this, PR by PR.
pub fn candidates(lead: u64, open: &[Pr], repo: &str, limits: &Limits) -> Vec<(Pr, Vec<Spec>)> {
    let mut prs: Vec<&Pr> = open.iter().filter(|p| p.number != lead).collect();
    prs.sort_by_key(|p| p.number);
    prs.into_iter()
        .filter_map(|p| Some((p.clone(), gatherable(p, repo, limits).ok()?)))
        .collect()
}

/// A PR's place in the batch folder: its claim and its done file.
pub fn claim_path(dir: &Path, pr: u64, head: &str) -> PathBuf {
    dir.join(format!("claim-{pr}-{}.lock", short(head)))
}

pub fn done_path(dir: &Path, pr: u64, head: &str) -> PathBuf {
    dir.join(format!("done-{pr}-{head}.md"))
}

fn short(head: &str) -> &str {
    &head[..head.len().min(8)]
}

/// The verdict for a member of a batch from its checks' outcomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sum {
    Pass,
    Fail,
    /// None failed, but one was not run (a GPU stayed busy).
    NotRun,
}

pub fn sum(outcomes: &[Option<Outcome>]) -> Sum {
    if outcomes
        .iter()
        .flatten()
        .any(|o| o.verdict == Verdict::Fail)
    {
        Sum::Fail
    } else if outcomes.iter().any(Option::is_none) || outcomes.is_empty() {
        Sum::NotRun
    } else {
        Sum::Pass
    }
}

/// The note on a report made from a shared build.
pub fn shared_note(own: u64, members: &[u64]) -> Option<String> {
    let others: Vec<String> = members
        .iter()
        .filter(|&&n| n != own)
        .map(|n| format!("#{n}"))
        .collect();
    (!others.is_empty()).then(|| {
        format!(
            "Checked from one build of this PR's head merged with {}.",
            others.join(", ")
        )
    })
}

// ---- the job ---------------------------------------------------------------------

/// What `pr-batch` is given.
#[derive(Debug, Clone)]
pub struct Config {
    /// `owner/name`.
    pub repo: String,
    pub pr: u64,
    /// The commit checked out in `src` (the PR's head).
    pub head: String,
    /// The PR's body, when the caller has read it (else it is fetched).
    pub body: Option<String>,
    /// A checkout of `head`, with `origin` the repository.
    pub src: PathBuf,
    /// Cargo's target dir for the build.
    pub target_dir: PathBuf,
    /// The checks' root folder: `<root>\gc-<pr>-<head>\<name>\`.
    pub out_root: PathBuf,
    pub install: PathBuf,
    pub hide: Vec<PathBuf>,
    pub wait: GpuWait,
    pub headless: Headless,
    pub limits: Limits,
    /// Post the comments (else only write the reports).
    pub post: bool,
    /// Seconds a job waits for a leader that holds its PR's claim.
    pub claim_wait_seconds: u64,
    /// Stop once the batch is gathered and say who is in it: nothing is
    /// built, run or posted, and the checkout is put back.
    pub plan_only: bool,
}

struct Member {
    pr: u64,
    head: String,
    specs: Vec<Spec>,
    /// Held until the member's verdict is written.
    _claim: gpu::Lock,
}

fn run_in(dir: &Path, program: &str, args: &[&str]) -> anyhow::Result<String> {
    let o = Command::new(program)
        .args(args)
        .current_dir(dir)
        .output()
        .with_context(|| format!("running {program}"))?;
    if !o.status.success() {
        bail!(
            "{program} {}: {}",
            args.first().copied().unwrap_or(""),
            String::from_utf8_lossy(&o.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// Merges `pr`'s head into the checkout, or says why not (and leaves the
/// checkout as it was).
fn merge_in(src: &Path, pr: &Pr) -> Result<(), String> {
    let refspec = format!("pull/{}/head", pr.number);
    run_in(
        src,
        "git",
        &["fetch", "--no-tags", "-q", "origin", &refspec],
    )
    .map_err(|e| format!("{e:#}"))?;
    let got = run_in(src, "git", &["rev-parse", "FETCH_HEAD"]).map_err(|e| format!("{e:#}"))?;
    if got != pr.head {
        return Err("its head moved".into());
    }
    let merged = run_in(
        src,
        "git",
        &[
            "-c",
            "user.name=game-check",
            "-c",
            "user.email=game-check@localhost",
            "merge",
            "--no-ff",
            "--no-edit",
            "-q",
            &pr.head,
        ],
    );
    if merged.is_err() {
        let _ = run_in(src, "git", &["merge", "--abort"]);
        return Err("it does not merge cleanly with the others".into());
    }
    Ok(())
}

/// Builds m2-alpha from the checkout; the job's log gets cargo's output.
fn build(cfg: &Config, noop: bool) -> bool {
    let mut cmd = Command::new("cargo");
    cmd.args(["build", "--release", "-p", "m2-alpha"]);
    if noop {
        // wgpu's no-GPU backend, for the `gpu: none` checks.
        cmd.args(["--features", "noop"]);
    }
    cmd.current_dir(&cfg.src)
        .env("CARGO_TARGET_DIR", &cfg.target_dir);
    eprintln!(
        "pr-batch: building m2-alpha{}",
        if noop { " (with noop)" } else { "" }
    );
    cmd.status().is_ok_and(|s| s.success())
}

fn alpha_exe(cfg: &Config) -> PathBuf {
    cfg.target_dir
        .join("release")
        .join(format!("m2-alpha{}", std::env::consts::EXE_SUFFIX))
}

fn out_dir(cfg: &Config, pr: u64, head: &str) -> PathBuf {
    cfg.out_root.join(format!("gc-{pr}-{}", short(head)))
}

/// Writes a member's report (and posts it); returns the report.
fn deliver(
    cfg: &Config,
    pr: u64,
    head: &str,
    specs: &[Spec],
    outcomes: &[Option<Outcome>],
    notes: &[String],
) -> anyhow::Result<String> {
    let dir = out_dir(cfg, pr, head);
    std::fs::create_dir_all(&dir)?;
    let ran: Vec<Outcome> = outcomes.iter().flatten().cloned().collect();
    let not_run: Vec<String> = specs
        .iter()
        .zip(outcomes)
        .filter(|(_, o)| o.is_none())
        .map(|(s, _)| s.name.clone())
        .collect();
    let rep = check::report_full(head, &ran, &not_run, notes, &dir.display().to_string());
    let file = dir.join("report.md");
    std::fs::write(&file, &rep)?;
    println!("#{pr}:\n{rep}");
    if cfg.post {
        match check::post(&cfg.repo, pr, &file) {
            Ok(m) => eprintln!("pr-batch: {m} on #{pr}"),
            Err(e) => eprintln!("pr-batch: could not post the comment on #{pr}: {e:#}"),
        }
    }
    Ok(rep)
}

/// Removes claim and done files older than two weeks.
fn prune(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age.as_secs() > 14 * 24 * 3600);
        if old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn items(cfg: &Config, exe: &Path, headless_exe: &Path, members: &[Member]) -> Vec<Item> {
    let mut all = Vec::new();
    for m in members {
        let env = Env {
            exe: exe.to_path_buf(),
            install: cfg.install.clone(),
            out: out_dir(cfg, m.pr, &m.head),
            hide: cfg.hide.clone(),
            poll: std::time::Duration::from_secs(1),
            gpu_args: Vec::new(),
            headless_exe: headless_exe.to_path_buf(),
        };
        for s in &m.specs {
            all.push(Item {
                env: env.clone(),
                spec: s.clone(),
                label: format!("#{} {}", m.pr, s.name),
            });
        }
    }
    all
}

/// Builds the checkout and runs the members' checks; `None` when the
/// build fails.
fn build_and_run(cfg: &Config, members: &[Member]) -> anyhow::Result<Option<check::Ran>> {
    let noop = members.iter().any(|m| m.specs.iter().any(|s| s.headless));
    if !build(cfg, noop) {
        return Ok(None);
    }
    let exe = alpha_exe(cfg);
    let headless_exe = if noop {
        check::headless_copy(&exe).with_context(|| format!("copying {}", exe.display()))?
    } else {
        exe.clone()
    };
    let purpose = format!("pr-check #{} {}", cfg.pr, short(&cfg.head));
    Ok(Some(check::run_many(
        &items(cfg, &exe, &headless_exe, members),
        &cfg.wait,
        &cfg.headless,
        &purpose,
    )))
}

/// The whole job; the exit code is the leader's: 0 pass, 1 fail, 3 not
/// run.
pub fn run(cfg: &Config) -> anyhow::Result<u8> {
    let dir = cfg.out_root.join("batch");
    std::fs::create_dir_all(&dir)?;
    prune(&dir);

    // This PR's claim: a leader may hold it, and then has its verdict soon.
    let t0 = std::time::Instant::now();
    let mut said = false;
    let own_claim = loop {
        match gpu::try_lock(
            &claim_path(&dir, cfg.pr, &cfg.head),
            &format!("pr-batch #{}", cfg.pr),
            cfg.wait.stale_seconds,
        )? {
            Ok(lock) => break lock,
            Err(o) => {
                if !said {
                    eprintln!(
                        "pr-batch: waiting: this head is being checked by {}",
                        o.purpose
                    );
                    said = true;
                }
                if t0.elapsed().as_secs() >= cfg.claim_wait_seconds {
                    bail!("this head stayed claimed by {}", o.purpose);
                }
                std::thread::sleep(cfg.wait.poll);
            }
        }
    };
    let done = done_path(&dir, cfg.pr, &cfg.head);
    if let Ok(rep) = std::fs::read_to_string(&done) {
        eprintln!(
            "pr-batch: #{} passed at {} in another PR's batch ({}): nothing to run",
            cfg.pr,
            short(&cfg.head),
            done.display()
        );
        println!("{rep}");
        return Ok(0);
    }

    let body = match &cfg.body {
        Some(b) => b.clone(),
        None => {
            let v: serde_json::Value = serde_json::from_str(&check::gh(&[
                "api",
                &format!("repos/{}/pulls/{}", cfg.repo, cfg.pr),
            ])?)?;
            parse_pr(&v).context("reading the PR")?.body
        }
    };
    let lead_specs = match check::parse_specs(&body) {
        Ok(s) if !s.is_empty() => s,
        other => {
            let note = match other {
                Err(e) => format!("The `game-check` block is not valid: {e}."),
                Ok(_) => "No `game-check` block in the PR body; see docs/game-check.md.".into(),
            };
            deliver(cfg, cfg.pr, &cfg.head, &[], &[], &[note])?;
            return Ok(1);
        }
    };

    let mut members = vec![Member {
        pr: cfg.pr,
        head: cfg.head.clone(),
        specs: lead_specs.clone(),
        _claim: own_claim,
    }];
    // The others waiting, unless this PR's own checks are long ones.
    if cfg.limits.max_others > 0 && !lead_specs.iter().any(Spec::is_contract) {
        match gather(cfg, &dir, &mut members) {
            Ok(()) => {}
            Err(e) => eprintln!("pr-batch: checking this PR alone: {e:#}"),
        }
    }
    let numbers: Vec<u64> = members.iter().map(|m| m.pr).collect();
    if numbers.len() > 1 {
        eprintln!("pr-batch: one build for {numbers:?}");
    }
    if cfg.plan_only {
        for m in &members {
            let names: Vec<&str> = m.specs.iter().map(|s| s.name.as_str()).collect();
            println!("#{} at {}: {}", m.pr, short(&m.head), names.join(", "));
        }
        if members.len() > 1 {
            alone(cfg, &mut members)?;
        }
        return Ok(0);
    }

    let mut ran = build_and_run(cfg, &members)?;
    if ran.is_none() && members.len() > 1 {
        eprintln!(
            "pr-batch: the shared build failed: checking #{} alone",
            cfg.pr
        );
        alone(cfg, &mut members)?;
        ran = build_and_run(cfg, &members)?;
    }
    let Some(ran) = ran else {
        let note = "The build failed (`cargo build --release -p m2-alpha`): nothing was run.";
        deliver(cfg, cfg.pr, &cfg.head, &[], &[], &[note.to_string()])?;
        return Ok(1);
    };
    let numbers: Vec<u64> = members.iter().map(|m| m.pr).collect();

    // Each member's share of the outcomes, in the order they were queued.
    let mut at = 0;
    let mut lead: Vec<Option<Outcome>> = Vec::new();
    for m in &members {
        let mine = &ran.outcomes[at..at + m.specs.len()];
        at += m.specs.len();
        if m.pr == cfg.pr {
            lead = mine.to_vec();
            continue;
        }
        // Another PR: a pass is its verdict; anything else is left to its
        // own job, which checks its head alone.
        if sum(mine) == Sum::Pass {
            let notes: Vec<String> = shared_note(m.pr, &numbers).into_iter().collect();
            let rep = deliver(cfg, m.pr, &m.head, &m.specs, mine, &notes)?;
            std::fs::write(done_path(&dir, m.pr, &m.head), rep)?;
        } else {
            eprintln!(
                "pr-batch: #{} did not pass in the shared build: left to its own job",
                m.pr
            );
        }
    }

    let mut notes: Vec<String> = Vec::new();
    notes.extend(check::contract_note(&lead_specs));
    let failed: Vec<usize> = (0..lead.len())
        .filter(|&i| lead[i].as_ref().is_some_and(|o| o.verdict == Verdict::Fail))
        .collect();
    if !failed.is_empty() && members.len() > 1 {
        // A failure in a shared build may be another PR's: run the failed
        // checks again from this head alone.
        let names: Vec<String> = failed
            .iter()
            .map(|&i| format!("`{}`", lead_specs[i].name))
            .collect();
        eprintln!(
            "pr-batch: {} failed in the shared build: again alone",
            names.join(", ")
        );
        alone(cfg, &mut members)?;
        members[0].specs = failed.iter().map(|&i| lead_specs[i].clone()).collect();
        match build_and_run(cfg, &members)? {
            None => {
                notes.push(format!(
                    "{} failed in a build shared with {}, and this PR's head alone did not build.",
                    names.join(", "),
                    others(cfg.pr, &numbers)
                ));
            }
            Some(again) => {
                for (&i, o) in failed.iter().zip(again.outcomes) {
                    lead[i] = o;
                }
                notes.extend(again.notes);
                notes.push(format!(
                    "{} failed in a build shared with {} and ran again from this PR's head \
                     alone: that run is the one below. The other checks ran in the shared build.",
                    names.join(", "),
                    others(cfg.pr, &numbers)
                ));
            }
        }
    } else {
        notes.extend(shared_note(cfg.pr, &numbers));
    }
    notes.extend(ran.notes);
    deliver(cfg, cfg.pr, &cfg.head, &lead_specs, &lead, &notes)?;
    Ok(match sum(&lead) {
        Sum::Pass => 0,
        Sum::Fail => 1,
        Sum::NotRun => 3,
    })
}

fn others(own: u64, members: &[u64]) -> String {
    members
        .iter()
        .filter(|&&n| n != own)
        .map(|n| format!("#{n}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Puts the checkout back at the leader's head and drops the others (and
/// their claims).
fn alone(cfg: &Config, members: &mut Vec<Member>) -> anyhow::Result<()> {
    run_in(
        &cfg.src,
        "git",
        &["checkout", "-q", "-f", "--detach", &cfg.head],
    )?;
    members.truncate(1);
    Ok(())
}

/// Claims and merges in the waiting PRs that can share this build.
fn gather(cfg: &Config, dir: &Path, members: &mut Vec<Member>) -> anyhow::Result<()> {
    // Only onto the leader's head as given: a checkout left elsewhere (or
    // in the middle of a merge) by a stopped job is not built on.
    let _ = run_in(&cfg.src, "git", &["merge", "--abort"]);
    let at = run_in(&cfg.src, "git", &["rev-parse", "HEAD"])?;
    if at != cfg.head {
        bail!("the checkout is at {}, not this PR's head", short(&at));
    }
    let mut open = Vec::new();
    for page in 1..=5 {
        let path = format!(
            "repos/{}/pulls?state=open&per_page=100&page={page}",
            cfg.repo
        );
        let got = parse_prs(&check::gh(&["api", &path])?);
        let n = got.len();
        open.extend(got);
        if n < 100 {
            break;
        }
    }
    let mut left = cfg.limits.gpu_minutes;
    for (pr, specs) in candidates(cfg.pr, &open, &cfg.repo, &cfg.limits) {
        if members.len() > cfg.limits.max_others {
            break;
        }
        let minutes = gpu_minutes(&specs);
        if minutes > left || done_path(dir, pr.number, &pr.head).exists() {
            continue;
        }
        // A verdict already posted for this head (its own run's): nothing
        // is waiting.
        match check::find_comment(&cfg.repo, pr.number) {
            Ok(Some((_, body))) if check::comment_is_for(&body, &pr.head) => continue,
            Ok(_) => {}
            Err(e) => {
                eprintln!("pr-batch: #{} left out: {e:#}", pr.number);
                continue;
            }
        }
        let Ok(claim) = gpu::try_lock(
            &claim_path(dir, pr.number, &pr.head),
            &format!("pr-batch #{}", cfg.pr),
            cfg.wait.stale_seconds,
        )?
        else {
            continue;
        };
        match merge_in(&cfg.src, &pr) {
            Ok(()) => {
                eprintln!("pr-batch: #{} joins at {}", pr.number, short(&pr.head));
                left -= minutes;
                members.push(Member {
                    pr: pr.number,
                    head: pr.head,
                    specs,
                    _claim: claim,
                });
            }
            Err(why) => eprintln!("pr-batch: #{} left out: {why}", pr.number),
        }
    }
    Ok(())
}
