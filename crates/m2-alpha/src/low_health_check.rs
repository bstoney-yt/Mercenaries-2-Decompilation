//! `--low-health-check`: with the mission's scripts and the game's own HUD
//! running she is hurt to under 10 health, and the frames laid out are
//! looked through for the scripts' red over the whole screen: up at its
//! level, held, and gone again. Then she is hurt so again and killed as it
//! goes out, which has to end it at once.
//!
//! From the 360's scripts (`MrxGui.FadeToColor` and `FadeFromColor` as the
//! hero's survival mode calls them): red at 100 of 255, 0.3 s in, held to
//! 3 s after her health fell, 3 s out; and out in no time as she dies. The
//! slack allowed is the check's own.

use crate::game::Game;
use crate::gamehud::{GameHud, HudState};
use crate::mission::MissionLink;
use crate::ui;
use m2_engine::Install;

/// When she is hurt, seconds in, and how long the check goes on trying
/// (the start's scenes may keep her from harm).
const HURT_AT: f32 = 8.0;
const GIVE_UP: f32 = 70.0;
/// The health she is hurt to, and what she has to be back at to be hurt
/// again (over 10, where survival mode ends).
const LEFT: f32 = 5.0;
const BACK: f32 = 12.0;
/// Seconds between the frames looked at.
const EVERY: f32 = 0.05;
/// The red's level, of 255, and the slack on it.
const LEVEL: (u8, u8) = (100, 3);
/// Seconds it is at its level and in sight at all, each the least and the
/// most allowed: the scripts' 2.7 s (3 s less the 0.3 s in), and 6 s, or
/// up to 2 s after her health is back at 10 (healing starts 4 s in and
/// starts the way out again, over 2 s).
const HELD: (f32, f32) = (2.3, 3.3);
const SEEN: (f32, f32) = (5.4, 8.5);
/// How long the red is up before she is killed: the scripts keep her from
/// death for the first 3 s, and it goes out from then on.
const KILL_AFTER: f32 = 3.3;
/// How soon after her death it has to be gone (it would take some 2.5 s by
/// itself), and how long it is watched to stay so, seconds.
const GONE: f32 = 0.5;
const WATCH: f32 = 2.0;

/// What the check is at.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    /// The first time: hurt, and left to heal.
    Heals,
    /// The second time, up to her death.
    Dies,
    /// She died this long ago.
    Dead(f32),
    Done,
}

pub struct Check {
    t: f32,
    wait: f32,
    hud: ui::Hud,
    settings: crate::config::Config,
    step: Step,
    /// Seconds the red was seen and at its level this time, and the most it
    /// was.
    seen: f32,
    held: f32,
    most: u8,
}

/// One tick of the check, if it was asked for; `view` is the picture's field
/// of view and aspect ratio.
pub fn tick(
    check: &mut Option<Check>,
    game: &mut Game,
    link: &MissionLink,
    view: (f32, f32),
    tick: f32,
) {
    if let Some(c) = check {
        let mut info = crate::hud_info(game, Some(link), view.0, view.1);
        info.game = Some(HudState::of(game));
        c.tick(game, link, info, tick);
    }
}

/// A run that ends before the check does says so.
impl Drop for Check {
    fn drop(&mut self) {
        self.end();
    }
}

impl Check {
    /// The check, with `--low-health-check`.
    pub fn asked(options: &crate::Options, install: &Install, game: &Game) -> Option<Self> {
        let mode = crate::Mode::Island(None);
        let hud = || crate::game_hud(Some(install), &mode, false, game);
        options.low_health_check.then(|| Self::new(hud()))
    }

    /// `game`: the game's own HUD, the one play draws.
    fn new(game: Option<GameHud>) -> Self {
        let mut hud = ui::Hud::new();
        hud.game = game;
        hud.wait = true;
        Self {
            t: 0.0,
            wait: 0.0,
            hud,
            settings: Default::default(),
            step: Step::Heals,
            seen: 0.0,
            held: 0.0,
            most: 0,
        }
    }

    fn tick(&mut self, game: &mut Game, link: &MissionLink, info: ui::HudInfo, tick: f32) {
        self.t += tick;
        self.wait += tick;
        if self.step == Step::Done || self.wait < EVERY {
            return;
        }
        let dt = std::mem::take(&mut self.wait);
        let input = ui::headless_input(640, 360, f64::from(self.t));
        let _ = self.hud.build(input, &info, &mut self.settings);
        let running = self.hud.game.as_ref().is_some_and(GameHud::ready);
        if self.t >= GIVE_UP {
            return self.end();
        }
        if !running {
            if self.seen > 0.0 || self.step != Step::Heals {
                self.say(false, "the game's own HUD stopped");
            }
            return;
        }
        let red = self.hud.red_over_all();
        if red > 0 {
            self.seen += dt;
            self.most = self.most.max(red);
            if red.abs_diff(LEVEL.0) <= LEVEL.1 {
                self.held += dt;
            }
        }
        let hp = game.combat.hp;
        let back = if self.step == Step::Heals {
            LEFT + 1.0
        } else {
            BACK
        };
        match self.step {
            Step::Heals | Step::Dies if self.seen == 0.0 => {
                if link.running() && self.t >= HURT_AT && hp > back {
                    eprintln!("low-health-check: hurt from {hp:.0} to {LEFT:.0}");
                    game.combat.pending_hurt.push(hp - LEFT);
                }
            }
            Step::Heals if red == 0 => {
                let within = |t: f32, (least, most): (f32, f32)| (least..=most).contains(&t);
                let told = format!(
                    "the red over the game's HUD was in sight for {:.2} s, {:.2} s of it at its level, at most {} of 255",
                    self.seen, self.held, self.most
                );
                if self.most.abs_diff(LEVEL.0) <= LEVEL.1
                    && within(self.held, HELD)
                    && within(self.seen, SEEN)
                {
                    eprintln!("low-health-check: {told}");
                    self.step = Step::Dies;
                    (self.seen, self.held) = (0.0, 0.0);
                } else {
                    self.say(false, &told);
                }
            }
            Step::Dies if game.combat.down > 0.0 => self.step = Step::Dead(0.0),
            Step::Dies if red == 0 => self.say(false, "the red went before she could be killed"),
            Step::Dies if self.seen >= KILL_AFTER => {
                eprintln!("low-health-check: killed with the red at {red} of 255");
                game.combat.pending_hurt.push(10_000.0);
            }
            Step::Dead(since) => {
                let since = since + dt;
                self.step = Step::Dead(since);
                if since > GONE && red > 0 {
                    self.say(
                        false,
                        &format!("the red was still up {since:.2} s after her death"),
                    );
                } else if since > WATCH {
                    let most = self.most;
                    self.say(
                        true,
                        &format!("the red came to {most} of 255 over the game's HUD, held and went, and her death ended it"),
                    );
                }
            }
            _ => {}
        }
    }

    fn say(&mut self, ok: bool, how: &str) {
        self.step = Step::Done;
        println!(
            "low-health-check: {} {how}",
            if ok { "PASS" } else { "FAIL" }
        );
    }

    /// The run is over: says that it was not done, if it was not.
    fn end(&mut self) {
        if self.step != Step::Done {
            let how = format!(
                "not done after {:.0} s, at {:?}, the red seen for {:.2} s (the game's HUD running: {})",
                self.t,
                self.step,
                self.seen,
                self.hud.game.as_ref().is_some_and(GameHud::ready),
            );
            self.say(false, &how);
        }
    }
}
