//! `--jump-fire-check`: she holds fire through a standing jump and through
//! a fall, with her rifle and with a launcher. No shot may leave while she
//! is in the jump, its landing or the fall, and firing must start again
//! once she is back on her feet with the trigger still held. A rifle fires
//! before she jumps too. Prints a line a run, then `jump-fire-check: PASS`
//! or `FAIL` with what was wrong. Its numbers measure; nothing in play uses
//! them.
//!
//! Each part of a run waits for what it needs to see (the shot, the jump,
//! the landing), not for a set number of steps. What play itself brings has
//! a limit in seconds of play, which slow frames do not shorten. The island
//! comes in on its own threads, in real time, so the wait for that goes by
//! the clock on the wall as well.

use std::time::{Duration, Instant};

use m2_math::glam::Vec3;

use crate::combat::{Rounds, Trigger, Weapon};
use crate::game::Game;
use crate::player::Intent;

/// She is waited for to land at the start until both are over: this long in
/// real time, and this many seconds of play.
const LOAD_REAL: Duration = Duration::from_secs(180);
const LOAD: f32 = 60.0;
/// Standing before each run, seconds without a break.
const SETTLE: f32 = 1.0;
/// The least she stands with fire held before she jumps, or is lifted to
/// fall, seconds.
const LEAVE: f32 = 0.5;
/// The longest each part of a run is waited for, seconds of play.
const WAIT: f32 = 15.0;
/// How high she is lifted to fall, metres: under the 5 m that hurt her.
const LIFT: f32 = 4.0;
/// How long off the ground, with no jump, counts as falling, seconds.
const FALLING: f32 = 0.3;

/// What she is told for one step.
#[derive(Clone, Copy, Default)]
struct Press {
    select: Option<Weapon>,
    jump: bool,
    fire: bool,
}

/// What one step showed.
#[derive(Clone, Copy, Debug, Default)]
struct Seen {
    landed: bool,
    grounded: bool,
    in_jump: bool,
    down: bool,
    /// The weapon she has up.
    weapon: Weapon,
    /// Shots that left on this step.
    shots: u32,
}

/// The play the check watches: the game, or a test's stand-in.
trait Play {
    fn step(&mut self, press: Press) -> anyhow::Result<Seen>;
    /// A full clip for `weapon`.
    fn fill(&mut self, weapon: Weapon);
    /// Puts her [`LIFT`] over where she stands.
    fn lift(&mut self);
    /// Real time since some moment.
    fn real(&self) -> Duration;
}

/// Shots of one run: before she left the ground, in the jump or fall, and
/// once back on her feet; and the thing that never came, if one did not.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Shots {
    before: u32,
    off: u32,
    after: u32,
    missing: Option<&'static str>,
}

impl Shots {
    /// Whether the run is as the original has it.
    fn right(self) -> bool {
        self.missing.is_none() && self.off == 0
    }
}

/// Waits for her to land at the start, the island loading meanwhile.
fn lands(play: &mut impl Play, tick: f32) -> anyhow::Result<bool> {
    let from = play.real();
    let mut played = 0.0;
    while !play.step(Press::default())?.landed {
        played += tick;
        if played >= LOAD && play.real().saturating_sub(from) >= LOAD_REAL {
            return Ok(false);
        }
    }
    Ok(true)
}

/// One run: `weapon` through a jump, or a fall.
fn one(play: &mut impl Play, weapon: Weapon, jumps: bool, tick: f32) -> anyhow::Result<Shots> {
    let rifle = weapon == Weapon::Rifle;
    play.fill(weapon);
    let mut shots = Shots::default();
    // On her feet with `weapon` up, the last run's jump and shots over.
    let mut select = Some(weapon);
    let (mut stood, mut t, mut has_it) = (0.0, 0.0, false);
    while stood < SETTLE {
        if t >= WAIT {
            shots.missing = Some(if has_it {
                "standing still at the start"
            } else {
                "that weapon in her hands"
            });
            return Ok(shots);
        }
        let seen = play.step(Press {
            select: select.take(),
            ..Press::default()
        })?;
        let on_feet = seen.landed && seen.grounded && !seen.in_jump && !seen.down;
        has_it = seen.weapon == weapon;
        stood = if on_feet && has_it { stood + tick } else { 0.0 };
        t += tick;
    }
    // Fire held; off the ground; back on her feet, fire still held. The
    // launcher's one round is kept: its trigger is pulled in the air.
    let mut air = 0.0;
    for (part, missing) in [
        "a shot before she left the ground",
        "the jump or the fall",
        "a shot back on her feet",
    ]
    .into_iter()
    .enumerate()
    {
        if part == 1 && !jumps {
            play.lift();
        }
        let mut t = 0.0;
        loop {
            let seen = play.step(Press {
                jump: part == 1 && jumps,
                fire: rifle || part == 2,
                ..Press::default()
            })?;
            t += tick;
            air = if seen.grounded { 0.0 } else { air + tick };
            let off = seen.in_jump || air > FALLING;
            if off {
                shots.off += seen.shots;
            } else if part == 2 {
                shots.after += seen.shots;
            } else {
                shots.before += seen.shots;
            }
            let done = match part {
                0 => t >= LEAVE && (!rifle || shots.before > 0),
                1 => off,
                _ => shots.after > 0,
            };
            if done {
                break;
            }
            if t >= WAIT {
                shots.missing = Some(missing);
                return Ok(shots);
            }
        }
    }
    Ok(shots)
}

