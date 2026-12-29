//! `--crew-gun-check`: real vehicles of the army with their templates' own
//! crews, headless, and which of their guns fire at her.

use std::collections::{BTreeSet, HashSet};

use m2_assets::model::MODEL_TYPE;
use m2_engine::vehicle::BOAT;
use m2_engine::{
    CatalogueEntry, CollisionShape, Install, Physics, StaticKey, Templates, VehicleSpec,
};
use m2_math::glam::{Quat, Vec3};

use crate::combat::{Arsenal, Combat, Field, Trigger};
use crate::npc::People;
use crate::player::Player;
use crate::scene::ParkedVehicle;

/// The tick, seconds, and how many a vehicle has to fire in from each side.
const DT: f32 = 1.0 / 60.0;
const TICKS: u32 = 900;
/// How far from it she stands, metres.
const AWAY: f32 = 30.0;

/// The vehicles, their kinds, and whether a gunner of theirs must fire: the
/// patrol boat with a driver alone (PmcCon002's two), the same boat with
/// its whole crew, and a jeep with its gunner.
const VEHICLES: [(&str, &str, bool); 3] = [
    ("Type 14310 (Driver)", BOAT, false),
    ("Type 14310 (Full)", BOAT, true),
    ("M151 .50Cal (VZ) (DriverGunner)", "car", true),
];

/// Stands her on each side of each vehicle in turn: only the guns of seats
/// its template's `Rider` records fill may fire (0x822EE6D8, 0x82408C30).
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
    let ground = flat_ground().ok_or_else(|| anyhow::anyhow!("no ground"))?;
    let mut ok = true;
    for (name, kind, gunner_fires) in VEHICLES {
        let Some((id, model)) = templates
            .id(name)
            .and_then(|id| Some((id, templates.by_id(id)?.1.model?)))
        else {
            println!("crew-gun-check: no vehicle named {name}");
            ok = false;
            continue;
        };
        let data = source.model(model)?;
        let parsed = data.parse()?;
        let entry = CatalogueEntry {
            model,
            kind: kind.to_owned(),
            label: name.to_owned(),
        };
        let Some(spec) = VehicleSpec::from_model(&entry, &parsed)
            .map(|s| s.with_chassis(&parsed, &data.base))
            .map(|s| s.tuned(templates.tuning.get(&id).copied()))
            .map(|s| templates.arm(s))
        else {
            println!("crew-gun-check: {name} is no vehicle");
            ok = false;
            continue;
        };
        let crew = templates.crew(name);
        let seated: BTreeSet<u32> = crew
            .iter()
            .map(|(seat, _)| crate::hijack::seat_hash(seat))
            .collect();
        let armed: BTreeSet<u32> = spec.armed.iter().map(|m| m.seat).collect();
        let mut fired = BTreeSet::new();
        for side in [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z] {
            fired.append(&mut guns_fired(&spec, &crew, &ground, side * AWAY));
        }
        let driver = m2_assets::name_hash("seat_driver");
        let empty = fired.difference(&seated).count();
        let good = holds(&armed, &seated, &fired, driver, gunner_fires);
        ok &= good;
        println!(
            "crew-gun-check: {name}: {} of {} armed seats manned, {} fired at her, {empty} of them with nobody at the gun: {}",
            armed.intersection(&seated).count(),
            armed.len(),
            fired.len(),
            if good { "good" } else { "bad" },
        );
    }
    println!("crew-gun-check: {}", if ok { "PASS" } else { "FAIL" });
    Ok(ok)
}

/// A flat field, wide enough for all of it.
fn flat_ground() -> Option<CollisionShape> {
    let half = 2000.0;
    CollisionShape::mesh(
        &[
            Vec3::new(-half, 0.0, -half),
            Vec3::new(half, 0.0, -half),
            Vec3::new(half, 0.0, half),
            Vec3::new(-half, 0.0, half),
        ],
        &[[0, 1, 2], [0, 2, 3]],
    )
}

/// Whether the guns that `fired` show the rule: none with nobody at it, and
/// some gun with somebody, a gunner's if `gunner_fires`. A vehicle put there
/// for its empty guns must have one: it proves nothing without.
fn holds(
    armed: &BTreeSet<u32>,
    seated: &BTreeSet<u32>,
    fired: &BTreeSet<u32>,
    driver: u32,
    gunner_fires: bool,
) -> bool {
    let shown = if gunner_fires {
        fired.iter().any(|&s| s != driver)
    } else {
        !fired.is_empty() && !armed.is_subset(seated)
    };
    shown && fired.is_subset(seated)
}

