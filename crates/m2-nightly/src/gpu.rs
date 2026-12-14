//! Yielding the GPU: a lock file the runner holds all night, and the dev
//! VM's existing slot rule (no `m2-alpha*` process running: the Xenia
//! launcher names its exe `m2-alpha-xenia.exe` so this rule sees it too).
//!
//! The lock file holds the owner's pid, start time and purpose as JSON.
//! A lock whose pid is gone, or older than its stale age, is taken over.
//!
//! With more than one GPU there is one slot per GPU ([`Slots`]): slot `n`
//! is nvidia-smi's GPU `n`, and its holder runs m2-alpha with `--gpu n`.
//! The GPU the game picks with no `--gpu` (the "legacy" slot) keeps the
//! old `gpu.lock` as its lock file; every other slot's is `gpu<n>.lock`
//! beside it. So a caller that only knows `gpu.lock` (and runs the game
//! without `--gpu`) is still alone on its GPU, and its "no m2-alpha
//! running" rule only makes it wait longer. A game counts against the
//! slot its `--gpu <n>` names, else the GPU nvidia-smi lists it on, else
//! the legacy slot ([`slot_of`]).

use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Image-name prefixes (lower case) that hold the GPU slot.
pub const BUSY_PREFIXES: [&str; 2] = ["m2-alpha", "xenia"];

/// What the lock file says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Owner {
    pub pid: u32,
    pub started_unix: u64,
    pub purpose: String,
    /// The GPU slot held (absent in a legacy lock).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<usize>,
}

