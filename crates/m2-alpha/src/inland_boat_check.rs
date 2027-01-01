//! `--inland-boat-check`: the boats the game's own state layers put on water
//! above the sea (the villa's moat in VzaCon001, PmcCon004's river), each on
//! the game's own water heights there, and whether it floats on that water.

use std::collections::HashSet;
use std::sync::Arc;

use anyhow::Context;
use m2_assets::model::MODEL_TYPE;
use m2_assets::water::{WATER_TYPE, WaterHeights};
use m2_engine::physics::float_depth;
use m2_engine::{
    CatalogueEntry, CollisionShape, Install, Physics, StaticKey, Templates, VehicleKind,
    VehicleSpec, WorldIndex, WorldSettings,
};
use m2_math::glam::{Quat, Vec3};

const DT: f32 = 1.0 / 60.0;
/// How long each boat is left, and for how long at the end it must float,
/// seconds.
const LEFT: f32 = 20.0;
const JUDGED: f32 = 5.0;
/// How far over the sea water has to stand to count as above it, how near
/// the water a boat's origin must keep (the waves alone lift it 0.44 m),
/// and how far under the water the flat bed of the check is, metres: the
/// check's own.
const ABOVE: f32 = 1.0;
const NEAR: f32 = 1.0;
const BED: f32 = 12.0;

/// Puts each such boat on its water, over a flat bed in place of the game's
/// ground, and leaves it there.
pub fn run(install: &Install) -> anyhow::Result<bool> {
    let mut source = install.open_world()?;
    let (models, water) = {
        let index = source.archive().index();
        let of = |kind| {
            (index.assets().iter())
                .filter(move |a| index.type_hash(a) == kind)
                .map(|a| a.name_hash)
        };
        (
            of(MODEL_TYPE).collect::<HashSet<u32>>(),
            of(WATER_TYPE).next().context("no water heights")?,
        )
    };
    let water = Arc::new(WaterHeights::parse(&source.asset(water, WATER_TYPE)?)?);
    let (templates, _) = Templates::read(&mut source, &models);
    let world = WorldIndex::build(&mut source)?;
    let sea = WorldSettings::default().sea_level;
    let mut boats: Vec<_> = (world.state_vehicles.values())
        .filter(|v| v.kind == VehicleKind::Boat)
        .filter(|v| (water.surface(v.position.x, v.position.z)).is_some_and(|h| h > sea + ABOVE))
        .collect();
    boats.sort_by_key(|v| v.entity);
    let mut ok = !boats.is_empty();
    for v in &boats {
        let Some((id, model)) = templates.id(&v.name).zip(v.model) else {
            println!("inland-boat-check: bad: no model for {}", v.name);
            ok = false;
            continue;
        };
        let data = source.model(model)?;
        let parsed = data.parse()?;
        let entry = CatalogueEntry {
            model,
            kind: "boat".to_owned(),
            label: v.name.clone(),
        };
        let Some(spec) = VehicleSpec::from_model(&entry, &parsed)
            .map(|s| s.with_chassis(&parsed, &data.base))
            .map(|s| s.tuned(templates.tuning.get(&id).copied()))
        else {
            println!("inland-boat-check: bad: {} is no vehicle", v.name);
            ok = false;
            continue;
        };
        let (level, off) = left(&spec, &water, sea, v.position);
        let good = off < NEAR;
        ok &= good;
        println!(
            "inland-boat-check: {}: {} at ({:.0}, {:.0}), water {level:.1}: at most {off:.2} m off where it floats",
            if good { "good" } else { "bad" },
            v.name,
            v.position.x,
            v.position.z,
        );
    }
    println!(
        "inland-boat-check: {}: {} boats on water above the sea",
        if ok { "PASS" } else { "FAIL" },
        boats.len()
    );
    Ok(ok)
}

/// The water's level where the boat is put, and the most its origin is off
/// the height it floats at on the water there over the last [`JUDGED`]
/// seconds.
fn left(spec: &VehicleSpec, water: &Arc<WaterHeights>, sea: f32, at: Vec3) -> (f32, f32) {
    let mut p = Physics::new();
    p.set_water(sea);
    p.set_inland(water.clone());
    let level = p.water_at(at.x, at.z).unwrap_or(sea);
    let bed = CollisionShape::mesh(
        &[(-90.0, -90.0), (90.0, -90.0), (90.0, 90.0), (-90.0, 90.0)]
            .map(|(x, z)| Vec3::new(at.x + x, level - BED, at.z + z)),
        &[[0, 2, 1], [0, 3, 2]],
    );
    if let Some(bed) = bed {
        p.add_static(StaticKey::Cell(1), &bed, Vec3::ZERO, Quat::IDENTITY);
    }
    p.step(DT);
    let depth = float_depth(spec);
    let id = p.add_vehicle(spec, Vec3::new(at.x, level - depth, at.z), 0.0);
    let steps = (LEFT / DT) as usize;
    let judged = steps - (JUDGED / DT) as usize;
    let mut most = 0.0f32;
    for k in 0..steps {
        p.step(DT);
        if k >= judged {
            let m = p.vehicle_transform(id).unwrap_or_default().w_axis;
            let floats = p.water_at(m.x, m.z).unwrap_or(f32::MIN) - depth;
            most = most.max((m.y - floats).abs());
        }
    }
    (level, most)
}
