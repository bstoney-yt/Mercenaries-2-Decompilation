//! `--watched-disguise-check`: who wears her vehicle disguise down by seeing
//! her, and what they say, offscreen: she sits in a real VZ vehicle before
//! one armed man, and the game's own step runs them
//! ([`Game::step`], [`Game::step_disguise`]).
//!
//! From the 360 code (0x822DF988, 0x82445C38): each who sees her but a
//! civilian wears it down, 100 in the 40 s of its drain time, and asks who
//! she is (0x4E1A2D0D); once it has worn off they remark on that for 5 s
//! (0x2E16ACCD). A horn press drops it at once (0x824457F8), without that
//! second remark. Nobody says he sees her while it holds, and a foe who
//! watched her does once it is gone (0x822DAEE8, 0x822F1898).

use std::collections::{HashMap, HashSet};

use m2_assets::model::MODEL_TYPE;
use m2_engine::ai_sense::{SEEN_THROUGH_DISGUISE, SEEN_UNDISGUISED};
use m2_engine::mind_timers::{REMARK_939E, SPOT};
use m2_engine::{
    CatalogueEntry, CollisionShape, Install, StaticKey, Templates, VehicleSpec, World,
};
use m2_math::glam::{Quat, Vec3};

use crate::camera::FlyCamera;
use crate::game::Game;
use crate::npc::{Brain, HER, Npc};
use crate::player::{Intent, Player};
use crate::scene::{ParkedVehicle, Scene};

/// VZ vehicles by name, and what they are; the first the game has is hers.
const VEHICLES: [(&str, &str); 3] = [
    ("T72 (VZ)", "tank"),
    ("M151 (VZ)", "car"),
    ("M151 Softtop (VZ)", "car"),
];
/// The tick, seconds.
const DT: f32 = 1.0 / 60.0;
/// How far ahead of her he stands, metres (the check's own).
const AWAY: f32 = 12.0;
/// How long each is let look, seconds: half the time a full gauge lasts.
const LOOK: f32 = 20.0;

/// One who stands before her.
struct Case {
    what: &'static str,
    faction: Option<&'static str>,
    /// Whether his object's labels hold `Civ`; `None`: not told.
    civ: Option<bool>,
    /// His army is hostile to her, and he is on alert already.
    alert: bool,
    /// Whether he is to wear it down.
    wears: bool,
}

const CASES: [Case; 6] = [
    Case {
        what: "a VZ soldier she fools",
        faction: Some("Vza"),
        civ: Some(false),
        alert: false,
        wears: true,
    },
    Case {
        what: "a soldier of an army at peace",
        faction: Some("Oil"),
        civ: Some(false),
        alert: false,
        wears: true,
    },
    Case {
        what: "a hostile soldier on alert",
        faction: Some("All"),
        civ: Some(false),
        alert: true,
        wears: true,
    },
    Case {
        what: "one of no army, no civilian by his labels",
        faction: None,
        civ: Some(false),
        alert: false,
        wears: true,
    },
    Case {
        what: "a civilian of no army",
        faction: None,
        civ: None,
        alert: false,
        wears: false,
    },
    Case {
        what: "a civilian by his labels, with an army's name",
        faction: Some("Vza"),
        civ: Some(true),
        alert: false,
        wears: false,
    },
];

/// Whether all goes as the 360 has it, with the game's own vehicle and lines.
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
    for (name, kind) in VEHICLES {
        let Some((id, model)) = templates
            .id(name)
            .and_then(|id| Some((id, templates.by_id(id)?.1.model?)))
        else {
            println!("watched disguise: no vehicle named {name}");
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
            println!("watched disguise: {name} is no vehicle");
            continue;
        };
        println!(
            "watched disguise: she drives a {name}, disguise scale {:?}",
            spec.tuning.disguise
        );
        return play(spec, templates);
    }
    Ok(false)
}

