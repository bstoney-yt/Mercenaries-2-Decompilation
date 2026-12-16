//! `--walk-check`: the stick held at each pace while she turns a slow
//! circle, counting the steps lost: her speed gone for an instant with
//! nothing in her way, and back ([`Lost`]). Level ground used to lose one
//! every second or two ([`m2_engine::physics::Physics::move_character`]).
//! Prints a line a pace and `walk-check: PASS` or `FAIL`. Its numbers
//! measure; nothing in play uses them.

use m2_math::glam::Vec2;

use crate::game::Game;
use crate::player::Intent;

/// How long at each pace, seconds.
const SECONDS: f32 = 10.0;
/// How fast the circle turns, radians a second: 23 m across at 7 m/s, so
/// a yard holds it.
const TURN: f32 = 0.6;
/// The least she must cover in all for the count to mean anything, metres.
const LEAST: f32 = 80.0;
/// Steps a speed lost this way is back within; a wall keeps it longer.
const BACK: u32 = 15;

/// Counts steps lost: from one step to the next her speed falls under a
/// fifth of what it was, and is back to half of it within [`BACK`] steps.
#[derive(Default)]
pub struct Lost {
    last: f32,
    /// The speed before a drop, and the steps since.
    drop: Option<(f32, u32)>,
    pub count: u32,
    pub steps: u32,
}

impl Lost {
    /// One step at `speed`, m/s.
    pub fn step(&mut self, speed: f32) {
        self.steps += 1;
        if let Some((was, since)) = &mut self.drop {
            *since += 1;
            if speed >= 0.5 * *was {
                self.count += 1;
                self.drop = None;
            } else if *since > BACK {
                self.drop = None;
            }
        } else if self.last >= 1.0 && speed < 0.2 * self.last {
            self.drop = Some((self.last, 0));
        }
        self.last = speed;
    }
}

/// Runs the check, `step` taking each step of play.
pub fn run(
    game: &mut Game,
    tick: f32,
    mut step: impl FnMut(&mut Game, Intent) -> anyhow::Result<()>,
) -> anyhow::Result<bool> {
    let (mut lost, mut went) = (0, 0.0);
    for (pace, walk, sprint) in [
        ("walking", true, false),
        ("running", false, false),
        ("sprinting", false, true),
    ] {
        let mut seen = Lost::default();
        let mut far = 0.0;
        for _ in 0..(SECONDS / tick).round() as u32 {
            let Some(p) = game.scene.player.as_mut() else {
                break;
            };
            p.yaw += TURN * tick;
            let from = p.character.position;
            let intent = Intent {
                movement: Vec2::Y,
                walk,
                sprint,
                ..Intent::default()
            };
            step(game, intent)?;
            if let Some(p) = &game.scene.player {
                let gone = (p.character.position - from).with_y(0.0).length();
                far += gone;
                seen.step(gone / tick);
            }
        }
        eprintln!(
            "walk-check: {pace}: {} steps lost of {}, {far:.0} m",
            seen.count, seen.steps
        );
        lost += seen.count;
        went += far;
    }
    let ok = lost == 0 && went >= LEAST;
    eprintln!(
        "walk-check: {} {lost} steps lost with the stick held, {went:.0} m walked",
        if ok { "PASS" } else { "FAIL" }
    );
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(speeds: &[f32]) -> u32 {
        let mut l = Lost::default();
        speeds.iter().for_each(|&s| l.step(s));
        l.count
    }

    #[test]
    fn a_speed_gone_for_a_step_is_lost_and_a_stop_is_not() {
        assert_eq!(count(&[0.0, 2.0, 5.0, 0.1, 5.0, 5.0]), 1);
        assert_eq!(count(&[5.0, 0.1, 2.0, 4.0, 5.0, 0.0, 5.0]), 2);
        assert_eq!(count(&[5.0, 4.0, 2.5, 1.0, 0.5, 0.0]), 0, "slowing");
        let mut wall = vec![5.0, 0.0];
        wall.extend([0.0; 20]);
        wall.push(5.0);
        assert_eq!(count(&wall), 0, "a wall she then leaves");
    }
}
