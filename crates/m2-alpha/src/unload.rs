//! The old world's unloading, step by step in the log, and a watchdog that
//! names the step it is stuck in.
//!
//! Invented: nothing here is the original game's. The 360 leaves play
//! through a game-flow state of its own, `Unloading` (0x7D0B162C; Enter
//! 0x822101F8, Update 0x82210480), under its loading movie; the port drops
//! the whole of play at once and starts again
//! (`docs/fidelity/game-flow.md`).
//!
//! It is here for the hang of the 2026-12-24 play test: the third Quit of
//! one run never came back, with one core busy, and nothing in the log said
//! where (`docs/fidelity/gaps/quit-hang.md`). It finds a hang; it does not
//! end one.

use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a step may take before the watchdog speaks, and how often it
/// says so again. The slowest whole unloading in the play test's log that
/// ended took 7.4 s.
const PATIENCE: Duration = Duration::from_secs(10);
const AGAIN: Duration = Duration::from_secs(30);

/// Where a line goes: the log, or a test's list.
type Say = Arc<dyn Fn(String) + Send + Sync>;

/// The step under way and when it began.
type Now = Arc<Mutex<(&'static str, Instant)>>;

/// An unloading under way. Dropped, its watchdog ends.
pub struct Unload {
    now: Now,
    say: Say,
    began: Instant,
    /// Never sent on: the watchdog ends as it closes.
    _watched: Sender<()>,
}

impl std::fmt::Debug for Unload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Unload").finish_non_exhaustive()
    }
}

impl Unload {
    /// Starts at `step`, logging to standard error.
    pub fn start(step: &'static str) -> Self {
        let say: Say = Arc::new(|line| eprintln!("{line}"));
        Self::start_with(step, say, PATIENCE, AGAIN)
    }

    fn start_with(step: &'static str, say: Say, patience: Duration, again: Duration) -> Self {
        let began = Instant::now();
        let now: Now = Arc::new(Mutex::new((step, began)));
        let (watched, done) = channel();
        say(format!("unload: {step}"));
        let (theirs, heard) = (now.clone(), say.clone());
        let spawned = std::thread::Builder::new()
            .name("unload watch".into())
            .spawn(move || watch(&theirs, &done, &heard, patience, again));
        if let Err(e) = spawned {
            say(format!("unload: no watchdog ({e})"));
        }
        Self {
            now,
            say,
            began,
            _watched: watched,
        }
    }

    /// The step under way is over and `step` begins. Said before it runs,
    /// so the log's last line names a step that never ends.
    pub fn step(&self, step: &'static str) {
        let (last, since) = std::mem::replace(
            &mut *self.now.lock().unwrap_or_else(|e| e.into_inner()),
            (step, Instant::now()),
        );
        (self.say)(format!(
            "unload: {step} ({last} took {:.1?})",
            since.elapsed()
        ));
    }

    /// Runs `f` as `step`.
    pub fn run<T>(&self, step: &'static str, f: impl FnOnce() -> T) -> T {
        self.step(step);
        f()
    }

    /// All done.
    pub fn finish(self) {
        let (last, since) = *self.now.lock().unwrap_or_else(|e| e.into_inner());
        (self.say)(format!(
            "unload: done in {:.1?} ({last} took {:.1?})",
            self.began.elapsed(),
            since.elapsed()
        ));
    }
}

/// The watchdog: says which step is stuck, until the unloading ends.
fn watch(now: &Now, done: &Receiver<()>, say: &Say, patience: Duration, again: Duration) {
    // The step last spoken of (by when it began), and when to speak again.
    let mut told: Option<(Instant, Instant)> = None;
    loop {
        let (step, since) = *now.lock().unwrap_or_else(|e| e.into_inner());
        let due = match told {
            Some((of, next)) if of == since => next,
            _ => since + patience,
        };
        let wait = due.saturating_duration_since(Instant::now());
        if wait.is_zero() {
            say(format!(
                "unload: STUCK? still at \"{step}\" after {:.1} s (process {}); a stack trace \
                 taken now shows where",
                since.elapsed().as_secs_f32(),
                std::process::id()
            ));
            for line in threads(Path::new("/proc/self/task")) {
                say(format!("unload: thread {line}"));
            }
            told = Some((since, Instant::now() + again));
        } else if done.recv_timeout(wait.min(patience)) != Err(RecvTimeoutError::Timeout) {
            return;
        }
    }
}

/// The process's threads as Linux lists them under `tasks`: what each is
/// called, whether it runs, and its processor time so far. Empty elsewhere.
fn threads(tasks: &Path) -> Vec<String> {
    let Ok(dir) = std::fs::read_dir(tasks) else {
        return Vec::new();
    };
    dir.flatten()
        .filter_map(|e| thread(&std::fs::read_to_string(e.path().join("stat")).ok()?))
        .collect()
}