/// Plays all of it with her in a `spec`, the lines those of `templates`.
fn play(mut spec: VehicleSpec, templates: Templates) -> anyhow::Result<bool> {
    // Without one it would disguise nobody.
    spec.tuning.disguise.get_or_insert_default();
    let mut stage = Stage::new(spec, templates)?;
    let mut ok = true;
    for case in &CASES {
        stage.disguised();
        stage.enter(case);
        let seen = stage.wait(LOOK, 0);
        let (level, asked) = (seen.level, seen.said(SEEN_THROUGH_DISGUISE));
        let wore = if case.wears {
            (level - 50.0).abs() < 5.0
        } else {
            level == 100.0
        };
        // Lines are known of the VZ soldiers; the other armies' may be none.
        let lines = match (case.faction, case.wears) {
            (_, false) => asked == 0,
            (Some("Vza"), true) => asked > 0,
            _ => true,
        };
        ok &= tell(
            wore && lines
                && seen.went == case.alert
                && seen.said(SEEN_UNDISGUISED) == 0
                && seen.spots() == 0,
            &format!(
                "{}, {AWAY} m off for {LOOK} s: the gauge at {level:.0} of 100, want {}; he asks who she is {asked} times, calls her out {} and {}",
                case.what,
                if case.wears { "about 50" } else { "100" },
                seen.spots(),
                if seen.went {
                    "goes for her"
                } else {
                    "lets her be"
                },
            ),
        );
    }
    // Once it is gone, a VZ soldier it fooled: worn off, and by her horn.
    for (how, seconds, honks, remarks) in [
        ("it wears off", LOOK * 2.0 + 4.0, 0, true),
        ("she honks", 2.0, 1, false),
    ] {
        stage.disguised();
        stage.enter(&CASES[0]);
        let fooled = stage.wait(1.0, 0);
        let after = stage.wait(seconds, honks);
        let gone = after.said(SEEN_UNDISGUISED);
        ok &= tell(
            fooled.spots() == 0 && after.spots() == 1 && (gone > 0) == remarks && after.went,
            &format!(
                "a VZ soldier watched her, then {how}: he calls her out {} times before and {} after, want 0 and 1; remarks on the disguise {gone} times, want {}; he {}",
                fooled.spots(),
                after.spots(),
                if remarks { "some" } else { "none" },
                if after.went {
                    "goes for her"
                } else {
                    "lets her be"
                },
            ),
        );
    }
    Ok(ok)
}

fn tell(ok: bool, what: &str) -> bool {
    println!(
        "watched disguise: {} {what}",
        if ok { "right" } else { "wrong" }
    );
    ok
}

/// What came of a wait.
struct Seen {
    /// What is left of her disguise.
    level: f32,
    /// The lines posted, by event.
    lines: HashMap<u32, u32>,
    /// He had her for a target.
    went: bool,
}

impl Seen {
    fn said(&self, event: u32) -> u32 {
        self.lines.get(&event).copied().unwrap_or(0)
    }

    /// How often he said that he sees her.
    fn spots(&self) -> u32 {
        self.said(SPOT) + self.said(REMARK_939E)
    }
}

/// Her, at the wheel on a flat field with nobody else about.
struct Stage {
    game: Game,
}

impl Stage {
    fn new(spec: VehicleSpec, templates: Templates) -> anyhow::Result<Self> {
        let mut scene = Scene::new(&mut m2_render::NullBackend::new())?;
        let index = m2_engine::world::WorldIndex {
            template_db: templates,
            ..Default::default()
        };
        let mut world = World::by_hand(index)?;
        let h = 200.0;
        let corners = [(-h, -h), (h, -h), (h, h), (-h, h)].map(|(x, z)| Vec3::new(x, 0.0, z));
        let ground = CollisionShape::mesh(&corners, &[[0, 1, 2], [0, 2, 3]])
            .ok_or_else(|| anyhow::anyhow!("no field"))?;
        world
            .physics
            .add_static(StaticKey::Cell(1), &ground, Vec3::ZERO, Quat::IDENTITY);
        let id = world.physics.add_vehicle(&spec, Vec3::Y * 0.1, 0.0);
        scene.world = Some(world);
        scene.vehicles = vec![parked(spec, id)];
        // Not on the wall clock: on a loaded machine his turn could wait.
        scene.people.budget.budget = f32::INFINITY;
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        player.driving = Some(0);
        player.seated = true;
        player.landed = true;
        scene.player = Some(player);
        let camera = FlyCamera::looking_at(Vec3::new(0.0, 5.0, -10.0), Vec3::ZERO);
        let mut game = Game::new(scene, camera);
        game.on_foot = true;
        Ok(Self { game })
    }

