//! `--walk-over-check` (it turns on `--drive` for its loading): the
//! pickups laid down one at a time 3 m from her, for her to walk over
//! with no key pressed. Health, cash, fuel and every kind of ammunition
//! must be gone, those of ammunition also with her full; a gun must stay
//! with a prompt up, and be taken with the use key; a supply lying under
//! a gun must be gone with the gun still there. A line each, then
//! `walk-over-check: PASS` or `FAIL`. Its distances and times measure;
//! nothing in play uses them.

use m2_math::glam::{Vec2, Vec3};

use crate::flights::Pickup;
use crate::game::Game;
use crate::player::Intent;

/// How far off each is laid, metres.
const OFF: f32 = 3.0;
/// The longest she has to get to one, and then stands there, seconds.
const WALK: f32 = 4.0;
const STAND: f32 = 0.5;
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

fn ground(game: &Game, at: Vec3) -> Option<Vec3> {
    let physics = &game.scene.world.as_ref()?.physics;
    let top = at + Vec3::Y * 1.5;
    let (d, _) = physics.cast_ray(top, Vec3::NEG_Y, 4.0)?;
    Some(top - Vec3::Y * d)
}

/// A place [`OFF`] from `here` about as high, with nothing between.
fn beside(game: &Game, here: Vec3) -> Option<Vec3> {
    let physics = &game.scene.world.as_ref()?.physics;
    (0..16).find_map(|k| {
        let (x, z) = (k as f32 * std::f32::consts::FRAC_PI_8).sin_cos();
        let way = Vec3::new(x, 0.0, z);
        let clear = [0.4, 1.0, 1.6]
            .iter()
            .all(|&h| (physics.cast_ray(here + Vec3::Y * h, way, OFF + 1.0)).is_none());
        let at = ground(game, here + way * OFF).filter(|_| clear)?;
        ((at.y - here.y).abs() < 0.4).then_some(at)
    })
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
    let here = game.focus();
    let Some(there) = beside(game, here) else {
        eprintln!("walk-over-check: FAIL no clear place by her at {here:.1}");
        return;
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
            "walk-over-check: FAIL {} of {} laps",
            fails.len(),
            LAPS.len()
        );
    }
}
