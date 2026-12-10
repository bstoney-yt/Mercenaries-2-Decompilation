//! How push sources move the game's particles ([`m2_engine::particles`]
//! `pick_push_sources`, `source_push`): which effects carry a wind force
//! (only those take sources), and for each, the mean distance its
//! particles stand from a person's source (strength 1, radius 5 m, 1 m
//! beside the effect's place) after 1 s at 30 Hz, with and without the
//! source.
//!
//! ```text
//! cargo run --release -p m2-engine --example particlepush -- <install>
//! ```
//!
//! Prints the counts, the effects with particles at 1 s, and the mean
//! distance gained over them.
use std::collections::HashMap;
use std::io::BufReader;

use m2_assets::effect::ForceKind;
use m2_engine::AssetSource;
use m2_engine::foliage_push::{PERSON_RADIUS, Pool};
use m2_engine::particles::{Library, Particles};
use m2_math::glam::Vec3;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args()
        .nth(1)
        .ok_or("usage: particlepush <install folder>")?;
    let f = std::fs::File::open(std::path::Path::new(&root).join("data").join("vz.wad"))?;
    let mut source = AssetSource::new(BufReader::new(f))?;
    let lib = Library::load(&mut source, HashMap::new())?;
    let mut windy: Vec<u32> = lib
        .effects
        .iter()
        .filter(|(_, s)| s.forces.iter().any(|f| f.kind == ForceKind::Wind))
        .map(|(&h, _)| h)
        .collect();
    windy.sort_unstable();
    println!(
        "effects: {}, with a wind force: {}",
        lib.effects.len(),
        windy.len()
    );
    let beside = Vec3::new(-1.0, 0.0, 0.0);
    let mut pool = Pool::default();
    pool.add(beside, 1.0, PERSON_RADIUS, false);
    let run = |h: u32, pushed: bool| {
        let mut p = Particles::default();
        if pushed {
            p.set_push_sources(&pool);
        }
        p.spawn(&lib, h, Vec3::ZERO, 0.0, 1.0);
        for _ in 0..30 {
            p.step(&lib, 1.0 / 30.0);
        }
        let at = p.positions();
        let k = at.len().max(1) as f32;
        (
            at.len(),
            at.iter().map(|q| q.distance(beside)).sum::<f32>() / k,
        )
    };
    let (mut n, mut gain_sum, mut moved) = (0usize, 0.0f32, 0usize);
    for &h in &windy {
        let (count, still) = run(h, false);
        let (_, pushed) = run(h, true);
        if count == 0 {
            continue;
        }
        n += 1;
        gain_sum += pushed - still;
        if pushed - still > 0.1 {
            moved += 1;
        }
        println!("  {h:08x}: {count} particles, {still:.2} m -> {pushed:.2} m from the source");
    }
    println!(
        "wind effects with particles at 1 s: {n}; pushed over 0.1 m farther: {moved}; mean gain {:.2} m",
        gain_sum / n.max(1) as f32
    );
    Ok(())
}
