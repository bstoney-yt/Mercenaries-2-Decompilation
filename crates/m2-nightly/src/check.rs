//! Unattended game checks for pull requests (`m2-nightly pr-check`): the
//! `game-check` blocks of a PR's body name m2-alpha runs and the log
//! lines that pass or fail them; each is run on the dev VM, and a short
//! PASS/FAIL report is written (and posted as one PR comment, updated in
//! place, by `--post`). A check that draws runs under a GPU slot's lock,
//! one after another; a check marked `gpu: none` runs on wgpu's no-GPU
//! backend with no lock, several at once ([`run_many`]). A run is stopped
//! as soon as its verdict is known: at a `fail:` line, or once every
//! `pass:` line has been seen.
//!
//! What may leave the VM: the verdicts and the matched pass/fail lines
//! only, with local paths redacted. Logs and pictures stay in `--out`.
//!
//! A block, in the PR body:
//!
//! ````text
//! ```game-check
//! name: credits
//! args: --mission --credits-check --mission-seconds 1000 --size 640x360 --screenshot <out>\credits.ppm
//! pass: credits-check: PASS
//! fail: credits-check: FAIL
//! minutes: 25
//! ```
//! ````
//!
//! `pr-batch` ([`crate::batch`]) runs several waiting PRs' checks from one
//! build of their heads merged.
//!
//! Provenance: tooling only (invented); nothing here encodes a game rule.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};

use crate::gpu;

/// The fence info string that marks a check block.
pub const FENCE_TAG: &str = "game-check";
/// Marks the PR comment this tool owns (updated in place on each run).
pub const COMMENT_MARKER: &str = "<!-- m2-game-check -->";
/// A line with this in it fails every check (a Rust panic).
pub const ALWAYS_FAIL: &str = "panicked at";
/// Wall-clock limit when a block gives none, and the most it may ask for.
pub const DEFAULT_MINUTES: f64 = 30.0;
pub const MAX_MINUTES: f64 = 120.0;
/// The image name a `gpu: none` check runs under (a copy of m2-alpha): not
/// one of [`gpu::BUSY_PREFIXES`], so no GPU slot counts it as a game on
/// its card.
pub const HEADLESS_EXE: &str = "m2-headless";
/// The arguments that mark a whole contract played by autoplay.
const CONTRACT_ARGS: [&str; 2] = ["--autoplay", "--contracts"];
/// Matched lines kept per check, and their longest length in the report.
const KEEP_LINES: usize = 8;
const LINE_CHARS: usize = 200;

/// One check, as its block gives it.
#[derive(Debug, Clone, PartialEq)]
pub struct Spec {
    pub name: String,
    /// m2-alpha's arguments (`--install` is added by the runner).
    pub args: Vec<String>,
    /// Every one must appear in the output.
    pub pass: Vec<String>,
    /// Any one appearing fails the check (with [`ALWAYS_FAIL`]).
    pub fail: Vec<String>,
    pub minutes: f64,
    /// A non-zero exit code fails the check (`exit: any` turns this off).
    pub exit_zero: bool,
    /// Stop the game once every pass line has been seen (`stop: pass`,
    /// the default; `stop: exit` waits for it to quit and judges its exit
    /// code).
    pub stop_on_pass: bool,
    /// `gpu: none`: nothing of the check needs a picture, so it runs on
    /// wgpu's no-GPU backend, with no GPU lock, beside other checks.
    pub headless: bool,
}

impl Spec {
    /// Whether the check plays a whole contract by autoplay. Those belong
    /// in the nightly: a fix's check is a small spawned scene.
    pub fn is_contract(&self) -> bool {
        self.args
            .iter()
            .any(|a| CONTRACT_ARGS.iter().any(|c| a.eq_ignore_ascii_case(c)))
    }
}

/// Splits on whitespace; double quotes group (and are dropped).
pub fn split_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let (mut quoted, mut any) = (false, false);
    for c in s.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(cur);
    }
    out
}

/// The `game-check` blocks of a PR body, parsed. No block is `Ok(vec![])`;
/// a malformed block is an error saying what is wrong.
pub fn parse_specs(body: &str) -> Result<Vec<Spec>, String> {
    let mut specs = Vec::new();
    let mut lines = body.lines().map(|l| l.trim_end_matches('\r'));
    while let Some(line) = lines.next() {
        let t = line.trim_start();
        let fence = if t.starts_with("```") {
            "```"
        } else if t.starts_with("~~~") {
            "~~~"
        } else {
            continue;
        };
        let info = t
            .trim_start_matches(fence.chars().next().unwrap_or('`'))
            .trim();
        let is_check = info.split_whitespace().next() == Some(FENCE_TAG);
        let mut block = Vec::new();
        for l in lines.by_ref() {
            if l.trim_start().starts_with(fence) {
                break;
            }
            block.push(l);
        }
        if is_check {
            let n = specs.len() + 1;
            specs.push(parse_block(&block, n)?);
        }
    }
    let mut names: Vec<&str> = specs.iter().map(|s| s.name.as_str()).collect();
    names.sort_unstable();
    if let Some(w) = names.windows(2).find(|w| w[0] == w[1]) {
        return Err(format!("two checks are named `{}`", w[0]));
    }
    Ok(specs)
}

