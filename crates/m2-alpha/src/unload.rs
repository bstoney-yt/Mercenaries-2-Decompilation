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
//! where (`docs/fidelity/gaps/quit-hang.md`).
//!
//! Finding a stuck step does not free it: the main thread waits in it, in
//! some places without end (the graphics library waits for the device to be
//! idle, the renderer for the thread presenting its last frame). So a
//! player's quit has a limit too, after which the process is ended from
//! another thread: [`EXIT_LIMIT`] where the program is closing anyway
//! ([`leave`]), [`FRONT_END_LIMIT`] on the way back to the main menu, for
//! play's going and again for the start after it. The limit is set before
//! the quit is even logged. From then on only: a log that takes nothing
//! stops the game at its next line, whether or not a quit follows.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// How long a step may take before the watchdog speaks, and how often it
/// says so again. The slowest whole unloading in the play test's log that
/// ended took 7.4 s.
const PATIENCE: Duration = Duration::from_secs(10);
const AGAIN: Duration = Duration::from_secs(30);

/// How long the program may take to close once the player has asked it to.
/// Everything the player keeps is written by then (saves and settings as
/// they are made), and the system takes back the rest.
const EXIT_LIMIT: Duration = Duration::from_secs(15);

/// How long play may take to go on the way back to the main menu, and then
/// the start at it, before the program ends instead: far longer than the slowest that ended
/// (7.4 s) and the 92 s the hung one was watched for.
pub const FRONT_END_LIMIT: Duration = Duration::from_secs(180);

/// How long the last words may take to reach the log: more than
/// [`crate::errlog::finish`] gives a stalled one.
const LAST_WORDS: Duration = Duration::from_secs(7);

/// Where a line goes: the log, or a test's list.
type Say = Arc<dyn Fn(String) + Send + Sync>;

/// The step under way and when it began.
type Now = Arc<Mutex<(&'static str, Instant)>>;

/// An unloading under way. Dropped, its watchdog ends and its limit is off.
pub struct Unload {
    now: Now,
    say: Say,
    began: Instant,
    /// Never sent on: closed, the limit is off.
    limit: Option<Sender<()>>,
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
        Self::start_with(step, to_log(), PATIENCE, AGAIN, None)
    }

    /// As [`start`](Self::start), the process ending with `code` if this
    /// still stands `after` from now.
    pub fn start_limited(step: &'static str, after: Duration, code: i32) -> Self {
        let limit = Some((checked(after), end_with(code)));
        Self::start_with(step, to_log(), PATIENCE, AGAIN, limit)
    }

    fn start_with(
        step: &'static str,
        say: Say,
        patience: Duration,
        again: Duration,
        limit: Option<(Duration, End)>,
    ) -> Self {
        let began = Instant::now();
        let now: Now = Arc::new(Mutex::new((step, began)));
        // Before the first word: a log that takes nothing holds it up.
        let limit = limit.and_then(|(after, end)| limit_to(after, &now, &say, end));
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
            limit,
            _watched: watched,
        }
    }

    /// Sets the limit anew, in place of the one there was.
    pub fn limit(&mut self, after: Duration, code: i32) {
        self.limit = limit_to(checked(after), &self.now, &self.say, end_with(code));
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
        if CHECK.get().is_some_and(|c| c.stuck_at == Some(step)) {
            stand_still();
        }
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

/// Lines to standard error.
fn to_log() -> Say {
    Arc::new(|line| eprintln!("{line}"))
}

/// What ends the process, or tells a test it would have.
type End = Box<dyn FnOnce() + Send>;

fn end_with(code: i32) -> End {
    Box::new(move || m2_sys::process::end_now(code))
}

/// Calls `end` on a thread of its own `after` from now, the step under way
/// said first, unless what it returns is dropped before.
fn limit_to(after: Duration, now: &Now, say: &Say, end: End) -> Option<Sender<()>> {
    let (running, done) = channel();
    let (now, heard) = (now.clone(), say.clone());
    let spawned = std::thread::Builder::new()
        .name("quit limit".into())
        .spawn(move || {
            if done.recv_timeout(after) != Err(RecvTimeoutError::Timeout)
                || STAYING.load(Ordering::SeqCst)
            {
                return;
            }
            // Said on another thread again: the log may be what is stuck.
            let (saying, said) = channel::<()>();
            let words = std::thread::Builder::new().spawn(move || {
                let _saying = saying;
                let (step, since) = *now.lock().unwrap_or_else(|e| e.into_inner());
                heard(format!(
                    "unload: GIVEN UP at \"{step}\" after {:.1} s in it, its limit {:.1} s; \
                     the program ends here",
                    since.elapsed().as_secs_f32(),
                    after.as_secs_f32(),
                ));
                crate::errlog::finish();
            });
            if words.is_ok() {
                let _ = said.recv_timeout(LAST_WORDS);
            }
            end();
        });
    match spawned {
        Ok(_) => Some(running),
        Err(e) => {
            say(format!("unload: no limit ({e})"));
            None
        }
    }
}

/// The program's own closing, from the player's quit to the process's end.
static LEAVING: Mutex<Option<Unload>> = Mutex::new(None);

fn leaving() -> MutexGuard<'static, Option<Unload>> {
    LEAVING.lock().unwrap_or_else(|e| e.into_inner())
}

