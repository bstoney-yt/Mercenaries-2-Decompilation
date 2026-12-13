//! VzaCon001's two drops flown headless on the island itself by the
//! game's Alouette3 Transport (VZ): the vehicle drop (an M151 Softtop
//! (VZ) on 7 links of its winch cable, careful, from [-1343.3, 54.7,
//! 3054.9] to [-1366.6, -14.3, 2935.6]; second argument `vehicle`) or
//! the weapon crate (150 kg, careless, from [-1336.6, 47.5, 2740.0] to
//! [-1472.6, -35.4, 2677.0]; `crate`), with the terrain cells and placed
//! objects within 250 m of the point put up as static shapes (each
//! object whole, as the landing probe puts them).
//! Prints its place, its sweep and what it met each second, and when and
//! how far across it let go.
//!
//! ```text
//! cargo run --release -p m2-engine --example deliveryspot -- "<install dir>" vehicle|crate[-stall] [seconds]
//! ```
//!
//! Prints numbers only.

use std::collections::HashMap;
use std::path::Path;

use m2_assets::layer::{Layer, TEMPLATE_DB_TYPE};
use m2_assets::{model::Model, ucfx::Ucfx};
use m2_engine::heli_pilot::{HeliPilot, Sight, Slung};
use m2_engine::physics::{LINK_MASS, LINK_RADIUS, MIN_LINKS_TO_HOOK};
use m2_engine::tuning::{DAMAGE_TABLE, DAMAGE_TABLE_TYPE, DamageTable, PilotTuning};
use m2_engine::world::{WorldIndex, square_distance, terrain_cell};
use m2_engine::{CatalogueEntry, CollisionShape, Install, Physics, StaticKey, VehicleSpec};
use m2_math::glam::{Quat, Vec3};

const DT: f32 = 1.0 / 60.0;
const NAME: &str = "Alouette3 Transport (VZ)";
const CARGO: &str = "M151 Softtop (VZ)";
/// The vehicle drop's start and point; the weapon crate's (careless).
/// Where the checks' helicopters stuck, on the ground, and their loads
/// (the vehicle's, the crate's).
const STALLS: [(Vec3, Vec3); 2] = [
    (
        Vec3::new(-1384.9, -11.1, 2883.4),
        Vec3::new(-1386.5, -13.0, 2881.0),
    ),
    (
        Vec3::new(-1359.8, -37.1, 2707.4),
        Vec3::new(-1359.1, -37.3, 2706.7),
    ),
];
const DROPS: [(Vec3, Vec3, bool); 2] = [
    (
        Vec3::new(-1343.3, 54.7, 3054.9),
        Vec3::new(-1366.6, -14.3, 2935.6),
        false,
    ),
    (
        Vec3::new(-1336.6, 47.5, 2740.0),
        Vec3::new(-1472.6, -35.4, 2677.0),
        true,
    ),
];
const REACH: f32 = 250.0;
/// m2-alpha's `INBOUND_LONGEST`.
const LONGEST: f32 = 180.0;

