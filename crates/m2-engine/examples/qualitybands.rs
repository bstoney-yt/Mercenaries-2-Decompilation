//! What the 360's quality bands ask of the island's data: every template's
//! `HibernationControl` quality distances
//! ([`m2_engine::population::quality_distances`]), how many assets of the
//! world archive have a block at each finer level, and, for the templates
//! with a model, the distances at which [`quality_band`] asks for each
//! level.
//!
//! ```text
//! cargo run --release -p m2-engine --example qualitybands -- "<install dir>"
//! ```
//!
//! The model's bounding radius here is half its bounds' diagonal (the 360
//! reads its model record's +0x90, whose source field is not traced).
//! Prints counts and distances only.

use std::collections::BTreeMap;
use std::path::Path;

use m2_assets::layer::{Layer, TEMPLATE_DB_TYPE};
use m2_assets::wad::NO_BLOCK;
use m2_engine::Install;
use m2_engine::population::{
    HIBERNATION_DEFAULT, HIBERNATION_WAKE, QualityDistances, hibernation, quality_band,
    quality_distances, quality_level,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args()
        .nth(1)
        .ok_or("usage: qualitybands <install dir>")?;
    let install = Install::find(Path::new(&root))?;
    let mut source = install.open_world()?;
    let index = source.archive().index();

    // Levels in the archive: assets with a block at each finer level.
    let mut at_level = [0usize; 3];
    for a in index.assets() {
        for (l, &b) in a.alt_blocks.iter().enumerate() {
            if b != NO_BLOCK {
                at_level[l] += 1;
            }
        }
    }
    println!(
        "assets {}: with a level-0 block {}, level-1 {}, level-2 {} (every one has level 3)",
        index.assets().len(),
        at_level[0],
        at_level[1],
        at_level[2]
    );

    let db_hash = index
        .assets()
        .iter()
        .find(|a| index.type_hash(a) == TEMPLATE_DB_TYPE)
        .map(|a| a.name_hash)
        .ok_or("no template database")?;
    let data = source.asset(db_hash, TEMPLATE_DB_TYPE)?;
    let db = Layer::parse(&data)?;
    let comp = db
        .component("HibernationControl")
        .ok_or("no HibernationControl")?;
    let qs = quality_distances(comp);
    let dist = hibernation(comp);
    let default = QualityDistances::default();
    let mut tuples: BTreeMap<(u32, u32, u32), usize> = BTreeMap::new();
    for q in qs.values() {
        *tuples
            .entry((q.q2 as u32, q.q1 as u32, q.q0 as u32))
            .or_default() += 1;
    }
    let own = qs.values().filter(|q| **q != default).count();
    println!(
        "templates with HibernationControl {}: {own} with their own Q distances",
        qs.len()
    );
    let mut common: Vec<_> = tuples.into_iter().collect();
    common.sort_by_key(|&(_, n)| std::cmp::Reverse(n));
    common.truncate(10);
    println!("commonest (Q2, Q1, Q0): {common:?}");

    // Per template with a model: the distance (3D, metres) where each
    // level is first asked for coming nearer, and the wake radius.
    let models = db.hashes("ModelName");
    let mut reach: Vec<[f32; 4]> = Vec::new();
    let mut checked = 0usize;
    for (id, q) in &qs {
        let Some(&model) = models.get(id) else {
            continue;
        };
        let Ok(m) = source.model(model) else {
            continue;
        };
        let Ok(m) = m.parse() else {
            continue;
        };
        let b = m.info.bounds;
        let r = (0..3)
            .map(|i| (b.max[i] - b.min[i]).powi(2))
            .sum::<f32>()
            .sqrt()
            * 0.5;
        let wake = dist.get(id).copied().unwrap_or(HIBERNATION_DEFAULT) * HIBERNATION_WAKE;
        // Walk in from 2 km in 0.5 m steps, the player level with it.
        let mut band = 0;
        let mut first = [f32::NAN; 4];
        let mut d = 2000.0f32;
        while d >= 0.0 {
            band = quality_band(band, d, d, wake, r, *q);
            if let Some(l) = quality_level(band)
                && first[usize::from(l)].is_nan()
            {
                first[usize::from(l)] = d;
            }
            d -= 0.5;
        }
        checked += 1;
        reach.push(first);
    }
    println!("templates with a model: {checked}");
    for (l, name) in ["level 0 (Q0)", "level 1", "level 2", "level 3 (Q3)"]
        .iter()
        .enumerate()
    {
        let mut v: Vec<f32> = reach.iter().map(|f| f[l]).filter(|x| !x.is_nan()).collect();
        v.sort_by(f32::total_cmp);
        if v.is_empty() {
            println!("{name}: never");
            continue;
        }
        let at = |p: f32| v[((v.len() - 1) as f32 * p) as usize];
        println!(
            "{name}: asked for by {} templates, first within {:.1} / {:.1} / {:.1} m (min / median / max)",
            v.len(),
            at(0.0),
            at(0.5),
            at(1.0)
        );
    }
    Ok(())
}
