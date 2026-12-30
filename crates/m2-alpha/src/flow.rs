//! The launch as the game runs it: the boot movies, the front end, then
//! play, with the contracts' movies shown when the scripts ask for them.
//!
//! The boot movies are the shell bootstrap script's own list (`tMovies`:
//! `EA`, then `Pandemic`, each to its end; `ShellBootstrap::Init` plays
//! them letterboxed when `Sys.PlayIntroMovies` says so). The front end is
//! the shell's own scripts and Flash menus (`shell.gfx`), run as the HUD
//! is ([`GameHud::start_shell`]): every key goes to them, the backdrop
//! movie they ask for plays in their movie widget's box under them, and a
//! new game they start starts play as the character they chose. Until they
//! are up the screen is black and keys do nothing (what the original shows
//! there and what it does with a key: `docs/fidelity/gaps/front-end-loading.md`).
//! Only if they cannot start, or break, the main menu's backdrop loops under
//! a stand-in prompt (invented), where left and right pick the hero (the
//! shell's own `shell_mainmenu_<hero>` backdrops, else `shell_mainmenu`)
//! and Enter starts as them. Play's movies (`01_AOA_J` before the first
//! contract, `02_AOB_J` after it) come from `WifMissionFlow`'s
//! `_PlayMovie` through [`MissionLink::take_movie`], with their subtitles
//! when the scripts ask for them (see [`crate::subtitles`]).

use std::collections::VecDeque;
use std::path::PathBuf;

use egui::{Align2, Color32, FontId, Rect, Sense, TextureHandle, TextureOptions, pos2};
use m2_engine::{Install, Mixer};
use winit::keyboard::KeyCode;

use crate::gamehud::{GameHud, HudState};
use crate::hero::Hero;
use crate::mission::MissionLink;
use crate::movie::Movie;
use crate::subtitles::{Captions, MovieSubtitles};

/// The shell bootstrap's `tMovies`, in order.
pub const BOOT_MOVIES: [&str; 2] = ["EA", "Pandemic"];
/// The front end's main menu backdrop.
pub const MENU_MOVIE: &str = "shell_mainmenu";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// The boot movies.
    Boot,
    /// The front end, waiting for a new game.
    FrontEnd,
    /// Playing (a script's movie may be up).
    Game,
}

/// What the launcher's Play starts once the front end is up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    /// The front end's New Game, as the hero it has up (`--hero`).
    NewGame,
    /// Its Load Game, of this save slot (0 the autosave).
    Slot(u32),
}

pub struct Flow {
    pub stage: Stage,
    install: Install,
    ffmpeg: Option<PathBuf>,
    boot: VecDeque<&'static str>,
    movie: Option<Movie>,
    /// The movie up was asked for by the scripts (they wait for its end).
    scripted: bool,
    /// A key asked to skip the movie up, or to leave the front end.
    pressed: bool,
    texture: Option<TextureHandle>,
    /// The movie and frame number in the texture.
    shown: Option<(String, u64)>,
    /// The hero the front end has up.
    hero: Hero,
    /// The front end's left or right since the last tick: -1 or 1.
    step: i32,
    /// The hero a new game was started as, not yet taken.
    picked: Option<Hero>,
    /// The player has subtitles on.
    subtitles_on: bool,
    /// The scripted movie's subtitles, if it has any.
    subtitles: Option<MovieSubtitles>,
    /// What they are drawn with: not read yet, or read (None if they could
    /// not be).
    captions: Option<Option<Captions>>,
    /// The shell's menus, in the front end: loading, up or just failed.
    /// None there: they could not start, and the stand-in is up
    /// ([`Flow::stand_in`]).
    shell: Option<GameHud>,
    /// Keys for them since the last frame (Flash's codes, down or up).
    shell_keys: Vec<(i32, bool)>,
    /// The box the backdrop up plays in, when the shell put it there.
    backdrop: Option<[f32; 4]>,
    /// The player's settings and saves for the shell's option screens and
    /// save list, with the window as it is and the monitor's modes
    /// ([`Flow::settings`], [`Flow::window`]).
    settings: Option<crate::pause::Settings>,
    /// Keys and buttons for the shell's keyboard table, waiting for one.
    captured: Vec<crate::input::Control>,
    /// The pad, for the front end's joystick screen.
    pad: crate::pause::PadReport,
    /// What the shell's menus asked of the game, not yet taken.
    news: crate::pause::News,
    /// The shell's scripts are in their attract state: its video is up
    /// (or could not be), over everything.
    attract: bool,
    /// The attract video is over: the scripts are to go back to their
    /// menus ([`HudState::shell_wake`]), with the next frame.
    wake: bool,
    /// The cover over a new game's start ([`crate::cover`]): up from New
    /// Game (or a save) until play may show.
    pub cover: crate::cover::Cover,
    /// How the scripts' movie that ended the cover went (its first frame
    /// presented, or skipped and why), once.
    intro_started: Option<crate::cover::Intro>,
}

