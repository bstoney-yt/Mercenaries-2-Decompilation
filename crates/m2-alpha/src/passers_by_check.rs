//! `--passers-by-check` (with `--mission`): people walk a street of
//! Maracaibo's centre away from any contract. She is put on a street the
//! new game's own layers ask 20 people for (`vz_state_mar_city_act1`),
//! where a contract's layer that is not loaded has a zone too, and turns
//! slowly on the spot. Prints a line each ten seconds and
//! `passers-by-check: PASS` or `FAIL`. Its numbers measure; nothing in
//! play uses them.
//!
//! The street is waited for by the wall clock, a frame drawn each step: a
//! whole city is read from disk meanwhile. The mission's scripts no longer
//! run by then, so a stop of the game they left on (`WaitForStreaming`)
//! would never end: it is ended here.

use std::time::Duration;

use m2_engine::world::is_walker;
use m2_math::glam::{Vec2, Vec3};

use crate::check_wait;
use crate::game::Game;
use crate::player::Intent;

/// Over the street, a little above it.
const STREET: Vec3 = Vec3::new(2544.0, -28.0, 1326.0);
/// The longest the street is waited for, wall clock.
const LOAD: Duration = Duration::from_secs(240);
/// How long she looks about, seconds, and how fast she turns, radians a
/// second (twice round).
const SECONDS: f32 = 60.0;
const TURN: f32 = 0.2;
/// Passers-by counted within this of her, metres: past it none is kept
/// (0x82263318).
const NEAR: f32 = m2_engine::population::PERSON_TAKE;
/// The fewest at once that pass: more than one group's two.
const LEAST: usize = 3;

/// The passers-by alive within [`NEAR`] of her.
fn about(game: &Game) -> usize {
    let her = game.focus();
    let flat = |p: Vec3| Vec2::new(p.x - her.x, p.z - her.z).length();
    (game.scene.people.npcs.iter())
        .filter(|n| n.alive && n.spawn.is_some_and(is_walker))
        .filter(|n| flat(n.character.position) <= NEAR)
        .count()
}

/// Puts her on the street and waits until she has landed there, with
/// `step` drawing each step. Whether she has.
fn land(
    game: &mut Game,
    now: &mut dyn FnMut() -> Duration,
    step: &mut dyn FnMut(&mut Game) -> anyhow::Result<()>,
) -> anyhow::Result<bool> {
    if let Some(p) = game.scene.player.as_mut() {
        // As the scripts move her (the new game may start her seated).
        p.drop_at(STREET);
        p.driving = None;
        p.chase_target = None;
    }
    game.teleported();
    if std::mem::take(&mut game.stopped) {
        eprintln!("passers-by-check: the scripts left the game stopped: it goes on without them");
    }
    step(game)?;
    let (landed, waited) = check_wait::until(
        game,
        "passers-by-check: waiting to land",
        LOAD,
        now,
        step,
        |game| game.scene.player.as_ref().is_some_and(|p| p.landed),
    )?;
    let (waited, state) = (waited.as_secs_f32(), check_wait::state(game));
    if landed {
        eprintln!("passers-by-check: landed after {waited:.0} s; {state}");
    } else {
        eprintln!("passers-by-check: FAIL she has not landed after {waited:.0} s; {state}");
    }
    Ok(landed)
}

