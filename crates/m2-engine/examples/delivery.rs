//! A careless supply drop (`HeliDeliver` with `bCareless`, as
//! VzaCon001's weapon drop is ordered), and a careful one of an M151 (its
//! vehicle drop), flown by the game's Alouette3
//! Transport (VZ) with the 360's AI pilot: from a hover 60 m over a rise,
//! to a point 150 m off and 10 m lower (or as many as the second
//! argument says), its load either drawn under it
//! (no body) or a 150 kg crate hung on its winch cable as a body. Prints,
//! for each, its least height over the ground on the way, when and how
//! far across from the point it let go, and where it was at the end.
//!
//! ```text
//! cargo run --release -p m2-engine --example delivery -- "<install dir>"
//! ```
//!
//! Prints numbers only.

use std::path::Path;

use m2_assets::layer::{Layer, TEMPLATE_DB_TYPE};
use m2_engine::heli_pilot::{HeliPilot, Sight, Slung};
use m2_engine::physics::LoosePiece;
use m2_engine::physics::{LINK_MASS, LINK_RADIUS, MIN_LINKS_TO_HOOK};
use m2_engine::tuning::{DAMAGE_TABLE, DAMAGE_TABLE_TYPE, DamageTable, PilotTuning};
use m2_engine::{CatalogueEntry, CollisionShape, Install, Physics, StaticKey, VehicleSpec};
use m2_math::glam::{Mat4, Quat, Vec3};

const DT: f32 = 1.0 / 60.0;
const NAME: &str = "Alouette3 Transport (VZ)";
const CARGO: &str = "M151 Softtop (VZ)";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let Some(root) = std::env::args().nth(1) else {
        eprintln!("usage: delivery <install dir>");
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
    // How much lower the point is than the rise, m (VzaCon001's: about
    // 80 under where its helicopter hooks).
    let lower: f32 = std::env::args()
        .nth(2)
        .and_then(|a| a.parse().ok())
        .unwrap_or(10.0);
    for load in [Load::Drawn, Load::Cable, Load::Crate] {
        fly(&spec, load, true, lower);
    }
    fly(&spec, Load::Vehicle(&car), false, lower);
    Ok(())
}

/// What it carries.
#[derive(Clone, Copy)]
enum Load<'a> {
    /// A load drawn under it, no body, no cable.
    Drawn,
    /// The same with its cable paid out.
    Cable,
    /// A 150 kg crate as a body on the cable.
    Crate,
    /// A vehicle on the cable.
    Vehicle(&'a VehicleSpec),
}

impl Load<'_> {
    fn name(self) -> &'static str {
        match self {
            Load::Drawn => "load drawn, no cable",
            Load::Cable => "load drawn, cable paid out",
            Load::Crate => "crate body on the cable",
            Load::Vehicle(_) => "M151 on the cable",
        }
    }
}

/// The ground: a rise at 0 m up to 100 m along +z, then `lower` m lower.
fn ground(p: &mut Physics, lower: f32) {
    for (key, top, z0, z1) in [(1, 0.0, -500.0, 100.0), (2, -lower, 100.0, 800.0)] {
        let half = Vec3::new(500.0, 5.0, (z1 - z0) * 0.5);
        p.add_static(
            StaticKey::Cell(key),
            &CollisionShape::cuboid(half),
            Vec3::new(0.0, top - 5.0, (z0 + z1) * 0.5),
            Quat::IDENTITY,
        );
    }
    p.step(DT);
}

fn ground_at(z: f32, lower: f32) -> f32 {
    if z < 100.0 { 0.0 } else { -lower }
}

/// Where the cargo is and how far its underside is under its origin.
enum Hung {
    Crate(m2_engine::physics::DebrisId),
    Vehicle(m2_engine::VehicleId, f32),
}

