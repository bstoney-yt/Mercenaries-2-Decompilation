//! How much vehicle geometry the alpha holds along VzaCon001's route when
//! each awake vehicle's model is read at its 360 quality band's level
//! ([`m2_engine::population::quality_band`],
//! [`m2_engine::AssetSource::model_at`]) against the whole model, as
//! before. The player walks the contract's places in order (beach, first
//! waypoint, car drop, second waypoint, tank drop) in 5 m steps; every
//! placed vehicle of the layers named with `--layers` (all layers without
//! it) wakes and sleeps by the 360's rule. Bytes are the model's resident
//! asset plus its streamed geometry at that level.
//!
//! With `--props`, the placed objects that are not vehicles instead:
//! never asleep in the alpha, each model in while any of its props is
//! within 900 m, read at the finest level any of them asks for.
//!
//! ```text
//! cargo run --release -p m2-game --example bandload -- "<install dir>" [--layers vza,static]
//! ```
//!
//! Prints counts and megabytes only.

use std::collections::HashMap;
use std::path::Path;

use m2_assets::layer::{Layer, TEMPLATE_DB_TYPE};
use m2_engine::Install;
use m2_engine::population::{
    HIBERNATION_DEFAULT, HIBERNATION_WAKE, QualityDistances, hibernation, hibernation_awake,
    quality_band, quality_distances, quality_level,
};
use m2_game::mission::GameData;
use m2_math::glam::Vec3;

const ROUTE: [&str; 5] = [
    "region_vza_beach",
    "region_vza_waypoint1",
    "loc_vza_cardrop",
    "region_vza_waypoint2",
    "region_vza_amxdrop",
];

/// How far the alpha keeps props' models in (`prop_distance` 800 m plus
/// its 100 m margin).
const PROP_REACH: f32 = 900.0;

struct Car {
    model: u32,
    at: Vec3,
    distance: f32,
    q: QualityDistances,
    bound: f32,
    /// Bytes at levels 0 to 3.
    bytes: [usize; 4],
    awake: bool,
    band: u8,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = args
        .first()
        .ok_or("usage: bandload <install dir> [--layers a,b]")?;
    let only: Vec<String> = args
        .iter()
        .position(|a| a == "--layers")
        .and_then(|i| args.get(i + 1))
        .map(|s| s.split(',').map(str::to_ascii_lowercase).collect())
        .unwrap_or_default();
    let props = args.iter().any(|a| a == "--props");
    let install = Install::find(Path::new(root))?;
    let mut source = install.open_world()?;
    let data = {
        let file = std::fs::File::open(install.world_archive())?;
        let mut wad = m2_assets::WadArchive::open(std::io::BufReader::new(file))?;
        GameData::read(&mut wad)?
    };
    let index = source.archive().index();
    let db_hash = index
        .assets()
        .iter()
        .find(|a| index.type_hash(a) == TEMPLATE_DB_TYPE)
        .map(|a| a.name_hash)
        .ok_or("no template database")?;
    let db_bytes = source.asset(db_hash, TEMPLATE_DB_TYPE)?;
    let db = Layer::parse(&db_bytes)?;
    let vehicles = m2_engine::seats::read_vehicles(&db);
    let models = db.hashes("ModelName");
    let by_name: HashMap<String, u32> = db
        .names()
        .into_iter()
        .map(|(id, n)| (n.to_ascii_lowercase(), id))
        .collect();
    let comp = db.component("HibernationControl");
    let dist = comp.map(hibernation).unwrap_or_default();
    let qs = comp.map(quality_distances).unwrap_or_default();

    let place = |name: &str| {
        data.layers
            .values()
            .flatten()
            .find(|e| e.name.eq_ignore_ascii_case(name))
            .map(|e| Vec3::from(e.at))
    };
    let route: Vec<Vec3> = ROUTE.iter().filter_map(|n| place(n)).collect();
    if route.len() < 2 {
        return Err("route places not found".into());
    }

