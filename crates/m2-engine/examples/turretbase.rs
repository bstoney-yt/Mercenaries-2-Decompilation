//! The frames the seat turret cameras hold their limits about
//! ([`m2_engine::vehicle::VehicleSpec::camera_base`]): for every vehicle
//! template's seat with a `CameraTurret` record, the yaw and pitch of its
//! turret node's rest frame on the vehicle
//! ([`m2_engine::pad_camera::turret_base`]), and how many differ from the
//! vehicle's own frame (yaw 0, pitch 0), which the alpha used before.
//!
//! ```text
//! cargo run --release -p m2-engine --example turretbase -- "<install dir>"
//! ```
//!
//! Prints numbers and template names only.

use std::collections::HashMap;
use std::path::Path;

use m2_engine::pad_camera::turret_base;
use m2_engine::world::{VehicleKind, WorldIndex};
use m2_engine::{CatalogueEntry, Install, VehicleSpec};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args()
        .nth(1)
        .ok_or("usage: turretbase <install dir>")?;
    let install = Install::find(Path::new(&root))?;
    let mut source = install.open_world()?;
    let world = WorldIndex::build(&mut source)?;
    let db = &world.template_db;
    let mut ids: Vec<(&u32, &String)> = db.names.iter().collect();
    ids.sort_by_key(|a| a.1.to_ascii_lowercase());
    let mut models = HashMap::new();
    let (mut cameras, mut no_record, mut off) = (0, 0, 0);
    let mut worst = (0.0f32, String::new());
    for (&id, name) in ids {
        let Some(info) = db.infos.get(&id) else {
            continue;
        };
        let (Some(kind), Some(model)) = (info.vehicle, info.model) else {
            continue;
        };
        if kind == VehicleKind::Unknown {
            continue;
        }
        let Some(seating) = db.vehicle_seats_for(name, model) else {
            continue;
        };
        let data = models
            .entry(model)
            .or_insert_with(|| source.model(model).ok());
        let Some(m) = data.as_ref().and_then(|d| d.parse().ok()) else {
            continue;
        };
        let entry = CatalogueEntry {
            model,
            kind: "tank".to_owned(),
            label: name.clone(),
        };
        let Some(spec) = VehicleSpec::from_model(&entry, &m) else {
            continue;
        };
        let spec = spec.with_seating(Some(seating.clone()));
        for seat in &seating.seats {
            let Some(c) = seat.camera else { continue };
            cameras += 1;
            let Some(base) = c.turret.and_then(|t| spec.camera_base(t)) else {
                no_record += 1;
                continue;
            };
            let (yaw, pitch) = turret_base(base);
            let away = yaw.abs().max(pitch.abs());
            if away > 1e-3 {
                off += 1;
                println!(
                    "{name}\tseat {:08x}\tyaw {yaw:.4}\tpitch {pitch:.4}",
                    seat.name
                );
            }
            if away > worst.0 {
                worst = (away, name.clone());
            }
        }
    }
    println!(
        "seat cameras: {cameras}; no turret record or node: {no_record}; \
         base off the vehicle's frame by over 0.001 rad: {off}; most {:.4} ({})",
        worst.0, worst.1
    );
    Ok(())
}
