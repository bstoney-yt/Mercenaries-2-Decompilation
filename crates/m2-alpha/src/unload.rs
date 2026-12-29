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
//! another thread ([`QUIT_LIMIT`]): where the program is closing anyway
//! ([`leave`]), and on the way back to the main menu and the start at it.
//! It is for one step, not for the quit as a whole: on a
//! slow machine a quit may take as long as it needs while its steps end.
//! The limit is set before the quit is even logged. From then on only: a
//! log that takes nothing stops the game at its next line, whether or not a
//! quit follows.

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

/// How long one step of a player's quit may take before the program ends
/// instead, as it closes or on the way back to the main menu (the start at
/// it too). Far longer than the slowest whole unloading of play that ended
/// (7.4 s), the 92 s the hung one was watched for, and the 22 s the renderer
/// alone took to go, by itself, on a software driver (Microsoft Basic Render
/// Driver, debug build). Everything the player keeps is written by then
/// (saves and settings as they are made).
pub const QUIT_LIMIT: Duration = Duration::from_secs(180);

/// How often a limit looks at the step under way.
const LOOK: Duration = Duration::from_millis(250);

/// How long the last words may take to reach the log: more than
/// [`crate::errlog::finish`] gives a stalled one.
const LAST_WORDS: Duration = Duration::from_secs(7);

/// Where a line goes: the log, or a test's list.
type Say = Arc<dyn Fn(String) + Send + Sync>;

