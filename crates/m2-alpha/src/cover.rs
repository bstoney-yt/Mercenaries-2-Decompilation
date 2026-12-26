//! The cover over a new game's start: the loading screen goes up on the
//! first frame after New Game is accepted and stays until the island
//! around her has loaded, she has been put at her start and stands, and
//! the pipelines listed for building ahead are built; only then does play
//! (the scripts' intro movie, `01_AOA_J`) show. Before this the world was
//! drawn from the first frame after New Game, with her where the scene
//! was built, until the scripts' far move raised the arrival screen
//! (a far move no longer does: [`crate::game::Game::teleported`]), whose wipe in let the world show
//! through for another 2 s.
//!
//! [`Cover`] is the state machine ([`State`]: covered, fading out, clear),
//! owned by the flow ([`crate::flow::Flow::cover`]) and updated once a
//! frame (the 360's state updates run once a frame; counting the game's
//! 60 Hz ticks let a slow frame's catch-up run all of WaitForStreaming
//! inside one frame); while it covers, the frame draws black and the loading
//! screen, never the world.
//!
//! # Provenance
//!
//! - From the 360 code: a single-player start (`Sys.StartSingleplayer`,
//!   `0x8220D848`; a save's load, `0x82464830`, calls it too) pushes the
//!   start state, whose enter (`0x82211AC0`) puts up the
//!   `loadingscreen_standalone` movie (`0x82370208`) and whose update
//!   (`0x82211C48`) pushes Loading (`0x96FB0F27`; enter `0x8220E828`,
//!   exit `0x8220E950`, update `0x8220EAA0`). The quiet-tick wait the
//!   cover follows is the state `0x6D19FA15` (name not yet matched; the
//!   state list at `0x82216750` gives it these handlers). Its enter
//!   (`0x8220FB70`) raises the GUI's loading flag (`0x82370180(gui, 1, 2)`)
//!   and holds every live player (`0x8243A7E0(player, 1)`: a hold object
//!   at player `+0x190`). Its update (`0x8220FEC8`) counts ticks in a
//!   row with nothing changed (no player's streaming focus moved, no
//!   unread events for it on the event bus `0x835A7A10`, the
//!   hibernation change count `0x82DC2EF4` 0, and the resource manager's
//!   pending and in-flight read counts, `+0x814` and `+0x824`, both 0; see
//!   `docs/fidelity/streaming.md`); any other tick sets the count back to 0. Once it reaches 10
//!   ([`QUIET_TICKS`]) it lets the players go (`0x8243A7E0(player, 0)`)
//!   and asks for WaitForStreaming (`0x7E289119`; enter `0x8220EE80`,
//!   exit `0x8220EFD8`, update `0x8220F0D0`), which asks for InGame
//!   (`0x57B5E35A`) after 10 frames ([`STREAM_TICKS`]) with the resource
//!   manager's counters at 0 or once
//!   its time passes `*0x82B7CBA4` = 30.0 s ([`STREAM_CAP`]). Read here,
//!   as [`m2_game`]'s wait for the scripts reads it, as more than 10
//!   frames counted and the counters at 0 on that one: that the 10 need not
//!   all be quiet is inferred. The same
//!   10-tick / 30 s rule is in the update (`0x8220F8B8`) of state
//!   `0x53056C27` (name not yet matched). So the players
//!   are let go, and fall and settle, for those last ticks while the
//!   screen is still up. A New Game never reaches `0x6D19FA15`: only
//!   `Sys.FlushAssets` asks for it. Its own `Loading` moves on after 10
//!   frames counted with the resource manager and the scripts' imports
//!   idle, holds no player and looks at no move of hers
//!   (`docs/fidelity/game-flow.md`): the cover's first wait differs there.
//! - From samples: the loading movie, its wipe back (`fadeOut`) when it
//!   goes ([`crate::loading`]).
//! - Port-side mapping (inferred): the 360's "nothing changed" is, here,
//!   the island's tiles all in, no vehicle, prop or world piece still
//!   loading near her ([`crate::game::Game::loads_left`]), the
//!   scripts running and her standing; a move of hers by the scripts
//!   ([`crate::game::Game::placements`]) is a change (the 360's moved
//!   streaming focus), and starts the wait's count again.
//! - Invented: waiting for the listed pipelines to be built
//!   ([`crate::warmup::pending`]) before the cover drops; waiting up to
//!   [`PLACE_WAIT`] for the scripts to put her at her start (then she is
//!   taken as placed where she stands); holding the scripts' movies while
//!   covered, and waiting up to [`INTRO_WAIT`] for theirs once ready
//!   (none: the loading screen wipes back to play); an intro handed out
//!   but not playable (no movie decoder) keeps the cover up through the
//!   scripts' moves after it, then drops it; the [`FADE`] from
//!   black into the intro movie; the [`CAP`] past which the cover gives
//!   up waiting for her or the pipelines.

