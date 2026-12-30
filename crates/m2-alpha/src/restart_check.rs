//! `--restart-check`: the game goes back to its main menu and loads a save
//! in play, in its window, with the stack Windows gives the main thread
//! (`docs/fidelity/gaps/quit-stack-overflow.md`). Invented: a check's.
//!
//! With the game's files it is the whole game (`--alpha`): New Game, a save,
//! Quit, the main menu, that save from there, that save loaded in play, Quit
//! and the main menu again. It passes only if the menus came up after each
//! Quit and play started from the save both times.
//!
//! `--restart-check-empty` uses no game files: there are no menus, no scripts and nobody to save: the empty
//! world is started again as Quit does, as loading a save does (one written
//! here, and read by the start), and as Quit does.
//!
//! Both ways each start after the first must also make its world no deeper
//! in the stack than [`DEEPEST`] ([`crate::stack`]).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::mission::MissionLink;
use crate::{Again, Running, errlog, flow, save, stack, unload, write_save};

/// The check's stack in the build that is played: what Windows gives the
/// main thread, 1 MB. A debug build has more, so that one which holds too
/// much gets as far as being measured at a restart: before the fix its first
/// start alone took more than 1 MB.
pub const STACK: usize = if cfg!(debug_assertions) {
    8 << 20
} else {
    1 << 20
};

/// How deep in the stack a restart may make its world: some 100 KB more than
/// it did when this was set (165 KB, and 279 KB in a debug build, whose frames
/// are larger).
const DEEPEST: usize = if cfg!(debug_assertions) {
    384 << 10
} else {
    256 << 10
};

/// Frames drawn before each restart where there is no play to wait for, and
/// how long any step may take.
const FRAMES: u32 = 10;
const LIMIT: Duration = Duration::from_secs(240);

/// The restarts: a quit, a load and a quit.
const RESTARTS: u32 = 3;

#[derive(Clone, Copy, Debug)]
pub struct RestartCheck {
    restarts: u32,
    /// Frames since the last start, and when the step under way began.
    frames: u32,
    since: Instant,
    /// Starts of play that had the save.
    loaded: u32,
    /// Left the menus for play since the last start.
    started: bool,
}

impl Default for RestartCheck {
    fn default() -> Self {
        Self {
            restarts: 0,
            frames: 0,
            since: Instant::now(),
            loaded: 0,
            started: false,
        }
    }
}

fn fail(why: &str) -> ! {
    eprintln!("restart-check: FAIL {why}");
    errlog::exit(1);
}

fn save_path() -> PathBuf {
    std::env::temp_dir().join("m2-alpha-restart-check.sav")
}

impl RestartCheck {
    /// Play starts from a save that was read.
    pub fn save_loaded(&mut self) {
        self.loaded += 1;
        eprintln!("restart-check: the save is loaded ({})", self.loaded);
    }

    /// How deep the start before this first frame made its world.
    fn judge_depth(self) {
        let deepest = stack::take_deepest();
        let kb = deepest.div_ceil(1024);
        if self.restarts == 0 {
            eprintln!("restart-check: the first start made its world {kb} KB down the stack");
            return;
        }
        let n = self.restarts;
        eprintln!("restart-check: restart {n} made its world {kb} KB down the stack");
        if deepest == 0 {
            fail("nothing was measured");
        }
        if deepest > DEEPEST {
            fail(&format!(
                "restart {n} made its world {kb} KB down the stack, more than {} KB",
                DEEPEST >> 10
            ));
        }
    }
}

impl Running {
    /// `--restart-check`, once a frame.
    pub fn step_restart_check(&mut self) {
        let Some(mut check) = self.restart_check else {
            return;
        };
        if check.frames == 0 {
            check.judge_depth();
        }
        check.frames += 1;
        if check.since.elapsed() > LIMIT {
            fail(&format!(
                "stuck {:.0} s after restart {}, play started since: {}",
                check.since.elapsed().as_secs_f32(),
                check.restarts,
                check.started
            ));
        }
        self.restart_check = Some(check);
        if self.flow.is_some() {
            self.step_whole_game(check);
        } else if check.frames >= FRAMES {
            self.step_no_files(check);
        }
    }

    fn step_whole_game(&mut self, mut check: RestartCheck) {
        let Some(flow) = &mut self.flow else { return };
        if !check.started {
            if !flow.menus_up() {
                return;
            }
            if check.restarts > 0 {
                eprintln!(
                    "restart-check: the main menu is up after restart {}",
                    check.restarts
                );
            }
            match check.restarts {
                0 => self.start = Some(flow::Start::NewGame),
                1 => self.start_save = Some(save_path()),
                _ => {
                    eprintln!(
                        "restart-check: PASS the whole game: the main menu after both \
                         quits, a save loaded from it and one in play; {} KB of stack",
                        STACK >> 10
                    );
                    errlog::exit(0);
                }
            }
            check.started = true;
            check.since = Instant::now();
            self.restart_check = Some(check);
            return;
        }
        if flow.at_front_end() {
            return;
        }
        if flow.holds() {
            // A movie the scripts wait on: skipped, as by a key.
            flow.tap();
            return;
        }
        // The save needs the scripts' part.
        let scripts = self.mission.as_ref().is_some_and(MissionLink::running);
        if flow.cover.covered() || !self.game.standing() || !scripts {
            return;
        }
        if check.loaded != check.restarts {
            fail(&format!(
                "in play after restart {} with {} saves loaded",
                check.restarts, check.loaded
            ));
        }
        match check.restarts {
            0 => {
                if !write_save(&self.game, self.mission.as_ref(), &save_path()) {
                    fail("the save was not written");
                }
                self.restart(check, Again::FrontEnd);
            }
            1 => {
                self.load_from(&save_path());
                match self.again.take() {
                    Some(load) => self.restart(check, load),
                    None => fail("loading the save did not start the game again"),
                }
            }
            _ => self.restart(check, Again::FrontEnd),
        }
    }

    fn step_no_files(&mut self, check: RestartCheck) {
        match check.restarts {
            1 => {
                let save = save::SaveGame::of(self.game.scene.hero);
                if let Err(e) = save.write(&save_path()) {
                    fail(&format!("the save was not written: {e:#}"));
                }
                self.restart(check, Again::Save(save_path()));
            }
            RESTARTS if check.loaded == 1 => {
                eprintln!(
                    "restart-check: PASS the empty world, no menus to reach: {RESTARTS} restarts, a save \
                     read; {} KB of stack",
                    STACK >> 10
                );
                errlog::exit(0);
            }
            RESTARTS => fail("the save was not read"),
            _ => self.restart(check, Again::FrontEnd),
        }
    }

    fn restart(&mut self, check: RestartCheck, what: Again) {
        let restarts = check.restarts + 1;
        self.restart_check = Some(RestartCheck {
            restarts,
            frames: 0,
            since: Instant::now(),
            // The load in play goes by the menus to play by itself.
            started: matches!(what, Again::Save(_)),
            ..check
        });
        // Without a quit's limit: a software renderer may take its time.
        self.unload = Some(unload::Unload::start("the last frame"));
        let how = match what {
            Again::FrontEnd => "a quit",
            Again::Save(_) => "a load",
        };
        self.go_again(what, &format!("restart-check: restart {restarts}: {how}"));
    }
}
