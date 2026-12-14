//! Each archive's block read priorities ([`m2_assets::wad::Block::priority`])
//! against the `_P###` and `_Q#` in the blocks' paths, and the order the
//! 360's resource manager would read every block of the world archive's
//! first 300 models in ([`m2_engine::streaming::read_order`]).
//!
//! ```text
//! cargo run --release -p m2-engine --example readorder -- "<install dir>"
//! ```
//!
//! Prints counts only.

use std::collections::BTreeMap;
use std::path::Path;

use m2_assets::model::MODEL_TYPE;
use m2_assets::wad::{NO_BLOCK, WadArchive};
use m2_engine::Install;
use m2_engine::streaming::{PendingRead, read_order};

/// The number after `tag` in a block's path (`_P003` gives 3).
fn tagged(path: &str, tag: &str) -> Option<u32> {
    let at = path.rfind(tag)? + tag.len();
    let digits: String = path[at..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args()
        .nth(1)
        .ok_or("usage: readorder <install dir>")?;
    let install = Install::find(Path::new(&root))?;
    for wad in [
        "vz.wad",
        "vz-patch.wad",
        "shell.wad",
        "English.wad",
        "Loading.wad",
    ] {
        let Ok(file) = std::fs::File::open(install.data.join(wad)) else {
            continue;
        };
        let archive = WadArchive::open(std::io::BufReader::new(file))?;
        let blocks = archive.index().blocks();
        let (mut same_p, mut p_is_3_less_q, mut tagged_n) = (0, 0, 0);
        let mut by: BTreeMap<(u8, Option<u32>), usize> = BTreeMap::new();
        for b in blocks {
            let p = b.priority();
            let (pp, q) = (tagged(&b.path, "_P"), tagged(&b.path, "_Q"));
            *by.entry((p, q)).or_default() += 1;
            if let Some(pp) = pp {
                tagged_n += 1;
                same_p += usize::from(pp == u32::from(p));
            }
            if let Some(q) = q {
                p_is_3_less_q += usize::from(u32::from(p) + q == 3);
            }
        }
        println!(
            "{wad}: {} blocks; path has _P {tagged_n}, priority = _P {same_p}, priority = 3 - _Q {p_is_3_less_q}; (priority, Q) {by:?}",
            blocks.len()
        );
    }

    // The 360's order for every block of the first 300 models, asked for
    // in model order, coarse level first.
    let source = install.open_world()?;
    let index = source.archive().index();
    let blocks = index.blocks();
    let mut pending = Vec::new();
    for a in index
        .assets()
        .iter()
        .filter(|a| index.type_hash(a) == MODEL_TYPE)
        .take(300)
    {
        for (level, b) in a.alt_blocks.iter().copied().chain([a.block]).enumerate() {
            if b != NO_BLOCK && !pending.iter().any(|r: &PendingRead| r.block == b) {
                pending.push(PendingRead {
                    priority: blocks[usize::from(b)].priority(),
                    level: level as u8,
                    block: b,
                });
            }
        }
    }
    let order = read_order(&pending);
    let priorities: Vec<u8> = order.iter().map(|&i| pending[i].priority).collect();
    let rises = priorities.windows(2).filter(|w| w[1] < w[0]).count();
    let mut runs: Vec<(u8, usize)> = Vec::new();
    for &p in &priorities {
        match runs.last_mut() {
            Some((q, n)) if *q == p => *n += 1,
            _ => runs.push((p, 1)),
        }
    }
    let backward = order
        .windows(2)
        .filter(|w| {
            let (a, b) = (pending[w[0]], pending[w[1]]);
            a.priority == b.priority && b.block < a.block
        })
        .count();
    println!(
        "300 models' {} blocks: priority runs {runs:?}; a finer read before a coarser {rises} times; within a priority, back through the archive {backward} times",
        pending.len()
    );
    Ok(())
}
