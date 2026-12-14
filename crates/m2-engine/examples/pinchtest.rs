//! Drives OilCon020's El Grande, its 20 goods loaded on its bed as
//! authored, in under the stilt house by the road
//! (`_village_bld_housestilts03`) as the nightly's autoplay did, on the
//! real terrain and among the island's placed objects there, as the
//! alpha's physics carries them. Prints what happens: each tick the
//! truck's speed changes by more than 3 m/s, the ticks it moves faster
//! than 4 m/s up or down or 20 m/s in all (a pinch throwing it), and each
//! of the goods that leaves the bed (where, how fast).
//!
//! ```text
//! cargo run --release -p m2-engine --example pinchtest -- "<install dir>" [run-up m] [seconds]
//! ```
//!
//! The truck starts from rest, the run-up's length back (40 m by
//! default) along the line the nightly's truck came in on
//! (gc-1389-7acdb2d5: from [2727.4, -34.3, -405.8] to where it met the
//! house at [2729.6, -383.2]). It settles for 2 s parked, then drives on
//! that line at full throttle. Prints numbers, entity ids and template
//! names only.

use std::collections::HashMap;
use std::path::Path;

use m2_assets::Ucfx;
use m2_assets::layer::{Layer, TEMPLATE_DB_TYPE};
use m2_assets::model::Model;
use m2_engine::physics::{LoosePiece, Physics, StaticKey};
use m2_engine::world::WorldIndex;
use m2_engine::{CatalogueEntry, CollisionShape, CpuModel, Install, VehicleControls, VehicleSpec};
use m2_math::glam::{Mat4, Quat, Vec3};