/// State `0x6D19FA15`'s ticks in a row with nothing changed before it
/// lets the players go (from the 360 code: `0x8220FEC8`, `9 < count`).
pub const QUIET_TICKS: u32 = 10;
/// WaitForStreaming's ticks: InGame comes on the tick its count passes
/// this (from the 360 code: `10 < count` in state `0x53056C27`'s update
/// `0x8220F8B8`; WaitForStreaming's update `0x8220F0D0` also waits 10
/// frames, see `docs/fidelity/game-flow.md`).
pub const STREAM_TICKS: u32 = 10;
/// WaitForStreaming's time limit, seconds (from the 360 code:
/// `*0x82B7CBA4` = 30.0).
pub const STREAM_CAP: f32 = 30.0;
/// Seconds after the scripts start that she counts as placed where she
/// stands if they never move her (invented).
pub const PLACE_WAIT: f32 = 2.0;
/// Seconds the ready cover waits for the scripts' intro movie
/// (invented).
pub const INTRO_WAIT: f32 = 5.0;
/// Seconds the opened intro gets to present its first frame before it
/// counts as not playing (invented).
pub const FIRST_FRAME_WAIT: f32 = 10.0;
/// Seconds of the fade from black into the intro movie (invented).
pub const FADE: f32 = 0.5;
/// Seconds after which the cover stops waiting for her and the pipelines
/// (invented; as [`crate::loading::LOADING_CAP`]).
pub const CAP: f32 = 90.0;

/// The 360 state the cover is in, or the port's own waits after it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    /// Loading: `quiet` ticks in a row with nothing changed.
    Loading { quiet: u32 },
    /// WaitForStreaming: its ticks and seconds.
    Streaming { ticks: u32, secs: f32 },
    /// InGame reached: waiting for her to stand and the pipelines to be
    /// built (invented).
    Settling,
    /// Ready: the scripts' intro movie may come (invented wait).
    Intro { waited: f32 },
    /// The intro is open: black until its first frame is presented
    /// (invented, up to [`FIRST_FRAME_WAIT`]).
    Handover { waited: f32 },
}

/// Why the scripts' intro was handed out but not played.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip {
    /// No movie decoder (ffmpeg) was found.
    NoDecoder,
    /// The decoder or the movie would not open (a decoder that cannot be
    /// run, such as one on a network share; a missing file).
    OpenError,
    /// Opened, but no frame came within [`FIRST_FRAME_WAIT`] (or the
    /// stream ended first).
    NoFrame,
}

impl Skip {
    pub fn name(self) -> &'static str {
        match self {
            Skip::NoDecoder => "no movie decoder",
            Skip::OpenError => "the movie would not open",
            Skip::NoFrame => "no frame was presented",
        }
    }
}

/// How the scripts' intro went, for the check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intro {
    /// Its first frame was presented.
    Presented,
    Skipped(Skip),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    /// The loading screen (over black) is all that shows.
    Covered(Phase),
    /// Fading from black into the intro movie: `left` seconds.
    FadingOut { left: f32 },
    /// Play shows.
    Clear,
}

/// What the cover looks at each tick.
#[derive(Clone, Copy, Debug, Default)]
pub struct Inputs {
    /// What near her (and of the island's tiles) is still loading.
    pub loads: crate::loading::Loads,
    /// The scripts run.
    pub scripts: bool,
    /// She stands (on the ground or in a seat), not falling.
    pub standing: bool,
    /// How many times the scripts (or the start) have put her somewhere.
    pub placements: u32,
    /// Pipelines listed for building ahead not yet built.
    pub pipelines_left: usize,
}

#[derive(Clone, Debug)]
pub struct Cover {
    pub state: State,
    /// Seconds since it went up.
    pub age: f32,
    /// Seconds the scripts have run.
    scripts_for: f32,
    /// Placements seen when it went up, and last tick.
    placements: Option<(u32, u32)>,
    /// She was placed since it went up (or taken as placed).
    pub placed: bool,
    /// The scripts' intro was handed out (played, or skipped when it
    /// could not be opened).
    pub intro_taken: bool,
    /// Why it was skipped, if it was.
    pub skip: Option<Skip>,
}

