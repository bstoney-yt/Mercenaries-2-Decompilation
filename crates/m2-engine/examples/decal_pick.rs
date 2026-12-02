//! Prints which decal texture each surface word gets from a bullet and
//! from an explosion, through the game's decal tables. Numbers and the
//! port's own surface words only.
use std::path::Path;

use m2_assets::name_hash;
use m2_engine::Install;
use m2_engine::decals::{DECAL_TABLE_TYPE, DecalKeys, DecalTable, texture_for};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args()
        .nth(1)
        .ok_or("usage: decal_pick <install dir>")?;
    let install = Install::find(Path::new(&root))?;
    let mut source = install.open_world()?;
    let (tables, keys): (Vec<u32>, Vec<u32>) = {
        let index = source.archive().index();
        let of = |t: u32| -> Vec<u32> {
            index
                .assets()
                .iter()
                .filter(|a| index.type_hash(a) == t)
                .map(|a| a.name_hash)
                .collect()
        };
        (
            of(DECAL_TABLE_TYPE),
            of(m2_engine::tuning::DAMAGE_TABLE_TYPE),
        )
    };
    let table = tables
        .iter()
        .find_map(|&h| {
            source
                .asset(h, DECAL_TABLE_TYPE)
                .ok()
                .and_then(|d| DecalTable::parse(&d))
        })
        .ok_or("no decal table")?;
    let keys = keys
        .iter()
        .find_map(|&h| {
            source
                .asset(h, m2_engine::tuning::DAMAGE_TABLE_TYPE)
                .ok()
                .and_then(|d| DecalKeys::parse(&d))
                .filter(|k| k.kind == 5)
        })
        .ok_or("no decal keys")?;
    println!("records {}", table.records.len());
    for w in [
        "GENERIC",
        "ASPHALT",
        "BRICK",
        "BRICK_PLASTER",
        "CERAMIC",
        "CONCRETE",
        "WOOD",
        "METAL",
        "ROCK",
        "DIRT",
        "SAND",
        "GRASS",
        "TERRAIN_DIRT",
        "TERRAIN_GRASS",
        "TERRAIN_ROCK",
        "VEGETATION",
        "WATER",
        "NONE",
    ] {
        let s = name_hash(w);
        let t = |d: &str| {
            texture_for(&keys, &table, s, name_hash(d))
                .map_or("-".to_string(), |t| format!("{t:08x}"))
        };
        println!(
            "{w:16} bullet {} rocket {} explosion {}",
            t("Bullet"),
            t("Rocket"),
            t("Explosion")
        );
    }
    Ok(())
}