/// The four runs: what was wrong with each that was, or why none ran.
fn watch(play: &mut impl Play, launcher: Weapon, tick: f32) -> anyhow::Result<Vec<String>> {
    if !lands(play, tick)? {
        return Ok(vec!["she never landed".to_owned()]);
    }
    let mut wrong = Vec::new();
    for weapon in [Weapon::Rifle, launcher] {
        for jumps in [true, false] {
            let shots = one(play, weapon, jumps, tick)?;
            let line = format!(
                "{weapon:?}, {}: {} shots before, {} off her feet, {} after{}",
                if jumps { "a jump" } else { "a fall" },
                shots.before,
                shots.off,
                shots.after,
                shots
                    .missing
                    .map_or(String::new(), |m| format!(", never saw {m}"))
            );
            let right = shots.right();
            eprintln!(
                "jump-fire-check: {line}: {}",
                if right { "right" } else { "wrong" }
            );
            if !right {
                wrong.push(line);
            }
        }
    }
    Ok(wrong)
}

/// The game itself, `step` taking each step of play.
struct InGame<'a, F> {
    game: &'a mut Game,
    step: F,
    began: Instant,
}

impl<F: FnMut(&mut Game, Intent) -> anyhow::Result<()>> Play for InGame<'_, F> {
    fn step(&mut self, press: Press) -> anyhow::Result<Seen> {
        let fired = |game: &Game| {
            let f = &game.combat.fired;
            f.rifle + f.rockets + f.lobbed
        };
        let had = fired(self.game);
        let intent = Intent {
            jump: press.jump,
            trigger: Trigger {
                fire: press.fire,
                select: press.select,
                ..Trigger::default()
            },
            ..Intent::default()
        };
        (self.step)(self.game, intent)?;
        let shots = fired(self.game) - had;
        let weapon = self.game.combat.weapon;
        Ok(self
            .game
            .scene
            .player
            .as_ref()
            .map_or(Seen::default(), |p| Seen {
                landed: p.landed,
                grounded: p.character.grounded,
                in_jump: p.in_jump(),
                down: p.down,
                weapon,
                shots,
            }))
    }

    fn fill(&mut self, weapon: Weapon) {
        let combat = &mut self.game.combat;
        if weapon == Weapon::Rifle {
            combat.rifle_rounds.clip = combat.rifle.clip;
        } else {
            combat.second = Some(weapon);
            combat.launcher_rounds = Some(Rounds {
                clip: combat.launcher.clip.max(1),
                stored: 0,
            });
        }
    }

    fn lift(&mut self) {
        if let Some(p) = self.game.scene.player.as_mut() {
            p.character.position += Vec3::Y * LIFT;
            p.character.grounded = false;
        }
    }

    fn real(&self) -> Duration {
        self.began.elapsed()
    }
}

