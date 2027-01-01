//! `--pursuit-gun-check`: the gun of a pursuit's real gun jeep, headless,
//! with its gunner at it and after he is gone: how close together its
//! rounds leave, and whether any does with nobody at it.
//!
//! From the 360 code: a gun is fired by the fire control of whoever sits at
//! it, one for each mind (0x822B7C10 -> 0x822C95D8, at the mind's +0x5C),
//! from the weapons of his own seat (0x822EE6D8).

use std::collections::HashSet;

use m2_assets::model::MODEL_TYPE;
use m2_engine::road_ring::Arrival;
use m2_engine::{
    CatalogueEntry, CollisionShape, Install, Physics, StaticKey, Templates, VehicleSpec,
};
use m2_math::glam::{Quat, Vec3};

use crate::combat::{Arsenal, Combat, Field, Sound, Trigger};
use crate::npc::People;
use crate::player::Player;
use crate::pursuers::{Her, Kind, Pursuers};
use crate::scene::ParkedVehicle;

/// The jeep (from samples: its template has a driver and a gunner).
const JEEP: &str = "M151 .50Cal (VZ) (DriverGunner)";
/// The tick, seconds, and how many the gun has with its gunner at it and
/// after he is gone.
const DT: f32 = 1.0 / 60.0;
const MANNED: usize = 900;
const EMPTY: usize = 600;
/// How far before it she stands, metres.
const AWAY: f32 = 30.0;
/// Fewest rounds its gunner must fire for the check to say anything.
const ROUNDS: usize = 10;

/// The frames in which a round left the gun, one for each: with its gunner
/// at it, and then without him.
struct Fired {
    manned: Vec<usize>,
    empty: Vec<usize>,
}

/// Whether the jeep's gun keeps to its own rate, and is silent once its
/// gunner is gone.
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
    let Some((id, model)) = templates
        .id(JEEP)
        .and_then(|id| Some((id, templates.by_id(id)?.1.model?)))
    else {
        println!("pursuit-gun-check: FAIL no vehicle named {JEEP}");
        return Ok(false);
    };
    let data = source.model(model)?;
    let parsed = data.parse()?;
    let entry = CatalogueEntry {
        model,
        kind: "car".to_owned(),
        label: JEEP.to_owned(),
    };
    let Some(spec) = VehicleSpec::from_model(&entry, &parsed)
        .map(|s| s.with_chassis(&parsed, &data.base))
        .map(|s| s.tuned(templates.tuning.get(&id).copied()))
        .map(|s| templates.arm(s))
    else {
        println!("pursuit-gun-check: FAIL {JEEP} is no vehicle");
        return Ok(false);
    };
    let driver = m2_assets::name_hash("seat_driver");
    let Some(gap) = (spec.armed.iter())
        .find(|m| m.seat != driver && m.priority == 0)
        .map(|m| m.gap())
    else {
        println!("pursuit-gun-check: FAIL {JEEP} has no gunner's gun");
        return Ok(false);
    };
    let fired = chase(&spec, &templates.crew(JEEP));
    let ok = holds(&fired, gap);
    println!(
        "pursuit-gun-check: {} {} rounds with its gunner at the gun, {} of them sooner than its {gap:.2} s after the last, and {} with nobody at it",
        if ok { "PASS" } else { "FAIL" },
        fired.manned.len(),
        too_soon(&fired.manned, gap),
        fired.empty.len(),
    );
    Ok(ok)
}

/// How many of the rounds that left in `frames` followed the one before
/// sooner than `gap` seconds, a frame allowed.
fn too_soon(frames: &[usize], gap: f32) -> usize {
    let least = (gap / DT).floor() - 1.0;
    (frames.windows(2))
        .filter(|w| ((w[1] - w[0]) as f32) < least)
        .count()
}

/// Whether the gun fired with its gunner, by one trigger, and not without.
fn holds(fired: &Fired, gap: f32) -> bool {
    fired.manned.len() >= ROUNDS && too_soon(&fired.manned, gap) == 0 && fired.empty.is_empty()
}

