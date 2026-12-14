//! The car camera presets' in-car views ([`m2_engine::pad_camera::FirstPerson`]):
//! per vehicle template with a `CameraCarPreset`, its `FirstPersonOffset`
//! and `FirstPersonPitch` and the looking-back pair, and how many give an
//! offset at the origin (the record's default).
//!
//! ```text
//! cargo run -p m2-engine --example incarview -- "<install dir>"
//! ```
//!
//! Prints numbers and template names only.

use std::path::Path;

use m2_assets::layer::{Layer, TEMPLATE_DB_TYPE};
use m2_engine::Install;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args()
        .nth(1)
        .ok_or("usage: incarview <install dir>")?;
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
    let tuning = m2_engine::tuning::read(&db, None);
    let mut rows: Vec<(String, m2_engine::pad_camera::FirstPerson)> = tuning
        .iter()
        .filter_map(|(id, t)| {
            let fp = t.car_camera?.first_person?;
            let name = names
                .get(id)
                .map_or_else(|| format!("{id:08x}"), |n| n.to_string());
            Some((name, fp))
        })
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    let at_origin = rows.iter().filter(|(_, f)| f.offset == [0.0; 3]).count();
    for (name, f) in &rows {
        println!(
            "{name}\toffset {:?} pitch {:.3}\tback {:?} pitch {:.3}",
            f.offset, f.pitch, f.reverse_offset, f.reverse_pitch
        );
    }
    println!(
        "vehicles with an in-car view: {}; offset at the origin: {at_origin}",
        rows.len()
    );
    Ok(())
}
