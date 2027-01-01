//! `--walk-over-check` (it turns on `--drive` for its loading): the
//! pickups laid down one at a time 3 m from her, for her to walk over
//! with no key pressed. Health, cash, fuel and every kind of ammunition
//! must be gone, those of ammunition also with her full; a gun must stay
//! with a prompt up, and be taken with the use key; a supply lying under
//! a gun must be gone with the gun still there. Where she starts may have
//! no room for that: then she is put at the nearest place that has, looked
//! for in rings round her. A line each, then
//! `walk-over-check: PASS` or `FAIL`. Its distances and times measure;
//! nothing in play uses them.

use m2_engine::StaticKey;
use m2_math::glam::{Vec2, Vec3};

use crate::check_wait;
use crate::flights::Pickup;
use crate::game::Game;
use crate::player::Intent;

/// How far off each is laid, metres.
const OFF: f32 = 3.0;
/// The longest she has to get to one, and then stands there, seconds.
const WALK: f32 = 4.0;
const STAND: f32 = 0.5;
/// How far apart the rings are that a place with room is looked for in,
/// metres, and how many.
const RING: f32 = 4.0;
const RINGS: u32 = 15;
/// What the check's pickups say they came from: its own, counted up.
const FROM: u32 = 0xc4ec_0100;

/// What is to become of what is laid down.
#[derive(Clone, Copy, PartialEq)]
enum Want {
    /// Gone as she walks over it.
    Walked,
    /// Still there with a prompt up, and gone once the key is pressed.
    Keyed,
    /// The first (a gun) still there with its prompt, the rest gone.
    GunStays,
}

/// The laps, in order: what lies there by template name, whether her
/// ammunition is full first, and what is to become of it.
const LAPS: [(&[&str], bool, Want); 14] = [
    (&["Health Pickup"], false, Want::Walked),
    (&["Cash (Small)"], false, Want::Walked),
    (&["Fuel Pickup (Large)"], false, Want::Walked),
    (&["Ammo Pickup (Small)"], false, Want::Walked),
    (&["Ammo Pickup (Bullet)"], false, Want::Walked),
    (&["Ammo Pickup (Bullet)"], true, Want::Walked),
    (&["Ammo Pickup (Grenades)"], false, Want::Walked),
    (&["Ammo Pickup (Grenades)"], true, Want::Walked),
    (&["Grenade (AI)"], true, Want::Walked),
    // The launcher the rockets are for, then those.
    (&["RPG"], false, Want::Keyed),
    (&["Ammo Pickup (Rocket)"], false, Want::Walked),
    (&["Ammo Pickup (Rocket)"], true, Want::Walked),
    // One she carries, with no room for its rockets.
    (&["RPG"], true, Want::Keyed),
    // As a dead soldier leaves them: his gun first.
    (&["Assault Rifle", "Health Pickup"], true, Want::GunStays),
];

fn lies(game: &Game, from: u32) -> bool {
    let mut all = game.scene.flights.pickups().iter();
    all.any(|p| p.from == from)
}

/// The ground at `at`, from 1.5 m over it to `down` under that.
fn ground(game: &Game, at: Vec3, down: f32) -> Option<Vec3> {
    let physics = &game.scene.world.as_ref()?.physics;
    let top = at + Vec3::Y * 1.5;
    let (d, _) = physics.cast_ray(top, Vec3::NEG_Y, down)?;
    Some(top - Vec3::Y * d)
}

/// One of the 16 ways looked in.
fn way(k: u32) -> Vec3 {
    let (x, z) = (k as f32 * std::f32::consts::FRAC_PI_8).sin_cos();
    Vec3::new(x, 0.0, z)
}

/// What a ray struck, for the log.
fn struck(game: &Game, key: Option<StaticKey>) -> String {
    let index = game.scene.world.as_ref().map(|w| &w.index);
    let entity = match key {
        None => return "something loose or a vehicle".to_owned(),
        Some(StaticKey::Cell(_)) => return "terrain".to_owned(),
        Some(StaticKey::Entity(e)) => Some(e),
        Some(StaticKey::Object(i) | StaticKey::Member(i, _)) => {
            index.and_then(|x| x.objects.get(i)).map(|o| o.entity)
        }
    };
    let name = entity.and_then(|e| index?.names.get(&e));
    name.map_or(format!("{key:?}"), |n| n.0.clone())
}

