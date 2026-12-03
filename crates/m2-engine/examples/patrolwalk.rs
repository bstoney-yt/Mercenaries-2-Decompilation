//! A patrol walking the two legs that cross a drop (fortwalk03 leg 0->1
//! at ChiCon001's fort, PMC001_TopSide02 leg 7->8), as `m2-alpha`'s
//! patrols now walk ([`m2-alpha`'s `npc::Walker`], the 360's on-foot mover
//! 0x822E2770 with its sweep, goal past the obstacle and path search):
//! what the sweep meets, what the person's search ([`Pending::begin_on_foot`],
//! with its ledge check) finds, and where a walking character ends up
//! after 60 s, with the biggest drop it took.
//!
//! The walker here mirrors `npc::Npc::walk_leg` (the alpha is a binary, so
//! an example can't call it): a sweep 0.5 s after meeting something,
//! else 0.5 to 1.5 s; the goal 1.6 m past the far side of what it met,
//! at most the node; the way followed by its point 3 m ahead; no way:
//! straight at the goal. The world is built as the streamer builds it
//! (town batches as their buildings).
//!
//! `cargo run --release -p m2-engine --example patrolwalk -- <install>`

use std::path::Path;

use m2_assets::{model::Model, ucfx::Ucfx};
use m2_engine::path_search::{self, Obstacle, PathWorld, Pending, Size};
use m2_engine::world::WorldIndex;
use m2_engine::{Character, CollisionShape, Install, Physics, StaticKey};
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
    fn under(&mut self, at: Vec3) -> Option<Obstacle> {
        self.0.path_under(at, None)
    }
    fn floor_at(&mut self, top: Vec3, len: f32) -> Option<f32> {
        self.0.path_floor(top, len, None)
    }
}

/// `npc::past_obstacle`: 1.6 m past `o`'s far side along the leg, at most
/// the node.
fn past(o: &Obstacle, from: Vec3, node: Vec3) -> Vec3 {
    let leg = (node - from).with_y(0.0);
    let len = leg.length();
    if len < 1e-3 {
        return node;
    }
    let dir = leg / len;
    let (at, turn) = o.pose;
    let far = (0..8)
        .map(|i| {
            let c = Vec3::new(
                if i & 4 != 0 { o.max.x } else { o.min.x },
                if i & 2 != 0 { o.max.y } else { o.min.y },
                if i & 1 != 0 { o.max.z } else { o.min.z },
            );
            (at + turn * c - from).with_y(0.0).dot(dir)
        })
        .fold(f32::MIN, f32::max);
    if far <= 0.0 {
        return node;
    }
    let d = (far + 1.6).min(len);
    from + dir * d + Vec3::Y * (node.y - from.y) * (d / len)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args()
        .nth(1)
        .ok_or("usage: patrolwalk <install>")?;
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
        for (model, pos, rot) in placed {
            if (pos.x - a.x).hypot(pos.z - a.z) > 200.0 {
                continue;
            }
            let Ok(d) = source.model(model) else { continue };
            let Ok(m) = Model::parse(&d.base) else {
                continue;
            };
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
                k += 1;
            }
        }
        phys.step(1.0 / 60.0);

        let size = Size {
            width: 0.7,
            height: 1.5,
        };
        let up = Vec3::Y * (size.height * 0.5 + 0.25);
        let half = Vec3::new(size.width, size.height - 0.25, 0.1) * 0.5;
        let feet = |p: Vec3| phys.path_ground(p, None).map_or(p, |(g, _)| g);
        let start = feet(a);
        let mut who = Character::new(start + Vec3::Y * 0.05);
        let dt = 1.0 / 30.0;
        let speed = 1.2;
        let (mut probe, mut goal, mut way): (f32, Option<Vec3>, Option<path_search::Way>) =
            (0.0, None, None);
        let (mut met, mut searched, mut found) = (None, 0, 0);
        let mut high = who.position.y;
        let mut biggest = 0.0f32;
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut rand = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 40) as f32 / (1u64 << 24) as f32
        };
        let mut reached = false;
        for _ in 0..(60.0 / dt) as usize {
            let at = who.position;
            if (b - at).with_y(0.0).length() < 0.6 {
                reached = true;
                break;
            }
            probe -= dt;
            if probe <= 0.0 {
                let f = feet(at);
                let to = (b - at).with_y(0.0);
                let point = f + to.normalize_or_zero() * 3f32.min(to.length());
                match phys.sweep_obstacle(f + up, point + up, half, None) {
                    Some(o) if !o.ground => {
                        probe = 0.5;
                        met.get_or_insert(o.point);
                        if goal.is_none() {
                            let g = past(&o, f, b);
                            goal = Some(g);
                            searched += 1;
                            let mut p = Pending::begin_on_foot(&mut World(&phys), size, f, g);
                            way = p.step(&mut World(&phys), u32::MAX).0.flatten();
                            found += usize::from(way.is_some());
                        }
                    }
                    _ => probe = 0.5 + rand(),
                }
            }
            let target = match (goal, &way) {
                (Some(g), _) if (g - at).with_y(0.0).length() <= 0.6 => {
                    goal = None;
                    way = None;
                    b
                }
                (Some(_), Some(w)) if w.points.len() >= 2 => w.ahead_of(at, 3.0),
                (Some(g), _) => g,
                (None, _) => b,
            };
            let walk = (target - at).with_y(0.0).normalize_or_zero() * speed;
            phys.move_character(&mut who, walk, None, dt);
            if who.grounded {
                biggest = biggest.max(high - who.position.y);
                high = who.position.y;
            } else {
                high = high.max(who.position.y);
            }
        }
        println!(
            "{name}: sweep met {}; {searched} search(es), {found} with a way; after the walk at {:.1}, {:.1} m along of {:.1}, reached node {reached}, biggest drop {biggest:.1} m -> {}",
            met.map_or("nothing".to_string(), |p| format!("something at {p:.1}")),
            who.position,
            (who.position - start).with_y(0.0).length(),
            (b - a).with_y(0.0).length(),
            if biggest <= 2.0 { "no fall" } else { "FELL" }
        );
    }
    Ok(())
}
