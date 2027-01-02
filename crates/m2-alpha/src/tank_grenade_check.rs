//! `--tank-grenade-check`: whom a hostile soldier throws his grenades at,
//! offscreen: her on foot, and her at the wheel of real vehicles of each
//! kind, each 20 m before one armed man, the game's own step running them
//! ([`Game::step`]).
//!
//! From the 360 code: the grenade gate (0x822C6B78) lets him throw at a
//! person and at a car (0x822CB190), and at no tank, helicopter or boat;
//! the kind is the one the vehicle's physics give it (0x822F4178).
//!
//! The vehicles are real but for their hulls ([`lowered`]).

use std::collections::HashSet;

use m2_assets::model::MODEL_TYPE;
use m2_engine::vehicle::{BOAT, HELICOPTER};
use m2_engine::{
    CatalogueEntry, CollisionShape, Install, StaticKey, Templates, VehicleSpec, World,
};
use m2_math::glam::{Quat, Vec3};

use crate::camera::FlyCamera;
use crate::combat::Flying;
use crate::game::Game;
use crate::npc::{Brain, Npc};
use crate::player::{Intent, Player};
use crate::scene::{ParkedVehicle, Scene};

/// The tick, seconds.
const DT: f32 = 1.0 / 60.0;
/// How far from her he stands, metres: within the gate's 10 to 40 m.
const AWAY: f32 = 20.0;
/// How long he is given, seconds: his hold before he decides, and a throw
/// or a few (one each 15 to 25 s).
const WATCH: f32 = 60.0;

/// The vehicles, by name, the kind the port drives each as, and whether he
/// may throw at it. The names but the first two kinds' are looked for by
/// their physics instead ([`flier`]).
const NAMED: [(&str, &str, bool); 4] = [
    ("M151 Softtop (VZ)", "car", true),
    ("AMX30", "tank", false),
    ("Scorpion90", "tank", false),
    // On wheels in the port, with a tank's physics in its data.
    ("ZBD2000", "apc", false),
];

/// The first helicopter's or boat's template id with a model, by what
/// physics its template has.
fn flier(templates: &Templates, boat: bool) -> Option<u32> {
    let mut ids: Vec<u32> = (templates.tuning.iter())
        .filter(|(_, t)| {
            if boat {
                t.boat.is_some()
            } else {
                t.flight.is_some()
            }
        })
        .map(|(&id, _)| id)
        .filter(|&id| templates.by_id(id).is_some_and(|t| t.1.model.is_some()))
        .collect();
    ids.sort_unstable();
    ids.first().copied()
}

/// Whether he throws at her on foot and in a car, and at nothing else.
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
    let mut wanted: Vec<(String, Option<u32>, &str, bool)> = NAMED
        .iter()
        .map(|&(name, kind, may)| (name.to_owned(), templates.id(name), kind, may))
        .collect();
    for (boat, kind) in [(false, HELICOPTER), (true, BOAT)] {
        let id = flier(&templates, boat);
        let name = id
            .and_then(|id| templates.by_id(id))
            .map_or_else(|| format!("any {kind}"), |t| t.0.to_owned());
        wanted.push((name, id, kind, false));
    }
    let mut ok = tell("on foot", throws(None)?, true);
    for (name, id, kind, may) in wanted {
        let Some((id, model)) = id.and_then(|id| Some((id, templates.by_id(id)?.1.model?))) else {
            println!("tank grenades: wrong: no vehicle named {name}");
            ok = false;
            continue;
        };
        let data = source.model(model)?;
        let parsed = data.parse()?;
        let entry = CatalogueEntry {
            model,
            kind: kind.to_owned(),
            label: name.clone(),
        };
        let Some(spec) = VehicleSpec::from_model(&entry, &parsed)
            .map(|s| s.with_chassis(&parsed, &data.base))
            .map(|s| s.tuned(templates.tuning.get(&id).copied()))
            .map(|s| templates.arm(s))
        else {
            println!("tank grenades: wrong: {name} is no vehicle");
            ok = false;
            continue;
        };
        ok &= tell(&format!("in a {name} ({kind})"), throws(Some(spec))?, may);
    }
    println!("tank-grenade-check: {}", if ok { "PASS" } else { "FAIL" });
    Ok(ok)
}

fn tell(what: &str, thrown: Option<f32>, may: bool) -> bool {
    let ok = thrown.is_some() == may;
    println!(
        "tank grenades: {}: her {what}, {AWAY} m off for {WATCH} s: {}, want {}",
        if ok { "right" } else { "wrong" },
        thrown.map_or("no grenade".to_owned(), |t| format!(
            "a grenade after {t:.1} s"
        )),
        if may { "one" } else { "none" },
    );
    ok
}