fn shape_of<R: std::io::Read + std::io::Seek>(
    shapes: &mut HashMap<u32, Option<CollisionShape>>,
    source: &mut m2_engine::assets::AssetSource<R>,
    model: u32,
) -> Option<CollisionShape> {
    shapes
        .entry(model)
        .or_insert_with(|| {
            let d = source.model(model).ok()?;
            let m = Model::parse(&d.base).ok()?;
            let phy2 = Ucfx::parse(&d.base)
                .ok()
                .and_then(|u| u.top_level(*b"PHY2").map(<[u8]>::to_vec));
            CollisionShape::for_model(&m, phy2.as_deref(), 0)
        })
        .clone()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let Some(root) = std::env::args().nth(1) else {
        eprintln!("usage: deliveryspot <install dir> vehicle|crate[-stall] [seconds]");
        std::process::exit(2);
    };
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
    let damage = source
        .asset(m2_assets::name_hash(DAMAGE_TABLE), DAMAGE_TABLE_TYPE)
        .ok()
        .and_then(|d| DamageTable::parse(&d));
    let tuning = m2_engine::tuning::read(&db, damage.as_ref());
    let models = db.hashes("ModelName");
    let mut spec_of = |name: &str, kind: &str| -> Option<VehicleSpec> {
        let id = names.iter().find(|(_, n)| **n == name).map(|(i, _)| *i)?;
        let model = *models.get(&id)?;
        let d = source.model(model).ok()?;
        let m = d.parse().ok()?;
        let entry = CatalogueEntry {
            model,
            kind: kind.to_owned(),
            label: name.to_owned(),
        };
        Some(
            VehicleSpec::from_model(&entry, &m)?
                .with_chassis(&m, &d.base)
                .tuned(tuning.get(&id).copied()),
        )
    };
    let spec = spec_of(NAME, m2_engine::vehicle::HELICOPTER).ok_or("no Alouette3")?;
    let car = spec_of(CARGO, "car").ok_or("no M151")?;
    let mode = std::env::args().nth(2).unwrap_or_default();
    let crate_drop = mode.starts_with("crate");
    let (mut start, point, careless) = DROPS[usize::from(crate_drop)];
    // Where a check left it stuck: the helicopter and its load on the
    // ground (#1363's 54fb11c4 vehicle run at 61 s, 65326500 crate run at
    // 60 s).
    let mut lying = None;
    if mode.ends_with("-stall") {
        let (heli, load) = STALLS[usize::from(crate_drop)];
        start = heli;
        lying = Some(load);
    }
    let seconds: f32 = std::env::args()
        .nth(3)
        .and_then(|a| a.parse().ok())
        .unwrap_or(LONGEST);

    let mut physics = Physics::new();
    let index = WorldIndex::build(&mut source)?;
    let mut shapes: HashMap<u32, Option<CollisionShape>> = HashMap::new();
    let (mut cells, mut objects) = (0, 0);
    for (&h, &c) in &index.cells {
        if square_distance(c, point.x, point.z) > REACH {
            continue;
        }
        if let Ok(mesh) = terrain_cell(&mut source, h, c)
            && let Some(col) = &mesh.collision
        {
            physics.add_static(StaticKey::Cell(h), col, mesh.origin, Quat::IDENTITY);
            cells += 1;
        }
    }
    for (i, o) in index.objects.iter().enumerate() {
        if (o.position - point).with_y(0.0).length() > REACH {
            continue;
        }
        if let Some(s) = shape_of(&mut shapes, &mut source, o.model) {
            physics.add_static(StaticKey::Object(i), &s, o.position, o.rotation);
            objects += 1;
        }
    }
    physics.step(DT);
    println!("{cells} terrain cells, {objects} objects within {REACH} m");
    fly(
        &mut physics,
        &spec,
        (!crate_drop).then_some(&car),
        (start, point, careless),
        lying,
        seconds,
    );
    Ok(())
}