impl Default for Cover {
    fn default() -> Self {
        Self::clear()
    }
}

impl Cover {
    /// Up: New Game (or a save) was just accepted.
    pub fn raise() -> Self {
        Self {
            state: State::Covered(Phase::Loading { quiet: 0 }),
            age: 0.0,
            scripts_for: 0.0,
            placements: None,
            placed: false,
            intro_taken: false,
            skip: None,
        }
    }

    /// Down: nothing covers.
    pub fn clear() -> Self {
        Self {
            state: State::Clear,
            ..Self::raise()
        }
    }

    /// Whether only black and the loading screen show.
    pub fn covered(&self) -> bool {
        matches!(self.state, State::Covered(_))
    }

    /// How dark the cover is over what shows, 0 to 1.
    pub fn black(&self) -> f32 {
        match self.state {
            State::Covered(_) => 1.0,
            State::FadingOut { left } => (left / FADE).clamp(0.0, 1.0),
            State::Clear => 0.0,
        }
    }

    /// Whether the scripts' movies wait: while covered and not yet ready.
    pub fn holds_movies(&self) -> bool {
        !self.intro_taken
            && matches!(self.state, State::Covered(p) if !matches!(p, Phase::Intro { .. }))
    }

    /// The scripts' movie (the intro) is open: the cover stays black
    /// until its first frame is presented
    /// ([`movie_presented`](Self::movie_presented)).
    pub fn movie_started(&mut self) -> Option<String> {
        if !self.covered() {
            return None;
        }
        self.intro_taken = true;
        self.state = State::Covered(Phase::Handover { waited: 0.0 });
        Some(format!(
            "cover: the intro is open at {:.1} s: black until its first frame",
            self.age
        ))
    }

    /// Whether the cover waits for the open intro's first frame.
    pub fn in_handover(&self) -> bool {
        matches!(self.state, State::Covered(Phase::Handover { .. }))
    }

    /// The intro's first frame is being presented: the cover fades into
    /// it from this frame on.
    pub fn movie_presented(&mut self) -> Option<String> {
        if !self.in_handover() {
            return None;
        }
        self.state = State::FadingOut { left: FADE };
        Some(format!(
            "cover: the intro's first frame is up at {:.1} s: fading into it",
            self.age
        ))
    }

    /// The open intro has had [`FIRST_FRAME_WAIT`] without a frame.
    pub fn handover_expired(&self) -> bool {
        matches!(
            self.state,
            State::Covered(Phase::Handover { waited }) if waited >= FIRST_FRAME_WAIT
        )
    }

    /// The scripts' movie (the intro) was handed out but could not be
    /// played (no decoder): the scripts go straight on (they seat her in
    /// the start's boat), so the cover stays and counts Loading again,
    /// dropping (with the loading screen's wipe back) once that settles.
    pub fn movie_skipped(&mut self, why: Skip) -> Option<String> {
        if !self.covered() {
            return None;
        }
        self.intro_taken = true;
        self.skip = Some(why);
        self.state = State::Covered(Phase::Loading { quiet: 0 });
        Some(format!(
            "cover: the intro could not play at {:.1} s ({}): Loading again until she settles",
            self.age,
            why.name()
        ))
    }

    /// Moves the fade on by a frame's `dt` (the movie plays; the game
    /// waits).
    pub fn frame(&mut self, dt: f32) {
        match &mut self.state {
            State::FadingOut { left } => {
                *left -= dt;
                if *left <= 0.0 {
                    self.state = State::Clear;
                }
            }
            State::Covered(Phase::Handover { waited }) => *waited += dt,
            _ => {}
        }
    }

