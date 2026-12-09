//! What stands under a spot: every placed object's collision (island and
//! state layers alike) within 40 m is put up, and a ray from 2 m over the
//! spot finds the floor. For checking where a spawn point stands (a post
//! on a guard tower's top).
//!
//! ```text
//! cargo run --release -p m2-engine --example postfloor -- <install> x,y,z...
//! ```
//!
//! Prints, per spot, the floor's height under it and how far below the
//! spot that is, and the models within 40 m that have a shape there.

use std::collections::HashMap;
use std::path::Path;

use m2_assets::{model::Model, ucfx::Ucfx};
use m2_engine::world::WorldIndex;
use m2_engine::{CollisionShape, Install, Physics, StaticKey};
use m2_math::glam::Vec3;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let root = args.next().ok_or("usage: postfloor <install> x,y,z...")?;
    let spots: Vec<Vec3> = args
        .map(|a| {
            let v: Vec<f32> = a.split(',').filter_map(|s| s.parse().ok()).collect();
            Vec3::new(v[0], v[1], v[2])
        })
        .collect();
    let install = Install::find(Path::new(&root))?;
    let mut source = install.open_world()?;
    let world = WorldIndex::build(&mut source)?;
    let mut placed = world
        .objects
        .iter()
        .map(|o| (o.model, o.position, o.rotation, "island"))
        .collect::<Vec<_>>();
    placed.extend(
        world
            .state_objects
            .values()
            .map(|o| (o.model, o.position, o.rotation, "state")),
    );
    placed.extend(
        world
            .templates
            .iter()
            .filter_map(|t| Some((t.model?, t.position, t.rotation, "template"))),
    );
    let mut shapes: HashMap<u32, Option<CollisionShape>> = HashMap::new();
    for spot in spots {
        let mut phys = Physics::new();
        let mut n = 0u32;
        for &(model, position, rotation, kind) in &placed {
            if position.distance(spot) > 40.0 {
                continue;
            }
            let shape = shapes.entry(model).or_insert_with(|| {
                let d = source.model(model).ok()?;
                let m = Model::parse(&d.base).ok()?;
                let phy2 = Ucfx::parse(&d.base)
                    .ok()
                    .and_then(|u| u.top_level(*b"PHY2").map(<[u8]>::to_vec));
                CollisionShape::for_model(&m, phy2.as_deref(), 0)
            });
            match shape {
                Some(shape) => {
                    phys.add_static(StaticKey::Cell(n), shape, position, rotation);
                    n += 1;
                    println!(
                        "  {kind} model {model:08x} at {position:.1} ({:.1} m off): a shape",
                        position.distance(spot)
                    );
                }
                None => println!(
                    "  {kind} model {model:08x} at {position:.1} ({:.1} m off): no shape",
                    position.distance(spot)
                ),
            }
        }
        phys.step(1.0 / 60.0);
        let from = spot + Vec3::Y * 2.0;
        match phys.cast_ray(from, -Vec3::Y, 80.0) {
            Some((d, _)) => println!(
                "spot {spot:.1}: floor at {:.2}, {:.2} m under it ({n} shapes)",
                from.y - d,
                spot.y - (from.y - d)
            ),
            None => println!("spot {spot:.1}: no floor within 80 m ({n} shapes)"),
        }
    }
    Ok(())
}
