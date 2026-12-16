//! Lays a scripts' vehicle's load bed (its `PHY2` collision, as the alpha
//! puts it under the goods, [`m2_engine::Physics::add_bed`]) under the
//! goods the layers place on it, as authored: for each of the goods, its
//! collision box's bottom corners in the vehicle's model space and the
//! bed's floor under each (a ray straight down), so a box authored
//! hanging over the bed's edge or sunk into it shows.
//!
//! ```text
//! cargo run --release -p m2-engine --example bedfit -- "<install dir>" <vehicle entity hex> <goods entity hex>...
//! ```
//!
//! Prints entity ids, heights and sizes only.

use std::path::Path;

use m2_engine::physics::{Physics, StaticKey};
use m2_engine::world::WorldIndex;
use m2_engine::{CpuModel, Install};
use m2_math::glam::{Mat4, Quat, Vec3};

fn hex(a: &str) -> Result<u32, std::num::ParseIntError> {
    u32::from_str_radix(a.trim_start_matches("0x"), 16)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let root = args
        .next()
        .ok_or("usage: bedfit <install dir> <vehicle> <goods>...")?;
    let vehicle = hex(&args.next().ok_or("no vehicle entity")?)?;
    let goods: Vec<u32> = args.map(|a| hex(&a)).collect::<Result<_, _>>()?;
    let install = Install::find(Path::new(&root))?;
    let mut source = install.open_world()?;
    let world = WorldIndex::build(&mut source)?;
    let v = world
        .templates
        .iter()
        .find(|t| t.entity == vehicle)
        .or_else(|| world.state_vehicles.get(&vehicle))
        .ok_or("vehicle entity not placed")?;
    let model = v.model.ok_or("vehicle has no model")?;
    let cpu = CpuModel::from_data(&source.model(model)?, 0)?;
    let bed = cpu.collision.as_ref().ok_or("vehicle has no collision")?;
    let (lo, hi) = bed.bounds();
    println!(
        "vehicle {vehicle:#x} {} model {model:08x} at {:.2} turned {:.3} (yaw {:.1} deg): collision box {lo:.2}..{hi:.2}, {} triangles",
        v.name,
        v.position,
        v.rotation,
        v.rotation
            .to_euler(m2_math::glam::EulerRot::YXZ)
            .0
            .to_degrees(),
        bed.triangles
    );
    println!(
        "  bed material {:?}; loose bodies {:?}",
        bed.material,
        bed.loose.as_ref().map(|l| l
            .pieces
            .iter()
            .map(|p| (p.mass, p.material.friction))
            .collect::<Vec<_>>())
    );
    let place = Mat4::from_rotation_translation(v.rotation, v.position);
    let mut p = Physics::new();
    p.add_static(StaticKey::Object(1), bed, Vec3::ZERO, Quat::IDENTITY);
    p.step(1.0 / 60.0);
    let floor = |x: f32, z: f32| {
        p.cast_ray(Vec3::new(x, 3.0, z), Vec3::NEG_Y, 4.0)
            .map(|(d, _)| 3.0 - d)
    };
    // The bed's floor and walls across, at a few lengths.
    for z in [-2.4f32, -2.0, -1.5, -1.2, -0.8, -0.4] {
        let row: Vec<String> = (0..=15)
            .map(|i| i as f32 * 0.1)
            .map(|x| floor(x, z).map_or("-".into(), |h| format!("{h:.2}")))
            .collect();
        println!("  floor at z {z:+.1}, x 0.0..1.5 by 0.1: {}", row.join(" "));
    }
    for g in goods {
        let Some(o) = world
            .state_objects
            .get(&g)
            .or_else(|| world.objects.iter().find(|o| o.entity == g))
        else {
            println!("goods {g:#x}: not placed");
            continue;
        };
        let gm = CpuModel::from_data(&source.model(o.model)?, 0)?;
        let Some(c) = gm.collision.as_ref() else {
            println!("goods {g:#x}: model {:08x} has no collision", o.model);
            continue;
        };
        let (a, b) = c.bounds();
        let tname = world
            .template_db
            .names
            .get(&o.template)
            .cloned()
            .unwrap_or_default();
        println!(
            "goods {g:#x} template {tname:?} fake mass {:?} gravity scale {:?}, material {:?}, whole {:?}, loose {:?}",
            world.template_db.fake_masses.get(&o.template),
            world.template_db.gravity_scales.get(&o.template),
            c.material,
            c.whole.as_ref().map(|l| l
                .pieces
                .iter()
                .map(|p| (p.mass, p.material))
                .collect::<Vec<_>>()),
            c.loose.as_ref().map(|l| l
                .pieces
                .iter()
                .map(|p| (p.mass, p.material))
                .collect::<Vec<_>>())
        );
        let to_vehicle = place.inverse() * Mat4::from_rotation_translation(o.rotation, o.position);
        let centre = to_vehicle.transform_point3((a + b) * 0.5);
        let corners: Vec<String> = [(a.x, a.z), (a.x, b.z), (b.x, a.z), (b.x, b.z)]
            .into_iter()
            .map(|(x, z)| {
                let at = to_vehicle.transform_point3(Vec3::new(x, a.y, z));
                format!(
                    "[{:.2}, {:.2}, {:.2}] floor {}",
                    at.x,
                    at.y,
                    at.z,
                    floor(at.x, at.z).map_or("none".into(), |h| format!("{h:.2}"))
                )
            })
            .collect();
        println!(
            "goods {g:#x} model {:08x} at {:.2} box {a:.2}..{b:.2}, centre {centre:.2} in the vehicle; bottom corners {}",
            o.model,
            o.position,
            corners.join("; ")
        );
    }
    Ok(())
}
