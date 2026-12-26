//! The game's loading screen: the `loadingscreen_standalone` Flash movie
//! from `Loading.wad` (the spade-and-skull badge, a hint, "Loading" and
//! its spinner), up while the island loads at the start and over the
//! scripts' fades to black between contracts.
//!
//! The game's own GUI scripts (`MrxGui`) play it as their screen fade:
//! `GlobalFadeToBlack` loads the movie in a fullscreen Flash widget and
//! plays it; its wipe (sprite 122 from `_fadeOn`) sends `wipeComplete` on
//! its 60th frame, when the scripts call `skullSpin(true)` and
//! `Gui.ShowLoadingHints(true)`; the engine then hands the movie a hint
//! (`UpdateLoadingHint` → `textDisplay("[action]", "[hint]")`).
//! `GlobalFadeFromBlack` calls `fadeOut`, which plays the wipe back from
//! `_fadeOff` (frame 100) to the `close` command on frame 160. Here
//! [`Cycle`] decides the same steps from what the alpha knows (the island
//! loading, the mission's fade), and [`LoadingScreen`] runs the movie
//! with [`m2_assets::flash`] and draws it.
//!
//! The hints are strings of the English table (`shell.wad`):
//! `Loading.Set1.006` to `Loading.Set1.057`, the [`HINTS`] the engine's
//! count finds ([`hint_key`]). The table also has `Loading.Set1.001` to
//! `005`, which the engine's count, starting at 006, never shows.
//!
//! From the 360 code, the GUI's update (`0x8236E248`) and its hint sender
//! (`0x82370340`): while hints are on (`Gui.ShowLoadingHints`,
//! `0x8231C678`) a timer runs; from 3 s on, each 10 s is one of 7 slots,
//! and a slot not yet filled gets the next hint, so a screen shows its
//! first hint 3 s after its wipe, one more every 10 s, and no more than
//! 7. The hints are counted once by looking up `Loading.Set1.%03d` from
//! 006 until one is missing; the next is the profile's own counter, kept
//! across screens, modulo that count. The action line is the string
//! `SHELL.LoadingHints.ActionLoading`. Turning hints off clears the
//! line and the slots.
//!
//! When nothing wants the screen any more, its wipe back still waits for
//! the scene: [`QUIET_TICKS`] updates in a row with nothing near her loading
//! ([`crate::game::Game::loads_left`]), or [`STREAM_CAP`] seconds of
//! waiting ([`Cycle::update`]). A move of hers
//! ([`crate::game::Game::placements`]) starts the count again, and it does
//! not go on until streaming has run at the new place ([`Scene`]): the
//! scripts move her and take the screen down before that frame's
//! streaming, so what is loading is still read round the old place. As the
//! wipe back starts, one log line says how long it was held and for what
//! ([`Wait`]).
//!
//! # Provenance
//!
//! - From the 360 code (recovered): the count of 10 is `Loading`'s
//!   (`0x96FB0F27`, update `0x8220EAA0`: 10 frames counted with the
//!   resource manager and the scripts' imports idle), the 30 s limit
//!   `WaitForStreaming`'s (`0x8220F0D0`); see `docs/fidelity/game-flow.md`.
//!   In the original both are game states' waits, not the movie's.
//! - Inferred: that the 10 are in a row, which is not recorded for
//!   `Loading` (state `0x6D19FA15`, `0x8220FEC8`, counts so and starts over
//!   on a move, but no shipped script reaches it); that a move of hers
//!   starts them over here.
//! - Inferred: that the wipe back waits on them whoever takes the screen
//!   down (the cover, the scripts' `Net.SetLoadingScreen(false)` or
//!   `GlobalFadeFromBlack`). Whether the 360 holds it for the last two was
//!   not read (`docs/fidelity/gaps/loading-wipe-early.md`).
//! - Invented: [`LOADING_CAP`], for a load and the scripts' fade alike;
//!   that no limit counts while the game is paused ([`Scene::paused`]);
//!   [`LONGEST_STEP`]; the log line.
//! - From the game's data: the movie, its frames, labels and commands
//!   (`Loading.wad`); the fade's steps (`MrxGui` in `vz.wad`); the hints'
//!   text and stored order (`shell.wad`). The wipe's edge is the mask's
//!   own shape, one per frame (characters 2-121, up to 4,072 triangles,
//!   58% of their box on average), cut by [`m2_assets::flash`] as Flash
//!   masks do, not its box.
//! - From the PC footage: the wipe in plays at 30 frames a second (the
//!   footage's frames line up one to one with the movie's at 12:59); its
//!   wipe back ran faster there (about 10 footage frames), not matched.
//! - From the 360 code: which hint comes when (above). The PC footage
//!   agrees: the first stored hint at the start, the second about 12 s
//!   later, the third and the sixth on later screens.
//! - From the scripts: after the villa contract (PmcCon001), its
//!   consequence in the mission flow (`ce4166ed`) unlocks the next
//!   contracts and calls `WifPmcInterior.Enter`, which raises the screen
//!   (`Net.SetLoadingScreen(true)`) for the move into the PMC HQ. The
//!   footage shows two screens there, one either side of the closing movie
//!   (`06_YNH`): the first is the flow's fade (`MrxState.Enter
//!   (STATE_WAITFORGAME)`) before `_PlayMovie`, which the scripts' skip
//!   mode leaves out, so it comes only with skip mode off (the default
//!   since round 25). Talking to Fiona in the HQ fades the same way
//!   (`WifPmcInterior._EnableStarter`'s `ContextAction` event), and her
//!   briefing's end raises the screen itself (`Net.SetLoadingScreen`).
//! - Invented: which loads show a hint (all here; the footage's screen
//!   after a failed mission has none, which the engine's choice is not
//!   read for). The counter is kept in the profile as the 360's is (a byte
//!   of its profile, `+0x7C` of `0x83134474`: the hint shown is the
//!   counter modulo the count, from `Loading.Set1.006`, and the counter
//!   steps on, wrapping, `0x8236E248`); here the profile is the settings
//!   file ([`crate::config::GameOptions::loading_hint`]), written when a
//!   screen that moved the counter goes (Invented: when the 360 writes its
//!   profile was not read).

