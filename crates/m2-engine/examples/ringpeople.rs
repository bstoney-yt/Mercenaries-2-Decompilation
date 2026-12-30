//! Measures where the 360's people placer puts passers-by on the real
//! roads: for each traffic zone that sends people, she stands on one of
//! its roads with a walkway; the network is flooded from there as the
//! road traffic floods it, and the far ring (66 m, the middle of 62 to 70)
//! and the near ring (8 m along the road nearest a point 50 m ahead) are
//! asked for spots. Each spot is tried as a passer-by
//! (`WorldIndex::walker_at`).
//!
//! ```text
//! cargo run --release -p m2-engine --example ringpeople -- "<install dir>"
//! ```
//!
//! Prints counts only.

use std::path::Path;

use m2_engine::Install;
use m2_engine::population::{FAR_RING, NEAR_PROBE, NEAR_RING, PROBE_ROAD, zone_at};
use m2_engine::road_ring::{Flood, REACH, RoadNet, facing_along};
use m2_engine::world::{WALKER_BASE, WorldIndex, point_along};
use m2_math::glam::Vec3;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let Some(root) = std::env::args().nth(1) else {
        return Err("usage: ringpeople <install dir>".into());
    };
    let install = Install::find(Path::new(&root))?;
    let mut source = install.open_world()?;
    let world = WorldIndex::build(&mut source)?;
    let net = RoadNet::new(&world.roads, &world.junctions);
    // The net's roads, as the road traffic indexes them.
    let net_roads: Vec<usize> = world
        .roads
        .iter()
        .enumerate()
        .filter(|(_, r)| r.drivable() && r.points.len() >= 2)
        .map(|(i, _)| i)
        .collect();
    let all: Vec<_> = world.zones.iter().collect();
    let (mut zones, mut far_rings, mut far_spots, mut far_people) = (0, 0, 0, 0);
    let (mut near_rings, mut near_spots, mut near_people) = (0, 0, 0);
    let mut far_from_her = Vec::new();
    for zone in world
        .zones
        .iter()
        .filter(|z| z.people > 0 && z.people_list != 0)
    {
        // Her spot: the middle of the first road with a walkway whose
        // middle is in this zone (and rules there).
        let Some((at, look)) = net_roads.iter().find_map(|&i| {
            let r = &world.roads[i];
            r.walk_offsets().last()?;
            let length = m2_engine::world::path_length(&r.points);
            let (mid, dir) = point_along(&r.points, length / 2.0);
            let rules = zone_at(&world.zones, mid.x, mid.z)?;
            (rules.entity == zone.entity).then_some((mid, dir))
        }) else {
            continue;
        };
        zones += 1;
        let try_ring = |flood: &Flood, radius: f32| -> (usize, usize, Vec<f32>) {
            let (mut spots, mut people, mut dists) = (0, 0, Vec::new());
            for p in flood.ring(radius) {
                spots += 1;
                let road = net_roads[p.road];
                let along = p.frac * net.roads[p.road].length;
                if let Some(w) = world.walker_at(&all, road, along, 1.0, WALKER_BASE) {
                    people += 1;
                    dists.push((w.position - at).with_y(0.0).length());
                }
            }
            (spots, people, dists)
        };
        if let Some((road, frac, _)) = net.nearest(at) {
            let dir = facing_along(&net.roads[road], frac, at, look, 20.0);
            if let Some(flood) = Flood::new(&net, road, frac.clamp(0.001, 0.999), dir, REACH) {
                let (s, p, d) = try_ring(&flood, (FAR_RING.0 + FAR_RING.1) / 2.0);
                far_rings += usize::from(s > 0);
                far_spots += s;
                far_people += p;
                far_from_her.extend(d);
            }
        }
        let probe = at + look.with_y(0.0).normalize_or(Vec3::Z) * NEAR_PROBE;
        if let Some((road, frac, _)) = net.nearest_within(probe, PROBE_ROAD)
            && let Some(flood) = Flood::new(&net, road, frac.clamp(0.001, 0.999), 1, REACH)
        {
            let (s, p, _) = try_ring(&flood, NEAR_RING);
            near_rings += usize::from(s > 0);
            near_spots += s;
            near_people += p;
        }
    }
    far_from_her.sort_by(f32::total_cmp);
    let median = far_from_her
        .get(far_from_her.len() / 2)
        .copied()
        .unwrap_or(0.0);
    println!("zones with people and a walkway road: {zones}");
    println!(
        "far ring 66 m: {far_rings} zones met it, {far_spots} spots, {far_people} could take a passer-by; flat distance from her: median {median:.1} m, least {:.1}, most {:.1}",
        far_from_her.first().copied().unwrap_or(0.0),
        far_from_her.last().copied().unwrap_or(0.0)
    );
    println!(
        "near ring 8 m (probe 50 m ahead): {near_rings} zones met it, {near_spots} spots, {near_people} could take a passer-by"
    );
    Ok(())
}
