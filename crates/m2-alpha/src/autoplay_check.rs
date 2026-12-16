//! `--autoplay-check <scene>`: the autoplayer's rules tried in small
//! spawned scenes, without the mission scripts: she is put where the rule
//! is about and [`Autoplay`] plays her towards a mark made up here.
//! Prints a line a run and `autoplay-check: PASS` or `FAIL`. Its numbers
//! set the scenes up; nothing in play uses them.

use m2_math::glam::{Mat4, Quat, Vec3};

use crate::autoplay::{Autoplay, Delivery, Keep};
use crate::game::Game;
use crate::mission::Mark;
use crate::player::Intent;

/// The scenes there are, and whether she is at the wheel in each (else on
/// foot).
pub const SCENES: [(&str, bool); 5] = [
    ("crossing", true),
    ("corner", true),
    ("region", false),
    ("hop", false),
    ("standing-by", false),
];

/// Whether she is at the wheel in `scene`; `None` for no such scene.
pub fn at_the_wheel(scene: &str) -> Option<bool> {
    SCENES.iter().find(|s| s.0 == scene).map(|s| s.1)
}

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
        "corner" => corner(game, tick, step)?,
        "region" => region(game, tick, step)?,
        "hop" => hop(game, tick, step)?,
        "standing-by" => standing_by(game, tick, step)?,
        _ => Err(format!("no scene {scene}")),
    };
    match ok {
        Ok(()) => eprintln!("autoplay-check: PASS {scene}"),
        Err(ref why) => eprintln!("autoplay-check: FAIL {scene}: {why}"),
    }
    Ok(ok.is_ok())
}

/// The made-up mark's target.
const TARGET: u32 = u32::MAX;

/// A place to get to, as the scripts would mark it.
fn mark(at: Vec3) -> Mark {
    Mark {
        target: TARGET,
        kind: "deliverable".into(),
        name: "autoplay-check".into(),
        at,
        alive: true,
        mission: None,
        secondary: false,
    }
}

/// Vehicle `j`'s body, place and velocity.
fn place(game: &Game, j: usize) -> Option<(m2_engine::physics::VehicleId, Mat4, Vec3)> {
    let w = game.scene.world.as_ref()?;
    let id = game.scene.vehicles.get(j)?.id?;
    Some((
        id,
        w.physics.vehicle_transform(id)?,
        w.physics.vehicle_velocity(id),
    ))
}

/// The corner OilCon005's race car ran past on the 12-15 nightly: where it
/// was as its way to the second checkpoint began (heading west, 21 m/s),
/// that checkpoint, and the corner she then stuck at.
const CORNER_FROM: Vec3 = Vec3::new(1868.9, -22.7, 415.7);
const CORNER_SPEED: f32 = 21.0;
const CORNER_TO: Vec3 = Vec3::new(1809.0, -23.0, 499.0);
/// How near the checkpoint is passed, metres, and how long she has,
/// seconds (the race gives 8, then 7 a checkpoint).
const PASSED: f32 = 10.0;
const CORNER_FOR: f32 = 20.0;

/// Racing, her car is put on the way to OilCon005's second checkpoint at
/// the speed it had there: she gets round the corner to it.
fn corner(
    game: &mut Game,
    tick: f32,
    mut step: impl FnMut(&mut Game, Intent) -> anyhow::Result<()>,
) -> anyhow::Result<Result<(), String>> {
    let Some(i) = game.scene.player.as_ref().and_then(|p| p.driving) else {
        return Ok(Err("she is not in a vehicle".into()));
    };
    let Some((id, ..)) = place(game, i) else {
        return Ok(Err("her vehicle has no body".into()));
    };
    let near = place(game, i).map_or(f32::INFINITY, |(_, m, _)| {
        m.w_axis.truncate().distance(CORNER_FROM)
    });
    if near > 200.0 {
        return Ok(Err(format!(
            "{near:.0} m from the corner: start it with --spawn {:.0},{:.0}",
            CORNER_FROM.x, CORNER_FROM.z
        )));
    }
    if let Some(w) = game.scene.world.as_mut() {
        let west = Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2);
        w.physics.place_vehicle(id, CORNER_FROM, west);
        w.physics
            .set_vehicle_velocity(id, Vec3::NEG_X * CORNER_SPEED);
    }
    let label = game.scene.vehicles[i].spec.label.clone();
    if game.scene.vehicles[i].spec.wheels.len() != 4 {
        return Ok(Err(format!("the {label} is no car: give --vehicle")));
    }
    // The vehicles parked about her at the start aren't there in the race:
    // off the road. The island's own stay.
    let others: Vec<_> = (0..game.scene.vehicles.len())
        .filter(|&j| j != i)
        .filter(|&j| {
            let v = &game.scene.vehicles[j];
            v.spot.is_none() && v.guid.is_none()
        })
        .filter_map(|j| Some((place(game, j)?.0, Vec3::new(40.0 * j as f32, 50.0, 0.0))))
        .collect();
    if let Some(w) = game.scene.world.as_mut() {
        for (id, aside) in others {
            let far = CORNER_FROM + Vec3::X * 400.0 + aside;
            w.physics.place_vehicle(id, far, Quat::IDENTITY);
        }
    }
    let marks = [mark(CORNER_TO)];
    let race = ["Race to the checkpoint (1/42)".to_owned()];
    let mut auto = Autoplay::default();
    let mut least = f32::INFINITY;
    let mut slowest = f32::INFINITY;
    for k in 0..(CORNER_FOR / tick).round() as u32 {
        let intent = auto.step(game, &marks, &race, &[], tick);
        step(game, intent)?;
        let Some((_, m, v)) = place(game, i) else {
            return Ok(Err(format!("the {label} lost its body")));
        };
        let off = (m.w_axis.truncate() - CORNER_TO).with_y(0.0).length();
        least = least.min(off);
        slowest = slowest.min(v.with_y(0.0).length());
        if off < PASSED {
            eprintln!(
                "autoplay-check: the {label} is round the corner and at the checkpoint after {:.1} s, {slowest:.1} m/s at its slowest",
                k as f32 * tick
            );
            return Ok(Ok(()));
        }
    }
    Ok(Err(format!(
        "the {label} got no nearer than {least:.0} m to the checkpoint in {CORNER_FOR} s"
    )))
}