/// The player quits the program: whatever its closing gets stuck in, the
/// process ends within [`EXIT_LIMIT`]. Asked again, the first stands.
pub fn leave() {
    leaving().get_or_insert_with(|| Unload::start_limited("the last frame", EXIT_LIMIT, 0));
}

/// The closing under way, to say its steps; one without a limit if nobody
/// asked for it (an error ends the program).
pub fn take_leave() -> Unload {
    let asked = leaving().take();
    asked.unwrap_or_else(|| Unload::start("closing"))
}

/// All is let go but the log: `unload`, with its limit, stands until the
/// process ends.
pub fn last_step(unload: Unload) {
    unload.step("the log and the process's end");
    *leaving() = Some(unload);
}

/// Ends the process, its log written out, if it closed as a player's quit
/// does ([`last_step`]); else does nothing. Not by returning from `main`:
/// Windows ends every other thread first then, the limit's too, and only
/// then runs the libraries' own clean-up, where a hang would have no end.
pub fn end_if_closed() {
    if leaving().is_none() {
        return;
    }
    let _ = std::io::Write::flush(&mut std::io::stdout());
    crate::errlog::finish();
    m2_sys::process::end_now(0);
}

/// Set for good by [`stay`].
static STAYING: AtomicBool = AtomicBool::new(false);

/// The process has something to tell the player yet (a crash's message
/// box, which waits for them): no quit's limit ends it any more.
pub fn stay() {
    STAYING.store(true, Ordering::SeqCst);
}

/// `--quit-limit-check`: a quit made to get stuck, and where. The process
/// must end all the same (the integration test `quit_ends` runs each).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stuck {
    /// In a step of its own, no window opened.
    Step,
    /// Closing the program, as the renderer goes.
    Exit,
    /// On the way to the front end, as the renderer goes.
    Menu,
    /// On the way to the front end, as the game starts again.
    Rebuild,
    /// Closing the program, the log taking nothing.
    LogExit,
    /// On the way to the front end, the log taking nothing.
    LogMenu,
    /// Closed, in what the process's ordinary end would run.
    End,
}

impl Stuck {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "step" => Self::Step,
            "exit" => Self::Exit,
            "menu" => Self::Menu,
            "rebuild" => Self::Rebuild,
            "log-exit" => Self::LogExit,
            "log-menu" => Self::LogMenu,
            "end" => Self::End,
            _ => return None,
        })
    }

    /// The quit goes to the front end rather than closing the program.
    pub fn to_menu(self) -> bool {
        matches!(self, Self::Menu | Self::Rebuild | Self::LogMenu)
    }
}

/// What a check changes of every limit and step.
struct Check {
    limit: Duration,
    stuck_at: Option<&'static str>,
}

static CHECK: OnceLock<Check> = OnceLock::new();

/// `limit`, or a check's shorter one.
fn checked(limit: Duration) -> Duration {
    CHECK.get().map_or(limit, |c| c.limit)
}

fn stand_still() -> ! {
    loop {
        std::thread::park();
    }
}