    /// One update of `dt` seconds, once a frame as the 360's state update
    /// runs (its clock adds a fixed step per update): a log line when the
    /// state changes.
    pub fn tick(&mut self, i: Inputs, dt: f32) -> Option<String> {
        let State::Covered(phase) = self.state else {
            return None;
        };
        self.age += dt;
        if i.scripts {
            self.scripts_for += dt;
        }
        let (first, last) = *self.placements.get_or_insert((i.placements, i.placements));
        let moved = i.placements != last;
        self.placements = Some((first, i.placements));
        if i.placements != first || (!self.placed && i.standing && self.scripts_for >= PLACE_WAIT) {
            self.placed = true;
        }
        let capped = self.age >= CAP;
        let next = match phase {
            // A move of hers starts Loading over, wherever it was (not
            // past the cap: moves must not hold it up for good).
            _ if moved && !capped => Phase::Loading { quiet: 0 },
            Phase::Loading { quiet } => {
                let still = !i.loads.any() && i.scripts && i.standing && self.placed;
                let quiet = if still { quiet + 1 } else { 0 };
                if quiet >= QUIET_TICKS || capped {
                    Phase::Streaming {
                        ticks: 0,
                        secs: 0.0,
                    }
                } else {
                    Phase::Loading { quiet }
                }
            }
            Phase::Streaming { ticks, secs } => {
                let (ticks, secs) = (ticks + 1, secs + dt);
                if (ticks > STREAM_TICKS && !i.loads.any()) || secs > STREAM_CAP || capped {
                    Phase::Settling
                } else {
                    Phase::Streaming { ticks, secs }
                }
            }
            Phase::Settling => {
                if (i.standing && self.placed && i.pipelines_left == 0) || capped {
                    Phase::Intro { waited: 0.0 }
                } else {
                    Phase::Settling
                }
            }
            Phase::Intro { waited } => Phase::Intro {
                waited: waited + dt,
            },
            // The movie's frames move it on ([`Cover::frame`]).
            Phase::Handover { waited } => Phase::Handover { waited },
        };
        if matches!(next, Phase::Intro { .. }) && self.intro_taken {
            self.state = State::Clear;
            return Some(format!(
                "cover: down after the skipped intro at {:.1} s (the loading screen wipes back){}",
                self.age,
                self.not_ready_text(next, i)
            ));
        }
        if let Phase::Intro { waited } = next
            && waited >= INTRO_WAIT
        {
            self.state = State::Clear;
            return Some(format!(
                "cover: no intro came: down at {:.1} s (the loading screen wipes back)",
                self.age
            ));
        }
        self.state = State::Covered(next);
        let changed = std::mem::discriminant(&phase) != std::mem::discriminant(&next);
        changed.then(|| {
            format!(
                "cover: {} at {:.1} s{}{}",
                match next {
                    Phase::Loading { .. } => "Loading again (she was moved)",
                    Phase::Streaming { .. } => "WaitForStreaming",
                    Phase::Settling => "InGame: waiting for her to stand and the pipelines",
                    Phase::Intro { .. } => "ready: the intro may play",
                    Phase::Handover { .. } => "waiting for the intro's first frame",
                },
                self.age,
                if capped { " (capped)" } else { "" },
                self.not_ready_text(next, i)
            )
        })
    }

    /// For the log: what the phase before `next` waited for and did not
    /// get (only a limit moves it on without), or nothing.
    fn not_ready_text(&self, next: Phase, i: Inputs) -> String {
        let mut left = Vec::new();
        if i.loads.any() && matches!(next, Phase::Streaming { .. } | Phase::Settling) {
            left.push(i.loads.to_string());
        }
        if matches!(next, Phase::Streaming { .. }) && !i.scripts {
            left.push("the scripts do not run".to_owned());
        }
        if matches!(next, Phase::Streaming { .. } | Phase::Intro { .. }) {
            if !self.placed {
                left.push("she was not put at her start".to_owned());
            }
            if !i.standing {
                left.push("she does not stand".to_owned());
            }
        }
        if matches!(next, Phase::Intro { .. }) && i.pipelines_left > 0 {
            left.push(format!("{} pipelines", i.pipelines_left));
        }
        if left.is_empty() {
            String::new()
        } else {
            format!("; NOT READY: {}", left.join(", "))
        }
    }

    /// A short name of the state, for the check's log.
    pub fn name(&self) -> &'static str {
        match self.state {
            State::Covered(Phase::Loading { .. }) => "Covered/Loading",
            State::Covered(Phase::Streaming { .. }) => "Covered/WaitForStreaming",
            State::Covered(Phase::Settling) => "Covered/Settling",
            State::Covered(Phase::Intro { .. }) => "Covered/Intro",
            State::Covered(Phase::Handover { .. }) => "Covered/Handover",
            State::FadingOut { .. } => "FadingOut",
            State::Clear => "Clear",
        }
    }
}

