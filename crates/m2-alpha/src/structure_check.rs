//! `--structure-check`: the island's structures round two places (a shanty
//! town, a city block) each take a small hit of every weapon class where a
//! ray from outside strikes them, and what they lose is compared with the
//! damage table's row for what they are. A wall or a tower (`Building`)
//! must lose nothing to a rifle round, a shed (`Shack`) half of an
//! explosion. Then the Allied and Chinese guard towers on the island are
//! shot with rifle rounds: the two small parts of each must break and the
//! tower lose nothing ([`shoot_towers`]). Each tower gets a line of what was
//! found, and the last line counts apart the towers found, shot at and
//! unhurt, and the small parts broken. Prints `structure-check: PASS` or
//! `FAIL`. Its numbers measure; nothing in play uses them.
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
/// The Allied and Chinese guard towers. In the 360's template data each is
/// a `Building` of 50 health with two parts, and only two, that have a row
/// of their own: `PropFragile`, 50 health, passing nothing on. The island
/// itself has no tall Allied one; those stand in state layers.
const TOWERS: [&str; 4] = [
    "_aloutpost_bld_guardtowershort",
    "_aloutpost_bld_guardtowertall",
    "_chinaoutpost_bld_guardtowershort",
    "_chinaoutpost_bld_guardtowertall",
];
/// Where some of them stand: three Allied ones, a Chinese outpost's.
const TOWER_PLACES: [Vec3; 3] = [
    Vec3::new(160.0, -33.0, -1692.0),
    Vec3::new(-1913.0, 30.0, 443.0),
    Vec3::new(-2746.0, -30.0, 2819.0),
];
/// Rifle rounds at each place struck, and the damage of each: four times
/// over what the tower or a part of it has.
const ROUNDS: (usize, f32) = (8, 25.0);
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

/// The [`TOWERS`] round `at`: object, and which.
fn towers(game: &Game, at: Vec3) -> Vec<(usize, usize)> {
    let Some(world) = game.scene.world.as_ref() else {
        return Vec::new();
    };
    let names = &world.index.template_db.names;
    let which = |t: u32| {
        let name = name_hash(names.get(&t)?);
        TOWERS.iter().position(|n| name_hash(n) == name)
    };
    let objects = world.index.objects.iter().enumerate();
    objects
        .filter(|(_, o)| o.position.with_y(0.0).distance(at.with_y(0.0)) < REACH)
        .filter_map(|(i, o)| Some((i, which(o.template)?)))
        .collect()
}

/// A place on the body of object `i` (the part passing all it takes on),
/// and its parts with a row of their own: each one's node, and a place on
/// its shape, if it has one.
#[allow(clippy::type_complexity)]
fn tower_parts(game: &Game, i: usize) -> Option<(Vec3, Vec<(u32, Option<Vec3>)>)> {
    let world = game.scene.world.as_ref()?;
    let o = world.index.objects[i];
    let at = Mat4::from_rotation_translation(o.rotation, o.position);
    let parts = world.object_model(i)?.parts.as_ref()?;
    let on = |node: u32| {
        let is = |p: &Option<usize>| p.is_some_and(|k| parts.names_up(k).first() == Some(&node));
        parts.meshes.iter().filter(|m| is(&m.0)).find_map(|m| {
            m.2.iter().find_map(|t| {
                let p = t.iter().map(|&v| m.1[v as usize]).sum::<Vec3>() / 3.0;
                is(&parts.part_at(p, |_| false)?).then(|| at.transform_point3(p))
            })
        })
    };
    let db = &world.index.template_db;
    let nodes = db.node_health.get(&o.template)?;
    let body = nodes.iter().find(|r| r.pass_through >= 1.0)?.node;
    let keys = &db.part_healths.get(&o.template)?.keys;
    Some((on(body)?, keys.iter().map(|k| (k.0, on(k.0))).collect()))
}

/// What the towers did under fire.
#[derive(Default)]
struct Towers {
    /// Placed at [`TOWER_PLACES`].
    found: usize,
    /// Of those, with their model in, so shot at.
    shot: usize,
    /// Of those, with all their health to the end, by [`TOWERS`].
    unhurt: [usize; TOWERS.len()],
    /// Small parts broken, and all there were on those shot at.
    broken: (usize, usize),
}

/// Lets the models of `near` come in, and their collision after them.
fn load(
    game: &mut Game,
    tick: f32,
    near: &[usize],
    step: &mut impl FnMut(&mut Game, Intent) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let steps = (LOAD / tick) as usize;
    for n in 0..steps {
        step(game, Intent::default())?;
        let world = game.scene.world.as_ref();
        // Some models may never come: all but a tenth will do, late.
        let missing = (near.iter())
            .filter(|&&i| world.is_none_or(|w| w.object_model(i).is_none()))
            .count();
        if missing == 0 || (n > steps / 2 && missing * 10 <= near.len()) {
            break;
        }
    }
    for _ in 0..(3.0 / tick) as usize {
        step(game, Intent::default())?;
    }
    Ok(())
}