/// A pursuit's car, a `spec` with `crew`, held [`AWAY`] m from her and
/// facing her, the pursuit and its guns stepped as the game does; its
/// gunners leave after [`MANNED`] ticks.
fn chase(spec: &VehicleSpec, crew: &[(String, String)]) -> Fired {
    let half = 2000.0;
    let ground = CollisionShape::mesh(
        &[
            Vec3::new(-half, 0.0, -half),
            Vec3::new(half, 0.0, -half),
            Vec3::new(half, 0.0, half),
            Vec3::new(-half, 0.0, half),
        ],
        &[[0, 1, 2], [0, 2, 3]],
    )
    .expect("a flat field");
    let mut physics = Physics::new();
    physics.add_static(StaticKey::Cell(1), &ground, Vec3::ZERO, Quat::IDENTITY);
    let at = Vec3::Y * 0.1;
    let body = physics.add_vehicle(spec, at, 0.0);
    physics.step(DT);
    let mut pursuers = Pursuers::default();
    let arrival = Arrival {
        at: Vec3::ZERO,
        facing: Vec3::Z,
        velocity: Vec3::ZERO,
    };
    let entity = pursuers.send(Kind::Car, "Vza", JEEP.to_owned(), arrival);
    let mut vehicles = vec![ParkedVehicle {
        spec: spec.clone(),
        model: crate::npc::empty_model(),
        id: Some(body),
        wrecked: false,
        guid: None,
        spot: Some((entity, Vec3::ZERO, 0.0)),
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
    let mut player = Player::new(0.0, AWAY, 0.0, None);
    for _ in 0..30 {
        player.update(&physics, Default::default(), DT);
    }
    let mut people = People::default();
    let gunships = crate::gunships::Gunships::default();
    let mut combat = Combat::default();
    let arsenal = Arsenal::default();
    let (mut manned, mut empty) = (Vec::new(), Vec::new());
    for tick in 0..MANNED + EMPTY {
        if tick == MANNED {
            let driver = m2_assets::name_hash("seat_driver");
            let crew = &mut vehicles[0].crew;
            crew.retain(|(seat, _)| crate::hijack::seat_hash(seat) == driver);
        }
        // She outlives it all, and it stays where it is: only who fires is
        // asked.
        combat.hp = combat.max_hp;
        physics.place_vehicle(body, at, Quat::IDENTITY);
        let her = player.character.position;
        let she = Her {
            forward: Vec3::Z,
            size: 0.0,
            vehicle: None,
            swimming: false,
        };
        pursuers.drive(
            &mut physics,
            &mut vehicles,
            her,
            Vec3::ZERO,
            false,
            she,
            |_| Vec::new(),
            &|_| Vec::new(),
            DT,
        );
        combat.ask_guns(&gunships, &pursuers);
        combat.pilot_view = Some((her + Vec3::Y, Vec3::NEG_Z));
        let mut f = Field {
            physics: &mut physics,
            player: &mut player,
            people: &mut people,
            vehicles: &mut vehicles,
            arsenal: &arsenal,
            explosives: &mut [],
        };
        combat.step(&mut f, Trigger::default(), DT);
        let rounds = (combat.take_sounds().iter())
            .filter(|s| matches!(s, Sound::Shot { .. }))
            .count();
        let to = if tick < MANNED {
            &mut manned
        } else {
            &mut empty
        };
        to.extend(std::iter::repeat_n(tick, rounds));
    }
    Fired { manned, empty }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The check's own scene, with a stand-in for the game's jeep: its gun is
    // one gunner's (0x822C95D8), and silent without him (0x822EE6D8).
    #[test]
    fn a_pursuits_jeep_fires_for_its_gunner_alone() {
        let seat = m2_assets::name_hash("seat_gunner");
        let mut spec = crate::npc::tests::tank(Default::default());
        (spec.kind, spec.tracked) = ("car".into(), false);
        spec.armed = vec![m2_engine::weapons::Mounted {
            seat,
            priority: 0,
            weapon: crate::combat::tests::gun(2, 300, false),
            nodes: Vec::new(),
        }];
        let crew = ["seat_driver", "seat_gunner"].map(|s| (s.to_owned(), "VZ Soldier".to_owned()));
        let fired = chase(&spec, &crew);
        let gap = spec.armed[0].gap();
        let soon = too_soon(&fired.manned, gap);
        assert!(
            holds(&fired, gap),
            "{} rounds, {soon} too soon, {} with nobody at it",
            fired.manned.len(),
            fired.empty.len()
        );
    }

    /// The check passes one gunner's fire alone: neither two triggers, nor
    /// an empty gun's, nor none at all.
    #[test]
    fn only_one_gunners_fire_passes() {
        let gap = 60.0 / 450.0;
        let once: Vec<usize> = (0..20).map(|k| k * 8).collect();
        let twice: Vec<usize> = once.iter().flat_map(|&t| [t, t]).collect();
        let says = |manned: &[usize], empty: &[usize]| {
            let fired = Fired {
                manned: manned.to_vec(),
                empty: empty.to_vec(),
            };
            holds(&fired, gap)
        };
        assert!(says(&once, &[]));
        assert!(!says(&twice, &[]), "two triggers");
        assert!(!says(&once, &[950]), "nobody at it");
        assert!(!says(&once[..5], &[]), "too few to say");
        assert!(!says(&[], &[]), "a silent gun");
    }
}
