//! Where the path spawners put their people, against the solid floor.
//!
//! A spawner with a `PathCount` makes its people on its path, at a random
//! point along it, not at its own place (0x822413A0). This lists every
//! such spawner in the world whose own place stands more than 2 m above
//! the floor while its path is on the floor, and checks the two fort
//! walkway spawners of ChiCon001: every point of their paths must lie
//! within 1 m of solid floor.
//!
//! `cargo run --release -p m2-engine --example pathspawn -- <install>`

use std::collections::HashMap;
use std::path::Path;

use m2_assets::{model::Model, ucfx::Ucfx};
use m2_engine::world::WorldIndex;
use m2_engine::{CollisionShape, Install, Physics, StaticKey};
use m2_math::glam::Vec3;

/// The fort walkway spawners whose people fell (#735).
const FORT_WALKS: [u32; 2] = [0x000f_d9b9, 0x000f_d9b6];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args()
        .nth(1)
        .ok_or("usage: pathspawn <install>")?;
    let install = Install::find(Path::new(&root))?;
    let mut source = install.open_world()?;
    let world = WorldIndex::build(&mut source)?;

    let mut placed = world
        .objects
        .iter()
        .map(|o| (o.model, o.position, o.rotation))
        .collect::<Vec<_>>();
    placed.extend(
        world
            .state_objects
            .values()
            .map(|o| (o.model, o.position, o.rotation)),
    );
    placed.extend(
        world
            .templates
            .iter()
            .filter_map(|t| Some((t.model?, t.position, t.rotation))),
    );

    let mut shapes: HashMap<u32, Option<CollisionShape>> = HashMap::new();
    let mut phys = Physics::new();
    let mut statics = 0u32;
    for &(model, position, rotation) in &placed {
        let shape = shapes.entry(model).or_insert_with(|| {
            let d = source.model(model).ok()?;
            let m = Model::parse(&d.base).ok()?;
            let phy2 = Ucfx::parse(&d.base)
                .ok()
                .and_then(|u| u.top_level(*b"PHY2").map(<[u8]>::to_vec));
            CollisionShape::for_model(&m, phy2.as_deref(), 0)
        });
        if let Some(shape) = shape {
            phys.add_static(StaticKey::Cell(statics), shape, position, rotation);
            statics += 1;
        }
    }
    phys.step(1.0 / 60.0);
    println!("{statics} statics");

    // Height above the first solid surface below, cast from 2 m up.
    let drop = |p: Vec3| -> Option<f32> {
        let from = p + Vec3::Y * 2.0;
        phys.cast_ray(from, -Vec3::Y, 80.0)
            .map(|(d, _)| p.y - (from.y - d))
    };

    let mut path_spawns = 0;
    let mut listed = 0;
    let mut fort_ok = true;
    for s in &world.spawns {
        if s.path_count == 0 || s.route.len() < 2 {
            continue;
        }
        path_spawns += 1;
        let own = drop(s.position);
        let samples = (0..=20)
            .map(|i| m2_engine_route_point(&s.route, i as f32 / 20.0))
            .collect::<Vec<_>>();
        let drops = samples.iter().map(|&p| drop(p)).collect::<Vec<_>>();
        let worst = drops
            .iter()
            .map(|d| d.map_or(f32::INFINITY, f32::abs))
            .fold(0.0, f32::max);
        let on_floor = worst <= 1.0;
        if FORT_WALKS.contains(&s.entity) {
            println!(
                "FORT {:08x} {} own {:?} m over floor; path worst {:.2} m -> {}",
                s.entity,
                s.name,
                own,
                worst,
                if on_floor { "PASS" } else { "FAIL" }
            );
            fort_ok &= on_floor;
            let fine = (0..=400)
                .filter(|&i| {
                    drop(m2_engine_route_point(&s.route, i as f32 / 400.0)).is_none_or(|d| d > 2.0)
                })
                .count();
            let nodes = s
                .route
                .iter()
                .map(|&p| drop(p).map_or(f32::INFINITY, f32::abs))
                .fold(0.0, f32::max);
            println!(
                "  nodes worst {nodes:.2} m; {:.1}% of the path length is over 2 m above floor",
                fine as f32 / 4.01
            );
        }
        if own.is_some_and(|h| h > 2.0) && on_floor {
            listed += 1;
            println!(
                "HIGH {:08x} {:<32} at {:.1} own {:.1} m over floor, path within {:.2} m ({} people)",
                s.entity,
                s.name,
                s.position,
                own.unwrap_or(0.0),
                worst,
                s.path_count
            );
        }
    }
    println!(
        "{path_spawns} path spawners, {listed} stand over 2 m above floor with their path on it; fort walks {}",
        if fort_ok { "PASS" } else { "FAIL" }
    );
    Ok(())
}

/// The point `t` of the way along `route` by length (as the spawner asks
/// its path, 0x8223B8C8).
fn m2_engine_route_point(route: &[Vec3], t: f32) -> Vec3 {
    let total: f32 = route.windows(2).map(|w| w[0].distance(w[1])).sum();
    let mut left = t * total;
    for w in route.windows(2) {
        let len = w[0].distance(w[1]);
        if left <= len {
            return w[0].lerp(w[1], if len > 0.0 { left / len } else { 0.0 });
        }
        left -= len;
    }
    *route.last().unwrap_or(&Vec3::ZERO)
}
