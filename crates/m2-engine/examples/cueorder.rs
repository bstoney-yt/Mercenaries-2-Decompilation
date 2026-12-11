//! Tallies how the world's cue table records pick among their variants:
//! short records (one variant) and long ones by their mode byte (0x2e),
//! with how many variants each holds. A check of the bytes
//! `PalCue_PickVariation` (0x82843000) reads, as
//! `m2_assets::voice::Variation` takes them (folded from #1098).
//!
//! ```text
//! cargo run --release -p m2-engine --example cueorder -- "<install dir>"
//! ```
//!
//! Prints counts only.

use std::collections::BTreeMap;
use std::path::Path;

use m2_engine::Install;
use m2_engine::audio::world_cue_tables;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args()
        .nth(1)
        .ok_or("usage: cueorder <install dir>")?;
    let install = Install::find(Path::new(&root))?;
    let mut source = install.open_world()?;
    let tables = world_cue_tables(&mut source);
    // Mode -> (records, variant counts seen).
    let mut by_mode: BTreeMap<String, (usize, BTreeMap<usize, usize>)> = BTreeMap::new();
    for r in tables.iter().flat_map(|t| &t.records) {
        if r.cue == 0 {
            continue;
        }
        let e = by_mode.entry(format!("{:?}", r.variation)).or_default();
        e.0 += 1;
        *e.1.entry(r.variants.len()).or_default() += 1;
    }
    println!("{} tables", tables.len());
    for (mode, (n, sizes)) in by_mode {
        println!("{mode}: {n} records (variants read: {sizes:?})");
    }
    Ok(())
}