/// The seats whose guns fire in [`TICKS`] with her standing at `her`.
fn guns_fired(
    spec: &VehicleSpec,
    crew: &[(String, String)],
    ground: &CollisionShape,
    her: Vec3,
) -> BTreeSet<u32> {
    let mut physics = Physics::new();
    physics.add_static(StaticKey::Cell(1), ground, Vec3::ZERO, Quat::IDENTITY);
    let body = physics.add_vehicle(spec, Vec3::Y * 0.1, 0.0);
    physics.step(DT);
    let mut vehicles = vec![ParkedVehicle {
        spec: spec.clone(),
        model: crate::npc::empty_model(),
        id: Some(body),
        wrecked: false,
        guid: None,
        spot: None,
        crew: crew.to_vec(),
        turret: 0.0,
        hijack_nodes: Vec::new(),
        door_turns: Vec::new(),
        gun: 0.0,
        aims: Vec::new(),
        rolled: 0.0,
        fake_wheels: None,
        fired: 0,
        mg_fired: 0,
        mount_fired: Vec::new(),
        damage: 0.0,
        hit: 0.0,
        parts: None,
        loose: Vec::new(),
        debris_thrown: false,
        gone: false,
    }];
    let mut player = Player::new(her.x, her.z, 0.0, None);
    for _ in 0..30 {
        player.update(&physics, Default::default(), DT);
    }
    let mut people = People::default();
    let mut combat = Combat::default();
    let arsenal = Arsenal::default();
    let mut fired = BTreeSet::new();
    for _ in 0..TICKS {
        // She outlives it all: only who fires is asked.
        combat.hp = combat.max_hp;
        let mut f = Field {
            physics: &mut physics,
            player: &mut player,
            people: &mut people,
            vehicles: &mut vehicles,
            arsenal: &arsenal,
            explosives: &mut [],
        };
        combat.step(&mut f, Trigger::default(), DT);
        fired.extend(combat.crew_seats_firing(0, &vehicles[0]));
    }
    fired
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The check sees a gunner's gun fire, and an empty one stay silent.
    #[test]
    fn a_gunners_gun_is_seen_to_fire() {
        let gunner = m2_assets::name_hash("seat_gunner");
        let mut spec = crate::npc::tests::tank(m2_engine::tuning::VehicleTuning::default());
        spec.kind = "car".into();
        spec.armed = vec![m2_engine::weapons::Mounted {
            seat: gunner,
            priority: 0,
            weapon: crate::combat::tests::gun(2, 500, false),
            nodes: Vec::new(),
        }];
        let crew = |seats: &[&str]| -> Vec<(String, String)> {
            let who = |s: &&str| (s.to_string(), "VZ Soldier".to_owned());
            seats.iter().map(who).collect()
        };
        let ground = flat_ground().unwrap();
        let ahead = Vec3::Z * AWAY;
        let fired = |seats: &[&str]| guns_fired(&spec, &crew(seats), &ground, ahead);
        assert_eq!(fired(&["seat_driver", "seat_gunner"]), [gunner].into());
        assert!(fired(&["seat_driver"]).is_empty());
    }

    /// The driver-only boat passes only if it has an empty gun to stay
    /// silent and its driver was seen to fire.
    #[test]
    fn a_silent_or_unarmed_boat_proves_nothing() {
        const DRIVER: u32 = 1;
        let set = |s: &[u32]| s.iter().copied().collect::<BTreeSet<u32>>();
        let boat = |armed: &[u32], fired: &[u32]| {
            holds(&set(armed), &set(&[DRIVER]), &set(fired), DRIVER, false)
        };
        assert!(boat(&[DRIVER, 2, 3], &[DRIVER]));
        assert!(!boat(&[DRIVER, 2, 3], &[DRIVER, 2]), "an empty gun fired");
        assert!(!boat(&[DRIVER, 2, 3], &[]), "nothing fired");
        assert!(!boat(&[DRIVER], &[DRIVER]), "no empty gun");
        let full = |fired: &[u32]| {
            let seats = set(&[DRIVER, 2]);
            holds(&seats, &seats, &set(fired), DRIVER, true)
        };
        assert!(full(&[2]));
        assert!(!full(&[DRIVER]), "no gunner fired");
    }
}