/// The step under way and when it began.
type Now = Arc<Mutex<(&'static str, Instant)>>;

/// What a limit's time is read from: the system's clock, or a test's.
type Clock = Arc<dyn Fn() -> Instant + Send + Sync>;

/// An unloading under way. Dropped, its watchdog ends and its limit is off.
pub struct Unload {
    now: Now,
    clock: Clock,
    say: Say,
    began: Instant,
    /// Never sent on: closed, the limit is off.
    _limit: Option<Sender<()>>,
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
    /// is still in the same step `after` from that step's beginning.
    pub fn start_limited(step: &'static str, after: Duration, code: i32) -> Self {
        let end: End = Box::new(move || m2_sys::process::end_now(code));
        Self::start_with(step, to_log(), PATIENCE, AGAIN, Some((after, end)))
    }

    fn start_with(
        step: &'static str,
        say: Say,
        patience: Duration,
        again: Duration,
        limit: Option<(Duration, End)>,
    ) -> Self {
        Self::start_by(Arc::new(Instant::now), step, say, patience, again, limit)
    }

    fn start_by(
        clock: Clock,
        step: &'static str,
        say: Say,
        patience: Duration,
        again: Duration,
        limit: Option<(Duration, End)>,
    ) -> Self {
        let began = clock();
        let now: Now = Arc::new(Mutex::new((step, began)));
        // Before the first word: a log that takes nothing holds it up.
        let limit = limit.and_then(|(after, end)| limit_to(after, &now, &clock, &say, end));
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
            clock,
            say,
            began,
            _limit: limit,
            _watched: watched,
        }
    }

    /// The step under way is over and `step` begins. Said before it runs,
    /// so the log's last line names a step that never ends. The limit
    /// counts anew from here.
    pub fn step(&self, step: &'static str) {
        let (last, since) = std::mem::replace(
            &mut *self.now.lock().unwrap_or_else(|e| e.into_inner()),
            (step, (self.clock)()),
        );
        (self.say)(format!(
            "unload: {step} ({last} took {:.1?})",
            since.elapsed()
        ));
        if let Some(check) = CHECK.get() {
            if check.slow_at == Some(step) {
                std::thread::sleep(CHECK_SLOW);
            }
            if check.stuck_at == Some(step) {
                stand_still();
            }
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

/// Calls `end` on a thread of its own once one step has taken `after`, the
/// step said first, unless what it returns is dropped before.
fn limit_to(after: Duration, now: &Now, clock: &Clock, say: &Say, end: End) -> Option<Sender<()>> {
    let (running, done) = channel();
    let (now, clock, heard) = (now.clone(), clock.clone(), say.clone());
    let spawned = std::thread::Builder::new()
        .name("quit limit".into())
        .spawn(move || {
            let (step, spent, limit) = loop {
                let (step, since) = *now.lock().unwrap_or_else(|e| e.into_inner());
                let spent = clock().saturating_duration_since(since);
                let limit = checked(step, after);
                let left = limit.saturating_sub(spent);
                if left.is_zero() {
                    break (step, spent, limit);
                }
                if done.recv_timeout(left.min(LOOK)) != Err(RecvTimeoutError::Timeout) {
                    return;
                }
            };
            if STAYING.load(Ordering::SeqCst) {
                return;
            }
            // Said on another thread again: the log may be what is stuck.
            let (saying, said) = channel::<()>();
            let words = std::thread::Builder::new().spawn(move || {
                let _saying = saying;
                heard(format!(
                    "unload: GIVEN UP at \"{step}\" after {:.1} s in it, its limit {:.1} s; \
                     the program ends here",
                    spent.as_secs_f32(),
                    limit.as_secs_f32(),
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

/// The player quits the program: whatever step its closing gets stuck in,
/// the process ends [`QUIT_LIMIT`] after that step began. Asked again, the
/// first stands.
pub fn leave() {
    leaving().get_or_insert_with(|| Unload::start_limited("the last frame", QUIT_LIMIT, 0));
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
    /// As [`Rebuild`](Self::Rebuild), after a renderer that is slow to go
    /// but does.
    Slow,
    /// As [`Step`](Self::Step), the log taking nothing from the start: where
    /// the game writes to standard error itself (not on Windows), the
    /// quit's first line is what gets stuck, before that step.
    LogStep,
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
            "slow" => Self::Slow,
            "log-step" => Self::LogStep,
            "log-exit" => Self::LogExit,
            "log-menu" => Self::LogMenu,
            "end" => Self::End,
            _ => return None,
        })
    }

    /// The quit goes to the front end rather than closing the program.
    pub fn to_menu(self) -> bool {
        matches!(
            self,
            Self::Menu | Self::Rebuild | Self::Slow | Self::LogMenu
        )
    }
}

/// A check's limit where it gets stuck, and in every other step: that step
/// ends by itself, however slow the machine, so no limit may meet it (the
/// test gives up on the process long before).
const CHECK_SHORT: Duration = Duration::from_secs(2);
const CHECK_FAR: Duration = Duration::from_secs(3600);

/// How long [`Stuck::Slow`]'s slow step takes at least: past the short
/// limit.
const CHECK_SLOW: Duration = Duration::from_secs(4);

/// What a check changes of the steps and their limits.
struct Check {
    stuck_at: Option<&'static str>,
    slow_at: Option<&'static str>,
    /// The log is what gets stuck, so any step may be the one.
    stuck_log: bool,
}

static CHECK: OnceLock<Check> = OnceLock::new();

/// [`Stuck::Step`]'s own step.
const CHECK_STEP: &str = "a step that never ends";

impl Check {
    fn of(stuck: Stuck) -> Self {
        const RENDERER: &str = "the renderer";
        Self {
            stuck_at: match stuck {
                Stuck::Step | Stuck::LogStep => Some(CHECK_STEP),
                Stuck::Exit | Stuck::Menu => Some(RENDERER),
                Stuck::Rebuild | Stuck::Slow => Some(NEW_WORLD),
                Stuck::LogExit | Stuck::LogMenu | Stuck::End => None,
            },
            slow_at: (stuck == Stuck::Slow).then_some(RENDERER),
            stuck_log: matches!(stuck, Stuck::LogStep | Stuck::LogExit | Stuck::LogMenu),
        }
    }

    fn limit(&self, step: &str) -> Duration {
        if self.stuck_log || self.stuck_at == Some(step) {
            CHECK_SHORT
        } else {
            CHECK_FAR
        }
    }
}

/// The limit of `step`: `limit`, or a check's.
fn checked(step: &str, limit: Duration) -> Duration {
    CHECK.get().map_or(limit, |c| c.limit(step))
}

fn stand_still() -> ! {
    loop {
        std::thread::park();
    }
}

/// Sets `stuck` up, before the window opens; for [`Stuck::Step`] and
/// [`Stuck::LogStep`] it is the whole check.
pub fn check(stuck: Stuck) {
    let _ = CHECK.set(Check::of(stuck));
    if matches!(stuck, Stuck::Step | Stuck::LogStep) {
        leave();
        take_leave().step(CHECK_STEP);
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

/// The first step of the game's start after play has gone.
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
    use std::sync::atomic::AtomicU64;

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

    /// A clock that stands still but for the test, and counts how often it
    /// is read.
    #[derive(Clone, Default)]
    struct TestClock {
        seconds: Arc<AtomicU64>,
        looks: Arc<AtomicU64>,
    }

    impl TestClock {
        fn clock(&self) -> Clock {
            let (mine, base) = (self.clone(), Instant::now());
            Arc::new(move || {
                let now = base + Duration::from_secs(mine.seconds.load(Ordering::SeqCst));
                mine.looks.fetch_add(1, Ordering::SeqCst);
                now
            })
        }

        fn pass(&self, seconds: u64) {
            self.seconds.fetch_add(seconds, Ordering::SeqCst);
        }

        /// Waits until the limit has looked at the time as it is now, and
        /// gone on. The 60 s only bound a hang.
        fn looked_at(&self, ended: &Receiver<()>, step: &str) {
            let from = self.looks.load(Ordering::SeqCst);
            let until = Instant::now() + Duration::from_secs(60);
            while self.looks.load(Ordering::SeqCst) < from + 2 {
                assert!(ended.try_recv().is_err(), "ended in {step}");
                assert!(Instant::now() < until, "the limit stopped looking");
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }

    /// As [`limited`], by `time`.
    fn limited_by(time: &TestClock, say: Say, after: Duration) -> (Unload, Receiver<()>) {
        let long = Duration::from_secs(600);
        let (ends, ended) = channel();
        let end: End = Box::new(move || ends.send(()).unwrap());
        let limit = Some((after, end));
        let u = Unload::start_by(time.clock(), "the first", say, long, long, limit);
        (u, ended)
    }

    /// The limit is a step's, not the quit's: three steps of 9 s each, by a
    /// clock of the test's own, stay under a limit of 10 s, and the third
    /// ends the program only once it has taken 10 s itself.
    #[test]
    fn a_slow_quit_whose_steps_each_end_in_time_is_not_ended() {
        let (say, lines) = heard();
        let time = TestClock::default();
        let (u, ended) = limited_by(&time, say, Duration::from_secs(10));
        for next in ["the second", "the third"] {
            time.pass(9);
            time.looked_at(&ended, "a step of 9 s");
            u.step(next);
            time.looked_at(&ended, next);
        }
        time.pass(9);
        time.looked_at(&ended, "the third, 9 s in");
        time.pass(1);
        assert_eq!(ended.recv_timeout(Duration::from_secs(60)), Ok(()));
        let said = lines.lock().unwrap();
        let last = said.last().unwrap();
        assert!(
            last.contains("GIVEN UP at \"the third\" after 10.0 s"),
            "{said:?}"
        );
    }

    /// A log that takes nothing may hold the quit up in any step, its first
    /// one too; without that, only the step made to get stuck is short.
    #[test]
    fn a_checks_limit_is_short_wherever_it_can_get_stuck_and_only_there() {
        for stuck in [Stuck::LogStep, Stuck::LogExit, Stuck::LogMenu] {
            for step in ["the last frame", "the renderer", CHECK_STEP, NEW_WORLD] {
                assert_eq!(
                    Check::of(stuck).limit(step),
                    CHECK_SHORT,
                    "{stuck:?}, {step}"
                );
            }
        }
        for (stuck, at) in [
            (Stuck::Step, CHECK_STEP),
            (Stuck::Exit, "the renderer"),
            (Stuck::Menu, "the renderer"),
            (Stuck::Rebuild, NEW_WORLD),
            (Stuck::Slow, NEW_WORLD),
        ] {
            for step in ["the last frame", "the renderer", CHECK_STEP, NEW_WORLD] {
                let want = if step == at { CHECK_SHORT } else { CHECK_FAR };
                assert_eq!(Check::of(stuck).limit(step), want, "{stuck:?}, {step}");
            }
        }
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

    /// Done 9 s into a limit of 10 s, by a clock of the test's own: however
    /// slow the machine, the quit is in time.
    #[test]
    fn a_quit_done_in_time_ends_nothing() {
        let time = TestClock::default();
        let (u, ended) = limited_by(&time, heard().0, Duration::from_secs(10));
        time.pass(9);
        time.looked_at(&ended, "a quit in time");
        u.finish();
        // The limit's thread went, and what would have ended it with it.
        let gone = Err(RecvTimeoutError::Disconnected);
        assert_eq!(ended.recv_timeout(Duration::from_secs(60)), gone);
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