fn fly(
    p: &mut Physics,
    spec: &VehicleSpec,
    car: Option<&VehicleSpec>,
    (start, point, careless): (Vec3, Vec3, bool),
    lying: Option<Vec3>,
    seconds: f32,
) {
    // It turns to its point from the start (as the log's first lines show it heading).
    let to = (point - start).with_y(0.0);
    let turn = Quat::from_rotation_y(to.x.atan2(to.z));
    let heli = p.add_vehicle_turned(spec, start, turn);
    p.set_ai_pilot(heli, true);
    p.start_rotor(heli);
    let flight = spec
        .tuning
        .flight_ai
        .or(spec.tuning.flight)
        .expect("flight");
    let mut pilot = HeliPilot::new(spec.tuning.pilot.unwrap_or(PilotTuning::DEFAULT), &flight);
    let (lo, hi) = spec.hull;
    let size = (hi.y - lo.y, (hi.x - lo.x).max(hi.z - lo.z));
    let cable = p
        .add_cable(heli, Vec3::new(0.0, lo.y, 0.0), LINK_RADIUS, LINK_MASS)
        .expect("cable");
    p.cable_pay_out(cable, MIN_LINKS_TO_HOOK);
    let hook = p.cable_hook(cable).expect("hook");
    // The load's body, how far its underside is under its origin, its mass.
    enum Hung {
        Vehicle(m2_engine::VehicleId),
        Crate(m2_engine::physics::DebrisId),
    }
    let (hung, low, mass) = match car {
        Some(car) => {
            let top = car.hull.1.y;
            let at = lying.map_or(hook - Vec3::Y * (top + 0.4), |l| l + Vec3::Y * 0.3);
            let v = p.add_vehicle_turned(car, at, turn);
            assert!(p.cable_attach(cable, v, Vec3::Y * top));
            (Hung::Vehicle(v), car.hull.0.y, car.mass)
        }
        None => {
            let half = Vec3::new(0.6, 0.5, 0.6);
            let piece = m2_engine::physics::LoosePiece::block(None, Vec3::ZERO, half, 150.0);
            let at = lying.map_or(hook - Vec3::Y * (half.y + 0.4), |l| l + Vec3::Y * 0.3);
            let d = p.add_prop_body(&piece, m2_math::glam::Mat4::from_translation(at), false);
            assert!(p.cable_attach_debris(cable, d, Vec3::Y * half.y));
            (Hung::Crate(d), -half.y, 150.0)
        }
    };
    for i in 0..(seconds / DT) as usize {
        let t = (i + 1) as f32 * DT;
        let m = p.vehicle_transform(heli).expect("heli");
        let (_, turn, at) = m.to_scale_rotation_translation();
        let velocity = p.vehicle_velocity(heli);
        let lm = match hung {
            Hung::Vehicle(v) => p.vehicle_transform(v).expect("load"),
            Hung::Crate(d) => p.debris_place(d).expect("load"),
        };
        let (_, lturn, load_at) = lm.to_scale_rotation_translation();
        let under = (lturn * Vec3::Y * low + load_at).y;
        pilot.load = Some(Slung {
            at: load_at,
            below: at.y - under,
            under: true,
            velocity,
            mass,
        });
        pilot.airborne = p.helicopter_airborne(heli).unwrap_or(true);
        let ground = p.ground_under(heli, at);
        pilot.sense(at, turn, velocity, ground, DT);
        let (stick, gone) = {
            let mut sight = Sight {
                physics: p,
                own: heli,
                trees: None,
            };
            pilot.deliver(point, 0.5, careless, size.1 * 0.5, size, &mut sight, DT)
        };
        if i % 60 == 59 || gone {
            let met = pilot
                .swept
                .map_or("none".to_owned(), |(o, turn, half, way, max, made)| {
                    let what = p
                        .cast_box_pilot_met(o, turn, half, way, max, Some(heli))
                        .map_or("nothing".to_owned(), |(t, w)| format!("{w} at {t:.1} m"));
                    format!(
                        "swept {max:.1} m, made {made:.2}: {what}, box half {half:.1} at {o:.1}"
                    )
                });
            println!(
                "{t:5.1} s: at {at:.1} v {velocity:.1}, {:.1} m across, load {load_at:.1}, clearance {:.1}, stick lift {:.2} ahead {:.2}; sweep {met}; blocked {:.2} steer climb {:.2}",
                (point - at).with_y(0.0).length(),
                pilot.clearance,
                stick.lift,
                stick.ahead,
                pilot.blocked,
                pilot.steer_climb,
            );
        }
        if gone {
            println!(
                "let go at {t:.1} s, the load {:.1} m across from the point{}",
                (point - load_at).with_y(0.0).length(),
                if careless {
                    format!(
                        " (careless: helicopter {:.1} m across, landing reckoned {:.1} m across)",
                        (point - at).with_y(0.0).length(),
                        (point
                            - m2_engine::heli_pilot::careless_landing(pilot.load.unwrap(), point))
                        .with_y(0.0)
                        .length()
                    )
                } else {
                    String::new()
                }
            );
            return;
        }
        p.pilot_helicopter(heli, stick);
        p.step(DT);
    }
    println!("never let go in {seconds} s (late)");
}
