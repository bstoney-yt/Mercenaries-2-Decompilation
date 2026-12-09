//! Surveys the `PopulationDynamicRoad` records in your own installation:
//! each record's words, the entity's place and every other component the
//! entity (and each entity its record names) carries, with that
//! component's record words. From the 360 code, a record whose first word
//! is 2 (`Road`) joins the road manager when its object is added and
//! closes its road when its object goes.
//!
//! ```text
//! cargo run --release -p m2-assets --example dynroads -- <vz.wad>
//! ```
//!
//! Prints numbers, component names and entity names only.

use std::fs::File;
use std::io::BufReader;

use m2_assets::layer::{LAYER_TYPE, TEMPLATE_DB_TYPE};
use m2_assets::{BlockContents, Layer, WadArchive};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn words(rec: &[u8]) -> String {
    rec.chunks_exact(4)
        .map(|b| format!("{:#x}", u32::from_le_bytes([b[0], b[1], b[2], b[3]])))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Every component of `layer` holding a record for `e`.
fn carried(layer: &Layer, e: u32) -> Vec<String> {
    let mut out = Vec::new();
    for c in &layer.components {
        for (id, rec) in c.records().unwrap_or_default() {
            if id == e {
                let w = if rec.len() <= 0x80 {
                    words(rec)
                } else {
                    format!("{} bytes", rec.len())
                };
                out.push(format!("{}[{w}]", c.name));
            }
        }
    }
    out
}

fn main() -> Result<()> {
    let wad = std::env::args().nth(1).ok_or("usage: dynroads <vz.wad>")?;
    let mut archive = WadArchive::open(BufReader::new(File::open(wad)?))?;
    let mut shown = false;
    let mut dynamic: std::collections::HashMap<u32, String> = std::collections::HashMap::new();
    for pass in 0..2 {
        for block in 0..archive.index().blocks().len() {
            let decoded = archive.read_block(block)?;
            let Ok(contents) = BlockContents::parse(&decoded) else {
                continue;
            };
            for (entry, asset) in contents.iter() {
                if entry.type_hash != LAYER_TYPE && entry.type_hash != TEMPLATE_DB_TYPE {
                    continue;
                }
                let Ok(layer) = Layer::parse(asset) else {
                    continue;
                };
                if pass == 1 {
                    if entry.type_hash == LAYER_TYPE {
                        instances(&layer, &dynamic);
                    }
                    continue;
                }
                let Some(c) = layer.component("PopulationDynamicRoad") else {
                    continue;
                };
                let db = entry.type_hash == TEMPLATE_DB_TYPE;
                println!(
                    "table {} count {} record {:#x} version {:#x}",
                    if db { "templates" } else { "layer" },
                    c.count,
                    c.record_size,
                    c.version
                );
                if !shown {
                    for f in &c.fields {
                        println!(
                            "field {:08x} {:#x} {} {}/{}",
                            f.name_hash, f.ty, f.offset, f.bit_shift, f.bit_width
                        );
                    }
                    shown = true;
                }
                let names = layer.names();
                let at = layer.placements();
                for (e, rec) in c.records().unwrap_or_default() {
                    dynamic.insert(e, names.get(&e).copied().unwrap_or("?").to_owned());
                    let p = at.get(&e).map_or([f32::NAN; 3], |p| p.position);
                    println!(
                        "dyn {e:08x} {} [{}] at {:.1} {:.1} {:.1}",
                        names.get(&e).copied().unwrap_or("?"),
                        words(rec),
                        p[0],
                        p[1],
                        p[2]
                    );
                    println!("  has {}", carried(&layer, e).join(" "));
                    for r in rec.chunks_exact(4).skip(1) {
                        let r = u32::from_le_bytes([r[0], r[1], r[2], r[3]]);
                        if r != 0 {
                            println!(
                                "  ref {r:08x} {} at {:?} has {}",
                                names.get(&r).copied().unwrap_or("?"),
                                at.get(&r).map(|p| p.position),
                                carried(&layer, r).join(" ")
                            );
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

/// The placed instances in `layer` of the dynamic-road templates, with
/// their own records, and the layer's junctions naming them.
fn instances(layer: &Layer, dynamic: &std::collections::HashMap<u32, String>) {
    let at = layer.placements();
    let names = layer.names();
    let mut mine: Vec<(u32, &m2_assets::layer::Placement)> = at
        .iter()
        .filter(|(_, p)| dynamic.contains_key(&p.parent))
        .map(|(e, p)| (*e, p))
        .collect();
    mine.sort_by_key(|(e, _)| *e);
    for (e, p) in &mine {
        println!(
            "inst {e:08x} {} of {} at {:.1} {:.1} {:.1} rot {:?}",
            names.get(e).copied().unwrap_or("?"),
            dynamic[&p.parent],
            p.position[0],
            p.position[1],
            p.position[2],
            p.rotation
        );
        println!("  has {}", carried(layer, *e).join(" "));
    }
    if mine.is_empty() {
        return;
    }
    // Records of other entities that name an instance in any word.
    let ids: std::collections::HashSet<u32> = mine.iter().map(|(e, _)| *e).collect();
    for c in &layer.components {
        for (id, rec) in c.records().unwrap_or_default() {
            let hit = rec
                .chunks_exact(4)
                .any(|b| ids.contains(&u32::from_le_bytes([b[0], b[1], b[2], b[3]])));
            if hit {
                println!(
                    "  named by {} of {id:08x} {} [{}]",
                    c.name,
                    names.get(&id).copied().unwrap_or("?"),
                    if rec.len() <= 0x80 {
                        words(rec)
                    } else {
                        format!("{} bytes", rec.len())
                    }
                );
            }
        }
    }
}
