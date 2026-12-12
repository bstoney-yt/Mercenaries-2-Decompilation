//! Which layer components link road junctions to each other by entity id,
//! from your own installation: for each component, how many records have
//! a junction entity in their first or second word. Prints numbers and
//! component names only.
//!
//! ```text
//! cargo run --release -p m2-engine --example roadlinks -- "<install dir>"
//! ```

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use m2_assets::layer::LAYER_TYPE;
use m2_assets::{BlockContents, Layer};
use m2_engine::Install;
use m2_engine::world::WorldIndex;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args()
        .nth(1)
        .ok_or("usage: roadlinks <install dir>")?;
    let install = Install::find(Path::new(&root))?;
    let mut source = install.open_world()?;
    let world = WorldIndex::build(&mut source)?;
    let junctions: HashSet<u32> = world.junctions.iter().map(|j| j.entity).collect();
    let roads: HashSet<u32> = world.roads.iter().map(|r| r.entity).collect();
    let index = source.archive().index();
    let blocks: HashSet<usize> = index
        .assets()
        .iter()
        .filter(|a| index.type_hash(a) == LAYER_TYPE)
        .map(|a| usize::from(a.block))
        .collect();
    // name -> (records, with a junction word at 0 or 4, owner is a junction, owner is a road, record size)
    let mut seen: BTreeMap<String, [usize; 5]> = BTreeMap::new();
    for b in blocks {
        let decoded = source.block(b)?;
        for (e, data) in BlockContents::parse(&decoded)?.iter() {
            if e.type_hash != LAYER_TYPE {
                continue;
            }
            let Ok(layer) = Layer::parse(data) else {
                continue;
            };
            for c in &layer.components {
                let Some(records) = c.records() else { continue };
                let s = seen.entry(c.name.to_string()).or_default();
                s[4] = c.record_size as usize;
                for (owner, rec) in records {
                    s[0] += 1;
                    let word = |o: usize| {
                        rec.get(o..o + 4)
                            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                            .unwrap_or(0)
                    };
                    if junctions.contains(&word(0)) || junctions.contains(&word(4)) {
                        s[1] += 1;
                    }
                    s[2] += usize::from(junctions.contains(&owner));
                    s[3] += usize::from(roads.contains(&owner));
                }
            }
        }
    }
    for (name, s) in &seen {
        if s[1] > 0 || s[2] > 0 {
            println!(
                "{name}: {} records (size {}), naming a junction at word 0 or 4: {}, on a junction: {}, on a road: {}",
                s[0], s[4], s[1], s[2], s[3]
            );
        }
    }
    Ok(())
}
