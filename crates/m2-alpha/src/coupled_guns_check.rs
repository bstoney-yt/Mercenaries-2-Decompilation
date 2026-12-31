//! `--coupled-guns-check`: the coupled weapons of real vehicles, fired by
//! her with the trigger held, headless: how many rounds leave at a shot
//! and how many a second.
//!
//! From the 360 code (`Gun_ShotLoop` 0x82283A10, `Vehicle_CoupleWeapons`
//! 0x823FA280): weapons coupled as `LinkedFire` all fire at each shot;
//! those coupled as `AlternateFire` take turns, waiting one weapon's time
//! between shots over their number. Either way `n` of them fire `n` times
//! as many rounds a second as one.

use std::collections::HashSet;

use m2_assets::model::MODEL_TYPE;
use m2_engine::vehicle::HELICOPTER;
use m2_engine::{CatalogueEntry, Install, Physics, Templates, VehicleSpec};
use m2_math::glam::Vec3;

use crate::combat::{Arsenal, Combat, Field, Trigger};
use crate::npc::People;
use crate::player::Player;
use crate::scene::ParkedVehicle;

/// The tick, seconds.
const DT: f32 = 1.0 / 60.0;
/// How long the trigger is held, ticks (the check's own).
const HELD: u32 = 240;
/// How much of the rate asked a gun must reach, and may pass (the check's
/// own): a shot waits for the next tick, so a fast gun is a little slow.
const RATE: std::ops::RangeInclusive<f32> = 0.7..=1.1;

/// Vehicles, the weapon switch, how many weapons are coupled there and
/// whether they fire together (from samples: the template database's
/// `WeaponCoupling` records).
const COUPLED: [(&str, usize, u32, bool); 5] = [
    ("Ka29b (Driver)", 0, 4, true),
    ("Ka29b (Driver)", 1, 2, false),
    ("Alouette3 Elite (Driver)", 1, 2, true),
    ("Alouette3 Elite (Driver)", 0, 2, false),
    ("UH1 Attack", 0, 2, false),
];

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
    let mut ok = true;
    for (name, switch, weapons, together) in COUPLED {
        let Some((id, model)) = templates
            .id(name)
            .and_then(|id| Some((id, templates.by_id(id)?.1.model?)))
        else {
            println!("coupled guns: no vehicle named {name}");
            ok = false;
            continue;
        };
        let data = source.model(model)?;
        let parsed = data.parse()?;
        let entry = CatalogueEntry {
            model,
            kind: HELICOPTER.to_owned(),
            label: name.to_owned(),
        };
        let Some(spec) = VehicleSpec::from_model(&entry, &parsed)
            .map(|s| s.with_chassis(&parsed, &data.base))
            .map(|s| s.tuned(templates.tuning.get(&id).copied()))
            .map(|s| templates.arm(s))
        else {
            println!("coupled guns: {name} is no vehicle");
            ok = false;
            continue;
        };
        let mut physics = Physics::new();
        let body = physics.add_vehicle(&spec, Vec3::Y * 50.0, 0.0);
        let mut vehicles = vec![parked(spec, body)];
        let Some((gun, gap)) = vehicles[0]
            .seat_mount(0, switch)
            .map(|m| (m.weapon.name.clone(), m.weapon.gap()))
        else {
            println!("coupled guns: {name} has no weapon {switch}");
            ok = false;
            continue;
        };
        let shots = hold(&mut physics, &mut vehicles, &templates, switch);
        let (Some(first), Some(last)) = (shots.first(), shots.last()) else {
            println!("coupled guns: {name}'s {gun} fires nothing");
            ok = false;
            continue;
        };
        let at_once = if together { weapons } else { 1 };
        let volleys = shots.iter().all(|s| s.1 == at_once);
        // Rounds a second from the first shot on.
        let after: u32 = shots[1..].iter().map(|s| s.1).sum();
        let rate = after as f32 / ((last.0 - first.0) as f32 * DT).max(DT);
        let want = weapons as f32 / gap;
        let good = volleys && RATE.contains(&(rate / want));
        ok &= good;
        println!(
            "coupled guns: {} {name}, {weapons} x {gun} coupled to fire {}: {} at the first shot, {rate:.1} rounds a second of {want:.1}",
            if good { "right" } else { "wrong" },
            if together { "together" } else { "in turn" },
            first.1,
        );
    }
    println!(
        "coupled-guns-check: {}",
        if ok {
            "PASS every coupled weapon fires with its chain"
        } else {
            "FAIL coupled weapons fire as one weapon does"
        }
    );
    Ok(ok)
}

/// Holds the trigger with the weapon switch at `switch`: the ticks at which
/// rounds left her gun box, and how many each time.
fn hold(
    physics: &mut Physics,
    vehicles: &mut Vec<ParkedVehicle>,
    templates: &Templates,
    switch: usize,
) -> Vec<(u32, u32)> {
    let mut player = Player::new(0.0, 50.0, 0.0, None);
    player.driving = Some(0);
    player.seated = true;
    let mut people = People::default();
    let arsenal = Arsenal::default();
    let mut combat = Combat::default();
    combat.arm(&templates.arms, None);
    let fire = Trigger {
        fire: true,
        ..Trigger::default()
    };
    let left = |v: &[ParkedVehicle]| v[0].seat_rounds(0, switch).map_or(0, |r| r.1);
    let mut before = left(vehicles);
    let mut shots = Vec::new();
    for tick in 0..HELD {
        combat.vehicle_gun = switch;
        let mut f = Field {
            physics: &mut *physics,
            player: &mut player,
            people: &mut people,
            vehicles: &mut *vehicles,
            arsenal: &arsenal,
            explosives: &mut [],
        };
        combat.step(&mut f, fire, DT);
        let now = left(vehicles);
        if now < before {
            shots.push((tick, before - now));
        }
        before = now;
    }
    shots
}

fn parked(spec: VehicleSpec, body: m2_engine::VehicleId) -> ParkedVehicle {
    ParkedVehicle {
        spec,
        model: crate::npc::empty_model(),
        id: Some(body),
        wrecked: false,
        guid: None,
        spot: None,
        crew: Vec::new(),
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The check's own hold of the trigger: each weapon the switch picks
    // fires from the first ticks on, and goes on.
    #[test]
    fn the_checks_held_trigger_fires_what_the_switch_picks() {
        for switch in [0, 1] {
            let mut physics = Physics::new();
            let mut heli = crate::combat::tests::gunship(0.0);
            heli.id = Some(physics.add_vehicle(&heli.spec, Vec3::Y * 50.0, 0.0));
            let mut vehicles = vec![heli];
            let shots = hold(&mut physics, &mut vehicles, &Templates::default(), switch);
            assert!(shots.len() > 2 && shots[0].0 < 2, "{switch}: {shots:?}");
        }
    }
}
