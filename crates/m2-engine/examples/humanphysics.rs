//! Checks the `_HumanPhysics` record the port reads
//! ([`m2_engine::on_foot::HUMAN_PHYSICS`]) against the template
//! database's own: each of the 33 names must hash to a field of the
//! component at offset 4 x its index, and the component must have no
//! other field. Then reads every template's record
//! ([`m2_engine::tuning::human_physics`]) and prints, per field, how
//! many templates differ from the default and the values they take.
//!
//! `cargo run --release -p m2-engine --example humanphysics -- <install>`
//!
//! Prints names, hashes and numbers only.

use std::collections::BTreeMap;
use std::path::Path;

use m2_assets::layer::{Layer, TEMPLATE_DB_TYPE};
use m2_assets::name_hash;
use m2_engine::Install;
use m2_engine::on_foot::{HUMAN_PHYSICS, HumanPhysics};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args()
        .nth(1)
        .ok_or("usage: humanphysics <install>")?;
    let install = Install::find(Path::new(&root))?;
    let mut source = install.open_world()?;
    let db_hash = {
        let index = source.archive().index();
        index
            .assets()
            .iter()
            .find(|a| index.type_hash(a) == TEMPLATE_DB_TYPE)
            .map(|a| a.name_hash)
            .ok_or("no template database")?
    };
    let data = source.asset(db_hash, TEMPLATE_DB_TYPE)?;
    let db = Layer::parse(&data)?;
    let c = db.component("_HumanPhysics").ok_or("no _HumanPhysics")?;
    let mut ok = c.fields.len() == HUMAN_PHYSICS.len();
    println!(
        "_HumanPhysics: {} fields in the database, {} in the port",
        c.fields.len(),
        HUMAN_PHYSICS.len()
    );
    for (i, (name, default)) in HUMAN_PHYSICS.iter().enumerate() {
        let h = name_hash(name);
        let at = c.fields.iter().find(|f| f.name_hash == h).map(|f| f.offset);
        let right = at == Some(4 * i as u16);
        ok &= right;
        println!(
            "  +{:#04x} {name:<26} default {default:>8} {}",
            4 * i,
            match at {
                Some(_) if right => "found there".to_string(),
                Some(o) => format!("FOUND AT {o:#x}"),
                None => "NOT FOUND".to_string(),
            }
        );
    }
    let records = m2_engine::tuning::human_physics(&db);
    println!("{} templates have the record", records.len());
    let base = HumanPhysics::default();
    for (i, (name, default)) in HUMAN_PHYSICS.iter().enumerate() {
        let mut values: BTreeMap<u32, usize> = BTreeMap::new();
        for p in records.values() {
            if p.values[i] != base.values[i] {
                *values.entry(p.values[i].to_bits()).or_default() += 1;
            }
        }
        if !values.is_empty() {
            let list: Vec<String> = values
                .iter()
                .map(|(v, n)| format!("{} x{n}", f32::from_bits(*v)))
                .collect();
            println!("  {name:<26} (default {default}): {}", list.join(", "));
        }
    }
    println!("record layout: {}", if ok { "PASS" } else { "FAIL" });
    Ok(())
}
