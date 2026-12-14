//! Where an object's hardpoint spawners put their people, and what stands
//! under each one: the object (island or state layer) is found by entity,
//! its spawners' hardpoints are put in world space
//! ([`m2_engine::spawner_look::place`]), every collision within 40 m
//! (terrain, island and state objects, templates) is put up, and a
//! person's placing ray (from 2 m over them, 60 m down, as `m2-alpha`'s
//! spawn placing casts it) finds the floor. Each shape of the object's
//! own model is listed with its collision layer.
//!
//! ```text
//! cargo run --release -p m2-engine --example crewfloor -- <install> <entity hex>...
//! ```

use std::collections::HashMap;
use std::path::Path;

use m2_assets::{model::Model, ucfx::Ucfx};
use m2_engine::world::{WorldIndex, terrain_cell};
use m2_engine::{CollisionShape, Install, Physics, StaticKey};
use m2_math::glam::{Quat, Vec3};

const REACH: f32 = 40.0;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let root = args
        .next()
        .ok_or("usage: crewfloor <install> <entity hex>...")?;
    let wanted: Vec<u32> = args
        .filter_map(|a| u32::from_str_radix(a.trim_start_matches("0x"), 16).ok())
        .collect();
    let install = Install::find(Path::new(&root))?;
    let mut source = install.open_world()?;
    let index = WorldIndex::build(&mut source)?;
    let mut shapes: HashMap<u32, Option<CollisionShape>> = HashMap::new();
    let mut shape_of = |source: &mut m2_engine::assets::AssetSource<_>, model: u32| {
        shapes
            .entry(model)
            .or_insert_with(|| {
                let d = source.model(model).ok()?;
                let m = Model::parse(&d.base).ok()?;
                let phy2 = Ucfx::parse(&d.base)
                    .ok()
                    .and_then(|u| u.top_level(*b"PHY2").map(<[u8]>::to_vec));
                CollisionShape::for_model(&m, phy2.as_deref(), 0)
            })
            .clone()
    };
    for entity in wanted {
        let placed = index
            .objects
            .iter()
            .find(|o| o.entity == entity)
            .map(|o| (o.model, o.position, o.rotation, o.template))
            .or_else(|| {
                index
                    .state_objects
                    .get(&entity)
                    .map(|o| (o.model, o.position, o.rotation, o.template))
            });
        let Some((model, position, rotation, template)) = placed else {
            println!("{entity:08x}: not a placed object");
            continue;
        };
        let name = index
            .template_db
            .names
            .get(&template)
            .cloned()
            .unwrap_or_default();
        println!("{entity:08x} {name}: model {model:08x} at {position:.2} turn {rotation:.3}");
        let d = source.model(model)?;
        let m = Model::parse(&d.base)?;
        let hardpoints = m2_engine::model::hardpoints(&m);
        if let Some(shape) = shape_of(&mut source, model) {
            println!(
                "  shape: {} triangles, stand-in {}, leaves {}, ghost {}, box {:?}",
                shape.triangles,
                shape.stand_in,
                shape.leaves.is_some(),
                shape.ghost.is_some(),
                shape.entity_box
            );
        }
        // Its spawners: its own entity's and the extra ones it owns.
        let mine: Vec<_> = index
            .spawns
            .iter()
            .filter(|s| {
                s.entity == entity
                    || index
                        .spawner_slots
                        .get(&s.entity)
                        .is_some_and(|slot| slot.owner == entity)
            })
            .collect();
        let mut physics = Physics::new();
        for (&h, &c) in &index.cells {
            if (c - position).with_y(0.0).length() > REACH + 40.0 {
                continue;
            }
            if let Ok(mesh) = terrain_cell(&mut source, h, c)
                && let Some(col) = &mesh.collision
            {
                physics.add_static(StaticKey::Cell(h), col, mesh.origin, Quat::IDENTITY);
            }
        }
        for (i, o) in index.objects.iter().enumerate() {
            if (o.position - position).with_y(0.0).length() > REACH {
                continue;
            }
            if let Some(s) = shape_of(&mut source, o.model) {
                physics.add_static(StaticKey::Object(i), &s, o.position, o.rotation);
            }
        }
        for (&e, o) in &index.state_objects {
            if (o.position - position).with_y(0.0).length() > REACH {
                continue;
            }
            if let Some(s) = shape_of(&mut source, o.model) {
                physics.add_static(StaticKey::Entity(e), &s, o.position, o.rotation);
            }
        }
        physics.step(1.0 / 60.0);
        {
            let from = position + Vec3::Y * 2.0;
            let hit = physics.cast_ray_keyed(from, -Vec3::Y, 60.0);
            println!(
                "  at the object's own place: {}",
                hit.map_or("nothing".into(), |(d, _, k)| format!(
                    "floor {:.2} ({:.2} m under) {k:?}",
                    from.y - d,
                    position.y - (from.y - d)
                ))
            );
        }
        for s in mine {
            let Some(rules) = s.rules else {
                println!("  spawner {:08x}: no rules", s.entity);
                continue;
            };
            let at = m2_engine::model::hardpoint(&hardpoints, rules.looks.hardpoint).map(|h| {
                let (_, q, t) = h.to_scale_rotation_translation();
                (position + rotation * t, rotation * q)
            });
            let Some(at) = at else {
                println!(
                    "  spawner {:08x}: hardpoint {:08x} not in the model (attached {})",
                    s.entity, rules.looks.hardpoint, rules.attached
                );
                continue;
            };
            let (p, _) = m2_engine::spawner_look::place(at, rules.looks.rise_in);
            let from = p + Vec3::Y * 2.0;
            let solid = physics.cast_ray_keyed(from, -Vec3::Y, 60.0);
            let all = physics.strike_camera(from, from - Vec3::Y * 60.0);
            println!(
                "  spawner {:08x} hardpoint {:08x} rise_in {} attached {} list {:?}: at {p:.2}",
                s.entity,
                rules.looks.hardpoint,
                rules.looks.rise_in,
                rules.attached,
                s.list.iter().map(|l| &l.0).collect::<Vec<_>>()
            );
            println!(
                "    people's ray: {}",
                solid.map_or("nothing".into(), |(d, _, k)| format!(
                    "floor {:.2} ({:.2} m under) {k:?}",
                    from.y - d,
                    p.y - (from.y - d)
                ))
            );
            if let Some(hit) = all {
                println!(
                    "    a camera's ray (leaves and ghosts too): {:.2} ({:.2} m under)",
                    hit.y,
                    p.y - hit.y
                );
            }
        }
    }
    Ok(())
}
