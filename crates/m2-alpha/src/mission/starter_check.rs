//! `--starter-talk-check`: the PMC HQ's starter taken out of her seat for a
//! talk, moved to her spot and seated again, by the game's own code for the
//! scripts' orders, headless.

use std::collections::HashSet;

use m2_assets::model::MODEL_TYPE;
use m2_engine::{Install, Templates, World, WorldIndex};
use m2_math::glam::Vec3;

use super::{Fleet, Mission, obey, ride_along};
use crate::npc::{PersonKind, empty_model, empty_rig};

/// The starter and the interior she sits in, by their templates' names.
const WHO: &str = "Fiona Taylor";
const INTERIOR: &str = "PmcHq_Interior";
/// Where the check has the interior's origin, her seat and her spot for the
/// talk (the check's own places).
const ORIGIN: Vec3 = Vec3::ZERO;
const SEAT: Vec3 = Vec3::new(45.0, 0.0, -14.0);
const SPOT: Vec3 = Vec3::new(40.0, 0.0, -10.0);

/// What became of her.
#[derive(Debug)]
pub(super) struct Seen {
    /// In play for the talk, how many of her, and whether any fights or
    /// holds a gun.
    pub stands: usize,
    pub fights: bool,
    pub armed: bool,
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
    if templates.get(WHO).is_none() {
        println!("starter-talk-check: FAIL no template named {WHO}");
        return Ok(false);
    }
    let seen = talk(templates)?;
    println!(
        "starter-talk-check: {} {seen:?}",
        if seen.ok() { "PASS" } else { "FAIL" }
    );
    Ok(seen.ok())
}

/// The talk, with her kind loaded already (drawn at her desk before it).
pub(super) fn talk(templates: Templates) -> anyhow::Result<Seen> {
    let mut backend = m2_render::NullBackend::new();
    let scene = crate::scene::Scene::new(&mut backend)?;
    let camera = crate::camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z);
    let mut game = crate::game::Game::new(scene, camera);
    let model = templates.get(WHO).and_then(|t| t.model);
    let index = WorldIndex {
        template_db: templates,
        ..Default::default()
    };
    game.scene.world = Some(World::by_hand(index)?);
    let near = SPOT + Vec3::X;
    let player = crate::player::Player::new(near.x, near.z, 0.0, None);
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

    let data = m2_game::mission::GameData::default();
    let mut mission = said(Mission::new(data, "Jennifer", near.to_array()))?;
    let human = vec![m2_assets::name_hash("Human")];
    let labels = (WHO.to_ascii_lowercase(), human);
    (mission.world().borrow_mut().template_labels).extend([labels]);
    let mut made = |what: &str, at: Vec3| {
        let guid = mission.spawn(what, at.to_array());
        guid.ok_or_else(|| anyhow::anyhow!("{what} not made"))
    };
    let (interior, her) = (made(INTERIOR, ORIGIN)?, made(WHO, SEAT)?);
    {
        let mut w = mission.world().borrow_mut();
        w.crew_riders.insert(her, interior);
        w.set_aboard(her, Some(interior));
    }
    game.scene.props.show_for_test(interior, ORIGIN);
    mission.take_commands();
    let mut fleet = Fleet::default();

    let mut seen = Seen {
        stands: 0,
        fights: false,
        armed: false,
        off_spot: 0.0,
        off_seat: 0.0,
    };
    // Out of her seat and to her spot, then to another.
    for (exit, to) in [(true, SPOT), (false, SPOT + Vec3::Z * 3.0)] {
        if exit {
            let run = format!("Vehicle.Exit({interior}, {her}, true)");
            said(mission.run(&run, "check"))?;
        }
        let run = format!("Object.SetPosition({her}, {}, {}, {})", to.x, to.y, to.z);
        said(mission.run(&run, "check"))?;
        for c in mission.take_commands() {
            obey(&mut game, &mission, &mut fleet, &c);
        }
        // The frame after, as the mission's update has it.
        for (rider, _, who, at, yaw) in mission.crews_on_foot() {
            let people = &mut game.scene.people;
            people.stand_scripted(rider, &who, model, None, at.into(), yaw);
        }
        let people = &game.scene.people.npcs;
        let hers = people.iter().filter(|n| n.spawn == Some(her));
        seen.stands = hers.clone().count();
        for n in hers {
            seen.fights |= n.soldier;
            seen.armed |= n.gun.is_some();
            let off = n.character.position.distance(to);
            seen.off_spot = seen.off_spot.max(off);
        }
    }

    // Back in her seat: each frame says where that is, each step follows.
    let run = format!("Vehicle.Enter({interior}, {her}, \"p\", true)");
    said(mission.run(&run, "check"))?;
    for c in mission.take_commands() {
        obey(&mut game, &mission, &mut fleet, &c);
    }
    let mut out_for = 0.0;
    for _ in 0..10 {
        mission.place(her, SEAT.to_array(), 0.0);
        ride_along(&mut game, &mut mission, &mut fleet, &mut out_for, 0.1);
        let w = mission.world().borrow();
        let at = w.objects.get(&her).map(|o| Vec3::from(*o.position));
        let off = at.map_or(f32::INFINITY, |at| at.distance(SEAT));
        seen.off_seat = seen.off_seat.max(off);
    }
    Ok(seen)
}

/// A result of the scripts', its error in words.
fn said<T, E: std::fmt::Display>(r: Result<T, E>) -> anyhow::Result<T> {
    r.map_err(|e| anyhow::anyhow!("{e}"))
}
