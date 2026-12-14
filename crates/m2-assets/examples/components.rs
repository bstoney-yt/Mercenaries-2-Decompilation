//! Tallies the component tables of every entity layer and the template
//! database in your own installation: for each component name, the
//! schema version and flags its `info` carries, the record size its
//! schema gives, and how many tables and records use it; and the `CHDR`
//! words of each kind of container.
//!
//! ```text
//! cargo run --release -p m2-assets --example components -- <vz.wad> [more wads]
//! ```
//!
//! Prints names, versions and counts only, as tab-separated lines:
//! `comp <name> <version> <flags> <record size> <tables> <records>` and
//! `chdr <layer|templates> <word 0> <word 1> <containers>`.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::BufReader;

use m2_assets::layer::{LAYER_TYPE, TEMPLATE_DB_TYPE};
use m2_assets::{BlockContents, Layer, WadArchive};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() -> Result<()> {
    let wads: Vec<String> = std::env::args().skip(1).collect();
    if wads.is_empty() {
        return Err("usage: components <vz.wad> [more wads]".into());
    }
    // (name, version, flags, record size) -> (tables, records)
    let mut comps: BTreeMap<(String, u32, u32, u32), (u32, u64)> = BTreeMap::new();
    let mut chdr: BTreeMap<(&str, u32, u32), u32> = BTreeMap::new();
    for wad in &wads {
        let mut archive = WadArchive::open(BufReader::new(File::open(wad)?))?;
        for block in 0..archive.index().blocks().len() {
            let decoded = archive.read_block(block)?;
            let Ok(contents) = BlockContents::parse(&decoded) else {
                continue;
            };
            for (entry, asset) in contents.iter() {
                let kind = match entry.type_hash {
                    LAYER_TYPE => "layer",
                    TEMPLATE_DB_TYPE => "templates",
                    _ => continue,
                };
                let Ok(layer) = Layer::parse(asset) else {
                    continue;
                };
                *chdr
                    .entry((kind, layer.header[0], layer.header[1]))
                    .or_default() += 1;
                for c in &layer.components {
                    let e = comps
                        .entry((c.name.to_owned(), c.version, c.flags, c.record_size))
                        .or_default();
                    e.0 += 1;
                    e.1 += u64::from(c.count);
                }
            }
        }
    }
    for ((kind, w0, w1), n) in chdr {
        println!("chdr\t{kind}\t{w0:#010x}\t{w1:#x}\t{n}");
    }
    for ((name, version, flags, size), (tables, records)) in comps {
        println!("comp\t{name}\t{version:#x}\t{flags:#x}\t{size:#x}\t{tables}\t{records}");
    }
    Ok(())
}