fn parse_block(lines: &[&str], n: usize) -> Result<Spec, String> {
    let mut s = Spec {
        name: format!("check-{n}"),
        args: Vec::new(),
        pass: Vec::new(),
        fail: Vec::new(),
        minutes: DEFAULT_MINUTES,
        exit_zero: true,
        stop_on_pass: true,
        headless: false,
    };
    let mut args_seen = false;
    for raw in lines {
        let l = raw.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let Some((k, v)) = l.split_once(':') else {
            return Err(format!("check {n}: `{l}` is not `key: value`"));
        };
        let v = v.trim();
        match k.trim().to_ascii_lowercase().as_str() {
            "name" => {
                if v.is_empty()
                    || !v
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                {
                    return Err(format!(
                        "check {n}: name `{v}` must be letters, digits, - or _"
                    ));
                }
                s.name = v.to_string();
            }
            "args" => {
                s.args.extend(split_args(v));
                args_seen = true;
            }
            "pass" if !v.is_empty() => s.pass.push(v.to_string()),
            "fail" if !v.is_empty() => s.fail.push(v.to_string()),
            "minutes" => {
                s.minutes = v
                    .parse()
                    .ok()
                    .filter(|m: &f64| *m > 0.0 && *m <= MAX_MINUTES)
                    .ok_or_else(|| {
                        format!("check {n}: minutes `{v}` must be over 0 and at most {MAX_MINUTES}")
                    })?;
            }
            "exit" => {
                s.exit_zero = match v {
                    "zero" | "0" => true,
                    "any" => false,
                    _ => return Err(format!("check {n}: exit is `zero` or `any`, not `{v}`")),
                }
            }
            "stop" => {
                s.stop_on_pass = match v {
                    "pass" => true,
                    "exit" => false,
                    _ => return Err(format!("check {n}: stop is `pass` or `exit`, not `{v}`")),
                }
            }
            "gpu" => {
                s.headless = match v.to_ascii_lowercase().as_str() {
                    "none" | "no" | "off" => true,
                    "yes" | "any" | "on" => false,
                    _ => return Err(format!("check {n}: gpu is `none` or `yes`, not `{v}`")),
                }
            }
            other => return Err(format!("check {n}: unknown key `{other}`")),
        }
    }
    if !args_seen || s.args.is_empty() {
        return Err(format!("check {n}: no `args:`"));
    }
    if s.pass.is_empty() {
        return Err(format!(
            "check {n}: no `pass:` line (a check needs a written pass condition)"
        ));
    }
    if s.args.iter().any(|a| a.eq_ignore_ascii_case("--install")) {
        return Err(format!(
            "check {n}: leave `--install` out; the runner adds the VM's install"
        ));
    }
    if s.args
        .iter()
        .any(|a| a.eq_ignore_ascii_case("--gpu") || a.to_ascii_lowercase().starts_with("--gpu="))
    {
        return Err(format!(
            "check {n}: leave `--gpu` out; the runner picks the GPU (or `gpu: none` for no GPU)"
        ));
    }
    Ok(s)
}

// ---- results ------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    Fail,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub name: String,
    pub verdict: Verdict,
    /// Why it failed (empty on a pass).
    pub reasons: Vec<String>,
    /// Matched pass/fail lines, already redacted and cut.
    pub lines: Vec<String>,
    pub minutes: f64,
    /// Ran with no GPU (`gpu: none`).
    pub headless: bool,
}

/// What a run saw, for [`judge`].
#[derive(Debug, Clone, Default)]
pub struct Seen {
    pub pass_seen: Vec<bool>,
    pub fail_lines: Vec<String>,
    pub lines: Vec<String>,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub stopped_on_pass: bool,
    /// Stopped at its first fail line (its exit code is then not judged).
    pub stopped_on_fail: bool,
}

/// The verdict for one check from what its run saw.
pub fn judge(spec: &Spec, seen: &Seen) -> (Verdict, Vec<String>) {
    let mut why = Vec::new();
    for l in &seen.fail_lines {
        why.push(format!("fail line: `{l}`"));
    }
    for (p, ok) in spec.pass.iter().zip(&seen.pass_seen) {
        if !ok {
            why.push(format!("never saw `{p}`"));
        }
    }
    if seen.timed_out {
        why.push(format!("stopped at its {} min limit", spec.minutes));
    } else if !seen.stopped_on_pass && !seen.stopped_on_fail && spec.exit_zero {
        match seen.exit_code {
            Some(0) => {}
            Some(c) => why.push(format!("exit code {c} (0x{:08X})", c as u32)),
            None => why.push("ended without an exit code".into()),
        }
    }
    let v = if why.is_empty() {
        Verdict::Pass
    } else {
        Verdict::Fail
    };
    (v, why)
}

/// Replaces local paths in a line before it may be posted: each
/// `(path, label)` given, then any `C:\Users\<name>`, and cuts it to
/// [`LINE_CHARS`]. Backticks become quotes so a line can't break the
/// report's code spans.
pub fn redact(line: &str, known: &[(String, &str)]) -> String {
    let mut s = line.trim().replace('`', "'");
    for (path, label) in known {
        if path.is_empty() {
            continue;
        }
        for form in [path.clone(), path.replace('\\', "/")] {
            s = replace_ci(&s, &form, label);
        }
    }
    for sep in ['\\', '/'] {
        let pat = format!("Users{sep}");
        let mut out = String::new();
        let mut rest = s.as_str();
        while let Some(i) = find_ci(rest, &pat) {
            out.push_str(&rest[..i + pat.len()]);
            rest = &rest[i + pat.len()..];
            let end = rest.find(['\\', '/', ' ', '"', '\'']).unwrap_or(rest.len());
            out.push_str("<user>");
            rest = &rest[end..];
        }
        out.push_str(rest);
        s = out;
    }
    if s.chars().count() > LINE_CHARS {
        s = s.chars().take(LINE_CHARS).collect::<String>() + "…";
    }
    s
}

fn find_ci(hay: &str, needle: &str) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    // ASCII lower-casing changes no byte offsets.
    hay.to_ascii_lowercase().find(&needle.to_ascii_lowercase())
}

