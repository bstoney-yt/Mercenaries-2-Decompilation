//! Measures each gun's round damage over range as the alpha reads it
//! ([`m2_engine::weapons::Ammo::damage_at`]): `Damage`, `DamageMinimum`,
//! the dropoff start, stop and rate, then the damage at 10, 30, 60 and
//! 100 m, and the player's (times `HeroMultiplier`).
//!
//! ```text
//! cargo run --release -p m2-engine --example rounddrop -- "<install dir>"
//! ```
//!
//! Prints numbers and template names only.

use std::path::Path;

use m2_assets::layer::{Layer, TEMPLATE_DB_TYPE};
use m2_engine::Install;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let Some(root) = std::env::args().nth(1) else {
        eprintln!("usage: rounddrop <install dir>");
        std::process::exit(2);
    };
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
    let arms = m2_engine::weapons::read(&db);
    let mut guns: Vec<_> = arms
        .weapons
        .values()
        .filter(|w| w.ammo.damage > 0.0)
        .collect();
    guns.sort_by(|a, b| a.name.cmp(&b.name));
    println!("gun | damage min start stop dropoff hero | at 10 30 60 100 m | hers at 30");
    for w in guns {
        let a = &w.ammo;
        let at = [10.0, 30.0, 60.0, 100.0].map(|d| a.damage_at(d));
        println!(
            "{} | {} {} {} {} {} {} | {:.2} {:.2} {:.2} {:.2} | {:.2}",
            w.name,
            a.damage,
            a.damage_min,
            a.falloff.0,
            a.falloff.1,
            a.dropoff,
            a.hero,
            at[0],
            at[1],
            at[2],
            at[3],
            at[1] * a.hero
        );
    }
    Ok(())
}
