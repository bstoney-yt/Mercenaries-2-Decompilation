//! `m2-nightly`: the nightly autoplay runner (see the library docs and
//! `docs/nightly-autoplay.md`).

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, bail};

use m2_nightly::batch;
use m2_nightly::check;
use m2_nightly::contracts;
use m2_nightly::detect::{Exit, Killed, Thresholds, analyse, issue_kinds};
use m2_nightly::gpu::{self, BUSY_PREFIXES, now_unix};
use m2_nightly::issues;
use m2_nightly::night::{Night, report, utc_stamp};
use m2_nightly::run::{NightConfig, read_state, run_night};
use m2_nightly::summary;

const USAGE: &str = "\
m2-nightly contracts --install <dir> [--jobs]
    list the contracts (and jobs) in the install's data\\vz.wad, story order
m2-nightly run --exe <m2-alpha.exe> --install <dir> --out <root> [options]
    play each contract by autoplay, one at a time; writes <root>/<run id>/
    --only A,B,..          these contracts, in this order (else every one,
                           least recently played first, from <root>/last-played.json)
    --jobs                 the jobs too
    --deadline-unix <t>    the window's end: the run then playing is stopped
    --max-minutes <m>      ...or this long from now
    --run-id <name>        the night's folder (default: UTC YYYYMMDD-HHMMZ)
    --head <sha>           the commit the exe was built from
    --mission-seconds <s>  autoplay's play limit (default 1500)
    --wall-seconds <s>     each run's wall limit (default 2700)
    --stuck-seconds <s>    no objective change this long is stuck (default 600)
    --hang-seconds <s>     no log output this long is a hang (default 300)
    --floor-y <m>          heights under this are under the world (default -150)
    --tick-ms <ms>         pace ms a tick over this is slow (default 50)
    --fps-floor <fps>      pace fps under this is slow (default 15)
    --slow-lines <n>       slow pace lines in a row for a cliff (default 3)
    --lock <path>          GPU lock file (default C:\\Claude\\scratch\\gpu.lock on Windows, else
                           gpu.lock in the temporary folder); with more than one
                           GPU it is the legacy slot's, the others' are gpu<n>.lock beside it
    --gpus <n>             GPU slots (default %M2_GPU_SLOTS%, else nvidia-smi's GPUs, else 1)
    --legacy-slot <n>      the GPU the game picks without --gpu (default %M2_GPU_LEGACY_SLOT%,
                           else the one with the display)
    --slot <n>             play on this GPU slot only (default: the legacy one if free, else any)
    --busy <a,b|none>      process-name prefixes holding the GPU (default m2-alpha,xenia)
    --free-checks <n>      free GPU checks in a row before starting (default 3)
    --gpu-poll <s>         seconds between GPU checks (default 60)
    --keep-pictures        keep the pictures of passing runs too
    --exe-prefix <arg>     an argument before m2-alpha's own (repeatable; tests)
m2-nightly analyse <run.err> [--exit-code <n>] [--killed wall|hang|stuck|deadline] [--json]
    run the detectors over a log
m2-nightly report <night.json>
    print the night's short report
m2-nightly pr-check --body <pr-body.md> --exe <m2-alpha.exe> --out <dir> --head <sha> [options]
    run the PR body's game-check blocks: the ones that draw one after another under a GPU
    slot's lock, the `gpu: none` ones beside them with no GPU; exit 0 pass, 1 fail, 3 not run
    --install <dir>        the install (default %M2_INSTALL%, else the VM's)
    --report <file>        write the PR comment here (default <out>\report.md)
    --post <owner/name#n>  post or update the PR's game-check comment
    --hide <path>          a path to hide in posted lines (repeatable)
    --wait-minutes <m>     give up waiting for the GPU after this (default 240)
    --quiet <HH:MM-HH:MM>  local hours no run may touch (default 01:00-07:00; none)
    --utc-offset-minutes <m>  the clock's offset (default: the machine's)
    --lock, --busy, --gpu-poll <s>, --gpus, --legacy-slot  as for run (gpu-poll default 30)
    --headless-jobs <n>    `gpu: none` checks at once, across the machine (default 4)
    --headless-exe <exe>   the exe for them (default: a copy of --exe named m2-headless,
                           which must be built with m2-alpha's noop feature)
    With more than one GPU it takes any free GPU slot (not the legacy one when the
    run would reach the quiet window: the nightly holds that) and runs m2-alpha with --gpu <slot>
m2-nightly pr-batch --repo <owner/name> --pr <n> --head <sha> --src <checkout> --target-dir <dir>
        --out-root <dir> [options]
    the runner's job: build the checkout (the PR's head, with the heads of the other waiting
    game-check PRs that merge cleanly), run every PR's checks from that one build, and
    post each PR's comment; a PR that passed in another's batch ends here at once.
    Exit 0 pass, 1 fail, 3 not run (this PR's)
    --body <pr-body.md>    this PR's body (default: read from GitHub)
    --no-post              write the reports only
    --plan                 gather the batch, say who is in it, and stop (nothing built or run)
    --max-others <n>       other PRs in one build, at most (default 4; 0: this PR alone)
    --batch-gpu-minutes <m>  the others' checks that draw, by their minutes:, at most (default 60)
    --label <name>         the label a gathered PR carries (default game-check)
    --install, --hide, --wait-minutes, --quiet, --utc-offset-minutes, --lock, --busy,
    --gpu-poll, --gpus, --legacy-slot, --headless-jobs  as for pr-check
m2-nightly issues --night <night.json> --repo <owner/name> [--known-bugs 698] [--dry-run] [--offline]
    open or update one issue per break, and the index comment on the known-bugs issue
m2-nightly summary --night <night.json> [--night ..] --repo <owner/name> [--dry-run] [--offline]
    add the nights (one runner's or several, grouped by their stamp) to the public
    results issue the progress site reads; --dry-run prints the new body instead";

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(e) => {
            eprintln!("m2-nightly: {e:#}");
            ExitCode::from(2)
        }
    }
}

struct Args(std::vec::IntoIter<String>);

impl Args {
    fn value(&mut self, name: &str) -> anyhow::Result<String> {
        self.0
            .next()
            .with_context(|| format!("{name} expects a value"))
    }
    fn num<T: std::str::FromStr>(&mut self, name: &str) -> anyhow::Result<T> {
        let v = self.value(name)?;
        v.parse()
            .ok()
            .with_context(|| format!("{name}: not a number: {v}"))
    }
}

fn list(v: &str) -> Vec<String> {
    v.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn run() -> anyhow::Result<ExitCode> {
    let mut all: Vec<String> = std::env::args().skip(1).collect();
    if all.is_empty() || all[0] == "-h" || all[0] == "--help" {
        println!("{USAGE}");
        return Ok(ExitCode::SUCCESS);
    }
    let cmd = all.remove(0);
    let mut a = Args(all.into_iter());
    match cmd.as_str() {
        "contracts" => {
            let (mut install, mut jobs) = (None, false);
            while let Some(x) = a.0.next() {
                match x.as_str() {
                    "--install" => install = Some(PathBuf::from(a.value(&x)?)),
                    "--jobs" => jobs = true,
                    _ => bail!("unknown option {x}\n{USAGE}"),
                }
            }
            let install = install.context("--install is needed")?;
            let ids = contracts::from_install(&install, jobs)?;
            for id in &ids {
                println!("{id}");
            }
            eprintln!("{} found", ids.len());
            Ok(ExitCode::SUCCESS)
        }
        "run" => run_cmd(a),
        "pr-check" => pr_check_cmd(a),
        "pr-batch" => pr_batch_cmd(a),
        "analyse" | "analyze" => {
            let mut path = None;
            let mut exit = Exit::default();
            let mut json = false;
            let mut th = Thresholds::default();
            while let Some(x) = a.0.next() {
                match x.as_str() {
                    "--exit-code" => exit.code = Some(a.num(&x)?),
                    "--killed" => {
                        exit.killed = Some(match a.value(&x)?.as_str() {
                            "wall" => Killed::Wall,
                            "hang" => Killed::Hang,
                            "stuck" => Killed::Stuck,
                            "deadline" => Killed::Deadline,
                            v => bail!("--killed: unknown {v}"),
                        })
                    }
                    "--json" => json = true,
                    "--mission-seconds" => th.mission_seconds = a.num(&x)?,
                    "--stuck-seconds" => th.stuck_seconds = a.num(&x)?,
                    s if s.starts_with("--") => bail!("unknown option {s}\n{USAGE}"),
                    _ => path = Some(x),
                }
            }
            let path = path.context("no log given")?;
            let bytes = std::fs::read(&path).with_context(|| path.clone())?;
            let text = String::from_utf8_lossy(&bytes);
            let r = analyse(text.trim_start_matches('\u{feff}'), &exit, &th);
            if json {
                println!("{}", serde_json::to_string_pretty(&r.failures)?);
            } else {
                println!(
                    "completed {} | longest gap {:.0} s from {:.0} s | lowest y {:?} | worst tick {:?} ms",
                    r.completed, r.longest_gap.0, r.longest_gap.1, r.lowest_y, r.worst_tick_ms
                );
                println!("{}", r.tries.line());
                for f in &r.failures {
                    println!("  {}: {}", f.kind.name(), f.detail);
                }
                let kinds: Vec<&str> = issue_kinds(&r.failures).iter().map(|k| k.name()).collect();
                println!(
                    "issues: {}",
                    if kinds.is_empty() {
                        "none".into()
                    } else {
                        kinds.join(", ")
                    }
                );
            }
            Ok(if r.failures.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            })
        }
        "report" => {
            let p = a.value("report")?;
            let n: Night =
                serde_json::from_str(&std::fs::read_to_string(&p).with_context(|| p.clone())?)?;
            print!("{}", report(&n, 3000));
            Ok(ExitCode::SUCCESS)
        }
        "issues" => {
            let (mut night, mut repo, mut known, mut dry, mut offline) =
                (None, None, 698u64, false, false);
            while let Some(x) = a.0.next() {
                match x.as_str() {
                    "--night" => night = Some(a.value(&x)?),
                    "--repo" => repo = Some(a.value(&x)?),
                    "--known-bugs" => known = a.num(&x)?,
                    "--dry-run" => dry = true,
                    "--offline" => {
                        offline = true;
                        dry = true;
                    }
                    _ => bail!("unknown option {x}\n{USAGE}"),
                }
            }
            let night = night.context("--night is needed")?;
            let repo = repo.context("--repo is needed")?;
            let n: Night = serde_json::from_str(
                &std::fs::read_to_string(&night).with_context(|| night.clone())?,
            )?;
            let (existing, index) = if offline {
                (Vec::new(), None)
            } else {
                (
                    issues::fetch_existing(&repo)?,
                    issues::fetch_index(&repo, known)?,
                )
            };
            let tmp = std::env::temp_dir().join(format!("m2-nightly-{}", std::process::id()));
            std::fs::create_dir_all(&tmp)?;
            let log = issues::apply(&repo, known, &n, &existing, index, dry, &tmp);
            let _ = std::fs::remove_dir_all(&tmp);
            if dry {
                println!("dry run: nothing posted");
            }
            for l in log? {
                println!("{l}");
            }
            Ok(ExitCode::SUCCESS)
        }
        "summary" => {
            let (mut paths, mut repo, mut dry, mut offline) = (Vec::new(), None, false, false);
            while let Some(x) = a.0.next() {
                match x.as_str() {
                    "--night" => paths.push(a.value(&x)?),
                    "--repo" => repo = Some(a.value(&x)?),
                    "--dry-run" => dry = true,
                    "--offline" => {
                        offline = true;
                        dry = true;
                    }
                    _ => bail!("unknown option {x}\n{USAGE}"),
                }
            }
            if paths.is_empty() {
                bail!("--night is needed");
            }
            let repo = repo.context("--repo is needed")?;
            let mut nights = Vec::new();
            for p in &paths {
                let n: Night =
                    serde_json::from_str(&std::fs::read_to_string(p).with_context(|| p.clone())?)
                        .with_context(|| p.clone())?;
                nights.push(n);
            }
            let existing = if offline {
                None
            } else {
                summary::fetch(&repo)?
            };
            let mut h = existing
                .as_ref()
                .and_then(|(_, b)| summary::parse(b))
                .unwrap_or_default();
            h.add(summary::entries(&nights));
            let body = summary::body(&h);
            if dry {
                print!("{body}");
                println!("dry run: nothing posted");
                return Ok(ExitCode::SUCCESS);
            }
            let tmp = std::env::temp_dir().join(format!("m2-nightly-{}", std::process::id()));
            std::fs::create_dir_all(&tmp)?;
            let done = summary::post(&repo, existing.map(|(n, _)| n), &body, &tmp);
            let _ = std::fs::remove_dir_all(&tmp);
            println!("{}", done?);
            Ok(ExitCode::SUCCESS)
        }
        _ => bail!("unknown command {cmd}\n{USAGE}"),
    }
}

fn run_cmd(mut a: Args) -> anyhow::Result<ExitCode> {
    let mut exe = None;
    let mut install = None;
    let mut root = None;
    let mut only: Vec<String> = Vec::new();
    let mut jobs = false;
    let mut deadline = None;
    let mut run_id = None;
    let mut head = "unknown".to_string();
    let mut th = Thresholds::default();
    let mut wall = 2700u64;
    let mut lock = default_lock();
    let mut busy: Vec<String> = BUSY_PREFIXES.iter().map(|s| s.to_string()).collect();
    let mut free_checks = 3u32;
    let mut gpu_poll = 60u64;
    let mut keep = false;
    let mut prefix = Vec::new();
    let mut slots = gpu::Slots::detect();
    let mut slot = None;
    while let Some(x) = a.0.next() {
        match x.as_str() {
            "--exe" => exe = Some(PathBuf::from(a.value(&x)?)),
            "--install" => install = Some(PathBuf::from(a.value(&x)?)),
            "--out" => root = Some(PathBuf::from(a.value(&x)?)),
            "--only" => only = list(&a.value(&x)?),
            "--jobs" => jobs = true,
            "--deadline-unix" => deadline = Some(a.num::<u64>(&x)?),
            "--max-minutes" => {
                let m: u64 = a.num(&x)?;
                let d = now_unix() + m * 60;
                deadline = Some(deadline.map_or(d, |o: u64| o.min(d)));
            }
            "--run-id" => run_id = Some(a.value(&x)?),
            "--head" => head = a.value(&x)?,
            "--mission-seconds" => th.mission_seconds = a.num(&x)?,
            "--wall-seconds" => wall = a.num(&x)?,
            "--stuck-seconds" => th.stuck_seconds = a.num(&x)?,
            "--hang-seconds" => th.hang_seconds = a.num(&x)?,
            "--floor-y" => th.floor_y = a.num(&x)?,
            "--tick-ms" => th.tick_ms_ceiling = a.num(&x)?,
            "--fps-floor" => th.fps_floor = a.num(&x)?,
            "--slow-lines" => th.slow_lines = a.num(&x)?,
            "--lock" => lock = PathBuf::from(a.value(&x)?),
            "--busy" => {
                let v = a.value(&x)?;
                busy = if v == "none" { Vec::new() } else { list(&v) };
            }
            "--free-checks" => free_checks = a.num(&x)?,
            "--gpu-poll" => gpu_poll = a.num(&x)?,
            "--keep-pictures" => keep = true,
            "--exe-prefix" => prefix.push(a.value(&x)?),
            "--gpus" => slots.count = a.num::<usize>(&x)?.max(1),
            "--legacy-slot" => slots.legacy = a.num(&x)?,
            "--slot" => slot = Some(a.num::<usize>(&x)?),
            _ => bail!("unknown option {x}\n{USAGE}"),
        }
    }
    let exe = exe.context("--exe is needed")?;
    let install = install.context("--install is needed")?;
    let root = root.context("--out is needed")?;
    std::fs::create_dir_all(&root)?;
    let state = root.join("last-played.json");
    let listed;
    let order = if only.is_empty() {
        let ids = contracts::from_install(&install, jobs)?;
        listed = ids.len();
        contracts::schedule(&ids, &read_state(&state))
    } else {
        listed = only.len();
        only
    };
    let run_id = run_id.unwrap_or_else(|| utc_stamp(now_unix()));
    let cfg = NightConfig {
        exe,
        exe_prefix_args: prefix,
        install,
        out: root.join(&run_id),
        run_id,
        head,
        contracts: order,
        contracts_listed: listed,
        thresholds: th,
        wall_seconds: wall,
        deadline_unix: deadline,
        min_start_seconds: 300,
        lock,
        busy,
        free_checks,
        gpu_poll_seconds: gpu_poll,
        stale_seconds: 8 * 3600,
        poll_seconds: 5,
        stuck_check_seconds: 60,
        keep_pictures: keep,
        state: Some(state),
        slots,
        slot,
    };
    let night = run_night(&cfg)?;
    print!("{}", report(&night, 3000));
    println!("{}", cfg.out.join("night.json").display());
    Ok(ExitCode::SUCCESS)
}

/// The VM's install, where nothing says otherwise (as nightly.ps1).
const DEFAULT_INSTALL: &str = r"C:\Games\Mercenaries 2 World in Flames";

/// The GPU lock file, where nothing says otherwise: the dev VM's, or one in
/// the temporary folder elsewhere than Windows.
fn default_lock() -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(r"C:\Claude\scratch\gpu.lock")
    } else {
        std::env::temp_dir().join("gpu.lock")
    }
}