/// `--newgame-cover-check`: what each frame from New Game to the intro
/// showed.
#[derive(Clone, Debug, Default)]
pub struct Check {
    /// Frames since New Game.
    pub frames: u64,
    /// The first frame that showed the world with nothing over it.
    pub first_bad: Option<u64>,
    /// When the cover first stopped covering: whether she had been
    /// placed and stood.
    pub dropped: Option<(u64, bool)>,
    /// The frame the intro movie started on (or was skipped on).
    pub intro: Option<u64>,
    /// How it went.
    pub how: Option<Intro>,
    /// A movie decoder was found at the start (then a skipped intro
    /// fails).
    pub decoder: bool,
}

impl Check {
    /// A frame: `world` whether the world was drawn, `visible` whether it
    /// showed (nothing opaque over it), `placed` and `standing` hers.
    /// Returns its log line.
    pub fn frame(
        &mut self,
        cover: &Cover,
        world: bool,
        visible: bool,
        placed: bool,
        standing: bool,
    ) -> String {
        let n = self.frames;
        self.frames += 1;
        if self.intro.is_none() && visible && self.first_bad.is_none() {
            self.first_bad = Some(n);
        }
        if self.dropped.is_none() && !cover.covered() {
            self.dropped = Some((n, placed && standing));
        }
        format!(
            "newgame-cover: frame {n} {} world pass {} visible {} placed {placed} standing {standing}",
            cover.name(),
            if world { "ran" } else { "skipped" },
            visible
        )
    }

    /// The intro movie started on this frame (`skipped`: handed out but
    /// not playable).
    pub fn intro(&mut self, how: Intro) {
        if self.intro.is_none() {
            self.intro = Some(self.frames);
            self.how = Some(how);
        }
    }

    /// Whether the run has what the verdict needs: the intro, and the
    /// cover down.
    pub fn done(&self) -> bool {
        self.intro.is_some() && self.dropped.is_some()
    }

