//! `--air-swim-check` (it turns on `--drive` for its loading; give it
//! `--spawn -671,153`): deep water must take her out of the air, as on the
//! 360 (0x82171270). First she is put out of a vehicle in mid water
//! ([`crate::player::Player::launch`]) going down at 20 m/s, then she runs
//! towards (-665, 128) from (-671, 153) and jumps where the ground ends.
//! Each time the swim must begin while she is in the air
//! ([`crate::player::Player::airborne`]; off an edge without a jump she
//! swam before too), she must go no more than [`SINKS`] under, lose no
//! health and come up. A line each, then `air-swim-check: PASS` or `FAIL`. Its numbers
//! measure; nothing in play uses them.

use m2_math::glam::{Vec2, Vec3};

use crate::game::Game;
use crate::player::Intent;

/// How deep the water must be for the first part, and how far under its
/// surface she is put, metres.
const DEPTH: f32 = 25.0;
const UNDER: f32 = 4.0;
/// How fast she goes down as she is put out, m/s.
const DOWN: f32 = 20.0;
/// The furthest she may go down after she is put out, or under the surface
/// after her jump, metres.
const SINKS: f32 = 4.0;
/// The longest to wait for her to land, and to be in the water, seconds.
const LAND: f32 = 20.0;
const JUMP: f32 = 8.0;
/// She jumps when the ground this far ahead is this much lower, metres.
const AHEAD: f32 = 2.0;
const DROP: f32 = 3.0;
/// How long she is then watched, seconds.
const WATCH: f32 = 5.0;
/// Where she jumps from and towards (ChiCon002, 2026-12-30).
const EDGE: Vec3 = Vec3::new(-671.0, -20.6, 153.0);
const TOWARDS: Vec3 = Vec3::new(-665.0, -20.6, 128.0);

fn on_foot(game: &mut Game) {
    if let Some(p) = game.scene.player.as_mut() {
        p.driving = None;
        p.chase_target = None;
    }
    game.ride = None;
    game.on_foot = true;
    game.combat.hp = game.combat.max_hp;
}

/// Where she is, whether she swims and the water over her.
fn state(game: &Game) -> Option<(Vec3, bool, Option<f32>)> {
    let p = game.scene.player.as_ref()?;
    let at = p.character.position;
    let water = game.scene.world.as_ref()?.physics.water_at(at.x, at.z);
    Some((at, p.swimming(), water))
}

/// What one part saw: whether she was in the air as the swim began, the
/// lowest she was, the health she lost, and whether she came up.
#[derive(Clone, Copy)]
struct Seen {
    from_air: bool,
    lowest: f32,
    lost: f32,
    up: bool,
}

/// Whether the part shows deep water taking her from the air; `floor`: the
/// lowest she may be.
fn good(seen: Seen, floor: f32) -> bool {
    seen.from_air && seen.lowest >= floor && seen.lost <= 0.1 && seen.up
}

/// Whether the ground [`AHEAD`] of her, the way she looks, is more than
/// [`DROP`] lower, or there is none.
fn at_an_edge(game: &Game) -> bool {
    let (Some(p), Some(w)) = (&game.scene.player, &game.scene.world) else {
        return false;
    };
    let (x, z) = p.yaw.sin_cos();
    let from = p.character.position + Vec3::new(x, 0.0, z) * AHEAD + Vec3::Y;
    w.physics.cast_ray(from, Vec3::NEG_Y, DROP + 1.0).is_none()
}