    /// Nobody about, and she is disguised as the VZ with the gauge full.
    fn disguised(&mut self) {
        self.game.scene.people.npcs.clear();
        self.game.disguise = Default::default();
        for _ in 0..30 * 60 {
            if self.wait(DT, 0).level >= 100.0 {
                break;
            }
        }
    }

    /// He of `case` stands ahead of her, facing her.
    fn enter(&mut self, case: &Case) {
        let people = &mut self.game.scene.people;
        // The VZ are after her, but for her disguise.
        people.set_hostile(["Vza", "All"].into_iter().collect());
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
        n.soldier = case.alert;
        n.alert = case.alert;
        n.faction = case.faction;
        n.civ_label = case.civ;
        // His rounds do no harm: she is to sit there.
        n.gun =
            case.faction
                .filter(|_| case.civ != Some(true))
                .map(|_| m2_engine::tuning::HandGun {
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
        people.npcs.push(n);
    }

    /// `seconds` of the game, `honks` presses of her horn in the first tick.
    fn wait(&mut self, seconds: f32, mut honks: u32) -> Seen {
        let mut seen = Seen {
            level: 0.0,
            lines: HashMap::new(),
            went: false,
        };
        for _ in 0..(seconds / DT).round() as usize {
            self.game.step(Intent::default(), DT);
            let (state, _) =
                self.game
                    .step_disguise(true, Some("Vza"), std::mem::take(&mut honks), DT);
            seen.level = state.map_or(0.0, |s| s.0);
            let people = &mut self.game.scene.people;
            for p in people.take_posts() {
                *seen.lines.entry(p.tag.event).or_default() += 1;
            }
            seen.went |= (people.npcs.iter()).any(|n| n.alert || n.slot.who == Some(HER));
        }
        seen
    }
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
    use m2_assets::chatter::{ChatterLine, ChatterSet, ChatterTable, NO_KEY};
    use m2_engine::chatter_lines::TargetWord;

    /// The whole of the check, through the game's own step, with a tank
    /// whose hull is all round her and a table of made-up lines.
    #[test]
    fn the_watched_disguise_check_passes() {
        let merc = TargetWord::Merc.hash();
        let hostile = m2_assets::name_hash("Hostile");
        let set = |event, third, stance, id| ChatterSet {
            keys: [event, merc, NO_KEY, third, stance, NO_KEY],
            lines: vec![ChatterLine {
                id,
                weight: 1.0,
                missions: [0; 3],
                flags: 0x19,
                second: 100.0,
            }],
        };
        let mut templates = Templates::default();
        let label = |f| crate::npc::faction_label(f).to_owned();
        templates.relations = vec![(label("Vza"), label("All"), -80.0)];
        for who in ["vz soldier", "allied soldier"] {
            templates.chatter_of.insert(who.into(), 1);
        }
        let sets = vec![
            set(
                SEEN_THROUGH_DISGUISE,
                TargetWord::Tank.hash(),
                NO_KEY,
                0x111,
            ),
            set(SEEN_UNDISGUISED, NO_KEY, NO_KEY, 0x222),
            set(SPOT, NO_KEY, hostile, 0x333),
            set(REMARK_939E, NO_KEY, hostile, 0x444),
        ];
        templates
            .chatter_tables
            .insert(1, ChatterTable { version: 3, sets });
        let spec = crate::npc::tests::tank(Default::default());
        assert!(play(spec, templates).unwrap());
    }
}
