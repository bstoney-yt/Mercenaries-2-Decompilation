//! How much of each patrol's walk is over the floor's edge: the straight
//! legs between its route's nodes against points on the route's Hermite
//! curve ([`m2_engine::path_curve`]), as the 360's patrols walk it.
//!
//! The curve points mirror `m2-alpha`'s `npc::walked_route`: a spacing
//! apart by the curve's measured length (2 m, `PATROL_SAMPLE`; 15 m is the
//! vehicle follower's), at least 5, and the route's end. The walk
//! between points is straight. Every 0.5 m along it a ray from 2 m up
//! finds the floor; a stretch more than 2 m above it is a drop.
//!
//! Prints both fort walkway routes of ChiCon001 (#735) and, over every
//! route whose nodes all stand on statics, how many have a drop walking
//! straight legs, the curve at 15 m and the curve at 2 m.
//!
//! `cargo run --release -p m2-engine --example patrolfloor -- <install>`

use std::collections::HashMap;
use std::path::Path;

use m2_assets::{model::Model, ucfx::Ucfx};
use m2_engine::path_curve::PathCurve;
use m2_engine::world::WorldIndex;
use m2_engine::{CollisionShape, Install, Physics, StaticKey};
use m2_math::glam::Vec3;

/// The fort walkway spawners whose people fell (#735).
const FORT_WALKS: [u32; 2] = [0x000f_d9b9, 0x000f_d9b6];

fn walked(route: &[Vec3], spacing: f32) -> Vec<Vec3> {
    let curve = PathCurve::new(route);
    let mut step = spacing / curve.length.max(1e-3);
    let mut n = (1.0 / step).floor() as usize;
    if n < 5 {
        n = 5;
        step = 0.2;
    }
    let mut out: Vec<Vec3> = (0..n).map(|i| curve.point_at(i as f32 * step).0).collect();
    let end = route[route.len() - 1];
    if out.last().is_none_or(|p| p.distance(end) > 0.5) {
        out.push(end);
    }
    out
}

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
    let (mut routes, mut counts, mut metres) = (0, [0usize; 3], [0.0f32; 3]);
    for s in &world.spawns {
        if s.route.len() < 2 || s.route.iter().any(|&p| over(p).abs() > 1.0) {
            continue;
        }
        routes += 1;
        let walks = [
            s.route.clone(),
            walked(&s.route, 15.0),
            walked(&s.route, 2.0),
        ];
        let drops: Vec<(f32, f32)> = walks.iter().map(|w| drop(w)).collect();
        for k in 0..3 {
            counts[k] += usize::from(drops[k].0 > 0.0);
            metres[k] += drops[k].0;
        }
        if FORT_WALKS.contains(&s.entity) {
            println!(
                "FORT {:08x} {}: over 2 m up: straight legs {:.1} of {:.0} m; curve at 15 m ({} points) {:.1} of {:.0} m ; curve at 2 m {:.1} m -> {}",
                s.entity,
                s.name,
                drops[0].0,
                drops[0].1,
                walks[1].len(),
                drops[1].0,
                drops[1].1,
                drops[2].0,
                if drops[2].0 == 0.0 { "PASS" } else { "FAIL" },
            );
        }
    }
    println!(
        "{routes} routes on statics; with a stretch over 2 m above floor: straight legs {} ({:.0} m), curve at 15 m {} ({:.0} m), curve at 2 m {} ({:.0} m)",
        counts[0], metres[0], counts[1], metres[1], counts[2], metres[2]
    );
    Ok(())
}