/// Half the side of the region she stands in, metres; how far off the mark
/// outside it is; and how long she has to leave it, seconds.
const REGION_HALF: f32 = 8.0;
const REGION_MARK: f32 = 30.0;
const REGION_FOR: f32 = 15.0;

/// A mark outside the region she stands in: she leaves a region the
/// scripts first waited for her to come into (AllCon002's airstrikes), and
/// keeps in one they watched her leave from the first.
fn region(
    game: &mut Game,
    tick: f32,
    mut step: impl FnMut(&mut Game, Intent) -> anyhow::Result<()>,
) -> anyhow::Result<Result<(), String>> {
    let mut why = Vec::new();
    for (what, entered, leaves) in [
        ("one she is kept in", false, false),
        ("one she came into", true, true),
    ] {
        let here = game.focus();
        let h = REGION_HALF;
        let about = || Keep {
            guid: 0x7eee_0001,
            region: m2_assets::region::Region {
                flags: 0,
                unk_0x04: 0,
                corners: vec![[-h, -h], [h, -h], [h, h], [-h, h]],
            },
            centre: [here.x, here.z],
            yaw: 0.0,
        };
        let to = clear_way(game, here, REGION_MARK);
        let marks = [mark(to)];
        let mut auto = Autoplay::default();
        if entered {
            auto.keep = auto.sort_regions(Vec::new(), vec![about()]);
        }
        let mut left = None;
        for k in 0..(REGION_FOR / tick).round() as u32 {
            auto.keep = auto.sort_regions(vec![about()], Vec::new());
            let intent = auto.step(game, &marks, &[], &[], tick);
            step(game, intent)?;
            if !about().holds(game.focus()) {
                left = Some(k as f32 * tick);
                break;
            }
        }
        let went = (game.focus() - here).with_y(0.0).length();
        eprintln!(
            "autoplay-check: in {what}, the mark {REGION_MARK} m off: {}, {went:.1} m gone",
            left.map_or("still in it".to_owned(), |t| format!("out after {t:.1} s"))
        );
        if left.is_some() != leaves {
            why.push(format!(
                "she {} {what}",
                if leaves { "stayed in" } else { "left" }
            ));
        }
    }
    Ok(if why.is_empty() {
        Ok(())
    } else {
        Err(why.join("; "))
    })
}

/// The spot `far` metres from `from` with the most room on the way to it,
/// of eight ways round.
fn clear_way(game: &Game, from: Vec3, far: f32) -> Vec3 {
    let room = |dir: Vec3| {
        game.scene.world.as_ref().map_or(0.0, |w| {
            w.physics
                .cast_ray(from + Vec3::Y, dir, far + 2.0)
                .map_or(far + 2.0, |(t, _)| t)
        })
    };
    (0..8)
        .map(|k| {
            let a = k as f32 * std::f32::consts::FRAC_PI_4;
            Vec3::new(a.sin(), 0.0, a.cos())
        })
        .max_by(|a, b| room(*a).total_cmp(&room(*b)))
        .map_or(from, |dir| from + dir * far)
}

/// How far the hop out is, metres, and how near its start the hop back
/// must put her.
const HOP_OUT: f32 = 20.0;
const HOP_BACK: f32 = 5.0;

