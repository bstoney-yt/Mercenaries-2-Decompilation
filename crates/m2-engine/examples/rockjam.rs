//! Runs a scripts' vehicle, loaded with the goods the layers place on it,
//! into a placed object, over a spread of sideways offsets and speeds,
//! and prints what comes of each: the worst change of speed in a step, the
//! fastest it went after the hit (any way, up and backwards), the most it
//! gained in a step and how many goods stayed by it. Each is run loaded and empty.
//!
//! ```text
//! cargo run --release -p m2-engine --example rockjam -- "<install dir>" <vehicle hex> <object index> <ground y> <goods hex>...
//! ```
//!
//! Prints numbers only.

use std::path::Path;

use m2_assets::layer::{Layer, TEMPLATE_DB_TYPE};
use m2_engine::physics::{Physics, StaticKey};
use m2_engine::world::WorldIndex;
use m2_engine::{
    CatalogueEntry, CollisionShape, CpuModel, Install, LoosePiece, VehicleControls, VehicleSpec,
};
use m2_math::glam::{Mat4, Quat, Vec3};

const DT: f32 = 1.0 / 60.0;

fn hex(a: &str) -> Result<u32, std::num::ParseIntError> {
    u32::from_str_radix(a.trim_start_matches("0x"), 16)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 4 {
        return Err("usage: rockjam <install dir> <vehicle> <object> <ground y> <goods>...".into());
    }
    let (vehicle, object, ground) = (hex(&a[1])?, a[2].parse::<usize>()?, a[3].parse::<f32>()?);
    let goods: Vec<u32> = a[4..].iter().map(|g| hex(g)).collect::<Result<_, _>>()?;
    let mut source = Install::find(Path::new(&a[0]))?.open_world()?;
    let world = WorldIndex::build(&mut source)?;
    let v = world
        .templates
        .iter()
        .find(|t| t.entity == vehicle)
        .or_else(|| world.state_vehicles.get(&vehicle))
        .ok_or("vehicle not placed")?;
    let model = v.model.ok_or("vehicle has no model")?;
    let index = source.archive().index();
    let db_hash = index
        .assets()
        .iter()
        .find(|a| index.type_hash(a) == TEMPLATE_DB_TYPE)
        .map(|a| a.name_hash)
        .ok_or("no template database")?;
    let db_data = source.asset(db_hash, TEMPLATE_DB_TYPE)?;
    let db = Layer::parse(&db_data)?;
    let template = db
        .names()
        .iter()
        .find(|(_, n)| **n == v.name)
        .map(|(id, _)| *id)
        .ok_or("vehicle template not named")?;
    let data = source.model(model)?;
    let entry = CatalogueEntry {
        model,
        kind: "car".into(),
        label: v.name.clone(),
    };
    let parsed = data.parse()?;
    let spec = VehicleSpec::from_model(&entry, &parsed)
        .ok_or("no spec")?
        .with_chassis(&parsed, &data.base)
        .with_car_wheels(
            m2_engine::tuning::car_wheels(&db)
                .get(&template)
                .map_or(&[][..], Vec::as_slice),
        )
        .tuned(m2_engine::tuning::read(&db, None).get(&template).copied());
    let bed = CpuModel::from_data(&data, 0)?
        .collision
        .ok_or("vehicle has no collision")?;
    let rock = &world.objects[object];
    let rock_shape = CpuModel::from_data(&source.model(rock.model)?, 0)?
        .collision
        .ok_or("object has no collision")?;
    let (lo, hi) = rock_shape.bounds();
    println!(
        "vehicle {:.0} kg; object at {:.2}: {} triangles, box {lo:.2}..{hi:.2}, stand-in {}",
        spec.mass, rock.position, rock_shape.triangles, rock_shape.stand_in
    );
    let authored = Mat4::from_rotation_translation(v.rotation, v.position);
    let mut load = Vec::new();
    for g in goods {
        let o = world
            .state_objects
            .get(&g)
            .or_else(|| world.objects.iter().find(|o| o.entity == g))
            .ok_or("goods not placed")?;
        let c = CpuModel::from_data(&source.model(o.model)?, 0)?
            .collision
            .ok_or("goods have no collision")?;
        let (lo, hi) = c.bounds();
        let kg = c.loose.as_deref().map_or(50.0, |l| l.mass);
        let mut piece = LoosePiece::block(
            None,
            (lo + hi) * 0.5,
            ((hi - lo) * 0.5).max(Vec3::splat(0.05)),
            kg,
        );
        if let Some(m) = c.material {
            piece.material = m;
        }
        let fake = world
            .template_db
            .fake_masses
            .get(&o.template)
            .is_some_and(|f| f.fake);
        load.push((
            piece,
            authored.inverse() * Mat4::from_rotation_translation(o.rotation, o.position),
            fake,
            kg,
        ));
    }
    println!(
        "{} goods, {:.0} kg in all, {} fake",
        load.len(),
        load.iter().map(|l| l.3).sum::<f32>(),
        load.iter().filter(|l| l.2).count()
    );
    println!(
        "load\toffset\tspeed\thit at\tworst step\tfastest after\tup\taboard\tgain in a step\tfastest up\tfastest back"
    );
    for loaded in [true, false] {
        for speed in [7.0f32, 8.0, 9.0] {
            for k in 0..150 {
                // Thirty places across by five headings.
                let x = -0.5 + (k / 5) as f32 * 0.07;
                let yaw = (k % 5) as f32 * 0.07 - 0.14;
                let mut p = Physics::new();
                let h = 60.0;
                let floor = CollisionShape::mesh(
                    &[
                        Vec3::new(-h, 0.0, -h),
                        Vec3::new(h, 0.0, -h),
                        Vec3::new(h, 0.0, h),
                        Vec3::new(-h, 0.0, h),
                    ],
                    &[[0, 2, 1], [0, 3, 2]],
                )
                .ok_or("floor")?;
                let at = Vec3::new(rock.position.x, ground, rock.position.z);
                p.add_static(StaticKey::Object(1), &floor, at, Quat::IDENTITY);
                p.add_static(
                    StaticKey::Object(2),
                    &rock_shape,
                    rock.position,
                    rock.rotation,
                );
                let start = at + Vec3::new(x - 16.0 * yaw.tan(), 0.3, -16.0);
                let id = p.add_vehicle(&spec, start, yaw);
                p.add_bed(id, &bed);
                let parked = VehicleControls {
                    parked: true,
                    ..VehicleControls::default()
                };
                for _ in 0..120 {
                    p.drive(id, parked);
                    p.step(DT);
                }
                let place = p.vehicle_transform(id).ok_or("gone")?;
                let mut ids = Vec::new();
                if loaded {
                    for (piece, local, fake, _) in &load {
                        let d = p.add_cargo(piece, place * *local);
                        if *fake {
                            p.set_cargo_fake(d);
                        }
                        ids.push(d);
                    }
                }
                for _ in 0..30 {
                    p.drive(id, parked);
                    p.step(DT);
                }
                // Up to speed over a second, as driven, then at the rock.
                let mut last = 0.0f32;
                let (mut hit, mut worst, mut after) = (0.0f32, 0.0f32, 0.0f32);
                let (mut gain, mut up, mut back) = (0.0f32, 0.0f32, 0.0f32);
                for n in 0..240 {
                    let go = VehicleControls {
                        throttle: 1.0,
                        ..VehicleControls::default()
                    };
                    p.drive(id, go);
                    if n < 40 {
                        let s = speed * (n + 1) as f32 / 40.0;
                        let y = p.vehicle_velocity(id).y;
                        p.set_vehicle_velocity(id, Vec3::new(s * yaw.sin(), y, s * yaw.cos()));
                    }
                    let before = p.vehicle_velocity(id);
                    p.step(DT);
                    let now = p.vehicle_velocity(id);
                    let touching = p
                        .vehicle_touching(id)
                        .iter()
                        .any(|t| t.0 == Some(StaticKey::Object(2)));
                    if touching && hit == 0.0 {
                        hit = last;
                    }
                    if hit > 0.0 {
                        worst = worst.max((now - before).length());
                        after = after.max(now.length());
                        gain = gain.max(now.length() - before.length());
                        up = up.max(now.y);
                        let m = p.vehicle_transform(id).ok_or("gone")?;
                        back = back.max(-now.dot(m.z_axis.truncate()));
                    }
                    last = now.length();
                }
                let m = p.vehicle_transform(id).ok_or("gone")?;
                let on = ids
                    .iter()
                    .filter_map(|d| p.debris_place(*d))
                    .filter(|d| {
                        let l = (m.inverse() * *d).w_axis;
                        l.x.abs() < 1.6 && l.z.abs() < 3.1 && l.y > -0.5 && l.y < 2.8
                    })
                    .count();
                println!(
                    "{}\t{x:+.1}\t{speed:.1}\t{hit:.1}\t{worst:.1}\t{after:.1}\t{:+.2}\t{on}/{}\t{gain:.1}\t{up:.1}\t{back:.1}",
                    if loaded { "goods" } else { "empty" },
                    m.y_axis.y,
                    ids.len()
                );
            }
        }
    }
    Ok(())
}