/// One thread's `stat` line (proc(5)): `id (name) state ...`, the user and
/// system time its 14th and 15th fields. The name may hold spaces and
/// brackets, so the fields are counted from the last bracket.
fn thread(stat: &str) -> Option<String> {
    let (id, rest) = stat.split_once(" (")?;
    let (name, rest) = rest.rsplit_once(") ")?;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    Some(format!(
        "{id} \"{name}\": state {}, {} ticks in the program, {} in the system",
        fields.first()?,
        fields.get(11)?,
        fields.get(12)?
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard() -> (Say, Arc<Mutex<Vec<String>>>) {
        let lines: Arc<Mutex<Vec<String>>> = Arc::default();
        let to = lines.clone();
        (Arc::new(move |l| to.lock().unwrap().push(l)), lines)
    }

    /// Waits for a line `wanted` accepts; the test fails after 20 s.
    fn wait_for(lines: &Mutex<Vec<String>>, wanted: impl Fn(&[String]) -> bool) {
        let limit = Instant::now() + Duration::from_secs(20);
        while !wanted(&lines.lock().unwrap()) {
            assert!(Instant::now() < limit, "{:?}", lines.lock().unwrap());
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn a_stuck_step_is_named_and_named_again() {
        let (say, lines) = heard();
        let ms = Duration::from_millis;
        let u = Unload::start_with("the first", say, ms(30), ms(30));
        u.run("the world", || {
            wait_for(&lines, |l| {
                l.iter()
                    .filter(|l| l.contains("STUCK? still at \"the world\""))
                    .count()
                    >= 2
            });
        });
        u.finish();
    }

    #[test]
    fn each_step_is_said_as_it_begins_and_a_quick_one_is_not_stuck() {
        let (say, lines) = heard();
        let long = Duration::from_secs(60);
        let u = Unload::start_with("the first", say, long, long);
        u.run("the second", || {
            let said = lines.lock().unwrap();
            assert_eq!(said[0], "unload: the first");
            assert!(said[1].starts_with("unload: the second (the first took "));
        });
        // Its watchdog's hold on `lines` goes with the thread.
        u.finish();
        wait_for(&lines, |l| l.len() == 3);
        assert!(lines.lock().unwrap()[2].starts_with("unload: done in "));
        let limit = Instant::now() + Duration::from_secs(20);
        while Arc::strong_count(&lines) > 1 {
            assert!(Instant::now() < limit, "the watchdog did not end");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// The graphics and sound of a run, made, drawn with and let go five
    /// times in one process, in [`Running::let_go`](crate::Running)'s order
    /// (the play test hung at the third). No game files: no island, no
    /// scripts, no window or its presents, so passing does not clear those.
    #[test]
    fn the_graphics_and_sound_go_five_times_in_one_process() {
        use m2_render::{RenderBackend as _, View, gpu::WgpuBackend};
        let (say, lines) = heard();
        for quit in 1..=5 {
            let mut backend = match WgpuBackend::headless(64, 64) {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("skipping: no GPU adapter ({e})");
                    return;
                }
            };
            let mut hud = crate::ui::Hud::new();
            let mut audio = crate::sound::GameAudio::silent(None);
            for _ in 0..3 {
                let _ = hud.build_screen(egui::RawInput::default(), |ui| {
                    ui.label("quit");
                });
                let view = View::perspective(
                    m2_math::glam::Vec3::ZERO,
                    m2_math::glam::Vec3::NEG_Z,
                    1.0,
                    1.0,
                    1.0,
                    100.0,
                );
                backend.begin_frame(&view).unwrap();
                backend.end_frame_with(&mut |t| hud.paint(t)).unwrap();
            }
            let u = Unload::start_with("the last frame", say.clone(), PATIENCE, AGAIN);
            u.run("the renderer", || drop(backend));
            u.run("the sound's output", || audio.out.close());
            u.run("the rest of the sound", || drop(audio));
            hud.let_go(&u);
            u.finish();
            let said = lines.lock().unwrap();
            let done = said.iter().filter(|l| l.contains("unload: done")).count();
            assert_eq!(done, quit, "{said:?}");
        }
    }

    #[test]
    fn a_threads_line_is_read_whatever_its_name() {
        let stat = "42 (game (hud) x) R 1 42 42 0 -1 4194560 9 0 0 0 731 25 0 0 20 0 5 0 100";
        assert_eq!(
            thread(stat).as_deref(),
            Some("42 \"game (hud) x\": state R, 731 ticks in the program, 25 in the system")
        );
        assert_eq!(thread("nonsense"), None);
        assert!(threads(Path::new("no such folder")).is_empty());
    }
}
