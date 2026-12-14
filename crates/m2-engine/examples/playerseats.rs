//! Which seats let a player riding in them be hurt: every vehicle
//! template's seats as [`m2_engine::seats::read_vehicles`] reads them,
//! counted by `bIsPlayerVulnerable` ([`m2_engine::seats::shields_player`]),
//! with the vehicles and seats that have it.
//!
//! ```text
//! cargo run --release -p m2-engine --example playerseats -- "<install dir>"
//! ```
//!
//! Prints template and seat names only.

use std::collections::BTreeMap;
use std::path::Path;

use m2_assets::layer::{Layer, TEMPLATE_DB_TYPE};
use m2_engine::Install;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args()
        .nth(1)
        .ok_or("usage: playerseats <install dir>")?;
    let install = Install::find(Path::new(&root))?;
    let mut source = install.open_world()?;
    let index = source.archive().index();
    let db_hash = index
        .assets()
        .iter()
        .find(|a| index.type_hash(a) == TEMPLATE_DB_TYPE)
        .map(|a| a.name_hash)
        .ok_or("no template database")?;
    let data = source.asset(db_hash, TEMPLATE_DB_TYPE)?;
    let db = Layer::parse(&data)?;
    let names = db.names();
    let vehicles = m2_engine::seats::read_vehicles(&db);
    let (mut seats, mut open) = (0usize, 0usize);
    let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (id, v) in &vehicles {
        for s in &v.seats {
            seats += 1;
            if s.flags.player_vulnerable {
                open += 1;
                let vehicle = names.get(id).map_or(format!("{id:#x}"), |n| n.to_string());
                let seat = names
                    .get(&s.name)
                    .map_or(format!("{:#x}", s.name), |n| n.to_string());
                by.entry(vehicle).or_default().push(seat);
            }
        }
    }
    for (vehicle, list) in &by {
        println!("  {vehicle}: {}", list.join(", "));
    }
    println!(
        "vehicles: {}, seats: {seats}, bIsPlayerVulnerable: {open} (in {} vehicles)",
        vehicles.len(),
        by.len()
    );
    Ok(())
}
