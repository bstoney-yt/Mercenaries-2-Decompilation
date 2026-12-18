//! `--spray-check`: boats' own spray and wakes as they go over open water,
//! in the game's physics and without a world or a picture.

use std::collections::HashSet;

use m2_assets::model::MODEL_TYPE;
use m2_engine::particles::{Library, Particles};
use m2_engine::water_effects::WaterEffect;
use m2_engine::{
    CatalogueEntry, Install, Physics, Templates, VehicleControls, VehicleId, VehicleSpec,
};
use m2_math::glam::{Mat4, Vec3};

use crate::combat::FxTemplate;
use crate::game::water_effects_of;

const DT: f32 = 1.0 / 60.0;
/// How long each boat settles, dropped on the water, then lies still, goes
/// flat out and coasts, seconds.
const SETTLE: f32 = 20.0;
const STILL: f32 = 5.0;
const FLAT_OUT: f32 = 20.0;
const COAST: f32 = 60.0;

/// A boat on open water and the effects it gives off.
struct Run<'a> {
    physics: Physics,
    id: VehicleId,
    effects: &'a [(Mat4, WaterEffect)],
    lib: &'a Library,
    sim: Particles,
}

impl Run<'_> {
    /// Goes `seconds` with the throttle at `throttle`: its speed at the
    /// end, the records that ever showed, how many show at the end, and
    /// the most particles that lived.
    fn go(&mut self, throttle: f32, seconds: f32) -> (f32, HashSet<u64>, usize, usize) {
        let (mut ever, mut now, mut most, mut speed) = (HashSet::new(), 0, 0, 0.0);
        for _ in 0..(seconds / DT) as usize {
            let controls = VehicleControls {
                throttle,
                ..VehicleControls::default()
            };
            self.physics.drive(self.id, controls);
            self.physics.step(DT);
            let at = self.physics.vehicle_transform(self.id).unwrap_or_default();
            speed = self.physics.vehicle_velocity(self.id).length();
            let share = self.physics.boat_in_water(self.id).unwrap_or(0.0);
            now = 0;
            for fx in water_effects_of(0, self.effects, at, share, speed) {
                let (FxTemplate::Id(t), Some(key)) = (&fx.template, fx.hold) else {
                    continue;
                };
                now += 1;
                ever.insert(key);
                for &h in self.lib.of_template(*t) {
                    let before = self.sim.running();
                    self.sim.hold(self.lib, key, h, fx.at, 1.0);
                    if let Some((owner, place, turn)) = fx.owner {
                        self.sim.attach(before, owner, (place, turn));
                    }
                }
            }
            let (_, turn, place) = at.to_scale_rotation_translation();
            self.sim.follow(&|_| Some((place, turn)));
            self.sim.step(self.lib, DT);
            most = most.max(self.sim.live());
        }
        (speed, ever, now, most)
    }
}

/// Lies, drives and coasts each of several boats, and checks its spray
/// against its template's records: none lying still, flat out just those
/// its speed is between the speeds of, and none once it has slowed down
/// again (#1513: it was see-through balls at any speed over 4 m/s).
pub fn run(install: &Install) -> anyhow::Result<bool> {
    let mut source = install.open_world()?;
    let models: HashSet<u32> = {
        let index = source.archive().index();
        let all = index.assets().iter();
        all.filter(|a| index.type_hash(a) == MODEL_TYPE)
            .map(|a| a.name_hash)
            .collect()
    };
    let (templates, _) = Templates::read(&mut source, &models);
    let mut lib = Library::load(&mut source, templates.effects.clone())?;
    lib.runs = templates.effect_runs.clone();
    let mut ok = true;
    for boat in [
        "Fishing Boat",
        "RIB36 (VZ Driver)",
        "Jetski (Civ)",
        "Patrol Boat (VZ)",
        "Cutter (PR)",
    ] {
        let Some((id, model)) = templates
            .id(boat)
            .and_then(|id| Some((id, templates.by_id(id)?.1.model?)))
        else {
            println!("spray-check: FAIL no boat named {boat}");
            ok = false;
            continue;
        };
        let data = source.model(model)?;
        let parsed = data.parse()?;
        let entry = CatalogueEntry {
            model,
            kind: "boat".to_owned(),
            label: boat.to_owned(),
        };
        let Some(spec) = VehicleSpec::from_model(&entry, &parsed)
            .map(|s| s.with_chassis(&parsed, &data.base))
            .map(|s| s.tuned(templates.tuning.get(&id).copied()))
        else {
            println!("spray-check: FAIL {boat} is no vehicle");
            ok = false;
            continue;
        };
        let records = templates.water_effects_for(boat, model);
        let effects: Vec<(Mat4, WaterEffect)> = records
            .iter()
            .filter_map(|e| Some((e.place(&spec.node_names, &spec.rest)?, *e)))
            .collect();
        let mut physics = Physics::new();
        physics.set_water(0.0);
        let id = physics.add_vehicle(&spec, Vec3::new(0.0, 0.5, 0.0), 0.0);
        let mut run = Run {
            physics,
            id,
            effects: &effects,
            lib: &lib,
            sim: Particles::default(),
        };
        run.go(0.0, SETTLE);
        let (_, still, ..) = run.go(0.0, STILL);
        let (top, ever, shown, most) = run.go(1.0, FLAT_OUT);
        let (slow, _, left, _) = run.go(0.0, COAST);
        run.go(0.0, STILL);
        let gone = run.sim.live();
        let want = effects
            .iter()
            .filter(|(_, e)| e.min < top && top < e.max)
            .count();
        let pass = still.is_empty()
            && !ever.is_empty()
            && shown == want
            && most > 0
            && left == 0
            && gone == 0;
        ok &= pass;
        println!(
            "spray-check: {} {boat}: {} of {} records on its model; still {} show; \
             {top:.1} m/s: {shown} of {want} show, {} on the way, {most} particles at most; \
             slowed to {slow:.1} m/s: {left} show, {gone} particles left",
            if pass { "PASS" } else { "FAIL" },
            effects.len(),
            records.len(),
            still.len(),
            ever.len(),
        );
    }
    println!("spray-check: RESULT {}", if ok { "PASS" } else { "FAIL" });
    Ok(ok)
}
