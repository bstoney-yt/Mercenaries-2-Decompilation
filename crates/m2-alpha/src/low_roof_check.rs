//! `--low-roof-check`: put swimming on the ledge under the quay where
//! GurCon005's autoplay stood up and never moved again, 1.5 m under it.
//! She comes to rest there, then the stick is held each of eight ways in
//! turn from wherever she is, never put back. She must not stand where
//! she has no room to, and must get away. Prints `low-roof-check: PASS`
//! or `FAIL`. Its numbers measure; nothing in play uses them.

use m2_math::glam::{Vec2, Vec3};

use crate::game::Game;
use crate::player::Intent;

/// Where she stuck, from that run's log.
const LEDGE: Vec3 = Vec3::new(1918.5, -35.6, 1567.5);
/// The longest the quay over the ledge is waited for, seconds of play.
const LOAD: f32 = 300.0;
/// How near over the ledge the quay is, metres: lower than she stands.
const ROOF: f32 = 1.7;
/// How long she has to come to rest on the ledge, seconds.
const SETTLE: f32 = 1.0;
/// How long the stick is held each way, seconds.
const SECONDS: f32 = 4.0;
/// How far she must get from the ledge, metres.
const AWAY: f32 = 5.0;

/// The height of what is over the ledge, metres, once it is loaded.
fn roof(game: &Game) -> Option<f32> {
    let physics = &game.scene.world.as_ref()?.physics;
    physics.cast_ray(LEDGE, Vec3::Y, ROOF).map(|(d, _)| d)
}

/// Whether she stands with something in the way of her standing body.
fn cramped(game: &Game) -> bool {
    let (Some(p), Some(w)) = (&game.scene.player, &game.scene.world) else {
        return false;
    };
    !p.swimming() && !w.physics.room_to_stand(&p.character, p.character.height)
}

/// Runs the check, `step` taking each step of play.
pub fn run(
    game: &mut Game,
    tick: f32,
    mut step: impl FnMut(&mut Game, Intent) -> anyhow::Result<()>,
) -> anyhow::Result<bool> {
    let steps = |seconds: f32| (seconds / tick).round() as u32;
    let mut waited = 0;
    while roof(game).is_none() && waited < steps(LOAD) {
        step(game, Intent::default())?;
        waited += 1;
    }
    let Some(over) = roof(game) else {
        eprintln!("low-roof-check: FAIL no quay over the ledge after {LOAD:.0} s");
        return Ok(false);
    };
    eprintln!(
        "low-roof-check: the quay is {over:.2} m over the ledge, loaded after {:.0} s",
        waited as f32 * tick
    );
    if let Some(p) = game.scene.player.as_mut() {
        p.swim_at(LEDGE);
        p.yaw = 0.0;
    }
    for _ in 0..steps(SETTLE) {
        step(game, Intent::default())?;
    }
    let mut stood = cramped(game);
    let mut far = 0.0;
    'ways: for way in 0..8 {
        if let Some(p) = game.scene.player.as_mut() {
            p.yaw = way as f32 * std::f32::consts::FRAC_PI_4;
        }
        for _ in 0..steps(SECONDS) {
            let forward = Intent {
                movement: Vec2::Y,
                ..Intent::default()
            };
            step(game, forward)?;
            stood |= cramped(game);
            if let Some(p) = &game.scene.player {
                far = (p.character.position - LEDGE).with_y(0.0).length();
            }
            if far >= AWAY {
                break 'ways;
            }
        }
        if let Some(p) = &game.scene.player {
            eprintln!(
                "low-roof-check: {} degrees: {far:.1} m off, at {:.1}, {}",
                way * 45,
                p.character.position,
                if p.swimming() { "swimming" } else { "standing" }
            );
        }
    }
    let ok = !stood && far >= AWAY;
    eprintln!(
        "low-roof-check: {} {} where she has no room to, {far:.1} m from the ledge",
        if ok { "PASS" } else { "FAIL" },
        if stood { "stood" } else { "never stood" }
    );
    Ok(ok)
}
