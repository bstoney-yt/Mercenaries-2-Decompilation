//! Sound on Linux, with no sound library: a player program (`pw-cat`, else
//! `aplay`) reads raw samples from its standard input, and a thread mixes the
//! engine's [`Mixer`] into it a block at a time.
//!
//! Built on Linux and, for its tests, everywhere.
//!
//! # The players' arguments
//!
//! From their sources. `pw-cat` (PipeWire `src/tools/pw-cat.c`): the file
//! `-` is raw samples on standard input up to 1.2; in 1.4 it is raw only with
//! `--raw`, which the older ones refuse, so `--help` is asked which this is.
//! `--format s16` is the machine's byte order. `aplay` (alsa-utils
//! `aplay/aplay.c`): with no file it reads standard input; `-B` and `-F` are
//! its buffer and period in microseconds.
//!
//! # Delay
//!
//! Invented (our own numbers). The thread writes at most [`LEAD_FRAMES`]
//! ahead of the clock, and the pipe to the player is shrunk to
//! [`PIPE_BYTES`] (Linux's own is 64 KiB: a third of a second). The thread
//! paces itself a little faster than the clock ([`MARGIN`]), so a sound card
//! faster than the machine's clock is never left dry; the full pipe then
//! holds the thread to the card's own rate.

use std::io::{self, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use m2_engine::Mixer;

/// The rate mixed at and asked of the player.
pub const RATE: u32 = 48_000;
/// Frames mixed and written at a time: 10 ms.
const BLOCK_FRAMES: usize = RATE as usize / 100;
/// The most written ahead of the clock: 30 ms.
const LEAD_FRAMES: u64 = RATE as u64 * 3 / 100;
/// What the pipe to the player is shrunk to: one page, 21 ms of sound.
const PIPE_BYTES: i32 = 4096;
/// How much faster than the clock the thread may write, where the pipe holds
/// it back.
const MARGIN: f64 = 0.005;
/// A player that stops sooner than this never worked: the next is tried.
const STARTUP: Duration = Duration::from_secs(1);
/// How long closing waits for the thread before leaving it behind.
const CLOSE_WAIT: Duration = Duration::from_millis(500);

/// Stereo samples as the players read them: 16 bits, little end first (the
/// byte order of every machine the game is built for), clipped at full.
fn to_s16(samples: &[f32], bytes: &mut Vec<u8>) {
    bytes.clear();
    for &s in samples {
        let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        bytes.extend_from_slice(&v.to_le_bytes());
    }
}

/// When the next block is due, by the time since the feed began.
#[derive(Debug)]
struct Pacer {
    /// Frames counted off a second.
    per_second: f64,
    /// When the count began.
    since: Duration,
    /// Frames written since then.
    written: u64,
}

impl Pacer {
    fn new(margin: f64) -> Self {
        Self {
            per_second: f64::from(RATE) * (1.0 + margin),
            since: Duration::ZERO,
            written: 0,
        }
    }

    /// How long to wait at `now` before writing a block; `None`: write it.
    /// After falling behind the clock (a full pipe, the machine asleep) the
    /// count starts again, so no more than [`LEAD_FRAMES`] is made up.
    fn wait(&mut self, now: Duration) -> Option<Duration> {
        let due = (now.saturating_sub(self.since).as_secs_f64() * self.per_second) as u64;
        if due > self.written {
            self.since = now;
            self.written = 0;
            return None;
        }
        let over = (self.written - due + BLOCK_FRAMES as u64).saturating_sub(LEAD_FRAMES);
        (over > 0).then(|| Duration::from_secs_f64(over as f64 / self.per_second))
    }

    fn wrote(&mut self) {
        self.written += BLOCK_FRAMES as u64;
    }
}

/// A program to play through: its name and arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Launch {
    program: String,
    args: Vec<String>,
}

impl Launch {
    fn new(program: &str, args: &[&str]) -> Self {
        Self {
            program: program.to_owned(),
            args: args.iter().map(|&a| a.to_owned()).collect(),
        }
    }
}

/// The players to try, in order; `pw_help` is what `pw-cat --help` said
/// (`None`: there is no `pw-cat`).
fn players(pw_help: Option<&str>) -> Vec<Launch> {
    let rate = RATE.to_string();
    let mut out = Vec::new();
    if let Some(help) = pw_help {
        let mut args = vec!["--playback"];
        if help.contains("--raw") {
            args.push("--raw");
        }
        args.extend(["--rate", &rate, "--channels", "2", "--format", "s16"]);
        args.extend(["--latency", "20ms", "-"]);
        out.push(Launch::new("pw-cat", &args));
    }
    out.push(Launch::new(
        "aplay",
        &[
            "-q", "-t", "raw", "-f", "S16_LE", "-c", "2", "-r", &rate, "-B", "60000", "-F", "15000",
        ],
    ));
    out
}

