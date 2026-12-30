//! `--structure-check`: the island's structures round two places (a shanty
//! town, a city block) each take a small hit of every weapon class where a
//! ray from outside strikes them, and what they lose is compared with the
//! damage table's row for what they are. A wall or a tower (`Building`)
//! must lose nothing to a rifle round, a shed (`Shack`) half of an
//! explosion. Prints `structure-check: PASS` or `FAIL`. Its numbers
//! measure; nothing in play uses them.
//!
//! What each is comes from the 360's template data ([`KINDS`]: the
//! `ModifierKey` record that names no node), read apart from the game's
//! own reading of it. A hit on a part with a row of its own (a lamp) is
//! left out, as the whole's row isn't the one that counts there.

use m2_assets::name_hash;
use m2_engine::physics::StaticKey;
use m2_math::glam::{Mat4, Vec3};

use crate::combat::Strike;
use crate::game::Game;
use crate::player::Intent;

/// Templates by their name's hash, and the row for their whole.
const KINDS: [(&str, &[u32]); 4] = [
    (
        "Building",
        &[
            0xa7e0_fbd6,
            0xb1f2_54b5,
            0x09e3_d4b3,
            0x0394_938a,
            0x5803_92d0,
            0xb1ed_d787,
            0x59f6_ca03,
            0xd65f_4757,
            0xd663_c485,
            0x22f4_bcbc,
            0x7041_16cc,
            0x812c_3535,
            0x4205_aec5,
            0x5729_b480,
            0xa246_9366,
            0xf922_64c1,
        ],
    ),
    (
        "Shack",
        &[
            0xd5a6_5d02,
            0x2f9e_9beb,
            0x4d9c_8c8e,
            0x57ad_e56d,
            0x2dab_64b8,
            0xafa3_e299,
        ],
    ),
    ("Fence", &[0x1592_f8f8, 0xdc8e_2081, 0x7e7f_8603]),
    ("PropFragile", &[0xa4cf_9c81, 0x3156_9aa2, 0x666f_0591]),
];
/// Those a pass must have hit.
const NEEDED: [&str; 3] = ["Building", "Shack", "Fence"];
/// The damage keys of the weapon classes, a vehicle's last.
const WEAPONS: [&str; 9] = [
    "Bullet",
    "BulletLarge",
    "Explosion",
    "ExplosionLarge",
    "Rocket",
    "RocketLarge",
    "Airstrike",
    "BunkerBuster",
    "Car",
];
/// Where: a shanty town, a city block.
const PLACES: [Vec3; 2] = [
    Vec3::new(-959.0, -15.0, -62.0),
    Vec3::new(456.0, -31.0, -1986.0),
];
/// How far round each, metres.
const REACH: f32 = 120.0;
/// The longest each place's models are waited for, seconds of play.
const LOAD: f32 = 60.0;
/// Each hit's damage: all of them together break nothing.
const HIT: f32 = 0.5;

/// The structures of [`KINDS`] round `at`: object, row.
fn structures(game: &Game, at: Vec3) -> Vec<(usize, &'static str)> {
    let Some(world) = game.scene.world.as_ref() else {
        return Vec::new();
    };
    let names = &world.index.template_db.names;
    let kind = |t: u32| {
        let name = name_hash(names.get(&t)?);
        KINDS.iter().find(|k| k.1.contains(&name)).map(|k| k.0)
    };
    let objects = world.index.objects.iter().enumerate();
    objects
        .filter(|(_, o)| o.position.with_y(0.0).distance(at.with_y(0.0)) < REACH)
        .filter_map(|(i, o)| Some((i, kind(o.template)?)))
        .collect()
}

/// Where a ray from outside strikes object `i` on a part with no row of
/// its own, and whether the part struck passes all it takes on.
fn place_to_hit(game: &Game, i: usize) -> Option<(Vec3, bool)> {
    let world = game.scene.world.as_ref()?;
    let o = world.index.objects[i];
    let db = &world.index.template_db;
    let model = world.object_model(i)?;
    let at = Mat4::from_rotation_translation(o.rotation, o.position);
    let (lo, hi) = model.bounds;
    let far = (hi - lo).length();
    let keys = db.part_healths.get(&o.template);
    let ways = [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z, Vec3::NEG_Y];
    [0.5, 0.3, 0.7, 0.15, 0.85].iter().find_map(|&up| {
        let aim = at.transform_point3(((lo + hi) * 0.5).with_y(lo.y + (hi.y - lo.y) * up));
        ways.iter().find_map(|&way| {
            let from = aim - way * far;
            let (d, _, key) = world.physics.cast_ray_keyed(from, way, far * 2.0)?;
            if world.as_object(key?) != StaticKey::Object(i) {
                return None;
            }
            let hit = from + way * d;
            let Some(parts) = &model.parts else {
                return Some((hit, true));
            };
            let part = parts.part_at(at.inverse().transform_point3(hit), |_| false)?;
            let names = part.map_or(Vec::new(), |k| parts.names_up(k));
            if keys.is_some_and(|p| p.keys.iter().any(|k| names.contains(&k.0))) {
                return None;
            }
            let node = names.first().copied().or_else(|| parts.node_name(0));
            let passes = db.node_health.get(&o.template).is_none_or(|n| {
                n.iter()
                    .any(|r| Some(r.node) == node && r.pass_through >= 1.0)
            });
            Some((hit, passes))
        })
    })
}

