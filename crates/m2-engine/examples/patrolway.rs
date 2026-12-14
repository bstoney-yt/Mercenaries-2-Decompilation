//! How a patrol gets along the two legs that cross a drop (`patrolfloor`).
//!
//! From the 360 code: the on-foot mover steers at a point ahead on its
//! list of points (0x822D19C8 at +0x2DC, set by 0x822E2770). Every 0.5 s
//! while something is in the way, else 0.5 to 1.5 s, 0x822E2770 sweeps a
//! box toward that point (0x82166880, filter 0x6008651E: the path search's
//! [`PATH_MASK`](m2_engine::collision_layers::PATH_MASK)). When it meets
//! something, 0x822BED80 picks a goal past it (0x822E2DF8, 0x822E38F0
//! measuring how far the thing goes on) and starts a path search
//! (0x822E64A8), whose way 0x822BF1C0 splices into the list. Nothing in
//! that loop snaps to the ground or refuses a drop.
//!
//! This sweeps a person's box (0.35 m half-width, 0.75 m half-height, its
//! middle 0.9 m above the floor under each node: invented sizes) along
//! each leg and, when it meets something, runs our path search between
//! the nodes ([`m2_engine::path_search`]), with how much of each walk is
//! over 2 m above the floor.
//!
//! `cargo run --release -p m2-engine --example patrolway -- <install>`

use std::path::Path;

use m2_assets::{model::Model, ucfx::Ucfx};
use m2_engine::path_search::{self, Obstacle, PathWorld, Size};
use m2_engine::world::WorldIndex;
use m2_engine::{CollisionShape, Install, Physics, StaticKey};
use m2_math::glam::Vec3;

struct World<'a>(&'a Physics);

impl PathWorld for World<'_> {
    fn sweep(&mut self, from: Vec3, to: Vec3, half: Vec3) -> Option<Obstacle> {
        self.0.sweep_obstacle(from, to, half, None)
    }
    fn ground(&mut self, at: Vec3) -> Option<(Vec3, Option<u64>)> {
        self.0.path_ground(at, None)
    }
    fn hints(&mut self, _: u64) -> Vec<(u32, Vec3)> {
        Vec::new()
    }
    fn body(&mut self, id: u64) -> Option<Obstacle> {
        self.0.obstacle(id)
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args()
        .nth(1)
        .ok_or("usage: patrolway <install>")?;
    let install = Install::find(Path::new(&root))?;
    let mut source = install.open_world()?;
    let world = WorldIndex::build(&mut source)?;
    let legs = [
        ("fortwalk03 leg 0->1", 0x000f_d9b9u32, 0usize),
        ("PMC001_TopSide02 leg 7->8", 0x0011_a5ac, 7),
    ];
    for (name, entity, leg) in legs {
        let Some(s) = world.spawns.iter().find(|s| s.entity == entity) else {
            println!("{name}: spawn not found");
            continue;
        };
        let (a, b) = (s.route[leg], s.route[leg + 1]);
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
        let mut phys = Physics::new();
        let mut k = 0;
        let mut names = Vec::new();
        for (model, pos, rot) in placed {
            if (pos.x - a.x).hypot(pos.z - a.z) > 200.0 {
                continue;
            }
            let Ok(d) = source.model(model) else { continue };
            let Ok(m) = Model::parse(&d.base) else {
                continue;
            };
            // A merged town batch stands as its buildings, as the streamer
            // has it: each one's own model where it has one, else its
            // triangles of the batch.
            let members = m.tiny_members();
            if !members.is_empty() {
                for (i, entity) in members.into_iter().enumerate() {
                    let own = world.members.get(&entity).and_then(|member| {
                        member.models.iter().find_map(|&model| {
                            let d = source.model(model).ok()?;
                            let m = Model::parse(&d.base).ok()?;
                            let phy2 = Ucfx::parse(&d.base)
                                .ok()
                                .and_then(|u| u.top_level(*b"PHY2").map(<[u8]>::to_vec));
                            let shape = CollisionShape::for_model(&m, phy2.as_deref(), 0)?;
                            Some((shape, member.position, member.rotation))
                        })
                    });
                    let placed = own.or_else(|| {
                        CollisionShape::for_sub_object(&m, i as u32, 0).map(|s| (s, pos, rot))
                    });
                    if let Some((shape, p, r)) = placed {
                        phys.add_static(StaticKey::Entity(k), &shape, p, r);
                        names.push((entity, p, shape.bounds()));
                        k += 1;
                    }
                }
                continue;
            }
            let phy2 = Ucfx::parse(&d.base)
                .ok()
                .and_then(|u| u.top_level(*b"PHY2").map(<[u8]>::to_vec));
            if let Some(shape) = CollisionShape::for_model(&m, phy2.as_deref(), 0) {
                phys.add_static(StaticKey::Entity(k), &shape, pos, rot);
                names.push((model, pos, shape.bounds()));
                k += 1;
            }
        }
        phys.step(1.0 / 60.0);
        let over = |p: Vec3| {
            let from = p + Vec3::Y * 2.0;
            phys.cast_ray(from, -Vec3::Y, 80.0)
                .map_or(f32::INFINITY, |(d, _)| p.y - (from.y - d))
        };
        let drop = |points: &[Vec3]| -> f32 {
            let mut high = 0.0;
            for w in points.windows(2) {
                let len = w[0].distance(w[1]);
                let n = (len / 0.5).ceil().max(1.0) as usize;
                for i in 0..n {
                    let p = w[0].lerp(w[1], (i as f32 + 0.5) / n as f32);
                    if over(p) > 2.0 {
                        high += len / n as f32;
                    }
                }
            }
            high
        };
        // The probe: a person's box (0.35 m half-width, 0.75 m half-height,
        // its middle 0.9 m above the floor under each node) swept along the leg.
        let feet = |p: Vec3| p - Vec3::Y * over(p).min(2.0);
        let (fa, fb) = (feet(a), feet(b));
        let up = Vec3::Y * 0.9;
        let probe = phys.sweep_obstacle(fa + up, fb + up, Vec3::new(0.35, 0.75, 0.35), None);
        println!(
            "{name}: straight {:.1} m, over 2 m up {:.1} m; probe {}",
            a.distance(b),
            drop(&[a, b]),
            probe.map_or("meets nothing".to_string(), |o| {
                let what = match phys.obstacle_key(o.id) {
                    Some(StaticKey::Entity(i)) => names.get(i as usize).map(|(m, p, (lo, hi))| {
                        format!("{m:08x} at {p:.1}, {:.0} m across", (*hi - *lo).length())
                    }),
                    _ => None,
                };
                format!(
                    "meets {} at {:.1} (ground {})",
                    what.unwrap_or_else(|| format!("body {:#x}", o.id)),
                    o.point,
                    o.ground
                )
            })
        );
        if probe.is_some_and(|o| !o.ground) {
            let size = Size {
                width: 0.7,
                height: 1.5,
            };
            match path_search::find(&mut World(&phys), size, fa, fb) {
                Some(way) => println!(
                    "  way round it: {} points, {:.1} m, over 2 m up {:.1} m -> {}",
                    way.points.len(),
                    way.points
                        .windows(2)
                        .map(|w| w[0].distance(w[1]))
                        .sum::<f32>(),
                    drop(&way.points),
                    if drop(&way.points) == 0.0 {
                        "PASS"
                    } else {
                        "FAIL"
                    }
                ),
                None => println!("  no way found -> FAIL"),
            }
        }
    }
    Ok(())
}