fn replace_ci(hay: &str, needle: &str, with: &str) -> String {
    let mut out = String::new();
    let mut rest = hay;
    while let Some(i) = find_ci(rest, needle) {
        out.push_str(&rest[..i]);
        out.push_str(with);
        rest = &rest[i + needle.len()..];
    }
    out.push_str(rest);
    out
}

/// Reads two growing log files, a line at a time, as they are written.
struct Tail {
    file: PathBuf,
    pos: u64,
    partial: Vec<u8>,
}

impl Tail {
    fn new(file: PathBuf) -> Self {
        Tail {
            file,
            pos: 0,
            partial: Vec::new(),
        }
    }

    /// The complete lines written since the last call (all of the rest
    /// with `flush`).
    fn lines(&mut self, flush: bool) -> Vec<String> {
        let mut buf = Vec::new();
        if let Ok(mut f) = File::open(&self.file)
            && f.seek(SeekFrom::Start(self.pos)).is_ok()
            && let Ok(n) = f.read_to_end(&mut buf)
        {
            self.pos += n as u64;
        }
        self.partial.extend_from_slice(&buf);
        let mut out = Vec::new();
        while let Some(i) = self.partial.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.partial.drain(..=i).collect();
            out.push(String::from_utf8_lossy(&line).trim_end().to_string());
        }
        if flush && !self.partial.is_empty() {
            out.push(
                String::from_utf8_lossy(&self.partial)
                    .trim_end()
                    .to_string(),
            );
            self.partial.clear();
        }
        out
    }
}

/// Feeds output lines into `seen`.
fn scan(spec: &Spec, seen: &mut Seen, lines: &[String], known: &[(String, &str)]) {
    for l in lines {
        let l = l.trim_start_matches('\u{feff}');
        let mut keep = false;
        for (i, p) in spec.pass.iter().enumerate() {
            if l.contains(p.as_str()) {
                seen.pass_seen[i] = true;
                keep = true;
            }
        }
        let failed = spec.fail.iter().any(|f| l.contains(f.as_str())) || l.contains(ALWAYS_FAIL);
        if failed {
            keep = true;
            if seen.fail_lines.len() < KEEP_LINES {
                seen.fail_lines.push(redact(l, known));
            }
        }
        if keep && seen.lines.len() < KEEP_LINES {
            seen.lines.push(redact(l, known));
        }
    }
}

/// Where a check runs and what the VM's paths are called in its report.
#[derive(Debug, Clone)]
pub struct Env {
    pub exe: PathBuf,
    pub install: PathBuf,
    /// The PR's run folder; each check gets `<out>/<name>/`.
    pub out: PathBuf,
    /// More paths to hide in posted lines (e.g. the checkout).
    pub hide: Vec<PathBuf>,
    pub poll: Duration,
    /// Put before m2-alpha's own arguments: `--gpu <slot>` with more than
    /// one GPU ([`gpu::Slots::alpha_args`]). Not given to a `gpu: none`
    /// check.
    pub gpu_args: Vec<String>,
    /// The exe a `gpu: none` check runs: m2-alpha built with its `noop`
    /// feature, under a name no GPU slot counts ([`headless_copy`]).
    pub headless_exe: PathBuf,
}

impl Env {
    fn known(&self) -> Vec<(String, &'static str)> {
        let mut k = vec![
            (self.install.display().to_string(), "<install dir>"),
            (self.out.display().to_string(), "<out>"),
        ];
        for h in &self.hide {
            k.push((h.display().to_string(), "<src>"));
        }
        // Longest first, so a path inside another is not half replaced.
        k.sort_by_key(|(p, _)| std::cmp::Reverse(p.len()));
        k
    }
}

/// `arg` with `<out>` standing for the folder `dir`. PR bodies are written
/// for Windows (`<out>\a.ppm`); elsewhere a backslash is part of a file's
/// name, so what follows `<out>` gets the slashes the system reads.
/// Windows reads both, and its arguments are left as written.
pub fn expand_out(arg: &str, dir: &str, windows: bool) -> String {
    let Some((before, after)) = arg.split_once("<out>") else {
        return arg.to_string();
    };
    let after = if windows {
        after.to_string()
    } else {
        after.replace('\\', "/")
    };
    format!("{before}{dir}{}", after.replace("<out>", dir))
}

/// The arguments m2-alpha gets: `--install`, then the block's, with
/// `<out>` standing for the check's folder.
pub fn alpha_args(spec: &Spec, install: &Path, dir: &Path) -> Vec<String> {
    let d = dir.display().to_string();
    let mut a = vec!["--install".to_string(), install.display().to_string()];
    a.extend(spec.args.iter().map(|x| expand_out(x, &d, cfg!(windows))));
    a
}

fn spawn(env: &Env, spec: &Spec, dir: &Path) -> anyhow::Result<Child> {
    let log = File::create(dir.join(format!("{}.log", spec.name)))?;
    let err = File::create(dir.join(format!("{}.err", spec.name)))?;
    let mut cmd = if spec.headless {
        // wgpu's no-GPU backend (m2-render's `noop` feature): the game does
        // all its CPU work and nothing reaches a GPU.
        let mut c = Command::new(&env.headless_exe);
        c.env("WGPU_BACKEND", "noop")
            .env("WGPU_NOOP_BACKEND", "1")
            .env_remove("M2_GPU");
        c
    } else {
        let mut c = Command::new(&env.exe);
        c.args(&env.gpu_args);
        c
    };
    cmd.args(alpha_args(spec, &env.install, dir))
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(err);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // CREATE_NO_WINDOW, as the nightly runs.
        cmd.creation_flags(0x0800_0000);
    }
    cmd.spawn()
        .with_context(|| format!("starting {}", env.exe.display()))
}