/// Runs the check, `step` taking each step of play.
pub fn run(
    game: &mut Game,
    tick: f32,
    step: impl FnMut(&mut Game, Intent) -> anyhow::Result<()>,
) -> anyhow::Result<bool> {
    let launcher = game.combat.launcher.slot();
    let mut play = InGame {
        game,
        step,
        began: Instant::now(),
    };
    let wrong = watch(&mut play, launcher, tick)?;
    if wrong.is_empty() {
        eprintln!("jump-fire-check: PASS");
    } else {
        eprintln!("jump-fire-check: FAIL {}", wrong.join("; "));
    }
    Ok(wrong.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TICK: f32 = 1.0 / 60.0;

    /// A stand-in for the game with a clock of its own.
    struct Fake {
        /// Real time a step takes, and since the start.
        frame: Duration,
        real: Duration,
        /// When, in real time, the ground under her has loaded.
        loaded: Duration,
        /// Seconds of play she is off her feet for, and has left of it.
        flight: f32,
        left: f32,
        jumping: bool,
        /// Steps a press of jump finds her unready, before each jump.
        unready: u32,
        presses: u32,
        /// She fires in the air too, or not again after it.
        fires_in_air: bool,
        fires_after: bool,
        flown: bool,
        weapon: Weapon,
        /// A weapon asked for is not taken up.
        keeps_weapon: bool,
        clip: u32,
        cooling: f32,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                frame: Duration::from_millis(1),
                real: Duration::ZERO,
                loaded: Duration::ZERO,
                flight: 1.0,
                left: 0.0,
                jumping: false,
                unready: 0,
                presses: 0,
                fires_in_air: false,
                fires_after: true,
                flown: false,
                weapon: Weapon::Rifle,
                keeps_weapon: false,
                clip: 0,
                cooling: 0.0,
            }
        }

        fn wrong(mut self) -> Vec<String> {
            watch(&mut self, Weapon::Rpg, TICK).unwrap()
        }
    }

    impl Play for Fake {
        fn step(&mut self, press: Press) -> anyhow::Result<Seen> {
            self.real += self.frame;
            if !self.keeps_weapon {
                self.weapon = press.select.unwrap_or(self.weapon);
            }
            self.cooling -= TICK;
            self.left -= TICK;
            if press.jump && self.left <= 0.0 {
                self.presses += 1;
                if self.presses > self.unready {
                    (self.left, self.jumping) = (self.flight, true);
                    (self.presses, self.flown) = (0, true);
                }
            }
            let off = self.left > 0.0;
            let may = if off {
                self.fires_in_air
            } else {
                self.fires_after || !self.flown
            };
            let shoots = press.fire && may && self.clip > 0 && self.cooling <= 0.0;
            if shoots {
                self.clip -= 1;
                self.cooling = 0.1;
            }
            Ok(Seen {
                landed: self.real >= self.loaded,
                grounded: !off,
                in_jump: off && self.jumping,
                down: false,
                weapon: self.weapon,
                shots: u32::from(shoots),
            })
        }

        fn fill(&mut self, weapon: Weapon) {
            self.clip = if weapon == Weapon::Rifle { 30 } else { 1 };
            self.flown = false;
        }

        fn lift(&mut self) {
            (self.left, self.jumping, self.flown) = (self.flight, false, true);
        }

        fn real(&self) -> Duration {
            self.real
        }
    }

    #[test]
    fn a_shot_off_her_feet_or_none_after_fails() {
        assert_eq!(Fake::new().wrong(), Vec::<String>::new());
        let mut p = Fake::new();
        p.fires_in_air = true;
        let wrong = p.wrong();
        assert_eq!(wrong.len(), 4, "{wrong:?}");
        let mut p = Fake::new();
        p.fires_after = false;
        let wrong = p.wrong();
        assert_eq!(wrong.len(), 4, "{wrong:?}");
        assert!(
            wrong
                .iter()
                .all(|w| w.ends_with("never saw a shot back on her feet"))
        );
    }

    /// The launcher asked for but her rifle still up: its runs are wrong,
    /// not the rifle's over again.
    #[test]
    fn a_launcher_not_taken_up_fails_its_runs() {
        let mut p = Fake::new();
        p.keeps_weapon = true;
        let wrong = p.wrong();
        assert_eq!(wrong.len(), 2, "{wrong:?}");
        assert!(
            wrong
                .iter()
                .all(|w| w.starts_with("Rpg") && w.ends_with("never saw that weapon in her hands"))
        );
    }

    /// The ground loads in real time: steps that run through in no time do
    /// not use up the wait for it, nor do steps of seconds each.
    #[test]
    fn the_wait_for_the_island_goes_by_the_clock() {
        for (frame, loaded) in [(1, 90_000), (5_000, 200_000)] {
            let mut p = Fake::new();
            p.frame = Duration::from_millis(frame);
            p.loaded = Duration::from_millis(loaded);
            assert_eq!(p.wrong(), Vec::<String>::new(), "{frame} ms a step");
        }
        // It ends all the same when nothing comes.
        let mut p = Fake::new();
        p.frame = Duration::from_millis(100);
        p.loaded = Duration::MAX;
        assert_eq!(p.wrong(), ["she never landed"]);
    }

    /// A press of jump that finds her unready is not the end of it, nor a
    /// flight longer than thought: the check waits for the jump and for
    /// the shot, not for a number of steps.
    #[test]
    fn a_run_waits_for_the_jump_and_for_the_shot() {
        let mut p = Fake::new();
        p.unready = 40;
        p.flight = 5.0;
        assert_eq!(p.wrong(), Vec::<String>::new());
        let mut p = Fake::new();
        p.unready = u32::MAX;
        let wrong = p.wrong();
        assert_eq!(wrong.len(), 2, "{wrong:?}");
        assert!(wrong[0].ends_with("never saw the jump or the fall"));
    }
}
