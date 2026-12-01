//! Where a patrol's walk crosses a drop: the 360 walks a path entity's
//! nodes in straight lines (0x822C1390 into 0x822E53C0; the curve walk of
//! 0x822E55A0 is for `Road` entities only), so this lists each straight leg
//! that passes over more than 2 m of fall. Those found so far are real
//! openings in the models, not holes in our collision (the visible mesh
//! has them too); how the 360's walker gets along them is `patrolway`'s.
//!
//! Every 0.5 m along each leg a ray from 2 m up finds the floor. Covers
//! routes whose every node stands within 1 m of a static's floor (terrain
//! is not loaded here). Prints the two fort walkway routes of ChiCon001
//! (#735) and every route with a drop, with the leg it is on.
//!
//! `cargo run --release -p m2-engine --example patrolfloor -- <install>`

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
        .ok_or("usage: patrolfloor <install>")?;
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

    let over = |p: Vec3| -> f32 {
        let from = p + Vec3::Y * 2.0;
        phys.cast_ray(from, -Vec3::Y, 80.0)
            .map_or(f32::INFINITY, |(d, _)| p.y - (from.y - d))
    };
    // Metres of the walk through `points` more than 2 m above floor, and
    // the walk's length.
    let drop = |points: &[Vec3]| -> (f32, f32) {
        let (mut high, mut total) = (0.0, 0.0);
        for w in points.windows(2) {
            let len = w[0].distance(w[1]);
            let n = (len / 0.5).ceil().max(1.0) as usize;
            for i in 0..n {
                let p = w[0].lerp(w[1], (i as f32 + 0.5) / n as f32);
                if over(p) > 2.0 {
                    high += len / n as f32;
                }
            }
            total += len;
        }
        (high, total)
    };

    // Only routes whose every node stands within 1 m of a static's floor:
    // terrain is not loaded here, so a route on open ground reads as high.
    let (mut routes, mut dropping, mut metres) = (0, 0, 0.0);
    for s in &world.spawns {
        if s.route.len() < 2 || s.route.iter().any(|&p| over(p).abs() > 1.0) {
            continue;
        }
        routes += 1;
        let (high, total) = drop(&s.route);
        if FORT_WALKS.contains(&s.entity) {
            println!(
                "FORT {:08x} {}: {high:.1} of {total:.0} m over 2 m up",
                s.entity, s.name
            );
        }
        if high > 0.0 {
            dropping += 1;
            metres += high;
            for (i, w) in s.route.windows(2).enumerate() {
                let (h, _) = drop(w);
                if h > 0.0 {
                    println!(
                        "DROP {:08x} {:<36} leg {i}->{} {:.1} to {:.1}: {h:.1} m",
                        s.entity,
                        s.name,
                        i + 1,
                        w[0],
                        w[1]
                    );
                }
            }
        }
    }
    println!("{routes} routes on statics; {dropping} cross a drop over 2 m ({metres:.0} m)");
    Ok(())
}