/// Copies m2-alpha beside itself as [`HEADLESS_EXE`], for `gpu: none`
/// checks: the GPU slots count games by image name, and a run with no GPU
/// must hold none of them (also for callers that only know `gpu.lock`).
pub fn headless_copy(exe: &Path) -> std::io::Result<PathBuf> {
    let mut to = exe.with_file_name(HEADLESS_EXE);
    if let Some(ext) = exe.extension() {
        to.set_extension(ext);
    }
    std::fs::copy(exe, &to)?;
    Ok(to)
}

/// Runs one check until its verdict is known: its first fail line, its
/// last pass line (unless `stop: exit`), its end, or its time limit.
pub fn run_check(env: &Env, spec: &Spec) -> Outcome {
    let dir = env.out.join(&spec.name);
    let known = env.known();
    let t0 = Instant::now();
    let mut seen = Seen {
        pass_seen: vec![false; spec.pass.len()],
        ..Seen::default()
    };
    let started = std::fs::create_dir_all(&dir)
        .map_err(anyhow::Error::from)
        .and_then(|()| spawn(env, spec, &dir));
    let mut child = match started {
        Ok(c) => c,
        Err(e) => {
            return Outcome {
                name: spec.name.clone(),
                verdict: Verdict::Fail,
                reasons: vec![format!(
                    "could not start m2-alpha: {}",
                    redact(&format!("{e:#}"), &known)
                )],
                lines: Vec::new(),
                minutes: 0.0,
                headless: spec.headless,
            };
        }
    };
    let mut tails = [
        Tail::new(dir.join(format!("{}.log", spec.name))),
        Tail::new(dir.join(format!("{}.err", spec.name))),
    ];
    let limit = Duration::from_secs_f64(spec.minutes * 60.0);
    loop {
        let done = child.try_wait().ok().flatten();
        for t in &mut tails {
            let ls = t.lines(done.is_some());
            scan(spec, &mut seen, &ls, &known);
        }
        if let Some(status) = done {
            seen.exit_code = status.code();
            break;
        }
        let all_passed = seen.pass_seen.iter().all(|&b| b);
        if !seen.fail_lines.is_empty() {
            // The verdict is known: nothing later can turn it.
            seen.stopped_on_fail = true;
        } else if spec.stop_on_pass && all_passed {
            seen.stopped_on_pass = true;
        } else if t0.elapsed() >= limit {
            seen.timed_out = true;
        } else {
            std::thread::sleep(env.poll);
            continue;
        }
        let _ = child.kill();
        let _ = child.wait();
        for t in &mut tails {
            let ls = t.lines(true);
            scan(spec, &mut seen, &ls, &known);
        }
        break;
    }
    let (verdict, reasons) = judge(spec, &seen);
    Outcome {
        name: spec.name.clone(),
        verdict,
        reasons,
        lines: seen.lines,
        minutes: t0.elapsed().as_secs_f64() / 60.0,
        headless: spec.headless,
    }
}

// ---- several scenes in one launch ---------------------------------------------------

/// How long a scene that has its verdict may keep the game before the
/// launch is stopped (the scenes after it then get a launch of their own).
const SCENE_GRACE: Duration = Duration::from_secs(20);
/// How long the game may take between two scenes (putting her down at the
/// next place and loading what is about it).
const BETWEEN_SCENES: Duration = Duration::from_secs(600);

/// Whether a check may be one scene of a shared launch (m2-alpha's
/// `--scenes`: several scenes one after another in one loaded world): it
/// draws, stops at its pass line, and is a spawned scene, not the mission
/// scripts'. m2-alpha has the last word: a scene it can't share a world
/// for it names in a `scene: skipped` line, and that one is run alone.
pub fn sharable(spec: &Spec) -> bool {
    !spec.headless
        && spec.stop_on_pass
        && !spec.is_contract()
        && !spec
            .args
            .iter()
            .any(|a| a.eq_ignore_ascii_case("--mission") || a.contains('"'))
}

/// A scene's line in the `--scenes` file: its name, then its arguments
/// (quoted where they hold a space), `<out>` standing for its folder.
pub fn scene_line(spec: &Spec, dir: &Path) -> String {
    let d = dir.display().to_string();
    let mut line = spec.name.clone();
    for a in &spec.args {
        let a = expand_out(a, &d, cfg!(windows));
        line.push(' ');
        if a.is_empty() || a.chars().any(char::is_whitespace) {
            line.push_str(&format!("\"{a}\""));
        } else {
            line.push_str(&a);
        }
    }
    line
}

/// What a shared launch made of one of its scenes.
#[derive(Debug, Clone, PartialEq)]
pub enum Shared {
    /// It ran. `first`: it was the launch's first scene, in a world no
    /// other scene had touched.
    Ran { outcome: Outcome, first: bool },
    /// m2-alpha left it for a launch of its own.
    Skipped,
    /// The launch ended before it began.
    NotBegun,
}