use std::collections::HashMap;
use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use egui::{Color32, Mesh, TextureHandle, TextureOptions, pos2};
use m2_assets::flash::{self, avm1};
use m2_assets::gfx::{MOVIE_TYPE, movie_from_asset};
use m2_assets::strings::{STRINGS_TYPE, StringTable};
use m2_assets::{BlockContents, WadArchive, name_hash};
use m2_engine::AssetSource;

use crate::cover::{QUIET_TICKS, STREAM_CAP};
use crate::multiply::{Multiply, Pixels, Vertex};

/// The loading screens' archive beside `vz.wad`.
pub const WAD: &str = "Loading.wad";
/// The movie the scripts' fade plays (`MrxGui._InitFadeFlash`).
pub const MOVIE: &str = "loadingscreen_standalone";
/// The font movie the loading archive carries for it.
const FONT_MOVIE: &str = "fonts_enext";
/// Its font.
const FONT_NAME: &str = "gunplay";
/// The font the movie's text fields import, as the font book keys it.
const NORMAL_FONT: &str = "_normal_font";

/// Frames the movie's wipe takes, each way: `_fadeOn` (1) to
/// `wipeComplete` (60), `_fadeOff` (100) to `close` (160).
pub const WIPE_FRAMES: u32 = 60;
/// Its frame rate.
pub const FRAME_RATE: f32 = 30.0;

/// Seconds each hint stays while the screen is up, seconds before a
/// screen's first, and how many a screen shows at most (from the 360
/// code, see the module docs).
pub const HINT_SECONDS: f32 = 10.0;
pub const FIRST_HINT: f32 = 3.0;
pub const HINTS_A_SCREEN: u32 = 7;

/// Seconds a load or the scripts' fade keeps the screen up at most, asking
/// for it without a break (invented: a load that never ends must not hide
/// the game for good).
pub const LOADING_CAP: f32 = 90.0;

/// The most seconds one update counts for (invented): the HUD is not built
/// while a movie of the flow's plays, and the first update after it must
/// not take the whole movie for time spent waiting.
const LONGEST_STEP: f32 = 1.0;

/// The action line's text in the English table:
/// `SHELL.LoadingHints.ActionLoading` (from the 360 code: the string the
/// hint sender passes as the action), "Loading".
pub const ACTION: u32 = 0xacd5_4bc3;

/// How many hints there are: the engine counts them as it first needs
/// one, looking up `Loading.Set1.%03d` from 006 until one is missing;
/// the PC's English table has 006 to 057.
pub const HINTS: usize = 52;

/// The key of hint `n` (0 the first) in the English table.
pub fn hint_key(n: usize) -> u32 {
    name_hash(&format!("Loading.Set1.{:03}", n + 6))
}

/// What near her is still loading ([`crate::game::Game::loads_left`]):
/// what the wipe back and the new game's cover wait for, by name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Loads {
    /// The island-wide tiles not in yet (nor failed).
    pub tiles: usize,
    /// The island's vehicles are still coming in.
    pub vehicles: bool,
    /// The world's pieces asked for and not in yet.
    pub pieces: usize,
    /// The models of the props near her, loading or waiting to.
    pub props: usize,
}

impl Loads {
    /// Whether anything is.
    pub fn any(&self) -> bool {
        *self != Self::default()
    }
}

impl std::fmt::Display for Loads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut parts = Vec::new();
        if self.tiles > 0 {
            parts.push(format!("{} island tiles", self.tiles));
        }
        if self.vehicles {
            parts.push("vehicles".to_owned());
        }
        if self.pieces > 0 {
            parts.push(format!("{} world pieces", self.pieces));
        }
        if self.props > 0 {
            parts.push(format!("{} prop models", self.props));
        }
        if parts.is_empty() {
            parts.push("nothing".to_owned());
        }
        f.write_str(&parts.join(", "))
    }
}

/// What the wipe back looks at, as of this update.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Scene {
    /// What was still loading as of the last streaming.
    pub loads: Loads,
    /// How many times she has been put somewhere
    /// ([`crate::game::Game::placements`]).
    pub placements: u32,
    /// How many times streaming has run
    /// ([`crate::scene::Scene::updates`]).
    pub updates: u32,
    /// The world waits for the pause menu or photo mode: its scripts
    /// cannot end their fade, so no limit counts meanwhile.
    pub paused: bool,
}

/// What a screen's time is put down to, in [`Spent`]'s order.
const CAUSES: [&str; 6] = [
    "island tiles",
    "vehicles",
    "world pieces",
    "prop models",
    "streaming where she was moved to",
    "quiet updates in a row",
];

/// Seconds put down to each of [`CAUSES`]; several can run at once, so
/// they need not add up.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Spent([f32; CAUSES.len()]);

impl Spent {
    fn add(&mut self, on: [bool; CAUSES.len()], dt: f32) {
        for (secs, _) in self.0.iter_mut().zip(on).filter(|(_, on)| *on) {
            *secs += dt;
        }
    }
}

impl std::fmt::Display for Spent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let parts: Vec<String> = CAUSES
            .iter()
            .zip(self.0)
            .filter(|&(_, secs)| secs > 0.0)
            .map(|(name, secs)| format!("{name} {secs:.1} s"))
            .collect();
        if parts.is_empty() {
            f.write_str("nothing")
        } else {
            f.write_str(&parts.join(", "))
        }
    }
}

/// How a screen's wait went, said once as its wipe back starts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wait {
    /// Seconds the wipe back was held once nothing wanted the screen.
    pub held: f32,
    held_for: Spent,
    /// Seconds the screen was up in all, and what loaded under it.
    up: f32,
    up_for: Spent,
    /// It opened at a limit: which, and what was not ready.
    pub late: Option<String>,
}