/// The players this machine may have.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn installed_players() -> Vec<Launch> {
    let help = Command::new("pw-cat")
        .arg("--help")
        .stdin(Stdio::null())
        .output()
        .ok()
        .map(|o| {
            let mut text = String::from_utf8_lossy(&o.stdout).into_owned();
            text.push_str(&String::from_utf8_lossy(&o.stderr));
            text
        });
    players(help.as_deref())
}

/// Shrinks the pipe to the player; false if it stays large.
#[cfg(target_os = "linux")]
fn shrink(pipe: &ChildStdin) -> bool {
    use std::ffi::c_int;
    use std::os::fd::AsRawFd as _;

    unsafe extern "C" {
        fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
    }
    /// From Linux's `fcntl.h`.
    const F_SETPIPE_SZ: c_int = 1031;
    // SAFETY: the descriptor is open for as long as `pipe` is borrowed, and
    // this command takes an `int` and touches no memory of ours.
    let size = unsafe { fcntl(pipe.as_raw_fd(), F_SETPIPE_SZ, PIPE_BYTES) };
    // Larger on a machine with larger pages.
    let small = (1..=2 * PIPE_BYTES).contains(&size);
    if !small {
        eprintln!("sound: the pipe stays large; sound may lag");
    }
    small
}

#[cfg(not(target_os = "linux"))]
fn shrink(_pipe: &ChildStdin) -> bool {
    false
}

/// What the thread and its owner share.
#[derive(Debug)]
struct Shared {
    mixer: Arc<Mutex<Mixer>>,
    paused: AtomicBool,
    stop: AtomicBool,
    /// The player running now.
    child: Mutex<Option<Child>>,
}

