//! `--starter-talk-check`: the PMC HQ's starter through a talk as the
//! wager's starts it, from the interior's and her spot's own records, by the
//! game's own code for the scripts' orders, headless. She is taken out of
//! her seat and put at her spot, faces the player for a while, and is seated
//! again.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::BufReader;

use m2_assets::model::MODEL_TYPE;
use m2_assets::{WadArchive, name_hash};
use m2_engine::physics::{CollisionShape, StaticKey};
use m2_engine::{Install, Templates, World, WorldIndex};
use m2_game::mission::{Entity, GameData};
use m2_math::glam::{Quat, Vec3};

use super::{Fleet, Mission, obey, ride_along};
use crate::combat::{Field, Trigger};
use crate::npc::{PersonKind, empty_model, empty_rig};

/// The starter, by her template's name, and the layer her interior is in.
const WHO: &str = "Fiona Taylor";
const LAYER: &str = "vz_state_pmcinterior";
/// Where she stands for a talk: of the layer's records, the one at the place
/// from which she shot in the play of 2026-12-29 (its log).
const SPOT: Vec3 = Vec3::new(3795.5935, 450.06, -3854.094);
/// Her number there ([`crate::npc::Npc::shooter`]) in that log.
const SHOOTER: u32 = 0xb04a_c5ca;
/// The player's place in a talk from hers, as the layer has the two spots.
const PLAYER_FROM_SPOT: Vec3 = Vec3::new(0.975, 0.0, 1.455);
/// Her seat from the interior's origin (the check's own: only her model's
/// desk has it).
const SEAT: Vec3 = Vec3::new(45.0, 0.0, -14.0);
/// How long the talk is watched, ticks.
const TICKS: usize = 300;
const DT: f32 = 1.0 / 60.0;

/// The records of a talk.
pub(super) struct Records {
    /// The interior, with her in its crew, and her spot.
    pub interior: Entity,
    pub spot: Entity,
    /// Her template's labels.
    pub labels: Vec<u32>,
}

/// What became of her.
#[derive(Debug)]
pub(super) struct Seen {
    /// In play for the talk, how many of her, and whether any fights or
    /// holds a gun.
    pub stands: usize,
    pub fights: bool,
    pub armed: bool,
    /// Shots she fired in the talk.
    pub shots: usize,
    /// Whether her number is the one of the play she shot in.
    pub as_played: bool,
    /// Furthest she stood from where the scripts had put her, metres.
    pub off_spot: f32,
    /// Seated again, furthest the scripts had her from her seat after a
    /// step, metres: what an icon over her jumps by.
    pub off_seat: f32,
}

impl Seen {
    pub fn ok(&self) -> bool {
        self.stands == 1
            && !self.fights
            && !self.armed
            && self.shots == 0
            && self.off_spot < 0.5
            && self.off_seat < 0.01
    }
}

/// Whether she stands unarmed at her spot, and stays at her seat after.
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
    let wad = File::open(install.data.join("vz.wad"))?;
    let mut wad = said(WadArchive::open(BufReader::new(wad)))?;
    let data = said(GameData::read(&mut wad))?;
    let model = templates.get(WHO).and_then(|t| t.model);
    let records = match records(data) {
        Ok(r) if model.is_some() => r,
        Ok(_) => {
            println!("starter-talk-check: FAIL no template with a model named {WHO}");
            return Ok(false);
        }
        Err(what) => {
            println!("starter-talk-check: FAIL {what}");
            return Ok(false);
        }
    };
    println!(
        "starter-talk-check: {WHO} (human: {}) of {:?}, to {:?} at {:?}",
        records.labels.contains(&name_hash("human")),
        records.interior.name,
        records.spot.name,
        records.spot.at,
    );
    let seen = talk(templates, records)?;
    println!(
        "starter-talk-check: {} {seen:?}",
        if seen.ok() { "PASS" } else { "FAIL" }
    );
    Ok(seen.ok())
}

/// The talk's records of the game's `data`, or what is missing.
fn records(mut data: GameData) -> Result<Records, String> {
    let layer = data.layers.remove(LAYER).unwrap_or_default();
    let interior = (layer.iter()).find(|e| e.crew.iter().any(|c| c.1 == WHO));
    let spot = (layer.iter()).find(|e| Vec3::from(e.at).distance(SPOT) < 0.1);
    let labels = data.template_labels.remove(&WHO.to_ascii_lowercase());
    Ok(Records {
        interior: interior.cloned().ok_or(format!("no {WHO} in {LAYER}"))?,
        spot: spot
            .cloned()
            .ok_or(format!("nothing at {SPOT} in {LAYER}"))?,
        labels: labels.unwrap_or_default(),
    })
}

