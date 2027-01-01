//! `--bullet-mark-check`: one round of her rifle at a concrete wall and
//! one at a brick wall, whichever of the two stand near her. Each round
//! that strikes the wall must leave a mark there, as the 360's do
//! (`Projectile_HitTest` 0x82296940 calls `Decal_Project` 0x821E59A8).
//! Only a new small mark where her round struck counts ([`marks_hit`]):
//! not one of somebody else's round, nor a window spawner's decal, which
//! is a large one. Prints `bullet-mark-check: PASS` or `FAIL`, and which
//! of the two walls it did not find. Its numbers measure; nothing in play
//! uses them.

use m2_assets::name_hash;
use m2_engine::decals::DecalVertex;
use m2_engine::{Physics, StaticKey};
use m2_math::glam::{Vec2, Vec3};

use crate::combat::{Trigger, Weapon};
use crate::game::Game;
use crate::player::Intent;

/// The walls shot at: the first two words are both brick.
const WALLS: [(&str, &[&str]); 2] = [
    ("concrete", &["CONCRETE"]),
    ("brick", &["BRICK", "BRICK_PLASTER"]),
];
/// The longest a wall is waited for while the island comes in, seconds of
/// play.
const LOAD: f32 = 60.0;
/// Walls are looked for from places this far apart, this many each way
/// from her, metres.
const GRID: f32 = 10.0;
const REACH: i32 = 7;
/// Ways looked from each place, and how far, metres.
const WAYS: usize = 16;
const FAR: f32 = 30.0;
/// The height over the ground looked and shot at, metres.
const CHEST: f32 = 1.4;
/// How far from the wall she is put, metres.
const STAND: f32 = 6.0;
/// How long she has to land and turn, and a round to fly, seconds.
const SETTLE: f32 = 3.0;
const FLY: f32 = 1.0;
/// Rounds tried at a wall before it is given up as not struck.
const TRIES: u32 = 5;
/// How far outside a mark's box its hit may lie, and how far from the hit
/// any of the mark, metres (a bullet's is 0.32 across).
const SLACK: f32 = 0.05;
const ABOUT: f32 = 0.5;

/// Whether the mark of `vertices` is that of a round that struck at `at`:
/// small, and about that place.
fn marks_hit(vertices: &[DecalVertex], at: Vec3) -> bool {
    let (mut lo, mut hi) = (Vec3::MAX, Vec3::MIN);
    for v in vertices {
        (lo, hi) = (lo.min(v.at), hi.max(v.at));
    }
    !vertices.is_empty()
        && vertices.iter().all(|v| v.at.distance(at) < ABOUT)
        && at.cmpge(lo - SLACK).all()
        && at.cmple(hi + SLACK).all()
}

/// A place to stand and the way to a wall of one of `words`: level, met
/// nearly square on, with nothing before it.
fn wall(physics: &Physics, here: Vec3, words: &[&str]) -> Option<(Vec3, Vec3, StaticKey)> {
    let mut places: Vec<Vec2> = (-REACH..=REACH)
        .flat_map(|i| (-REACH..=REACH).map(move |k| Vec2::new(i as f32, k as f32) * GRID))
        .collect();
    places.sort_by(|a, b| a.length_squared().total_cmp(&b.length_squared()));
    let ground = |x: f32, z: f32| {
        let top = Vec3::new(x, here.y + 6.0, z);
        let (d, _) = physics.cast_ray(top, Vec3::NEG_Y, 12.0)?;
        Some(top - Vec3::Y * d)
    };
    places.into_iter().find_map(|p| {
        let from = ground(here.x + p.x, here.z + p.y)? + Vec3::Y * CHEST;
        (0..WAYS).find_map(|w| {
            let yaw = w as f32 * std::f32::consts::TAU / WAYS as f32;
            let look = Vec3::new(yaw.sin(), 0.0, yaw.cos());
            let (d, n, key, surface) = physics.cast_ray_surface(from, look, FAR)?;
            if !words.iter().any(|w| name_hash(w) == surface) || n.y.abs() > 0.1 {
                return None;
            }
            // Square on, from where she will stand.
            let way = -n.with_y(0.0).normalize_or_zero();
            let at = from + look * d;
            let stand = ground(at.x - way.x * STAND, at.z - way.z * STAND)?;
            let chest = stand + Vec3::Y * CHEST;
            let (d, _, again, seen) = physics.cast_ray_surface(chest, way, STAND * 2.0)?;
            (again == key && seen == surface && (d - STAND).abs() < 1.0)
                .then_some((stand, way, key?))
        })
    })
}

