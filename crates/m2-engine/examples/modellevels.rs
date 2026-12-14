//! What each model of the world archive holds at each of the 360's quality
//! levels ([`m2_engine::AssetSource::model_at`]): per level, how many models
//! parse, how many are complete, the finest LOD every segment of which has
//! its geometry, and the streamed geometry's bytes against the whole
//! model's.
//!
//! ```text
//! cargo run --release -p m2-engine --example modellevels -- "<install dir>"
//! ```
//!
//! Prints counts only.

use std::collections::BTreeMap;
use std::path::Path;

use m2_assets::model::MODEL_TYPE;
use m2_engine::Install;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args()
        .nth(1)
        .ok_or("usage: modellevels <install dir>")?;
    let install = Install::find(Path::new(&root))?;
    let mut source = install.open_world()?;
    let index = source.archive().index();
    let mut hashes: Vec<u32> = index
        .assets()
        .iter()
        .filter(|a| index.type_hash(a) == MODEL_TYPE)
        .map(|a| a.name_hash)
        .collect();
    hashes.sort_unstable();
    hashes.dedup();
    // Per level: parsed, complete, bytes of streamed geometry, and the
    // finest drawable LOD's count (by LOD number; `u32::MAX` for none).
    let mut parsed = [0usize; 4];
    let mut complete = [0usize; 4];
    let mut bytes = [0usize; 4];
    let mut finest: [BTreeMap<u32, usize>; 4] = Default::default();
    // Models whose finest drawable LOD at level 3 is coarser than at 0.
    let mut coarser = 0usize;
    for &h in &hashes {
        let mut best = [u32::MAX; 4];
        for level in 0..4u8 {
            let l = usize::from(level);
            let Ok(data) = source.model_at(h, level) else {
                continue;
            };
            let Ok(m) = data.parse() else {
                continue;
            };
            parsed[l] += 1;
            if m.is_complete() {
                complete[l] += 1;
            }
            bytes[l] += data.chunks.iter().map(Vec::len).sum::<usize>();
            let lods = m.info.lod_count.max(1);
            best[l] = (0..lods)
                .find(|&n| m.lod(n).next().is_some() && m.has_lod(n))
                .unwrap_or(u32::MAX);
            *finest[l].entry(best[l]).or_default() += 1;
        }
        if best[3] > best[0] {
            coarser += 1;
        }
    }
    println!("models {}", hashes.len());
    for l in 0..4 {
        println!(
            "level {l}: parsed {}, complete {}, streamed geometry {:.1} MB ({:.0}% of level 0), finest drawable LOD {:?}",
            parsed[l],
            complete[l],
            bytes[l] as f64 / 1e6,
            100.0 * bytes[l] as f64 / bytes[0].max(1) as f64,
            finest[l]
        );
    }
    println!("models drawn coarser at level 3 than at level 0: {coarser}");
    Ok(())
}
