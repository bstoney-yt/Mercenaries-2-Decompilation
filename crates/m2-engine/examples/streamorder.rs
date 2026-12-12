//! The read order at a place, the 360's against the port's before it:
//! what the streamer asks for there with nothing loaded
//! ([`m2_engine::stream::first_requests`]), put in each order, and how
//! soon what lies near her is read.
//!
//! Usage: `streamorder <install dir> <x> <z> [near metres]`

use std::collections::HashSet;
use std::path::Path;

use m2_engine::Install;
use m2_engine::read_order::{Caps, ReadKey, ReadOrder, Tie, keys};
use m2_engine::stream::{Request, WorldSettings, first_requests};
use m2_engine::world::WorldIndex;
use m2_math::glam::Vec3;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let [_, root, x, z, rest @ ..] = args.as_slice() else {
        eprintln!("usage: streamorder <install dir> <x> <z> [near metres]");
        std::process::exit(2);
    };
    let near: f32 = rest.first().map_or(Ok(60.0), |n| n.parse())?;
    let eye = Vec3::new(x.parse()?, 0.0, z.parse()?);
    let install = Install::find(Path::new(root))?;
    let mut source = install.open_world()?;
    let index = WorldIndex::build(&mut source)?;
    let table = keys(source.archive().index());
    let settings = WorldSettings::default();
    let mut seen = HashSet::new();
    let mut requests = first_requests(&index, &settings, eye);
    requests.sort_by(|a, b| a.0.total_cmp(&b.0));
    requests.retain(|(_, r)| seen.insert(*r));
    let key = |r: Request| {
        let k = match r {
            Request::Cell(h) | Request::Scatter(h) => (h, m2_assets::terrain::TERRAIN_TYPE),
            Request::Tile(h) => (h, m2_assets::terrain::LOW_RES_TYPE),
            Request::Model(h) => (h, m2_assets::model::MODEL_TYPE),
        };
        table.get(&k).copied().unwrap_or(ReadKey::UNKNOWN)
    };
    // What is asked for: by kind, priority and level.
    let mut census = std::collections::BTreeMap::new();
    for &(_, r) in &requests {
        let k = key(r);
        let kind = match r {
            Request::Cell(_) => "cell",
            Request::Scatter(_) => "scatter",
            Request::Tile(_) => "tile",
            Request::Model(_) => "model",
        };
        *census.entry((kind, k.priority, k.level)).or_insert(0usize) += 1;
    }
    println!(
        "at ({}, {}): {} reads asked for",
        eye.x,
        eye.z,
        requests.len()
    );
    for ((kind, p, l), n) in &census {
        println!("  {kind:8} P{p} level {l}: {n}");
    }
    let near_set: HashSet<Request> = requests
        .iter()
        .filter(|(d, _)| *d <= near)
        .map(|(_, r)| *r)
        .collect();
    // Nearest first: the order as asked.
    let nearest: Vec<(ReadKey, Request)> = requests.iter().map(|&(_, r)| (key(r), r)).collect();
    // Frame by frame, every read finishing within its frame.
    let run = |tie: Tie| {
        let mut pending = nearest.clone();
        let mut order = ReadOrder::default();
        let mut list = Vec::new();
        while !pending.is_empty() {
            let started = order.start(&mut pending, 0, 0, Caps::default(), tie);
            if started.is_empty() {
                break;
            }
            list.extend(started);
        }
        list
    };
    let (archive, priority) = (run(Tie::Archive), run(Tie::Listed));
    for (name, list) in [
        ("nearest first (before)", &nearest),
        ("360 (P, then archive)", &archive),
        ("P, then nearest (default)", &priority),
    ] {
        let mut bytes = 0u64;
        let mut left = near_set.len();
        let mut done = None;
        for (i, (k, r)) in list.iter().enumerate() {
            bytes += k.bytes;
            if near_set.contains(r) {
                left -= 1;
                if left == 0 {
                    done = Some((i + 1, bytes));
                    break;
                }
            }
        }
        match done {
            Some((n, b)) => println!(
                "{name}: all {} reads within {near} m started by read {n} of {}, after {:.1} MB",
                near_set.len(),
                list.len(),
                b as f64 / f64::from(1 << 20)
            ),
            None => println!("{name}: nothing within {near} m"),
        }
    }
    Ok(())
}