impl Flow {
    /// Starts with the boot movies (`movies`; else straight at the front
    /// end), or (`boot` false) straight in play; the front end offers
    /// `hero` first; `subtitles` is the player's option.
    pub fn new(install: Install, boot: bool, movies: bool, hero: Hero, subtitles: bool) -> Self {
        let ffmpeg = crate::movie::ffmpeg();
        match &ffmpeg {
            Some(p) => eprintln!("movies: decoding with {}", p.display()),
            None => eprintln!(
                "movies: no ffmpeg (set M2_FFMPEG, or put ffmpeg.exe beside m2-alpha): they are skipped"
            ),
        }
        Self {
            stage: if boot { Stage::Boot } else { Stage::Game },
            install,
            ffmpeg,
            boot: if boot && movies {
                BOOT_MOVIES.into_iter().collect()
            } else {
                VecDeque::new()
            },
            movie: None,
            scripted: false,
            pressed: false,
            texture: None,
            shown: None,
            hero,
            step: 0,
            picked: None,
            subtitles_on: subtitles,
            subtitles: None,
            captions: None,
            shell: None,
            shell_keys: Vec::new(),
            backdrop: None,
            settings: None,
            captured: Vec::new(),
            pad: crate::pause::PadReport::default(),
            news: crate::pause::News::default(),
            attract: false,
            wake: false,
            cover: crate::cover::Cover::clear(),
            intro_started: None,
        }
    }

    /// The player's subtitles option from now on (a menu kept it), for the
    /// movies that start after.
    pub fn set_subtitles(&mut self, on: bool) {
        self.subtitles_on = on;
    }

    /// The scripted movie `name` has subtitles `lines`: those the player's
    /// option lets show.
    fn movie_lines(&mut self, name: &str, lines: Vec<m2_game::subtitles::Line>) {
        let all = lines.len();
        self.subtitles = MovieSubtitles::new(lines, self.subtitles_on);
        eprintln!(
            "subtitles: movie {name}: {all} lines, {}",
            if self.subtitles_on {
                "subtitles on"
            } else {
                "subtitles off: only its captions at the top show"
            }
        );
    }

    /// Leaves the front end for play: the cover goes up at once, so the
    /// next frame draws the loading screen, not the world.
    fn enter_game(&mut self, mixer: &mut Mixer) {
        self.shell = None;
        self.close(mixer);
        self.stage = Stage::Game;
        self.cover = crate::cover::Cover::raise();
        eprintln!("cover: up (New Game accepted)");
    }

    /// Starts a new game as the hero up, as the menus' New Game does
    /// (`--newgame-cover-check`).
    pub fn start_new_game(&mut self, mixer: &mut Mixer) {
        if self.stage == Stage::Game {
            return;
        }
        self.enter_game(mixer);
        self.picked = Some(self.hero);
        eprintln!("flow: new game as {} (the check)", self.hero);
    }

    /// Does what the launcher's Play asked (`--new-game`, `--load-slot`)
    /// as the front end's own New Game or Load Game does: play starts, as
    /// the hero up or from the save in that slot.
    pub fn start(&mut self, start: Start, mixer: &mut Mixer) {
        if self.stage == Stage::Game {
            return;
        }
        match start {
            Start::NewGame => {
                self.enter_game(mixer);
                self.picked = Some(self.hero);
                eprintln!("flow: new game as {} (the launcher)", self.hero);
            }
            Start::Slot(n) => {
                self.news.load = Some(n);
                self.enter_game(mixer);
                eprintln!("flow: the launcher loads slot {n}");
            }
        }
    }

    /// Leaves the front end for a save loaded in play (the caller starts
    /// play from it).
    pub fn leave_for_save(&mut self, mixer: &mut Mixer) {
        self.enter_game(mixer);
        eprintln!("flow: play goes on from the save loaded");
    }

    /// How the scripts' movie that took the cover down went (once): its
    /// first frame presented, or skipped and why.
    pub fn take_intro_started(&mut self) -> Option<crate::cover::Intro> {
        self.intro_started.take()
    }

