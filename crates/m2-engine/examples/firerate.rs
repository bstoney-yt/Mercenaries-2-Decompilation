//! Measures the shots each automatic gun fires in 10 s with the trigger
//! held, at 30 and 60 fps: by the 360's carried cooldown
//! ([`m2_engine::weapons::gun_shots`]), and by the alpha's earlier wait
//! (at most one shot a frame, the wait set to the gap), from each gun's
//! `RateOfFire`, with an unlimited clip.
//!
//! ```text
//! cargo run --release -p m2-engine --example firerate -- "<install dir>"
//! ```
//!
//! Prints numbers and template names only.

use std::path::Path;

use m2_assets::layer::{Layer, TEMPLATE_DB_TYPE};
use m2_engine::Install;
use m2_engine::weapons::{gun_cool, gun_shots};

fn carried(gap: f32, fps: f32) -> usize {
    let (dt, mut left, mut n) = (1.0 / fps, 0.0f32, 0usize);
    for i in 0..(10.0 * fps).round() as usize {
        left = gun_cool(left, dt, true);
        n += gun_shots(&mut left, gap, u32::MAX, i == 0, true).len();
    }
    n
}

fn capped(gap: f32, fps: f32) -> usize {
    let (dt, mut wait, mut n) = (1.0 / fps, 0.0f32, 0usize);
    for _ in 0..(10.0 * fps).round() as usize {
        wait -= dt;
        if wait <= 0.0 {
            n += 1;
            wait = gap;
        }
    }
    n
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let Some(root) = std::env::args().nth(1) else {
        eprintln!("usage: firerate <install dir>");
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
    let mut guns: Vec<_> = arms.weapons.values().filter(|w| !w.semi).collect();
    guns.sort_by(|a, b| a.name.cmp(&b.name));
    println!("gun | rate/min | in 10 s: 360 at 30, 60 fps | before at 30, 60 fps");
    for w in guns {
        let gap = w.gap();
        println!(
            "{} | {} | {} {} | {} {}",
            w.name,
            w.rate_of_fire,
            carried(gap, 30.0),
            carried(gap, 60.0),
            capped(gap, 30.0),
            capped(gap, 60.0)
        );
    }
    Ok(())
}