/// A place [`OFF`] from `here` about as high, with nothing between; or
/// what is wrong with each way.
fn beside(game: &Game, here: Vec3) -> Result<Vec3, Vec<String>> {
    let Some(world) = game.scene.world.as_ref() else {
        return Err(vec!["no world".to_owned()]);
    };
    let physics = &world.physics;
    let look = |k: u32| {
        for h in [0.4, 1.0, 1.6] {
            let from = here + Vec3::Y * h;
            if let Some((d, _, key)) = physics.cast_ray_keyed(from, way(k), OFF + 1.0) {
                let what = struck(game, key);
                return Err(format!("{what} {d:.1} m off at {h:.1} m up"));
            }
        }
        let Some(at) = ground(game, here + way(k) * OFF, 4.0) else {
            return Err("no ground".to_owned());
        };
        let up = at.y - here.y;
        if up.abs() < 0.4 {
            Ok(at)
        } else {
            Err(format!("ground {up:+.1} m"))
        }
    };
    let mut wrong = Vec::new();
    for k in 0..16 {
        match look(k) {
            Ok(at) => return Ok(at),
            Err(why) => wrong.push(why),
        }
    }
    Err(wrong)
}

/// Whether she could stand at `at`: out of the water, with room over her.
fn stands(game: &Game, at: Vec3) -> bool {
    game.scene.world.as_ref().is_some_and(|w| {
        let dry = (w.physics.water_at(at.x, at.z)).is_none_or(|level| level < at.y);
        dry && (w.physics.cast_ray(at + Vec3::Y * 0.4, Vec3::Y, 2.0)).is_none()
    })
}

/// Where the laps are walked: from her own place, or from the nearest one
/// in rings round it with room, where she is then put; and the place
/// [`OFF`] from it. Else why there is none.
fn room(game: &mut Game, tick: f32) -> Result<(Vec3, Vec3), String> {
    let here = game.focus();
    let wrong = match beside(game, here) {
        Ok(there) => return Ok((here, there)),
        Err(wrong) => wrong,
    };
    let under = ground(game, here, 50.0).map(|at| here.y - at.y);
    let wrong = format!(
        "{} (her feet over the ground: {under:.1?} m; each way from +z by +x: {})",
        check_wait::state(game),
        wrong.join(", ")
    );
    eprintln!("walk-over-check: no clear place by her at {here:.1}: {wrong}");
    let (mut looked, mut left) = (0, 0);
    for ring in 1..=RINGS {
        for k in 0..16 {
            let to = here + way(k) * (ring as f32 * RING);
            let Some(at) = ground(game, to, 10.0) else {
                continue;
            };
            looked += 1;
            if !stands(game, at) || beside(game, at).is_err() {
                continue;
            }
            if let Some(world) = game.scene.world.as_ref()
                && let Some(p) = game.scene.player.as_mut()
            {
                p.step_out_at(&world.physics, at);
            }
            for _ in 0..(STAND / tick) as u32 {
                game.step(Intent::default(), tick);
            }
            // As she stands there, not as it was thought.
            let now = game.focus();
            let landed = (game.scene.player.as_ref()).is_some_and(|p| p.landed);
            if landed
                && now.distance(at) < 0.5
                && let Ok(there) = beside(game, now)
            {
                eprintln!("walk-over-check: she is put at {now:.1}, {there:.1} beside it");
                return Ok((now, there));
            }
            left += 1;
        }
    }
    Err(format!(
        "no clear place within {:.0} m of her at {here:.1}: {looked} places with ground looked at, \
         {left} she did not stay at; by her: {wrong}",
        RINGS as f32 * RING
    ))
}

/// Walks her to `at`, then stands there.
fn walk_to(game: &mut Game, at: Vec3, tick: f32) {
    for _ in 0..(WALK / tick) as u32 {
        let Some(p) = game.scene.player.as_mut() else {
            return;
        };
        let to = (at - p.character.position).with_y(0.0);
        if to.length() < 0.3 {
            break;
        }
        p.yaw = to.x.atan2(to.z);
        let forward = Intent {
            movement: Vec2::Y,
            walk: true,
            ..Intent::default()
        };
        game.step(forward, tick);
    }
    for _ in 0..(STAND / tick) as u32 {
        game.step(Intent::default(), tick);
    }
}

fn fill(game: &mut Game, full: bool) {
    let c = &mut game.combat;
    c.hp = if full { c.max_hp } else { c.max_hp * 0.5 };
    c.rifle_rounds.stored = if full { c.rifle.spare } else { 0 };
    if let Some(r) = &mut c.launcher_rounds {
        r.stored = if full { c.launcher.spare } else { 0 };
    }
    c.grenades = if full { crate::combat::MAX_GRENADES } else { 0 };
}

