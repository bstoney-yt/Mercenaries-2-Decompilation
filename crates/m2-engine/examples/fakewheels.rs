//! Tallies the world's `BoneCtrlFakeWheel` records
//! ([`m2_engine::fake_wheel`]): how many templates have them, how many each,
//! and their radius, suspension length and `MaxExpansionSpeed` values, and
//! how often the start, suspension and wheel bones are the same.
//!
//! ```text
//! cargo run --release -p m2-engine --example fakewheels -- "<install dir>"
//! ```
//!
//! Prints names and numbers only.

use std::collections::BTreeMap;
use std::path::Path;

use m2_assets::layer::{Layer, TEMPLATE_DB_TYPE};
use m2_engine::Install;
use m2_engine::fake_wheel;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args()
        .nth(1)
        .ok_or("usage: fakewheels <install dir>")?;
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
    let all = fake_wheel::read(&db);
    let records: usize = all.values().map(Vec::len).sum();
    println!("{} templates, {records} records", all.len());
    let mut per = BTreeMap::<usize, usize>::new();
    let mut values = BTreeMap::<String, usize>::new();
    let (mut same_start, mut same_wheel) = (0, 0);
    for wheels in all.values() {
        *per.entry(wheels.len()).or_default() += 1;
        for w in wheels {
            *values
                .entry(format!(
                    "radius {:.3} length {:.3} speed {:.3}",
                    w.radius, w.length, w.max_expansion_speed
                ))
                .or_default() += 1;
            same_start += usize::from(w.start == w.suspension);
            same_wheel += usize::from(w.suspension == w.wheel);
        }
    }
    println!("records per template: {per:?}");
    println!("start = suspension bone: {same_start}; suspension = wheel bone: {same_wheel}");
    for (v, n) in values {
        println!("  {n:4} x {v}");
    }
    let mut labels: Vec<&str> = all.keys().filter_map(|id| names.get(id).copied()).collect();
    labels.sort_unstable();
    println!("templates: {labels:?}");
    // On their models: bound or not, which way their start bone's y axis
    // points, how far the suspension bone rests from the start bone, and
    // whether the wheel bone is one the model already rolls.
    let models = db.hashes("ModelName");
    let tanks: std::collections::HashSet<u32> = db
        .component("_TankPhysics")
        .and_then(|c| c.records())
        .unwrap_or_default()
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    let (mut bound, mut unbound, mut rolled) = (0, 0, 0);
    let (mut least_up, mut most_apart) = (1.0f32, 0.0f32);
    let mut apart_by_length = BTreeMap::<bool, (usize, usize)>::new();
    let mut ids: Vec<u32> = all.keys().copied().collect();
    ids.sort_unstable();
    for id in ids {
        let Some(&model) = models.get(&id) else {
            continue;
        };
        let Ok(d) = source.model(model) else { continue };
        let Ok(m) = d.parse() else { continue };
        let entry = m2_engine::CatalogueEntry {
            model,
            kind: if tanks.contains(&id) { "tank" } else { "car" }.to_owned(),
            label: names.get(&id).map_or_else(String::new, |n| (*n).to_owned()),
        };
        let Some(spec) = m2_engine::VehicleSpec::from_model(&entry, &m) else {
            continue;
        };
        for r in &all[&id] {
            let Some(w) = fake_wheel::FakeWheel::bind(r, &spec) else {
                unbound += 1;
                continue;
            };
            bound += 1;
            least_up = least_up.min(-w.down.y);
            if let Some(k) = w.wheel {
                rolled += usize::from(spec.node_wheel.get(k).copied().flatten().is_some());
            }
            if let Some(s) = w.suspension {
                let start = w.top + w.down * 0.5 * w.length;
                let apart = spec.rest[s].w_axis.truncate().distance(start);
                most_apart = most_apart.max(apart);
                let e = apart_by_length.entry(w.length > 0.0).or_default();
                e.0 += 1;
                e.1 += usize::from(apart > 0.01);
            }
        }
    }
    println!(
        "on models: {bound} bound, {unbound} without their start bone; wheel bone already rolled {rolled}"
    );
    println!(
        "least start-bone y axis . up {least_up:.3}; suspension bone rests at most {most_apart:.3} m from start bone"
    );
    println!("(has length, (records, apart > 1 cm)): {apart_by_length:?}");
    Ok(())
}