    // Each model's bytes per level and bounding radius, read once.
    let mut model_info: HashMap<u32, Option<([usize; 4], f32)>> = HashMap::new();
    let mut cars = Vec::new();
    for (layer, entities) in &data.layers {
        let lower = layer.to_ascii_lowercase();
        if !only.is_empty() && !only.iter().any(|o| lower.contains(o.as_str())) {
            continue;
        }
        for e in entities {
            let Some(id) = e
                .template
                .as_ref()
                .and_then(|t| by_name.get(&t.to_ascii_lowercase()))
            else {
                continue;
            };
            if vehicles.contains_key(id) == props {
                continue;
            }
            let Some(&model) = models.get(id) else {
                continue;
            };
            let info = *model_info.entry(model).or_insert_with(|| {
                let mut bytes = [0usize; 4];
                let mut bound = 0.0;
                for level in 0..4u8 {
                    let d = source.model_at(model, level).ok()?;
                    bytes[usize::from(level)] =
                        d.base.len() + d.chunks.iter().map(Vec::len).sum::<usize>();
                    if level == 0 {
                        let m = d.parse().ok()?;
                        let b = m.info.bounds;
                        bound = (0..3)
                            .map(|i| (b.max[i] - b.min[i]).powi(2))
                            .sum::<f32>()
                            .sqrt()
                            * 0.5;
                    }
                }
                Some((bytes, bound))
            });
            let Some((bytes, bound)) = info else {
                continue;
            };
            cars.push(Car {
                model,
                at: Vec3::from(e.at),
                distance: dist.get(id).copied().unwrap_or(HIBERNATION_DEFAULT),
                q: qs.get(id).copied().unwrap_or_default(),
                bound,
                bytes,
                awake: false,
                band: 0,
            });
        }
    }
    println!(
        "placed {}: {} ({} models)",
        if props { "props" } else { "vehicles" },
        cars.len(),
        model_info.len()
    );

    let mb = |b: usize| b as f64 / 1e6;
    // Props: never asleep in the alpha; a model is in while any prop of it
    // is within the alpha's reach (800 m + 100 m), whole before, at the
    // finest level its props' bands ask for after.
    let prop_step = |viewer: Vec3, cars: &mut Vec<Car>| -> (usize, usize, usize) {
        let mut finest: HashMap<u32, (u8, [usize; 4])> = HashMap::new();
        let mut near = 0;
        for c in cars.iter_mut() {
            let d = (c.at - viewer).length();
            let flat = (c.at - viewer).with_y(0.0).length();
            c.band = quality_band(c.band.max(1), flat, d, f32::INFINITY, c.bound, c.q).max(1);
            if d > PROP_REACH {
                continue;
            }
            near += 1;
            let level = quality_level(c.band).unwrap_or(3);
            finest
                .entry(c.model)
                .and_modify(|f| f.0 = f.0.min(level))
                .or_insert((level, c.bytes));
        }
        let whole = finest.values().map(|f| f.1[0]).sum();
        let banded = finest.values().map(|f| f.1[usize::from(f.0)]).sum();
        (near, whole, banded)
    };
    let step = |viewer: Vec3, cars: &mut Vec<Car>| -> (usize, usize, usize) {
        if props {
            return prop_step(viewer, cars);
        }
        let (mut awake, mut whole, mut banded) = (0, 0, 0);
        for c in cars.iter_mut() {
            let flat = (c.at - viewer).with_y(0.0).length();
            c.awake = hibernation_awake(c.awake, flat, c.distance);
            if !c.awake {
                c.band = 0;
                continue;
            }
            let d = (c.at - viewer).length();
            c.band = quality_band(
                c.band.max(1),
                flat,
                d,
                c.distance * HIBERNATION_WAKE,
                c.bound,
                c.q,
            )
            .max(1);
            let level = quality_level(c.band).unwrap_or(3);
            awake += 1;
            whole += c.bytes[0];
            banded += c.bytes[usize::from(level)];
        }
        (awake, whole, banded)
    };
    let mut peak = (0usize, 0usize);
    let mut sum = (0usize, 0usize, 0usize);
    let mut at_places = Vec::new();
    for (k, pair) in route.windows(2).enumerate() {
        let (a, b) = (pair[0], pair[1]);
        let n = ((b - a).length() / 5.0).ceil().max(1.0) as usize;
        for s in 0..=n {
            let viewer = a.lerp(b, s as f32 / n as f32);
            let (awake, whole, banded) = step(viewer, &mut cars);
            peak = (peak.0.max(whole), peak.1.max(banded));
            sum = (sum.0 + whole, sum.1 + banded, sum.2 + 1);
            if s == 0 && k == 0 || s == n {
                at_places.push((awake, whole, banded));
            }
        }
    }
    for (i, (awake, whole, banded)) in at_places.iter().enumerate() {
        println!(
            "at {}: {awake} awake / within reach, whole models {:.1} MB, at their band's level {:.1} MB",
            ROUTE[i],
            mb(*whole),
            mb(*banded)
        );
    }
    println!(
        "over the route ({} steps): mean {:.1} MB whole vs {:.1} MB banded; peak {:.1} vs {:.1} MB",
        sum.2,
        mb(sum.0 / sum.2.max(1)),
        mb(sum.1 / sum.2.max(1)),
        mb(peak.0),
        mb(peak.1)
    );
    Ok(())
}
