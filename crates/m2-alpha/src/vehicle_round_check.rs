//! `--vehicle-round-check`: the shells and rockets of real vehicles' guns,
//! fired by her and by an AI gunner, headless, and how fast they fly.

use std::collections::HashSet;

use m2_assets::model::MODEL_TYPE;
use m2_engine::vehicle::{BOAT, HELICOPTER};
use m2_engine::{
    CatalogueEntry, CollisionShape, Install, Physics, StaticKey, Templates, VehicleSpec,
};
use m2_math::glam::{Quat, Vec3};

use crate::combat::{Arsenal, Combat, Field, armed_seats};
use crate::npc::People;
use crate::player::Player;
use crate::scene::ParkedVehicle;

/// The tick, seconds.
const DT: f32 = 1.0 / 60.0;
/// How far a measured speed may be off the data's, as a part of it (the
/// check's own).
const GIVE: f32 = 0.01;
/// How high the vehicle stands in the air, metres: what it fires has
/// nothing to strike in its first tick.
const UP: f32 = 5.0;

/// Fires the main weapon of each of several vehicles' armed seats, as her
/// and as an AI gunner: her shell or rocket flies at its `Velocity` times
/// `HumanBoost`, his at `Velocity` alone (0x82298208).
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
    let half = 4000.0;
    let ground = CollisionShape::mesh(
        &[
            Vec3::new(-half, 0.0, -half),
            Vec3::new(half, 0.0, -half),
            Vec3::new(half, 0.0, half),
            Vec3::new(-half, 0.0, half),
        ],
        &[[0, 1, 2], [0, 2, 3]],
    )
    .ok_or_else(|| anyhow::anyhow!("no ground"))?;
    let arsenal = Arsenal::default();
    let (mut ok, mut his_shots) = (true, 0);
    for (name, kind, seat) in SHOTS {
        let Some((id, model)) = templates
            .id(name)
            .and_then(|id| Some((id, templates.by_id(id)?.1.model?)))
        else {
            println!("vehicle-round-check: FAIL no vehicle named {name}");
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
            .map(|s| s.armed_with(templates.armament_for(name, model), &templates.arms))
        else {
            println!("vehicle-round-check: FAIL {name} is no vehicle");
            ok = false;
            continue;
        };
        let mut physics = Physics::new();
        physics.add_static(StaticKey::Cell(1), &ground, Vec3::ZERO, Quat::IDENTITY);
        let body = physics.add_vehicle(&spec, Vec3::Y * UP, 0.0);
        physics.step(DT);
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
        let Some(gun) = armed_seats(&vehicles[0])
            .get(seat)
            .and_then(|&s| {
                let armed = &vehicles[0].spec.armed;
                armed.iter().find(|m| m.seat == s && m.priority == 0)
            })
            .map(|m| m.weapon.clone())
        else {
            println!("vehicle-round-check: FAIL {name}'s seat {seat} has no weapon");
            ok = false;
            continue;
        };
        // A tank's driver fires its main gun (the M2A3's TOW).
        let main = vehicles[0].spec.tuning.gun.map(|g| g.weapon);
        let gun = match main.and_then(|w| templates.arms.weapons.get(&w)) {
            Some(w) if seat == 0 && vehicles[0].spec.cannon() => w.clone(),
            _ => gun,
        };
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        let mut people = People::default();
        let mut combat = Combat::default();
        combat.arm(&templates.arms, None);
        let mut f = Field {
            physics: &mut physics,
            player: &mut player,
            people: &mut people,
            vehicles: &mut vehicles,
            arsenal: &arsenal,
            explosives: &mut [],
        };
        // How far each goes in its first tick; a lobbed or falling round's
        // speed is the one it leaves at.
        let mut shoot = |goal: Option<Vec3>| {
            let (from, velocity) = combat.seat_shot(&mut f, 0, seat, goal)?;
            combat.fly(&mut f, DT);
            let (at, _) = combat.heavy_rounds().next()?;
            Some((from.distance(at) / DT, velocity.length()))
        };
        let hers = shoot(None);
        let his = shoot(Some(Vec3::new(0.0, UP, 300.0)));
        let (v, boost) = (gun.ammo.velocity, gun.ammo.human_boost);
        let is = |got: Option<(f32, f32)>, want: f32| {
            got.is_some_and(|(flew, left)| {
                (left - want).abs() <= want * GIVE && (flew - want).abs() <= want * GIVE
            })
        };
        // No AI fires a tank driver's cannon here: only hers is there to
        // measure.
        let good = is(hers, v * boost) && (his.is_none() || is(his, v));
        his_shots += u32::from(his.is_some() && boost > 1.0);
        ok &= good;
        let speed = |s: Option<(f32, f32)>| s.map_or("none".to_owned(), |s| format!("{:.1}", s.0));
        println!(
            "vehicle-round-check: {} {name} seat {seat}, {}: Velocity {v}, HumanBoost {boost}; hers {} m/s, an AI gunner's {} m/s",
            if good { "PASS" } else { "FAIL" },
            gun.name,
            speed(hers),
            speed(his),
        );
    }
    // The two were told apart at least once.
    ok &= his_shots > 0;
    println!(
        "vehicle-round-check: RESULT {}",
        if ok { "PASS" } else { "FAIL" }
    );
    Ok(ok)
}

/// The vehicles, their kinds, and which of their armed seats fires.
const SHOTS: [(&str, &str, usize); 8] = [
    ("AMX30", "tank", 0),
    ("M1A2", "tank", 0),
    ("Stingray II", "tank", 0),
    ("M2A3", "tank", 0),
    ("HMMWV (Armored) (GL)", "car", 1),
    ("UH1 Attack", HELICOPTER, 0),
    ("WZ10", HELICOPTER, 0),
    ("Patrol Boat (PMC)", BOAT, 0),
];
