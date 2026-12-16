//! `--jump-check`: she jumps standing and on the run, and where her
//! lowest bone is over the road is read for the steps after each launch.
//! The rise's clip starts a 360 step after the launch
//! ([`crate::player::Player`]); played on the launch it put a foot 0.11 m
//! into the road. Prints a line a jump and `jump-check: PASS` or `FAIL`.
//! Its numbers measure; nothing in play uses them.

use m2_math::glam::{Vec2, Vec3};

use crate::game::Game;
use crate::player::Intent;

/// Jumps each way.
const JUMPS: u32 = 3;
/// How long each jump is given, its run up and landing with it, seconds.
const SECONDS: f32 = 3.0;
/// When in that she presses jump, seconds.
const PRESS: f32 = 1.0;
/// Steps read after a launch.
const READ: usize = 4;
/// How deep a foot may be, metres: between the running take-off's own toes
/// (0.04 m in) and the rise played too soon (0.08 m or more).
const DEEP: f32 = -0.06;

/// Her lowest bone over the ground under her, metres.
fn lowest(game: &Game) -> Option<f32> {
    let p = game.scene.player.as_ref()?;
    let (_, rig) = p.model.as_ref()?;
    let at = p.model_matrix();
    let low = rig
        .posed()
        .0
        .iter()
        .map(|m| (at * *m).w_axis.y)
        .fold(f32::INFINITY, f32::min);
    let from = p.character.position + Vec3::Y * 0.5;
    let down = game
        .scene
        .world
        .as_ref()?
        .physics
        .cast_ray_footing(from, -Vec3::Y, 10.0)?;
    Some(low - (from.y - down))
}

/// Whether the steps after the launches kept her feet out of the road:
/// every jump launched, none under [`DEEP`].
fn verdict(launches: &[Vec<f32>], wanted: usize) -> bool {
    launches.len() == wanted
        && launches
            .iter()
            .all(|l| l.len() == READ && l.iter().all(|&h| h >= DEEP))
}

/// Runs the check, `step` taking each step of play.
pub fn run(
    game: &mut Game,
    tick: f32,
    mut step: impl FnMut(&mut Game, Intent) -> anyhow::Result<()>,
) -> anyhow::Result<bool> {
    let mut launches: Vec<Vec<f32>> = Vec::new();
    for running in [false, true] {
        for _ in 0..JUMPS {
            let mut read: Option<Vec<f32>> = None;
            let press = (PRESS / tick).round() as u32;
            for i in 0..(SECONDS / tick).round() as u32 {
                let intent = Intent {
                    movement: if running { Vec2::Y } else { Vec2::ZERO },
                    jump: i == press,
                    hold_jump: i == press,
                    ..Intent::default()
                };
                step(game, intent)?;
                let up = i >= press
                    && game
                        .scene
                        .player
                        .as_ref()
                        .is_some_and(|p| !p.character.grounded);
                if up && read.is_none() {
                    read = Some(Vec::new());
                }
                if let (Some(r), Some(h)) = (&mut read, lowest(game))
                    && r.len() < READ
                {
                    r.push(h);
                }
            }
            let what = if running { "running" } else { "standing" };
            match read {
                Some(r) => {
                    eprintln!("jump-check: {what}: lowest bone {r:.2?} m over the road");
                    launches.push(r);
                }
                None => eprintln!("jump-check: {what}: she never left the ground"),
            }
        }
    }
    let ok = verdict(&launches, 2 * JUMPS as usize);
    let low = launches.iter().flatten().copied().fold(0.0, f32::min);
    eprintln!(
        "jump-check: {} {} jumps, the deepest foot at take-off {low:.2} m",
        if ok { "PASS" } else { "FAIL" },
        launches.len()
    );
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_foot_in_the_road_or_a_jump_not_made_fails() {
        let good = vec![0.07, 0.16, 0.06, 0.1];
        let bad = vec![-0.11, 0.01, 0.11, 0.1];
        assert!(verdict(&[good.clone(), good.clone()], 2));
        assert!(!verdict(&[good.clone(), bad], 2));
        assert!(!verdict(&[good], 2), "one jump short");
    }
}
