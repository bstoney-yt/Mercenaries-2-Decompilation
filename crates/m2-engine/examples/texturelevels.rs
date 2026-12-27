//! What each texture of the world archive holds at each of the 360's
//! quality levels ([`m2_engine::AssetSource::texture_at`]): per level, the
//! mip bytes (as stored, every tier from the level on plus the resident
//! mips) against the whole texture's, and how many textures decode at
//! that level with the largest mip their tiers say they should have (a
//! check that each tier sits in the texture's block of its level).
//!
//! ```text
//! cargo run --release -p m2-engine --example texturelevels -- "<install dir>" [--check N]
//! ```
//!
//! `--check N` decodes every Nth texture at each level (default 25).
//! Prints counts and megabytes only.

use std::path::Path;

use m2_assets::texture::Texture;
use m2_engine::Install;
use m2_engine::assets::TEXTURE_TYPE;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = args
        .first()
        .ok_or("usage: texturelevels <install dir> [--check N]")?;
    let every: usize = args
        .iter()
        .position(|a| a == "--check")
        .and_then(|i| args.get(i + 1))
        .and_then(|n| n.parse().ok())
        .unwrap_or(25)
        .max(1);
    let install = Install::find(Path::new(root))?;
    let mut source = install.open_world()?;
    let index = source.archive().index();
    let mut hashes: Vec<u32> = index
        .assets()
        .iter()
        .filter(|a| index.type_hash(a) == TEXTURE_TYPE)
        .map(|a| a.name_hash)
        .collect();
    hashes.sort_unstable();
    hashes.dedup();
    let mut bytes = [0u64; 4];
    let mut streamed = 0usize;
    let mut checked = [0usize; 4];
    let mut right = [0usize; 4];
    for (k, &h) in hashes.iter().enumerate() {
        let Ok(base) = source.asset(h, TEXTURE_TYPE) else {
            continue;
        };
        let Ok(tex) = Texture::parse(&base) else {
            continue;
        };
        let info = &tex.info;
        if !info.is_resident() {
            streamed += 1;
        }
        for (level, b) in bytes.iter_mut().enumerate() {
            *b += (level..3).map(|t| info.tier_len(t)).sum::<u64>() + info.tier_len(3);
        }
        if k % every != 0 || info.is_resident() {
            continue;
        }
        for level in 0..4u8 {
            // One colour stands in for its mips there.
            if tex.solid_at(usize::from(level)).is_some() {
                continue;
            }
            // The largest mip held at the level: the first in its tiers.
            let first = (usize::from(level)..4)
                .filter_map(|t| info.tier_masks.get(t).copied())
                .find(|&m| m != 0)
                .map(|m| m.trailing_zeros());
            let Some(first) = first else {
                continue;
            };
            let want = (u32::from(info.width) >> first).max(1);
            checked[usize::from(level)] += 1;
            if let Ok(t) = source.texture_at(h, u32::MAX, level)
                && t.width == want
            {
                right[usize::from(level)] += 1;
            }
        }
    }
    println!("textures {} ({streamed} with streamed tiers)", hashes.len());
    for l in 0..4 {
        println!(
            "level {l}: {:.1} MB ({:.0}% of level 0); decoded with its tiers' largest mip: {} of {} checked",
            bytes[l] as f64 / 1e6,
            100.0 * bytes[l] as f64 / bytes[0].max(1) as f64,
            right[l],
            checked[l]
        );
    }
    Ok(())
}