/// Runs `items` as the scenes of one launch of the game, pinned by
/// `gpu_args`, with the launch's own log in `launch`. Each scene's lines
/// (between its `scene: begin` and the next) are judged by its block and
/// kept in its own folder. The launch is stopped when a scene fails,
/// passes its time limit, or keeps the game past [`SCENE_GRACE`] after
/// its pass line; the scenes not begun by then are [`Shared::NotBegun`].
pub fn run_shared(items: &[&Item], gpu_args: &[String], launch: &Path) -> Vec<Shared> {
    let n = items.len();
    let mut out = vec![Shared::NotBegun; n];
    let Some(lead) = items.first() else {
        return out;
    };
    let dirs: Vec<PathBuf> = items.iter().map(|i| i.env.out.join(&i.spec.name)).collect();
    let file = launch.join("scenes.txt");
    let started = (|| -> anyhow::Result<Child> {
        std::fs::create_dir_all(launch)?;
        let mut text = String::new();
        for (i, d) in items.iter().zip(&dirs) {
            std::fs::create_dir_all(d)?;
            text.push_str(&scene_line(&i.spec, d));
            text.push('\n');
        }
        std::fs::write(&file, text)?;
        let mut cmd = Command::new(&lead.env.exe);
        cmd.args(gpu_args)
            .arg("--install")
            .arg(&lead.env.install)
            .arg("--scenes")
            .arg(&file)
            .current_dir(launch)
            .stdin(Stdio::null())
            .stdout(File::create(launch.join("shared.log"))?)
            .stderr(File::create(launch.join("shared.err"))?);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            // CREATE_NO_WINDOW, as the nightly runs.
            cmd.creation_flags(0x0800_0000);
        }
        cmd.spawn()
            .with_context(|| format!("starting {}", lead.env.exe.display()))
    })();
    let Ok(mut child) = started else {
        return out;
    };
    let known: Vec<_> = items.iter().map(|i| i.env.known()).collect();
    let mut seen: Vec<Seen> = items
        .iter()
        .map(|i| Seen {
            pass_seen: vec![false; i.spec.pass.len()],
            ..Seen::default()
        })
        .collect();
    let mut began: Vec<Option<Instant>> = vec![None; n];
    let mut minutes = vec![0.0f64; n];
    let mut decided: Vec<Option<Instant>> = vec![None; n];
    let mut skipped = vec![false; n];
    let mut order: Vec<usize> = Vec::new();
    let mut cur: Option<usize> = None;
    let mut idle = Instant::now();
    let by_name = |rest: &str| {
        let name = rest.split([' ', ':']).next().unwrap_or("");
        items.iter().position(|i| i.spec.name == name)
    };
    let mut tails = [
        Tail::new(launch.join("shared.log")),
        Tail::new(launch.join("shared.err")),
    ];
    let poll = lead.env.poll;
    let mut exit: Option<Option<i32>> = None;
    loop {
        let done = child.try_wait().ok().flatten();
        for t in &mut tails {
            for l in t.lines(done.is_some()) {
                let l = l.trim_start_matches('\u{feff}');
                if let Some(rest) = l.strip_prefix("scene: begin ") {
                    cur = by_name(rest);
                    if let Some(i) = cur {
                        began[i] = Some(Instant::now());
                        order.push(i);
                    }
                } else if let Some(rest) = l.strip_prefix("scene: end ") {
                    if let Some(i) = by_name(rest).filter(|i| Some(*i) == cur) {
                        if minutes[i] == 0.0 {
                            minutes[i] = began[i].map_or(0.0, |b| b.elapsed().as_secs_f64() / 60.0);
                        }
                        cur = None;
                        idle = Instant::now();
                    }
                } else if let Some(rest) = l.strip_prefix("scene: skipped ") {
                    if let Some(i) = by_name(rest) {
                        skipped[i] = true;
                    }
                } else if let Some(i) = cur {
                    scan(&items[i].spec, &mut seen[i], &[l.to_string()], &known[i]);
                    if let Ok(mut f) = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(dirs[i].join(format!("{}.err", items[i].spec.name)))
                    {
                        use std::io::Write as _;
                        let _ = writeln!(f, "{l}");
                    }
                }
            }
        }
        if let Some(status) = done {
            exit = Some(status.code());
            break;
        }
        let stop = match cur {
            Some(i) => {
                let all = seen[i].pass_seen.iter().all(|&b| b);
                let since = began[i].map_or(Duration::ZERO, |b| b.elapsed());
                if !seen[i].fail_lines.is_empty() {
                    seen[i].stopped_on_fail = true;
                    true
                } else if since >= Duration::from_secs_f64(items[i].spec.minutes * 60.0) {
                    seen[i].timed_out = true;
                    true
                } else if all {
                    if decided[i].is_none() {
                        decided[i] = Some(Instant::now());
                        minutes[i] = since.as_secs_f64() / 60.0;
                    }
                    decided[i].is_some_and(|at| at.elapsed() >= SCENE_GRACE)
                } else {
                    false
                }
            }
            // Loading, before the first scene or between two.
            None if order.is_empty() => {
                idle.elapsed() >= Duration::from_secs_f64(lead.spec.minutes * 60.0)
            }
            None => idle.elapsed() >= BETWEEN_SCENES,
        };
        if stop {
            let _ = child.kill();
            let _ = child.wait();
            // What was written before the stop still counts for its scene.
            for t in &mut tails {
                for l in t.lines(true) {
                    if let Some(i) = cur
                        && !l.starts_with("scene: ")
                    {
                        scan(&items[i].spec, &mut seen[i], &[l], &known[i]);
                    }
                }
            }
            break;
        }
        std::thread::sleep(poll);
    }
    for i in 0..n {
        let Some(b) = began[i] else {
            if skipped[i] {
                out[i] = Shared::Skipped;
            }
            continue;
        };
        let mut s = seen[i].clone();
        if cur == Some(i) && !s.timed_out && !s.stopped_on_fail {
            match exit {
                // The game ended inside this scene: its exit code is the
                // scene's.
                Some(code) => s.exit_code = code,
                // Stopped after its pass line.
                None => s.stopped_on_pass = true,
            }
        } else if cur != Some(i) {
            // It ended and the game went on: only its lines are judged.
            s.stopped_on_pass = true;
        }
        if minutes[i] == 0.0 {
            minutes[i] = b.elapsed().as_secs_f64() / 60.0;
        }
        let (verdict, reasons) = judge(&items[i].spec, &s);
        out[i] = Shared::Ran {
            outcome: Outcome {
                name: items[i].spec.name.clone(),
                verdict,
                reasons,
                lines: s.lines,
                minutes: minutes[i],
                headless: false,
            },
            first: order.first() == Some(&i),
        };
    }
    out
}

