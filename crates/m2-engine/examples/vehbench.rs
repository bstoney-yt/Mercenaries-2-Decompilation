//! Times the physics step with N parked vehicles of one template on a
//! level plane, as the alpha keeps them: each step every vehicle nobody
//! drives is given no input (`driverless_controls`). For finding what of
//! the step grows with the vehicle count.
//!
//! ```text
//! cargo run --release -p m2-engine --example vehbench -- "<install dir>" ["<template>"] [counts...] [--held] [--driving] [--wrecked]
//! ```
//!
//! For each count: the mean step over 10 s after 3 s of settling, the
//! slowest step, and the physics census at the end. `--held` holds every
//! vehicle (as one far from her is held); `--driving` has every one drive
//! in a slow circle instead of parked; `--wrecked` makes every one a
//! wreck once placed. Prints numbers and the template's
//! name only.

use std::path::Path;
use std::time::Instant;

use m2_assets::layer::{Layer, TEMPLATE_DB_TYPE};
use m2_engine::tuning::{DAMAGE_TABLE, DAMAGE_TABLE_TYPE, DamageTable};
use m2_engine::{
    CatalogueEntry, CollisionShape, Install, Physics, StaticKey, VehicleControls, VehicleSpec,
};
use m2_math::glam::{Quat, Vec3};

const DT: f32 = 1.0 / 60.0;
const SPACING: f32 = 14.0;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(root) = args.first() else {
        eprintln!(
            "usage: vehbench <install dir> [template] [counts...] [--held] [--driving] [--wrecked]"
        );
        std::process::exit(2);
    };
    let held = args.iter().any(|a| a == "--held");
    let driving = args.iter().any(|a| a == "--driving");
    let wrecked = args.iter().any(|a| a == "--wrecked");
    let rest: Vec<&String> = args[1..].iter().filter(|a| !a.starts_with("--")).collect();
    let template = rest
        .first()
        .filter(|t| t.parse::<usize>().is_err())
        .map_or("M151 Softtop (VZ)", |t| t.as_str());
    let mut counts: Vec<usize> = rest.iter().filter_map(|a| a.parse().ok()).collect();
    if counts.is_empty() {
        counts = vec![20, 50, 90, 150];
    }

    let install = Install::find(Path::new(root))?;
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
    let damage = source
        .asset(m2_assets::name_hash(DAMAGE_TABLE), DAMAGE_TABLE_TYPE)
        .ok()
        .and_then(|d| DamageTable::parse(&d));
    let tuning = m2_engine::tuning::read(&db, damage.as_ref());
    let wheels = m2_engine::tuning::car_wheels(&db);
    let id = *db
        .names()
        .iter()
        .find(|(_, n)| n.eq_ignore_ascii_case(template))
        .ok_or("no such template")?
        .0;
    let model = *db.hashes("ModelName").get(&id).ok_or("no model")?;
    let data = source.model(model)?;
    let m = data.parse()?;
    let entry = CatalogueEntry {
        model,
        kind: "car".to_owned(),
        label: template.to_owned(),
    };
    let spec = VehicleSpec::from_model(&entry, &m)
        .map(|s| s.with_chassis(&m, &data.base))
        .ok_or("no vehicle spec")?
        .with_car_wheels(wheels.get(&id).map_or(&[][..], Vec::as_slice))
        .tuned(tuning.get(&id).copied());

    println!("{template}: held {held}, driving {driving}, wrecked {wrecked}");
    println!("count\tmean ms\tslowest ms\tper vehicle us\tcensus");
    for n in counts {
        let (mean, slowest, census) = run(&spec, n, held, driving, wrecked);
        println!(
            "{n}\t{mean:.3}\t{slowest:.3}\t{:.1}\t{census}",
            mean * 1000.0 / n as f64
        );
    }
    Ok(())
}

fn run(
    spec: &VehicleSpec,
    n: usize,
    held: bool,
    driving: bool,
    wrecked: bool,
) -> (f64, f64, String) {
    let mut p = Physics::new();
    let half = 3000.0;
    let v = [
        Vec3::new(-half, 0.0, -half),
        Vec3::new(half, 0.0, -half),
        Vec3::new(half, 0.0, half),
        Vec3::new(-half, 0.0, half),
    ];
    let shape = CollisionShape::mesh(&v, &[[0, 1, 2], [0, 2, 3]]).expect("plane");
    p.add_static(StaticKey::Cell(1), &shape, Vec3::ZERO, Quat::IDENTITY);
    p.step(DT);
    let side = (n as f32).sqrt().ceil() as usize;
    let ids: Vec<_> = (0..n)
        .map(|i| {
            let at = Vec3::new(
                (i % side) as f32 * SPACING,
                0.0,
                (i / side) as f32 * SPACING,
            );
            let rest = spec.rest_on(at, 0.0, |_| Some(0.0)).expect("rests");
            p.add_vehicle_turned(spec, rest.position + Vec3::Y * 0.2, rest.rotation)
        })
        .collect();
    if wrecked {
        for &id in &ids {
            p.wreck_vehicle(id);
        }
    }
    if held {
        for &id in &ids {
            p.hold_vehicle(id, true);
        }
    }
    let controls = if driving {
        VehicleControls {
            throttle: 0.3,
            steer: 0.5,
            ..Default::default()
        }
    } else {
        VehicleControls::default()
    };
    let step = |p: &mut Physics| {
        for &id in &ids {
            p.drive(id, controls);
        }
        let t = Instant::now();
        p.step(DT);
        t.elapsed().as_secs_f64() * 1000.0
    };
    for _ in 0..(3.0 / DT) as usize {
        step(&mut p);
    }
    let (mut total, mut slowest, mut k) = (0.0, 0.0f64, 0);
    for _ in 0..(10.0 / DT) as usize {
        let ms = step(&mut p);
        total += ms;
        slowest = slowest.max(ms);
        k += 1;
    }
    let parts: Vec<String> = p
        .take_step_parts()
        .iter()
        .map(|(n, d)| {
            format!(
                "{n} {:.3}",
                d.as_secs_f64() * 1000.0 / f64::from(k + (3.0 / DT) as u32)
            )
        })
        .collect();
    (
        total / f64::from(k),
        slowest,
        format!("{}; ms a step: {}", p.census(), parts.join(", ")),
    )
}
