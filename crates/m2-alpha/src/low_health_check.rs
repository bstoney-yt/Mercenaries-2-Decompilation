//! `--low-health-check`: with the mission's scripts and the game's own HUD
//! running she is hurt to under 10 health, and the frames laid out are
//! looked through for the scripts' red over the whole screen: up at its
//! level, held, and gone again. Then she is hurt so again and killed as it
//! goes out, which has to end it at once.
//!
//! The mission's start has her in a speed boat, in a seat where no hit
//! reaches her (from the 360 code, 0x822889F8). For the check she is put on
//! foot ashore, and hurt once she stands there and nothing keeps her from
//! harm. What still does is in the line the check ends with.
//!
//! From the 360's scripts (`MrxGui.FadeToColor` and `FadeFromColor` as the
//! hero's survival mode calls them): red at 100 of 255, 0.3 s in, held to
//! 3 s after her health fell, 3 s out; and out in no time as she dies. The
//! slack allowed is the check's own.

use crate::check_wait;
use crate::game::Game;
use crate::gamehud::{GameHud, HudState};
use crate::mission::MissionLink;
use crate::ui;
use m2_engine::Install;
use m2_math::glam::Vec3;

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
    /// Whether she was put ashore, and how often she was hurt.
    ashore: bool,
    hurts: u32,
    /// How things stood at the last look, for the line it ends with.
    stands: String,
}

/// Why no hit would reach her now, if none would: as
/// `Combat::hurt_player` has it, and on foot she has to have landed.
fn out_of_harm(game: &Game) -> Option<String> {
    let p = game.scene.player.as_ref();
    let seat = p.and_then(|p| p.driving);
    if game.stopped {
        Some("the game is stopped".to_owned())
    } else if let Some(i) = seat.filter(|_| !game.combat.her_seat_vulnerable) {
        let v = game.scene.vehicles.get(i);
        Some(format!(
            "she is seated in {}, and the seat shields her",
            v.map_or("nothing", |v| v.spec.label.as_str())
        ))
    } else if seat.is_none() && !p.is_some_and(|p| p.landed) {
        Some("she has not landed".to_owned())
    } else if game.combat.untouchable() {
        Some("the scripts hold her invincible".to_owned())
    } else if game.combat.down > 0.0 {
        Some("she is down".to_owned())
    } else {
        None
    }
}

/// Puts her, seated, on foot over land at the default spawn, to land as
/// soon as there is ground under her. Whether she was seated.
fn put_ashore(game: &mut Game) -> bool {
    let Some(p) = game.scene.player.as_mut().filter(|p| p.driving.is_some()) else {
        return false;
    };
    let Some(world) = game.scene.world.as_ref() else {
        return false;
    };
    let (x, z) = crate::scene::DEFAULT_SPAWN;
    p.driving = None;
    p.step_out_at(&world.physics, Vec3::new(x, 400.0, z));
    game.ride = None;
    game.on_foot = true;
    true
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
            ashore: false,
            hurts: 0,
            stands: "nothing looked at yet".to_owned(),
        }
    }

    /// Hurts her to [`LEFT`] once it is time and a hit reaches her, and she
    /// is over `back`. She is put ashore first, once.
    fn hurt(&mut self, game: &mut Game, back: f32) {
        if self.t < HURT_AT {
            return;
        }
        if !self.ashore && put_ashore(game) {
            self.ashore = true;
            eprintln!("low-health-check: she was seated; put on foot ashore");
        }
        let hp = game.combat.hp;
        if out_of_harm(game).is_none() && hp > back {
            self.hurts += 1;
            eprintln!("low-health-check: hurt from {hp:.0} to {LEFT:.0}");
            game.combat.pending_hurt.push(hp - LEFT);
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
        self.stands = format!(
            "{}; the scripts running {}; {}",
            out_of_harm(game).unwrap_or("hits reach her".to_owned()),
            link.running(),
            check_wait::state(game)
        );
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
        let back = if self.step == Step::Heals {
            LEFT + 1.0
        } else {
            BACK
        };
        match self.step {
            Step::Heals | Step::Dies if self.seen == 0.0 => {
                if link.running() {
                    self.hurt(game, back);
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
            Step::Dies if red == 0 => {
                let how = format!("the red went before she could be killed: {}", self.stands);
                self.say(false, &how);
            }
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
                "not done after {:.0} s, at {:?}, {}, the red seen for {:.2} s (the game's HUD running: {}): {}",
                self.t,
                self.step,
                if self.hurts == 0 {
                    "could not judge, she was never hurt".to_owned()
                } else {
                    format!("she was hurt {} times", self.hurts)
                },
                self.seen,
                self.hud.game.as_ref().is_some_and(GameHud::ready),
                self.stands,
            );
            self.say(false, &how);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check_wait::tests::{game, wall};
    use crate::player::Intent;

    const TICK: f32 = 1.0 / 60.0;

    /// In the seat the mission starts her in no hit reaches her. The check
    /// puts her ashore, hurts her there, and not while she is invincible;
    /// what kept her from harm is told.
    #[test]
    fn she_is_hurt_ashore_and_not_in_her_seat() {
        let mut game = game();
        let (x, z) = crate::scene::DEFAULT_SPAWN;
        let land = Vec3::new(x, -0.5, z);
        wall(&mut game, 2, Vec3::new(50.0, 0.5, 50.0), land);
        let world = game.scene.world.as_mut().unwrap();
        let spec = crate::npc::tests::tank(Default::default());
        let id = world.physics.add_vehicle(&spec, Vec3::Y * 0.1, 0.0);
        game.scene.vehicles = vec![crate::traffic::tests::parked(spec, id, 0x50)];
        game.scene.player.as_mut().unwrap().driving = Some(0);
        let full = game.combat.hp;

        game.combat.pending_hurt.push(full - LEFT);
        game.step(Intent::default(), TICK);
        assert_eq!(game.combat.hp, full, "her seat shields her");
        let why = out_of_harm(&game).unwrap();
        assert!(why.contains("seated in test") && why.contains("shields"));
        // One that lets hits through keeps her from nothing.
        game.combat.her_seat_vulnerable = true;
        assert_eq!(out_of_harm(&game), None);
        game.combat.her_seat_vulnerable = false;

        let mut check = Check::new(None);
        let play = |check: &mut Check, game: &mut Game| {
            for _ in 0..60 {
                check.hurt(game, LEFT + 1.0);
                game.step(Intent::default(), TICK);
            }
        };
        play(&mut check, &mut game);
        assert!(!check.ashore, "not before it is time");
        check.t = HURT_AT;
        game.combat.invincible = true;
        play(&mut check, &mut game);
        assert!(check.ashore && game.focus().distance(Vec3::new(x, 0.0, z)) < 1.0);
        assert_eq!((check.hurts, game.combat.hp), (0, full));
        assert!(out_of_harm(&game).unwrap().contains("invincible"));
        game.combat.invincible = false;
        play(&mut check, &mut game);
        assert_eq!(check.hurts, 1);
        assert!((game.combat.hp - LEFT).abs() < 0.5, "{}", game.combat.hp);
        check.step = Step::Done;
    }
}