/// The options `pr-check` and `pr-batch` share.
struct CheckOptions {
    install: PathBuf,
    hide: Vec<PathBuf>,
    wait: check::GpuWait,
    offset: Option<i64>,
    headless_jobs: usize,
}

impl CheckOptions {
    fn new() -> Self {
        Self {
            install: std::env::var_os("M2_INSTALL")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(DEFAULT_INSTALL)),
            hide: Vec::new(),
            wait: check::GpuWait {
                lock: default_lock(),
                busy: BUSY_PREFIXES.iter().map(|s| s.to_string()).collect(),
                quiet: check::parse_window("01:00-07:00"),
                utc_offset_minutes: 0,
                wait: std::time::Duration::from_secs(240 * 60),
                poll: std::time::Duration::from_secs(30),
                stale_seconds: 8 * 3600,
                slots: gpu::Slots::detect(),
            },
            offset: None,
            headless_jobs: 4,
        }
    }

    /// Takes `x` if it is one of the shared options.
    fn take(&mut self, x: &str, a: &mut Args) -> anyhow::Result<bool> {
        let wait = &mut self.wait;
        match x {
            "--install" => self.install = PathBuf::from(a.value(x)?),
            "--hide" => self.hide.push(PathBuf::from(a.value(x)?)),
            "--wait-minutes" => {
                wait.wait = std::time::Duration::from_secs(a.num::<u64>(x)? * 60);
            }
            "--quiet" => {
                let v = a.value(x)?;
                wait.quiet = if v == "none" {
                    None
                } else {
                    Some(check::parse_window(&v).with_context(|| format!("--quiet: {v}"))?)
                };
            }
            "--utc-offset-minutes" => self.offset = Some(a.num::<i64>(x)?),
            "--lock" => wait.lock = PathBuf::from(a.value(x)?),
            "--busy" => {
                let v = a.value(x)?;
                wait.busy = if v == "none" { Vec::new() } else { list(&v) };
            }
            "--gpu-poll" => wait.poll = std::time::Duration::from_secs(a.num(x)?),
            "--gpus" => wait.slots.count = a.num::<usize>(x)?.max(1),
            "--legacy-slot" => wait.slots.legacy = a.num(x)?,
            "--headless-jobs" => self.headless_jobs = a.num::<usize>(x)?.max(1),
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// The waits, once every option is read.
    fn finish(mut self) -> (PathBuf, Vec<PathBuf>, check::GpuWait, check::Headless) {
        self.wait.utc_offset_minutes = self.offset.unwrap_or_else(check::utc_offset_minutes);
        let headless = check::Headless {
            jobs: self.headless_jobs,
            // Beside the GPU locks.
            lock_dir: self
                .wait
                .lock
                .parent()
                .map(PathBuf::from)
                .unwrap_or_default(),
            wait: self.wait.wait,
            poll: std::time::Duration::from_secs(10),
            stale_seconds: self.wait.stale_seconds,
        };
        (self.install, self.hide, self.wait, headless)
    }
}

fn pr_check_cmd(mut a: Args) -> anyhow::Result<ExitCode> {
    let (mut body, mut exe, mut out, mut report_to, mut post) = (None, None, None, None, None);
    let mut head = "unknown".to_string();
    let mut headless_exe = None;
    let mut o = CheckOptions::new();
    while let Some(x) = a.0.next() {
        match x.as_str() {
            "--body" => body = Some(PathBuf::from(a.value(&x)?)),
            "--exe" => exe = Some(PathBuf::from(a.value(&x)?)),
            "--out" => out = Some(PathBuf::from(a.value(&x)?)),
            "--head" => head = a.value(&x)?,
            "--report" => report_to = Some(PathBuf::from(a.value(&x)?)),
            "--post" => post = Some(a.value(&x)?),
            "--headless-exe" => headless_exe = Some(PathBuf::from(a.value(&x)?)),
            _ if o.take(&x, &mut a)? => {}
            _ => bail!("unknown option {x}\n{USAGE}"),
        }
    }
    let body = body.context("--body is needed")?;
    let exe = exe.context("--exe is needed")?;
    let out = out.context("--out is needed")?;
    let post = match post {
        Some(p) => {
            let (repo, n) = p.rsplit_once('#').context("--post is owner/name#number")?;
            Some((
                repo.to_string(),
                n.parse::<u64>().context("--post: PR number")?,
            ))
        }
        None => None,
    };
    let (install, hide, wait, headless) = o.finish();
    std::fs::create_dir_all(&out)?;
    let report_to = report_to.unwrap_or_else(|| out.join("report.md"));
    let text = std::fs::read_to_string(&body).with_context(|| body.display().to_string())?;
    let logs = out.display().to_string();

    let (rep, code) = match check::parse_specs(&text) {
        Err(e) => (
            check::report(
                &head,
                &[],
                Some(&format!("The `game-check` block is not valid: {e}.")),
                &logs,
            ),
            1,
        ),
        Ok(specs) if specs.is_empty() => (
            check::report(
                &head,
                &[],
                Some("No `game-check` block in the PR body; see docs/game-check.md."),
                &logs,
            ),
            1,
        ),
        Ok(specs) => {
            let headless_exe = match headless_exe {
                Some(h) => h,
                None if specs.iter().any(|s| s.headless) => check::headless_copy(&exe)
                    .with_context(|| format!("copying {}", exe.display()))?,
                None => exe.clone(),
            };
            let env = check::Env {
                exe,
                install,
                out: out.clone(),
                hide,
                poll: std::time::Duration::from_secs(1),
                gpu_args: Vec::new(),
                headless_exe,
            };
            let items: Vec<check::Item> = specs
                .iter()
                .map(|s| check::Item {
                    env: env.clone(),
                    spec: s.clone(),
                    label: s.name.clone(),
                })
                .collect();
            let purpose = format!("pr-check {}", &head[..head.len().min(8)]);
            let ran = check::run_many(&items, &wait, &headless, &purpose);
            let outcomes: Vec<check::Outcome> = ran.outcomes.iter().flatten().cloned().collect();
            let not_run: Vec<String> = specs
                .iter()
                .zip(&ran.outcomes)
                .filter(|(_, o)| o.is_none())
                .map(|(s, _)| s.name.clone())
                .collect();
            let mut notes: Vec<String> = check::contract_note(&specs).into_iter().collect();
            notes.extend(ran.notes);
            let code = match batch::sum(&ran.outcomes) {
                batch::Sum::Pass => 0,
                batch::Sum::Fail => 1,
                batch::Sum::NotRun => 3,
            };
            (
                check::report_full(&head, &outcomes, &not_run, &notes, &logs),
                code,
            )
        }
    };
    std::fs::write(&report_to, &rep)?;
    print!("{rep}");
    if let Some((repo, n)) = post {
        match check::post(&repo, n, &report_to) {
            Ok(m) => eprintln!("pr-check: {m} on #{n}"),
            Err(e) => eprintln!("pr-check: could not post the comment: {e:#}"),
        }
    }
    Ok(ExitCode::from(code))
}

fn pr_batch_cmd(mut a: Args) -> anyhow::Result<ExitCode> {
    let (mut repo, mut pr, mut head, mut body) = (None, None, None, None);
    let (mut src, mut target_dir, mut out_root) = (None, None, None);
    let (mut post, mut plan_only) = (true, false);
    let mut limits = batch::Limits {
        label: "game-check".into(),
        max_others: 4,
        gpu_minutes: 60.0,
    };
    let mut o = CheckOptions::new();
    while let Some(x) = a.0.next() {
        match x.as_str() {
            "--repo" => repo = Some(a.value(&x)?),
            "--pr" => pr = Some(a.num::<u64>(&x)?),
            "--head" => head = Some(a.value(&x)?),
            "--body" => body = Some(PathBuf::from(a.value(&x)?)),
            "--src" => src = Some(PathBuf::from(a.value(&x)?)),
            "--target-dir" => target_dir = Some(PathBuf::from(a.value(&x)?)),
            "--out-root" => out_root = Some(PathBuf::from(a.value(&x)?)),
            "--no-post" => post = false,
            "--plan" => plan_only = true,
            "--max-others" => limits.max_others = a.num(&x)?,
            "--batch-gpu-minutes" => limits.gpu_minutes = a.num(&x)?,
            "--label" => limits.label = a.value(&x)?,
            _ if o.take(&x, &mut a)? => {}
            _ => bail!("unknown option {x}\n{USAGE}"),
        }
    }
    let body = match body {
        Some(p) => Some(std::fs::read_to_string(&p).with_context(|| p.display().to_string())?),
        None => None,
    };
    let (install, hide, wait, headless) = o.finish();
    let cfg = batch::Config {
        repo: repo.context("--repo is needed")?,
        pr: pr.context("--pr is needed")?,
        head: head.context("--head is needed")?,
        body,
        src: src.context("--src is needed")?,
        target_dir: target_dir.context("--target-dir is needed")?,
        out_root: out_root.context("--out-root is needed")?,
        install,
        hide,
        wait,
        headless,
        limits,
        post,
        claim_wait_seconds: 4 * 3600,
        plan_only,
    };
    Ok(ExitCode::from(batch::run(&cfg)?))
}
