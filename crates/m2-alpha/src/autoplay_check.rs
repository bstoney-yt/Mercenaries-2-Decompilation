//! `--autoplay-check <scene>`: the autoplayer's rules tried in small
//! spawned scenes, without the mission scripts: she is put where the rule
//! is about and [`Autoplay`] plays her towards a mark made up here.
//! Prints a line a run and `autoplay-check: PASS` or `FAIL`. Its numbers
//! set the scenes up; nothing in play uses them.

use m2_math::glam::{Quat, Vec3};

use crate::autoplay::Autoplay;
use crate::game::Game;
use crate::mission::Mark;
use crate::player::Intent;

/// The scenes there are.
pub const SCENES: [&str; 1] = ["crossing"];

/// How far ahead the mark she drives to is, metres.
const AHEAD: f32 = 150.0;
/// How fast she must be going for a run to begin, m/s, and how long she
/// has to get there, seconds.
const UNDER_WAY: f32 = 3.0;
const PULL_AWAY: f32 = 15.0;
/// The other vehicle's speed across her way, m/s, how long before it
/// would meet her it is kept, and for how long, seconds.
const ACROSS: f32 = 10.0;
const MEETS_IN: f32 = 1.5;
const HELD: f32 = 1.0;
/// The health that makes her vehicle one she drives with care (the
/// autoplayer gives way in those, and in laden ones).
const FRAIL: f32 = 50.0;

/// Where a vehicle `MEETS_IN` seconds short of meeting hers is, from hers
/// at `here` going `v`, and how fast it goes: in from her right, across
/// `ahead`.
fn on_course(here: Vec3, v: Vec3, ahead: Vec3) -> (Vec3, Vec3) {
    let across = Vec3::Y.cross(ahead) * ACROSS;
    (here + (v - across) * MEETS_IN, across)
}

/// Runs `scene`, `step` taking each step of play.
pub fn run(
    game: &mut Game,
    scene: &str,
    tick: f32,
    step: impl FnMut(&mut Game, Intent) -> anyhow::Result<()>,
) -> anyhow::Result<bool> {
    let ok = match scene {
        "crossing" => crossing(game, tick, step)?,
        _ => Err(format!("no scene {scene}")),
    };
    match ok {
        Ok(()) => eprintln!("autoplay-check: PASS {scene}"),
        Err(ref why) => eprintln!("autoplay-check: FAIL {scene}: {why}"),
    }
    Ok(ok.is_ok())
}

/// She drives a frail vehicle to a mark ahead, and another is kept on
/// course to cross just ahead of her: with a civilian at its wheel she
/// brakes for it, with a Venezuelan soldier, who fights her, she doesn't.
fn crossing(
    game: &mut Game,
    tick: f32,
    mut step: impl FnMut(&mut Game, Intent) -> anyhow::Result<()>,
) -> anyhow::Result<Result<(), String>> {
    let Some(i) = game.scene.player.as_ref().and_then(|p| p.driving) else {
        return Ok(Err("she is not in a vehicle".into()));
    };
    let place = |game: &Game, j: usize| {
        let w = game.scene.world.as_ref()?;
        let id = game.scene.vehicles.get(j)?.id?;
        Some((
            id,
            w.physics.vehicle_transform(id)?,
            w.physics.vehicle_velocity(id),
        ))
    };
    let Some((_, start, _)) = place(game, i) else {
        return Ok(Err("her vehicle has no body".into()));
    };
    let from = start.w_axis.truncate();
    let other = (0..game.scene.vehicles.len())
        .filter(|&j| j != i)
        .filter(|&j| !game.scene.vehicles[j].wrecked && !game.scene.vehicles[j].spec.is_boat())
        .filter_map(|j| Some((j, place(game, j)?.1)))
        .min_by(|a, b| {
            let d = |m: &m2_math::glam::Mat4| m.w_axis.truncate().distance(from);
            d(&a.1).total_cmp(&d(&b.1))
        });
    let Some((j, home)) = other else {
        return Ok(Err("no other vehicle about".into()));
    };
    game.scene.vehicles[i].spec.tuning.health = Some(FRAIL);
    eprintln!(
        "autoplay-check: she drives the {}, the {} crosses",
        game.scene.vehicles[i].spec.label, game.scene.vehicles[j].spec.label
    );
    let mark = Mark {
        target: u32::MAX,
        kind: "deliverable".into(),
        name: "autoplay-check".into(),
        at: from
            + start
                .transform_vector3(Vec3::Z)
                .with_y(0.0)
                .normalize_or(Vec3::Z)
                * AHEAD,
        alive: true,
        mission: None,
        secondary: false,
    };
    let marks = [mark];
    let mut auto = Autoplay::default();
    let mut why = Vec::new();
    for (who, gives_way) in [("Civilian", true), ("VZ Soldier", false)] {
        let mut speed = 0.0;
        for _ in 0..(PULL_AWAY / tick).round() as u32 {
            let intent = auto.step(game, &marks, &[], &[], tick);
            step(game, intent)?;
            speed = place(game, i).map_or(0.0, |(_, _, v)| v.with_y(0.0).length());
            if speed >= UNDER_WAY {
                break;
            }
        }
        if speed < UNDER_WAY {
            return Ok(Err(format!(
                "she only got to {speed:.1} m/s in {PULL_AWAY} s"
            )));
        }
        game.scene.vehicles[j].crew = vec![("seat_driver".into(), who.into())];
        let (mut braked, mut steps) = (0, 0);
        for _ in 0..(HELD / tick).round() as u32 {
            let (Some((_, m, v)), Some((id, _, _))) = (place(game, i), place(game, j)) else {
                return Ok(Err("a vehicle lost its body".into()));
            };
            let ahead = m
                .transform_vector3(Vec3::Z)
                .with_y(0.0)
                .normalize_or(Vec3::Z);
            let (at, across) = on_course(m.w_axis.truncate(), v.with_y(0.0), ahead);
            if let Some(w) = game.scene.world.as_mut() {
                let facing = Quat::from_rotation_y(across.x.atan2(across.z));
                w.physics.place_vehicle(id, at + Vec3::Y * 0.3, facing);
                w.physics.set_vehicle_velocity(id, across);
            }
            let intent = auto.step(game, &marks, &[], &[], tick);
            steps += 1;
            braked += u32::from(intent.movement.y < -0.5);
            step(game, intent)?;
        }
        eprintln!(
            "autoplay-check: {who} crossing ahead of her at {speed:.1} m/s: she braked {braked} of {steps} steps"
        );
        if (braked > 0) != gives_way {
            why.push(format!(
                "she {} for a {who}",
                if gives_way { "didn't brake" } else { "braked" }
            ));
        }
        if let (Some((id, _, _)), Some(w)) = (place(game, j), game.scene.world.as_mut()) {
            let (_, facing, at) = home.to_scale_rotation_translation();
            w.physics.place_vehicle(id, at, facing);
            w.physics.set_vehicle_velocity(id, Vec3::ZERO);
        }
    }
    Ok(if why.is_empty() {
        Ok(())
    } else {
        Err(why.join("; "))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_other_vehicle_is_on_course_to_meet_hers() {
        let (here, v) = (Vec3::new(5.0, 1.0, -3.0), Vec3::Z * 4.0);
        let (at, across) = on_course(here, v, Vec3::Z);
        assert!((at + across * MEETS_IN).distance(here + v * MEETS_IN) < 1e-4);
        assert!((across.length() - ACROSS).abs() < 1e-4);
        assert!(at.distance(here) > 10.0, "not on top of her");
    }
}