/// A held lock; dropping it removes the file.
#[derive(Debug)]
pub struct Lock {
    path: PathBuf,
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A running process: (image name, pid).
pub type Proc = (String, u32);

/// Parses `tasklist /FO CSV /NH` output: `"name","pid",...` per line.
pub fn parse_tasklist(csv: &str) -> Vec<Proc> {
    csv.lines()
        .filter_map(|l| {
            let mut f = l.trim().split("\",\"");
            let name = f.next()?.trim_start_matches('"').to_string();
            let pid = f.next()?.trim_matches('"').parse().ok()?;
            Some((name, pid))
        })
        .collect()
}

/// The processes running now (empty when they can't be listed).
pub fn processes() -> Vec<Proc> {
    if cfg!(windows) {
        Command::new("tasklist")
            .args(["/FO", "CSV", "/NH"])
            .output()
            .map(|o| parse_tasklist(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or_default()
    } else {
        Command::new("ps")
            .args(["-eo", "comm=,pid="])
            .output()
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .filter_map(|l| {
                        let (n, p) = l.trim().rsplit_once(char::is_whitespace)?;
                        Some((n.trim().to_string(), p.parse().ok()?))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// The processes among `procs` that hold the GPU slot by name.
pub fn busy<'a>(procs: &'a [Proc], prefixes: &[String]) -> Vec<&'a Proc> {
    procs
        .iter()
        .filter(|(n, _)| {
            let n = n.to_ascii_lowercase();
            prefixes.iter().any(|p| n.starts_with(p.as_str()))
        })
        .collect()
}

/// Whether a lock held by `owner` may be taken over: its pid is not
/// running, or it is older than `stale_seconds`.
pub fn is_stale(owner: &Owner, procs: &[Proc], now: u64, stale_seconds: u64) -> bool {
    let alive = procs.iter().any(|(_, p)| *p == owner.pid);
    !alive || now.saturating_sub(owner.started_unix) > stale_seconds
}

/// Takes the lock at `path`, or says who holds it. A stale lock (see
/// [`is_stale`]) is removed and taken.
pub fn try_lock(
    path: &Path,
    purpose: &str,
    stale_seconds: u64,
) -> std::io::Result<Result<Lock, Owner>> {
    try_lock_slot(path, purpose, stale_seconds, None)
}

/// [`try_lock`], writing the slot into the lock file.
pub fn try_lock_slot(
    path: &Path,
    purpose: &str,
    stale_seconds: u64,
    slot: Option<usize>,
) -> std::io::Result<Result<Lock, Owner>> {
    for _ in 0..2 {
        match OpenOptions::new().write(true).create_new(true).open(path) {
            Ok(mut f) => {
                let owner = Owner {
                    pid: std::process::id(),
                    started_unix: now_unix(),
                    purpose: purpose.into(),
                    slot,
                };
                f.write_all(serde_json::to_string(&owner).unwrap_or_default().as_bytes())?;
                return Ok(Ok(Lock {
                    path: path.to_path_buf(),
                }));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let text = std::fs::read_to_string(path).unwrap_or_default();
                let owner: Owner = serde_json::from_str(&text).unwrap_or(Owner {
                    pid: 0,
                    started_unix: 0,
                    purpose: "unreadable lock file".into(),
                    slot: None,
                });
                if is_stale(&owner, &processes(), now_unix(), stale_seconds) {
                    std::fs::remove_file(path)?;
                    continue;
                }
                return Ok(Err(owner));
            }
            Err(e) => return Err(e),
        }
    }
    Ok(Err(Owner {
        pid: 0,
        started_unix: 0,
        purpose: "lock contended".into(),
        slot: None,
    }))
}

// ---- GPU slots -----------------------------------------------------------------

/// The machine's GPU slots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slots {
    /// How many GPUs: slots `0..count`.
    pub count: usize,
    /// The slot of the GPU the game picks with no `--gpu`; its lock file
    /// is the old `gpu.lock`.
    pub legacy: usize,
}

impl Slots {
    /// One GPU: everything as before slots (no `--gpu`, only `gpu.lock`).
    pub const ONE: Slots = Slots {
        count: 1,
        legacy: 0,
    };

    /// Slot `slot`'s lock file, given the legacy `gpu.lock` path.
    pub fn lock_path(&self, legacy_lock: &Path, slot: usize) -> PathBuf {
        if slot == self.legacy {
            legacy_lock.to_path_buf()
        } else {
            legacy_lock.with_file_name(format!("gpu{slot}.lock"))
        }
    }

    /// The m2-alpha arguments that pin a run to `slot` (none with one GPU,
    /// so an exe without `--gpu` still runs there).
    pub fn alpha_args(&self, slot: usize) -> Vec<String> {
        if self.count > 1 {
            vec!["--gpu".into(), slot.to_string()]
        } else {
            Vec::new()
        }
    }

    /// Every slot, the legacy one first when `legacy_first`, else last.
    pub fn order(&self, legacy_first: bool) -> Vec<usize> {
        let others = (0..self.count).filter(|&s| s != self.legacy);
        if self.count <= 1 {
            vec![0]
        } else if legacy_first {
            std::iter::once(self.legacy).chain(others).collect()
        } else {
            others.chain(std::iter::once(self.legacy)).collect()
        }
    }

    /// From nvidia-smi's GPUs: one slot each; the legacy one is the GPU
    /// with the display attached (wgpu's default pick on the dev VM,
    /// measured: its Vulkan list starts with the display's card).
    pub fn from_gpus(gpus: &[Gpu]) -> Self {
        if gpus.len() <= 1 {
            return Self::ONE;
        }
        Self {
            count: gpus.len(),
            legacy: gpus.iter().find(|g| g.display).map_or(0, |g| g.index),
        }
    }

    /// `M2_GPU_SLOTS` / `M2_GPU_LEGACY_SLOT` where set, else nvidia-smi,
    /// else one GPU.
    pub fn detect() -> Self {
        let env = |k: &str| {
            std::env::var(k)
                .ok()
                .and_then(|v| v.trim().parse::<usize>().ok())
        };
        let mut s = Self::from_gpus(&gpus());
        if let Some(n) = env("M2_GPU_SLOTS") {
            s.count = n.max(1);
        }
        if let Some(l) = env("M2_GPU_LEGACY_SLOT") {
            s.legacy = l;
        }
        if s.legacy >= s.count {
            s.legacy = 0;
        }
        s
    }
}

/// A GPU as nvidia-smi lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gpu {
    pub index: usize,
    /// Lower case, as `00000000:08:00.0`.
    pub bus_id: String,
    pub display: bool,
}

/// Parses `nvidia-smi --query-gpu=index,pci.bus_id,display_attached
/// --format=csv,noheader`.
pub fn parse_gpus(csv: &str) -> Vec<Gpu> {
    csv.lines()
        .filter_map(|l| {
            let mut f = l.split(',').map(str::trim);
            let index = f.next()?.parse().ok()?;
            let bus_id = f.next()?.to_ascii_lowercase();
            let display = f.next().is_some_and(|d| {
                d.eq_ignore_ascii_case("yes") || d.eq_ignore_ascii_case("enabled")
            });
            Some(Gpu {
                index,
                bus_id,
                display,
            })
        })
        .collect()
}

fn nvidia_smi(args: &[&str]) -> String {
    Command::new("nvidia-smi")
        .args(args)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// The GPUs now (empty without nvidia-smi).
pub fn gpus() -> Vec<Gpu> {
    parse_gpus(&nvidia_smi(&[
        "--query-gpu=index,pci.bus_id,display_attached",
        "--format=csv,noheader",
    ]))
}

/// Parses `nvidia-smi --query-compute-apps=gpu_bus_id,pid
/// --format=csv,noheader` (graphics programs are listed too) into
/// (pid, GPU index).
pub fn parse_apps(csv: &str, gpus: &[Gpu]) -> Vec<(u32, usize)> {
    csv.lines()
        .filter_map(|l| {
            let mut f = l.split(',');
            let bus = f.next()?.trim().to_ascii_lowercase();
            let pid = f.next()?;
            let g = gpus.iter().find(|g| g.bus_id == bus)?;
            Some((pid.trim().parse().ok()?, g.index))
        })
        .collect()
}

/// The programs on each GPU now, as (pid, GPU index).
pub fn gpu_apps(gpus: &[Gpu]) -> Vec<(u32, usize)> {
    if gpus.is_empty() {
        return Vec::new();
    }
    parse_apps(
        &nvidia_smi(&[
            "--query-compute-apps=gpu_bus_id,pid",
            "--format=csv,noheader",
        ]),
        gpus,
    )
}

/// A running program and its command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameProc {
    pub name: String,
    pub pid: u32,
    pub cmdline: String,
}

/// Parses `pid<TAB>name<TAB>command line` lines.
pub fn parse_proc_lines(text: &str) -> Vec<GameProc> {
    text.lines()
        .filter_map(|l| {
            let mut f = l.splitn(3, '\t');
            let pid = f.next()?.trim().parse().ok()?;
            let name = f.next()?.trim().to_string();
            let cmdline = f.next().unwrap_or("").trim().to_string();
            Some(GameProc { name, pid, cmdline })
        })
        .collect()
}

/// The running processes whose image name starts with one of `prefixes`,
/// with their command lines (empty where they can't be read).
pub fn game_processes(prefixes: &[String]) -> Vec<GameProc> {
    let text = if cfg!(windows) {
        Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                "Get-CimInstance Win32_Process | ForEach-Object { \"$($_.ProcessId)`t$($_.Name)`t$($_.CommandLine)\" }",
            ])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default()
    } else {
        Command::new("ps")
            .args(["-eo", "pid=,comm=,args="])
            .output()
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .filter_map(|l| {
                        let mut w = l.split_whitespace();
                        let pid = w.next()?;
                        let comm = w.next()?;
                        Some(format!(
                            "{pid}\t{comm}\t{}",
                            w.collect::<Vec<_>>().join(" ")
                        ))
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default()
    };
    let mut procs = parse_proc_lines(&text);
    if procs.is_empty() {
        // No command lines to be had: names only.
        procs = processes()
            .into_iter()
            .map(|(name, pid)| GameProc {
                name,
                pid,
                cmdline: String::new(),
            })
            .collect();
    }
    procs
        .into_iter()
        .filter(|p| {
            let n = p.name.to_ascii_lowercase();
            prefixes.iter().any(|x| n.starts_with(x.as_str()))
        })
        .collect()
}

/// The slot a command line's `--gpu <n>` names, when it names one by
/// index.
pub fn arg_slot(cmdline: &str) -> Option<usize> {
    let mut w = cmdline.split_whitespace().map(|s| s.trim_matches('"'));
    while let Some(x) = w.next() {
        if x == "--gpu" {
            return w.next()?.parse().ok();
        }
        if let Some(v) = x.strip_prefix("--gpu=") {
            return v.parse().ok();
        }
    }
    None
}

/// The slot a game counts against: its `--gpu <n>`, else the GPU
/// nvidia-smi lists it on, else the legacy slot (the default pick's).
pub fn slot_of(p: &GameProc, apps: &[(u32, usize)], slots: &Slots) -> usize {
    if slots.count <= 1 {
        return 0;
    }
    arg_slot(&p.cmdline)
        .or_else(|| apps.iter().find(|(pid, _)| *pid == p.pid).map(|a| a.1))
        .unwrap_or(slots.legacy)
}

/// The games among `procs` on `slot`.
pub fn busy_on<'a>(
    procs: &'a [GameProc],
    apps: &[(u32, usize)],
    slots: &Slots,
    slot: usize,
) -> Vec<&'a GameProc> {
    procs
        .iter()
        .filter(|p| slot_of(p, apps, slots) == slot)
        .collect()
}

/// The games running on `slot` now (by name among `prefixes`).
pub fn busy_slot(prefixes: &[String], slots: &Slots, slot: usize) -> Vec<GameProc> {
    if prefixes.is_empty() {
        return Vec::new();
    }
    let procs = game_processes(prefixes);
    if procs.is_empty() {
        return procs;
    }
    let apps = if slots.count > 1 {
        gpu_apps(&gpus())
    } else {
        Vec::new()
    };
    busy_on(&procs, &apps, slots, slot)
        .into_iter()
        .cloned()
        .collect()
}

/// Takes the first slot of `order` whose lock is free and on whose GPU
/// no game runs; `Err` says why each was passed over.
pub fn take_slot(
    legacy_lock: &Path,
    slots: &Slots,
    order: &[usize],
    purpose: &str,
    stale_seconds: u64,
    prefixes: &[String],
) -> std::io::Result<Result<(usize, Lock), String>> {
    let mut why = Vec::new();
    for &s in order {
        let path = slots.lock_path(legacy_lock, s);
        match try_lock_slot(&path, purpose, stale_seconds, Some(s))? {
            Err(o) => why.push(format!("GPU {s}: lock held ({})", o.purpose)),
            Ok(lock) => {
                let held = busy_slot(prefixes, slots, s);
                if held.is_empty() {
                    return Ok(Ok((s, lock)));
                }
                why.push(format!("GPU {s}: {} is running", held[0].name));
            }
        }
    }
    Ok(Err(why.join("; ")))
}
