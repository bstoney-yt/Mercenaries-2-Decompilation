//! Lists the stance and action table's layered rows: those whose
//! `ActionMask` is not `FullBody` ([`m2_engine::partition`]), with their
//! stance, action, aim state, `LocomotionMask` and `Driven` cells, and
//! counts the rows by each mask.
//!
//! `cargo run --release -p m2-engine --example layeredrows -- <install> [words.txt]`
//!
//! Hashes are shown by name where `words.txt` (one candidate name a line)
//! holds a word that hashes to them. Prints names, hashes and numbers only.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use m2_assets::animation_table::{ACTIONS, ANIMATION_TABLE_TYPE, AnimationTable};
use m2_engine::Install;
use m2_engine::partition::FULL_BODY;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let root = args
        .next()
        .ok_or("usage: layeredrows <install> [words.txt]")?;
    let mut names: HashMap<u32, String> = HashMap::new();
    for w in [
        "FullBody",
        "UpperBody",
        "LowerBody",
        "None",
        "true",
        "gravity",
        "*",
    ] {
        names.insert(m2_assets::name_hash(w), w.to_owned());
    }
    if let Some(words) = args.next() {
        for w in std::fs::read_to_string(words)?.lines() {
            let w = w.trim();
            if !w.is_empty() {
                names
                    .entry(m2_assets::name_hash(w))
                    .or_insert_with(|| w.to_owned());
            }
        }
    }
    let name = |h: Option<u32>| match h {
        None => "-".to_owned(),
        Some(h) => names.get(&h).cloned().unwrap_or_else(|| format!("{h:08x}")),
    };
    let install = Install::find(Path::new(&root))?;
    let mut source = install.open_world()?;
    let table = AnimationTable::parse(&source.asset(ACTIONS, ANIMATION_TABLE_TYPE)?)?;
    let col = |c: &str| table.column(c).ok_or(format!("no {c} column"));
    let (stance, action, aim) = (col("Stance")?, col("Action")?, col("AimState")?);
    let (am, lm, driven) = (col("ActionMask")?, col("LocomotionMask")?, col("Driven")?);
    let mut by_mask: BTreeMap<(String, String), usize> = BTreeMap::new();
    for r in 0..table.rows() {
        let (a, l) = (table.cell(r, am), table.cell(r, lm));
        *by_mask.entry((name(a), name(l))).or_default() += 1;
        if a.is_none_or(|a| a == FULL_BODY) {
            continue;
        }
        println!(
            "row {r}: {} {} aim {} | action {} locomotion {} driven {}",
            name(table.cell(r, stance)),
            name(table.cell(r, action)),
            name(table.cell(r, aim)),
            name(a),
            name(l),
            name(table.cell(r, driven)),
        );
    }
    println!("{} rows by (ActionMask, LocomotionMask):", table.rows());
    for ((a, l), n) in by_mask {
        println!("  {a} / {l}: {n}");
    }
    Ok(())
}
