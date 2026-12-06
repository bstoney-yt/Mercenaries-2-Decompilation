//! The wake radius of every placed entity the scripts can see, as the 360
//! gives it (1.2 x its template's `HibernationControl` `Distance`, 100
//! without one), against the 155 m the port used for every object before.
//!
//! ```text
//! cargo run --release -p m2-game --example hibernation -- <vz.wad>
//! ```
//!
//! Prints counts only.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::BufReader;

use m2_assets::WadArchive;
use m2_engine::population::{HIBERNATION_DEFAULT, HIBERNATION_WAKE};
use m2_game::mission::GameData;

const BEFORE: f32 = 155.0;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args()
        .nth(1)
        .ok_or("usage: hibernation <vz.wad>")?;
    let mut wad = WadArchive::open(BufReader::new(File::open(path)?))?;
    let data = GameData::read(&mut wad)?;
    let (mut n, mut templated, mut with_data) = (0usize, 0usize, 0usize);
    let (mut nearer, mut farther) = (0usize, 0usize);
    let mut radii: BTreeMap<u32, usize> = BTreeMap::new();
    for e in data.layers.values().flatten() {
        n += 1;
        let distance = match &e.template {
            Some(t) => {
                templated += 1;
                match data.template_hibernation.get(&t.to_ascii_lowercase()) {
                    Some(&d) => {
                        with_data += 1;
                        f32::from(d)
                    }
                    None => HIBERNATION_DEFAULT,
                }
            }
            None => HIBERNATION_DEFAULT,
        };
        let r = distance * HIBERNATION_WAKE;
        *radii.entry(r.round() as u32).or_default() += 1;
        if r < BEFORE {
            nearer += 1;
        } else if r > BEFORE {
            farther += 1;
        }
    }
    println!(
        "templates with HibernationControl {}; entities {n}, with a template {templated}, whose template has a Distance {with_data}",
        data.template_hibernation.len()
    );
    println!(
        "wake radius against 155 m: nearer {nearer}, farther {farther}, same {}",
        n - nearer - farther
    );
    let mut common: Vec<_> = radii.into_iter().collect();
    common.sort_by_key(|&(_, c)| std::cmp::Reverse(c));
    common.truncate(10);
    println!("commonest wake radii (m, entities): {common:?}");
    Ok(())
}