impl std::fmt::Display for Wait {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "wipe held {:.1} s for: {}; up {:.1} s, loading under it: {}; ",
            self.held, self.held_for, self.up, self.up_for
        )?;
        match &self.late {
            Some(why) => write!(f, "NOT READY, {why}"),
            None => f.write_str("ready"),
        }
    }
}

/// What the screen does next, for the movie.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// Start the movie: its wipe to black plays. `covered`: the screen is
    /// black already (the start), so the wipe is skipped.
    Start { covered: bool },
    /// Show hint `n` (an index into [`HINTS`]).
    Hint(usize),
    /// Play the wipe back (`fadeOut`).
    FadeOut,
}

/// A screen up: seconds since it started and since its hint changed, and
/// whether it has shown one.
#[derive(Clone, Copy, Debug, Default)]
struct Up {
    age: f32,
    /// Hints shown on this screen.
    hints: u32,
    /// Updates in a row with nothing near her loading.
    quiet: u32,
    /// Nothing wanted it at the last update.
    let_go: bool,
    /// Seconds nothing has wanted it, all told, the game not paused: a load
    /// that asks again does not start [`STREAM_CAP`] over.
    held: f32,
    held_for: Spent,
    /// Seconds it has been up, and what loaded meanwhile.
    shown: f32,
    shown_for: Spent,
}

/// When the screen is up and which hint it shows: the engine's side of
/// the fade, from whether a load wants the screen.
#[derive(Clone, Debug, Default)]
pub struct Cycle {
    /// The hint shown next (counts on across screens).
    next: usize,
    /// None once faded out.
    up: Option<Up>,
    /// The mission's fade as last seen, 0 to 1.
    black: f32,
    /// The fade was last seen going darker.
    rising: bool,
    /// Seconds a load or the fade has asked for the screen without a break.
    asked_for: f32,
    /// What asks for it past [`LOADING_CAP`], which no longer gets it.
    overdue: Option<&'static str>,
    /// Her placements as last seen.
    placements: Option<u32>,
    /// The streaming count when she was last moved, until it goes on: what
    /// is loading has not been read at the new place yet.
    moved_at: Option<u32>,
    /// Screens started, for the log.
    pub shown: u32,
    /// Hints shown, for the log.
    pub hints: u32,
    /// How the last screen's wait went, for the log.
    pub wait: Wait,
}

impl Cycle {
    /// Makes hint `n` the next one shown (the profile's counter, or the
    /// harness's `M2_LOADING_HINT`).
    pub fn show_next(&mut self, n: usize) {
        self.next = n;
    }

    /// The profile's counter now: the hint shown next, as the 360 keeps it
    /// (`(counter + 1) mod count` after each, so within the hints).
    pub fn counter(&self) -> u8 {
        u8::try_from(self.next % HINTS).unwrap_or(0)
    }

    /// Whether a load wants the screen, `dt` seconds on: the island still
    /// loading, or the mission's fade going to (or held at) black, for up
    /// to [`LOADING_CAP`] seconds at a time. Its fade back lets the screen
    /// go.
    pub fn wanted(&mut self, loading: bool, black: f32, dt: f32) -> bool {
        // Rising or held: an unchanged value keeps the way it was going.
        if black > self.black {
            self.rising = true;
        } else if black < self.black {
            self.rising = false;
        }
        let darker = black > 0.0 && (self.rising || black >= 1.0);
        self.black = black;
        let asking = match (loading, darker) {
            (true, true) => Some("a load and the scripts' fade still ask for the screen"),
            (true, false) => Some("a load still asks for the screen"),
            (false, true) => Some("the scripts' fade still holds the screen black"),
            (false, false) => None,
        };
        self.asked_for = if asking.is_some() {
            self.asked_for + dt
        } else {
            0.0
        };
        self.overdue = asking.filter(|_| self.asked_for >= LOADING_CAP);
        asking.is_some() && self.overdue.is_none()
    }

    /// Runs it `dt` seconds on: what asks for the screen
    /// ([`wanted`](Self::wanted), whose limit waits while the game is
    /// paused), then the steps for it ([`update`](Self::update)).
    pub fn run(
        &mut self,
        loading: bool,
        black: f32,
        scene: Scene,
        dt: f32,
        first: bool,
    ) -> Vec<Step> {
        let counted = if scene.paused { 0.0 } else { dt };
        let wanted = self.wanted(loading, black, counted);
        self.update(wanted, scene, dt, first)
    }

    /// Whether the screen was taken from a load or a fade that asked past
    /// [`LOADING_CAP`] and still does.
    pub fn overdue(&self) -> bool {
        self.overdue.is_some()
    }

    /// Up for `wanted`, `dt` seconds on: the steps for the movie.
    /// `scene` holds the wipe back of a screen no longer wanted while
    /// something near her loads (see the module docs).
    /// `first` says the screen is black already (nothing drawn yet).
    pub fn update(&mut self, wanted: bool, scene: Scene, dt: f32, first: bool) -> Vec<Step> {
        let moved = self
            .placements
            .replace(scene.placements)
            .is_some_and(|p| p != scene.placements);
        if moved {
            self.moved_at = Some(scene.updates);
        } else if self.moved_at.is_some_and(|u| u != scene.updates) {
            self.moved_at = None;
        }
        let unread = self.moved_at.is_some();
        let wipe = WIPE_FRAMES as f32 / FRAME_RATE;
        let mut steps = Vec::new();
        let Some(mut up) = self.up else {
            if wanted {
                self.shown += 1;
                // At the start the screen is black already: no wipe, so
                // its hint comes at once.
                let age = if first { wipe } else { 0.0 };
                self.up = Some(Up {
                    age,
                    ..Up::default()
                });
                steps.push(Step::Start { covered: first });
                steps.extend(self.due());
            }
            return steps;
        };
        let loads = scene.loads;
        up.quiet = if unread || loads.any() {
            0
        } else {
            up.quiet.saturating_add(1)
        };
        let kinds = [
            loads.tiles > 0,
            loads.vehicles,
            loads.pieces > 0,
            loads.props > 0,
        ];
        let causes = |counting| {
            let [tiles, vehicles, pieces, props] = kinds;
            [tiles, vehicles, pieces, props, unread, counting]
        };
        up.shown += dt;
        up.shown_for.add(causes(false), dt);
        if !wanted && up.let_go && !scene.paused {
            up.held += dt;
            up.held_for.add(causes(!unread && !loads.any()), dt);
        }
        up.let_go = !wanted;
        let ready = up.quiet >= QUIET_TICKS;
        let late = match self.overdue {
            Some(asking) => Some(format!(
                "opened at the {LOADING_CAP:.0} s limit: {asking}; still loading: {loads}"
            )),
            None if ready || up.held <= STREAM_CAP => None,
            None => {
                let why = if loads.any() {
                    loads.to_string()
                } else if unread {
                    CAUSES[4].to_owned()
                } else {
                    format!("only {} of {QUIET_TICKS} quiet updates in a row", up.quiet)
                };
                Some(format!(
                    "opened at the {STREAM_CAP:.0} s limit without: {why}"
                ))
            }
        };
        if !wanted && (ready || late.is_some()) {
            self.wait = Wait {
                held: up.held,
                held_for: up.held_for,
                up: up.shown,
                up_for: up.shown_for,
                late,
            };
            self.up = None;
            steps.push(Step::FadeOut);
        } else {
            up.age += dt;
            self.up = Some(up);
            steps.extend(self.due());
        }
        steps
    }

