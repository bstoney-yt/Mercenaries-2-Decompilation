//! `--gunship-pilot-check`: a pursuit's real helicopter, headless, with its
//! pilot and after he is shot: whether its guns fall silent and it sinks.
//!
//! From the 360 code: a pursuit's helicopter is steered and its guns fired
//! by its pilot's mind alone (0x822B1250, which goes on only in his kind of
//! seat); with no driver its stick is pushed ahead, sideways and down
//! (0x821A1DC0, 0x8218C370).

use std::collections::HashSet;

use m2_assets::model::MODEL_TYPE;
use m2_engine::vehicle::HELICOPTER;
use m2_engine::{
    CatalogueEntry, CollisionShape, Install, Physics, StaticKey, Templates, VehicleSpec,
};
use m2_math::glam::{Quat, Vec3};

use crate::combat::{Arsenal, Combat, Field, Sound, Trigger};
use crate::npc::People;
use crate::player::Player;
use crate::scene::ParkedVehicle;

/// The helicopter (from samples: an Alouette whose template has a pilot and
/// links guns to his seat).
const COPTER: &str = "Alouette3 Elite (Driver)";
/// The tick, seconds, and how many it has with its pilot and after him.
const DT: f32 = 1.0 / 60.0;
const MANNED: usize = 1800;
const EMPTY: usize = 900;
/// Where it comes in, she being at the origin, metres.
const FROM: Vec3 = Vec3::new(0.0, 60.0, 200.0);
/// Fewest rounds its pilot must fire for the check to say anything, and
/// how far it must sink without him, unless it is down, metres (the
/// check's own).
const ROUNDS: usize = 5;
const SINKS: f32 = 5.0;
/// Its origin this near the ground is down, metres (the check's own).
const DOWN: f32 = 5.0;

/// What was seen of it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seen {
    /// Rounds fired with its pilot, and after him.
    manned: usize,
    empty: usize,
    /// Its height as he is shot, and at the end.
    from: f32,
    to: f32,
}

impl Seen {
    /// Whether it fired with its pilot alone, and sank without him.
    fn holds(&self) -> bool {
        let sank = self.from - self.to >= SINKS || self.to < DOWN;
        self.manned >= ROUNDS && self.empty == 0 && sank
    }
}

/// Whether a pursuit's helicopter stops firing and sinks once its pilot is
/// shot.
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
        .id(COPTER)
        .and_then(|id| Some((id, templates.by_id(id)?.1.model?)))
    else {
        println!("gunship-pilot-check: FAIL no vehicle named {COPTER}");
        return Ok(false);
    };
    let data = source.model(model)?;
    let parsed = data.parse()?;
    let entry = CatalogueEntry {
        model,
        kind: HELICOPTER.to_owned(),
        label: COPTER.to_owned(),
    };
    let Some(spec) = VehicleSpec::from_model(&entry, &parsed)
        .map(|s| s.with_chassis(&parsed, &data.base))
        .map(|s| s.tuned(templates.tuning.get(&id).copied()))
        .map(|s| templates.arm(s))
    else {
        println!("gunship-pilot-check: FAIL {COPTER} is no vehicle");
        return Ok(false);
    };
    let Some(seen) = pursue(&spec, &templates.crew(COPTER)) else {
        println!("gunship-pilot-check: FAIL {COPTER} is gone before its pilot is shot");
        return Ok(false);
    };
    let ok = seen.holds();
    println!(
        "gunship-pilot-check: {} {} rounds with its pilot, {} after he is shot; from {:.1} m up then to {:.1} m in {:.0} s",
        if ok { "PASS" } else { "FAIL" },
        seen.manned,
        seen.empty,
        seen.from,
        seen.to,
        EMPTY as f32 * DT,
    );
    Ok(ok)
}

