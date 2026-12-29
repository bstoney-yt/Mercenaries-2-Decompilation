//! `--gunner-wander-check`: how far apart the rounds of a crewed enemy gun
//! truck go, headless, with her standing still before it: facing it, then
//! with her back to it.

use std::collections::HashSet;

use m2_assets::model::MODEL_TYPE;
use m2_engine::{
    CatalogueEntry, CollisionShape, Install, Physics, StaticKey, Templates, VehicleSpec,
};
use m2_math::glam::{Quat, Vec3};

use crate::combat::{Arsenal, Combat, Field, armed_seats};
use crate::npc::People;
use crate::player::Player;
use crate::scene::ParkedVehicle;

/// The truck (its rounds can be followed as they fly), and which of its
/// armed seats fires.
const TRUCK: &str = "HMMWV (Armored) (GL)";
const SEAT: usize = 1;
/// The tick, seconds, and how many the gun has: a minute.
const DT: f32 = 1.0 / 60.0;
const TICKS: usize = 3600;
/// How far off she stands, metres, if the gun reaches that far: past 40 m
/// the whole miss counts (0x822BFFC0).
const AWAY: f32 = 60.0;
/// Fewest rounds to judge by, and the least angle in degrees between two
/// that counts as a wandering aim (the check's own).
const ROUNDS: usize = 8;
const LEAST: f32 = 0.1;

/// Whether the gunner's aim wanders, and more on her back, as the 360's
/// does (0x822CB030, 0x822BFAC0).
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
        .id(TRUCK)
        .and_then(|id| Some((id, templates.by_id(id)?.1.model?)))
    else {
        println!("gunner-wander-check: FAIL no vehicle named {TRUCK}");
        return Ok(false);
    };
    let data = source.model(model)?;
    let parsed = data.parse()?;
    let entry = CatalogueEntry {
        model,
        kind: "car".to_owned(),
        label: TRUCK.to_owned(),
    };
    let Some(spec) = VehicleSpec::from_model(&entry, &parsed)
        .map(|s| s.with_chassis(&parsed, &data.base))
        .map(|s| s.tuned(templates.tuning.get(&id).copied()))
        .map(|s| templates.arm(s))
    else {
        println!("gunner-wander-check: FAIL {TRUCK} is no vehicle");
        return Ok(false);
    };
    let (facing, front) = spread(spec.clone(), SEAT, std::f32::consts::PI);
    let (behind, back) = spread(spec, SEAT, 0.0);
    let ok = facing >= ROUNDS && behind >= ROUNDS && front > LEAST && back > front * 2.0;
    println!(
        "gunner-wander-check: {} {facing} rounds up to {front:.2} degrees apart with her facing it, {behind} up to {back:.2} with her back to it",
        if ok { "PASS" } else { "FAIL" },
    );
    Ok(ok)
}

/// How many rounds the gunner in armed seat `seat` of a `spec` fires at her
/// in [`TICKS`], and the widest angle between two of them, degrees. He is a
/// Venezuelan soldier, and she looks along `yaw` (0: away from him). The
/// gun's own cone is taken off, so that only his aim is measured.
fn spread(mut spec: VehicleSpec, seat: usize, yaw: f32) -> (usize, f32) {
    for m in &mut spec.armed {
        m.weapon.feel.scatter = [0.0; 7];
    }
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
    let body = physics.add_vehicle(&spec, Vec3::Y, 0.0);
    let mut vehicles = vec![ParkedVehicle {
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
    }];
    let Some(&mount) = armed_seats(&vehicles[0]).get(seat) else {
        return (0, 0.0);
    };
    vehicles[0].crew = vec![(format!("{mount:08x}"), "VZ Soldier".to_owned())];
    let hint = (vehicles[0].spec.armed.iter())
        .find(|m| m.seat == mount && m.priority == 0)
        .and_then(|m| m.weapon.hint);
    let away = hint.map_or(AWAY, |h| AWAY.min(h.range * 0.95).max(h.min_range * 1.05));
    let mut player = Player::new(0.0, away, 0.0, None);
    // The truck comes to rest and she stands; then nothing moves.
    for _ in 0..120 {
        physics.step(DT);
        player.update(&physics, Default::default(), DT);
    }
    let mut people = People::default();
    let mut combat = Combat::default();
    combat.pilot_view = Some((
        player.character.position + Vec3::Y,
        Vec3::new(yaw.sin(), 0.0, yaw.cos()),
    ));
    let arsenal = Arsenal::default();
    let mut ways: Vec<Vec3> = Vec::new();
    for _ in 0..TICKS {
        let mut f = Field {
            physics: &mut physics,
            player: &mut player,
            people: &mut people,
            vehicles: &mut vehicles,
            arsenal: &arsenal,
            explosives: &mut [],
        };
        ways.extend(combat.crew_rounds(&mut f, DT).iter().map(|r| r.1));
    }
    let widest = (ways.iter())
        .flat_map(|a| ways.iter().map(|b| a.angle_between(*b)))
        .fold(0.0, f32::max);
    (ways.len(), widest.to_degrees())
}

#[cfg(test)]
mod tests {
    use super::*;

    // The check's own scene, with a stand-in for the game's truck.
    #[test]
    fn a_crewed_trucks_rounds_go_wide_and_wider_at_her_back() {
        let mut spec = crate::combat::tests::gunship(0.0).spec;
        spec.kind = "car".into();
        spec.tuning.gun = None;
        spec.armed.remove(0);
        spec.armed[0].priority = 0;
        spec.armed[0].seat = m2_assets::name_hash("seat_gunner");
        spec.armed[0].weapon.feel.scatter = [5.0; 7];
        let (facing, front) = spread(spec.clone(), SEAT, std::f32::consts::PI);
        let (behind, back) = spread(spec, SEAT, 0.0);
        assert!(facing >= ROUNDS && behind >= ROUNDS, "{facing} {behind}");
        assert!(front > LEAST && back > front * 2.0, "{front} {back}");
    }
}