    /// Whether the stage is the front end, past the boot movies: its menus
    /// up or still loading, or the stand-in.
    pub fn at_front_end(&self) -> bool {
        self.stage == Stage::FrontEnd
    }

    /// The front end with the game's own menus up, not still loading and not
    /// the stand-in.
    pub fn menus_up(&self) -> bool {
        self.at_front_end() && self.shell_up()
    }

    /// Whether the game waits (no play, no scripts): before play, or while
    /// a movie is up.
    pub fn holds(&self) -> bool {
        self.stage != Stage::Game || self.movie.is_some()
    }

    /// Whether the front end's menus want the player's settings
    /// ([`Flow::settings`]): not yet told (from the start, as the menu
    /// movie is set up while it loads, before the front end is up).
    pub fn wants_settings(&self) -> bool {
        self.stage != Stage::Game && self.settings.is_none()
    }

    /// The player's settings and saves (with the monitor's modes), for
    /// the front end's option screens and save list.
    pub fn settings(&mut self, settings: crate::pause::Settings) {
        self.settings = Some(settings);
    }

    /// How the window is shown now, for the front end's video screen.
    pub fn window(&mut self, video: crate::pause::Video) {
        if let Some(s) = &mut self.settings {
            s.video = video;
        }
    }

    /// The pad as it is now, for the front end's joystick screen.
    pub fn pad(&mut self, connected: bool, held: String, captured: Option<crate::pad::Button>) {
        self.pad.connected = connected;
        self.pad.held = held;
        self.pad.captured.extend(captured);
    }

    /// A key or button for the front end's keyboard table, which waits
    /// for one (its news said so: [`crate::pause::News::capture`]).
    pub fn captured(&mut self, control: crate::input::Control) {
        self.captured.push(control);
    }

    /// What the front end's menus asked of the game since last taken:
    /// settings kept, a save to load (play starts from it) or delete,
    /// leaving.
    pub fn take_news(&mut self) -> crate::pause::News {
        std::mem::take(&mut self.news)
    }

    /// The hero a new game was started as in the front end, once.
    pub fn take_pick(&mut self) -> Option<Hero> {
        self.picked.take()
    }

    /// Takes keys for itself (skipping a movie, picking the hero, leaving
    /// the front end).
    pub fn key(&mut self, code: KeyCode) {
        if self.stage == Stage::FrontEnd && self.attract {
            // Any key cuts the attract video short; the menus don't see it.
            self.pressed = true;
            return;
        }
        if self.stage == Stage::FrontEnd && self.shell_up() {
            if let Some(c) = flash_code(code) {
                self.shell_keys.extend([(c, true), (c, false)]);
            }
            return;
        }
        if self.stage == Stage::FrontEnd {
            if !self.stand_in() {
                // Still loading: nothing on screen to answer (invented; an
                // Enter too many at the boot movies started a new game).
                return;
            }
            match code {
                KeyCode::ArrowLeft | KeyCode::KeyA => self.step = -1,
                KeyCode::ArrowRight | KeyCode::KeyD => self.step = 1,
                _ => {}
            }
        }
        if matches!(
            code,
            KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space | KeyCode::Escape
        ) {
            self.pressed = true;
        }
    }

    /// A tap on the screen (a phone): skips the movie that is up, or starts
    /// the shell from its press-start screen, as Enter does. Past that,
    /// the shell's menus take taps as their pointer's clicks.
    pub fn tap(&mut self) {
        let at_press_start = self
            .shell
            .as_ref()
            .is_some_and(|s| s.ready() && !s.shell().started);
        if self.stage != Stage::FrontEnd || !self.shell_up() || at_press_start || self.attract {
            self.key(KeyCode::Enter);
        }
    }

    /// The shell's menus are up and take the keys.
    fn shell_up(&self) -> bool {
        self.shell.as_ref().is_some_and(GameHud::ready)
    }

    /// The front end's menus could not start: our own prompt stands in.
    fn stand_in(&self) -> bool {
        self.stage == Stage::FrontEnd && self.shell.is_none()
    }

    /// The world's music and sounds hush under a movie or the front end.
    fn hush(mixer: &mut Mixer) {
        for c in [m2_engine::Category::Music, m2_engine::Category::World] {
            mixer.fade(c, 0.0, 0.25);
        }
    }

    fn open(&mut self, name: &str, mixer: &mut Mixer) -> bool {
        self.movie = None;
        self.backdrop = None;
        let Some(ffmpeg) = &self.ffmpeg else {
            return false;
        };
        match Movie::open(ffmpeg, &self.install, name) {
            Ok(m) => {
                Self::hush(mixer);
                self.movie = Some(m);
                true
            }
            Err(e) => {
                eprintln!("movie {name}: {e:#}");
                false
            }
        }
    }