    /// PASS only if no frame before the intro showed the world and she
    /// was placed and standing when the cover dropped.
    pub fn verdict(&self) -> (bool, String) {
        if let Some(n) = self.first_bad {
            return (
                false,
                format!("FAIL frame {n} showed the world uncovered before the intro"),
            );
        }
        if let Some(Intro::Skipped(why)) = self.how
            && (self.decoder || why != Skip::NoDecoder)
        {
            return (
                false,
                format!(
                    "FAIL the intro was skipped ({}){}",
                    why.name(),
                    if self.decoder {
                        " with a decoder present"
                    } else {
                        ""
                    }
                ),
            );
        }
        match (self.intro, self.dropped) {
            (None, _) => (
                false,
                format!("FAIL timeout: no intro after {} frames", self.frames),
            ),
            (Some(_), Some((d, false))) => (
                false,
                format!("FAIL the cover dropped at frame {d} before she was placed and standing"),
            ),
            (Some(i), Some((d, true))) => (
                true,
                format!(
                    "PASS no world frame before the intro (frame {i}{}); cover dropped at frame {d} with her placed and standing",
                    match self.how {
                        Some(Intro::Skipped(why)) => format!(", skipped: {}", why.name()),
                        _ => ", its first frame presented".to_owned(),
                    }
                ),
            ),
            (Some(i), None) => (
                false,
                format!("FAIL the intro (frame {i}) came while covered"),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loading::Loads;

    /// Two world pieces to go.
    const PIECES: Loads = Loads {
        tiles: 0,
        vehicles: false,
        pieces: 2,
        props: 0,
    };

    const DT: f32 = 1.0 / 60.0;

    fn ready() -> Inputs {
        Inputs {
            loads: Loads::default(),
            scripts: true,
            standing: true,
            placements: 1,
            pipelines_left: 0,
        }
    }

    #[test]
    fn streaming_waits_for_the_world_up_to_the_cap() {
        let streaming = State::Covered(Phase::Streaming {
            ticks: 0,
            secs: 0.0,
        });
        let busy = Inputs {
            loads: PIECES,
            ..ready()
        };
        let mut c = Cover {
            state: streaming,
            ..Cover::raise()
        };
        for _ in 0..STREAM_TICKS * 3 {
            c.tick(busy, DT);
        }
        assert!(matches!(c.state, State::Covered(Phase::Streaming { .. })));
        // The frames are counted already: the first quiet one ends it.
        c.tick(ready(), DT);
        assert_eq!(c.state, State::Covered(Phase::Settling));
        c.state = streaming;
        let line = c.tick(busy, STREAM_CAP + 1.0).unwrap_or_default();
        assert!(line.contains("NOT READY: 2 world pieces"), "{line}");
        assert_eq!(c.state, State::Covered(Phase::Settling));
    }

    /// Ticks until the phase is no longer `Loading`/`Streaming`, counting.
    fn run(c: &mut Cover, i: Inputs, n: u32) {
        for _ in 0..n {
            c.tick(i, DT);
        }
    }

    #[test]
    fn up_from_the_first_frame() {
        let c = Cover::raise();
        assert!(c.covered());
        assert_eq!(c.black(), 1.0);
        assert!(c.holds_movies());
        assert!(!Cover::clear().covered());
    }

    #[test]
    fn loading_takes_ten_quiet_ticks_then_streaming_ten_more() {
        let mut c = Cover::raise();
        // The first tick sees placements 0, then she is placed.
        c.tick(
            Inputs {
                placements: 0,
                ..ready()
            },
            DT,
        );
        // Placed: a move, so Loading counts from 0.
        c.tick(ready(), DT);
        assert_eq!(c.state, State::Covered(Phase::Loading { quiet: 0 }));
        run(&mut c, ready(), QUIET_TICKS - 1);
        assert_eq!(
            c.state,
            State::Covered(Phase::Loading {
                quiet: QUIET_TICKS - 1
            })
        );
        c.tick(ready(), DT);
        assert!(matches!(c.state, State::Covered(Phase::Streaming { .. })));
        // InGame on the 11th tick of WaitForStreaming (`10 < count`).
        run(&mut c, ready(), STREAM_TICKS);
        assert!(matches!(c.state, State::Covered(Phase::Streaming { .. })));
        c.tick(ready(), DT);
        assert_eq!(c.state, State::Covered(Phase::Settling));
        c.tick(ready(), DT);
        assert!(matches!(c.state, State::Covered(Phase::Intro { .. })));
        assert!(!c.holds_movies());
    }

    #[test]
    fn a_busy_tick_starts_the_count_again() {
        let mut c = Cover::raise();
        c.tick(
            Inputs {
                placements: 0,
                ..ready()
            },
            DT,
        );
        run(&mut c, ready(), 6);
        c.tick(
            Inputs {
                loads: PIECES,
                ..ready()
            },
            DT,
        );
        assert_eq!(c.state, State::Covered(Phase::Loading { quiet: 0 }));
    }

    #[test]
    fn a_move_while_streaming_goes_back_to_loading() {
        let mut c = Cover::raise();
        c.tick(
            Inputs {
                placements: 0,
                ..ready()
            },
            DT,
        );
        run(&mut c, ready(), QUIET_TICKS + 1);
        assert!(matches!(c.state, State::Covered(Phase::Streaming { .. })));
        c.tick(
            Inputs {
                placements: 2,
                ..ready()
            },
            DT,
        );
        assert_eq!(c.state, State::Covered(Phase::Loading { quiet: 0 }));
    }

    #[test]
    fn streaming_ends_at_thirty_seconds() {
        let mut c = Cover {
            state: State::Covered(Phase::Streaming {
                ticks: 0,
                secs: 0.0,
            }),
            ..Cover::raise()
        };
        // Ticks of 4 s: the time passes 30 s on the 8th, before 10 ticks.
        for n in 1..=8 {
            c.tick(ready(), 4.0);
            if n < 8 {
                assert!(matches!(c.state, State::Covered(Phase::Streaming { .. })));
            }
        }
        assert!(!matches!(c.state, State::Covered(Phase::Streaming { .. })));
    }

    #[test]
    fn never_clear_before_she_is_placed_and_the_pipelines_are_built() {
        let mut c = Cover::raise();
        let waiting = Inputs {
            placements: 0,
            standing: false,
            pipelines_left: 5,
            ..ready()
        };
        // Up to just short of the cap: never ready.
        let ticks = ((CAP - 1.0) / DT) as u32;
        for _ in 0..ticks {
            c.tick(waiting, DT);
            assert!(c.holds_movies(), "{:?} at {}", c.state, c.age);
        }
        // Placed and standing, the pipelines still building.
        let mut c = Cover::raise();
        c.tick(
            Inputs {
                placements: 0,
                ..ready()
            },
            DT,
        );
        run(
            &mut c,
            Inputs {
                pipelines_left: 3,
                ..ready()
            },
            200,
        );
        assert_eq!(c.state, State::Covered(Phase::Settling));
        assert!(c.holds_movies());
        // Built: ready.
        c.tick(ready(), DT);
        assert!(matches!(c.state, State::Covered(Phase::Intro { .. })));
    }

    #[test]
    fn standing_unmoved_counts_as_placed_after_the_wait() {
        let mut c = Cover::raise();
        let still = Inputs {
            placements: 0,
            ..ready()
        };
        run(&mut c, still, ((PLACE_WAIT - 0.5) / DT) as u32);
        assert!(!c.placed);
        run(&mut c, still, (1.0 / DT) as u32);
        assert!(c.placed);
    }

    #[test]
    fn the_cap_lets_it_go() {
        let mut c = Cover::raise();
        let stuck = Inputs {
            loads: PIECES,
            ..ready()
        };
        run(&mut c, stuck, ((CAP + 1.0) / DT) as u32);
        assert!(!c.holds_movies());
    }

    /// An intro that could not play: the line that takes the cover down
    /// at the cap says what it went without; with all ready it says none.
    #[test]
    fn the_cover_down_after_a_skipped_intro_names_what_was_not_ready() {
        let last = |i: Inputs| {
            let mut c = Cover {
                state: State::Covered(Phase::Intro { waited: 0.0 }),
                placed: true,
                ..Cover::raise()
            };
            assert!(c.movie_skipped(Skip::OpenError).is_some());
            let mut said = None;
            for _ in 0..((CAP + 1.0) / DT) as u32 {
                said = c.tick(i, DT).or(said);
            }
            assert_eq!(c.state, State::Clear);
            said.unwrap_or_default()
        };
        let line = last(Inputs {
            standing: false,
            pipelines_left: 3,
            ..ready()
        });
        assert!(
            line.contains("skipped intro")
                && line.ends_with("; NOT READY: she does not stand, 3 pipelines"),
            "{line}"
        );
        let line = last(ready());
        assert!(
            line.contains("skipped intro") && !line.contains("NOT READY"),
            "{line}"
        );
    }

    /// Past the cap even moves of hers without end do not keep it up, and
    /// each step past it says what it went without.
    #[test]
    fn the_cap_holds_against_endless_moves() {
        let mut c = Cover::raise();
        let mut said = Vec::new();
        for n in 0..((CAP + INTRO_WAIT + 2.0) / DT) as u32 {
            let i = Inputs {
                loads: PIECES,
                standing: false,
                placements: n,
                pipelines_left: 3,
                ..ready()
            };
            said.extend(c.tick(i, DT));
        }
        assert_eq!(c.state, State::Clear);
        let all = said.join("\n");
        for left in ["2 world pieces", "she does not stand", "3 pipelines"] {
            assert!(all.contains(left), "{all}");
        }
    }

    #[test]
    fn fades_into_the_intro_or_wipes_back_without_one() {
        let mut c = Cover {
            state: State::Covered(Phase::Intro { waited: 0.0 }),
            ..Cover::raise()
        };
        assert!(c.movie_started().is_some());
        // Black until the intro's first frame is presented.
        c.frame(1.0);
        assert!(c.in_handover() && c.covered());
        assert!(c.movie_presented().is_some());
        assert_eq!(c.black(), 1.0);
        c.frame(FADE / 2.0);
        assert!((c.black() - 0.5).abs() < 1e-3);
        c.frame(FADE);
        assert_eq!(c.state, State::Clear);

        let mut c = Cover {
            state: State::Covered(Phase::Intro { waited: 0.0 }),
            ..Cover::raise()
        };
        run(&mut c, ready(), (INTRO_WAIT / DT) as u32 + 1);
        assert_eq!(c.state, State::Clear);
    }

    /// The merge queue's run of c981aba5: no ffmpeg, so `01_AOA_J` could
    /// not be opened; the cover waited [`INTRO_WAIT`] for an intro that
    /// had been handed out already and dropped onto the world (frame 252).
    #[test]
    fn an_intro_that_cannot_play_keeps_the_cover_until_she_settles() {
        let mut c = Cover {
            state: State::Covered(Phase::Intro { waited: 0.0 }),
            placed: true,
            ..Cover::raise()
        };
        c.tick(ready(), DT);
        let mut k = Check::default();
        assert!(c.movie_skipped(Skip::NoDecoder).is_some());
        k.intro(Intro::Skipped(Skip::NoDecoder));
        assert!(c.covered() && !c.holds_movies());
        // Past the old wait: still covered while the scripts seat her.
        run(
            &mut c,
            Inputs {
                placements: 2,
                standing: false,
                ..ready()
            },
            (INTRO_WAIT / DT) as u32 + 10,
        );
        assert!(c.covered(), "{:?}", c.state);
        assert!(k.frame(&c, true, false, true, false).contains("Covered"));
        // She stands in the boat: Loading, WaitForStreaming, then down.
        for _ in 0..(QUIET_TICKS + STREAM_TICKS + 3) {
            c.tick(
                Inputs {
                    placements: 2,
                    ..ready()
                },
                DT,
            );
        }
        assert_eq!(c.state, State::Clear);
        k.frame(&c, true, true, true, true);
        let (ok, line) = k.verdict();
        assert!(ok && line.contains("skipped"), "{line}");
    }

    /// The same run as the check saw it: no intro taken, the cover down
    /// by its wait, the world shown: FAIL at that frame.
    #[test]
    fn the_old_drop_without_an_intro_fails() {
        let mut c = Cover {
            state: State::Covered(Phase::Intro { waited: 0.0 }),
            placed: true,
            ..Cover::raise()
        };
        let mut k = Check::default();
        run(&mut c, ready(), (INTRO_WAIT / DT) as u32 + 1);
        assert_eq!(c.state, State::Clear);
        k.frame(&c, true, true, true, true);
        let (ok, line) = k.verdict();
        assert!(!ok && line.contains("frame 0"), "{line}");
    }

    /// The merge queue's run of #777 with M2_FFMPEG on the NAS: the
    /// decoder was found but could not be run (os error 5), so the intro
    /// was skipped; that run passed. With a decoder present a skipped
    /// intro must fail, and say why.
    #[test]
    fn a_skipped_intro_fails_when_a_decoder_is_present() {
        for why in [Skip::OpenError, Skip::NoFrame, Skip::NoDecoder] {
            let mut k = Check {
                decoder: true,
                ..Check::default()
            };
            let up = Cover::raise();
            k.frame(&up, false, false, true, true);
            k.intro(Intro::Skipped(why));
            k.frame(&Cover::clear(), true, true, true, true);
            let (ok, line) = k.verdict();
            assert!(!ok && line.contains(why.name()), "{line}");
        }
        // No decoder at all: an open error still fails; no decoder passes
        // (noted).
        let mut k = Check::default();
        k.frame(&Cover::raise(), false, false, true, true);
        k.intro(Intro::Skipped(Skip::OpenError));
        k.frame(&Cover::clear(), true, true, true, true);
        assert!(!k.verdict().0);
        let mut k = Check::default();
        k.frame(&Cover::raise(), false, false, true, true);
        k.intro(Intro::Skipped(Skip::NoDecoder));
        k.frame(&Cover::clear(), true, true, true, true);
        let (ok, line) = k.verdict();
        assert!(ok && line.contains("no movie decoder"), "{line}");
    }

    #[test]
    fn an_open_intro_with_no_frame_runs_out() {
        let mut c = Cover {
            state: State::Covered(Phase::Intro { waited: 0.0 }),
            ..Cover::raise()
        };
        c.movie_started();
        c.frame(FIRST_FRAME_WAIT - 0.1);
        assert!(!c.handover_expired());
        // The game's updates do not move the handover on.
        c.tick(ready(), 100.0);
        assert!(c.in_handover());
        c.frame(0.2);
        assert!(c.handover_expired());
        assert!(c.movie_skipped(Skip::NoFrame).is_some());
        assert_eq!(c.skip, Some(Skip::NoFrame));
        assert!(c.covered() && !c.holds_movies());
    }

    #[test]
    fn the_check_fails_on_a_world_frame_before_the_intro() {
        let mut k = Check::default();
        let up = Cover::raise();
        k.frame(&up, false, false, false, false);
        k.frame(&up, true, false, true, true);
        let mut clear = Cover::clear();
        k.frame(&clear, true, true, true, true);
        k.intro(Intro::Presented);
        let (ok, line) = k.verdict();
        assert!(!ok && line.contains("frame 2"), "{line}");

        let mut k = Check::default();
        k.frame(&up, false, false, false, false);
        k.frame(&up, true, false, true, true);
        clear.state = State::FadingOut { left: FADE };
        k.intro(Intro::Presented);
        k.frame(&clear, true, false, true, true);
        let (ok, line) = k.verdict();
        assert!(ok, "{line}");

        let mut k = Check::default();
        k.frame(&up, false, false, false, false);
        assert!(!k.verdict().0);
    }
}