impl Shared {
    fn child(&self) -> MutexGuard<'_, Option<Child>> {
        self.child.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn stopping(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// Ends the player, if one runs, which also frees a thread blocked
    /// writing to it.
    fn end_player(&self) {
        if let Some(mut child) = self.child().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// Mixes and writes blocks to `out`, in time, until told to stop or
    /// `out` fails. Paused, it writes silence and leaves the mixer where it
    /// is: a player left with nothing to read would stall in PipeWire.
    /// `wrote` hears how long the feed has run, after each block.
    fn feed(
        &self,
        out: &mut impl Write,
        mut pacer: Pacer,
        mut wrote: impl FnMut(Duration),
    ) -> io::Result<()> {
        let began = Instant::now();
        let mut samples = vec![0.0; BLOCK_FRAMES * 2];
        let mut bytes = Vec::with_capacity(BLOCK_FRAMES * 4);
        while !self.stopping() {
            let now = began.elapsed();
            if let Some(wait) = pacer.wait(now) {
                std::thread::sleep(wait);
                continue;
            }
            if self.paused.load(Ordering::SeqCst) {
                samples.fill(0.0);
            } else {
                self.mixer
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .mix(&mut samples);
            }
            to_s16(&samples, &mut bytes);
            out.write_all(&bytes)?;
            pacer.wrote();
            wrote(now);
        }
        Ok(())
    }

    /// The thread: the first of `players` that runs is fed until closing.
    /// Returns, with one line said, once none can be.
    fn run(&self, players: Vec<Launch>) {
        let mut failed = Vec::new();
        for Launch { program, args } in players {
            if self.stopping() {
                return;
            }
            let spawned = Command::new(&program)
                .args(&args)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn();
            let mut child = match spawned {
                Ok(c) => c,
                Err(e) => {
                    failed.push(format!("{program}: {e}"));
                    continue;
                }
            };
            let Some(mut pipe) = child.stdin.take() else {
                let _ = child.kill();
                let _ = child.wait();
                continue;
            };
            let margin = if shrink(&pipe) { MARGIN } else { 0.0 };
            {
                let mut running = self.child();
                if self.stopping() {
                    let _ = child.kill();
                    let _ = child.wait();
                    return;
                }
                *running = Some(child);
            }
            let started = Instant::now();
            let mut settled = false;
            let fed = self.feed(&mut pipe, Pacer::new(margin), |ran| {
                if !settled && ran >= STARTUP {
                    settled = true;
                    eprintln!("sound: playing through {program}");
                }
            });
            self.end_player();
            let Err(e) = fed else {
                return;
            };
            if self.stopping() {
                return;
            }
            if started.elapsed() >= STARTUP {
                eprintln!("sound: {program} stopped ({e}); playing silently");
                return;
            }
            failed.push(format!("{program} stopped at once: {e}"));
        }
        eprintln!("sound: no output ({}); playing silently", failed.join("; "));
    }
}

/// The player and the thread feeding it; dropped, both end.
#[derive(Debug)]
pub struct Output {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
    /// Disconnects as the thread ends.
    done: Receiver<()>,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
impl Output {
    /// Starts playing `mixer` (made at [`RATE`]) through `pw-cat` or
    /// `aplay`; `None`, and said, if no thread can be started.
    pub fn start(mixer: Arc<Mutex<Mixer>>) -> Option<Self> {
        Self::start_with(mixer, installed_players)
    }

    /// The players are asked for on the thread, so that asking `pw-cat` what
    /// it takes holds nothing up.
    fn start_with(
        mixer: Arc<Mutex<Mixer>>,
        players: impl FnOnce() -> Vec<Launch> + Send + 'static,
    ) -> Option<Self> {
        let shared = Arc::new(Shared {
            mixer,
            paused: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            child: Mutex::new(None),
        });
        let (ending, done) = channel();
        let theirs = shared.clone();
        let spawned = std::thread::Builder::new()
            .name("sound".to_owned())
            .spawn(move || {
                let _ending = ending;
                theirs.run(players());
            });
        match spawned {
            Ok(thread) => Some(Self {
                shared,
                thread: Some(thread),
                done,
            }),
            Err(e) => {
                eprintln!("sound: no thread ({e}); playing silently");
                None
            }
        }
    }

    pub fn set_paused(&self, paused: bool) {
        self.shared.paused.store(paused, Ordering::SeqCst);
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        self.shared.end_player();
        if self.done.recv_timeout(CLOSE_WAIT) != Err(RecvTimeoutError::Timeout)
            && let Some(thread) = self.thread.take()
        {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_engine::{SoundBuffer, audio::Play};

    fn shared() -> Shared {
        Shared {
            mixer: Arc::new(Mutex::new(Mixer::new(RATE))),
            paused: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            child: Mutex::new(None),
        }
    }

    #[test]
    fn a_block_is_ten_milliseconds_and_the_delay_is_short() {
        assert_eq!(BLOCK_FRAMES, 480);
        assert_eq!(LEAD_FRAMES, 3 * BLOCK_FRAMES as u64);
        // The pipe holds 1024 frames of 4 bytes.
        assert_eq!(PIPE_BYTES / 4, 1024);
    }

    #[test]
    fn samples_are_16_bits_little_end_first_and_clipped() {
        let mut bytes = vec![9];
        to_s16(&[0.0, 1.0, -1.0, 2.0, -2.0, 0.5, f32::NAN], &mut bytes);
        let back: Vec<i16> = bytes
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect();
        assert_eq!(back, [0, 32767, -32767, 32767, -32767, 16384, 0]);
        assert_eq!(&bytes[2..4], &[0xff, 0x7f]);
    }

    /// Runs the pacer from `now` to `end`, sleeping as told and writing in no
    /// time; the frames written.
    fn run_to(pacer: &mut Pacer, mut now: Duration, end: Duration) -> u64 {
        let mut frames = 0;
        let mut turns = 0;
        while now < end {
            match pacer.wait(now) {
                Some(wait) => {
                    assert!(wait <= Duration::from_millis(10), "{wait:?}");
                    now += wait.max(Duration::from_micros(50));
                }
                None => {
                    pacer.wrote();
                    frames += BLOCK_FRAMES as u64;
                }
            }
            turns += 1;
            assert!(turns < 10_000, "spinning");
        }
        frames
    }

    #[test]
    fn the_pacer_leads_by_its_lead_and_then_keeps_time() {
        let mut p = Pacer::new(0.0);
        // At once: the lead and no more.
        for _ in 0..3 {
            assert_eq!(p.wait(Duration::ZERO), None);
            p.wrote();
        }
        let wait = p.wait(Duration::ZERO).expect("far enough ahead");
        assert_eq!(wait, Duration::from_millis(10));
        // A second on, a second's sound and at most the lead.
        let more = run_to(&mut p, Duration::ZERO, Duration::from_secs(1));
        let all = more + LEAD_FRAMES;
        assert!((48_000..=48_000 + LEAD_FRAMES).contains(&all), "{all}");
    }

    #[test]
    fn a_pacer_held_up_does_not_make_up_the_time_lost() {
        let mut p = Pacer::new(0.0);
        run_to(&mut p, Duration::ZERO, Duration::from_millis(100));
        // Five seconds asleep: the lead again, not five seconds' sound.
        let woke = Duration::from_secs(5);
        let mut blocks = 0;
        while p.wait(woke).is_none() {
            p.wrote();
            blocks += 1;
            assert!(blocks <= 3);
        }
        assert_eq!(blocks, 3);
    }

    #[test]
    fn the_margin_writes_a_little_faster_than_the_clock() {
        let ten = Duration::from_secs(10);
        let plain = run_to(&mut Pacer::new(0.0), Duration::ZERO, ten);
        let spare = run_to(&mut Pacer::new(MARGIN), Duration::ZERO, ten);
        let more = spare - plain;
        assert!((1900..=2900).contains(&more), "{more}");
    }

    #[test]
    fn pw_cat_is_tried_first_and_aplay_is_always_left() {
        let names =
            |help| -> Vec<String> { players(help).into_iter().map(|l| l.program).collect() };
        assert_eq!(names(None), ["aplay"]);
        assert_eq!(names(Some("")), ["pw-cat", "aplay"]);
    }

    #[test]
    fn pw_cat_is_asked_for_raw_samples_only_where_it_knows_the_word() {
        let old = players(Some("      --rate    Sample rate\n"));
        assert_eq!(
            old[0].args.join(" "),
            "--playback --rate 48000 --channels 2 --format s16 --latency 20ms -"
        );
        let new = players(Some("  -a, --raw    RAW mode\n"));
        assert_eq!(
            new[0].args.join(" "),
            "--playback --raw --rate 48000 --channels 2 --format s16 --latency 20ms -"
        );
        assert_eq!(
            new[1].args.join(" "),
            "-q -t raw -f S16_LE -c 2 -r 48000 -B 60000 -F 15000"
        );
    }

    /// Takes `room` writes, pausing after `pause_after` of them, then breaks.
    struct Pipe<'a> {
        shared: &'a Shared,
        room: usize,
        pause_after: usize,
        blocks: Vec<Vec<u8>>,
    }

    impl Write for Pipe<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.blocks.len() == self.room {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            self.blocks.push(bytes.to_vec());
            if self.blocks.len() == self.pause_after {
                self.shared.paused.store(true, Ordering::SeqCst);
            }
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn the_feed_mixes_until_paused_and_ends_as_the_pipe_breaks() {
        let shared = shared();
        let tone = SoundBuffer {
            hash: 0,
            channels: 1,
            rate: RATE,
            samples: vec![16_000; RATE as usize].into(),
        };
        let voice = shared.mixer.lock().unwrap().play(Play::flat(tone));
        let mut pipe = Pipe {
            shared: &shared,
            room: 4,
            pause_after: 2,
            blocks: Vec::new(),
        };
        let e = shared.feed(&mut pipe, Pacer::new(0.0), |_| {}).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::BrokenPipe);
        assert!(pipe.blocks.iter().all(|b| b.len() == BLOCK_FRAMES * 4));
        let sounds = |b: &[u8]| b.iter().any(|&x| x != 0);
        let heard: Vec<bool> = pipe.blocks.iter().map(|b| sounds(b)).collect();
        assert_eq!(heard, [true, true, false, false]);
        // The voice waited where it was paused.
        let at = shared.mixer.lock().unwrap().play_position(voice).unwrap();
        assert!((at - 0.02).abs() < 1e-4, "{at}");
    }

    /// Not a test: the stand-in player the next one runs, reading its input
    /// to the end.
    #[test]
    #[ignore = "run by the test below as its player"]
    fn stand_in_player() {
        let _ = io::copy(&mut io::stdin().lock(), &mut io::sink());
    }

    fn stand_in() -> Launch {
        let me = std::env::current_exe().unwrap();
        let name = concat!(module_path!(), "::stand_in_player");
        let name = name.split_once("::").unwrap().1;
        Launch::new(
            me.to_str().unwrap(),
            &["--exact", name, "--ignored", "--nocapture", "--quiet"],
        )
    }

    #[test]
    fn a_missing_player_is_passed_over_and_closing_ends_the_next() {
        let mixer = Arc::new(Mutex::new(Mixer::new(RATE)));
        let out = Output::start_with(mixer, || {
            vec![Launch::new("m2-no-such-player", &[]), stand_in()]
        })
        .unwrap();
        let shared = out.shared.clone();
        let began = Instant::now();
        while shared.child().is_none() {
            assert!(began.elapsed() < Duration::from_secs(20), "no player");
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(100));
        // Still running: it is the stand-in, reading.
        let running = shared.child().as_mut().map(|c| c.try_wait().unwrap());
        assert_eq!(running, Some(None));
        let closing = Instant::now();
        drop(out);
        assert!(closing.elapsed() < Duration::from_secs(5));
        assert!(shared.child().is_none());
        // The thread is gone: only this handle is left.
        assert_eq!(Arc::strong_count(&shared), 1);
    }

    #[test]
    fn a_player_that_dies_leaves_the_thread_ended() {
        let shared = shared();
        // The test program itself, told to list nothing: it exits at once.
        let me = std::env::current_exe().unwrap();
        let gone = Launch::new(me.to_str().unwrap(), &["--list", "m2-no-such-test"]);
        let began = Instant::now();
        shared.run(vec![gone]);
        assert!(began.elapsed() < Duration::from_secs(20));
        assert!(shared.child().is_none());
    }
}
