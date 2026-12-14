//! Surveys the clip tables' `MinTimeScale` and `MaxTimeScale` (GAPS A2):
//! how many rows set limits, which limits, and how often a clip listed
//! in several rows gets different limits by row, which is where the
//! alpha's first-row lookup ([`table::clip_time_scales`]) can differ
//! from the row the 360's pick reads (82801508).
//!
//! ```text
//! cargo run --release -p m2-engine --example timescales -- "<install dir>"
//! ```
//!
//! Prints counts, hashes and numbers only.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use m2_assets::animation_table::{self as table, AnimationTable};
use m2_engine::Install;

/// A clip's rows and their `(min, max)` limits.
type RowLimits = Vec<(usize, (f32, f32))>;

fn survey(name: &str, t: &AnimationTable) {
    let Some(list) = t.column(table::ANIMATION) else {
        println!("{name}: no Animation column");
        return;
    };
    let handle = t.column(table::HANDLE);
    let mut by_limits: BTreeMap<(u32, u32), usize> = BTreeMap::new();
    let mut limited = 0;
    // Each clip's limits by row: (row, limits).
    let mut per_clip: HashMap<u32, RowLimits> = HashMap::new();
    for row in 1..t.rows() {
        let Some((min, max)) = table::time_scales(t, row) else {
            println!("{name}: no time-scale columns");
            return;
        };
        if min > 0.0 {
            limited += 1;
            *by_limits.entry((min.to_bits(), max.to_bits())).or_default() += 1;
        }
        for &c in t.list(row, list) {
            per_clip.entry(c).or_default().push((row, (min, max)));
        }
    }
    println!(
        "{name}: {} rows, {limited} with limits, {} clips listed",
        t.rows() - 1,
        per_clip.len()
    );
    for ((min, max), n) in &by_limits {
        let (min, max) = (f32::from_bits(*min), f32::from_bits(*max));
        println!("  limits {min:.3} .. {max:.3}: {n} rows");
    }
    let limits_of = |(min, max): (f32, f32)| {
        if min > 0.0 {
            format!("{min:.2}..{max:.2}")
        } else {
            "none".to_owned()
        }
    };
    let mut mixed: Vec<(&u32, &RowLimits)> = per_clip
        .iter()
        .filter(|(_, rows)| {
            let first = rows[0].1;
            rows.iter().any(|&(_, l)| limits_of(l) != limits_of(first))
        })
        .collect();
    mixed.sort_by_key(|(c, _)| **c);
    println!(
        "  {} clips are listed in rows with different limits",
        mixed.len()
    );
    for (clip, rows) in mixed.iter().take(40) {
        let rows: Vec<String> = rows
            .iter()
            .map(|&(r, l)| {
                let h = handle
                    .and_then(|h| t.cell(r, h))
                    .map_or("?".to_owned(), |h| format!("{h:08x}"));
                format!("{r}/{h}:{}", limits_of(l))
            })
            .collect();
        println!("  {clip:08x}: {}", rows.join(" "));
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args()
        .nth(1)
        .ok_or("usage: timescales <install dir>")?;
    let install = Install::find(Path::new(&root))?;
    let mut source = install.open_world()?;
    for (name, hash) in [
        ("on foot", table::CHARACTER_ANIMATIONS),
        ("vehicles", table::VEHICLE_ANIMATIONS),
    ] {
        match source
            .asset(hash, table::ANIMATION_TABLE_TYPE)
            .map_err(|e| e.to_string())
            .and_then(|a| AnimationTable::parse(&a).map_err(|e| e.to_string()))
        {
            Ok(t) => survey(name, &t),
            Err(e) => println!("{name}: {e}"),
        }
    }
    Ok(())
}