/// The talk, with her kind loaded already (drawn at her desk before it).
pub(super) fn talk(templates: Templates, records: Records) -> anyhow::Result<Seen> {
    let Records {
        interior,
        spot,
        labels,
    } = records;
    let (hq, to) = (interior.guid, spot.guid);
    let (origin, at) = (Vec3::from(interior.at), Vec3::from(spot.at));
    let mut backend = m2_render::NullBackend::new();
    let scene = crate::scene::Scene::new(&mut backend)?;
    let camera = crate::camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z);
    let mut game = crate::game::Game::new(scene, camera);
    let index = WorldIndex {
        template_db: templates,
        ..Default::default()
    };
    let mut world = World::by_hand(index)?;
    let floor = CollisionShape::cuboid(Vec3::new(900.0, 5.0, 900.0));
    let under = at - Vec3::Y * 5.0;
    (world.physics).add_static(StaticKey::Cell(1), &floor, under, Quat::IDENTITY);
    game.scene.world = Some(world);
    let near = at + PLAYER_FROM_SPOT;
    let mut player = crate::player::Player::new(near.x, near.z, 0.0, None);
    player.drop_at(near);
    game.scene.player = Some(player);
    // A gun of her template's own, which the talk is not to show.
    let pistol = m2_engine::tuning::HandGun {
        template: 0x8000_0001,
        model: None,
        rate_of_fire: 300.0,
        clip: 8,
        reserve_clips: 1,
        damage: 1.0,
        damage_key: None,
        hint: None,
        pellets: 1,
        aim_ai: 0.0,
        speed: 0.0,
        fall: 0.0,
        round_model: None,
    };
    game.scene.people.add_kind(PersonKind {
        role: WHO.into(),
        named: true,
        gun: Some(pistol),
        model: empty_model(),
        rig: empty_rig(),
        swim: None,
        motion: None,
        ai: false,
    });

    let mut data = GameData {
        template_labels: HashMap::from([(WHO.to_ascii_lowercase(), labels)]),
        ..Default::default()
    };
    data.layers.insert(LAYER.into(), vec![interior, spot]);
    let mut mission = said(Mission::new(data, "Jennifer", near.to_array()))?;
    mission.preload(LAYER);
    let aboard = mission.crews_aboard();
    let hers = aboard.iter().flat_map(|(_, crew)| crew);
    let her = hers.clone().find(|c| c.2 == WHO).map(|c| c.1);
    let her = her.ok_or_else(|| anyhow::anyhow!("{WHO} not aboard"))?;
    game.scene.props.show_for_test(hq, origin);
    mission.place(her, (origin + SEAT).to_array(), 0.0);
    mission.take_commands();
    let mut fleet = Fleet::default();

    let mut seen = Seen {
        stands: 0,
        fights: false,
        armed: false,
        shots: 0,
        as_played: false,
        off_spot: 0.0,
        off_seat: 0.0,
    };
    // In one step out of her seat and to her spot, as the interior's script
    // and then the briefing's do it.
    let run = format!(
        "Vehicle.Exit({hq}, {her}, true)
        Object.Detach({hq}, {her})
        Object.SetTransformToObject({her}, {to})
        Human.PersistTransform({her}, true)
        Object.DisablePhysics({her})"
    );
    said(mission.run(&run, "check"))?;
    for c in mission.take_commands() {
        obey(&mut game, &mission, &mut fleet, &c);
    }
    for _ in 0..TICKS {
        frame(&mut game, &mission);
        seen.shots += fight(&mut game);
        let people = &game.scene.people.npcs;
        let hers = people.iter().filter(|n| n.spawn == Some(her));
        seen.stands = hers.clone().count();
        for n in hers {
            seen.fights |= n.soldier;
            seen.armed |= n.gun.is_some();
            seen.as_played |= n.shooter == SHOOTER;
            let off = (n.character.position - at).with_y(0.0).length();
            seen.off_spot = seen.off_spot.max(off);
        }
    }

    // Back in her seat: each frame says where that is, each step follows.
    let run = format!("Vehicle.Enter({hq}, {her})");
    said(mission.run(&run, "check"))?;
    for c in mission.take_commands() {
        obey(&mut game, &mission, &mut fleet, &c);
    }
    let (seat, mut out_for) = (origin + SEAT, 0.0);
    for _ in 0..10 {
        mission.place(her, seat.to_array(), 0.0);
        ride_along(&mut game, &mut mission, &mut fleet, &mut out_for, 0.1);
        let w = mission.world().borrow();
        let at = w.objects.get(&her).map(|o| Vec3::from(*o.position));
        let off = at.map_or(f32::INFINITY, |at| at.distance(seat));
        seen.off_seat = seen.off_seat.max(off);
    }
    Ok(seen)
}