/// One round at the wall `key` from `stand`, looking `way`: how many
/// strikes of hers the wall took, and how many of them left a mark where
/// they struck. One in a step in which something else was struck too isn't
/// counted: the step's two small marks may have gone to that.
fn shoot(
    game: &mut Game,
    tick: f32,
    (stand, way, key): (Vec3, Vec3, StaticKey),
    step: &mut impl FnMut(&mut Game, Intent) -> anyhow::Result<()>,
) -> anyhow::Result<(u32, u32)> {
    let steps = |seconds: f32| (seconds / tick).round() as u32;
    if let Some(p) = game.scene.player.as_mut() {
        p.drop_at(stand + Vec3::Y * 0.1);
    }
    let aim = |game: &mut Game| {
        if let Some(p) = game.scene.player.as_mut() {
            p.yaw = way.x.atan2(way.z);
            p.pitch = 0.0;
            // Level, however far over the camera's line the reticle is.
            p.pitch = -p.aim_forward().y.asin();
        }
        game.combat.hp = game.combat.max_hp;
        game.combat.rifle_rounds.clip = game.combat.rifle.clip;
    };
    let press = |select, fire| Intent {
        trigger: Trigger {
            select,
            fire,
            ..Trigger::default()
        },
        ..Intent::default()
    };
    for k in 0..steps(SETTLE) {
        aim(game);
        step(game, press((k == 0).then_some(Weapon::Rifle), false))?;
    }
    let (mut struck, mut marked) = (0, 0);
    for _ in 0..TRIES {
        for k in 0..steps(FLY) {
            aim(game);
            let had = game.combat.decals.small.clone();
            step(game, press(None, k == 0))?;
            if let [s] = game.combat.struck[..]
                && s.hers
                && s.key == Some(key)
            {
                struck += 1;
                let mut new = (game.combat.decals.small.iter()).filter(|d| !had.contains(d));
                marked += u32::from(new.any(|d| marks_hit(&d.vertices, s.at)));
            }
        }
        if struck > 0 {
            break;
        }
    }
    Ok((struck, marked))
}

/// Runs the check, `step` taking each step of play.
pub fn run(
    game: &mut Game,
    tick: f32,
    mut step: impl FnMut(&mut Game, Intent) -> anyhow::Result<()>,
) -> anyhow::Result<bool> {
    let here = game.focus();
    let find = |game: &Game, words: &[&str]| {
        let world = game.scene.world.as_ref()?;
        wall(&world.physics, here, words)
    };
    // Until both kinds stand, or the time is up.
    for k in 0..(LOAD / tick) as u32 {
        if k.is_multiple_of(120) && WALLS.iter().all(|(_, words)| find(game, words).is_some()) {
            break;
        }
        step(game, Intent::default())?;
    }
    let (mut marked, mut wrong) = (Vec::new(), Vec::new());
    let mut missing = String::new();
    for (name, words) in WALLS {
        let Some(found) = find(game, words) else {
            eprintln!("bullet-mark-check: no {name} wall near her");
            missing += &format!("; no {name} wall near her, NOT checked");
            continue;
        };
        let (struck, marks) = shoot(game, tick, found, &mut step)?;
        let line = format!(
            "{name} wall {:?} from {:.1}: struck {struck} times, {marks} marked there",
            found.2, found.0
        );
        eprintln!("bullet-mark-check: {line}");
        if struck > 0 && marks == struck {
            marked.push(line);
        } else {
            wrong.push(line);
        }
    }
    let ok = wrong.is_empty() && !marked.is_empty();
    if ok {
        eprintln!("bullet-mark-check: PASS {}{missing}", marked.join("; "));
    } else if wrong.is_empty() {
        eprintln!("bullet-mark-check: FAIL no wall to shoot at");
    } else {
        eprintln!("bullet-mark-check: FAIL {}{missing}", wrong.join("; "));
    }
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A square `size` across on a wall across z, its middle at `at`.
    fn square(at: Vec3, size: f32) -> Vec<DecalVertex> {
        [(-0.5, -0.5), (-0.5, 0.5), (0.5, 0.5)]
            .map(|(x, y)| DecalVertex {
                at: at + Vec3::new(x, y, -0.01 / size) * size,
                uv: [x + 0.5, y + 0.5],
            })
            .to_vec()
    }

    /// Only a small mark about the hit is the round's: not a soldier's a
    /// metre along the wall, nor one on the next wall, nor a window's.
    #[test]
    fn only_a_mark_where_the_round_struck_is_its_own() {
        let at = Vec3::new(3.0, 1.4, 6.0);
        assert!(marks_hit(&square(at, 0.32), at));
        assert!(!marks_hit(&square(at + Vec3::X, 0.32), at));
        assert!(!marks_hit(&square(at + Vec3::Z * 0.3, 0.32), at));
        assert!(!marks_hit(&square(at, 1.8), at));
        assert!(!marks_hit(&[], at));
    }
}
