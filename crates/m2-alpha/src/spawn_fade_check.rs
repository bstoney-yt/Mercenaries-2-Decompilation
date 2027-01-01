//! `--spawn-fade-check` (with `--mission`): the vehicles road traffic and
//! the island's vehicle spawners send come up over three quarters of a
//! second, their riders with the square of the vehicle's opacity past one
//! half (docs/fidelity/road-routes.md). She is put on a street of
//! Maracaibo's centre and each such vehicle's opacity is read as it is
//! drawn. Prints a line for each and `spawn-fade-check: PASS` or `FAIL`.
//! Its numbers measure; nothing in play uses them.

use std::collections::HashMap;

use m2_math::glam::Vec3;

use crate::game::Game;
use crate::player::Intent;

/// Over the street, a little above it.
const STREET: Vec3 = Vec3::new(2544.0, -28.0, 1326.0);
/// The longest the street is waited for, and then the vehicles, seconds of
/// play.
const LOAD: f32 = 120.0;
const SECONDS: f32 = 120.0;
/// How long a vehicle takes to come up, seconds.
const FADE: f32 = 0.75;
/// How long each is watched, seconds.
const WATCHED: f32 = 1.0;
/// Vehicles seen coming up that are enough, and the fewest that pass.
const ENOUGH: usize = 8;
const LEAST: usize = 3;
/// How far a drawn opacity may be from the curve.
const OFF: f32 = 0.03;
/// Steps from one drawn picture to the next.
pub const EVERY: u32 = 4;

/// The opacity each vehicle was last drawn with, by its slot, and one of
/// its riders'.
pub type Drawn = HashMap<usize, (f32, Option<f32>)>;

/// One vehicle coming up: its entity, and for each picture since it was
/// first drawn the seconds since then, its opacity and its rider's.
struct Coming {
    entity: u32,
    seen: Vec<(f32, f32, Option<f32>)>,
}

/// What is wrong with how a vehicle came up, if anything.
fn fault(seen: &[(f32, f32, Option<f32>)]) -> Option<String> {
    let &(_, first, _) = seen.first()?;
    if first > 0.2 {
        return Some(format!("first drawn at opacity {first:.2}"));
    }
    for &(t, vehicle, rider) in seen {
        let want = (first + t / FADE).min(1.0);
        if (vehicle - want).abs() > OFF {
            return Some(format!("{vehicle:.2} after {t:.2} s, not {want:.2}"));
        }
        let want = if vehicle > 0.5 {
            vehicle * vehicle
        } else {
            0.0
        };
        if let Some(rider) = rider.filter(|r| (r - want).abs() > OFF) {
            return Some(format!(
                "a rider at {rider:.2} in a vehicle at {vehicle:.2}, not {want:.2}"
            ));
        }
    }
    None
}

/// Runs the check, `step` taking each step of play and drawing every
/// [`EVERY`]th.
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
        eprintln!("spawn-fade-check: FAIL no street under her after {LOAD:.0} s");
        return Ok(false);
    }
    game.scene.drawn_opacity = Some(Drawn::new());
    let mut before: Option<HashMap<usize, u32>> = None;
    let mut coming: HashMap<usize, Coming> = HashMap::new();
    let (mut good, mut bad, mut ridden) = (0, 0, 0);
    let mut others = 0;
    for i in 1..=steps(SECONDS) {
        step(game, Intent::default())?;
        if !i.is_multiple_of(EVERY) {
            continue;
        }
        let drawn = game.scene.drawn_opacity.replace(Drawn::new());
        let drawn = drawn.unwrap_or_default();
        let now = i as f32 * tick;
        let mut up = HashMap::new();
        for (&slot, &(vehicle, rider)) in &drawn {
            let v = &game.scene.vehicles[slot];
            let entity = v.spot.map_or(0, |(e, _, _)| e);
            let sent = game.roads.owns(v) || game.traffic.sends(entity);
            up.insert(slot, entity);
            if !sent {
                others += usize::from(vehicle < 1.0);
                continue;
            }
            let was = before
                .as_ref()
                .is_none_or(|b| b.get(&slot) == Some(&entity));
            if !was {
                coming.insert(
                    slot,
                    Coming {
                        entity,
                        seen: vec![(now, vehicle, rider)],
                    },
                );
            } else if let Some(c) = coming.get_mut(&slot) {
                c.seen.push((now, vehicle, rider));
            }
        }
        // One gone again before it was whole says nothing.
        coming.retain(|slot, c| up.get(slot) == Some(&c.entity));
        before = Some(up);
        let done: Vec<usize> = (coming.iter())
            .filter(|(_, c)| now - c.seen[0].0 >= WATCHED)
            .map(|(&s, _)| s)
            .collect();
        for slot in done {
            let Some(mut c) = coming.remove(&slot) else {
                continue;
            };
            let from = c.seen[0].0;
            c.seen.iter_mut().for_each(|s| s.0 -= from);
            let wrong = fault(&c.seen);
            let rider = c.seen.iter().any(|s| s.2.is_some());
            eprintln!(
                "spawn-fade-check: {:#x} {} at {from:.1} s: {}{}",
                c.entity,
                game.scene.vehicles[slot].spec.label,
                wrong.as_deref().unwrap_or("came up as it should"),
                if rider { ", ridden" } else { "" },
            );
            ridden += usize::from(rider);
            match wrong {
                None => good += 1,
                Some(_) => bad += 1,
            }
        }
        if good + bad >= ENOUGH {
            break;
        }
    }
    game.scene.drawn_opacity = None;
    let ok = bad == 0 && good >= LEAST && ridden > 0 && others == 0;
    eprintln!(
        "spawn-fade-check: {} {good} of {} came up over {FADE} s, {LEAST} needed; {ridden} ridden; {others} others drawn part faded",
        if ok { "PASS" } else { "FAIL" },
        good + bad,
    );
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A vehicle's pictures every 15th of a second, its opacity and its
    /// rider's by the time since it came up.
    fn seen(f: impl Fn(f32) -> (f32, f32)) -> Vec<(f32, f32, Option<f32>)> {
        (0..16)
            .map(|i| i as f32 / 15.0)
            .map(|t| (t, f(t).0, Some(f(t).1)))
            .collect()
    }

    #[test]
    fn only_a_vehicle_that_comes_up_over_its_time_passes() {
        let p = |t: f32| (t / FADE).min(1.0);
        let square = |p: f32| if p > 0.5 { p * p } else { 0.0 };
        assert_eq!(fault(&seen(|t| (p(t), square(p(t))))), None);
        assert!(fault(&seen(|_| (1.0, 1.0))).is_some(), "whole at once");
        assert!(fault(&seen(|t| (p(t), p(t)))).is_some(), "riders with it");
        let slow = |t: f32| p(t * 0.5);
        assert!(fault(&seen(|t| (slow(t), square(slow(t))))).is_some());
    }
}