/// A pursuit's helicopter, a `spec` with `crew`, sent at her on a flat
/// field and stepped as the game does; its pilot's seat empties after
/// [`MANNED`] ticks, as [`crate::hijack`] empties it when he is shot.
/// `None` if it is not in play to the end.
fn pursue(spec: &VehicleSpec, crew: &[(String, String)]) -> Option<Seen> {
    let half = 2000.0;
    let ground = CollisionShape::mesh(
        &[
            Vec3::new(-half, 0.0, -half),
            Vec3::new(half, 0.0, -half),
            Vec3::new(half, 0.0, half),
            Vec3::new(-half, 0.0, half),
        ],
        &[[0, 1, 2], [0, 2, 3]],
    )?;
    let mut physics = Physics::new();
    physics.add_static(StaticKey::Cell(1), &ground, Vec3::ZERO, Quat::IDENTITY);
    physics.step(DT);
    let mut gunships = crate::gunships::Gunships::default();
    let entity = gunships.send("Vza", COPTER.to_owned(), FROM, Vec3::ZERO);
    let mut vehicles = vec![ParkedVehicle {
        spec: spec.clone(),
        model: crate::npc::empty_model(),
        id: None,
        wrecked: false,
        guid: None,
        spot: Some((entity, FROM, 0.0)),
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
    let mut player = Player::new(0.0, 0.0, 0.0, None);
    for _ in 0..30 {
        player.update(&physics, Default::default(), DT);
    }
    let mut people = People::default();
    let mut combat = Combat::default();
    let arsenal = Arsenal::default();
    let pilot = m2_assets::name_hash("seat_driver");
    let mut seen = Seen {
        manned: 0,
        empty: 0,
        from: 0.0,
        to: 0.0,
    };
    for tick in 0..MANNED + EMPTY {
        if tick == MANNED {
            let v = &mut vehicles[0];
            seen.from = physics.vehicle_transform(v.id?)?.w_axis.y;
            v.crew
                .retain(|(seat, _)| crate::hijack::seat_hash(seat) != pilot);
        }
        // She outlives it all: only what it does is asked.
        combat.hp = combat.max_hp;
        let her = player.character.position;
        let still = Vec3::ZERO;
        gunships.fly(&mut physics, &mut vehicles, her, still, None, || 0.5, DT);
        combat.pilot_shots = gunships.shots.clone();
        combat.pilot_view = Some((her + Vec3::Y, Vec3::Z));
        let mut f = Field {
            physics: &mut physics,
            player: &mut player,
            people: &mut people,
            vehicles: &mut vehicles,
            arsenal: &arsenal,
            explosives: &mut [],
        };
        combat.step(&mut f, Trigger::default(), DT);
        physics.step(DT);
        let rounds = (combat.take_sounds().iter())
            .filter(|s| matches!(s, Sound::Shot { .. }))
            .count();
        if tick < MANNED {
            seen.manned += rounds;
        } else {
            seen.empty += rounds;
        }
    }
    seen.to = physics.vehicle_transform(vehicles[0].id?)?.w_axis.y;
    Some(seen)
}

#[cfg(test)]
mod tests {
    use super::*;

    // The check's own scene, with a stand-in for the game's helicopter: it
    // fires for its pilot alone (0x822B1250) and sinks without him
    // (0x821A1DC0).
    #[test]
    fn a_pursuits_helicopter_falls_silent_with_its_pilot() {
        let mut spec = crate::combat::tests::gunship(0.0).spec;
        spec.tuning.flight = Some(m2_engine::tuning::FlightTuning::DEFAULT);
        let crew = [("seat_driver".to_owned(), "VZ Soldier".to_owned())];
        let seen = pursue(&spec, &crew).expect("in play");
        assert!(seen.holds(), "{seen:?}");
    }

    /// The check passes a helicopter that fires for its pilot alone and
    /// sinks without him: not one that fires or flies on, nor one that
    /// never fired.
    #[test]
    fn only_a_silent_and_sinking_helicopter_passes() {
        let says = |manned, empty, from, to| {
            Seen {
                manned,
                empty,
                from,
                to,
            }
            .holds()
        };
        assert!(says(40, 0, 30.0, 2.0));
        assert!(says(40, 0, 6.0, 2.0), "down already");
        assert!(!says(40, 1, 30.0, 2.0), "nobody's round");
        assert!(!says(40, 0, 30.0, 29.0), "flies on");
        assert!(!says(0, 0, 30.0, 2.0), "a silent gun");
    }
}
