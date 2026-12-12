//! The GPS route between two places on the island
//! ([`m2_engine::gps_route`]), from your own installation: the road
//! graph's size, the junctions the ends are nearest, the way found and
//! the map movie's lines.
//!
//! ```text
//! cargo run --release -p m2-engine --example gpsroute -- "<install dir>" <x>,<z> <x>,<z>
//! ```
//!
//! Prints numbers only.

use std::path::Path;

use m2_engine::Install;
use m2_engine::gps_route::{GpsRoute, RoadGraph};
use m2_engine::world::WorldIndex;
use m2_math::glam::Vec3;

fn place(text: &str) -> Result<Vec3, Box<dyn std::error::Error>> {
    let (x, z) = text.split_once(',').ok_or("a place is <x>,<z>")?;
    Ok(Vec3::new(x.trim().parse()?, 0.0, z.trim().parse()?))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(root), Some(from), Some(to)) = (args.first(), args.get(1), args.get(2)) else {
        eprintln!("usage: gpsroute <install dir> <x>,<z> <x>,<z>");
        std::process::exit(2);
    };
    let (from, to) = (place(from)?, place(to)?);
    let install = Install::find(Path::new(root))?;
    let mut source = install.open_world()?;
    let world = WorldIndex::build(&mut source)?;
    // GPS_NO_LINKS=1: without the `IntersectionToIntersection` links, to
    // compare.
    let links = if std::env::var("GPS_NO_LINKS").is_ok() {
        &[][..]
    } else {
        &world.junction_links[..]
    };
    println!("{} junction links", links.len());
    let graph = RoadGraph::of_world(&world.roads, &world.junctions, links);
    println!(
        "{} roads, {} junctions indexed; graph of {} roads and {} junctions",
        world.roads.len(),
        world.junctions.len(),
        graph.edges.len(),
        graph.nodes.len()
    );
    let no_lanes = world.roads.iter().filter(|r| r.lanes.is_none()).count();
    let named_no_lanes = world
        .roads
        .iter()
        .filter(|r| r.lanes.is_none() && r.named_road)
        .count();
    let no_traffic = world
        .roads
        .iter()
        .filter(|r| r.lanes.is_some_and(|l| l.strips.iter().all(|s| s.0 != 0)))
        .count();
    let no_ends = world.roads.iter().filter(|r| r.ends == [0, 0]).count();
    println!(
        "roads with no LaneData {no_lanes} (named roads among them {named_no_lanes}); with lanes but no traffic strip {no_traffic}; naming no junction {no_ends}"
    );
    let both = graph
        .edges
        .iter()
        .filter(|e| e.ends.iter().all(Option::is_some))
        .count();
    let one = graph
        .edges
        .iter()
        .filter(|e| e.ends.iter().filter(|x| x.is_some()).count() == 1)
        .count();
    // Slots whose road does not name the junction at either end.
    let stray: usize = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| {
            n.roads
                .iter()
                .flatten()
                .filter(|&&e| !graph.edges[e].ends.contains(&Some(i)))
                .count()
        })
        .sum();
    // Components over the edges joining two junctions.
    let mut comp: Vec<usize> = (0..graph.nodes.len()).collect();
    fn find(c: &mut [usize], mut i: usize) -> usize {
        while c[i] != i {
            c[i] = c[c[i]];
            i = c[i];
        }
        i
    }
    for e in &graph.edges {
        if let [Some(a), Some(b)] = e.ends {
            let (ra, rb) = (find(&mut comp, a), find(&mut comp, b));
            comp[ra] = rb;
        }
    }
    let mut sizes = std::collections::HashMap::new();
    for i in 0..comp.len() {
        *sizes.entry(find(&mut comp, i)).or_insert(0usize) += 1;
    }
    let mut sizes: Vec<usize> = sizes.into_values().collect();
    sizes.sort_unstable_by(|a, b| b.cmp(a));
    println!(
        "roads joining two junctions {both}, one {one}; junction slots whose road names another junction {stray}; components {} (largest {:?})",
        sizes.len(),
        &sizes[..sizes.len().min(5)]
    );
    let roots: Vec<usize> = (0..graph.nodes.len()).map(|i| find(&mut comp, i)).collect();
    let mut close = [0usize; 3];
    for i in 0..graph.nodes.len() {
        let mut best = f32::INFINITY;
        for j in 0..graph.nodes.len() {
            if roots[i] != roots[j] {
                best = best.min(
                    graph.nodes[i]
                        .at
                        .with_y(0.0)
                        .distance(graph.nodes[j].at.with_y(0.0)),
                );
            }
        }
        for (k, lim) in [5.0, 25.0, 100.0].iter().enumerate() {
            close[k] += usize::from(best < *lim);
        }
    }
    // Traffic roads' ends touching another traffic road's end, not a junction.
    let open: Vec<&m2_engine::world::Road> = world
        .roads
        .iter()
        .filter(|r| r.lanes.is_some_and(|l| l.strips.iter().any(|s| s.0 == 0)))
        .collect();
    let bare_ends = open.iter().flat_map(|r| r.ends).filter(|&e| e == 0).count();
    println!(
        "junctions with one of another piece within 5 m {}, 25 m {}, 100 m {}; open roads {}, their ends naming no junction {bare_ends}",
        close[0],
        close[1],
        close[2],
        open.len()
    );
    let (Some(a), Some(b)) = (graph.nearest(from), graph.nearest(to)) else {
        println!("no junctions");
        return Ok(());
    };
    let size = |i: usize| roots.iter().filter(|&&r| r == roots[i]).count();
    println!(
        "start's piece {} junctions, goal's piece {} junctions, same piece {}",
        size(a),
        size(b),
        roots[a] == roots[b]
    );
    let way = graph.search(a, b);
    let roads = graph.roads(&way, from, to);
    let cost: u32 = roads.iter().filter_map(|&e| graph.edges[e].cost[0]).sum();
    println!(
        "start junction {a} at {:.0?}, goal {b} at {:.0?}; way of {} junctions (reached goal: {}), {} roads, {} m by cost",
        graph.nodes[a].at.to_array(),
        graph.nodes[b].at.to_array(),
        way.len(),
        way.last() == Some(&b),
        roads.len(),
        cost
    );
    let mut route = GpsRoute::default();
    route.update(&graph, from, to);
    let points = &route.trail.points;
    let along: f32 = points
        .windows(2)
        .map(|w| ((w[0][0] - w[1][0]).powi(2) + (w[0][1] - w[1][1]).powi(2)).sqrt())
        .sum();
    println!(
        "trail of {} points, {:.0} m long, {} lines; straight {:.0} m",
        points.len(),
        along,
        route.trail.lines([from.x, from.z]).len(),
        from.distance(to)
    );
    Ok(())
}