/// One lap, `from` the first pickup's own number: what went wrong.
fn lap(
    game: &mut Game,
    (names, full, want): (&[&str], bool, Want),
    (at, from): (Vec3, u32),
    tick: f32,
) -> Result<(), String> {
    for (name, from) in names.iter().zip(from..) {
        let world = game.scene.world.as_ref().ok_or("no world")?;
        let db = &world.index.template_db;
        let what = db
            .id(name)
            .and_then(|id| crate::mission::pickup(db, id))
            .ok_or_else(|| format!("no pickup template {name}"))?;
        game.scene.flights.leave(Pickup {
            from,
            what,
            at: at + Vec3::Y * 0.1,
            yaw: 0.0,
        });
    }
    fill(game, full);
    walk_to(game, at, tick);
    let off =
        (game.scene.player.as_ref()).map_or(f32::INFINITY, |p| p.character.position.distance(at));
    let stay =
        |game: &Game| -> Vec<bool> { (from..).take(names.len()).map(|f| lies(game, f)).collect() };
    let left = stay(game);
    let prompt = game.hud_info(None).prompt.unwrap_or_default();
    let tell = format!("she stands {off:.1} m off it, prompt {prompt:?}, lying {left:?}");
    let wanted = match want {
        Want::Walked => left.iter().all(|l| !l),
        Want::Keyed => left[0] && !prompt.is_empty(),
        Want::GunStays => left[0] && !prompt.is_empty() && left[1..].iter().all(|l| !l),
    };
    if !wanted {
        return Err(tell);
    }
    if want == Want::Keyed {
        let press = Intent {
            use_pressed: true,
            ..Intent::default()
        };
        game.step(press, tick);
        // Her picking it up, played out before she walks on.
        for _ in 0..(3.0 / tick) as u32 {
            game.step(Intent::default(), tick);
        }
        if lies(game, from) {
            return Err(format!("the key left it lying ({tell})"));
        }
    }
    eprintln!("walk-over-check: {} full {full}: {tell}", names.join(" + "));
    Ok(())
}

pub fn run(game: &mut Game, tick: f32) {
    let (here, there) = match room(game, tick) {
        Ok(places) => places,
        Err(why) => {
            eprintln!("walk-over-check: FAIL could not judge, {why}");
            return;
        }
    };
    let mut fails = Vec::new();
    for (i, &(names, full, want)) in LAPS.iter().enumerate() {
        let at = if i % 2 == 0 { there } else { here };
        let from = FROM + 4 * i as u32;
        if let Err(why) = lap(game, (names, full, want), (at, from), tick) {
            fails.push(format!("{} full {full}: {why}", names.join(" + ")));
        }
        // What is left goes, so the next lies alone.
        let left: Vec<_> = (game.scene.flights.pickups().iter())
            .filter(|p| (from..from + 4).contains(&p.from))
            .map(Pickup::key)
            .collect();
        for key in left {
            game.scene.flights.forget(key);
        }
    }
    for f in &fails {
        eprintln!("walk-over-check: not as it should be: {f}");
    }
    if fails.is_empty() {
        eprintln!("walk-over-check: PASS all {} laps", LAPS.len());
    } else {
        eprintln!(
            "walk-over-check: FAIL {} of {} laps: {}",
            fails.len(),
            LAPS.len(),
            fails.join("; ")
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check_wait::tests::{game, wall};

    const TICK: f32 = 1.0 / 60.0;

    /// Four walls round her start, `off` metres from it.
    fn walled(off: f32) -> Game {
        let mut game = game();
        for _ in 0..30 {
            game.step(Intent::default(), TICK);
        }
        assert!(beside(&game, game.focus()).is_ok());
        for (n, side) in [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z]
            .into_iter()
            .enumerate()
        {
            let along = Vec3::new(side.z.abs(), 0.0, side.x.abs());
            let half = along * off + side.abs() * 0.1 + Vec3::Y * 2.0;
            wall(&mut game, 2 + n as u32, half, side * off + Vec3::Y * 2.0);
        }
        game
    }

    /// With a wall round her start the laps are walked in the open beyond
    /// it, and with no open ground in reach it says what is in the way.
    #[test]
    fn with_no_room_by_her_the_nearest_place_with_room_is_taken() {
        let mut shut = walled(2.0);
        let start = shut.focus();
        assert!(beside(&shut, start).is_err());
        let (here, there) = room(&mut shut, TICK).unwrap();
        assert!(here.distance(start) > 2.0 && shut.focus().distance(here) < 0.1);
        assert!((there.distance(here) - OFF).abs() < 0.5);
        // And she can walk from the one to the other.
        walk_to(&mut shut, there, TICK);
        assert!(shut.focus().distance(there) < 0.5, "{}", shut.focus());

        // The ground ends just outside the walls.
        let mut none = walled(2.0);
        let physics = &mut none.scene.world.as_mut().unwrap().physics;
        physics.remove_static(StaticKey::Cell(1));
        let pad = Vec3::new(2.5, 0.5, 2.5);
        wall(&mut none, 9, pad, Vec3::NEG_Y * 0.5);
        let why = room(&mut none, TICK).unwrap_err();
        assert!(why.contains("terrain 1.9 m off"), "{why}");
        assert!(why.contains("no clear place within"), "{why}");
    }
}
