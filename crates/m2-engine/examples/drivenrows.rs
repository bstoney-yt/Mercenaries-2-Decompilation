//! Reads the stance and action table's `Driven` column (record +0x2C;
//! [`m2_assets::animation_table::action_driven`]) and counts its rows by
//! value: the locomotion page has 654 `true`, 33 `gravity` and the rest
//! none. Then prints what a few named actions get, as the port asks.
//!
//! `cargo run --release -p m2-engine --example drivenrows -- <install>`
//!
//! Prints names, hashes and numbers only.

use std::collections::BTreeMap;
use std::path::Path;

use m2_assets::animation_table::{
    ACTIONS, ANIMATION_TABLE_TYPE, AnimationTable, DRIVEN_GRAVITY, DRIVEN_TRUE, action_driven,
};
use m2_engine::Install;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args()
        .nth(1)
        .ok_or("usage: drivenrows <install>")?;
    let install = Install::find(Path::new(&root))?;
    let mut source = install.open_world()?;
    let table = AnimationTable::parse(&source.asset(ACTIONS, ANIMATION_TABLE_TYPE)?)?;
    let col = table.column("Driven").ok_or("no Driven column")?;
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for r in 0..table.rows() {
        let what = match table.cell(r, col) {
            Some(DRIVEN_TRUE) => "true",
            Some(DRIVEN_GRAVITY) => "gravity",
            _ => "none",
        };
        *counts.entry(what).or_default() += 1;
    }
    println!("{} rows: {counts:?}", table.rows());
    let ok = counts.get("true") == Some(&654) && counts.get("gravity") == Some(&33);
    for (stance, action) in [
        ("Carrying", "Pickup"),
        ("Carrying", "Drop"),
        ("Upright", "StaggerLong"),
        ("Upright", "VaultForwardLow"),
        ("Upright", "DiveLeft"),
        ("Upright", "Idle"),
        ("Upright", "JumpTakeoffMoving"),
        ("KnockedDown", "Getup"),
    ] {
        println!(
            "  {stance} {action}: {:?}",
            action_driven(&table, stance, action)
        );
    }
    println!("driven rows: {}", if ok { "PASS" } else { "FAIL" });
    Ok(())
}