/// Shoots the guard towers round [`TOWER_PLACES`] with rifle rounds: on
/// the tower, on each of its two small parts, and on the tower again once
/// those are down. It must keep all its health, and both must break. What
/// goes wrong is added to `wrong`, and each tower gets a line of its own.
fn shoot_towers(
    game: &mut Game,
    tick: f32,
    wrong: &mut Vec<String>,
    step: &mut impl FnMut(&mut Game, Intent) -> anyhow::Result<()>,
) -> anyhow::Result<Towers> {
    let mut told = Towers::default();
    for place in TOWER_PLACES {
        if let Some(p) = game.scene.player.as_mut() {
            p.drop_at(place);
        }
        let near = towers(game, place);
        let objects: Vec<usize> = near.iter().map(|t| t.0).collect();
        load(game, tick, &objects, step)?;
        for (i, which) in near {
            let name = TOWERS[which];
            told.found += 1;
            let world = game.scene.world.as_ref();
            if world.is_none_or(|w| w.object_model(i).is_none()) {
                eprintln!(
                    "structure-check: object {i} ({name}): its model never came in, not shot"
                );
                continue;
            }
            let Some((body, small)) = tower_parts(game, i) else {
                wrong.push(format!(
                    "object {i} ({name}): no place on its body to shoot"
                ));
                continue;
            };
            told.shot += 1;
            let health = |g: &Game| {
                let world = g.scene.world.as_ref()?;
                let d = &g.destruction;
                d.health_of(world, &g.scene.props, StaticKey::Object(i))
            };
            let shoot = |g: &mut Game, at: Vec3| {
                // With a part of it down it stands as a prop.
                let prop = g.scene.world.as_ref().is_some_and(|w| w.is_taken(i));
                let key = match prop {
                    true => StaticKey::Entity(crate::destruct::key(i)),
                    false => StaticKey::Object(i),
                };
                let (rounds, damage) = ROUNDS;
                for _ in 0..rounds {
                    let strike = Strike {
                        at,
                        damage,
                        key: Some(key),
                        round: damage,
                        kind: name_hash("Bullet"),
                        hers: true,
                        flew: None,
                    };
                    g.hit_world_with(vec![strike], Vec::new());
                }
            };
            let mut unhurt = true;
            let mut whole = |g: &Game, when: &str, wrong: &mut Vec<String>| match health(g) {
                Some((most, left)) if most > 1.0 && left == most => {}
                h => {
                    unhurt = false;
                    wrong.push(format!("object {i} ({name}) {when}: health {h:?}"));
                }
            };
            whole(game, "before a shot", wrong);
            shoot(game, body);
            whole(game, "shot", wrong);
            if small.len() != 2 {
                wrong.push(format!("{name} has {} small parts, not 2", small.len()));
            }
            told.broken.1 += small.len();
            let mut broke = 0;
            for &(node, at) in &small {
                let Some(at) = at else {
                    wrong.push(format!(
                        "object {i} ({name})'s part {node:08x} has no shape of its own"
                    ));
                    continue;
                };
                shoot(game, at);
                match game.destruction.part_health(i, node) {
                    Some(0.0) => broke += 1,
                    left => wrong.push(format!(
                        "object {i} ({name})'s part {node:08x} stands, health {left:?}"
                    )),
                }
                whole(game, "shot on a small part", wrong);
            }
            for _ in 0..(2.0 / tick) as usize {
                step(game, Intent::default())?;
            }
            shoot(game, body);
            whole(game, "shot with its small parts down", wrong);
            told.broken.0 += broke;
            told.unhurt[which] += usize::from(unhurt);
            eprintln!(
                "structure-check: object {i} ({name}): the tower {}, {broke} of its {} small \
                 parts broke",
                if unhurt {
                    "lost nothing"
                } else {
                    "did not keep its health"
                },
                small.len()
            );
        }
    }
    let [al_short, al_tall, china_short, china_tall] = told.unhurt;
    for (whose, n) in [
        ("Allied", al_short + al_tall),
        ("Chinese", china_short + china_tall),
    ] {
        if n == 0 {
            wrong.push(format!("no {whose} tower was shot and kept its health"));
        }
    }
    Ok(told)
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
        let objects: Vec<usize> = near.iter().map(|s| s.0).collect();
        load(game, tick, &objects, &mut step)?;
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
                    flew: None,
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
    let t = shoot_towers(game, tick, &mut wrong, &mut step)?;
    let told = format!(
        "guard towers {} found, {} shot at, {} unhurt, {} of {} small parts broke; {}",
        t.found,
        t.shot,
        t.unhurt.iter().sum::<usize>(),
        t.broken.0,
        t.broken.1,
        told.join(", ")
    );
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
