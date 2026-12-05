//! Which spawners stand in a model of their own: the placed objects (island
//! and state layers) whose entity also spawns people
//! (`PopulationSimpleSpawner`), such as an outpost's guard tower and the
//! defender on it, by template.
//!
//! ```text
//! cargo run --release -p m2-engine --example spawnerprops -- <install>
//! ```
//!
//! Prints a count per template and the total.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use m2_engine::Install;
use m2_engine::world::WorldIndex;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args()
        .nth(1)
        .ok_or("usage: spawnerprops <install>")?;
    let install = Install::find(Path::new(&root))?;
    let mut source = install.open_world()?;
    let world = WorldIndex::build(&mut source)?;
    let spawners: HashSet<u32> = world.spawns.iter().map(|s| s.entity).collect();
    let mut by: BTreeMap<String, (u32, u32)> = BTreeMap::new();
    let name = |t: u32| {
        world
            .template_db
            .by_id(t)
            .map_or(format!("{t:#x}"), |(n, _)| n.to_owned())
    };
    for o in &world.objects {
        if spawners.contains(&o.entity) {
            by.entry(name(o.template)).or_default().0 += 1;
        }
    }
    for o in world.state_objects.values() {
        if spawners.contains(&o.entity) {
            by.entry(name(o.template)).or_default().1 += 1;
        }
    }
    let (mut island, mut state) = (0, 0);
    for (t, (i, s)) in &by {
        println!("{t}: island {i}, state {s}");
        island += i;
        state += s;
    }
    println!(
        "spawners standing in a model: island {island}, state {state} ({} spawners)",
        spawners.len()
    );
    Ok(())
}