fn fly(spec: &VehicleSpec, load: Load, careless: bool, lower: f32) {
    let mut p = Physics::new();
    ground(&mut p, lower);
    let start = Vec3::new(0.0, 60.0, 0.0);
    let vid = p.add_vehicle_turned(spec, start, Quat::IDENTITY);
    p.set_ai_pilot(vid, true);
    p.start_rotor(vid);
    let flight = spec
        .tuning
        .flight_ai
        .or(spec.tuning.flight)
        .expect("flight");
    let mut pilot = HeliPilot::new(spec.tuning.pilot.unwrap_or(PilotTuning::DEFAULT), &flight);
    let (lo, hi) = spec.hull;
    let size = (hi.y - lo.y, (hi.x - lo.x).max(hi.z - lo.z));
    let half_wide = size.1 * 0.5;
    let winch = Vec3::new(0.0, lo.y, 0.0);
    let crate_half = Vec3::new(0.6, 0.5, 0.6);
    let cable = (!matches!(load, Load::Drawn)).then(|| {
        let c = p
            .add_cable(vid, winch, LINK_RADIUS, LINK_MASS)
            .expect("cable");
        p.cable_pay_out(c, MIN_LINKS_TO_HOOK);
        c
    });
    let hook = cable.and_then(|c| p.cable_hook(c)).unwrap_or(start);
    let hung = match load {
        Load::Crate => {
            let piece = LoosePiece::block(None, Vec3::ZERO, crate_half, 150.0);
            let at = hook - Vec3::Y * (crate_half.y + 0.4);
            let d = p.add_prop_body(&piece, Mat4::from_translation(at), false);
            assert!(p.cable_attach_debris(cable.unwrap(), d, Vec3::Y * crate_half.y));
            Some(Hung::Crate(d))
        }
        Load::Vehicle(car) => {
            let (clo, chi) = car.hull;
            let at = hook - Vec3::Y * (chi.y + 0.4);
            let v = p.add_vehicle_turned(car, at, Quat::IDENTITY);
            assert!(p.cable_attach(cable.unwrap(), v, Vec3::Y * chi.y));
            Some(Hung::Vehicle(v, -clo.y))
        }
        _ => None,
    };
    let target = Vec3::new(0.0, -lower, 150.0);
    let mut least = f32::INFINITY;
    let mut let_go = None;
    for i in 0..(120.0 / DT) as usize {
        let t = (i + 1) as f32 * DT;
        let Some(mt) = p.vehicle_transform(vid) else {
            break;
        };
        let (_, turn, at) = mt.to_scale_rotation_translation();
        let v = p.vehicle_velocity(vid);
        let ground = p.ground_under(vid, at);
        let (load_at, under) = match hung {
            Some(Hung::Crate(d)) => (
                p.debris_place(d).map_or(at, |m| m.w_axis.truncate()),
                crate_half.y,
            ),
            Some(Hung::Vehicle(c, under)) => (
                p.vehicle_transform(c).map_or(at, |m| m.w_axis.truncate()),
                under,
            ),
            None => (at - Vec3::Y * 7.0, crate_half.y),
        };
        pilot.load = let_go.is_none().then_some(Slung {
            at: load_at,
            below: at.y - (load_at.y - under),
            under: (load_at - at).with_y(0.0).length() < 2.0,
            velocity: v,
            mass: match load {
                Load::Vehicle(c) => c.mass,
                _ => 150.0,
            },
        });
        pilot.airborne = p.helicopter_airborne(vid).unwrap_or(true);
        pilot.sense(at, turn, v, ground, DT);
        least = least.min(at.y + lo.y - ground_at(at.z, lower));
        let (stick, gone) = {
            let mut sight = Sight {
                physics: &p,
                own: vid,
                trees: None,
            };
            pilot.deliver(target, 0.5, careless, half_wide, size, &mut sight, DT)
        };
        if gone && let_go.is_none() {
            let across = (target - load_at).with_y(0.0).length();
            let_go = Some((t, across, load_at));
            if let Some(c) = cable {
                p.cable_detach(c);
            }
        }
        p.pilot_helicopter(vid, stick);
        p.step(DT);
        if i % 300 == 299 {
            println!(
                "  {} {t:.0} s: at {at:.1}, {:.1} m over the ground, load {load_at:.1}, clearance {:.1}, stick {stick:?}",
                load.name(),
                at.y + lo.y - ground_at(at.z, lower),
                pilot.clearance
            );
        }
    }
    if let Some(Hung::Crate(d)) = hung
        && let Some(down) = p.debris_place(d).map(|m| m.w_axis.truncate())
    {
        println!(
            "  the crate lies at {down:.1}, {:.1} m across from the point",
            (target - down).with_y(0.0).length()
        );
    }
    let end = p
        .vehicle_transform(vid)
        .map_or(Vec3::NAN, |m| m.w_axis.truncate());
    println!(
        "{}: least {least:.1} m over the ground; let go {}; at the end {end:.1}",
        load.name(),
        let_go.map_or("never".to_owned(), |(t, a, at)| format!(
            "at {t:.1} s, {a:.1} m across, the load at {at:.1}"
        ))
    );
}