/// When a hostile soldier first throws a grenade at her, on foot or at the
/// wheel of `spec`, seconds.
pub(crate) fn throws(spec: Option<VehicleSpec>) -> anyhow::Result<Option<f32>> {
    let mut scene = Scene::new(&mut m2_render::NullBackend::new())?;
    let mut world = World::by_hand(Default::default())?;
    let h = 200.0;
    let corners = [(-h, -h), (h, -h), (h, h), (-h, h)].map(|(x, z)| Vec3::new(x, 0.0, z));
    let ground = CollisionShape::mesh(&corners, &[[0, 1, 2], [0, 2, 3]])
        .ok_or_else(|| anyhow::anyhow!("no field"))?;
    world
        .physics
        .add_static(StaticKey::Cell(1), &ground, Vec3::ZERO, Quat::IDENTITY);
    let mut player = Player::new(0.0, 0.0, 0.0, None);
    player.landed = true;
    if let Some(spec) = spec.map(lowered) {
        let id = world.physics.add_vehicle(&spec, Vec3::Y * 0.1, 0.0);
        scene.vehicles = vec![parked(spec, Some(id))];
        player.driving = Some(0);
        player.seated = true;
    }
    scene.world = Some(world);
    scene.player = Some(player);
    // Not on the wall clock: on a loaded machine his turn could wait.
    scene.people.budget.budget = f32::INFINITY;
    scene.people.set_hostile(["Vza"].into_iter().collect());
    let about = std::f32::consts::PI;
    let mut n = Npc::new(
        0,
        &crate::npc::empty_rig(),
        Vec3::new(0.0, 0.0, AWAY),
        about,
        Brain::Post { facing: about },
        Some(9),
    );
    n.landed = true;
    n.soldier = true;
    n.alert = true;
    n.faction = Some("Vza");
    // He stays where he is, and his rounds do no harm.
    n.ai.pursue_speed = 0.0;
    n.ai.combat_speed = 0.0;
    n.gun = Some(m2_engine::tuning::HandGun {
        template: 0,
        model: None,
        rate_of_fire: 487.0,
        clip: 30,
        reserve_clips: 7,
        damage: 0.0,
        damage_key: None,
        hint: None,
        pellets: 1,
        aim_ai: 15f32.to_radians(),
        speed: 0.0,
        fall: 0.0,
        round_model: None,
    });
    scene.people.npcs.push(n);
    let camera = FlyCamera::looking_at(Vec3::new(0.0, 5.0, -10.0), Vec3::ZERO);
    let mut game = Game::new(scene, camera);
    game.on_foot = true;
    for tick in 0..(WATCH / DT).round() as u32 {
        game.step(Intent::default(), DT);
        if (game.combat.projectiles()).any(|p| matches!(p.0, Flying::Grenade)) {
            return Ok(Some(tick as f32 * DT));
        }
    }
    Ok(None)
}

/// `spec` with a flat hull she looks out over in place of its own: a
/// closed hull round her can hide her from him, and then no kind of vehicle
/// has a grenade thrown at it. What kind it is stays as its data has it.
fn lowered(mut spec: VehicleSpec) -> VehicleSpec {
    spec.hull = (Vec3::new(-1.5, 0.0, -3.0), Vec3::new(1.5, 0.9, 3.0));
    spec.chassis = None;
    spec.shapes = Default::default();
    spec.turret_box = None;
    spec.turret_shapes = Default::default();
    spec
}

/// `spec` parked, nobody in it, its body `body`.
pub(crate) fn parked(spec: VehicleSpec, body: Option<m2_engine::VehicleId>) -> ParkedVehicle {
    ParkedVehicle {
        spec,
        model: crate::npc::empty_model(),
        id: body,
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

    use m2_engine::tuning::{Handling, TankTuning, VehicleTuning};

    /// A tank's physics, made up: only that there is one counts.
    const TANK: TankTuning = TankTuning {
        max_speed: 10.0,
        brake: 4.0,
        steer_speed: 10.0,
        steer_inertia: (0.9, 0.5),
        friction: (0.1, 1.0),
        engine_height: 0.0,
        gravity_factor: 1.0,
        steer_loss: 0.0,
        high_speed_grip: 1.0,
        ang_damp: [1.0; 3],
        centre_of_mass: [0.0; 3],
        torque: 1000.0,
        engine_inertia: 0.9,
        curve: [(0.0, 1.0), (0.3, 0.6), (0.6, 0.4), (1.0, 0.1)],
        springs: (20.0, 2.0, 0.3, 0.5),
    };

    /// Whether he throws at her in a vehicle 3 m wide and 6 m long that the
    /// port drives as a `kind`, its data as given.
    fn at(kind: &str, tuning: VehicleTuning) -> bool {
        let mut spec = crate::npc::tests::tank(tuning);
        spec.kind = kind.into();
        spec.tracked = kind == "tank";
        if matches!(kind, HELICOPTER | BOAT) {
            spec.wheels.clear();
        }
        throws(Some(spec)).unwrap().is_some()
    }

    // The 360's gate by what she is in (0x822C6B78, 0x822CB190), each
    // through the game's own step.
    #[test]
    fn he_throws_at_her_on_foot() {
        assert!(throws(None).unwrap().is_some());
    }

    #[test]
    fn he_throws_at_her_in_a_car() {
        assert!(at("car", VehicleTuning::default()));
        let handling = Some(Handling::DEFAULT);
        assert!(at(
            "car",
            VehicleTuning {
                handling,
                ..Default::default()
            }
        ));
    }

    #[test]
    fn he_throws_at_no_tank_she_is_in() {
        assert!(!at("tank", VehicleTuning::default()));
    }

    // The ZBD2000: wheels in the port, a tank's physics in its data.
    #[test]
    fn he_throws_at_no_wheeled_one_with_a_tanks_physics() {
        let tank = Some(TANK);
        assert!(!at(
            "apc",
            VehicleTuning {
                tank,
                ..Default::default()
            }
        ));
    }

    #[test]
    fn he_throws_at_no_helicopter_she_is_in() {
        assert!(!at(HELICOPTER, VehicleTuning::default()));
    }

    #[test]
    fn he_throws_at_no_boat_she_is_in() {
        assert!(!at(BOAT, VehicleTuning::default()));
    }
}