/// Runs the checks that draw (`on_gpu`, indices into `items`) on the GPU
/// held: those that can share a launch as its scenes, the rest (and what a
/// shared launch left) each in a launch of its own. A scene that fails
/// after another scene of its launch is run again alone, and that run is
/// its verdict: the world it failed in was not a fresh one.
fn run_on_gpu(
    items: &[Item],
    on_gpu: &[usize],
    gpu_args: &[String],
    mut put: impl FnMut(usize, Outcome),
) {
    let mut pending: Vec<usize> = on_gpu.to_vec();
    let mut alone: Vec<usize> = Vec::new();
    let mut launches = 0;
    loop {
        let group: Vec<usize> = pending
            .iter()
            .copied()
            .filter(|&i| sharable(&items[i].spec))
            .collect();
        if group.len() < 2 {
            break;
        }
        launches += 1;
        let names: Vec<&str> = group.iter().map(|&i| items[i].label.as_str()).collect();
        eprintln!("pr-check: one launch for {}", names.join(", "));
        let scenes: Vec<&Item> = group.iter().map(|&i| &items[i]).collect();
        let launch = items[group[0]].env.out.join(format!("shared-{launches}"));
        let mut progressed = false;
        for (&i, made) in group.iter().zip(run_shared(&scenes, gpu_args, &launch)) {
            match made {
                Shared::NotBegun => continue,
                Shared::Skipped => alone.push(i),
                Shared::Ran { outcome, first } => {
                    if outcome.verdict == Verdict::Fail && !first {
                        eprintln!(
                            "pr-check: {}: failed after another scene: again alone",
                            items[i].label
                        );
                        alone.push(i);
                    } else {
                        put(i, outcome);
                    }
                }
            }
            progressed = true;
            pending.retain(|&p| p != i);
        }
        if !progressed {
            // The game ran no scene (an m2-alpha from before `--scenes`,
            // or it failed to start): each alone.
            break;
        }
    }
    for &i in on_gpu {
        if pending.contains(&i) || alone.contains(&i) {
            eprintln!("pr-check: {}: starting", items[i].label);
            let mut env = items[i].env.clone();
            env.gpu_args = gpu_args.to_vec();
            put(i, run_check(&env, &items[i].spec));
        }
    }
}

// ---- several checks at once ------------------------------------------------------

/// How `gpu: none` checks share the machine: at most `jobs` at once across
/// every runner, each holding one `headless<n>.lock` in `lock_dir` (they
/// use no GPU, but each is a whole game in memory).
#[derive(Debug, Clone)]
pub struct Headless {
    pub jobs: usize,
    pub lock_dir: PathBuf,
    /// Give up waiting for a free place after this long.
    pub wait: Duration,
    pub poll: Duration,
    pub stale_seconds: u64,
}

impl Headless {
    fn take(&self, purpose: &str) -> Option<gpu::Lock> {
        let t0 = Instant::now();
        loop {
            for n in 0..self.jobs.max(1) {
                let path = self.lock_dir.join(format!("headless{n}.lock"));
                if let Ok(Ok(lock)) = gpu::try_lock(&path, purpose, self.stale_seconds) {
                    return Some(lock);
                }
            }
            if t0.elapsed() >= self.wait {
                return None;
            }
            std::thread::sleep(self.poll);
        }
    }
}

/// One check to run, and where ([`Env::out`] is its PR's folder).
#[derive(Debug, Clone)]
pub struct Item {
    pub env: Env,
    pub spec: Spec,
    /// Named in the log lines (`#12 name`).
    pub label: String,
}

/// What [`run_many`] did: an outcome per item, in order (`None`: not run),
/// and why any was not run.
#[derive(Debug, Default)]
pub struct Ran {
    pub outcomes: Vec<Option<Outcome>>,
    pub notes: Vec<String>,
}

/// Runs every item: the ones that draw one after another under one hold of
/// a GPU slot (each pinned to it; as scenes of one launch of the game
/// where they can share its world, [`run_shared`]), and the `gpu: none`
/// ones beside them, up to [`Headless::jobs`] at once, with no GPU lock.
pub fn run_many(items: &[Item], wait: &GpuWait, headless: &Headless, purpose: &str) -> Ran {
    let outcomes: Mutex<Vec<Option<Outcome>>> = Mutex::new(vec![None; items.len()]);
    let notes: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let put = |i: usize, o: Outcome| {
        eprintln!(
            "pr-check: {}: {:?} ({:.1} min)",
            items[i].label, o.verdict, o.minutes
        );
        if let Ok(mut all) = outcomes.lock() {
            all[i] = Some(o);
        }
    };
    let note = |n: String| {
        if let Ok(mut all) = notes.lock() {
            all.push(n);
        }
    };
    let on_gpu: Vec<usize> = (0..items.len())
        .filter(|&i| !items[i].spec.headless)
        .collect();
    let queue: Mutex<VecDeque<usize>> = Mutex::new(
        (0..items.len())
            .filter(|&i| items[i].spec.headless)
            .collect(),
    );
    let workers = queue
        .lock()
        .map_or(0, |q| q.len())
        .min(headless.jobs.max(1));
    std::thread::scope(|s| {
        if !on_gpu.is_empty() {
            s.spawn(|| {
                let minutes: f64 = on_gpu.iter().map(|&i| items[i].spec.minutes).sum();
                match take_gpu(wait, purpose, minutes) {
                    Err(why) => note(why),
                    Ok((slot, lock)) => {
                        eprintln!(
                            "pr-check: GPU {slot} of {} taken ({})",
                            wait.slots.count,
                            wait.slots.lock_path(&wait.lock, slot).display()
                        );
                        run_on_gpu(items, &on_gpu, &wait.slots.alpha_args(slot), put);
                        drop(lock);
                    }
                }
            });
        }
        for _ in 0..workers {
            s.spawn(|| {
                let Some(lock) = headless.take(purpose) else {
                    note(format!(
                        "not run: after {} min, no place free for a check without a GPU",
                        headless.wait.as_secs() / 60
                    ));
                    return;
                };
                loop {
                    let next = queue.lock().ok().and_then(|mut q| q.pop_front());
                    let Some(i) = next else { break };
                    eprintln!("pr-check: {}: starting (no GPU)", items[i].label);
                    put(i, run_check(&items[i].env, &items[i].spec));
                }
                drop(lock);
            });
        }
    });
    let mut notes = notes.into_inner().unwrap_or_default();
    notes.sort();
    notes.dedup();
    Ran {
        outcomes: outcomes.into_inner().unwrap_or_default(),
        notes,
    }
}

