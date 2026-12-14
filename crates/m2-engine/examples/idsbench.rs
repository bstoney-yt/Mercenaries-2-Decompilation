//! Times [`Templates::ids`](m2_engine::world::Templates::ids), the
//! template-by-name lookup the game makes for each vehicle every tick,
//! on the installed game's template database, headless:
//!
//! ```text
//! cargo run --release -p m2-engine --example idsbench -- "<install dir>"
//! ```
//!
//! Prints the count of names and microseconds a call for a few names
//! (found and not). Prints numbers only.

use std::path::Path;
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args()
        .nth(1)
        .ok_or("usage: idsbench <install dir>")?;
    let install = m2_engine::Install::find(Path::new(&root))?;
    let mut source = install.open_world()?;
    let index = m2_engine::world::WorldIndex::build(&mut source)?;
    let db = &index.template_db;
    println!("names {}", db.names.len());
    // The first call builds the index: timed on its own.
    let t = Instant::now();
    let first = db.ids("Ka29b").len();
    println!(
        "first call {:.1} us ({first})",
        t.elapsed().as_secs_f64() * 1e6
    );
    for name in ["Ka29b", "UH1 Transport", "ka29B", "no such template"] {
        let t = Instant::now();
        let mut found = 0;
        for _ in 0..1000 {
            found += db.ids(name).len();
        }
        println!(
            "ids({name}): {:.2} us a call ({} found)",
            t.elapsed().as_secs_f64() * 1000.0,
            found / 1000
        );
    }
    Ok(())
}