    /// Whether the screen is up (not fading out).
    pub fn up(&self) -> bool {
        self.up.is_some()
    }

    /// A hint, if one is due: hints come on as the wipe is done
    /// (`wipeComplete`); the first is [`FIRST_HINT`] seconds later, then
    /// one every [`HINT_SECONDS`], [`HINTS_A_SCREEN`] at most.
    fn due(&mut self) -> Option<Step> {
        let wipe = WIPE_FRAMES as f32 / FRAME_RATE;
        let up = self.up.as_mut()?;
        let on = up.age - wipe;
        if on < FIRST_HINT || up.hints >= HINTS_A_SCREEN {
            return None;
        }
        // The slot the time is in: filled if a hint was shown for it.
        let slot = ((on - FIRST_HINT) / HINT_SECONDS) as u32;
        if slot < up.hints {
            return None;
        }
        up.hints += 1;
        let n = self.next % HINTS;
        self.next = n + 1;
        self.hints += 1;
        Some(Step::Hint(n))
    }
}

/// The movie playing, with what it draws with.
pub struct LoadingScreen {
    lib: Rc<flash::Library>,
    /// Its font, shared with the movie (which measures its text).
    fonts: Rc<flash::FontBook>,
    /// The hints' text, in [`HINTS`] order (empty where missing).
    hints: Vec<String>,
    /// The action line's text ([`ACTION`]).
    action: String,
    /// The archives textures are read from: the loading one, then the
    /// game's.
    sources: Vec<AssetSource<BufReader<File>>>,
    textures: HashMap<u32, Option<(TextureHandle, Arc<Pixels>)>>,
    /// A white texel, for solid fills that multiply.
    white: Arc<Pixels>,
    /// Playing: None before the first screen and after `close`.
    rt: Option<avm1::Runtime>,
    pub cycle: Cycle,
    /// The input time last seen, for `dt`.
    time: Option<f64>,
    /// Lines for the log, taken by [`take_log`](Self::take_log).
    log: Vec<String>,
}

impl std::fmt::Debug for LoadingScreen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoadingScreen")
            .field("up", &self.cycle.up())
            .finish_non_exhaustive()
    }
}

impl LoadingScreen {
    /// Reads the movie, its font and the hints from the install's `data`
    /// folder.
    pub fn open(data: &Path) -> Result<Self, String> {
        let open = |name: &str| {
            let path = data.join(name);
            File::open(&path)
                .map(BufReader::new)
                .map_err(|e| format!("{}: {e}", path.display()))
        };
        let mut loading = AssetSource::new(open(WAD)?).map_err(|e| e.to_string())?;
        let movie = |source: &mut AssetSource<BufReader<File>>, name: &str| {
            source
                .asset(name_hash(name), MOVIE_TYPE)
                .map_err(|e| format!("{name}: {e}"))
                .and_then(|d| movie_from_asset(&d).map_err(|e| format!("{name}: {e}")))
        };
        let lib = Rc::new(flash::Library::new(&movie(&mut loading, MOVIE)?));
        let mut fonts = flash::FontBook::default();
        fonts.add_movie(&movie(&mut loading, FONT_MOVIE)?);
        // The movie imports `_normal_Font`; the only font the loading
        // archive carries (its `Gunplay`) stands for it.
        if let Some(f) = fonts.get(FONT_NAME).cloned() {
            fonts.fonts.insert(NORMAL_FONT.to_owned(), f);
        }
        let strings = english(&data.join("shell.wad"))?;
        // "[]" leaves the movie's own action line if the text is missing.
        let action = strings
            .get(ACTION)
            .map_or_else(|| "[]".to_owned(), str::to_owned);
        let hints = (0..HINTS)
            .map(|n| strings.get(hint_key(n)).unwrap_or_default().to_owned())
            .collect();
        let mut sources = vec![loading];
        for name in ["vz.wad", "English.wad"] {
            if let Ok(s) = open(name).and_then(|r| AssetSource::new(r).map_err(|e| e.to_string())) {
                sources.push(s);
            }
        }
        Ok(Self {
            lib,
            fonts: Rc::new(fonts),
            hints,
            action,
            sources,
            textures: HashMap::new(),
            white: Arc::new(Pixels {
                width: 1,
                height: 1,
                rgba: vec![255; 4],
            }),
            rt: None,
            cycle: Cycle::default(),
            time: None,
            log: Vec::new(),
        })
    }

    /// How many of the hints have text.
    pub fn hints_read(&self) -> usize {
        self.hints.iter().filter(|h| !h.is_empty()).count()
    }

