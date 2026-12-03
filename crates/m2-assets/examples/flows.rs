//! Surveys the layers' `PopulationFlow` records in your own installation:
//! each one's fields, where its entity stands, and the nearest
//! `RoadIntersection` (junction) to it. From the 360 code, each record
//! with a non-zero first word becomes a junction flow control
//! (0x823FFF88) of that mode.
//!
//! ```text
//! cargo run --release -p m2-assets --example flows -- <vz.wad>
//! ```
//!
//! Prints numbers only: the schema as `field <hash> <type> <offset>`, then
//! `flow <entity> <words..> at <x> <y> <z> junction <metres>`, and a
//! tally of modes and of distances to the nearest junction.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::BufReader;

use m2_assets::layer::{LAYER_TYPE, TEMPLATE_DB_TYPE};
use m2_assets::{BlockContents, Layer, WadArchive};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() -> Result<()> {
    let wad = std::env::args().nth(1).ok_or("usage: flows <vz.wad>")?;
    let mut archive = WadArchive::open(BufReader::new(File::open(wad)?))?;
    let mut flows: Vec<(u32, Vec<u32>, [f32; 3])> = Vec::new();
    let mut junctions: Vec<[f32; 3]> = Vec::new();
    let mut schema_shown = false;
    for block in 0..archive.index().blocks().len() {
        let decoded = archive.read_block(block)?;
        let Ok(contents) = BlockContents::parse(&decoded) else {
            continue;
        };
        for (entry, asset) in contents.iter() {
            if entry.type_hash == TEMPLATE_DB_TYPE {
                let Ok(db) = Layer::parse(asset) else {
                    continue;
                };
                let names = db.names();
                if let Some(c) = db.component("PopulationFlow") {
                    let mut by: BTreeMap<Vec<u32>, Vec<&str>> = BTreeMap::new();
                    for (t, rec) in c.records().unwrap_or_default() {
                        let words = rec
                            .chunks_exact(4)
                            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                            .collect();
                        by.entry(words)
                            .or_default()
                            .push(names.get(&t).copied().unwrap_or("?"));
                    }
                    for (words, ts) in by {
                        let w: Vec<String> = words.iter().map(|w| format!("{w:#x}")).collect();
                        println!(
                            "template flow {} x{}: {}",
                            w.join(" "),
                            ts.len(),
                            ts.join(", ")
                        );
                    }
                }
                continue;
            }
            if entry.type_hash != LAYER_TYPE {
                continue;
            }
            let Ok(layer) = Layer::parse(asset) else {
                continue;
            };
            let at = layer.placements();
            if let Some(c) = layer.component("RoadIntersection") {
                for (e, _) in c.records().unwrap_or_default() {
                    if let Some(p) = at.get(&e) {
                        junctions.push(p.position);
                    }
                }
            }
            let Some(c) = layer.component("PopulationFlow") else {
                continue;
            };
            println!(
                "table count {} data {} record {:#x} version {:#x} flags {:#x} parsed {}",
                c.count,
                c.data.len(),
                c.record_size,
                c.version,
                c.flags,
                c.records().is_some()
            );
            if c.records().is_none() {
                let head: Vec<String> =
                    c.data.iter().take(96).map(|b| format!("{b:02x}")).collect();
                println!("raw {}", head.join(""));
            }
            if !schema_shown {
                // The layer's named enumerations, as printable runs.
                let mut run = String::new();
                let mut runs = Vec::new();
                for &b in layer.enums {
                    if (0x20..0x7f).contains(&b) {
                        run.push(b as char);
                    } else {
                        if run.len() >= 3 {
                            runs.push(std::mem::take(&mut run));
                        }
                        run.clear();
                    }
                }
                println!("enums {}", runs.join(" | "));
                for f in &c.fields {
                    println!(
                        "field {:08x} {:#x} {} {}/{}",
                        f.name_hash, f.ty, f.offset, f.bit_shift, f.bit_width
                    );
                }
                schema_shown = true;
            }
            for (e, rec) in c.records().unwrap_or_default() {
                let words = rec
                    .chunks_exact(4)
                    .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                    .collect();
                let p = at.get(&e).map_or([f32::NAN; 3], |p| p.position);
                flows.push((e, words, p));
            }
        }
    }
    let mut modes: BTreeMap<u32, u32> = BTreeMap::new();
    let mut near: BTreeMap<&str, u32> = BTreeMap::new();
    for (e, words, p) in &flows {
        let d = junctions
            .iter()
            .map(|j| ((j[0] - p[0]).powi(2) + (j[1] - p[1]).powi(2) + (j[2] - p[2]).powi(2)).sqrt())
            .fold(f32::INFINITY, f32::min);
        let w: Vec<String> = words.iter().map(|w| format!("{w:#x}")).collect();
        println!(
            "flow {e:08x} {} at {:.1} {:.1} {:.1} junction {d:.1}",
            w.join(" "),
            p[0],
            p[1],
            p[2]
        );
        *modes
            .entry(words.first().copied().unwrap_or(0))
            .or_default() += 1;
        let band = if d < 40.0 { "within 40 m" } else { "over 40 m" };
        *near.entry(band).or_default() += 1;
    }
    for (m, n) in modes {
        println!("mode {m:#x}: {n}");
    }
    for (b, n) in near {
        println!("{b}: {n}");
    }
    println!("{} flows, {} junctions", flows.len(), junctions.len());
    Ok(())
}