/// Riders out of their seats stand where the scripts have them, as the
/// mission's update has it each frame.
fn frame(game: &mut crate::game::Game, mission: &Mission) {
    let Some(world) = &game.scene.world else {
        return;
    };
    let people = &mut game.scene.people;
    for (rider, _, who, at, yaw) in mission.crews_on_foot() {
        let model = world.index.template_db.get(&who).and_then(|t| t.model);
        people.stand_scripted(rider, &who, model, None, at.into(), yaw);
    }
}

/// A tick of the people and of the fight with the player, as the game steps
/// them. How many shots they fired in it.
fn fight(game: &mut crate::game::Game) -> usize {
    let scene = &mut game.scene;
    let (Some(world), Some(player)) = (&mut scene.world, &mut scene.player) else {
        return 0;
    };
    let here = player.character.position;
    world.physics.step(DT);
    let threat = Some(here + Vec3::Y * crate::combat::TARGET_HEIGHT);
    let people = &mut scene.people;
    people.update_with_hints(&mut world.physics, &[], here, threat, &|_| Vec::new(), DT);
    let shots = people.npcs.iter().filter(|n| n.fires).count();
    let mut field = Field {
        physics: &mut world.physics,
        player,
        people,
        vehicles: &mut scene.vehicles,
        arsenal: &scene.arsenal,
        explosives: &mut scene.explosives,
    };
    game.combat.step(&mut field, Trigger::default(), DT);
    shots
}

/// A result of the scripts', its error in words.
fn said<T, E: std::fmt::Display>(r: Result<T, E>) -> anyhow::Result<T> {
    r.map_err(|e| anyhow::anyhow!("{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::npc::{Brain, Npc};

    /// Stand-ins for the check's records, at the places of the game's.
    fn stand_ins() -> Records {
        let entity = |guid: u32, name: &str, at: Vec3, yaw: f32| Entity {
            guid,
            name: name.into(),
            at: at.to_array(),
            yaw,
            rotation: Quat::from_rotation_y(yaw).to_array(),
            region: None,
            labels: Vec::new(),
            script: None,
            script_data: None,
            faction: None,
            path: Vec::new(),
            template: None,
            crew: Vec::new(),
            alarm: false,
            association: None,
            skirmish: None,
            localized: None,
        };
        let mut interior = entity(
            0xc73ad,
            "HqInterior",
            Vec3::new(3750.0, 450.0, -3840.0),
            0.0,
        );
        interior.crew = vec![("a651ff78".into(), WHO.into())];
        Records {
            interior,
            spot: entity(0xc73ae, "HerSpot", SPOT, 0.58),
            labels: vec![name_hash("Human")],
        }
    }

    // A talk in the PMC HQ (play of 2026-12-29): Fiona, out of her seat for
    // it, came in as a soldier with her template's pistol and shot at her;
    // seated again she was a passenger of the building besides, put at its
    // origin each step and at her desk each frame, her icon with her.
    #[test]
    fn the_hqs_starter_stands_unarmed_for_a_talk_and_then_stays_at_her_seat() {
        let mut templates = Templates::default();
        let info = m2_engine::world::TemplateInfo {
            model: Some(1),
            vehicle: None,
            engine: None,
            person: true,
            human: true,
        };
        templates.by_name.insert(WHO.to_ascii_lowercase(), info);
        let seen = talk(templates, stand_ins()).unwrap();
        assert_eq!(seen.stands, 1);
        assert!(!seen.fights && !seen.armed, "{seen:?}");
        assert_eq!(seen.shots, 0, "{seen:?}");
        assert!(!seen.as_played, "{seen:?}");
        assert!(seen.off_spot < 0.5, "{seen:?}");
        assert!(seen.off_seat < 0.01, "{seen:?}");
        assert!(seen.ok());
    }

    // The number the log of that play gave who shot at her is of one who
    // came in at Fiona's spot for a talk facing 0, as `bring_scripted` has
    // them, not facing as the spot does, as `stand_scripted` would.
    #[test]
    fn the_shooter_of_the_play_came_in_at_the_talks_spot_facing_no_way_of_its_own() {
        let number = |facing: f32| {
            let post = Brain::Post { facing };
            Npc::new(0, &empty_rig(), SPOT, facing, post, Some(1)).shooter
        };
        assert_eq!(number(0.0), SHOOTER);
        assert_ne!(number(0.58), SHOOTER);
    }
}