    /// Runs the screen to `time` (seconds, the input's clock), up if
    /// the island is `loading` or the mission's fade (`black`, 0 to 1) wants
    /// it; once unwanted, its wipe back waits for the `scene`.
    pub fn update(&mut self, loading: bool, scene: Scene, black: f32, time: f64) {
        let first = self.time.is_none();
        let dt = self.time.map_or(0.0, |t| (time - t).max(0.0) as f32);
        self.time = Some(time);
        let waited = dt.min(LONGEST_STEP);
        let why = format!("island loading {loading}, fade {black:.2}, t {time:.1}");
        for step in self.cycle.run(loading, black, scene, waited, first) {
            self.apply(step, &why);
        }

        let Some(rt) = &mut self.rt else { return };
        rt.step(dt);
        for (command, _) in std::mem::take(&mut rt.avm.commands) {
            let command = command.trim_start_matches("FSCommand:");
            if command == "close" {
                self.log.push(format!(
                    "loading screen: closed ({} shown, {} hints)",
                    self.cycle.shown, self.cycle.hints
                ));
                self.rt = None;
                break;
            }
        }
    }

    /// Does `step`; `why` (what wanted it) goes in the log.
    fn apply(&mut self, step: Step, why: &str) {
        match step {
            Step::Start { covered } => {
                let mut player = flash::Player::new(Rc::clone(&self.lib));
                player.fonts = Some(Rc::clone(&self.fonts));
                let mut rt = avm1::Runtime::new(player);
                if covered {
                    // Black already: the wipe's frames played at once.
                    for _ in 0..WIPE_FRAMES {
                        rt.step(1.0 / FRAME_RATE);
                    }
                }
                rt.avm.commands.clear();
                rt.call("skullSpin", &[avm1::Value::Bool(true)]);
                self.log.push(format!(
                    "loading screen: up{} ({why})",
                    if covered { " (covered)" } else { "" }
                ));
                self.rt = Some(rt);
            }
            Step::Hint(n) => {
                let text = self.hints.get(n).cloned().unwrap_or_default();
                self.log.push(format!(
                    "loading screen: hint {n} {:?}",
                    text.chars().take(40).collect::<String>()
                ));
                if let Some(rt) = &mut self.rt {
                    // The action line ("Loading") over the hint.
                    rt.call(
                        "textDisplay",
                        &[
                            avm1::Value::Str(self.action.as_str().into()),
                            avm1::Value::Str(text.into()),
                        ],
                    );
                }
            }
            Step::FadeOut => {
                self.log
                    .push(format!("loading screen: {} ({why})", self.cycle.wait));
                if let Some(rt) = &mut self.rt {
                    rt.call("fadeOut", &[]);
                }
            }
        }
    }

    /// Whether the movie is on screen (up or fading out).
    pub fn showing(&self) -> bool {
        self.rt.is_some()
    }

    /// Log lines since last asked.
    pub fn take_log(&mut self) -> Vec<String> {
        std::mem::take(&mut self.log)
    }

    /// Draws the movie over the screen, its stage stretched across it
    /// ([`stage_matrix`]): true if it drew.
    pub fn paint(&mut self, ctx: &egui::Context, painter: &egui::Painter) -> bool {
        let Some(rt) = &self.rt else { return false };
        let screen = painter.clip_rect();
        let [mw, mh] = self.lib.size;
        if mw <= 0.0 || mh <= 0.0 {
            return false;
        }
        let matrix = stage_matrix(
            [screen.min.x, screen.min.y, screen.max.x, screen.max.y],
            [mw, mh],
        );
        let mut triangles = Vec::new();
        rt.player.draw(&matrix, &self.fonts, &mut triangles);
        // In order; the colour overlay multiplies what is under it (its
        // `PlaceObject3` blend 3), which gives the badge and text their
        // colour.
        let clip = painter.clip_rect();
        let ndc = |c: [f32; 2]| {
            [
                (c[0] - clip.min.x) / clip.width().max(1.0) * 2.0 - 1.0,
                1.0 - (c[1] - clip.min.y) / clip.height().max(1.0) * 2.0,
            ]
        };
        let mut mesh = Mesh::default();
        let mut multiply: Option<(u64, Arc<Pixels>, Vec<Vertex>)> = None;
        let flush_multiply = |m: &mut Option<(u64, Arc<Pixels>, Vec<Vertex>)>| {
            if let Some((key, pixels, vertices)) = m.take() {
                painter.add(egui_wgpu::Callback::new_paint_callback(
                    clip,
                    Multiply::new((key, pixels), vertices),
                ));
            }
        };
        for t in &triangles {
            let texture = match &t.texture {
                Some(name) => match self.texture(ctx, name) {
                    Some(t) => Some(t),
                    None => continue,
                },
                None => None,
            };
            if t.multiply {
                if !mesh.is_empty() {
                    painter.add(std::mem::take(&mut mesh));
                }
                let (key, pixels) = match &texture {
                    Some((hash, _, pixels)) => (u64::from(*hash), Arc::clone(pixels)),
                    None => (u64::MAX, Arc::clone(&self.white)),
                };
                if multiply.as_ref().is_some_and(|(k, ..)| *k != key) {
                    flush_multiply(&mut multiply);
                }
                let (_, _, vertices) = multiply.get_or_insert_with(|| (key, pixels, Vec::new()));
                for (c, uv) in t.corners.iter().zip(&t.uv) {
                    vertices.push(Vertex {
                        pos: ndc(*c),
                        uv: if texture.is_some() { *uv } else { [0.5; 2] },
                        colour: t.colour.map(|c| c.clamp(0.0, 1.0)),
                    });
                }
                continue;
            }
            flush_multiply(&mut multiply);
            let id = texture
                .as_ref()
                .map_or(egui::TextureId::default(), |(_, id, _)| *id);
            if mesh.texture_id != id && !mesh.is_empty() {
                painter.add(std::mem::take(&mut mesh));
            }
            mesh.texture_id = id;
            let [r, g, b, a] = t.colour.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
            let colour = Color32::from_rgba_unmultiplied(r, g, b, a);
            let base = mesh.vertices.len() as u32;
            for (c, uv) in t.corners.iter().zip(&t.uv) {
                let uv = match texture {
                    Some(_) => pos2(uv[0], uv[1]),
                    None => egui::epaint::WHITE_UV,
                };
                mesh.vertices.push(egui::epaint::Vertex {
                    pos: pos2(c[0], c[1]),
                    uv,
                    color: colour,
                });
            }
            mesh.indices.extend([base, base + 1, base + 2]);
        }
        if !mesh.is_empty() {
            painter.add(mesh);
        }
        flush_multiply(&mut multiply);
        true
    }