/// Sets `stuck` up, before the window opens; for [`Stuck::Step`] it is
/// the whole check.
pub fn check(stuck: Stuck) {
    const STEP: &str = "a step that never ends";
    // The end's hang is past the limit: it must not be what ends it.
    let seconds = if stuck == Stuck::End { 600 } else { 5 };
    let _ = CHECK.set(Check {
        limit: Duration::from_secs(seconds),
        stuck_at: match stuck {
            Stuck::Step => Some(STEP),
            Stuck::Exit | Stuck::Menu => Some("the renderer"),
            Stuck::Rebuild => Some(NEW_WORLD),
            Stuck::LogExit | Stuck::LogMenu | Stuck::End => None,
        },
    });
    if stuck == Stuck::Step {
        leave();
        take_leave().step(STEP);
    }
    #[cfg(windows)]
    if stuck == Stuck::End {
        m2_sys::process::hang_at_exit();
    }
}

/// The check's quit is next. For the log's checks, writes to the log until
/// it takes nothing (the test stops reading at the first line here).
pub fn before_checked_quit(stuck: Stuck) {
    eprintln!("quit-limit-check: quitting");
    if !matches!(stuck, Stuck::LogExit | Stuck::LogMenu) {
        return;
    }
    let lines = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let written = lines.clone();
    std::thread::spawn(move || {
        loop {
            eprintln!("quit-limit-check: filling the log");
            written.fetch_add(1, Ordering::SeqCst);
        }
    });
    let mut last = 0;
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let now = lines.load(Ordering::SeqCst);
        if now > 0 && now == last {
            return;
        }
        last = now;
    }
}

/// The step in which the game starts again after play has gone.
pub const NEW_WORLD: &str = "the new world starting";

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
        let u = Unload::start_with("the first", say, ms(30), ms(30), None);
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

    /// A limited unloading, and what hears that the process would end.
    fn limited(say: Say, after: Duration) -> (Unload, Receiver<()>) {
        let long = Duration::from_secs(60);
        let (ends, ended) = channel();
        let end: End = Box::new(move || ends.send(()).unwrap());
        let u = Unload::start_with("the first", say, long, long, Some((after, end)));
        (u, ended)
    }

    #[test]
    fn a_quit_past_its_limit_ends_and_names_the_step() {
        let (say, lines) = heard();
        let (u, ended) = limited(say, Duration::from_millis(50));
        u.run("the renderer", || {
            assert_eq!(ended.recv_timeout(Duration::from_secs(20)), Ok(()));
        });
        let said = lines.lock().unwrap();
        assert!(said[2].contains("GIVEN UP at \"the renderer\""), "{said:?}");
    }

    /// The first line blocks for good, as it does when standard error is a
    /// full pipe nobody reads: the limit is set before it.
    #[test]
    fn a_log_that_takes_nothing_does_not_hold_the_limit_up() {
        let (ends, ended) = channel();
        std::thread::spawn(move || {
            let stuck: Say = Arc::new(|_| {
                loop {
                    std::thread::park();
                }
            });
            let end: End = Box::new(move || ends.send(()).unwrap());
            let long = Duration::from_secs(60);
            let limit = Some((Duration::from_millis(50), end));
            Unload::start_with("the first", stuck, long, long, limit)
        });
        let limit = LAST_WORDS + Duration::from_secs(20);
        assert_eq!(ended.recv_timeout(limit), Ok(()));
    }

    #[test]
    fn a_quit_done_in_time_ends_nothing() {
        let after = Duration::from_millis(200);
        let (u, ended) = limited(heard().0, after);
        u.finish();
        // The limit's thread went, and what would have ended it with it.
        let gone = Err(RecvTimeoutError::Disconnected);
        assert_eq!(ended.recv_timeout(Duration::from_secs(20)), gone);
    }

    #[test]
    fn each_step_is_said_as_it_begins_and_a_quick_one_is_not_stuck() {
        let (say, lines) = heard();
        let long = Duration::from_secs(60);
        let u = Unload::start_with("the first", say, long, long, None);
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
            let u = Unload::start_with("the last frame", say.clone(), PATIENCE, AGAIN, None);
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