    /// Loops the stand-in's backdrop for the hero up: theirs, else the
    /// shared one.
    fn open_menu(&mut self, mixer: &mut Mixer) {
        let own = format!("{MENU_MOVIE}_{}", self.hero.name().to_ascii_lowercase());
        let opened = self.open(&own, mixer) || self.open(MENU_MOVIE, mixer);
        if opened && let Some(m) = &mut self.movie {
            m.looping = true;
        }
    }

    fn close(&mut self, mixer: &mut Mixer) {
        self.subtitles = None;
        self.backdrop = None;
        if let Some(m) = self.movie.take()
            && let Some(v) = m.voice
        {
            mixer.stop(v);
        }
        for c in [m2_engine::Category::Music, m2_engine::Category::World] {
            mixer.fade(c, 1.0, 0.5);
        }
    }

    /// One tick: moves the movies on and the stages along, and hands the
    /// scripts' movies requests and ends.
    pub fn tick(&mut self, mission: Option<&mut MissionLink>, mixer: &mut Mixer) {
        let pressed = std::mem::take(&mut self.pressed);
        match self.stage {
            Stage::Boot => {
                let over = self
                    .movie
                    .as_mut()
                    .is_none_or(|m| pressed || m.update(|p| mixer.play(p)));
                if over {
                    self.close(mixer);
                    while let Some(next) = self.boot.pop_front() {
                        if self.open(next, mixer) {
                            return;
                        }
                    }
                    self.stage = Stage::FrontEnd;
                    eprintln!("flow: front end");
                    // Black until the menus are up.
                    self.shell = Some(GameHud::start_shell(&self.install));
                    Self::hush(mixer);
                }
            }
            Stage::FrontEnd => {
                if self.shell.as_ref().is_some_and(GameHud::failed) {
                    eprintln!("flow: the shell's menus could not start; the stand-in is up");
                    self.shell = None;
                    self.attract = false;
                    self.wake = false;
                    self.close(mixer);
                    self.open_menu(mixer);
                    return;
                }
                if let Some(shell) = &mut self.shell
                    && shell.ready()
                {
                    let news = shell.take_shell_news();
                    let load = news.continue_game || news.load.is_some();
                    self.news.merge(news);
                    if load {
                        // The scripts have left their menus for a save:
                        // play starts from it (the game's hero is the
                        // save's, set as it is taken).
                        self.enter_game(mixer);
                        eprintln!("flow: the shell loads a save");
                        return;
                    }
                    if let Some(who) = shell.take_new_game() {
                        // The scripts have left their menus: a character
                        // naming no hero (logged) starts as the stand-in's
                        // hero (the settings', unless changed there).
                        self.hero = crate::shell::hero(&who).unwrap_or(self.hero);
                        self.enter_game(mixer);
                        self.picked = Some(self.hero);
                        eprintln!("flow: the shell starts a new game as {} ({who})", self.hero);
                        return;
                    }
                    let attract = shell.shell().attract;
                    let wanted = shell.shell().movie.clone();
                    if attract != self.attract {
                        self.attract = attract;
                        self.close(mixer);
                        if attract {
                            eprintln!("flow: the shell's menus wait: the attract video plays");
                            // Letterboxed over everything, once; none to
                            // play, the menus come straight back.
                            self.wake = !self.open(crate::shell::ATTRACT_MOVIE, mixer);
                        } else {
                            self.wake = false;
                            eprintln!("flow: the shell's menus are back");
                        }
                    }
                    if self.attract {
                        let over = self
                            .movie
                            .as_mut()
                            .is_none_or(|m| pressed || m.update(|p| mixer.play(p)));
                        if over && !self.wake {
                            self.close(mixer);
                            self.wake = true;
                        }
                        return;
                    }
                    let up = self.movie.as_ref().map(|m| m.name.clone());
                    match wanted {
                        Some((name, rect)) => {
                            if up.as_deref() != Some(name.as_str()) || self.backdrop.is_none() {
                                eprintln!("flow: the shell plays {name}");
                                self.close(mixer);
                                if self.open(&name, mixer)
                                    && let Some(m) = &mut self.movie
                                {
                                    m.looping = true;
                                }
                            }
                            self.backdrop = Some(rect);
                        }
                        None if self.backdrop.is_some() => self.close(mixer),
                        None => {}
                    }
                    if let Some(m) = &mut self.movie
                        && m.update(|p| mixer.play(p))
                    {
                        self.close(mixer);
                    }
                    return;
                }
                if !self.stand_in() {
                    return;
                }
                if pressed {
                    self.enter_game(mixer);
                    self.picked = Some(self.hero);
                    eprintln!("flow: new game as {}", self.hero);
                    return;
                }
                let step = std::mem::take(&mut self.step);
                if step != 0 {
                    let n = Hero::ALL.len() as i32;
                    let at = Hero::ALL.iter().position(|&h| h == self.hero).unwrap_or(0) as i32;
                    self.hero = Hero::ALL[(at + step).rem_euclid(n) as usize];
                    eprintln!("flow: front end offers {}", self.hero);
                    self.close(mixer);
                    self.open_menu(mixer);
                    return;
                }
                let over = self
                    .movie
                    .as_mut()
                    .is_some_and(|m| m.update(|p| mixer.play(p)));
                if over {
                    self.close(mixer);
                    self.open_menu(mixer);
                }
            }
            Stage::Game => {
                let Some(mission) = mission else { return };
                if self.movie.is_none() {
                    // Under the new game's cover the scripts' movies wait
                    // until it is ready ([`crate::cover`]).
                    if self.cover.holds_movies() {
                        return;
                    }
                    if let Some((name, lines)) = mission.take_movie() {
                        eprintln!("flow: the scripts play movie {name}");
                        self.scripted = true;
                        if !self.open(&name, mixer) {
                            self.scripted = false;
                            // Handed out all the same: the cover's intro
                            // is over, unplayed.
                            let why = if self.ffmpeg.is_none() {
                                crate::cover::Skip::NoDecoder
                            } else {
                                crate::cover::Skip::OpenError
                            };
                            self.skip_intro(why, &name);
                            mission.movie_done();
                            return;
                        }
                        if let Some(line) = self.cover.movie_started() {
                            eprintln!("{line} ({name})");
                        }
                        if let Some(lines) = lines {
                            if self.captions.is_none() {
                                let strings = mission.strings().cloned().unwrap_or_default();
                                self.captions = Some(
                                    Captions::load(&self.install, strings)
                                        .map_err(|e| eprintln!("subtitles: cannot be shown: {e}"))
                                        .ok(),
                                );
                            }
                            if matches!(self.captions, Some(None)) {
                                eprintln!(
                                    "subtitles: movie {name}: cannot be shown: no font or text"
                                );
                            }
                            self.movie_lines(&name, lines);
                        }
                    }
                    return;
                }
                let mut over = self
                    .movie
                    .as_mut()
                    .is_some_and(|m| pressed || m.update(|p| mixer.play(p)));
                // The intro the cover hands over to must present a frame:
                // one that ends or runs out of time first was not played.
                if self.cover.in_handover() && (over || self.cover.handover_expired()) {
                    let name = self.movie.as_ref().map(|m| m.name.clone());
                    self.skip_intro(crate::cover::Skip::NoFrame, &name.unwrap_or_default());
                    over = true;
                }
                if let (Some(s), Some(m)) = (&mut self.subtitles, &self.movie)
                    && let Some((frame, _)) = &m.frame
                {
                    let (was_bottom, was_top) =
                        (s.bottom().map(str::to_owned), s.top().map(str::to_owned));
                    s.update(*frame);
                    if let Some(Some(c)) = &self.captions {
                        for (now, was) in [(s.bottom(), was_bottom), (s.top(), was_top)] {
                            if let Some(t) = now.filter(|t| was.as_deref() != Some(*t)) {
                                eprintln!(
                                    "subtitles: frame {frame}: {}",
                                    c.plain(t).replace('\n', " / ")
                                );
                            }
                        }
                    }
                }
                if over {
                    let name = self.movie.as_ref().map(|m| m.name.clone());
                    self.close(mixer);
                    if std::mem::take(&mut self.scripted) {
                        eprintln!("flow: movie {} over", name.unwrap_or_default());
                        mission.movie_done();
                    }
                }
            }
        }
    }