    /// Texture `name` from the archives, uploaded the first time: its
    /// hash, egui's id and its pixels (for multiplying).
    fn texture(
        &mut self,
        ctx: &egui::Context,
        name: &str,
    ) -> Option<(u32, egui::TextureId, Arc<Pixels>)> {
        let hash = name_hash(name);
        if let Some(t) = self.textures.get(&hash) {
            return t.as_ref().map(|(h, p)| (hash, h.id(), Arc::clone(p)));
        }
        let decoded = self
            .sources
            .iter_mut()
            .find_map(|s| s.texture(hash, 2048).ok());
        let loaded = decoded.and_then(|t| {
            let rgba = t.mips.into_iter().next()?;
            let image = egui::ColorImage::from_rgba_unmultiplied(
                [t.width as usize, t.height as usize],
                &rgba,
            );
            let handle =
                ctx.load_texture(format!("loading {hash:08x}"), image, TextureOptions::LINEAR);
            let pixels = Arc::new(Pixels {
                width: t.width,
                height: t.height,
                rgba,
            });
            Some((handle, pixels))
        });
        if loaded.is_none() {
            self.log
                .push(format!("loading screen: no texture {name} ({hash:08x})"));
        }
        let found = loaded.as_ref().map(|(h, p)| (hash, h.id(), Arc::clone(p)));
        self.textures.insert(hash, loaded);
        found
    }
}

/// The English string table of the archive at `path`.
fn english(path: &Path) -> Result<StringTable, String> {
    let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut wad = WadArchive::open(BufReader::new(file)).map_err(|e| e.to_string())?;
    let want = name_hash("english");
    for b in 0..wad.index().blocks().len() {
        let Ok(decoded) = wad.read_block(b) else {
            continue;
        };
        let Ok(contents) = BlockContents::parse(&decoded) else {
            continue;
        };
        for (e, data) in contents.iter() {
            if e.type_hash == STRINGS_TYPE && e.name_hash == want {
                return StringTable::parse(data).map_err(|e| e.to_string());
            }
        }
    }
    Err(format!("{}: no English strings", path.display()))
}