/// Off the road, stuck where a hop put her down (VzaCon001's rocks): the
/// next hop, back to where that one started, is made.
fn hop(
    game: &mut Game,
    tick: f32,
    mut step: impl FnMut(&mut Game, Intent) -> anyhow::Result<()>,
) -> anyhow::Result<Result<(), String>> {
    let start = game.focus();
    let mut auto = Autoplay::default();
    let to = clear_way(game, start, HOP_OUT);
    let mut settle = |game: &mut Game| -> anyhow::Result<Vec3> {
        for _ in 0..(1.0 / tick).round() as u32 {
            step(game, Intent::default())?;
        }
        Ok(game.focus())
    };
    auto.hop(game, to, 20.0);
    let there = settle(game)?;
    let out = (there - start).with_y(0.0).length();
    auto.hop(game, start, 20.0);
    let back = (settle(game)? - start).with_y(0.0).length();
    eprintln!("autoplay-check: hopped {out:.1} m out, then back to {back:.1} m from the start");
    Ok(if out < 2.0 * HOP_BACK {
        Err(format!("the hop out only took her {out:.1} m"))
    } else if back > HOP_BACK {
        Err(format!("not hopped back: {back:.1} m from the start"))
    } else {
        Ok(())
    })
}

/// How far from the vehicle the place is, metres, and how long she is
/// watched, seconds: to walk there, then well past the 8 s she waits
/// before a vehicle standing by is hers.
const STANDS_OFF: f32 = 15.0;
const STANDING_FOR: f32 = 45.0;

/// A place to deliver to with a vehicle standing by: with nothing named to
/// bring (OilCon002's listening posts) she doesn't go for it; with
/// something named she does.
fn standing_by(
    game: &mut Game,
    tick: f32,
    mut step: impl FnMut(&mut Game, Intent) -> anyhow::Result<()>,
) -> anyhow::Result<Result<(), String>> {
    let here = game.focus();
    let Some((i, at)) = (0..game.scene.vehicles.len())
        .filter(|&i| {
            let v = &game.scene.vehicles[i];
            !v.wrecked && !v.spec.is_boat() && crate::game::can_get_into(&v.spec)
        })
        .filter_map(|i| Some((i, place(game, i)?.1.w_axis.truncate())))
        .min_by(|a, b| a.1.distance(here).total_cmp(&b.1.distance(here)))
    else {
        return Ok(Err("no vehicle about".into()));
    };
    // The scripts' vehicles are those with an object.
    let guid = *game.scene.vehicles[i].guid.get_or_insert(0x7eee_0002);
    let label = game.scene.vehicles[i].spec.label.clone();
    // On her side of it, where she has the way open.
    let side = (here - at).with_y(0.0).normalize_or(Vec3::Z);
    let marks = [mark(at + side * STANDS_OFF)];
    let mut why = Vec::new();
    for (what, targets, takes) in [
        ("nothing named", Vec::new(), false),
        ("something named", vec![(guid, at, None)], true),
    ] {
        let mut auto = Autoplay::default();
        auto.deliveries = vec![Delivery {
            dest: TARGET,
            at: marks[0].at,
            radius: Some(5.0),
            xz: false,
            quota: 1,
            targets,
            of_her: false,
            enter: None,
        }];
        let mut took = None;
        for k in 0..(STANDING_FOR / tick).round() as u32 {
            let intent = auto.step(game, &marks, &[], &[], tick);
            if auto.going_for().is_some() {
                took = Some(k as f32 * tick);
                break;
            }
            step(game, intent)?;
        }
        let off = (game.focus() - marks[0].at).with_y(0.0).length();
        eprintln!(
            "autoplay-check: {what} to bring, the {label} {STANDS_OFF} m from the place, she {off:.1} m: {}",
            took.map_or("left standing".to_owned(), |t| format!(
                "she goes for it after {t:.1} s"
            ))
        );
        if took.is_some() != takes {
            why.push(format!(
                "with {what} to bring she {} the {label}",
                if takes { "never went for" } else { "went for" }
            ));
        }
    }
    Ok(if why.is_empty() {
        Ok(())
    } else {
        Err(why.join("; "))
    })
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
    let Some((_, start, _)) = place(game, i) else {
        return Ok(Err("her vehicle has no body".into()));
    };
    let from = start.w_axis.truncate();
    let other = (0..game.scene.vehicles.len())
        .filter(|&j| j != i)
        .filter(|&j| !game.scene.vehicles[j].wrecked && !game.scene.vehicles[j].spec.is_boat())
        .filter_map(|j| Some((j, place(game, j)?.1)))
        .min_by(|a, b| {
            let d = |m: &Mat4| m.w_axis.truncate().distance(from);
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
    let ahead = start
        .transform_vector3(Vec3::Z)
        .with_y(0.0)
        .normalize_or(Vec3::Z);
    let marks = [mark(from + ahead * AHEAD)];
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