/// Runs the check, `step` taking each step of play and drawing a frame
/// where it is asked to.
pub fn run(
    game: &mut Game,
    tick: f32,
    now: &mut dyn FnMut() -> Duration,
    mut step: impl FnMut(&mut Game, Intent, bool) -> anyhow::Result<()>,
) -> anyhow::Result<bool> {
    let steps = |seconds: f32| (seconds / tick).round() as u32;
    if !land(game, now, &mut |game| step(game, Intent::default(), true))? {
        return Ok(false);
    }
    let mut most = 0;
    for i in 1..=steps(SECONDS) {
        if let Some(p) = game.scene.player.as_mut() {
            p.yaw += TURN * tick;
        }
        step(game, Intent::default(), false)?;
        let now = about(game);
        most = most.max(now);
        if i.is_multiple_of(steps(10.0)) {
            eprintln!(
                "passers-by-check: {:.0} s: {now} within {NEAR:.0} m, {} wanted, at {:.0}; pursued: {}",
                i as f32 * tick,
                game.scene.people.walker_cap,
                game.focus(),
                !game.scene.people.pursuit.is_empty()
            );
        }
    }
    let ok = most >= LEAST;
    eprintln!(
        "passers-by-check: {} at most {most} passers-by at once in {SECONDS:.0} s, {LEAST} needed{}",
        if ok { "PASS" } else { "FAIL" },
        if ok {
            String::new()
        } else {
            format!(
                "; {} wanted at the end, pursued {}; {}",
                game.scene.people.walker_cap,
                !game.scene.people.pursuit.is_empty(),
                check_wait::state(game)
            )
        }
    );
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check_wait::tests::{clock, game, wall};

    const TICK: f32 = 1.0 / 60.0;

    /// The street, the `n`th thing put into `game`.
    fn street(game: &mut Game, n: u32) {
        let under = STREET - Vec3::Y * 1.0;
        wall(game, n, Vec3::new(60.0, 0.5, 60.0), under);
    }

    /// With the game left stopped by the scripts, which don't run here, she
    /// lands all the same.
    #[test]
    fn she_lands_though_the_scripts_left_the_game_stopped() {
        let mut game = game();
        street(&mut game, 2);
        game.stopped = true;
        let mut now = clock(Duration::from_millis(50));
        let mut step = |game: &mut Game| {
            game.step(Intent::default(), TICK);
            Ok(())
        };
        assert!(land(&mut game, &mut now, &mut step).unwrap());
        let her = game.focus();
        assert!(her.distance(STREET) < 2.0, "{her}");
    }

    /// A street that takes more than 120 s of play to come in, and little
    /// real time, is waited for; one that never comes is given up by the
    /// clock.
    #[test]
    fn the_street_is_waited_for_by_the_wall_clock() {
        for (comes, each) in [(true, 1), (false, 1000)] {
            let mut game = game();
            // Nothing at all under the street until then.
            let mut n = 0;
            let mut step = |game: &mut Game| {
                n += 1;
                if comes && n == 7500 {
                    street(game, 2);
                }
                game.step(Intent::default(), TICK);
                Ok(())
            };
            let mut now = clock(Duration::from_millis(each));
            assert_eq!(land(&mut game, &mut now, &mut step).unwrap(), comes);
        }
    }

    /// It passes with enough walkers about her and fails with none, and
    /// draws every step while it waits.
    #[test]
    fn it_passes_with_people_about_and_fails_without() {
        for people in [3, 0] {
            let mut game = game();
            street(&mut game, 2);
            (game.scene.people).add_kind(crate::npc::tests::kind("civ_hum_male", false));
            let mut walkers: Vec<_> = (0..people)
                .map(|i| {
                    let rig = &game.scene.people.kinds[0].rig;
                    let at = STREET + Vec3::X * (3.0 + i as f32);
                    let id = Some(m2_engine::world::WALKER_BASE + i);
                    let brain = crate::npc::Brain::Post { facing: 0.0 };
                    crate::npc::Npc::new(0, rig, at, 0.0, brain, id)
                })
                .collect();
            let mut undrawn = 0;
            let ok = run(
                &mut game,
                1.0,
                &mut clock(Duration::from_millis(50)),
                |game, intent, draw| {
                    if !game.scene.player.as_ref().unwrap().landed {
                        undrawn += u32::from(!draw);
                        game.step(intent, TICK);
                    } else if !walkers.is_empty() {
                        game.scene.people.npcs = std::mem::take(&mut walkers);
                    }
                    Ok(())
                },
            );
            assert_eq!((ok.unwrap(), undrawn), (people > 0, 0));
        }
    }
}