/// Steps her, `go` from the start until she swims (at most `wait` seconds),
/// jumping at an edge if `jumps`, then [`WATCH`] more. What went wrong, or
/// how it went; `floor`: the lowest she may be.
fn watch(
    game: &mut Game,
    (go, jumps, wait): (Intent, bool, f32),
    floor: f32,
    tick: f32,
) -> Result<String, String> {
    let whole = game.combat.hp;
    let (mut lowest, mut least) = (f32::INFINITY, whole);
    let (mut swam, mut from_air, mut t) = (None, false, 0.0);
    while t < swam.unwrap_or(wait) + WATCH {
        let airborne = game.scene.player.as_ref().is_some_and(|p| p.airborne());
        let mut intent = Intent::default();
        if swam.is_none() {
            intent = go;
            intent.jump = jumps && at_an_edge(game);
        }
        game.step(intent, tick);
        t += tick;
        let (at, swims, _) = state(game).ok_or("no player or island")?;
        lowest = lowest.min(at.y);
        least = least.min(game.combat.hp);
        if swims && swam.is_none() {
            swam = Some(t);
            from_air = airborne;
        }
    }
    let Some(s) = swam else {
        return Err(format!("she never swam; lowest {lowest:.1}"));
    };
    let (at, swims, water) = state(game).ok_or("no player or island")?;
    let told = format!(
        "swims after {s:.2} s ({}), lowest {lowest:.1} (allowed {floor:.1}), health {whole:.0} -> {least:.1}, at {at:.1} at the end",
        if from_air {
            "out of the air"
        } else {
            "not out of the air"
        }
    );
    let up = swims && water.is_some_and(|w| (w - at.y).abs() < 1.0);
    let seen = Seen {
        from_air,
        lowest,
        lost: whole - least,
        up,
    };
    if good(seen, floor) {
        Ok(told)
    } else {
        Err(told)
    }
}

fn put_out(game: &mut Game, tick: f32) -> Result<String, String> {
    let here = game.focus();
    let physics = &game.scene.world.as_ref().ok_or("no island")?.physics;
    let ground = |x: f32, z: f32| {
        let top = 600.0;
        physics
            .cast_ray(Vec3::new(x, top, z), Vec3::NEG_Y, 1200.0)
            .map(|(d, _)| top - d)
    };
    let at = crate::game::deep_spot(here, ground, |x, z| physics.water_at(x, z), DEPTH)
        .ok_or(format!("no water {DEPTH} m deep near {here:.0}"))?
        - Vec3::Y * UNDER;
    on_foot(game);
    let p = game.scene.player.as_mut().ok_or("no player")?;
    p.landed = true;
    p.launch(at, Vec3::new(0.0, -DOWN, 0.0));
    watch(game, (Intent::default(), false, 1.0), at.y - SINKS, tick)
}

fn jump_in(game: &mut Game, tick: f32) -> Result<String, String> {
    on_foot(game);
    let p = game.scene.player.as_mut().ok_or("no player")?;
    p.drop_at(EDGE);
    let mut t = 0.0;
    while !game.scene.player.as_ref().is_some_and(|p| p.landed) {
        if t > LAND {
            return Err("she did not land at the edge".to_owned());
        }
        game.step(Intent::default(), tick);
        t += tick;
    }
    let (at, swims, _) = state(game).ok_or("no player or island")?;
    if swims {
        return Err(format!("she is in the water at {at:.1} before she jumps"));
    }
    let water = game.scene.world.as_ref().and_then(|w| w.physics.water());
    let water = water.ok_or("no sea")?;
    let way = TOWARDS - EDGE;
    if let Some(p) = game.scene.player.as_mut() {
        p.yaw = way.x.atan2(way.z);
    }
    let run = Intent {
        movement: Vec2::Y,
        sprint: true,
        ..Intent::default()
    };
    watch(game, (run, true, JUMP), water - SINKS, tick)
}

pub fn run(game: &mut Game, tick: f32) {
    let mut fails = 0;
    for (what, part) in [
        ("put out in mid water", put_out as fn(&mut Game, f32) -> _),
        ("a jump off the edge", jump_in),
    ] {
        let (verdict, told) = match part(game, tick) {
            Ok(told) => ("good", told),
            Err(told) => {
                fails += 1;
                ("bad", told)
            }
        };
        eprintln!("air-swim-check: {what}: {verdict}: {told}");
    }
    if fails == 0 {
        eprintln!("air-swim-check: PASS");
    } else {
        eprintln!("air-swim-check: FAIL {fails} of 2 parts");
    }
}

#[cfg(test)]
mod tests {
    use super::{Seen, good};

    /// Run off the edge with no jump she swims without the fix too: that
    /// must not pass, however well it goes.
    #[test]
    fn a_swim_that_does_not_begin_in_the_air_is_no_pass() {
        let well = Seen {
            from_air: true,
            lowest: -37.0,
            lost: 0.0,
            up: true,
        };
        assert!(good(well, -40.0));
        for bad in [
            Seen {
                from_air: false,
                ..well
            },
            Seen {
                lowest: -41.0,
                ..well
            },
            Seen { lost: 50.0, ..well },
            Seen { up: false, ..well },
        ] {
            assert!(!good(bad, -40.0));
        }
    }
}