// ---- the GPU, the night window --------------------------------------------------

/// Minutes past local midnight of a unix time at `offset_minutes` from UTC.
pub fn local_minute(unix: u64, offset_minutes: i64) -> u32 {
    let m = (unix / 60) as i64 + offset_minutes;
    m.rem_euclid(24 * 60) as u32
}

/// Whether `[start, start + minutes)` (local minutes) touches the quiet
/// window `[from, to)` (wrapping past midnight when `to <= from`).
pub fn touches_quiet(start: u32, minutes: f64, from: u32, to: u32) -> bool {
    let day = 24 * 60;
    let len = (to + day - from) % day;
    if len == 0 {
        return false;
    }
    let span = minutes.ceil().max(1.0) as u32;
    // Minutes from the window's start to the run's start, and back round.
    let into = (start + day - from) % day;
    into < len || into + span > day
}

/// Parses `HH:MM-HH:MM` into local minutes.
pub fn parse_window(s: &str) -> Option<(u32, u32)> {
    let hm = |t: &str| {
        let (h, m) = t.trim().split_once(':')?;
        let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
        (h < 24 && m < 60).then_some(h * 60 + m)
    };
    let (a, b) = s.split_once('-')?;
    Some((hm(a)?, hm(b)?))
}

/// The machine's offset from UTC in minutes (0 when it can't be read).
pub fn utc_offset_minutes() -> i64 {
    if !cfg!(windows) {
        return 0;
    }
    Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            "[int][TimeZoneInfo]::Local.GetUtcOffset([DateTime]::UtcNow).TotalMinutes",
        ])
        .output()
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok())
        .unwrap_or(0)
}

/// How the GPU is waited for.
#[derive(Debug, Clone)]
pub struct GpuWait {
    pub lock: PathBuf,
    pub busy: Vec<String>,
    pub quiet: Option<(u32, u32)>,
    pub utc_offset_minutes: i64,
    /// Give up after this long.
    pub wait: Duration,
    pub poll: Duration,
    pub stale_seconds: u64,
    /// The GPU slots; `lock` is the legacy slot's lock file.
    pub slots: gpu::Slots,
}

/// The slots a check may take now, in the order tried: all of them (the
/// legacy one last, so a caller that only knows `gpu.lock` is kept
/// waiting least), or, when the run would reach the quiet window, all but
/// the legacy one, which the nightly autoplay holds then.
pub fn allowed_slots(slots: &gpu::Slots, reaches_quiet: bool) -> Vec<usize> {
    let all = slots.order(false);
    if reaches_quiet {
        all.into_iter().filter(|&s| s != slots.legacy).collect()
    } else {
        all
    }
}

/// Takes a GPU slot's lock once no other game runs on that GPU and, for
/// the legacy slot, the night window is clear of the whole run; `Err`
/// says why it gave up. Returns the slot taken and its lock.
pub fn take_gpu(
    w: &GpuWait,
    purpose: &str,
    run_minutes: f64,
) -> Result<(usize, gpu::Lock), String> {
    let t0 = Instant::now();
    let mut said = String::new();
    loop {
        let quiet = w.quiet.is_some_and(|(from, to)| {
            touches_quiet(
                local_minute(gpu::now_unix(), w.utc_offset_minutes),
                run_minutes,
                from,
                to,
            )
        });
        let order = allowed_slots(&w.slots, quiet);
        let why = if order.is_empty() {
            "the run would reach the nightly autoplay window".to_string()
        } else if w.slots.count <= 1 {
            // One GPU: exactly the old rule (any game holds the slot).
            match gpu::try_lock(&w.lock, purpose, w.stale_seconds) {
                Err(e) => format!("the GPU lock can't be read: {e}"),
                Ok(Err(o)) => format!("the GPU lock is held ({})", o.purpose),
                Ok(Ok(lock)) => {
                    let procs = gpu::processes();
                    let held = gpu::busy(&procs, &w.busy);
                    if held.is_empty() {
                        return Ok((0, lock));
                    }
                    format!("{} is running", held[0].0)
                }
            }
        } else {
            match gpu::take_slot(&w.lock, &w.slots, &order, purpose, w.stale_seconds, &w.busy) {
                Err(e) => format!("a GPU lock can't be read: {e}"),
                Ok(Ok(taken)) => return Ok(taken),
                Ok(Err(why)) if quiet => {
                    format!("{why} (GPU {} is the nightly's)", w.slots.legacy)
                }
                Ok(Err(why)) => why,
            }
        };
        if why != said {
            eprintln!("pr-check: waiting: {why}");
            said = why.clone();
        }
        if t0.elapsed() >= w.wait {
            return Err(format!(
                "not run: after {} min, {why}",
                w.wait.as_secs() / 60
            ));
        }
        std::thread::sleep(w.poll);
    }
}