/// Runs the check, `step` taking each step of play.
pub fn run(
    game: &mut Game,
    tick: f32,
    mut step: impl FnMut(&mut Game, Intent) -> anyhow::Result<()>,
) -> anyhow::Result<bool> {
    let mut wrong = Vec::new();
    // Per kind: the structures hit, and the hits that took what the row
    // gives in full.
    let mut hit = [(0, 0); KINDS.len()];
    for place in PLACES {
        if let Some(p) = game.scene.player.as_mut() {
            p.drop_at(place);
        }
        let near = structures(game, place);
        let steps = (LOAD / tick) as usize;
        for n in 0..steps {
            step(game, Intent::default())?;
            let world = game.scene.world.as_ref();
            // Some models may never come: all but a tenth will do, late.
            let missing = (near.iter())
                .filter(|s| world.is_none_or(|w| w.object_model(s.0).is_none()))
                .count();
            if missing == 0 || (n > steps / 2 && missing * 10 <= near.len()) {
                break;
            }
        }
        // Their collision goes up after them.
        for _ in 0..(3.0 / tick) as usize {
            step(game, Intent::default())?;
        }
        let mut struck = 0;
        for &(i, kind) in &near {
            let Some((at, passes)) = place_to_hit(game, i) else {
                continue;
            };
            let key = StaticKey::Object(i);
            let health = |g: &Game| {
                let world = g.scene.world.as_ref()?;
                Some(g.destruction.health_of(world, &g.scene.props, key)?.1)
            };
            if health(game).is_none() {
                continue;
            }
            struck += 1;
            let k = KINDS.iter().position(|x| x.0 == kind).unwrap_or(0);
            hit[k].0 += 1;
            for weapon in WEAPONS {
                let db = &game
                    .scene
                    .world
                    .as_ref()
                    .expect("in play")
                    .index
                    .template_db;
                let Some(cell) =
                    (db.damage.as_ref()).and_then(|t| t.scale(name_hash(kind), name_hash(weapon)))
                else {
                    wrong.push(format!("the damage table has no {weapon} on {kind}"));
                    continue;
                };
                let before = health(game).unwrap_or(0.0);
                let strike = Strike {
                    at,
                    damage: HIT,
                    key: Some(key),
                    round: HIT,
                    kind: name_hash(weapon),
                    hers: true,
                };
                game.hit_world_with(vec![strike], Vec::new());
                let lost = before - health(game).unwrap_or(0.0);
                let full = cell * HIT;
                // A part passes on up to 255 of 250ths of what it takes.
                let took = (full - 0.001..=full * 1.02 + 0.001).contains(&lost);
                if took && cell > 0.0 {
                    hit[k].1 += 1;
                }
                if !took && (passes || lost > full * 1.02 + 0.001) {
                    wrong.push(format!(
                        "object {i} ({kind}) lost {lost:.3} to {HIT} of {weapon}, the table gives {full:.3}"
                    ));
                }
            }
        }
        eprintln!(
            "structure-check: at {place:.0} {} structures, {struck} struck",
            near.len()
        );
    }
    let told: Vec<String> = (KINDS.iter().zip(hit))
        .map(|(k, (n, full))| format!("{} {n} ({full} hits took their row's share)", k.0))
        .collect();
    let told = told.join(", ");
    for (k, (n, full)) in KINDS.iter().zip(hit) {
        if NEEDED.contains(&k.0) && (n == 0 || full == 0) {
            wrong.push(format!("no {} took a hit", k.0));
        }
    }
    if wrong.is_empty() {
        eprintln!("structure-check: PASS as the table says: {told}");
    } else {
        for w in wrong.iter().take(12) {
            eprintln!("structure-check: {w}");
        }
        eprintln!("structure-check: FAIL {} wrong: {told}", wrong.len());
    }
    Ok(wrong.is_empty())
}