    /// The cover's intro was handed out but not played, for `why`.
    fn skip_intro(&mut self, why: crate::cover::Skip, name: &str) {
        if let Some(line) = self.cover.movie_skipped(why) {
            eprintln!("{line} ({name})");
            self.intro_started = Some(crate::cover::Intro::Skipped(why));
        }
    }

    /// Whether the front end is up (or the game is yet to start): its
    /// menus, where the mouse pointer shows.
    pub fn in_menus(&self) -> bool {
        self.stage != Stage::Game
    }

    /// Whether a screen of its own covers the game.
    pub fn covers(&self) -> bool {
        self.movie.is_some() || self.stage != Stage::Game
    }

    /// Draws the movie up (letterboxed on black) and, in the front end,
    /// its menus (nothing while they load) or the stand-in's prompt.
    pub fn paint(&mut self, ui: &mut egui::Ui) {
        let screen = ui.ctx().content_rect();
        let painter = ui.painter_at(screen);
        painter.rect_filled(screen, 0.0, Color32::BLACK);
        ui.allocate_rect(screen, Sense::hover());
        let shell = self.stage == Stage::FrontEnd && self.shell_up();
        if shell && let Some(s) = &mut self.shell {
            let dt = s.frame_time(Some(ui.ctx().input(|i| i.time)));
            let mut state = HudState {
                size: [screen.width(), screen.height()],
                dt,
                keys: std::mem::take(&mut self.shell_keys),
                ..HudState::default()
            };
            if let Some(settings) = &self.settings {
                state.pause_settings = settings.clone();
            }
            state.pause_captured = std::mem::take(&mut self.captured);
            state.pause_pad = self.pad.clone();
            self.pad.captured.clear();
            // The menus take the mouse too.
            (state.pointer, state.clicks) = ui
                .ctx()
                .input(|i| crate::gamehud::pointer_input(&i.events, i.pointer.latest_pos()));
            if self.attract {
                // A click cuts the attract video short, as a key does; the
                // menus don't see it. Until they are back they are told
                // to wake each frame (heard only while they wait).
                if state.clicks.contains(&true) {
                    self.pressed = true;
                }
                state.clicks.clear();
                state.pointer = None;
                state.shell_wake = self.wake;
            }
            s.update(ui.ctx(), state);
        } else if let Some(s) = &mut self.shell {
            // Loading: told the size, so it draws once it is up, and the
            // settings and saves, which the movie is set up with.
            let state = HudState {
                size: [screen.width(), screen.height()],
                pause_settings: self.settings.clone().unwrap_or_default(),
                ..HudState::default()
            };
            s.update(ui.ctx(), state);
        }
        // What the shell draws under its movie widget, for the backdrop to
        // go over.
        if shell && let Some(s) = &self.shell {
            s.paint_under(&painter);
        }
        if let Some(m) = &self.movie
            && let Some((n, rgba)) = &m.frame
        {
            let (w, h) = (m.info.width as usize, m.info.height as usize);
            let key = (m.name.clone(), *n);
            if self.shown.as_ref() != Some(&key) {
                self.shown = Some(key);
                let image = egui::ColorImage::from_rgba_unmultiplied([w, h], rgba);
                match &mut self.texture {
                    Some(t) if t.size() == [w, h] => t.set(image, TextureOptions::LINEAR),
                    _ => {
                        self.texture = Some(ui.ctx().load_texture(
                            "movie",
                            image,
                            TextureOptions::LINEAR,
                        ));
                    }
                }
            }
            if let Some(t) = &self.texture {
                // In the shell's movie widget, filling its box; else
                // letterboxed: the whole picture, as large as fits.
                let rect = match self.backdrop {
                    Some([x0, y0, x1, y1]) => Rect::from_min_max(pos2(x0, y0), pos2(x1, y1)),
                    None => {
                        let scale = (screen.width() / w as f32).min(screen.height() / h as f32);
                        let size = egui::vec2(w as f32 * scale, h as f32 * scale);
                        Rect::from_center_size(screen.center(), size)
                    }
                };
                painter.image(
                    t.id(),
                    rect,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
                // The intro's first frame drawn: the cover fades into it
                // from this frame.
                if self.stage == Stage::Game
                    && let Some(line) = self.cover.movie_presented()
                {
                    eprintln!("{line} ({})", m.name);
                    self.intro_started = Some(crate::cover::Intro::Presented);
                }
            }
        }
        if let (Some(s), Some(Some(c))) = (&self.subtitles, &mut self.captions) {
            c.paint(&painter, s.bottom(), s.top());
        }
        if shell && let Some(s) = &self.shell {
            s.paint_over(&painter);
        } else if self.stand_in() {
            let size = (screen.height() * 0.035).max(14.0);
            painter.text(
                pos2(screen.center().x, screen.bottom() - screen.height() * 0.18),
                Align2::CENTER_CENTER,
                format!("<  {}  >", self.hero),
                FontId::proportional(size * 1.2),
                Color32::WHITE,
            );
            painter.text(
                pos2(screen.center().x, screen.bottom() - screen.height() * 0.12),
                Align2::CENTER_CENTER,
                "Left/Right to choose, Enter to start",
                FontId::proportional(size),
                Color32::from_gray(230),
            );
        }
        // The new game's cover fading from black into the intro movie
        // (invented, [`crate::cover::FADE`]).
        let black = self.cover.black();
        if black > 0.0 && self.stage == Stage::Game {
            painter.rect_filled(
                screen,
                0.0,
                Color32::from_black_alpha((black * 255.0).round() as u8),
            );
        }
    }
}

/// Flash's key code (the PC's virtual-key code) of `code`, for the
/// shell's menus: letters, digits and the keys menus are driven with.
fn flash_code(code: KeyCode) -> Option<i32> {
    use KeyCode::*;
    let letters = [
        KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM, KeyN, KeyO,
        KeyP, KeyQ, KeyR, KeyS, KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ,
    ];
    let digits = [
        Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9,
    ];
    if let Some(i) = letters.iter().position(|&k| k == code) {
        return Some(i32::from(b'A') + i as i32);
    }
    if let Some(i) = digits.iter().position(|&k| k == code) {
        return Some(i32::from(b'0') + i as i32);
    }
    Some(match code {
        Backspace => 8,
        Tab => 9,
        Enter | NumpadEnter => 13,
        Escape => 27,
        Space => 32,
        PageUp => 33,
        PageDown => 34,
        End => 35,
        Home => 36,
        ArrowLeft => 37,
        ArrowUp => 38,
        ArrowRight => 39,
        ArrowDown => 40,
        Insert => 45,
        Delete => 46,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flow over a made-up install: an empty world archive is all
    /// [`Install::find`] looks for.
    fn flow(subtitles: bool, dir: &str) -> Flow {
        let root = std::env::temp_dir().join(format!("m2-flow-{dir}-{}", std::process::id()));
        std::fs::create_dir_all(root.join("data")).unwrap();
        std::fs::write(root.join("data").join("vz.wad"), []).unwrap();
        let install = Install::find(&root).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        Flow::new(install, false, false, Hero::default(), subtitles)
    }

    /// A flow at its boot stage with no boot movies left, over a made-up
    /// install whose menu backdrop opens: a bare Bink header, and this
    /// test program as the decoder (it refuses the arguments and ends).
    /// And the install, to remove.
    fn at_boot(dir: &str) -> (Flow, PathBuf) {
        let root = std::env::temp_dir().join(format!("m2-flow-{dir}-{}", std::process::id()));
        std::fs::create_dir_all(root.join("data").join("Movies")).unwrap();
        std::fs::write(root.join("data").join("vz.wad"), []).unwrap();
        let mut head = [0u8; 44];
        head[..4].copy_from_slice(b"BIKi");
        for (at, v) in [(8, 300u32), (20, 60), (24, 72), (28, 30), (32, 1)] {
            head[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        std::fs::write(
            root.join("data/Movies").join(format!("{MENU_MOVIE}.bik")),
            head,
        )
        .unwrap();
        let install = Install::find(&root).unwrap();
        let mut f = Flow::new(install, true, false, Hero::Chris, false);
        f.ffmpeg = Some(std::env::current_exe().unwrap());
        (f, root)
    }

    /// Paints a frame: whether all of it is black, and the words on it.
    fn painted(f: &mut Flow) -> (bool, Vec<String>) {
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(crate::ui::headless_input(1280, 708, 0.0), |ui| f.paint(ui));
        out.textures_delta.clear();
        let mut black = true;
        let mut words = Vec::new();
        for s in out.shapes {
            match s.shape {
                egui::Shape::Noop => {}
                egui::Shape::Rect(r) if r.fill == Color32::BLACK && r.brush.is_none() => {}
                egui::Shape::Text(t) => {
                    black = false;
                    words.push(t.galley.text().to_owned());
                }
                _ => black = false,
            }
        }
        (black, words)
    }

    const PROMPT: &str = "Left/Right to choose, Enter to start";

    /// Between the boot movies and the title: the menu's backdrop and the
    /// stand-in's prompt showed there for as long as the menus loaded, and
    /// an Enter meant for the last boot movie started a new game.
    #[test]
    fn nothing_shows_while_the_menus_load() {
        let mut mixer = Mixer::new(48_000);
        let (mut f, root) = at_boot("loading");
        f.tick(None, &mut mixer);
        assert!(f.at_front_end());
        assert!(f.movie.is_none(), "no backdrop until the menus ask");

        // The menus take their time: a front end that has said nothing.
        let (shell, end) = GameHud::test_shell();
        f.shell = Some(shell);
        for code in [KeyCode::ArrowRight, KeyCode::Enter, KeyCode::Space] {
            f.key(code);
            f.tap();
            f.tick(None, &mut mixer);
            assert_eq!(painted(&mut f), (true, vec![]));
            assert!(f.at_front_end() && f.movie.is_none());
            assert_eq!((f.hero, f.take_pick()), (Hero::Chris, None));
        }

        // Up, they have the keys, and the character chosen there starts.
        end.frame(crate::gamehud::ShellNews::default());
        assert_eq!(painted(&mut f), (true, vec![]));
        f.tick(None, &mut mixer);
        f.key(KeyCode::ArrowRight);
        assert_eq!(f.shell_keys, [(39, true), (39, false)]);
        assert!(f.at_front_end() && f.movie.is_none());
        end.frame(crate::gamehud::ShellNews {
            new_game: Some("Jen".into()),
            ..Default::default()
        });
        painted(&mut f);
        f.tick(None, &mut mixer);
        assert_eq!(f.stage, Stage::Game);
        assert_eq!(f.take_pick(), Some(Hero::Jennifer));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// With no menus to be had the stand-in still offers the characters,
    /// whether they never came up or broke later.
    #[test]
    fn the_stand_in_offers_the_characters_when_the_menus_fail() {
        for was_up in [false, true] {
            let mut mixer = Mixer::new(48_000);
            let (mut f, root) = at_boot(if was_up { "broke" } else { "failed" });
            f.tick(None, &mut mixer);
            let (shell, end) = GameHud::test_shell();
            f.shell = Some(shell);
            if was_up {
                end.frame(crate::gamehud::ShellNews::default());
                painted(&mut f);
                f.tick(None, &mut mixer);
            }
            end.fail();
            assert_eq!(painted(&mut f), (true, vec![]));
            f.tick(None, &mut mixer);
            let movie = f.movie.as_ref().expect("the stand-in's backdrop");
            assert!(movie.name == MENU_MOVIE && movie.looping);
            assert_eq!(painted(&mut f).1, ["<  Chris  >", PROMPT]);

            f.key(KeyCode::ArrowRight);
            f.tick(None, &mut mixer);
            let next = f.hero;
            assert_ne!(next, Hero::Chris);
            assert_eq!(painted(&mut f).1, [format!("<  {next}  >"), PROMPT.into()]);
            f.key(KeyCode::Enter);
            f.tick(None, &mut mixer);
            assert_eq!((f.stage, f.take_pick()), (Stage::Game, Some(next)));
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    /// The launcher's Play does not wait for the menus.
    #[test]
    fn the_launcher_starts_while_the_menus_load() {
        let mut mixer = Mixer::new(48_000);
        let (mut f, root) = at_boot("launcher");
        f.tick(None, &mut mixer);
        f.start(Start::NewGame, &mut mixer);
        assert_eq!((f.stage, f.take_pick()), (Stage::Game, Some(Hero::Chris)));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A line at the bottom a second in.
    fn lines() -> Vec<m2_game::subtitles::Line> {
        vec![m2_game::subtitles::Line {
            time: 1.0,
            text: "[made.up]".into(),
            seconds: None,
            top: false,
        }]
    }

    #[test]
    fn a_movies_subtitles_follow_the_option_as_changed_after_start() {
        let mut f = flow(false, "on");
        f.movie_lines("made_up", lines());
        assert!(f.subtitles.is_none(), "off at start");
        f.set_subtitles(true);
        f.movie_lines("made_up", lines());
        let s = f.subtitles.as_mut().expect("turned on since");
        s.update(60);
        assert_eq!(s.bottom(), Some("[made.up]"));

        let mut f = flow(true, "off");
        f.set_subtitles(false);
        f.movie_lines("made_up", lines());
        assert!(f.subtitles.is_none(), "turned off since");
    }

    #[test]
    fn keys_go_to_the_menus_as_flash_codes() {
        assert_eq!(flash_code(KeyCode::KeyA), Some(65));
        assert_eq!(flash_code(KeyCode::Digit7), Some(55));
        assert_eq!(flash_code(KeyCode::Enter), Some(13));
        assert_eq!(flash_code(KeyCode::ArrowRight), Some(39));
        assert_eq!(flash_code(KeyCode::F12), None);
    }
}