// ---- the report ----------------------------------------------------------------

/// The PR comment: a verdict line, one line per check, the matched lines.
/// Nothing else from the logs is in it.
pub fn report(head: &str, outcomes: &[Outcome], note: Option<&str>, logs: &str) -> String {
    let notes: Vec<String> = note.iter().map(|n| n.to_string()).collect();
    report_full(head, outcomes, &[], &notes, logs)
}

/// [`report`], with the names of checks that were not run (a GPU stayed
/// busy) and any number of notes. The title is FAIL when a check failed,
/// NOT RUN when none failed but one was not run, else PASS.
pub fn report_full(
    head: &str,
    outcomes: &[Outcome],
    not_run: &[String],
    notes: &[String],
    logs: &str,
) -> String {
    let short = &head[..head.len().min(8)];
    let mut s = format!("{COMMENT_MARKER}\n");
    let failed = outcomes.iter().any(|o| o.verdict == Verdict::Fail);
    let title = if failed {
        "❌ FAIL"
    } else if !not_run.is_empty() || (outcomes.is_empty() && !notes.is_empty()) {
        "⚪ NOT RUN"
    } else if outcomes.is_empty() {
        "❌ FAIL"
    } else {
        "✅ PASS"
    };
    s.push_str(&format!("### Game check: {title} at `{short}`\n\n"));
    for n in notes {
        s.push_str(&format!("{n}\n\n"));
    }
    for o in outcomes {
        let v = match o.verdict {
            Verdict::Pass => "PASS",
            Verdict::Fail => "FAIL",
        };
        let how = if o.headless { ", no GPU" } else { "" };
        s.push_str(&format!(
            "- **{}**: {v} ({:.1} min{how})",
            o.name, o.minutes
        ));
        if !o.reasons.is_empty() {
            s.push_str(&format!(": {}", o.reasons.join("; ")));
        }
        s.push('\n');
        for l in &o.lines {
            s.push_str(&format!("  - `{l}`\n"));
        }
    }
    for n in not_run {
        s.push_str(&format!("- **{n}**: not run\n"));
    }
    if !outcomes.is_empty() {
        s.push_str(&format!("\nFull logs stay on the VM: `{logs}`.\n"));
    }
    s
}

/// Whether every check passed.
pub fn all_pass(outcomes: &[Outcome]) -> bool {
    !outcomes.is_empty() && outcomes.iter().all(|o| o.verdict == Verdict::Pass)
}

/// The note for checks that play a whole contract, if `specs` has any.
pub fn contract_note(specs: &[Spec]) -> Option<String> {
    let names: Vec<&str> = specs
        .iter()
        .filter(|s| s.is_contract())
        .map(|s| s.name.as_str())
        .collect();
    (!names.is_empty()).then(|| {
        format!(
            "Note: {} plays a whole contract. A fix's check should be a small spawned \
             scene (docs/game-check.md); whole contracts are the nightly's.",
            names
                .iter()
                .map(|n| format!("`{n}`"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    })
}

/// Whether a game-check comment reports on `head` (its title names the
/// first 8 characters of the commit).
pub fn comment_is_for(comment: &str, head: &str) -> bool {
    let short = &head[..head.len().min(8)];
    comment
        .lines()
        .find(|l| l.starts_with("### Game check:"))
        .is_some_and(|l| l.contains(&format!("at `{short}`")))
}

// ---- posting -------------------------------------------------------------------

/// Runs `gh` and returns what it printed.
pub fn gh(args: &[&str]) -> anyhow::Result<String> {
    let o = Command::new("gh")
        .args(args)
        .output()
        .context("running gh")?;
    if !o.status.success() {
        bail!("gh: {}", String::from_utf8_lossy(&o.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

/// The PR's game-check comment, if it has one: its id and body.
pub fn find_comment(repo: &str, pr: u64) -> anyhow::Result<Option<(u64, String)>> {
    for page in 1..=20 {
        let path = format!("repos/{repo}/issues/{pr}/comments?per_page=100&page={page}");
        let list: Vec<serde_json::Value> = serde_json::from_str(&gh(&["api", &path])?)?;
        let found = list.iter().find_map(|c| {
            let body = c["body"].as_str()?;
            if !body.starts_with(COMMENT_MARKER) {
                return None;
            }
            Some((c["id"].as_u64()?, body.to_string()))
        });
        if found.is_some() || list.len() < 100 {
            return Ok(found);
        }
    }
    Ok(None)
}

/// Posts `body_file` as the PR's game-check comment, editing the earlier
/// one if there is one.
pub fn post(repo: &str, pr: u64, body_file: &Path) -> anyhow::Result<String> {
    let body_arg = format!("body=@{}", body_file.display());
    if let Some((id, _)) = find_comment(repo, pr)? {
        let p = format!("repos/{repo}/issues/comments/{id}");
        // Someone else's copy (posted by hand) can't be edited by the
        // workflow's token: then a new comment is posted.
        if gh(&["api", "-X", "PATCH", &p, "-F", &body_arg]).is_ok() {
            return Ok(format!("updated comment {id}"));
        }
    }
    let p = format!("repos/{repo}/issues/{pr}/comments");
    gh(&["api", "-X", "POST", &p, "-F", &body_arg])?;
    Ok("posted a comment".into())
}
