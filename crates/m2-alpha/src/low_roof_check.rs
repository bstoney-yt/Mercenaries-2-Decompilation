//! `--low-roof-check`: put swimming on the ledge under the quay where
//! GurCon005's autoplay stood up and never moved again, the stick held
//! each of eight ways in turn. Wherever the water takes her she must be
//! able to leave. Prints how far she gets each way and `low-roof-check:
//! PASS` or `FAIL`. Its numbers measure; nothing in play uses them.

use m2_math::glam::{Vec2, Vec3};

use crate::game::Game;
use crate::player::Intent;

/// Where she stuck, from that run's log.
const LEDGE: Vec3 = Vec3::new(1918.5, -35.6, 1567.5);
/// Standing still first, for the quay to load, seconds.
const WAIT: f32 = 10.0;
/// How long the stick is held each way, seconds.
const SECONDS: f32 = 5.0;
/// How far she must get from the ledge at least one way, metres.
const AWAY: f32 = 5.0;

/// Runs the check, `step` taking each step of play.
pub fn run(
    game: &mut Game,
    tick: f32,
    mut step: impl FnMut(&mut Game, Intent) -> anyhow::Result<()>,
) -> anyhow::Result<bool> {
    for _ in 0..(WAIT / tick).round() as u32 {
        step(game, Intent::default())?;
    }
    let mut best = 0.0f32;
    for way in 0..8 {
        if let Some(p) = game.scene.player.as_mut() {
            p.swim_at(LEDGE);
            p.yaw = way as f32 * std::f32::consts::FRAC_PI_4;
        }
        let forward = Intent {
            movement: Vec2::Y,
            ..Intent::default()
        };
        for _ in 0..(SECONDS / tick).round() as u32 {
            step(game, forward)?;
        }
        if let Some(p) = &game.scene.player {
            let at = p.character.position;
            let far = (at - LEDGE).with_y(0.0).length();
            eprintln!(
                "low-roof-check: {} degrees: {far:.1} m, at {at:.1}, {}",
                way * 45,
                if p.swimming() { "swimming" } else { "standing" }
            );
            best = best.max(far);
        }
    }
    let ok = best >= AWAY;
    eprintln!(
        "low-roof-check: {} {best:.1} m from the ledge at best",
        if ok { "PASS" } else { "FAIL" }
    );
    Ok(ok)
}