/// The loading movie's stage stretched over `screen` (min x, min y, max
/// x, max y), whatever its shape: the engine's loading screen is a
/// `GuiMovie` like any Flash widget (from the 360 code: the loading
/// states' entry, 0x82370208, builds it with the widgets' constructor
/// 0x82382D50 and loads `loadingscreen_standalone` through 0x82383FA0),
/// and `GuiMovie_Update` (0x823831F0) sets every such movie to Flash's
/// "exact fit". Before, it kept its stage's shape over black bars
/// ("show all", inferred).
pub fn stage_matrix(screen: [f32; 4], size: [f32; 2]) -> flash::Matrix {
    flash::Matrix {
        a: (screen[2] - screen[0]) / size[0],
        b: 0.0,
        c: 0.0,
        d: (screen[3] - screen[1]) / size[1],
        tx: screen[0],
        ty: screen[1],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIPE: f32 = WIPE_FRAMES as f32 / FRAME_RATE;

    /// A frame.
    const DT: f32 = 1.0 / 60.0;
    const STILL: Scene = Scene {
        loads: Loads {
            tiles: 0,
            vehicles: false,
            pieces: 0,
            props: 0,
        },
        placements: 0,
        updates: 0,
        paused: false,
    };
    /// Two world pieces and a prop's model to go.
    const BUSY: Scene = Scene {
        loads: Loads {
            tiles: 0,
            vehicles: false,
            pieces: 2,
            props: 1,
        },
        ..STILL
    };

    /// Lets a screen go once the scene has been quiet long enough.
    fn let_go(c: &mut Cycle) -> Vec<Step> {
        for _ in 0..QUIET_TICKS {
            c.update(true, STILL, 0.0, false);
        }
        c.update(false, STILL, 0.1, false)
    }

    /// A screen up over a scene still loading.
    fn up() -> Cycle {
        let mut c = Cycle::default();
        c.update(true, BUSY, 0.0, true);
        c
    }

    /// Whether the wipe back starts on this update, the screen unwanted.
    fn opens(c: &mut Cycle, scene: Scene, dt: f32) -> bool {
        c.update(false, scene, dt, false).contains(&Step::FadeOut)
    }

    /// The hints are the table's `Loading.Set1.006` and on, and the action
    /// line `SHELL.LoadingHints.ActionLoading`, by the names the 360 looks
    /// them up by.
    /// The movie covers the whole screen at every shape (GAPS U3's five
    /// resolutions): no bars.
    #[test]
    fn the_loading_movie_is_stretched_over_the_screen() {
        for (w, h) in [
            (1280.0, 720.0),
            (1920.0, 1080.0),
            (2560.0, 1440.0),
            (1920.0, 1200.0),
            (1024.0, 768.0),
        ] {
            let m = stage_matrix([0.0, 0.0, w, h], [1280.0, 720.0]);
            let [x, y] = m.apply([1280.0, 720.0]);
            assert!((x - w).abs() < 1e-3 && (y - h).abs() < 1e-3, "{w}x{h}");
            assert_eq!(m.apply([0.0, 0.0]), [0.0, 0.0]);
        }
    }

    #[test]
    fn the_hints_are_named_as_the_engine_names_them() {
        assert_eq!(hint_key(0), name_hash("Loading.Set1.006"));
        assert_eq!(hint_key(1), 0x6b7f_031f, "Loading.Set1.007");
        assert_eq!(hint_key(HINTS - 1), name_hash("Loading.Set1.057"));
        assert_eq!(name_hash("SHELL.LoadingHints.ActionLoading"), ACTION);
    }

    #[test]
    fn the_start_is_covered_and_its_first_hint_comes_three_seconds_on() {
        let mut c = Cycle::default();
        assert_eq!(
            c.update(true, STILL, 0.0, true),
            [Step::Start { covered: true }]
        );
        assert!(c.update(true, STILL, FIRST_HINT - 0.1, false).is_empty());
        assert_eq!(c.update(true, STILL, 0.2, false), [Step::Hint(0)]);
        // The next after its time.
        assert!(c.update(true, STILL, HINT_SECONDS - 0.5, false).is_empty());
        assert_eq!(c.update(true, STILL, 1.0, false), [Step::Hint(1)]);
        assert_eq!(let_go(&mut c), [Step::FadeOut]);
        assert!(!c.up());
    }

    #[test]
    fn a_fade_shows_the_next_hint_three_seconds_after_its_wipe() {
        let mut c = Cycle::default();
        c.update(true, STILL, 0.0, true);
        c.update(true, STILL, FIRST_HINT, false);
        let_go(&mut c);
        assert_eq!(
            c.update(true, STILL, 0.1, false),
            [Step::Start { covered: false }]
        );
        assert!(c.update(true, STILL, WIPE - 0.2, false).is_empty());
        assert!(c.update(true, STILL, FIRST_HINT, false).is_empty());
        assert_eq!(c.update(true, STILL, 0.3, false), [Step::Hint(1)]);
        assert!(c.update(true, STILL, 1.0, false).is_empty());
        assert_eq!((c.shown, c.hints), (2, 2));
    }

    #[test]
    fn hints_go_round_after_the_last() {
        let mut c = Cycle {
            next: HINTS - 1,
            ..Cycle::default()
        };
        c.update(true, STILL, 0.0, true);
        assert_eq!(
            c.update(true, STILL, FIRST_HINT, false),
            [Step::Hint(HINTS - 1)]
        );
        assert_eq!(c.update(true, STILL, HINT_SECONDS, false), [Step::Hint(0)]);
    }

    /// The profile's counter: a new run starts where it was kept, and after
    /// each hint it is the next one, round past the last.
    #[test]
    fn the_counter_carries_on_from_the_profile() {
        let mut c = Cycle::default();
        c.show_next(usize::from(10u8));
        assert_eq!(c.counter(), 10);
        c.update(true, STILL, 0.0, true);
        assert_eq!(c.update(true, STILL, FIRST_HINT, false), [Step::Hint(10)]);
        assert_eq!(c.counter(), 11);
        let mut last = Cycle::default();
        last.show_next(HINTS - 1);
        last.update(true, STILL, 0.0, true);
        last.update(true, STILL, FIRST_HINT, false);
        assert_eq!(last.counter(), 0);
    }

    /// A screen left up shows seven hints, ten seconds apart, and no more.
    #[test]
    fn a_screen_shows_seven_hints_at_most() {
        let mut c = Cycle::default();
        c.update(true, STILL, 0.0, true);
        let mut at = Vec::new();
        for tick in 1..=2000 {
            if !c.update(true, STILL, 0.1, false).is_empty() {
                at.push((tick as f32 * 0.1).round() as u32);
            }
        }
        assert_eq!(at, [3, 13, 23, 33, 43, 53, 63]);
        assert_eq!(c.hints, HINTS_A_SCREEN);
    }

    #[test]
    fn the_mission_fade_wants_the_screen_until_it_lightens() {
        let mut c = Cycle::default();
        assert!(!c.wanted(false, 0.0, 0.1));
        assert!(c.wanted(false, 0.3, 0.1));
        assert!(c.wanted(false, 0.3, 0.1));
        assert!(c.wanted(false, 1.0, 0.1));
        assert!(c.wanted(false, 1.0, 0.1));
        assert!(!c.wanted(false, 0.8, 0.1));
        // Asked again with the same value, it stays let go.
        assert!(!c.wanted(false, 0.8, 0.1));
        assert!(!c.wanted(false, 0.0, 0.1));
        assert!(c.wanted(true, 0.0, 0.1));
    }

    #[test]
    fn a_load_that_never_ends_lets_the_screen_go() {
        let mut c = Cycle::default();
        assert!(c.wanted(true, 0.0, LOADING_CAP - 1.0));
        assert!(!c.wanted(true, 0.0, 1.0));
        // A new load starts the count again.
        assert!(!c.wanted(false, 0.0, 1.0));
        assert!(c.wanted(true, 0.0, 1.0));
    }

    /// Issue 1547: nothing wants the screen any more, but the world near
    /// her still loads: the wipe back is held, a quiet spell shorter than
    /// the count starts over, and it opens on the tenth quiet update.
    #[test]
    fn the_wipe_is_held_until_the_scene_is_ready() {
        let mut c = up();
        for _ in 0..600 {
            assert!(!opens(&mut c, BUSY, DT));
        }
        for _ in 0..QUIET_TICKS - 1 {
            assert!(!opens(&mut c, STILL, DT));
        }
        assert!(!opens(&mut c, BUSY, DT));
        for _ in 0..QUIET_TICKS - 1 {
            assert!(!opens(&mut c, STILL, DT));
        }
        assert!(c.up());
        assert!(opens(&mut c, STILL, DT));
        assert!(!c.up());
        assert_eq!(c.wait.late, None);
        assert!((c.wait.held - 619.0 * DT).abs() < 1e-2, "{}", c.wait);
        let line = c.wait.to_string();
        assert!(
            line.starts_with("wipe held 10.3 s for: world pieces 10.0 s, prop models 10.0 s"),
            "{line}"
        );
        assert!(line.ends_with("ready") && !line.contains("NOT"), "{line}");
    }

    /// Quiet for that long before it is let go: no wait at all.
    #[test]
    fn a_ready_scene_is_not_held() {
        let mut c = up();
        assert_eq!(let_go(&mut c), [Step::FadeOut]);
        assert_eq!((c.wait.held, &c.wait.late), (0.0, &None));
    }

    /// She is moved and the screen taken down in one update, long quiet at
    /// the old place: the wipe back waits for streaming to run at the new
    /// one, then for the count.
    #[test]
    fn a_move_with_the_take_down_starts_the_count_again() {
        let at = |placements, updates| Scene {
            placements,
            updates,
            ..STILL
        };
        let mut c = up();
        for n in 1..=QUIET_TICKS * 2 {
            c.update(true, at(0, n), DT, false);
        }
        let n = QUIET_TICKS * 2 + 1;
        // No streaming since the move: however often it is asked.
        for _ in 0..QUIET_TICKS * 2 {
            assert!(!opens(&mut c, at(1, n), DT));
        }
        for k in 1..QUIET_TICKS {
            assert!(!opens(&mut c, at(1, n + k), DT));
        }
        assert!(opens(&mut c, at(1, n + QUIET_TICKS), DT));
        let line = c.wait.to_string();
        assert!(line.contains("streaming where she was moved to"), "{line}");
    }

    /// The limit: it opens past 30 s of waiting whatever still loads, and
    /// says what did.
    #[test]
    fn the_wipe_opens_at_the_limit_and_names_what_was_not_ready() {
        let mut c = up();
        // Time the screen is wanted does not count.
        c.update(true, BUSY, STREAM_CAP * 2.0, false);
        assert!(!opens(&mut c, BUSY, 1.0));
        assert!(!opens(&mut c, BUSY, STREAM_CAP));
        assert!(opens(&mut c, BUSY, 0.1));
        assert_eq!(
            c.wait.late.as_deref(),
            Some("opened at the 30 s limit without: 2 world pieces, 1 prop models")
        );
        let line = c.wait.to_string();
        assert!(line.contains("NOT READY"), "{line}");

        // Streaming that never runs again after a move.
        let mut c = up();
        let moved = Scene {
            placements: 1,
            ..STILL
        };
        assert!(!opens(&mut c, moved, 0.0));
        assert!(opens(&mut c, moved, STREAM_CAP + 0.1));
        let late = c.wait.late.unwrap_or_default();
        assert!(late.contains("streaming where she was moved to"), "{late}");

        // Quiet spells that never last.
        let mut c = up();
        let frames = ((STREAM_CAP + 1.0) / DT) as u32;
        let opened = (0..frames).any(|n| {
            let scene = if n % 5 == 0 { BUSY } else { STILL };
            opens(&mut c, scene, DT)
        });
        assert!(opened && c.wait.late.is_some());
    }

    /// Asked for again and again, the wait does not start over: what it
    /// has waited adds up to the one limit.
    #[test]
    fn asking_again_does_not_start_the_limit_over() {
        let mut c = up();
        let mut waited = 0.0;
        while c.up() {
            c.update(true, BUSY, DT, false);
            assert!(!opens(&mut c, BUSY, DT) || waited > STREAM_CAP - 1.0);
            if c.up() {
                opens(&mut c, BUSY, 1.0);
                waited += 1.0;
            }
            assert!(waited < STREAM_CAP + 2.0);
        }
        assert!(c.wait.late.is_some());
    }

    /// A load, or a fade held black, that never ends: the screen opens at
    /// [`LOADING_CAP`] at once, with no wait for the scene on top.
    #[test]
    fn a_load_or_a_fade_that_never_ends_opens_the_wipe() {
        for (loading, black, who) in [
            (true, 0.0, "a load still"),
            (false, 1.0, "the scripts' fade"),
        ] {
            let mut c = Cycle::default();
            let mut opened = None;
            for n in 0..=(LOADING_CAP as u32 + 1) {
                let wanted = c.wanted(loading, black, 1.0);
                if c.update(wanted, BUSY, 1.0, n == 0).contains(&Step::FadeOut) {
                    opened = Some(n);
                }
            }
            assert_eq!(opened, Some(LOADING_CAP as u32 - 1));
            assert!(c.overdue() && !c.up());
            let late = c.wait.late.clone().unwrap_or_default();
            assert!(
                late.contains(who) && late.contains("2 world pieces"),
                "{late}"
            );
            // Let go, then asked for again: a screen as ever.
            assert!(!c.wanted(false, 0.0, 1.0));
            assert!(!c.overdue());
            assert!(c.wanted(loading, black, 1.0));
        }
    }

    /// Paused, no limit counts: neither the fade's nor the held wipe's.
    /// Back in play each goes on from where it was.
    #[test]
    fn a_pause_does_not_use_up_the_limits() {
        let paused = Scene {
            paused: true,
            ..BUSY
        };
        let long = LOADING_CAP as u32 * 3;
        // The scripts hold the screen black.
        let mut c = Cycle::default();
        c.run(false, 1.0, BUSY, 0.0, true);
        for _ in 0..LOADING_CAP as u32 - 1 {
            c.run(false, 1.0, BUSY, 1.0, false);
        }
        for _ in 0..long {
            c.run(false, 1.0, paused, 1.0, false);
            assert!(c.up() && !c.overdue());
        }
        assert!(c.run(false, 1.0, BUSY, 1.0, false).contains(&Step::FadeOut));
        assert!(c.overdue());

        // Let go, the wipe held.
        let mut c = up();
        c.run(false, 0.0, BUSY, 1.0, false);
        for _ in 0..long {
            assert!(
                !c.run(false, 0.0, paused, 1.0, false)
                    .contains(&Step::FadeOut)
            );
        }
        assert!(
            !c.run(false, 0.0, BUSY, STREAM_CAP, false)
                .contains(&Step::FadeOut)
        );
        assert!(c.run(false, 0.0, BUSY, 0.1, false).contains(&Step::FadeOut));
    }

    #[test]
    fn the_wipe_is_two_seconds_each_way() {
        // `_fadeOn` 1 → `wipeComplete` 60; `_fadeOff` 100 → `close` 160.
        assert_eq!(WIPE, 2.0);
    }
}