const DT: f32 = 1.0 / 60.0;
const TRUCK: u32 = 0xfa056;
const GOODS: [u32; 20] = [
    0x11d39c, 0x1225f8, 0x1225f2, 0x11d39d, 0x11d397, 0x1225f9, 0x1225f3, 0x11d39e, 0x11d398,
    0x1225fa, 0x1225f4, 0x11d39f, 0x11d399, 0x1225fb, 0x1225f5, 0x11d3a0, 0x11d39a, 0x1225f6,
    0x11d39b, 0x1225f7,
];
const START: Vec3 = Vec3::new(2727.4, -34.3, -405.8);
const HOUSE: Vec3 = Vec3::new(2729.6, -31.8, -383.2);
/// What is put up round the house: objects within this, terrain cells
/// whose corner is within this plus a cell, metres.
const AROUND: f32 = 60.0;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = args
        .first()
        .ok_or("usage: pinchtest <install dir> [run-up m] [seconds]")?;
    let runup: f32 = args.get(1).map_or(Ok(40.0), |s| s.parse())?;
    let seconds: f32 = args.get(2).map_or(Ok(12.0), |s| s.parse())?;
    // Back from the house along the nightly's line, the run-up's length.
    // Back from where the nightly's truck went in under the house, along
    // the line it came in on, and steered on along that line.
    let line = (HOUSE - START).with_y(0.0).normalize();
    let start = HOUSE - line * runup;
    let aim = HOUSE + line * 60.0;
    let install = Install::find(Path::new(root))?;
    let mut source = install.open_world()?;
    let world = WorldIndex::build(&mut source)?;

    // The template database: the truck's tuning and wheels, and names.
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
    let wheels = m2_engine::tuning::car_wheels(&db);

    let truck = world
        .state_vehicles
        .get(&TRUCK)
        .ok_or("the El Grande isn't placed")?;
    let model = truck.model.ok_or("no model")?;
    let id = names
        .iter()
        .find(|(_, n)| n.eq_ignore_ascii_case(&truck.name))
        .map(|(&id, _)| id)
        .ok_or("no template")?;
    let mdata = source.model(model)?;
    let m = mdata.parse()?;
    let entry = CatalogueEntry {
        model,
        kind: "car".to_owned(),
        label: truck.name.clone(),
    };
    let spec = VehicleSpec::from_model(&entry, &m)
        .map(|s| s.with_chassis(&m, &mdata.base))
        .ok_or("no spec")?
        .with_car_wheels(wheels.get(&id).map_or(&[][..], Vec::as_slice))
        .tuned(tuning.get(&id).copied());
    let cpu = CpuModel::from_data(&mdata, 0)?;
    let bed = cpu.collision.clone().ok_or("no bed")?;

    let mut p = Physics::new();
    // The island's placed objects round the house, and the state layers'
    // there that OilCon020 had in (all state objects there are listed).
    let mut shapes: HashMap<u32, Option<CollisionShape>> = HashMap::new();
    let mut shape_of = |model: u32| {
        shapes
            .entry(model)
            .or_insert_with(|| {
                let d = source.model(model).ok()?;
                let m = Model::parse(&d.base).ok()?;
                let phy2 = Ucfx::parse(&d.base)
                    .ok()?
                    .top_level(*b"PHY2")
                    .map(<[u8]>::to_vec);
                CollisionShape::for_model(&m, phy2.as_deref(), 0)
            })
            .clone()
    };
    let near = |at: Vec3| (at - HOUSE).with_y(0.0).length() < AROUND;
    let mut put = 0;
    for (k, o) in world.objects.iter().enumerate() {
        if near(o.position)
            && let Some(s) = shape_of(o.model)
        {
            p.add_static(StaticKey::Object(k), &s, o.position, o.rotation);
            put += 1;
            if (o.position - HOUSE).length() < 15.0 {
                println!(
                    "object {k} entity {:#x} model {:08x} template {} at {:.1}",
                    o.entity,
                    o.model,
                    names.get(&o.template).copied().unwrap_or("?"),
                    o.position
                );
            }
        }
    }
    for (&e, o) in &world.state_objects {
        if (o.position - HOUSE).length() < 15.0 {
            println!(
                "state object {e:#x} model {:08x} template {} at {:.1} (not put up)",
                o.model,
                names.get(&o.template).copied().unwrap_or("?"),
                o.position
            );
        }
    }
    let mut cells = 0;
    for (&h, &c) in &world.cells {
        if (c - HOUSE).with_y(0.0).length() < AROUND + 400.0
            && let Ok(mesh) = m2_engine::world::terrain_cell(&mut source, h, c)
            && let Some(col) = mesh.collision
        {
            p.add_static(StaticKey::Cell(h), &col, mesh.origin, Quat::IDENTITY);
            cells += 1;
        }
    }
    let nearest = world
        .cells
        .values()
        .map(|c| (*c - HOUSE).with_y(0.0).length())
        .fold(f32::MAX, f32::min);
    println!(
        "{put} placed objects, {cells} terrain cells put up ({} cells on the island, nearest centre {nearest:.0} m)",
        world.cells.len()
    );
    p.step(DT);

    // The clearance along the way: the ground, and the first thing over
    // it, every metre from the start to the house.
    for i in 0..=30 {
        let at = START + (HOUSE - START).with_y(0.0).normalize() * i as f32;
        let top = Vec3::new(at.x, at.y + 30.0, at.z);
        let Some((d, _)) = p.cast_ray(top, Vec3::NEG_Y, 20.0) else {
            continue;
        };
        // Down from high: the top surface; then up from the ground.
        let mut y = top.y - d;
        let mut layers = vec![format!("{y:.2}")];
        for _ in 0..4 {
            let from = Vec3::new(at.x, y - 0.05, at.z);
            let Some((d, _)) = p.cast_ray(from, Vec3::NEG_Y, 40.0) else {
                break;
            };
            y = from.y - d;
            layers.push(format!("{y:.2}"));
        }
        println!(
            "clearance {i} m on [{:.1}, {:.1}]: surfaces down {}",
            at.x,
            at.z,
            layers.join(" ")
        );
    }
    // The truck at the start, heading for the house, put down on what is
    // under it and settled parked.
    let toward = (HOUSE - start).with_y(0.0).normalize();
    let yaw = toward.x.atan2(toward.z);
    let top = Vec3::new(start.x, START.y + 3.0, start.z);
    let ground = p
        .cast_ray(top, Vec3::NEG_Y, 20.0)
        .map_or(START.y, |(d, _)| top.y - d);
    let v = p.add_vehicle(&spec, Vec3::new(start.x, ground + 1.3, start.z), yaw);
    let parked = VehicleControls {
        parked: true,
        ..VehicleControls::default()
    };
    for _ in 0..120 {
        p.drive(v, parked);
        p.step(DT);
    }
    p.add_bed(v, &bed);
    let place = p.vehicle_transform(v).ok_or("no truck")?;
    println!(
        "put down at {:.2} on ground {ground:.2}, settled at {:.2} (moved {:.2} m), touching {:?}",
        start,
        place.w_axis.truncate(),
        (place.w_axis.truncate() - start).with_y(0.0).length(),
        p.vehicle_statics(v)
    );
    let authored = Mat4::from_rotation_translation(truck.rotation, truck.position);
    let (blo, bhi) = bed.bounds();
    let mut goods = Vec::new();
    for g in GOODS {
        let Some(o) = world.state_objects.get(&g) else {
            println!("goods {g:#x} not placed");
            continue;
        };
        let gm = CpuModel::from_data(&source.model(o.model)?, 0)?;
        let Some(c) = gm.collision.as_ref() else {
            continue;
        };
        let (lo, hi) = c.bounds();
        let kg = c.loose.as_deref().map_or(20.0, |l| l.mass);
        let half = ((hi - lo) * 0.5).max(Vec3::splat(0.05));
        let mut piece = LoosePiece::block(None, (lo + hi) * 0.5, half, kg);
        if let Some(mat) = c.material {
            piece.material = mat;
        }
        let on = authored.inverse() * Mat4::from_rotation_translation(o.rotation, o.position);
        goods.push((g, p.add_cargo(&piece, place * on), false));
    }
    println!(
        "El Grande {:.0} kg on the ground at {:.2}, {} goods loaded; a {runup} m run-up from rest at full throttle, {seconds} s",
        spec.mass,
        place.w_axis.truncate(),
        goods.len()
    );
    let drive = VehicleControls {
        throttle: 1.0,
        ..VehicleControls::default()
    };
    let y0 = place.w_axis.y;
    let (mut rose, mut flips, mut last) = (0.0f32, 0, 0.0f32);
    let mut fastest = 0.0f32;
    let (mut jumps, mut most) = (0, 0.0f32);
    let (mut gains, mut gained) = (0, 0.0f32);
    for k in 0..(seconds / DT) as usize {
        // Steered for the house, as autoplay steers (the stick to the
        // angle off, twice it, clamped).
        let steer = p.vehicle_transform(v).map_or(0.0, |m| {
            let f = m.transform_vector3(Vec3::Z).with_y(0.0).normalize_or_zero();
            let to = (aim - m.w_axis.truncate()).with_y(0.0).normalize_or_zero();
            let off = f.cross(to).y.atan2(f.dot(to));
            (off * 2.0).clamp(-1.0, 1.0)
        });
        p.drive(v, VehicleControls { steer, ..drive });
        p.step(DT);
        let Some(m) = p.vehicle_transform(v) else {
            break;
        };
        let vel = p.vehicle_velocity(v);
        let ahead = vel.dot(m.transform_vector3(Vec3::Z));
        if vel.y.abs() > 4.0 || vel.length() > 20.0 {
            jumps += 1;
            most = most.max(vel.length());
        }
        rose = rose.max(m.w_axis.y - y0);
        // Speed at the house: the fastest within 8 m of it.
        if (m.w_axis.truncate() - HOUSE).with_y(0.0).length() > 8.0 {
            fastest = fastest.max(ahead);
        }
        // Speed it gains in a tick against what holds it: nothing drives
        // it that hard (its engine gives at most a few m/s² here).
        if ahead.abs() > last.abs() + 1.0
            && !p
                .vehicle_statics(v)
                .iter()
                .all(|s| matches!(s, StaticKey::Cell(_)))
        {
            gains += 1;
            gained = gained.max(ahead.abs() - last.abs());
        }
        if (ahead - last).abs() > 3.0 {
            flips += 1;
            println!(
                "t {:.2}: speed {last:.1} -> {ahead:.1} m/s in a tick, at {:.2}, up {:.2}, touching {:?}",
                k as f32 * DT,
                m.w_axis.truncate(),
                m.w_axis.y - y0,
                p.vehicle_statics(v)
            );
        }
        last = ahead;
        for (g, d, off) in &mut goods {
            if *off {
                continue;
            }
            let Some(at) = p.debris_place(*d) else {
                continue;
            };
            let local = m.inverse().transform_point3(at.w_axis.truncate());
            let inside = local.x > blo.x - 0.2
                && local.x < bhi.x + 0.2
                && local.z > blo.z - 0.2
                && local.z < bhi.z + 0.2
                && local.y > blo.y - 0.5;
            if !inside {
                *off = true;
                let (dv, _) = p.debris_velocity(*d).unwrap_or_default();
                println!(
                    "t {:.2}: goods {g:#x} off the bed at local {local:.2}, going {:.1} m/s",
                    k as f32 * DT,
                    dv.length()
                );
            }
        }
    }
    let off = goods.iter().filter(|g| g.2).count();
    println!(
        "result: {jumps} ticks over 4 m/s up or down or 20 m/s in all (fastest {most:.1} m/s); fastest {fastest:.1} m/s before the house; {flips} speed flips over 3 m/s a tick, {gains} ticks gaining over 1 m/s against an object (most {gained:.1}), rose at most {rose:.2} m, {off} of {} goods off the bed",
        goods.len()
    );
    Ok(())
}
