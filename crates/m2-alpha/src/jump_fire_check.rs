//! `--jump-fire-check`: she holds fire through a standing jump and through
//! a fall, with her rifle and with a launcher. No shot may leave while she
//! is in the jump, its landing or the fall, and firing must start again
//! once she is back on her feet with the trigger still held. A rifle fires
//! before she jumps too. Prints a line a run and `jump-fire-check: PASS`
//! or `FAIL`. Its numbers measure; nothing in play uses them.

use m2_math::glam::Vec3;

use crate::combat::{Rounds, Trigger, Weapon};
use crate::game::Game;
use crate::player::Intent;

/// The longest she is waited for to land at the start, seconds of play.
const LOAD: f32 = 60.0;
/// Standing before each run, seconds.
const SETTLE: f32 = 1.0;
/// When she jumps, or is lifted to fall, seconds after fire is held.
const LEAVE: f32 = 0.5;
/// How long fire is held in all, seconds.
const SECONDS: f32 = 3.5;
/// How high she is lifted to fall, metres: under the 5 m that hurt her.
const LIFT: f32 = 4.0;
/// How long off the ground, with no jump, counts as falling, seconds.
const FALLING: f32 = 0.3;

/// Shots of one run: before she left the ground, in the jump or fall, and
/// once back on her feet.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Shots {
    before: u32,
    off: u32,
    after: u32,
    /// She was in the jump or fall at all.
    left: bool,
}

/// Whether a run is as the original has it. `holds`: fire was held before
/// she left the ground too.
fn right(s: Shots, holds: bool) -> bool {
    s.left && s.off == 0 && s.after > 0 && (!holds || s.before > 0)
}

fn fired(game: &Game) -> u32 {
    let f = &game.combat.fired;
    f.rifle + f.rockets + f.lobbed
}

/// Runs the check, `step` taking each step of play.
pub fn run(
    game: &mut Game,
    tick: f32,
    mut step: impl FnMut(&mut Game, Intent) -> anyhow::Result<()>,
) -> anyhow::Result<bool> {
    let steps = |seconds: f32| (seconds / tick).round() as u32;
    let landed = |game: &Game| game.scene.player.as_ref().is_some_and(|p| p.landed);
    let mut waited = 0;
    while !landed(game) && waited < steps(LOAD) {
        step(game, Intent::default())?;
        waited += 1;
    }
    if !landed(game) {
        eprintln!("jump-fire-check: FAIL she had not landed after {LOAD:.0} s");
        return Ok(false);
    }
    let mut ok = true;
    let launcher = game.combat.launcher.slot();
    for weapon in [Weapon::Rifle, launcher] {
        for jumps in [true, false] {
            // A full clip each, so that no reload falls into the run.
            let rifle = weapon == Weapon::Rifle;
            if rifle {
                game.combat.rifle_rounds.clip = game.combat.rifle.clip;
            } else {
                game.combat.second = Some(launcher);
                game.combat.launcher_rounds = Some(Rounds {
                    clip: game.combat.launcher.clip.max(1),
                    stored: 0,
                });
            }
            let select = Trigger {
                select: Some(weapon),
                ..Trigger::default()
            };
            for i in 0..steps(SETTLE) {
                let trigger = if i == 0 { select } else { Trigger::default() };
                step(
                    game,
                    Intent {
                        trigger,
                        ..Intent::default()
                    },
                )?;
            }
            let leave = steps(LEAVE);
            let mut shots = Shots::default();
            let mut off_ground = 0.0;
            for i in 0..steps(SECONDS) {
                if i == leave
                    && !jumps
                    && let Some(p) = game.scene.player.as_mut()
                {
                    p.character.position += Vec3::Y * LIFT;
                    p.character.grounded = false;
                }
                let intent = Intent {
                    jump: jumps && i == leave,
                    // The launcher's one round is kept for the jump: its
                    // trigger is pulled in the air.
                    trigger: Trigger {
                        fire: rifle || i > leave + steps(FALLING),
                        ..Trigger::default()
                    },
                    ..Intent::default()
                };
                let had = fired(game);
                step(game, intent)?;
                let now = fired(game) - had;
                let Some(p) = game.scene.player.as_ref() else {
                    continue;
                };
                off_ground = if p.character.grounded {
                    0.0
                } else {
                    off_ground + tick
                };
                if p.in_jump() || off_ground > FALLING {
                    shots.left = true;
                    shots.off += now;
                } else if shots.left {
                    shots.after += now;
                } else {
                    shots.before += now;
                }
            }
            let good = right(shots, rifle);
            ok &= good;
            eprintln!(
                "jump-fire-check: {weapon:?}, {}: {} shots before, {} off her feet, {} after: {}",
                if jumps { "a jump" } else { "a fall" },
                shots.before,
                shots.off,
                shots.after,
                if good { "right" } else { "wrong" }
            );
        }
    }
    eprintln!("jump-fire-check: {}", if ok { "PASS" } else { "FAIL" });
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shot_off_her_feet_or_none_after_fails() {
        let good = Shots {
            before: 5,
            off: 0,
            after: 9,
            left: true,
        };
        assert!(right(good, true));
        assert!(!right(Shots { off: 1, ..good }, true));
        assert!(!right(Shots { after: 0, ..good }, true));
        assert!(!right(Shots { before: 0, ..good }, true));
        assert!(right(Shots { before: 0, ..good }, false));
        assert!(!right(
            Shots {
                left: false,
                ..good
            },
            false
        ));
    }
}
