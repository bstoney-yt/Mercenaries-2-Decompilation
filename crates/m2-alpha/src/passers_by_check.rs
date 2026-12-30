//! `--passers-by-check` (with `--mission`): people walk a street of
//! Maracaibo's centre away from any contract. She is put on a street the
//! new game's own layers ask 20 people for (`vz_state_mar_city_act1`),
//! where a contract's layer that is not loaded has a zone too, and turns
//! slowly on the spot. Prints a line each ten seconds and
//! `passers-by-check: PASS` or `FAIL`. Its numbers measure; nothing in
//! play uses them.

use m2_engine::world::is_walker;
use m2_math::glam::{Vec2, Vec3};

use crate::game::Game;
use crate::player::Intent;

/// Over the street, a little above it.
const STREET: Vec3 = Vec3::new(2544.0, -28.0, 1326.0);
/// The longest the street is waited for, seconds of play.
const LOAD: f32 = 120.0;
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

/// Runs the check, `step` taking each step of play.
pub fn run(
    game: &mut Game,
    tick: f32,
    mut step: impl FnMut(&mut Game, Intent) -> anyhow::Result<()>,
) -> anyhow::Result<bool> {
    let steps = |seconds: f32| (seconds / tick).round() as u32;
    if let Some(p) = game.scene.player.as_mut() {
        // As the scripts move her (the new game may start her seated).
        p.drop_at(STREET);
        p.driving = None;
        p.chase_target = None;
    }
    game.teleported();
    let landed = |game: &Game| game.scene.player.as_ref().is_some_and(|p| p.landed);
    let mut waited = 0;
    while waited == 0 || (!landed(game) && waited < steps(LOAD)) {
        step(game, Intent::default())?;
        waited += 1;
    }
    if !landed(game) {
        eprintln!("passers-by-check: FAIL no street under her after {LOAD:.0} s");
        return Ok(false);
    }
    let mut most = 0;
    for i in 1..=steps(SECONDS) {
        if let Some(p) = game.scene.player.as_mut() {
            p.yaw += TURN * tick;
        }
        step(game, Intent::default())?;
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
        "passers-by-check: {} at most {most} passers-by at once in {SECONDS:.0} s, {LEAST} needed",
        if ok { "PASS" } else { "FAIL" }
    );
    Ok(ok)
}
