//! Tallies how the world's cue table records pick among their variants:
//! short records (one variant), and long ones by their mode byte (0x2e)
//! and whether their count byte (0x2d) matches the variants read from
//! 0x68 on. A check that the bytes `PalCue_PickVariation` (0x82843000)
//! reads sit where `m2_assets::voice::Record::variation` takes them.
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
    let mut short = (0usize, BTreeMap::<usize, usize>::new());
    // (mode, count byte matches) -> (records, variants counts seen).
    let mut long: BTreeMap<(u8, bool), (usize, BTreeMap<usize, usize>)> = BTreeMap::new();
    for r in tables.iter().flat_map(|t| &t.records) {
        if r.cue == 0 {
            continue;
        }
        match r.variation {
            None => {
                short.0 += 1;
                *short.1.entry(r.variants.len()).or_default() += 1;
            }
            Some((count, mode)) => {
                let e = long
                    .entry((mode, usize::from(count) == r.variants.len()))
                    .or_default();
                e.0 += 1;
                *e.1.entry(r.variants.len()).or_default() += 1;
            }
        }
    }
    println!(
        "{} tables; short records {} (variants read: {:?})",
        tables.len(),
        short.0,
        short.1
    );
    for ((mode, matches), (n, sizes)) in long {
        println!(
            "long, mode {mode}, count byte matches {matches}: {n} records (variants read: {sizes:?})"
        );
    }
    Ok(())
}
