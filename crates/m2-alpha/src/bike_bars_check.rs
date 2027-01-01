//! `--bike-bars-check`: real motorbikes with their templates' own wheel
//! records, headless, and whether their handlebars are drawn turning with
//! the front wheel.

use std::collections::HashSet;

use m2_assets::model::MODEL_TYPE;
use m2_engine::{CatalogueEntry, Install, Templates, VehicleSpec};
use m2_math::glam::{Mat4, Vec3};

/// The motorbikes and the node their front wheel's `_CarWheel` record turns
/// by the steering (`VisYawBone`, from the 360 data): their handlebars.
const BIKES: [(&str, u32); 6] = [
    ("Scooter", 0xc60a_d5a4),
    ("Scooter_OC021", 0xc60a_d5a4),
    ("Sportbike (Civ)", 0xc60a_d5a4),
    ("Chopper", 0x6dce_6593),
    ("Mattias Chopper", 0x94b6_b38b),
    ("Offroad Motorcycle (GR)", 0x94b6_b38b),
];

/// The three-wheeled one, told but not judged: its four drawn wheels are
/// found another way.
const SIDECAR: (&str, u32) = ("Sidecar Motorcycle", 0x94b6_b38b);

/// How far the front wheel is steered, radians, and how near the bars must
/// come to it.
const STEER: f32 = 0.5;
const NEAR: f32 = 0.01;

/// Steers each motorbike's front wheel both ways: its bars must be drawn
/// turned as far, in their place (0x824157E0, 0x82415908).
pub fn run(install: &Install) -> anyhow::Result<bool> {
    let mut source = install.open_world()?;
    let models: HashSet<u32> = {
        let index = source.archive().index();
        (index.assets().iter())
            .filter(|a| index.type_hash(a) == MODEL_TYPE)
            .map(|a| a.name_hash)
            .collect()
    };
    let (templates, _) = Templates::read(&mut source, &models);
    let mut ok = true;
    for (name, bars) in BIKES.into_iter().chain([SIDECAR]) {
        let judged = name != SIDECAR.0;
        let model = (templates.id(name)).and_then(|id| templates.by_id(id)?.1.model);
        let Some(model) = model else {
            println!("bike-bars-check: no vehicle named {name}");
            ok &= !judged;
            continue;
        };
        let data = source.model(model)?;
        let entry = CatalogueEntry {
            model,
            kind: "car".to_owned(),
            label: name.to_owned(),
        };
        let Some(spec) = VehicleSpec::from_model(&entry, &data.parse()?)
            .map(|s| s.with_car_wheels(templates.car_wheels_for(name, model)))
        else {
            println!("bike-bars-check: {name} is no vehicle");
            ok &= !judged;
            continue;
        };
        let turned = [STEER, -STEER].map(|steer| turned(&spec, bars, steer));
        let good = follow(&turned);
        ok &= good || !judged;
        println!(
            "bike-bars-check: {name}: steered {:.0} degrees each way, the bars {bars:08x} are drawn at {turned:.1?} degrees: {}",
            STEER.to_degrees(),
            match (good, judged) {
                (true, _) => "good",
                (false, true) => "bad",
                (false, false) => "not turning (not judged)",
            },
        );
    }
    println!("bike-bars-check: {}", if ok { "PASS" } else { "FAIL" });
    Ok(ok)
}

/// How far the node named `bars` is drawn turned about its own y axis,
/// degrees, left positive, with the front wheel steered `steer` radians;
/// `None` if the model has no such node or it is drawn out of its place.
fn turned(spec: &VehicleSpec, bars: u32, steer: f32) -> Option<f32> {
    let node = spec.node_names.iter().position(|&n| n == bars)?;
    let wheels: Vec<(f32, f32)> = (spec.ground_wheels().iter())
        .map(|w| (if w.steers { steer } else { 0.0 }, 0.0))
        .collect();
    let rest: Mat4 = *spec.rest.get(node)?;
    let drawn = *spec.posed_nodes(&wheels, 0.0, 0.0, 0.0).get(node)?;
    let moved = drawn.w_axis.truncate().distance(rest.w_axis.truncate());
    let (axis, angle) = (drawn * rest.inverse())
        .to_scale_rotation_translation()
        .1
        .to_axis_angle();
    let up: Vec3 = rest.y_axis.truncate();
    let angle = if axis.dot(up) < 0.0 { -angle } else { angle };
    (moved < NEAR).then(|| angle.to_degrees())
}

/// Whether the bars turned as far as the wheel, each way.
fn follow(turned: &[Option<f32>; 2]) -> bool {
    (turned.iter().zip([STEER, -STEER]))
        .all(|(t, want)| t.is_some_and(|t| (t.to_radians() - want).abs() < NEAR))
}
