//! People on the island, as the entity layers place them: soldiers at the
//! posts and on the patrol routes the layers give, story characters, and
//! whom the layers' spawners send out, each while their layer is in (a
//! mission's state layer, or a static sub-layer the game loaded). Nobody
//! else: the layers' `PopulationDensity` and `PopulationFlow` (likely the
//! game's passers-by) are not decoded.
//!
//! Each stands in their template's own model (its `ModelName`) with the
//! gun its `EquipmentLink`s hand them. A soldier whose template has no
//! model of its own (or one that won't load) stands in the catalogue's
//! model for the role their name asks for (`VZ Soldier ..`, `VZ Heavy ..`,
//! `VZ Deathsquad ..`), as in the browser viewer. Which side anyone is on
//! is not decoded: the Venezuelans (by name) and a mission's targets
//! fight. Whom spawners send out stand whoever they are, but of the
//! rest the layers place only story characters do (a one-word template:
//! `Carmona`), not another army's. A story character is the scripts':
//! they stay where they are put. Armies fight each other as their
//! templates' `Relationship` records and the scripts have it (see
//! [`People::war`], from the 360 code). The
//! behaviour (standing at posts, walking routes there and back with
//! pauses, running from gunfire) is invented: the game's AI code is not
//! decoded.
//!
//! How a soldier fights comes from their template's AI data
//! ([`AiProfile`]): their health, the cone they see in (`VisionFOV`, 180
//! degrees for people) and how far (`Vision`, `Hearing` multiples), how
//! fast they chase and move about in a fight (`PursueSpeed`,
//! `CombatSpeed`, fractions of a sprint), how well they shoot
//! (`Accuracy`, see [`combat`](crate::combat)), how often they push in
//! rather than step aside (`Offensive`), and `Pacifist`. The distances
//! those multiply and the timings are the alpha's own (inferred, marked
//! so). A soldier who sees the player, hears gunfire close by or is hit
//! turns on her: fires while he sees her and she is in range, chases to
//! where he last saw her when not, steps about between shots, and gives
//! up after a while without sight of her, and lob a grenade (if their
//! template gives them one and `NoGrenades` doesn't stop them) at where
//! she hides. Spawners' people who don't fight run.
//!
//! [`SmarterAi`] (the settings' `[enhanced.smarter_ai]`, off unless
//! switched on) is not the original game: soldiers call out where she is
//! to those near, spread around her rather than stepping at random, run
//! for cover when hit, throw grenades sooner, and aim better.

use std::collections::{HashMap, HashSet};

use m2_engine::ai_anchor::{ANCHORING_SPAWNER, Anchor, SPAWNER_RADIUS};
use m2_engine::ai_investigate::{Do as InvestigateDo, Investigate, Sense as InvestigateSense};
use m2_engine::ai_mover::{
    Mover, PROBE, Sense, Side, Spot, Stance as MoverStance, State as MoverState, side_point,
};
use m2_engine::population::SpawnerSlot;
use m2_engine::stagger::{Direction, Stagger};
use m2_engine::tuning::HandGun;
use m2_engine::weapons::{FireCycle, FireHint, NpcLauncher, Trigger};
use m2_engine::world::{SpawnPoint, is_walker};
use m2_engine::{AiProfile, BoundClip, Character, Gait, GpuModel, Physics, RagdollId};
use m2_game::follow_role::{FollowRole, FollowStep, Leader};
use m2_game::spawner_tweak::SpawnerRecord;
use m2_math::glam::{Mat4, Quat, Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::scene::{Carry, Rig};

/// The most foes [`People::foes_of`] gives, nearest first (invented;
/// soldiers' own target looks go by the 360's lanes instead,
/// [`m2_engine::ai_target::lane`]).
const FOE_LOOKS: usize = 4;
/// How long a passer-by the placer put out may take to come in before
/// their spot is let go, seconds (invented: the 360 makes them at once).
const PLACED_WAIT: f32 = 10.0;
/// The tasks of a soldier's chase plan, as the alpha runs them
/// ([`m2_engine::ai_plan_run::Callbacks`]):
///
/// - `HumanRun` (0x822B1A40, speed 1.0): to the entrance, done within
///   [`BOARD_REACH`] (the arrival test 0x822BECB0's reach is invented);
/// - `HumanStop` (0x822B1AF8): done under [`STOPPED_BELOW`];
/// - `HumanBoard` (0x822B24A8): he gets in (the scene seats him); its
///   abort test (0x822B2520), the vehicle no longer usable;
/// - `CarPursue` and the rest: run by the pursuit's drivers once he is
///   in; any other step is taken as done (inferred).
struct BoardSteps<'a> {
    npc: &'a mut Npc,
    vehicle: UsableVehicle,
    usable: &'a [UsableVehicle],
    boarded: &'a mut Vec<(Option<u32>, usize, Option<&'static str>)>,
}

impl m2_engine::ai_plan_run::Callbacks for BoardSteps<'_> {
    fn abort(&mut self, task: &m2_engine::ai_plan::Task) -> bool {
        task.name == "HumanBoard" && !self.usable.iter().any(|u| u.index == self.vehicle.index)
    }

    fn think(&mut self, task: &m2_engine::ai_plan::Task) -> m2_engine::ai_plan_run::Status {
        use m2_engine::ai_plan_run::Status;
        let at = self.npc.character.position;
        match task.name {
            "HumanRun" | "HumanWalk" => {
                if (self.vehicle.entrance - at).with_y(0.0).length() < BOARD_REACH {
                    Status::Done
                } else {
                    Status::Running
                }
            }
            "HumanStop" => {
                if self.npc.character.velocity.with_y(0.0).length() < STOPPED_BELOW {
                    Status::Done
                } else {
                    Status::Running
                }
            }
            "HumanBoard" => {
                self.boarded
                    .push((self.npc.spawn, self.vehicle.index, self.npc.faction));
                self.npc.board_to = None;
                eprintln!(
                    "minds: person {} boards vehicle {}",
                    self.npc.uid, self.vehicle.index
                );
                Status::Done
            }
            "CarPursue" | "CarAttack" => Status::Running,
            _ => Status::Done,
        }
    }
}

/// A vehicle a soldier may take (0x822ED448 usable, 0x822EBF58 enterable:
/// upright, not reserved, over half health; here: upright, not wrecked,
/// nobody in it, not hers, not the pursuit's).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UsableVehicle {
    pub index: usize,
    pub at: Vec3,
    pub entrance: Vec3,
}

/// How near the entrance he must be to get in, metres (invented: the
/// entrance pick's own reach is the seat-pick side's).
pub const BOARD_REACH: f32 = 1.5;
/// Under this speed he has stopped (`HumanStop`, 0x822B1AF8), m/s.
pub const STOPPED_BELOW: f32 = 1.45;
/// Someone sent along a way is at a point of it this near, metres (flat).
pub const WAY_REACH: f32 = 0.8;

/// A vehicle of an army, as those at war with it see it.
#[derive(Clone, Copy, Debug)]
pub struct VehicleSubject {
    /// Its army ([`faction_of`], by its crew).
    pub faction: &'static str,
    /// Whose own relations ([`People::set_own_relations`]) it is judged
    /// by, by guid: its driver's, or its own with nobody driving. From the
    /// 360 code: a mind's record of a vehicle keeps the rider in its
    /// driver's seat (0x822F4178, by 0x8229C958) and looks up the relation
    /// to them in the vehicle's place (0x822D5948); a gunner isn't asked.
    pub judged_by: Option<u32>,
    /// Where it is.
    pub at: Vec3,
    /// Its `Stimulus` `Visibility`, metres.
    pub visibility: f32,
    /// Its armour class ([`Npc::target_armour`]).
    pub armour: u32,
    /// How much of a threat it is to a soldier on foot: its mounted
    /// weapons' (`WeaponHint`) best rating, 0.6 at the least
    /// ([`m2_engine::ai_target::threat`]).
    pub threat: f32,
    /// Made a priority target by the scripts (`Ai.SetPriorityTarget`, the
    /// support the player calls in): worth
    /// [`m2_engine::ai_target::PRIORITY`] in place of its threat.
    pub priority: bool,
    /// Its body, left out of the sight lines to it.
    pub vehicle: Option<m2_engine::VehicleId>,
    /// How fast it goes, m/s, for how often soldiers look at it.
    pub speed: f32,
    /// What it is (its `ObjectHint`), for what a soldier's weapons are
    /// worth against it.
    pub hint: m2_engine::ai_target::Hint,
    /// Its `ModifierKey`: its row of the damage table.
    pub row: Option<u32>,
}

/// A vehicle's `ObjectHint` where its template gives none: a ground
/// vehicle (kind 2, domain 2) with no armour.
pub const VEHICLE_HINT: m2_engine::ai_target::Hint = m2_engine::ai_target::Hint {
    kind: 2,
    domain: 2,
    armour: 1,
};

/// What a subject carries, for how much of a threat it is to a soldier
/// on foot ([`m2_engine::ai_target::threat`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Arms {
    /// A person's gun and launcher `WeaponHint`s, each within its range.
    Person([Option<FireHint>; 2]),
    /// A vehicle's, already rated: its weapons reach anywhere; and
    /// whether the scripts made it a priority target.
    Vehicle { threat: f32, priority: bool },
}

impl Arms {
    /// Its threat to a soldier on foot `distance` metres off.
    pub fn threat(&self, distance: f32) -> f32 {
        use m2_engine::ai_target::{HUMAN, threat};
        match self {
            Arms::Person(w) => threat(w.iter().flatten(), HUMAN, distance, false),
            Arms::Vehicle { threat, .. } => *threat,
        }
    }

    /// What it is worth to a soldier on foot `distance` metres off
    /// ([`m2_engine::ai_target::worth`]).
    pub fn worth(&self, distance: f32) -> f32 {
        let priority = matches!(self, Arms::Vehicle { priority: true, .. });
        m2_engine::ai_target::worth(self.threat(distance), priority)
    }
}

/// Her arms on foot where the game has not said what she carries (tests,
/// no game): the "Assault Rifle"'s `WeaponHint`. In play
/// [`People::her_arms`] holds her own guns' hints
/// ([`crate::combat::Combat::carried_hints`]).
pub const HER_ON_FOOT: Arms = Arms::Person([Some(STAND_IN), None]);

/// One side of a relation the scripts set for one person
/// ([`People::set_own_relations`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Regards {
    /// An army, by the faction manager's abbreviation.
    Army(&'static str),
    /// One person, by their guid.
    One(u32),
}

/// The first number in a mind's attack slot of a vehicle, the rest going
/// by [`People::vehicle_subjects`]'s order.
pub const VEHICLES: u32 = 0x4000_0000;
/// The player's number in a mind's attack slot
/// ([`m2_engine::ai_target::Slot`]); the rest go by their
/// [`Npc::shooter`] number.
pub const HER: u32 = u32::MAX;
/// What the scripts ordered them at ([`crate::orders`]), in that slot.
pub const ORDERED: u32 = u32::MAX - 1;
/// Her horn's sound in a mind's records: the world object the 360 makes
/// while she holds the horn ([`People::horn`]).
pub const HORN: u32 = u32::MAX - 1;
/// Event stimuli's numbers among a mind's records: this plus the event's
/// id, wrapping within [`EVENT_SPAN`] (invented numbering).
pub const EVENTS: u32 = u32::MAX - 0x0010_0000;
pub const EVENT_SPAN: u32 = 0x000f_0000;

/// The record number of event stimulus `id`.
pub fn event_key(id: u32) -> u32 {
    EVENTS + id % EVENT_SPAN
}
/// From how far her horn is heard and seen, metres, before a mind's
/// `Hearing` and `Vision` scale them. From the 360 code: the player
/// vehicle's update (0x8242E7A0) makes a world object of kind 0x55 at her
/// as the horn goes down (0x822F1038), its +0x5C 30 (0x820BB1F8) and its
/// +0x58 40 (0x820BAFA8), and moves it with her while it is held; the
/// sense query (0x822E89B0) hears an object within its +0x5C and sees it
/// within its +0x58. A plain object's record lasts 3 s
/// ([`m2_engine::ai_sense::OBJECT_RECORD_LIFETIME`]).
pub const HORN_HEARD_FROM: f32 = 30.0;
/// Each army's soldier template, whose chatter table its people use
/// (inferred stand-in: [`People::set_chatter`]).
const CHATTER_TEMPLATES: [(&str, &str); 6] = [
    ("Vza", "vz soldier"),
    ("All", "allied soldier"),
    ("Chi", "chinese soldier"),
    ("Gur", "guerilla soldier"),
    ("Oil", "oc soldier"),
    ("Pir", "pirate thug"),
];
/// Each army's tag, as chatter key 5 names the speaker's (`VZ`, ...; the
/// faction manager's `sFactionTemplate`s).
/// The words true of `m` as her victim ([`People::victim_words`]).
pub fn victim_words(m: &Npc) -> Vec<u32> {
    use m2_engine::chatter_lines::{TargetWord, faction_word};
    let mut words = vec![if m.soldier {
        TargetWord::Soldier.hash()
    } else {
        TargetWord::Civilians.hash()
    }];
    words.extend(
        m.faction
            .and_then(|f| CHATTER_TAGS.iter().find(|t| t.0 == f))
            .and_then(|t| faction_word(t.1)),
    );
    words
}

const CHATTER_TAGS: [(&str, &str); 6] = [
    ("Vza", "VZ"),
    ("All", "Allied"),
    ("Chi", "China"),
    ("Gur", "Guerilla"),
    ("Oil", "OC"),
    ("Pir", "Pirate"),
];
/// A death's object event is seen within this, m (inferred: 4 x a
/// person's box diagonal, as the pump gives objects with a victim value).
const DEATH_SEEN: f32 = 8.0;

/// What an object event of a death was ([`People::post_deaths`]).
#[derive(Clone, Debug, PartialEq)]
enum Destroyed {
    Person(usize),
    Vehicle {
        words: Vec<u32>,
        hers: bool,
        side: Option<&'static str>,
    },
}

/// A sighting remark is `Spot` from this far, metres; nearer, 0x939E5ED5
/// (0x820BAEEC).
const SPOT_NEAR: f32 = 10.0;
/// A sighting remark is heard within this, metres (0x820F02E4).
const SPOT_RADIUS: f32 = 25.0;
/// A sighting call's loudness: heard within this times 40 m (0x822D8890's
/// 0x820B8034).
pub const SIGHTING_CALL_SCALE: f32 = 0.8;
pub const HORN_SEEN_FROM: f32 = 40.0;

/// Metres: one dropped from the air (a paratrooper) who falls below this
/// height without meeting ground is taken as down where they are
/// (invented: a catch for a drop over a hole in the collision).
const LOWEST: f32 = -50.0;

/// The live spawner pool's size (`Spawner_PoolInit` 0x82241D60: 256
/// records of 0x94 bytes), the people's and the vehicles' together.
pub(crate) const SPAWNER_POOL: usize = 256;

/// The most people a path group makes: its live spawner's occupant array
/// has eight places (`Spawner_PoolInit` 0x82241D60).
const GROUP_MOST: u8 = 8;

/// The first entity given a path group's people after its first, the
/// port's own: past the traffic's, the walkers' and the extra spawners',
/// under the pursuers'.
const GROUP_BASE: u32 = 0xf400_0000;

/// Whether `entity` is one of a path group's people after its first.
fn is_group_member(entity: u32) -> bool {
    entity & 0xff00_0000 == GROUP_BASE
}

/// Whose one of a path group's people after its first is.
#[derive(Debug)]
struct GroupPlace {
    /// The spawner.
    leader: u32,
    /// The waypoint they walk to first.
    next: usize,
    /// The spawner's rules, which pick them as they do the first.
    rules: Option<m2_engine::spawner_look::Rules>,
}

/// The most live spawners of each of the 360's four lists:
/// free-standing (100), rise-in hardpoint (200), seat (200) and path
/// group (64) (the lists' bounds checked by `SpawnerB_Start` 0x82244E58,
/// `SpawnerA_Start` 0x82244B18, `SpawnerD_Start` 0x82245188 and
/// `SpawnerC_Start` 0x82244FF0).
pub(crate) const SPAWNER_CAPS: [usize; 4] = [100, 200, 200, 64];

/// Which of the four lists a spawner of `rules` with `path_count` is in
/// (`Spawner_GatherRecords` 0x82242BD8): 0 free-standing, 1 rise-in, 2
/// seat, 3 path group.
pub(crate) fn spawner_list(rules: &m2_engine::spawner_look::Rules, path_count: u8) -> usize {
    if rules.looks.free_standing {
        0
    } else if rules.looks.rise_in {
        1
    } else if path_count > 0 {
        3
    } else {
        2
    }
}

/// The `HibernationControl` `Distance` of one who came from no spawn of
/// the data's (put out of a seat), metres: 295 of the 297 human templates'
/// (from samples).
const PERSON_DISTANCE: f32 = 120.0;

/// One asleep, out of her reach: what the 360 keeps of a person it
/// hibernates (`Hib_HibernateObject` 0x82259B78 takes only the records of
/// the runtime managers 0x82405920 registers: their place and their
/// `RuntimeHealth` stay, and no human template has the delete flag). They
/// wake there as they were, at their post's start.
#[derive(Clone, Copy, Debug)]
struct Asleep {
    at: Vec3,
    facing: f32,
    hp: f32,
    /// Whom they were made as ([`People::who`]).
    kind: usize,
    soldier: bool,
    /// Asleep while she passed for one of their faction: they stood down
    /// for that alone, if their faction fights her once she no longer does.
    fooled: bool,
    /// Which of their spawner's list they are ([`Who::Kind`]).
    listed: Option<usize>,
    post_at: Option<Vec3>,
    /// Subdued where they lie: still so when they wake (inferred).
    subdued: bool,
}

/// How near spawn `entity` comes into play, flat metres: a passer-by
/// as far as one is kept (100 m, 0x82263318): the 360 makes each at once
/// on the spot its placer chose (0x8226C618), and that may lie past the
/// ring's 70 m (on her own road the ring is stretched, 0x8223F3F8). Anyone
/// else within 1.2 x their
/// `HibernationControl` `distance` (144 m for nearly everyone), as any
/// object wakes ([`m2_engine::population::hibernation_awake`]). The 360
/// has no limit on how many are about: `Template_Spawn` (0x82409B38) makes
/// nothing only where a template asks it and the place is asleep
/// (`HibGrid_InsertObject`'s answer, 0x83134220).
fn come_within(entity: u32, distance: f32) -> f32 {
    if is_walker(entity) {
        m2_engine::population::PERSON_TAKE
    } else {
        distance * m2_engine::population::HIBERNATION_WAKE
    }
}

/// How many people spawner `s` keeps out: a path group's `PathCount`, else
/// one.
fn wants(s: &SpawnPoint) -> u32 {
    if s.route.len() >= 2 {
        u32::from(s.path_count.clamp(1, GROUP_MOST))
    } else {
        1
    }
}

/// Whether a spawner sends anyone, by its record in the data (`slot`), the
/// scripts' changes to its object's spawners if any (`record`) and its
/// roll (0 to 1). From the 360 code (the spawners' start test, 82241C38):
///
/// - with no changes for its object, or a group outside 0 to 7: not if
///   its own state is off; else it starts unless its own
///   `ChanceNotActive` (a percent) is above the roll;
/// - with changes: not if they set its group off, or left the state
///   alone and its own is off; else it starts unless the chance they set
///   for its group is above the roll (they set none: it starts; its own
///   chance is not used then).
pub fn spawner_starts(slot: &SpawnerSlot, record: Option<&SpawnerRecord>, roll: f32) -> bool {
    let chance = |percent: u8| f32::from(percent) * 0.01 <= roll;
    match record.and_then(|r| r.groups.get(slot.group as usize)) {
        None => {
            slot.sends_by_data() && (slot.chance_not_active < 1 || chance(slot.chance_not_active))
        }
        Some(tweak) => {
            let on = match tweak.state {
                Some(state) => state != m2_game::spawner_tweak::STATE_OFF,
                None => slot.sends_by_data(),
            };
            on && tweak.chance_not_active.is_none_or(chance)
        }
    }
}

/// How far from where they settled after running people stroll, metres.
const WANDER: f32 = 30.0;
/// Walking and fleeing speeds, m/s, and the pause at each end of a route
/// or stroll.
/// How far the 360's `HumanWalk` task pushes a person's stick, and its
/// `HumanRun` (and `HumanFlee`) task: shares of their full speed, which
/// their template's paces turn into a walk, jog or run
/// ([`m2_engine::on_foot::pace`]): 0x822B19A0 and 0x822B1A40 hand
/// 0x822B1900 0.4 and 1.0; the flee task hands 0x822B3798 1.0.
const HUMAN_WALK: f32 = 0.4;
const HUMAN_RUN: f32 = 1.0;
const FLEE: f32 = 5.0;
const FLEE_TIME: f32 = 6.0;
/// How often a civilian's brain makes a choice, seconds (invented: the
/// 360 brain's cadence isn't traced).
const PANIC_CHOICE: f32 = 0.5;
/// A flight from a vehicle lasts at least this long (seconds): the 360's
/// flight cap at the two nearest levels of detail (civilians.md), so that
/// the 8 s block can pass and a part be drawn.
const PANIC_FROM_TIME: f32 = 10.0;

/// The chatter events of a fright (`docs/fidelity/civilians.md`, "What
/// makes them panic"): `Impact`, said by everyone within 20 m of a round's
/// or blast's impact (`AIPed_OnImpact` 0x823052A0), and the one everyone
/// within 20 m of a shot's shooter posts (`AIPed_OnFireShot` 0x82305438;
/// its word is not known).
pub const IMPACT_CHATTER: u32 = 0xa9fc_5f87;
pub const SHOT_CHATTER: u32 = 0x937a_b3bb;

/// What hurt someone, for the casualty log line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum How {
    Shot,
    Blast,
    RunOver,
    Blow,
    Fire,
    Collapse,
    Prop,
    Fall,
    #[default]
    Other,
}

impl How {
    pub fn name(self) -> &'static str {
        match self {
            Self::Shot => "a shot",
            Self::Blast => "a blast",
            Self::RunOver => "a vehicle",
            Self::Blow => "a blow",
            Self::Fire => "fire",
            Self::Collapse => "a collapse",
            Self::Prop => "a moving prop",
            Self::Fall => "a fall",
            Self::Other => "something else",
        }
    }
}

/// A civilian casualty ([`Npc::civilian_casualty`]), for the scripts'
/// faction manager and the log.
#[derive(Clone, Debug, PartialEq)]
pub struct Casualty {
    /// Their number and, for one the world placed, their spawn entity.
    pub uid: u64,
    pub spawn: Option<u32>,
    pub at: Vec3,
    pub how: How,
    /// The hit that did it was hers.
    pub by_her: bool,
    /// The scripts are told of it: false for a character of their own who
    /// may be no civilian ([`Npc::is_civilian`]).
    pub told: bool,
    /// It killed them (else they are knocked down).
    pub killed: bool,
    /// Their own line for it was posted ([`People::cry_out`]).
    pub cried: bool,
    /// How many within [`CASUALTY_PANIC`] run from it.
    pub fled: usize,
}

/// What of someone's hurts was hers before a hit that may not be
/// ([`Npc::account`], [`Npc::not_hers`]).
#[derive(Clone, Copy, Debug)]
pub struct Account {
    hurt: bool,
    killed: bool,
    /// Whose their casualty not yet told of was, if one was made.
    casualty: Option<bool>,
    cry: Option<bool>,
}

/// How far a civilian casualty's panic spreads, metres
/// (`AIPed_FakeDead_Enter` 0x82301990).
pub const CASUALTY_PANIC: f32 = 10.0;
/// How far a runner who meets a wall looks along it each way, metres.
const CLEAR: f32 = 6.0;
/// A soldier fires within
/// his gun's `FireRange` once facing within its arc of them
/// ([`Npc::fire_arc`]; `FIRE_RANGE` for one with no gun: the "Assault
/// Rifle"'s).
const FIRE_RANGE: f32 = 70.0;
/// He aims (the aim pose, turned onto her) only while she is within this
/// of the way he faces, radians (60 degrees; invented, playtest 8).
const AIM_ARC: f32 = 1.05;
/// Her `Stimulus` `Visibility` on foot, metres: all three heroes' templates,
/// whatever their upgrades (`JenUpgrade1` .. `ChrisUpgrade3`: 90, from
/// samples). `StimulusModifier` on the same templates isn't read.
pub const ON_FOOT_VISIBILITY: f32 = 90.0;
/// How much further a mind sees the one it is on to (0x820BB6AC, 0x822E89B0).
const HELD_SIGHT: f32 = 1.5;
/// From how high he sees (his head), and how often he looks, seconds.
const EYE: f32 = 1.6;
/// How high over their feet a standing person is seen (and heard) from,
/// metres: their stimulus sits at their stance height, not their feet
/// (`Stimulus_HeadXform` 0x822F3F70, table 0x82DE8B30, first entry). The
/// other stances' heights are not read: every stance uses this.
pub const SEEN_FROM: f32 = 1.6;
/// Chest height, where shots aim, metres.
const CHEST: f32 = 1.3;
const LOOK_EVERY: f32 = 0.2;
/// Seconds a soldier fights on without sight of her before calming down:
/// his record of her outlives its last update this long, and once it is
/// freed `HumanCombat` fails (0x822B3130 with no record; the lifetime is
/// [`m2_engine::ai_sense::RECORD_LIFETIME`], 0x822D51E8).
const GIVE_UP: f32 = m2_engine::ai_sense::RECORD_LIFETIME;
/// A person's re-path (0x822BF7A8 -> 0x822BF5E0 -> 0x822BF400): a new way
/// is searched for when the goal moved more than `REPATH_K` x his squared
/// flat distance to it plus `REPATH_ADD` (squared, x/z) from the goal the
/// way was found for (k at 0x820B8054); else the way's end is moved onto
/// the goal once it moved more than `NUDGE` (squared, 0x820B7A44).
const REPATH_K: f32 = 0.2;
const REPATH_ADD: f32 = 0.4;
const NUDGE: f32 = 0.01;
/// The steer's easing near its target (0x822D19C8): within this, metres
/// (0x82B7D82C), the speed is cut by `0.1 / (d + 0.1)`; a speed between
/// 0.0001 and `SLOWEST` is lifted to it.
const EASE_NEAR: f32 = 2.0;
const SLOWEST: f32 = 0.1;
/// A person's search height on foot, metres (0x822C1520: 0x820BB6AC).
const SEARCH_HEIGHT: f32 = 1.5;
/// The search manager's budget (0x822E7CE0): `PATH_STEPS` steps for
/// each millisecond of `PATH_TIME` left (0x820CA19C, 0x820BB6AC).
const PATH_STEPS: f32 = 8.0;
const PATH_TIME: std::time::Duration = std::time::Duration::from_micros(1500);

/// How many steps the search manager gives the next search (0x822E7CE0):
/// the milliseconds of its budget left (none, if spent) times
/// [`PATH_STEPS`], shared by the `left` searches still to go this frame,
/// rounded down, and 2 more.
fn search_steps(elapsed: std::time::Duration, left: usize) -> u32 {
    let ms = PATH_TIME.saturating_sub(elapsed).as_micros() as f32 / 1000.0;
    (ms * PATH_STEPS / left.max(1) as f32).floor() as u32 + 2
}
/// How near the combat mover's destination counts as there, metres: the
/// attack step's 0.1 squared (0x822B3130 -> 0x822CB340, 0x820BB468).
const MOVER_THERE: f32 = 0.316;
/// `HumanTakeCover` fails once its mover has been stuck this long,
/// seconds (0x822B3A70).
const COVER_STUCK: f32 = 6.0;
/// Nearer than this to the cover spot counts as progress, metres
/// (inferred).
const COVER_PROGRESS: f32 = 0.1;
/// They fire in bursts as their gun's `WeaponHint` has it, through the
/// 360's fire cycle ([`FireCycle`], [`FireHint::cycle`], 0x822F0098): the
/// trigger held for a burst whose length runs straight from
/// `BurstOnCloseLength` at `MinFireRange` to `BurstOnLength` at
/// `FireRange` by the 3D distance, his gun firing at its `RateOfFire`
/// meanwhile, then a pause between `BurstOffCloseLength` and
/// `BurstOffLength` the same way, doubled while she doesn't have him in
/// view (within 90 degrees of her camera's heading, 0x822EC720); no
/// jitter. Those whose template names no gun fire nothing: the 360 rates
/// the weapons a person carries (0x822EE488, 0x822EF4C0) and takes up none
/// of none.
///
/// This is only the gap of a gun whose `RateOfFire` is not over 0.
const BURST_GAP: f32 = 60.0 / 450.0;
/// **Invented**: the `WeaponHint` of the "Assault Rifle" (gap round 13's
/// dump), for the distances only: how near someone with no weapon at all
/// (or a gun with no hint) comes in a fight. It arms nobody, and no
/// weapon is drawn or fired for it.
const STAND_IN: FireHint = FireHint {
    min_range: 1.0,
    range: FIRE_RANGE,
    angle: 2,
    on: 0.8,
    off: 9.0,
    on_close: 0.8,
    off_close: 1.5,
    against: [3, 1, 0, 0],
    kinds: [3, 1],
    single: false,
};
/// A person's fire control fires out to this share of his gun's
/// `FireRange` (flat distance; a vehicle's gunner to 1.0 of it).
/// From the 360 code (`FireCtl_Think` 0x822C95D8).
pub const PERSON_REACH: f32 = 1.1;
/// The range of a gun with no `WeaponHint`, metres (0x822C95D8,
/// 0x820BAF98).
pub const NO_HINT_RANGE: f32 = 80.0;
/// Seconds a person's fire control goes on without seeing his target
/// before it stops firing, at the aim point it last had (0x822C95D8; 5 s
/// for others, [`crate::combat`]'s crews).
pub const LOST_PERSON: f32 = 2.0;

/// Whether a person's fire control fires at a target `flat` metres off
/// (flat distance) with a gun of hint `hint`: nearer than
/// [`PERSON_REACH`] x `FireRange` and farther than `MinFireRange`. From
/// the 360 code (0x822C95D8: too far at or past it, too near at or
/// under). Without a hint, nearer than [`NO_HINT_RANGE`] (inferred: the
/// 80 m taken as the reach itself, not multiplied).
pub fn reaches(hint: Option<&FireHint>, flat: f32) -> bool {
    match hint {
        Some(h) => flat < h.range * PERSON_REACH && flat > h.min_range,
        None => flat < NO_HINT_RANGE,
    }
}

/// Whether a shooter at `at` is in view of her camera `view` (its place
/// and heading): within 90 degrees of the heading, seen from above, as
/// 0x822F0098 asks 0x822EC720 (1.5705 rad, cosine 0 from its sine table).
/// From the 360 code. No camera: in view.
pub fn in_view(view: Option<(Vec3, Vec3)>, at: Vec3) -> bool {
    view.is_none_or(|(eye, ahead)| {
        let d = at - eye;
        ahead.x * d.x + ahead.z * d.z > 0.0
    })
}

/// The least pause between a soldier's rockets, seconds, where his
/// launcher's `BurstOffLength` is shorter (invented).
const LAUNCHER_GAP: f32 = 4.0;
const PAUSE: (f32, f32) = (2.0, 6.0);

/// The enhanced, smarter soldiers: not the original game's. Off by
/// default; every number is the alpha's own.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SmarterAi {
    pub enabled: bool,
    /// A soldier who sees her tells those within this, metres, where she
    /// is: they join the fight knowing.
    pub callout_range: f32,
    /// Soldiers spread around her, each to his own side, this far from
    /// her (metres), rather than stepping aside at random.
    pub flank: bool,
    pub flank_distance: f32,
    /// A soldier hit runs to the nearest spot within `cover_search`
    /// metres that she can't see, and stays down there this long,
    /// seconds, before coming out again.
    pub cover: bool,
    pub cover_search: f32,
    pub cover_time: f32,
    /// Grenades at her hiding place after this long out of sight, and
    /// again after this, seconds.
    pub grenade_after: f32,
    pub grenade_gap: f32,
    /// How much less they miss by: 1 is the original's spread.
    pub accuracy_scale: f32,
}

impl Default for SmarterAi {
    fn default() -> Self {
        Self {
            enabled: false,
            callout_range: 40.0,
            flank: true,
            flank_distance: 25.0,
            cover: true,
            cover_search: 10.0,
            cover_time: 2.5,
            grenade_after: 2.0,
            grenade_gap: 8.0,
            accuracy_scale: 1.5,
        }
    }
}

/// The point `t` (0 to 1) of the way along `route`'s curve, and the
/// index of the node its piece starts from: where a path spawner makes a
/// person (0x822413A0 asks the path for its point at that fraction,
/// 0x8223B8C8, on the Hermite curve through its nodes,
/// [`m2_engine::path_curve`]). A route of one point is that point.
pub fn route_point(route: &[Vec3], t: f32) -> (Vec3, usize) {
    m2_engine::path_curve::PathCurve::new(route).point_at(t)
}

/// The clip a fall of `impact` plays (0x82205F20): `FallImpactLight`'s
/// or `FallImpactHeavy`'s, for the armed only (the stance table gives
/// the unarmed none: handles aaa7ed8d, 9504ae5e), and none while `limp`
/// (their action's mode `FULL`, where the message is skipped) or for a
/// deadly fall (no message).
pub fn fall_clip(
    impact: Option<m2_engine::on_foot::FallImpact>,
    clips: &FightClips,
    armed: bool,
    limp: bool,
) -> Option<usize> {
    if limp || !armed {
        return None;
    }
    match impact? {
        m2_engine::on_foot::FallImpact::Light => clips.fall_light,
        m2_engine::on_foot::FallImpact::Heavy => clips.fall_heavy,
    }
}

/// People are drawn this close to the camera, metres.
pub const DRAW_DISTANCE: f32 = 200.0;
/// Seconds the dead take to topple when no fall clip fits their model.
const TOPPLE: f32 = 0.6;
/// Slowest a vehicle hurts people it meets, m/s.
pub const RUN_OVER: f32 = 2.5;
/// Steps in a row stalled before people count it as walking into
/// something (invented: a sixth of a second, long enough for the
/// collision mesh catching them at an inner edge as their speed builds,
/// and for their way to swing round a little after a turn).
const STALLED: u8 = 10;
/// How far ahead (seconds) people see a vehicle coming at them.
const DODGE_TIME: f32 = 2.0;
/// How fast a soldier diving from a vehicle leaves its line, m/s
/// (invented: the dive action 0x502CD7E4's own motion is not read).
const DIVE_SPEED: f32 = 4.0;

/// Something between a soldier and her that he may shoot to clear his
/// line of fire (the 360's line-of-fire upkeep 0x822C95D8, research
/// thread, 360 notes s22/s23).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blocker {
    /// Where his ray met it, and what it is.
    pub at: Vec3,
    pub key: m2_engine::StaticKey,
    /// The fight found it worth shooting
    /// ([`crate::destruct::Destruction::shootable_blocker`]).
    pub cleared: bool,
}

/// How often the line-of-fire upkeep looks, seconds.
const LOF_EVERY: f32 = 1.0;
/// A blocker within this of the end he aims at, at least (the weapon's
/// blast radius, 0 for rounds, floored at 5 m, times 1.5).
const LOF_NEAR: f32 = 5.0 * 1.5;
/// Seconds his memory of her is stretched by when a blocker is found.
const LOF_REMEMBER: f32 = 5.0;

/// A person model and the rig that animates it.
#[derive(Debug)]
pub struct PersonKind {
    /// The template whose own model it is (`VZ Soldier`, `Carmona`); or
    /// the catalogue's role (`vz_hum_soldier`), for soldiers whose
    /// template has no model of its own.
    pub role: String,
    /// In a template's own model: `role` is the template.
    pub named: bool,
    /// The gun the template's `EquipmentLink`s hand them; `None` for a
    /// template naming none (empty-handed), and for a role's (whose people
    /// carry their own template's: [`People::carried`]).
    pub gun: Option<HandGun>,
    pub model: GpuModel,
    pub rig: Rig,
    /// Their template's four swimming paces, m/s (`SwimWalkSpeed`,
    /// `SwimJogSpeed`, `SwimRunSpeed`, `SwimSprintSpeed`); `None` for a
    /// role's.
    pub swim: Option<[f32; 4]>,
    /// Their template's `_HumanPhysics` paces and turn
    /// ([`m2_engine::on_foot::HumanMotion`]); `None` keeps the program's
    /// defaults.
    pub motion: Option<m2_engine::on_foot::HumanMotion>,
    /// Their template (or the role, where it is one) has an `Ai` record
    /// ([`Npc::ai_run`]).
    pub ai: bool,
}

/// A civilian's long flee (the 360's `Flee` and `RunInPanic`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct PanicRun {
    from: Vec3,
    age: f32,
    unseen: f32,
    seen: f32,
}

/// The cover stance a fighter's way into cover led to, which his
/// `ExitCover` is played in (the human state table).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoverStance {
    /// `UprightCoverLeft`.
    Left,
    /// `UprightCoverRight`.
    Right,
    /// `CrouchCover`.
    Kneel,
}

/// What a person is doing.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Brain {
    /// Standing at a post, facing `facing`.
    Post { facing: f32 },
    /// Walking a route: heading to point `next`, `step` +1 or -1 along it
    /// (open routes are walked there and back). Straight from node to
    /// node, as the 360 walks a path entity: MindPathMove's enter
    /// (0x822B4908) sets the way up in 0x822C1390, which for an entity
    /// without a `Road` (store 0x836541E8) has 0x822E53C0 put the path's
    /// own nodes (its `Path`, store 0x83651224) in the mover's list. Only a
    /// `Road` entity is walked as points on its curve (0x822E55A0, 15 m
    /// apart, by the road follower).
    Patrol {
        route: Vec<Vec3>,
        next: usize,
        step: isize,
        wait: f32,
    },
    /// Strolling to `target`, near `home`.
    Wander { home: Vec3, target: Vec3, wait: f32 },
    /// Sent along a path by the scripts (`Ai.Goal` `PathMove`, `MoveTo`):
    /// running to point `next`, then at a post at its end.
    Route { route: Vec<Vec3>, next: usize },
    /// Following her (`Ai.Role` `Follow`: a VIP being delivered): running
    /// to her while further than `near` metres, else standing.
    Follow { near: f32 },
}

/// A clip carrying an event: its index, when in it the event comes, and
/// how far its first pose is from the rifle held ready.
pub type Carrying = (usize, f32, f32);

/// The clips a fight plays, indices into every human rig's clips (they
/// share one list). Clips are named only by hash; these were picked by
/// looking at each pose, or by the events they carry (a jump's
/// `footstep_jumptakeoff`, a throw's `releasegrenade`, a melee bash's
/// `meleebash`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FightClips {
    /// Standing, rifle shouldered and aimed (resident 0163f2aa).
    pub aim: Option<usize>,
    /// Standing, rifle held across the chest (resident 178a5642).
    pub ready: Option<usize>,
    /// Running with the rifle held low across the body in both hands.
    pub run_low: Option<usize>,
    /// A jump: take-off and the air, ending off the ground (resident
    /// c846e6fd); the stand-in when the take-offs below aren't there.
    pub jump: Option<usize>,
    /// Taking off on the run, and from standing (Jennifer's own, with
    /// `footstep_jumptakeoff` 0.1 s in).
    pub takeoff: Option<usize>,
    pub takeoff_still: Option<usize>,
    /// Landing on the run, and standing.
    pub land: Option<usize>,
    pub land_still: Option<usize>,
    /// Throwing a grenade, and how far into it (seconds) the grenade
    /// leaves the hand: its `releasegrenade` event.
    pub throw: Option<(usize, f32)>,
    /// Falling down dead (resident 479c4a51).
    pub die: Option<usize>,
    /// A melee bash with what she holds, and one down low (at a crate on
    /// the ground), with how far into each (seconds) the blow lands: its
    /// `meleebash` or `MeleeBashLow` event. Twelve clips carry each (round
    /// 89): the high one is [`BASH_CLIPS`](Self::BASH_CLIPS), the low one
    /// the one starting nearest the rifle held ready.
    pub bash: Option<(usize, f32)>,
    pub bash_low: Option<(usize, f32)>,
    /// Swimming: the looped stroke, and standing up out of the water. From
    /// samples (the on-foot tables): `Swim` `EnterSwim` (handle cca02d6b)
    /// gives c846e6fd, `Upright` `ExitSwim` (e5653a8b) 97c840ed. The
    /// [`jump`](Self::jump) stand-in is that stroke too, as named before
    /// the tables were read; Jennifer's own take-offs come first.
    pub swim: Option<usize>,
    pub swim_out: Option<usize>,
    /// The swim gaits, slowest first: floating still, then the strokes
    /// ([`FightClips::SWIM_GAITS`]).
    pub swim_gaits: [Option<usize>; 4],
    /// Aiming upright, the legs' gaits: standing, walking, jogging and
    /// running forward, then walking, jogging and running backward
    /// ([`FightClips::AIM_GAITS`]).
    pub aim_gaits: [Option<usize>; 7],
    /// Aiming crouched, the legs' gaits, in the same order
    /// ([`FightClips::CROUCH_GAITS`]).
    pub crouch_gaits: [Option<usize>; 7],
    /// Lying to fight, the whole body's loop ([`FightClips::PRONE`]).
    pub prone: Option<usize>,
    /// Going down to lie, and getting up from it, played once
    /// ([`FightClips::PRONE_DOWN`], [`FightClips::PRONE_UP`]).
    pub prone_down: Option<usize>,
    pub prone_up: Option<usize>,
    /// Lying and firing, the whole body's loop ([`FightClips::PRONE_FIRE`]).
    pub prone_fire: Option<usize>,
    /// Aiming crouched and standing, the shuffles round to the left and
    /// to the right ([`FightClips::CROUCH_SHUFFLES`]).
    pub crouch_shuffles: [Option<usize>; 2],
    /// Aiming upright and standing, the shuffles round to the left and
    /// to the right ([`FightClips::AIM_SHUFFLES`]).
    pub aim_shuffles: [Option<usize>; 2],
    /// Knocked down (lying, looped), getting up, and subdued (looped)
    /// ([`FightClips::KNOCKED`]).
    pub knocked: Option<usize>,
    pub getup: Option<usize>,
    /// The on-foot table's stand-in clip
    /// ([`m2_assets::animation_table::NO_ANIMATION`]): what `Upright`
    /// `KnockDown`, which has no row of its own, plays (82801650), its end
    /// completing the fall into `KnockedDown` (82420A00).
    pub stand_in: Option<usize>,
    /// Landing hard from a fall: the on-foot tables' `Upright`
    /// `FallImpactLight` (handle aaa7ed8d) and `FallImpactHeavy`
    /// (9504ae5e), the same clip for every class held (from samples).
    pub fall_light: Option<usize>,
    pub fall_heavy: Option<usize>,
    pub subdued: Option<usize>,
    /// Cowering: kneeling down, the loop, getting up
    /// ([`FightClips::COWER`]).
    pub cower: [Option<usize>; 3],
    /// The two sides of a subdue: the taker's `Upright` `SubdueAttacker`
    /// and the one taken's `KnockedDown` `SubdueDefender`
    /// ([`FightClips::SUBDUE`], [`FightClips::SUBDUE_DEFENDER`]).
    pub subdue: Option<usize>,
    pub subdue_defender: Option<usize>,
    /// Carried over someone's shoulder: the `Carried` stance's `Pickup`,
    /// `Idle`, `Walk` and `Jog` ([`Self::CARRIED`]). The 360 links the one
    /// carried to the carrier's skeleton root with no offset (0x8225BCC8),
    /// so these clips put the body on the shoulder.
    pub carried: [Option<usize>; 4],
    /// The combat mover's side-steps, left and right
    /// ([`m2_engine::ai_mover::Side`]): the clips of `Upright`
    /// `SidestepLeft` and `SidestepRight` for them, by both tables
    /// ([`Self::ACTION_KEYS`], [`crate::scene::Rig::for_character`]).
    pub side_steps: [Option<usize>; 2],
    /// The idles of the mover's other two stances, `Crouched` and `Prone`
    /// ([`m2_engine::ai_mover::Stance`]).
    pub stances: [Option<usize>; 2],
    /// The cover actions' clips ([`Self::cover_clip`]).
    pub cover: [Option<usize>; 10],
    /// The `Crouched` stance's locomotion ([`Self::CROUCH_HANDLES`]):
    /// standing, walking, and its upper-body `FireWeapon` over them.
    pub crouch: [Option<usize>; 3],
    /// The cover stances' idles, by [`CoverStance`]: `UprightCoverLeft`,
    /// `UprightCoverRight` and `CrouchCover` `Idle` (full-body loops).
    pub cover_idles: [Option<usize>; 3],
}

/// The clips of the 14 directions a person dies in on foot
/// ([`m2_engine::death::DIRECTIONS`]). From samples: each direction is
/// one `Upright` `DieAnimatedRagdoll` row of the stance and action table,
/// whose handle has one on-foot row, for anyone holding anything, of
/// these clips (0.37 to 0.40 s each). The first on the rig plays; the
/// 360 picks one of a row's at random.
pub const DEATH_CLIPS: [(u32, &[u32]); 14] = [
    (0x46c2_3ec3, &[0xddc2_d5f0]),
    (0x72fe_ba3b, &[0x4801_61e7, 0xe0d4_c021]),
    (0xbc33_1a02, &[0xe824_3172, 0x3aee_9ae8]),
    (0xa777_0bd6, &[0x1687_d31b]),
    (0x5dc2_4c72, &[0xa60e_f32a]),
    (0xccf8_b4d2, &[0xdcea_f4c9, 0xbc0c_6f1f]),
    (0x2ae2_1fc9, &[0x3d43_0f4c, 0xc296_0cb6]),
    (0xaa72_f76b, &[0x3029_73d5]),
    (0x72a8_0b35, &[0x7774_5488]),
    (0x6a8f_71e3, &[0xe4be_20b3, 0x3a65_09cd]),
    (0xda62_8978, &[0x7b07_4973]),
    (0xb00f_f0da, &[0xdd7d_ccc3]),
    (0x2abc_c9f2, &[0x6667_6e42, 0x55e0_ccf8]),
    (0xd9f6_4e93, &[0x10d0_d774]),
];

/// The clips of the staggers a living person hit plays
/// ([`m2_engine::stagger`]), by stagger and direction. From samples: each
/// is one `Upright` row of the stance and action table whose handle has
/// an on-foot row for anyone, per class of weapon held: these are the
/// unarmed, pistol, rifle and rocket rows' clips, in that order.
pub const STAGGER_CLIPS: [(Stagger, Direction, [u32; 4]); 12] = {
    use Direction::{Back, Front, Left, Right};
    use Stagger::{InPlace, Long, Short};
    [
        (
            InPlace,
            Back,
            [0xbebd_5e87, 0x19e3_0e14, 0x9730_b86f, 0x2f36_a8cf],
        ),
        (
            InPlace,
            Front,
            [0x7048_99e5, 0xe8ba_c0ca, 0x6785_1cbb, 0x32d3_909b],
        ),
        (
            InPlace,
            Left,
            [0xf0b5_c5b5, 0x48fd_66ba, 0xa8c7_e0cd, 0xaddc_3ead],
        ),
        (
            InPlace,
            Right,
            [0xac9f_db60, 0x2173_a111, 0xb70f_516c, 0x29a5_884c],
        ),
        (
            Short,
            Back,
            [0x99d2_d2a7, 0x99d2_d2a7, 0xd759_5635, 0x44ee_e7e7],
        ),
        (
            Short,
            Front,
            [0xfa2f_4423, 0xfa2f_4423, 0xd5e4_683d, 0x6a46_0f63],
        ),
        (
            Short,
            Left,
            [0xcaa5_72d2, 0xcaa5_72d2, 0x17b3_0ee4, 0x3805_2112],
        ),
        (
            Short,
            Right,
            [0xa6ef_8efb, 0xa6ef_8efb, 0xf777_00fd, 0x083b_fd3b],
        ),
        (
            Long,
            Back,
            [0xeb74_016b, 0xeb74_016b, 0xf791_0445, 0x6595_4dab],
        ),
        (
            Long,
            Front,
            [0x5da5_e8b7, 0x5da5_e8b7, 0xbdd4_ff4d, 0x759f_74f7],
        ),
        (
            Long,
            Left,
            [0x44b3_281a, 0x44b3_281a, 0x3b89_2080, 0x0a98_c15a],
        ),
        (
            Long,
            Right,
            [0x302c_64ef, 0x302c_64ef, 0x3b1d_2f0d, 0xbb19_ae2f],
        ),
    ]
};

/// Someone using a thing by one of its seats ([`crate::social`]): where
/// they get on, where and which way they sit, and how long a use of the
/// thing lasts (its `SocialUse` record's duration).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UseJob {
    /// The placed object and the seat's name hash.
    pub object: usize,
    pub seat: u32,
    pub entrance: Vec3,
    /// How near the entrance they get on: its `UseDistance`, metres.
    pub reach: f32,
    pub seat_at: Vec3,
    pub seat_yaw: f32,
    pub duration: f32,
    /// The seat's clips on their rig: getting on, seated, getting off.
    pub enter: Option<usize>,
    pub idle: usize,
    pub exit: Option<usize>,
}

/// Where someone using a thing is at.
#[derive(Clone, Copy, Debug, PartialEq)]
enum UsePhase {
    /// Walking to the seat's entrance, for this long so far.
    Walk(f32),
    /// Getting on: the clip.
    Enter(usize),
    Sit,
    /// Getting off: the clip.
    Exit(usize),
}

/// How near a seat's entrance they get on where the entrance has no
/// `UseDistance`, metres. From the 360 code: the use task's step
/// (0x822B1F50) walks them to the entrance until they are within its
/// record's distance, 2.0 (0x820C77A4) with no record, then boards.
pub const USE_REACH: f32 = 2.0;

/// They give a thing up when they have not reached it after this long,
/// seconds. A stand-in: the 360 has no such timer, its task fails when
/// the path does (0x822D19C8) or the seat is taken (0x822B22E0), and
/// the port's people have no word of a path failing.
const USE_GIVE_UP: f32 = 30.0;

/// Where a limp body lies: the middle of its nodes over the ground
/// plane, at their lowest. `None` for no nodes.
/// The way someone faces as they get up from a limp body whose nodes
/// (world space) are `nodes`, named by `hashes`: along the ground from
/// `Bone_Hips` to `Bone_Chest`, turned round unless they lie face down.
///
/// From the 360 code (the ragdoll's end, 0x824279F8): she is turned along
/// the hips-to-chest line across the ground, the other way when a value
/// of the ragdoll's is over -0.6 (0x820F97A4). **Inferred**: that value is
/// how far the hips' forward (+z) points up, so lying face down (forward
/// down) keeps the line and anything else turns it round.
pub fn getup_yaw(nodes: &[Mat4], hashes: &[u32]) -> Option<f32> {
    use m2_assets::ragdoll::{CHEST, HIPS};
    let at = |h: u32| {
        hashes
            .iter()
            .position(|&x| x == h)
            .and_then(|i| nodes.get(i))
    };
    let (hips, chest) = (at(HIPS)?, at(CHEST)?);
    let mut line = (chest.w_axis - hips.w_axis).truncate().with_y(0.0);
    if hips.z_axis.y > -0.6 {
        line = -line;
    }
    (line.length_squared() > 1e-8).then(|| line.x.atan2(line.z))
}

/// A standing person's hips over their feet, metres, for the log
/// (invented).
const WATCH_HIPS: f32 = 0.9;

pub(crate) fn limp_middle(nodes: &[Mat4]) -> Option<Vec3> {
    if nodes.is_empty() {
        return None;
    }
    let sum: Vec3 = nodes.iter().map(|m| m.w_axis.truncate()).sum();
    let low = nodes
        .iter()
        .map(|m| m.w_axis.y)
        .fold(f32::INFINITY, f32::min);
    let mid = sum / nodes.len() as f32;
    Some(Vec3::new(mid.x, low, mid.z))
}

/// How far apart a clip's hands get over the whole clip, for its hip
/// height: a rifle held in both hands keeps them close.
pub fn hand_spread(rig: &Rig, c: &BoundClip) -> Option<f32> {
    let (right, left) = crate::combat::hands(&rig.skeleton)?;
    let last = c.clip.frame_count.saturating_sub(1).max(1) as f32;
    let widest = (0..c.clip.frame_count)
        .map(|f| {
            let pose = c.sample(&rig.skeleton, c.info.duration * f as f32 / last);
            let nodes = rig.skeleton.model_matrices(&pose);
            (nodes[right].w_axis - nodes[left].w_axis)
                .truncate()
                .length()
        })
        .fold(0.0, f32::max);
    (c.info.hips > 0.0).then(|| widest / c.info.hips)
}

impl FightClips {
    pub const AIM: u32 = 0x0163_f2aa;
    pub const READY: u32 = 0x178a_5642;
    /// Running with the rifle low across the body, two-handed, likeliest
    /// first (round 152's measures: Jennifer's 4.65 m/s run holds it 34
    /// degrees across, muzzle a little down; the resident's 5.21 m/s
    /// ones 11 degrees across, or 42 with the muzzle up and the rifle
    /// rolled); the run she had, 10912665, is Mattias's.
    pub const RUN_LOW: [u32; 4] = [0xe340_14c3, 0x2105_c540, 0x94b1_e4ac, 0x745e_b940];
    pub const JUMP: u32 = 0xc846_e6fd;
    pub const DIE: u32 = 0x479c_4a51;
    /// The swim stroke and the climb-out (see [`FightClips::swim`]).
    pub const SWIM: u32 = 0xc846_e6fd;
    pub const SWIM_OUT: u32 = 0x97c8_40ed;
    /// The swim gaits: the clips of the `Swim` locomotion node's gait
    /// handles ([`m2_engine::hero_action::SWIM_GAITS`], from the 360 code:
    /// still 3dcb9682, walk 410aacbc, jog 980da78a, run and sprint
    /// 65a19525), each handle's one row in the on-foot table (from
    /// samples). Their root speeds are 0, 0.67, 1.00 and 2.00 m/s. The
    /// still one was 64b3cc44 before, the clip of a handle (82c3b8c6) the
    /// node does not list, picked for its speed.
    pub const SWIM_GAITS: [u32; 4] = [0x4d12_6d78, 0x1b69_9e96, 0x2c6f_a0f0, 0x03bd_0113];
    /// The upright stance's aim movement, the clips of the generic rifle
    /// rows under its handles (from the 360 code: the upright locomotion
    /// node's handle list, 0x82B4DA98, entries 6, 4, 2 and 0, which its
    /// `AimMovementNodes` play, 0x82804AE8): `Upright_Aim_Idle`
    /// (9f4eb947), `Upright_Aim_WalkForward` (61149bc1),
    /// `Upright_Aim_JogForward` (93c5de3a) and `Upright_Aim_RunForward`
    /// (e20d8d5b), then entries 5, 3 and 1 backward
    /// (`Upright_Aim_WalkBackward` 13de8d5d, `JogBackward` 8ece17d0,
    /// `RunBackward` 5f0cd0e3: the backward state's, 0x82809188); the
    /// handles named by their hashes, the clips from samples (the on-foot
    /// table). The alpha's run and sprint are the 360's jog and run.
    pub const AIM_GAITS: [u32; 7] = [
        0xb29a_c474,
        0xce87_ea25,
        0xa207_7e52,
        0x1d5b_7523,
        0x2714_ad0b,
        0x513a_aeda,
        0xcafe_197d,
    ];

    /// The crouched stance's aim movement, in [`Self::AIM_GAITS`]' order:
    /// entries 6, 4, 2, 0, then 5, 3 and 1 of the crouched locomotion
    /// node's handle list (0x82B4DBC0, from the 360 code), `Crouch_Aim_Idle`
    /// (850901f6), `Crouch_Aim_WalkForward` (cdb6b2ca), `..._JogForward`
    /// (614b2e07), `..._RunForward` (1e07933a), `..._WalkBackward`
    /// (3a9730a0), `..._JogBackward` (23a7c407) and `..._RunBackward`
    /// (343e06d0); the clips of their generic rifle rows (from samples,
    /// the on-foot table; soldiers have no rows of their own for them).
    pub const CROUCH_GAITS: [u32; 7] = [
        0x6921_6003,
        0x396e_42bf,
        0x4680_24a0,
        0x62ff_507b,
        0x9548_27a1,
        0x2400_9ff4,
        0x6494_3945,
    ];

    /// Lying to fight, the `Prone` stance's `Idle` row of the stance and
    /// action table (`6802c321`, from samples): handle a4d3c0f8, looping,
    /// the whole body (`FullBody`); built as one clip player, as any
    /// handle without a node of its own (0x82420A00, from the 360 code),
    /// so no aim sweeps over it. Its clip here is the on-foot table's
    /// generic rifle row for the handle (row 268, from samples). Inferred:
    /// the combat mover's lying stance (0x5A86B86B, body stance 2) is the
    /// table's `Prone`.
    pub const PRONE: u32 = 0x8bf2_d70b;

    /// Going down to lie: the combat mover's lying stance is the state
    /// table's `GoProne` message (0x5A86B86B, the hash it asks for), which
    /// takes `Upright` `Idle` to `Upright` `ProneTransition`, and its
    /// `Complete` to `Prone` `Idle` (from samples, the state table). Its
    /// row (handle f9d7a61c, `FullBody`, driven) has generic rifle clip
    /// 479c4a51. Not ported: its root motion (the body is held still).
    /// From `Crouched` `GoProne` goes straight to `Prone` `Idle`; the
    /// alpha's crouched soldiers go down by this clip too (inferred).
    pub const PRONE_DOWN: u32 = 0x479c_4a51;

    /// Getting up: `Stand` takes `Prone` `Idle` to `Prone`
    /// `UprightTransition`, `Complete` to `Upright` `Idle` (the state
    /// table); its row (handle 83b7eec6, `FullBody`) has generic rifle
    /// clip fa4f4753 (from samples).
    pub const PRONE_UP: u32 = 0xfa4f_4753;

    /// Lying and firing: `Prone` `FireWeapon` (from `FireWeapon`, back to
    /// `Prone` `Idle` on `StopFiringWeapon`; the state table), its row
    /// handle a94e2676, looping, `FullBody`, the one clip 86bb335a for
    /// every weapon (from samples). Not ported: `Prone` `ReloadIdle`
    /// (ded8adaf), as the alpha's soldiers do not reload.
    pub const PRONE_FIRE: u32 = 0x86bb_335a;

    /// The crouched stance's shuffles round, standing aimed: entries 27
    /// and 28 of the crouched node's handle list (0x82B4DBC0, from the 360
    /// code), `Crouch_Aim_Shuffle_Left90` (84235d7e) and `..._Right90`
    /// (407b6fa3), their generic rifle rows' clips (from samples). Both
    /// nodes run the one standing step (0x82809D60), whose turns are the
    /// code's own 110 and 90 degrees whatever the clip's name says, so
    /// these play as the upright ones do ([`m2_engine::on_foot::Shuffle`]).
    pub const CROUCH_SHUFFLES: [u32; 2] = [0x791c_c99a, 0x1d53_63b0];

    /// The crouched node's aim sweeps (its entries 14 to 26,
    /// [`m2_engine::aim_sweep::CROUCHED_STANDING`] and on): the clips of
    /// the generic rifle rows under those handles (from samples), low, mid
    /// and high, standing, moving, standing firing and moving firing.
    pub const CROUCHED_SWEEPS: [[u32; 3]; 4] = [
        [0x2793_1bc1, 0x5691_0b91, 0x0742_9b13],
        [0xe8d1_d64c, 0x0706_e0b8, 0x6abf_e5b0],
        [0x0da8_c5cd, 0xdd08_8cf5, 0xc65e_8717],
        [0xcd24_1d16, 0xf588_f172, 0x2552_6b1a],
    ];

    /// The upright stance's shuffles round, standing aimed: entries 27
    /// and 28 of its locomotion node's handle list (0x82B4DA98, from the
    /// 360 code), `Upright_Aim_Shuffle_Left110` (daf1c53a) and
    /// `Upright_Aim_Shuffle_Right90` (3024fd38), named by their hashes.
    /// The clips are the on-foot table's generic rifle rows for them
    /// (from samples), which name the handles; a character's own come
    /// by [`Rig::their_clip`].
    pub const AIM_SHUFFLES: [u32; 2] = [0x6af4_b7e3, 0x14df_b49d];

    /// The swim clip for moving at `moved` m/s and its rate, for a
    /// person of swimming `paces` numbered `id` (for the table rates).
    ///
    /// From the 360 code: the `Swim` stance's locomotion node (built for
    /// 0x614DB965 by 0x8241F878, vtable 0x8206D340) is of the upright
    /// node's class but sets its gait thresholds by its own slot +0x54
    /// (0x827F9920), from the `_HumanPhysics` record's swim paces
    /// (+0x30..+0x3C) where the upright one (0x828070D0) takes +0x20..+0x2C:
    /// halfway from walk to jog, from jog to run, and from run to sprint
    /// (none when the sprint is no faster). The shared picker (0x82807F70)
    /// then picks the stroke as the upright gait is picked
    /// ([`m2_engine::blend::gait`]): still at a level 0.1 m/s or less, and
    /// the node's run and sprint are one stroke ([`Self::SWIM_GAITS`]).
    /// It plays as a gait plays ([`crate::scene::gait_rate`]): moving, at
    /// `moved` over the clip's own speed; still, at its on-foot table
    /// rate. Inferred: without that gait's clip, the old stroke
    /// ([`Self::swim`]) at the same rate.
    pub fn swim_clip(
        &self,
        rig: &Rig,
        paces: [f32; 4],
        moved: f32,
        id: u32,
    ) -> Option<(usize, f32)> {
        let slot = swim_stroke(paces, moved);
        let clip = self.swim_gaits[slot].or(self.swim)?;
        let gait = if slot == 0 { Gait::Idle } else { Gait::Walk };
        let hash = rig.clips[clip].hash;
        let rate = crate::scene::gait_rate(
            gait,
            Some(rig.clips[clip].info.speed),
            moved,
            Some((hash, rig.time_scales.get(&hash).copied())),
            id,
        );
        Some((clip, rate))
    }
    /// Down on the ground, getting up, and subdued: the on-foot tables'
    /// `KnockedDown` `Idle` (handle 8cf722a8), `KnockedDown` `Getup`
    /// (ade601a9) and `Subdued` `Idle` (dbd4f17d), from samples.
    pub const KNOCKED: u32 = 0xbe25_dc0c;
    pub const GETUP: u32 = 0xaeb6_c9bd;
    /// `FallImpactLight`'s and `FallImpactHeavy`'s clips (from samples).
    pub const FALL_LIGHT: u32 = 0x580a_a328;
    pub const FALL_HEAVY: u32 = 0x1897_ecf1;
    pub const SUBDUED: u32 = 0xf550_757d;
    /// A panicking passer-by cowering: `Upright` `CowerKneel` (handle
    /// 87a1fcf0), `Cower` `Idle` (47ab5043, looped) and `Cower` `Getup`
    /// (795a0891), their clips for no weapon (from samples: the stance
    /// and action table, the on-foot table). The state table takes
    /// `CowerKneel` to `Cower` `Idle` on `Complete`, and `Stand` to
    /// `Getup`.
    pub const COWER: [u32; 3] = [0xcf68_f8f5, 0x9c02_a371, 0xc9ef_c7ec];
    /// `Upright` `SubdueAttacker` (handle 1f5c7822) and `KnockedDown`
    /// `SubdueDefender` (f2a2998a): from samples, each handle's one
    /// on-foot row (anyone, anything held) gives one clip.
    pub const SUBDUE: u32 = 0x450c_1354;
    pub const SUBDUE_DEFENDER: u32 = 0x8a67_3369;
    /// Jennifer's running take-offs (0.93 s, 3.6 m/s), then the
    /// resident's; standing (0.37 s).
    pub const TAKEOFF: [u32; 4] = [0xdaf7_966f, 0x4fdb_3497, 0x0e18_b683, 0x47af_6321];
    pub const TAKEOFF_STILL: [u32; 1] = [0x3aee_9ae8];
    /// Jennifer's landings on the run (0.37 s, 6.4 m/s) and standing
    /// (0.47 s).
    pub const LAND: [u32; 3] = [0xfe10_b04e, 0xd325_9f36, 0xf57a_8dea];
    pub const LAND_STILL: [u32; 4] = [0xbe97_1f8f, 0xe4dc_de37, 0x3c17_66b3, 0x4de5_ef60];
    /// Grenade throws, likeliest first: a whole throw of 0.77 s (release
    /// 0.30 s in), one of 1.74 s (0.80 s), a short one (0.47 s).
    pub const THROW: [u32; 3] = [0xec6f_fa31, 0xb2e6_acf6, 0x91eb_aa5c];
    /// The high bash, likeliest first: of the twelve clips with a
    /// `meleebash`, these alone bring the rifle's butt down (round 91's
    /// pictures: a one-handed overhead smash, fe47371e leaning into it;
    /// the rest jab with the muzzle), and with the launcher they club with
    /// its back end.
    pub const BASH_CLIPS: [u32; 4] = [0xfe47_371e, 0xdb08_bd63, 0x0efe_2b64, 0xf997_6b4d];
    /// The event a throw lets go of the grenade at.
    const RELEASE: &str = "releasegrenade";
    /// The events a melee bash lands at, high and low.
    const BASH: &str = "meleebash";
    const BASH_LOW: &str = "MeleeBashLow";

    /// The clips by name and by their events; a hero's not of another
    /// hero's own group ([`Rig::foreign`]: Jennifer's run and jumps are
    /// hers), so that the next listed, everyone's, is taken.
    pub fn find(rig: &Rig) -> Self {
        let find = |hash| {
            let hash = rig.their_clip(hash);
            rig.clips
                .iter()
                .position(|c| c.hash == hash && !rig.foreign.contains(&hash))
        };
        let first = |hashes: &[u32]| hashes.iter().find_map(|&h| find(h));
        let throw = Self::THROW.iter().find_map(|&h| {
            let i = find(h)?;
            let release = rig.clips[i]
                .clip
                .events
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case(Self::RELEASE))
                .map(|e| e.time)?;
            Some((i, release))
        });
        let ready = find(Self::READY);
        // Of the clips carrying `event`, the one starting nearest the rifle
        // held ready, and when in it the event comes.
        let by_event = |event: &str| {
            Self::carrying(rig, event, ready)
                .first()
                .map(|&(i, at, _)| (i, at))
        };
        Self {
            aim: find(Self::AIM),
            ready,
            run_low: first(&Self::RUN_LOW),
            jump: find(Self::JUMP),
            takeoff: first(&Self::TAKEOFF),
            takeoff_still: first(&Self::TAKEOFF_STILL),
            land: first(&Self::LAND),
            land_still: first(&Self::LAND_STILL),
            throw,
            die: find(Self::DIE),
            bash: Self::BASH_CLIPS
                .iter()
                .find_map(|&h| {
                    let i = find(h)?;
                    let blow = rig.clips[i]
                        .clip
                        .events
                        .iter()
                        .find(|e| e.name.eq_ignore_ascii_case(Self::BASH))?;
                    Some((i, blow.time))
                })
                .or_else(|| by_event(Self::BASH)),
            bash_low: by_event(Self::BASH_LOW),
            swim: find(Self::SWIM),
            swim_out: find(Self::SWIM_OUT),
            swim_gaits: Self::SWIM_GAITS.map(find),
            aim_gaits: Self::AIM_GAITS.map(find),
            crouch_gaits: Self::CROUCH_GAITS.map(find),
            prone: find(Self::PRONE),
            prone_down: find(Self::PRONE_DOWN),
            prone_up: find(Self::PRONE_UP),
            prone_fire: find(Self::PRONE_FIRE),
            crouch_shuffles: Self::CROUCH_SHUFFLES.map(find),
            aim_shuffles: Self::AIM_SHUFFLES.map(find),
            knocked: find(Self::KNOCKED),
            getup: find(Self::GETUP),
            stand_in: find(m2_assets::animation_table::NO_ANIMATION),
            fall_light: find(Self::FALL_LIGHT),
            fall_heavy: find(Self::FALL_HEAVY),
            subdued: find(Self::SUBDUED),
            cower: Self::COWER.map(find),
            subdue: find(Self::SUBDUE),
            subdue_defender: find(Self::SUBDUE_DEFENDER),
            carried: Self::CARRIED.map(|a| Self::by_action(rig, "Carried", a)),
            side_steps: [("Upright", "SidestepLeft"), ("Upright", "SidestepRight")]
                .map(|(s, a)| Self::by_action(rig, s, a)),
            stances: [("Crouched", "Idle"), ("Prone", "Idle")]
                .map(|(s, a)| Self::by_action(rig, s, a)),
            cover: std::array::from_fn(|k| {
                let (s, a) = Self::ACTION_KEYS[4 + k];
                Self::by_action(rig, s, a)
            }),
            crouch: Self::CROUCH_HANDLES.map(|h| {
                let clip = *rig.theirs.get(&h)?;
                rig.clips.iter().position(|c| c.hash == clip)
            }),
            cover_idles: [
                Self::by_action(rig, "UprightCoverLeft", "Idle"),
                Self::by_action(rig, "UprightCoverRight", "Idle"),
                Self::by_action(rig, "CrouchCover", "Idle"),
            ],
        }
    }

    /// The actions whose clips a person's rig keeps
    /// ([`crate::scene::Rig::for_character`], by [`Self::action_key`]),
    /// stance and action: the combat mover's side-steps (0x822C7730 posts
    /// them; their hashes are [`m2_engine::ai_mover::Side::action`]) and
    /// the idles of the stances its `crouch` and `GoProne` messages lead to
    /// (the human state table: `Crouched`, `Prone`).
    pub const ACTION_KEYS: [(&'static str, &'static str); 22] = [
        ("Upright", "SidestepLeft"),
        ("Upright", "SidestepRight"),
        ("Crouched", "Idle"),
        ("Prone", "Idle"),
        ("Upright", "EnterCoverLeft"),
        ("Upright", "EnterCoverRight"),
        ("Upright", "EnterCoverLeftInPlace"),
        ("Upright", "EnterCoverRightInPlace"),
        ("Upright", "EnterCoverKneel"),
        ("UprightCoverLeft", "ExitCover"),
        ("UprightCoverRight", "ExitCover"),
        ("CrouchCover", "ExitCover"),
        ("Upright", "DiveLeft"),
        ("Upright", "DiveRight"),
        ("Prone", "FireWeapon"),
        ("UprightCoverLeft", "Idle"),
        ("UprightCoverRight", "Idle"),
        ("CrouchCover", "Idle"),
        ("Carried", "Pickup"),
        ("Carried", "Idle"),
        ("Carried", "Walk"),
        ("Carried", "Jog"),
    ];

    /// The `Carried` stance's actions, by [`Self::carried`]: the human
    /// state table takes `Pickup` to `Idle` on `Complete`, and the
    /// carrier's `CarryMove*` messages between `Idle`, `Walk` and `Jog`
    /// (its `Run` plays the jog's clip, as the carrier's own does).
    pub const CARRIED: [&'static str; 4] = ["Pickup", "Idle", "Walk", "Jog"];

    /// The cover actions a spot gives ([`m2_engine::ai_mover::spot_clips`]),
    /// in [`Self::ACTION_KEYS`] from its fifth: `ExitCover` by the cover
    /// stance its way in led to (`EnterCoverLeft*` to `UprightCoverLeft`,
    /// `*Right*` to `UprightCoverRight`, `EnterCoverKneel` to
    /// `CrouchCover`).
    pub fn cover_clip(&self, action: u32, stance: CoverStance) -> Option<usize> {
        use m2_engine::ai_mover as m;
        let k = match action {
            m::ENTER_COVER_LEFT => 0,
            m::ENTER_COVER_RIGHT => 1,
            m::ENTER_COVER_LEFT_IN_PLACE => 2,
            m::ENTER_COVER_RIGHT_IN_PLACE => 3,
            m::ENTER_COVER_KNEEL => 4,
            m::EXIT_COVER => match stance {
                CoverStance::Left => 5,
                CoverStance::Right => 6,
                CoverStance::Kneel => 7,
            },
            m::DIVE_LEFT => 8,
            m::DIVE_RIGHT => 9,
            _ => return None,
        };
        self.cover[k]
    }

    /// The `Crouched` stance's locomotion node (built by 0x8280EC68, the
    /// `Upright` node's class with its own gait list at 0x82B4DBC0): its
    /// standing `Crouch_Idle` (d491dd44) and `Crouch_Walk_Forward`
    /// (5e7adcc3), the one gait its pick (0x8280ECF8) ever gives; and
    /// `Crouched` `FireWeapon`'s upper-body handle (a79a368c), played
    /// over them (the stance and action table: `ActionMask` `UpperBody`,
    /// `LocomotionMask` db9c23dc). A rig keeps their clips by the handle.
    pub const CROUCH_HANDLES: [u32; 3] = [0xd491_dd44, 0x5e7a_dcc3, 0xa79a_368c];

    /// How a rig keeps an action's clip: stance and action together (an
    /// action's name is not unique across stances).
    pub fn action_key(stance: &str, action: &str) -> u32 {
        m2_assets::name_hash(&format!("{stance}.{action}"))
    }

    fn by_action(rig: &Rig, stance: &str, action: &str) -> Option<usize> {
        let clip = *rig.theirs.get(&Self::action_key(stance, action))?;
        rig.clips.iter().position(|c| c.hash == clip)
    }
    /// The side-steps' action hashes (for checking).
    #[cfg(test)]
    pub const SIDESTEP_LEFT: u32 = 0x9424_7d15;
    #[cfg(test)]
    pub const SIDESTEP_RIGHT: u32 = 0x0c69_7af4;

    /// When in `clip` a throw lets go of the grenade (its
    /// `releasegrenade` event), if it has one.
    pub fn release(clip: &BoundClip) -> Option<f32> {
        clip.clip
            .events
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(Self::RELEASE))
            .map(|e| e.time)
    }

    /// The clips carrying `event` (not another hero's): each one's index,
    /// when in it the event comes, and how far its first pose is from the
    /// rifle held ready (clip `ready`), nearest first.
    fn carrying(rig: &Rig, event: &str, ready: Option<usize>) -> Vec<Carrying> {
        let mut list: Vec<Carrying> = rig
            .clips
            .iter()
            .enumerate()
            .filter(|(_, c)| !rig.foreign.contains(&c.hash))
            .filter_map(|(i, c)| {
                let at = c
                    .clip
                    .events
                    .iter()
                    .find(|e| e.name.eq_ignore_ascii_case(event))?
                    .time;
                let off = ready.map_or(0.0, |r| c.posture_distance_to(&rig.clips[r]));
                Some((i, at, off))
            })
            .collect();
        list.sort_by(|a, b| a.2.total_cmp(&b.2));
        list
    }

    /// The clips carrying a bash's events, high and low ([`carrying`](Self::carrying)).
    pub fn by_posture(rig: &Rig) -> [(&'static str, Vec<Carrying>); 2] {
        let ready = rig.clips.iter().position(|c| c.hash == Self::READY);
        [Self::BASH, Self::BASH_LOW].map(|e| (e, Self::carrying(rig, e, ready)))
    }

    /// Each slot's name ([`slots`](Self::slots)'s, in its order) and the
    /// clip of Jennifer's that keys it in the on-foot animation table:
    /// the first row listing it gives the slot's animation handle
    /// ([`m2_assets::animation_table::character_clip`]). Her clip of each
    /// slot as picked by name (the first listed), and for the low bash the
    /// one picked on her rig by its event (`0ae19446`, PC log of
    /// 2026-10-08). Measured on the PC (2026-10-09), the handles are:
    /// aim `9f4eb947`, ready `f2322e08` (her row there is a pistol one),
    /// run `b99ad3b3`, jump `cca02d6b` (anyone's, anything held),
    /// take-offs `2ae219a8` and `24af79c8`, landings `42f2ab41` and
    /// `d1f2ee32` (her rows there are rocket ones), throw `399f45f4`
    /// (with a grenade in use), bashes `fbc71879` and `7a9110c8`, die
    /// `f9d7a61c`.
    ///
    /// A clip is listed under more than one handle, so a key can give
    /// another action's: by the stance and action table `fbc71879` is the
    /// `Crouched` stance's `MeleeBash`, `24af79c8` is
    /// `DieAnimatedRagdoll`'s and `cca02d6b` is `Swim` `EnterSwim`'s. The
    /// landings and bashes, whose actions the 360 code names, are looked
    /// up by action instead ([`crate::held::slot_handles`]: the upright
    /// `MeleeBash` is `bccb7ce4`), and the player's throw by its own
    /// ([`crate::held::throw_clip`]). The take-offs, the jump and the
    /// death stay keyed by clip until their actions are traced.
    pub const TABLE_KEYS: [(&'static str, u32); 12] = [
        ("aim", Self::AIM),
        ("ready", Self::READY),
        ("run", Self::RUN_LOW[0]),
        ("jump", Self::JUMP),
        ("take-off", Self::TAKEOFF[0]),
        ("standing take-off", Self::TAKEOFF_STILL[0]),
        ("land", Self::LAND[0]),
        ("standing land", Self::LAND_STILL[0]),
        ("throw", Self::THROW[0]),
        ("bash", Self::BASH_CLIPS[0]),
        ("low bash", 0x0ae1_9446),
        ("die", Self::DIE),
    ];

    /// A hero's, by the on-foot animation table: each slot's clip as
    /// `theirs` gives the hero one for the slot's key
    /// ([`TABLE_KEYS`](Self::TABLE_KEYS)), where that clip is on the rig
    /// and not another hero's; throws and bashes only with their event.
    /// Returns the clips the table settled, which
    /// [`own_group`](Self::own_group) leaves be. A slot `theirs` gives
    /// nothing keeps what it was picked by.
    pub fn by_table(&mut self, rig: &Rig, theirs: &dyn Fn(u32) -> Option<u32>) -> HashSet<usize> {
        let index = |hash: u32| {
            rig.clips
                .iter()
                .position(|c| c.hash == hash && !rig.foreign.contains(&hash))
        };
        let event_at = |i: usize, name: &str| {
            rig.clips[i]
                .clip
                .events
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case(name))
                .map(|e| e.time)
        };
        let key = |slot: &str| {
            Self::TABLE_KEYS
                .iter()
                .find(|k| k.0 == slot)
                .map_or(0, |k| k.1)
        };
        let mut settled = HashSet::new();
        let mut table = |slot: &mut Option<usize>, name: &str| {
            if let Some(i) = theirs(key(name)).and_then(index) {
                *slot = Some(i);
                settled.insert(i);
            }
        };
        table(&mut self.aim, "aim");
        table(&mut self.ready, "ready");
        table(&mut self.run_low, "run");
        table(&mut self.jump, "jump");
        table(&mut self.takeoff, "take-off");
        table(&mut self.takeoff_still, "standing take-off");
        table(&mut self.land, "land");
        table(&mut self.land_still, "standing land");
        table(&mut self.die, "die");
        let mut timed = |slot: &mut Option<(usize, f32)>, name: &str, event: &str| {
            if let Some(i) = theirs(key(name)).and_then(index)
                && let Some(at) = event_at(i, event)
            {
                *slot = Some((i, at));
                settled.insert(i);
            }
        };
        timed(&mut self.throw, "throw", Self::RELEASE);
        timed(&mut self.bash, "bash", Self::BASH);
        timed(&mut self.bash_low, "low bash", Self::BASH_LOW);
        settled
    }

    /// Each slot's clip, by the slot's name (for the logs).
    pub fn slots(&self) -> [(&'static str, Option<usize>); 12] {
        [
            ("aim", self.aim),
            ("ready", self.ready),
            ("run", self.run_low),
            ("jump", self.jump),
            ("take-off", self.takeoff),
            ("standing take-off", self.takeoff_still),
            ("land", self.land),
            ("standing land", self.land_still),
            ("throw", self.throw.map(|t| t.0)),
            ("bash", self.bash.map(|t| t.0)),
            ("low bash", self.bash_low.map(|t| t.0)),
            ("die", self.die),
        ]
    }

    /// A hero's: where a clip picked by name is not of the hero's own
    /// group ([`Rig::own`]) nor `settled` by the on-foot table
    /// ([`by_table`](Self::by_table)) and the group has clips of that
    /// kind, the group's (heroes round 02: each group holds its hero's
    /// runs, jumps, landings, throws and low bashes, told apart by their
    /// events and root speeds); of several, the one starting nearest the
    /// rifle held ready. The group holds runs and jumps that are not the
    /// rifle's too, so a run must go forward standing (as the gaits are
    /// chosen, [`m2_engine::Locomotion`]) with the hands kept together as
    /// the two-handed run picked by name keeps them, and a jump on the run
    /// must go forward. The high bash stays the butt smash picked from
    /// pictures (the groups' `meleebash` clips are not known to be one).
    pub fn own_group(mut self, rig: &Rig, settled: &HashSet<usize>) -> Self {
        if rig.own.is_empty() {
            return self;
        }
        let own = |i: Option<usize>| {
            i.is_some_and(|i| settled.contains(&i) || rig.own.contains(&rig.clips[i].hash))
        };
        let has = |c: &BoundClip, word: &str| {
            c.clip
                .events
                .iter()
                .any(|e| e.name.to_ascii_lowercase().contains(word))
        };
        // A short clip of the air alone carries the bare `jump` event.
        let air = |c: &BoundClip| {
            c.clip
                .events
                .iter()
                .any(|e| e.name.eq_ignore_ascii_case("jump"))
        };
        let candidates = |keep: &dyn Fn(&BoundClip) -> bool| -> Vec<usize> {
            rig.clips
                .iter()
                .enumerate()
                .filter(|(_, c)| rig.own.contains(&c.hash) && keep(c))
                .map(|(i, _)| i)
                .collect()
        };
        // Of several, the one starting nearest the rifle held ready (as
        // the low bash is picked).
        let ready = self.ready;
        let nearest = |list: Vec<usize>| -> Option<usize> {
            list.into_iter().min_by(|&a, &b| {
                let d = |i: usize| {
                    ready.map_or(0.0, |r| rig.clips[i].posture_distance_to(&rig.clips[r]))
                };
                d(a).total_cmp(&d(b))
            })
        };
        let swap = |slot: &mut Option<usize>, keep: &dyn Fn(&BoundClip) -> bool| {
            if !own(*slot)
                && let Some(i) = nearest(candidates(keep))
            {
                *slot = Some(i);
            }
        };
        // Forward and standing, as `Locomotion` takes its gaits.
        let forward = rig.locomotion.as_ref().map(|l| l.forward);
        let ahead = |c: &BoundClip| forward.is_some_and(|f| c.info.direction.dot(f) > 0.95);
        let standing = |c: &BoundClip| c.info.hips > 0.85;
        let spread = |c: &BoundClip| hand_spread(rig, c);
        // Two-handed: nearer the spread of the run picked by name (the
        // rifle low across the body in both hands) than that of the run
        // gait (the arms free). Without both, or with the gait's hands no
        // further apart, no run is swapped.
        let runs = (
            self.run_low.and_then(|i| spread(&rig.clips[i])),
            rig.gait_clip(Gait::Run).and_then(|i| spread(&rig.clips[i])),
        );
        let two_handed = |c: &BoundClip| match (runs, spread(c)) {
            ((Some(both), Some(free)), Some(s)) if both < free => s < (both + free) * 0.5,
            _ => false,
        };
        let running = |c: &BoundClip| has(c, "footstep_run") && (4.0..6.0).contains(&c.info.speed);
        let listed = if own(self.run_low) {
            Vec::new()
        } else {
            candidates(&running)
        };
        for i in listed {
            let c = &rig.clips[i];
            eprintln!(
                "hero clips: own run {:08x}: {:.2} m/s, {}, {}, hands {} apart for the hips (two-handed run {}, run gait {}): {}",
                c.hash,
                c.info.speed,
                if ahead(c) { "forward" } else { "not forward" },
                if standing(c) {
                    "standing"
                } else {
                    "not standing"
                },
                spread(c).map_or("?".to_owned(), |s| format!("{s:.2}")),
                runs.0.map_or("?".to_owned(), |s| format!("{s:.2}")),
                runs.1.map_or("?".to_owned(), |s| format!("{s:.2}")),
                if ahead(c) && standing(c) && two_handed(c) {
                    "the rifle's"
                } else {
                    "not the rifle's"
                },
            );
        }
        swap(&mut self.run_low, &|c| {
            running(c) && ahead(c) && standing(c) && two_handed(c)
        });
        swap(&mut self.takeoff, &|c| {
            has(c, "jumptakeoff") && c.info.speed >= 1.0 && ahead(c)
        });
        swap(&mut self.takeoff_still, &|c| {
            has(c, "jumptakeoff") && c.info.speed < 0.5
        });
        swap(&mut self.land, &|c| {
            has(c, "jumpland")
                && !air(c)
                && c.info.speed >= 3.0
                && c.info.duration >= 0.3
                && ahead(c)
        });
        swap(&mut self.land_still, &|c| {
            has(c, "jumpland") && !air(c) && c.info.speed < 0.5 && c.info.duration <= 1.0
        });
        // Throws and bashes keep when in them the grenade leaves or the
        // blow lands.
        let event_at = |i: usize, name: &str| {
            rig.clips[i]
                .clip
                .events
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case(name))
                .map(|e| e.time)
        };
        for (slot, name) in [
            (&mut self.throw, Self::RELEASE),
            (&mut self.bash_low, Self::BASH_LOW),
        ] {
            if own(slot.map(|(i, _)| i)) {
                continue;
            }
            if let Some(i) = nearest(candidates(&|c| {
                c.clip
                    .events
                    .iter()
                    .any(|e| e.name.eq_ignore_ascii_case(name))
            })) && let Some(at) = event_at(i, name)
            {
                *slot = Some((i, at));
            }
        }
        self
    }

    /// The entry of [`aim_gaits`](Self::aim_gaits) for `gait`, walking
    /// backwards or not.
    pub fn aim_gait_index(gait: Gait, back: bool) -> usize {
        match (gait, back) {
            (Gait::Idle, _) => 0,
            (Gait::Walk, false) => 1,
            (Gait::Run, false) => 2,
            (Gait::Sprint | Gait::FullSprint, false) => 3,
            (Gait::Walk, true) => 4,
            (Gait::Run, true) => 5,
            (Gait::Sprint | Gait::FullSprint, true) => 6,
        }
    }

    /// Every clip, for rebinding.
    pub fn all(&self) -> impl Iterator<Item = usize> {
        [
            self.aim,
            self.ready,
            self.run_low,
            self.jump,
            self.die,
            self.prone,
            self.prone_down,
            self.prone_up,
            self.prone_fire,
        ]
        .into_iter()
        .chain(self.aim_gaits)
        .chain(self.crouch_gaits)
        .chain(self.aim_shuffles)
        .chain(self.crouch_shuffles)
        .chain(self.cower)
        .chain(self.carried)
        .flatten()
    }
}

/// The least health the 360's damage code leaves an unkillable object
/// (`Object.SetUnkillable`): a hit that would take it lower takes it to
/// this (0x822889F8, its 1.0 at 0x820baee8). Invincible ones take nothing.
pub const UNKILLABLE_FLOOR: f32 = 1.0;

#[derive(Debug)]
pub struct Npc {
    pub kind: usize,
    pub soldier: bool,
    pub character: Character,
    pub facing: f32,
    pub rig: Rig,
    /// False until there is ground under them to stand on.
    pub landed: bool,
    /// Made in the air by the scripts with their template's gravity scale
    /// (a paratrooper under his chute): until [`landed`](Self::landed) they
    /// fall from where they were made rather than being set on the ground.
    pub dropped: bool,
    /// Whether they are off the ground and where they left it: a fall
    /// that hurts as they come down ([`m2_engine::on_foot::fall_impact`]).
    pub fall: m2_engine::on_foot::FallWatch,
    /// Their health as the scripts last heard it
    /// ([`People::take_health_changes`]).
    reported_hp: Option<f32>,
    /// The layer entity that placed them (soldiers).
    pub spawn: Option<u32>,
    /// The layer that placed them (a state layer or a static sub-layer):
    /// they go when it does.
    pub layer: Option<u32>,
    /// The faction they are of ([`faction_of`]), if an army's.
    pub faction: Option<&'static str>,
    /// Whom they go for ([`People::war`]).
    pub slot: m2_engine::ai_target::Slot,
    /// How hot they are from having someone to go for: their scores
    /// count half again while any is left ([`m2_engine::ai_target::Heat`]).
    pub heat: m2_engine::ai_target::Heat,
    /// Their own attitude to each army they have perceived one of
    /// ([`m2_engine::ai_target::Attitude`]): it follows the relation
    /// down at once and back up slowly.
    attitudes: Vec<(&'static str, m2_engine::ai_target::Attitude)>,
    /// Where the person in their slot now is, unless that's her.
    pub foe_at: Option<Vec3>,
    /// The armour class of the vehicle they go for, if it is one.
    foe_armour: Option<u32>,
    /// That vehicle's body, which their sight lines to it pass through.
    foe_body: Option<m2_engine::VehicleId>,
    /// Until they next look for a target, seconds.
    /// His perception lanes' timers ([`m2_engine::ai_target::Lanes`]).
    lanes: m2_engine::ai_target::Lanes,
    /// His records of whom he has sensed ([`m2_engine::ai_sense`]), kept
    /// 30 s past the last; those his last look found he goes on rating
    /// each think between looks, as the 360 rates the records it keeps
    /// (0x822DDF50); hers by [`HER`].
    pub senses: m2_engine::ai_sense::SenseTable,
    /// His ten stimulus timers ([`m2_engine::mind_timers`]): his
    /// sighting call goes out at most once every 8 to 10 s.
    pub stim_timers: m2_engine::mind_timers::MindTimers,
    /// His goals ([`m2_engine::ai_goals`]), and when each heard event's
    /// record may be handled again (seconds left, by record number).
    pub goals: m2_engine::ai_goals::Goals,
    handled: HashMap<u32, f32>,
    /// The sound they last picked as the loudest, and its hold.
    loudest: m2_engine::stimulus::Loudest,
    /// Which ways things happened around him ([`m2_engine::danger`]).
    pub danger: m2_engine::danger::DangerSectors,
    /// Time the AI's budget skipped him for, carried to his next update
    /// (the 360's mind clock, +0x1160).
    mind_clock: f32,
    /// Diving out of a vehicle's way (his `react` goal taken).
    diving: bool,
    /// His plan ([`m2_engine::ai_plan_run`]) and the goal it serves.
    pub plan: Option<m2_engine::ai_plan_run::PlanRun>,
    plan_for: Option<(m2_engine::ai_goals::GoalKind, u32)>,
    /// The vehicle he goes to board (index into the scene's vehicles) and
    /// the entrance he runs to.
    pub board_to: Option<(usize, Vec3)>,
    /// From how far they can see the one they look at, unless that's
    /// her ([`People::war`]).
    foe_reach: Option<f32>,
    /// Who last shot them, of another army.
    shot_by: Option<u32>,
    /// Who of another army they last heard fire ([`People::heard_shot`]).
    heard: Option<u32>,
    /// She hurt them: they fight her while her pursuit lasts, but not while
    /// she passes for one of theirs ([`People::set_disguise`]).
    pub provoked: bool,
    /// Their attitude to her from an infraction the scripts added
    /// (`Ai.AddInfraction`: their record of her's +0xE4): they fight her
    /// while it is low enough to attack, as it calms back to their
    /// faction's relation to the PMC ([`People::add_infraction`]).
    pub her_attitude: Option<m2_engine::ai_target::Attitude>,
    /// They take part in the living world (`Ai.LivingWorld`, the 360's
    /// +0x17DD bit 7): standing at a post, pushed more than
    /// [`LIVING_WORLD_SLACK`] from the spot they stood at, they walk back
    /// to it. Off (`MrxFollow` for one following her), they stay where
    /// they end up.
    pub living_world: bool,
    /// The spot they took their post at, and whether they are walking back
    /// to it ([`Npc::living_world`]).
    post_at: Option<Vec3>,
    returning: bool,
    /// Their `HibernationControl` `Distance`, metres: how far off they go
    /// to sleep ([`m2_engine::population::hibernation_awake`]).
    distance: f32,
    /// Sent from a spawner's list.
    listed_spawn: Option<usize>,
    /// Their death was taken as an infraction already.
    pub reported_dead: bool,
    /// Hurt since the last look ([`People::pursue`]).
    pub hurt_by_her: bool,
    /// She killed them (her shots, blasts or vehicle): the scripts hear
    /// who killed them ([`People::her_kills`]).
    pub killed_by_her: bool,
    /// What they hold against her: the deeds of hers they perceived
    /// ([`People::witness`], 0x822DEFC0), which their reporter reports.
    pub tally: m2_engine::infractions::Tally,
    /// A story character (placed by a layer, not fighting: `Carmona`):
    /// the scripts', they stay where they are put and never run.
    pub held: bool,
    /// Of no army, brought into play on foot by the scripts and not
    /// fighting ([`People::bring_scripted`]): they don't run and are no
    /// civilian unless their labels say so, as while the port had them as
    /// soldiers. Falls hurt them and they sense, unlike the
    /// [`held`](Self::held). Inferred: the original's was not read.
    pub steady: bool,
    /// The gun their template hands them (`None`: they are
    /// empty-handed): what is drawn, and how fast and hard it fires.
    pub gun: Option<HandGun>,
    /// A launcher their template hands them as well (the AT soldiers'):
    /// they reach for it when it rates what she is in higher than their
    /// gun does ([`Npc::fight`]).
    pub launcher: Option<NpcLauncher>,
    /// Set by a tick when a soldier fires his launcher; the fight takes
    /// the shot ([`crate::combat`]).
    pub launches: bool,
    /// His homing launcher's lock ([`crate::homing`]).
    pub seeking: crate::homing::Seeking<m2_engine::VehicleId>,
    /// Seconds before he fires his launcher again.
    launcher_wait: f32,
    pub hp: f32,
    /// The scripts keep them from dying (`Object.SetUnkillable`): hurt,
    /// their health stops at [`UNKILLABLE_FLOOR`].
    pub unkillable: bool,
    /// The health they started with (their template's for a soldier, 100
    /// for a civilian): the HUD's target arc shows a share of it.
    pub most_hp: f32,
    pub alive: bool,
    /// A soldier turned on the player.
    pub alert: bool,
    /// Set by a tick when a soldier fires; the fight takes the shot.
    pub fires: bool,
    /// Where his aim has wandered off his target, and what his rounds
    /// have widened his gun's cone by: as the 360's AI aims and fires
    /// ([`m2_engine::weapons::AimWander`], [`m2_engine::weapons::Bloom`]).
    pub aim_wander: m2_engine::weapons::AimWander,
    /// His fire control's watch on his target's motion, for the lead
    /// (0x822C95D8, [`m2_engine::gunner_aim::Watch`]), and whether it is
    /// her it watches (a new target starts it afresh).
    pub lead: m2_engine::gunner_aim::Watch,
    pub lead_on_her: bool,
    pub bloom: m2_engine::weapons::Bloom,
    /// The pace their walking picked this tick ([`m2_engine::on_foot::pace`]):
    /// what the 360 keeps in bits 0x3800 of the character record's +0x3C
    /// (0x8217A56C), which the stagger picker reads as on the move.
    pace_now: m2_engine::on_foot::Pace,
    /// Out of view: frames since their last step, and the time they
    /// have to make up ([`OffScreen`]).
    off_screen: OffScreen,
    cooldown: f32,
    /// How their template fights (a plain VZ soldier's when unknown).
    pub ai: AiProfile,
    /// In a fight: where they last saw her, and for how long they haven't.
    last_seen: Option<Vec3>,
    unseen: f32,
    /// Seconds since he last saw or heard her, whatever he was doing; no
    /// end of them before he first does ([`Npc::sense_her`]).
    unsensed: f32,
    /// Seconds to his next look only for whether he is aware of her; put
    /// off while his fight looks at her itself ([`Npc::look_for_her`]).
    aware_look: f32,
    /// Seconds to the next look about.
    look: f32,
    /// In a fight, the 360's combat mover ([`m2_engine::ai_mover`]); and
    /// a side-step under way: where to and for how much longer.
    mover: Option<Mover>,
    /// The side-step's walk, m/s, while its clip plays (none: his
    /// `CombatSpeed`).
    step_speed: Option<f32>,
    /// Heard, not seen: the 360's investigation of the noise.
    investigate: Option<Investigate>,
    /// Alert to her, he does not walk after her as a fighter does
    /// ([`People::keeps_his_place`], each tick).
    keeps_place: bool,
    step: Option<(Vec3, f32)>,
    /// Set by a tick when a soldier throws a grenade, at where; the
    /// fight lobs it.
    pub throws: Option<Vec3>,
    /// Their look: per node of their model, hidden (the heads, bodies
    /// and kit their mixer didn't pick, [`People::dress`]); empty for the
    /// model's own.
    pub outfit: Vec<bool>,
    /// The chatter table their looks give them ([`People::voice_of`]).
    voice: Option<u32>,
    /// The grenade pause all fighters share (one global in the 360,
    /// [`m2_engine::ai_mover::PAUSE`]): what is left of it as his turn comes
    /// ([`People::grenade_pause`]), and a new one he set in it.
    grenade_pause: f32,
    pub grenade_pause_set: Option<f32>,
    /// The smarter soldiers' settings (off: the original's).
    pub smart: SmarterAi,
    /// The armour class of what she is in (`ObjectHint`'s `Armor`, 1 to
    /// 4; 1 on foot), from [`People::target_armour`].
    pub target_armour: u32,
    /// What his target is (`ObjectHint`), and what it takes of his gun's
    /// and his launcher's damage (the damage table's cells), for what
    /// each is worth against it ([`m2_engine::ai_target::weapon_worth`]).
    pub target_hint: m2_engine::ai_target::Hint,
    pub target_takes: [f32; 2],
    /// The weapon he has up: 0 his gun, 1 his launcher; none when neither
    /// is worth anything against his target (0x822EF4C0).
    pub weapon: Option<usize>,
    /// Until he next chooses his weapon, seconds.
    weapon_wait: f32,
    /// From how far those with `Vision` 1 can see her, metres.
    pub her_visibility: f32,
    /// From how far those with `Hearing` 1 can hear her, metres.
    pub her_audibility: f32,
    /// The body of the vehicle she drives, which does not hide her from
    /// them ([`LineTo::Her`]).
    her_body: Option<m2_engine::VehicleId>,
    /// He has remarked on her since his record of her was made (its +0xE8
    /// bit 0x20000000, 0x822DAEE8).
    her_remarked: bool,
    /// Saw her this tick for the first time in the fight (smarter: he
    /// calls it out).
    spotted: bool,
    /// Smarter: running to cover, or down in it, for how much longer;
    /// and the seconds since he was last hit.
    cover: Option<(Vec3, f32)>,
    hit: bool,
    /// His way to where he is going ([`Route`]).
    pub route: Route,
    /// His fire control's burst and pause ([`FireCycle`], 0x822F0098), and
    /// seconds since his last round.
    fire_cycle: FireCycle,
    /// Whether her camera has him in view (its heading within 90 degrees
    /// of him, seen from above: 0x822EC720), as last set by
    /// [`People::camera`]; out of view his pauses are doubled.
    in_view: bool,
    /// A patrol's look ahead for what is in its way ([`Walker`]).
    walker: Walker,
    since_shot: f32,
    /// Running from gunfire: where to, and for how much longer.
    flee: Option<(Vec3, f32)>,
    /// A civilian flagged to panic ([`m2_engine::civ_panic`]): what
    /// frightened them; their brain's next choices may make them flee.
    pub panic_flag: Option<Vec3>,
    /// Their long flee (`Flee`, 0x823013D0): what they run from, seconds
    /// in, and their view timers (0x82301500): seconds she has had them
    /// out of view and in view without a break.
    panic_run: Option<PanicRun>,
    /// Watching another's panic (`WatchPanic`, 0x82304C30): where, and
    /// for how much longer.
    watching: Option<(Vec3, f32)>,
    /// Their health at the last update, for the damage alert.
    last_hp: f32,
    /// The flight's parts: run, run aside, cower ([`crate::ped_panic`]).
    panic_parts: crate::ped_panic::PanicParts,
    /// Getting up from a cower (`Cower` `Getup`): seconds left.
    getting_up: f32,
    /// The point and radius they are held within, if any
    /// ([`m2_engine::ai_anchor`]): the scripts' (`Ai.Anchor`), or their
    /// spawner's.
    pub anchor: Option<Anchor>,
    /// The squad a `SpawnerType` 3 spawner handed them to (its entity).
    pub squad: Option<u32>,
    /// For an anchor from their layer or template: its `AnchorResetDist`,
    /// how far they may get before the anchor moves to them
    /// ([`Anchor::reset`]). `None` for the scripts' and a spawner's.
    pub anchor_reset: Option<f32>,
    /// Running to raise an alarm ([`People::raise_alarms`]).
    pub alarm: Option<AlarmRun>,
    /// Put out of a vehicle's seat ([`People::put_out`]): no spawn keeps
    /// them, so they go once out of range.
    put_out: bool,
    /// The placed vehicle (its entity) they were just put out of, until
    /// [`People::prune_waiting`] asks whether a pursuit sent it.
    pub out_of: Option<u32>,
    /// On the pursuit's waiting list, as sent in this kind of unit
    /// ([`m2_engine::pursuit_units`]).
    waiting: Option<m2_engine::pursuit_units::Kind>,
    /// Down on the ground, subdued or carried ([`Down`]): none stands.
    pub down: Option<Down>,
    /// Carried: the carrier's gait (`CarryMove*`, set by whoever carries
    /// them), the clip playing, and what is left of the pick-up's.
    pub carried_gait: m2_engine::blend::LocoGait,
    carried_clip: Option<usize>,
    carried_pickup: f32,
    brain: Brain,
    /// The aim and fall clips in this person's rig.
    clips: FightClips,
    /// The right hand's node, where the rifle is held, and its attach
    /// point.
    pub hand: Option<usize>,
    pub attach: Option<usize>,
    /// A number of this person's, fixed where they came in: picks their
    /// variant of a gun's shot ([`m2_engine::gun_sounds::GunCues::shot_by`];
    /// invented).
    pub shooter: u32,
    /// Seconds since they died.
    dead_for: f32,
    /// Dead and in the dead bodies' list ([`People::clean_corpses`]): it
    /// may be cleared away.
    listed: bool,
    /// Their body gone limp: once dead, and while knocked down.
    pub ragdoll: Option<RagdollId>,
    /// A shove not yet given to their body (m/s): they went limp, or
    /// were hit again after.
    fling: Option<Vec3>,
    /// A blast's launch waiting for the limp body
    /// ([`m2_engine::ragdoll_launch::Launch`]): thrown bone by bone once it
    /// goes limp within its updates, else dropped.
    pub launch: Option<m2_engine::ragdoll_launch::Launch>,
    /// Knocked down and limp, they get up (or are subdued) this step:
    /// the limp body is given up and they are where it lay.
    rise: bool,
    /// Held in a seat their spawner put them in, sliding up into it first
    /// for a rise-in spawner ([`m2_engine::spawner_look::seated`]): they
    /// stay there, turning and firing, until the spawner stops and asks
    /// them out (`Spawner_EjectHeldRider` 0x822424B0).
    pub seat: Option<m2_engine::spawner_look::Seat>,
    /// Whose seat that is: the spawner's owner.
    seat_of: Option<u32>,
    /// The emplaced gun they sit at, alive ([`crate::placed::Placed`]
    /// keeps it).
    pub at_gun: Option<u32>,
    /// Knocked down and limp: seconds the body has lain still, and
    /// seconds it has been limp ([`LIMP_STILL`], [`LIMP_LONGEST`]).
    limp: LimpTimers,
    /// Where the round now striking them landed and the way it flew, set
    /// by the shot just before [`hurt`](Self::hurt) and read by it.
    pub last_hit: Option<(Vec3, Vec3)>,
    /// Killed by a hit whose direction is known: the short clip they play
    /// (`DieAnimatedRagdoll`) and the shove kept for when it ends and
    /// they go limp ([`m2_engine::death`]).
    dying: Option<(usize, Vec3)>,
    /// The expressions on their face and the weights they give the
    /// head's blend shapes ([`m2_engine::face_expression`]). Everyone
    /// blinks from the start, as the 360's animation driver has it
    /// (0x8241F360).
    pub face: m2_engine::face_expression::Face,
    /// A number of their own, for what the scene keeps for them from
    /// frame to frame (their face's vertices).
    pub uid: u64,
    /// The state of their face's own random numbers.
    face_seed: u64,
    /// A civilian's casualty meter ([`CIV_METER`]): what hits take from
    /// it, a knockdown once it runs low ([`Npc::hurt`]).
    civ_meter: f32,
    /// Made a civilian casualty since the panic last spread
    /// ([`Npc::civilian_casualty`], [`People::spread_casualty_panic`]).
    casualty: Option<Casualty>,
    /// Counted as a casualty already: whether to her account.
    counted: Option<bool>,
    /// What the next hit is, for the log; [`Npc::hurt`] takes it.
    pub how: How,
    /// A civilian hurt since they last cried out ([`People::cry_out`]):
    /// whether by her.
    cry: Option<bool>,
    /// Stopped to chat with another walker ([`m2_engine::ped_chat`]), its
    /// step this tick, and how long till they may chat again, s.
    chat: Option<m2_engine::ped_chat::Chat>,
    chat_step: Option<m2_engine::ped_chat::ChatStep>,
    chat_ready: f32,
    /// Down as a civilian casualty (`FakeDead`): where the hit came from,
    /// to run from as they get up (`AIPed_FakeDead` exit, 0x82301990).
    fake_dead: Option<Vec3>,
    /// Worn down to a casualty and not yet knocked down for it: the
    /// controller's request (+0x17DD bit 3) its next update acts on
    /// ([`People::casualties_down`]).
    casualty_down: bool,
    /// Whether their object's labels hold `Civ` (0xDCC8B14D), once the
    /// scripts' world has told (`None`: not known yet).
    pub civ_label: Option<bool>,
    /// Scared while getting out of a vehicle's way: the seconds the
    /// `ThreatReaction` action has left ([`People::threat_seconds`]), or
    /// below 0 when its length isn't known (until they settle).
    scared: Option<f32>,
    /// The stagger's clip they play, hit and still alive, and the seconds
    /// since their last stagger began ([`m2_engine::stagger`]).
    stagger: Option<usize>,
    since_stagger: Option<f32>,
    /// A driven action playing (the table's `Driven` rows): where they
    /// stood as it began (the 360's +0x1E4) and its clip, whose root moves
    /// them from there ([`driven_walk`], [`Self::driven_now`]).
    driven: Option<(Vec3, usize)>,
    /// The thing they are using or going to use, and where they are at
    /// with it ([`crate::social`]).
    using: Option<(UseJob, UsePhase)>,
    /// How lately they used something ([`m2_engine::social_use::UseMeter`]).
    pub use_meter: m2_engine::social_use::UseMeter,
    /// Has shouted since they were last calm.
    shouted: bool,
    /// He said the closing-in callout this update (its mode is 2: it
    /// draws answers, [`m2_engine::mind_timers::remark_signal`]).
    closing_in_said: bool,
    /// His death is posted as an object event ([`People::post_deaths`]).
    death_posted: bool,
    /// Killed since [`People::take_deaths`] last looked.
    died: bool,
    /// Their template's name, where known: a spawner's pick's own, and of
    /// those with no spawn of the layers' too (put out of a seat).
    pub template: Option<String>,
    /// The pose (nodes, in the world) their body goes limp from: that of
    /// the seat they were killed in ([`People::fall_dead`]). `None`: as
    /// they stand.
    fall_from: Option<Vec<Mat4>>,
    /// What a vehicle moved them at last update ([`People::shove`]), m/s.
    shoved: Vec3,
    /// Turning done standing still lately, radians, fading by half every
    /// [`SPIN_FADE`] seconds (for checking: someone spinning on the spot).
    spun: f32,
    /// On a route the scripts gave: how near its next point they have
    /// been, metres, and the seconds since they last got nearer.
    route_near: f32,
    route_stall: f32,
    /// [`route_near`](Self::route_near) is along a way round, not straight.
    route_round: bool,
    /// Got to the end of a route the scripts gave (for checking).
    reached: bool,
    /// What an order has them do ([`crate::orders`]): face this point,
    /// go for this one (and whether before a foe they see), and run their
    /// way at this speed, m/s.
    heed: Option<Vec3>,
    sent_at: Option<(Vec3, bool)>,
    pace: Option<f32>,
    /// Where the one they follow is ([`Brain::Follow`]).
    follow_to: Vec3,
    /// Got there, not yet told the scripts ([`People::take_route_ends`]).
    ended: bool,
    /// On such a route, going over or through what stopped them to its
    /// next point ([`ROUTE_STALL`]).
    through: bool,
    /// In the water out of their depth: they swim ([`NpcSwim`]).
    pub swim: Option<NpcSwim>,
    /// Their template has an `Ai` record: the game runs them, and water
    /// out of their depth kills them
    /// ([`m2_engine::on_foot::swim::drowns`]). Those without (a hero or
    /// a story character made without one) swim.
    pub ai_run: bool,
    /// How fast they swim, m/s (their kind's [`PersonKind::swim`] jog,
    /// else [`crate::player::SWIM_SPEED`]).
    pub swim_speed: f32,
    /// Their full swimming speed, m/s: the stick's whole way
    /// ([`m2_engine::on_foot::swim::swim_full`]).
    pub swim_full: f32,
    /// Their four swimming paces, m/s, which pick the stroke
    /// ([`FightClips::swim_clip`]).
    pub swim_paces: [f32; 4],
    /// Cover from her: the threat he wants cover from (asked of the cover
    /// service this tick, [`People::find_cover`]), the spot it gave and
    /// its hint's `CoverAnimation`, and seconds until he may ask again
    /// beyond his gun's reach ([`m2_engine::ai_mover::ASK_AGAIN`]).
    pub cover_ask: Option<Vec3>,
    pub cover_spot: Option<Vec3>,
    /// Going to the cover spot: the nearest he has come, and the seconds
    /// since he last came nearer (`HumanTakeCover`'s stuck time).
    cover_best: f32,
    cover_stuck: f32,
    pub cover_kind: u8,
    /// Its actions ([`m2_engine::ai_mover::spot_clips`], from the cover
    /// service), the cover stance his way in led to, and seconds of a
    /// cover clip left to play.
    pub cover_clips: [u32; 3],
    cover_stance: CoverStance,
    cover_clip: f32,
    /// The cover object his spot is on and how long he has been heading
    /// there, for his claim ([`People::renew_cover_claims`]).
    pub cover_claim: Option<(u32, f32)>,
    cover_retry: f32,
    /// How they move on foot, as the 360's people do
    /// ([`m2_engine::on_foot`]): their kind's paces and turn, the way and
    /// speed they go as it builds, their turn's speed and the slide to a
    /// stop after a run.
    pub motion: m2_engine::on_foot::HumanMotion,
    /// Where their limp body's fall started ([`m2_engine::on_foot::LimpFallWatch`]).
    limp_fall: m2_engine::on_foot::LimpFallWatch,
    /// How high above the ground they were placed, and the seconds since
    /// ([`SPAWN_WATCH`]); `None` until placed.
    placed: Option<(f32, f32)>,
    /// A fall hurt them soon after being placed (counted once for
    /// `--spawn-check`).
    spawn_fell: bool,
    ground: Vec2,
    /// The speed they last moved at (m/s): what a stall is judged by.
    pushed: f32,
    /// The fight's dithering check and the spots it marked bad.
    dither: m2_engine::ai_dither::Dither,
    /// The close-quarters cycle, and seconds left of a blow's clip.
    close: m2_engine::ai_close::CloseQuarters,
    striking: f32,
    /// A blow under way whose clip has not reached its `meleebash` yet.
    bash_pending: bool,
    /// His blow landed this tick: his bash clip's `meleebash` or
    /// `MeleeBashLow` event came up (`Melee_OnBashEvent` 0x8222B1A0 reads
    /// it off the event queue), or he struck without a bash clip.
    pub melee: bool,
    /// What blocks his line of fire at her, and whether the fight cleared
    /// it as worth shooting ([`Blocker`]); seconds to the next check.
    pub blocker: Option<Blocker>,
    lof: f32,
    /// Seconds his memory of her is stretched by (a blocker found).
    remember: f32,
    /// Where his next shot goes instead of at her (a blocker).
    pub fire_at: Option<Vec3>,
    stalled: u8,
    way: Vec2,
    turning: m2_engine::on_foot::Turn,
    /// Standing aimed, the way his feet point, apart from his body's
    /// [`facing`](Self::facing) (the 360's standing locomotion keeps its
    /// own, +0x1584, 0x82809D60); `None` otherwise, the feet with the
    /// body. The shuffle round under way, and the body's and the wanted
    /// heading's last tick, for their rates.
    feet: Option<f32>,
    /// His lean into a turn on the run, and the way his feet pointed last
    /// tick ([`m2_engine::blend::RunLean`]).
    lean: m2_engine::blend::RunLean,
    lean_feet: Option<f32>,
    shuffle: Option<m2_engine::on_foot::Shuffle>,
    last_heads: (f32, f32),
    /// Calm and standing: the standing mode's second idle and fidget
    /// ([`m2_engine::stand_idle`]), and seconds the fidget has played.
    stand: m2_engine::stand_idle::StandIdle,
    fidgeted: f32,
    run_stop: m2_engine::on_foot::RunStop,
    /// Standing up out of the water: the climb-out's seconds left.
    climbing: f32,
    /// Seconds a bash fells them for, fall and all
    /// ([`m2_engine::melee::knockdown_seconds`]); `None`: the alpha's own.
    knocked_for: Option<f32>,
}

/// Which of the `Swim` node's strokes ([`FightClips::SWIM_GAITS`]: still,
/// walk, jog, run and sprint) a swimmer of `paces` takes moving `moved`
/// m/s ([`FightClips::swim_clip`]).
pub fn swim_stroke(paces: [f32; 4], moved: f32) -> usize {
    use m2_engine::blend::LocoGait;
    match m2_engine::blend::gait(paces, moved) {
        LocoGait::Still => 0,
        LocoGait::Walk => 1,
        LocoGait::Jog => 2,
        LocoGait::Run | LocoGait::Sprint => 3,
    }
}

/// The full swimming speed of a person whose template gives none: the
/// program's registered `SwimRunSpeed` and `SwimSprintSpeed` (0x823EAE98).
fn default_swim_full() -> f32 {
    let s = crate::player::SWIM_SPEEDS;
    m2_engine::on_foot::swim::swim_full(s[2], s[3])
}

/// Someone swimming: how long they have been in and where their task
/// sends them ([`Npc::swim_goal`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NpcSwim {
    pub since: f32,
    pub goal: Option<Vec3>,
    /// Their standing capsule's height, put back when they stand.
    stand: f32,
    /// The way they swim, across (zero with nowhere to go).
    heading: Vec2,
}

/// What a person shouts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shout {
    /// A soldier turning on the player.
    Alert,
    /// A civilian running from gunfire.
    Flee,
}

/// What a chatter line's talker slot brings when its hold runs out
/// (`Chatter_TickTalking` 0x82253A58): the speaker, the line's event and
/// target, and the mode it was posted with (2 or 3: a stimulus,
/// [`m2_engine::mind_timers::remark_signal`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineTag {
    pub speaker: usize,
    pub event: u32,
    pub who: Option<u32>,
    pub mode: u8,
}

/// A chatter line posted (`Chatter_Post` 0x82253960): the sets of the
/// speaker's table that match it, where it is said, how far it is heard
/// and its priority. Its line is chosen when it plays
/// ([`crate::sound::GameAudio::flush_barks`]).
#[derive(Clone, Debug, PartialEq)]
pub struct LinePost {
    pub sets: Vec<m2_assets::chatter::ChatterSet>,
    pub at: Vec3,
    pub radius: f32,
    pub priority: u8,
    pub tag: LineTag,
}

/// What a sight line goes to ([`Npc::sees_within`]). It runs all the way
/// to it, and the 360 takes a line that first meets its own subject for
/// clear (0x822FAEC8).
#[derive(Clone, Copy)]
enum LineTo {
    /// A person, through no vehicle.
    Person,
    /// A vehicle, through its own body.
    Vehicle(m2_engine::VehicleId),
    /// Her, through the body of the vehicle she drives: the 360 has a
    /// record of that vehicle and one of her, the port one for both.
    Her,
}

/// A person's number from where they came in and which way they faced:
/// the bits mixed (FNV-1a over the three words), so people a step apart
/// differ.
fn shooter_number(at: Vec3, facing: f32) -> u32 {
    [at.x, at.z, facing]
        .iter()
        .flat_map(|v| v.to_bits().to_le_bytes())
        .fold(0x811c_9dc5_u32, |h, b| {
            (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
        })
}

/// Someone down ([`Npc::down`]), as the human state table has it (from
/// samples, `ece70371`): bashed, they fall (`Upright.KnockDown`) and lie
/// (`KnockedDown.Idle`), then get up (`KnockedDown.Getup`, `Upright.Idle`)
/// unless subdued first (the `Subdue` action: `KnockedDown.SubdueDefender`,
/// then `Subdued.Idle`, for good); a subdued one can be carried
/// (`Carried.Idle`) and put down again. The seconds each step lasts are
/// invented; the clips are the on-foot tables' ([`FightClips::KNOCKED`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Down {
    Falling(f32),
    Knocked(f32),
    GettingUp(f32),
    Subduing(f32),
    Subdued,
    Carried,
}

/// A vehicle's hit on a person of at least this much gives away the
/// disguise of every player riding it, whoever the person (0x82445938:
/// 1.0 at 0x820BAEE8).
pub const VEHICLE_HIT_GIVES_AWAY: f32 = 1.0;

/// A rig with no skeleton and no clips: a stand-in for checks that run
/// people without their models (`--disguise-check`).
/// The walk a driven action asks of the body this step: toward `start`,
/// where they stood as it began, moved by `motion`, its clip's root
/// motion so far turned into the world
/// ([`m2_engine::anim::BoundClip::root_motion`]), at most 30 m/s
/// (`HumanPhys_DrivenVelocity` 0x82179F40,
/// [`m2_engine::on_foot::driven_velocity`]). Level: the capsule falls as
/// usual, which the `gravity` rows ask for.
fn driven_walk(start: Vec3, motion: Vec3, position: Vec3, dt: f32) -> Vec3 {
    m2_engine::on_foot::driven_velocity(start, motion, position, dt, false, 0.0, 0.0).with_y(0.0)
}

/// A model of nothing, for the tests and the scenes without a picture.
pub(crate) fn empty_model() -> m2_engine::model::GpuModel {
    model_of(None, (Vec3::ZERO, Vec3::ZERO), false)
}

/// A model that draws nothing, of `parts` and `bounds`, with a wreck's
/// look of its own (`wreck`) or none.
pub(crate) fn model_of(
    parts: Option<m2_engine::ModelParts>,
    bounds: (Vec3, Vec3),
    wreck: bool,
) -> m2_engine::model::GpuModel {
    let cpu = m2_engine::CpuModel {
        hash: 0,
        pieces: Vec::new(),
        materials: Vec::new(),
        bounds,
        skipped_groups: 0,
        lods: (0, 0),
        collision: None,
        members: Vec::new(),
        hidden: [vec![false], vec![wreck]],
        wind_rest: Vec::new(),
        textures: Vec::new(),
        tiny_members: Vec::new(),
        sinks: Vec::new(),
        breakup: None,
        wreck: None,
        sent_off: None,
        parts: parts.map(std::sync::Arc::new),
        state_fx: Default::default(),
        hardpoints: Default::default(),
        part_states: None,
        state_messages: Default::default(),
        looks: None,
        lamp_nodes: Default::default(),
    };
    let mut backend = m2_render::NullBackend::default();
    let mut materials = m2_engine::MaterialCache::new();
    m2_engine::model::GpuModel::upload(&mut backend, &mut materials, &cpu).unwrap()
}

pub fn empty_rig() -> Rig {
    Rig {
        skeleton: std::sync::Arc::new(m2_engine::Skeleton::from_nodes(&[])),
        clips: std::sync::Arc::new(Vec::new()),
        locomotion: None,
        animator: m2_engine::Animator::default(),
        gait: Gait::Idle,
        upper: None,
        layers: None,
        two_handed: false,
        aim: None,
        hands: Default::default(),
        sweeps: Default::default(),
        crouched_sweeps: Default::default(),
        crouched: false,
        prone: false,
        sweep_upper: false,
        kick: Default::default(),
        aim_legs: false,
        aim_walk: Default::default(),
        lip: None,
        shuffling: false,
        aim_clock: 0.0,
        aiming: Default::default(),
        cues: Vec::new(),
        posted: Vec::new(),
        stowed: false,
        equipped: false,
        completed: false,
        own: Default::default(),
        foreign: Default::default(),
        theirs: Default::default(),
        standing: [None; 2],
        aim_clip: None,
        barrel: true,
        scripted: None,
        seat_blend: None,
        grapple_blend: None,
        time_scales: Default::default(),
    }
}
/// A civilian's casualty meter when whole (0x820D9F18, 0x822D7D50).
pub const CIV_METER: f32 = 100.0;

/// When someone knocked down stands up again. From the 360 code
/// (0x8225CAE0, for a person in `KnockedDown` `Idle`): `Stand` is posted
/// once they have been in that state longer than their time down (the
/// record's +0x38, [`m2_engine::melee::knockdown_seconds`]), and, when
/// their physics object is of kind 0xC, once a float of it (+0x300) is
/// over 0.5 (0x820D9EDC) or another (+0x304) over 19.0 (0x820F8C84).
///
/// Both floats are kept by the limp body's update, 0x82190470 (see
/// [`LimpTimers`]): +0x300 the seconds it has lain still, +0x304 the
/// seconds it has been limp. So they do not get up while still tumbling,
/// but always after 19 s.
pub const LIMP_STILL: f32 = 0.5;
pub const LIMP_LONGEST: f32 = 19.0;

/// A limp body's two timers, as its update 0x82190470 keeps them.
///
/// From the 360 code:
/// - The body's position (its object transform's translation,
///   0x82185FE0) is held against an anchor (+0x2AC). Once it is 0.1 m or
///   more from it (squared 0.01, 0x820C8114), the anchor moves there and
///   the still time (+0x300) goes back to 0; otherwise the still time
///   grows by the step. So "still" is the body staying within 0.1 m of
///   where it last settled, not any limb's speed: a limb swinging about
///   a body that lies put does not hold it down.
/// - The limp time (+0x304) grows by the step, held at 20 s (0x820BB204).
/// - Both start at 0 as it goes limp (0x82190F48, 0x8218F200).
///
/// **Inferred**: the object's position is the ragdoll's root bone (its
/// first node). **Not ported**: two other ways 0x82190470 counts the body
/// as still (a contact counter +0x2F0 over two updates, and a held part
/// +0x310 with a positive +0x50); what sets them is not traced.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LimpTimers {
    /// Seconds it has lain within [`Self::RADIUS`] of [`Self::anchor`].
    pub still: f32,
    /// Seconds it has been limp, up to [`Self::MOST`].
    pub limp: f32,
    pub anchor: Option<Vec3>,
}

impl LimpTimers {
    /// 0x820C8114 is its square.
    pub const RADIUS: f32 = 0.1;
    /// 0x820BB204.
    pub const MOST: f32 = 20.0;

    /// A step of `dt` with the body's root at `at` (None: not known,
    /// counted as still).
    pub fn step(&mut self, at: Option<Vec3>, dt: f32) {
        let moved = match (at, self.anchor) {
            (Some(p), Some(a)) => p.distance_squared(a) >= Self::RADIUS * Self::RADIUS,
            (Some(_), None) => true,
            (None, _) => false,
        };
        if moved {
            self.anchor = at;
            self.still = 0.0;
        } else {
            self.still += dt;
        }
        self.limp = (self.limp + dt).min(Self::MOST);
    }

    /// Lain still over 0.5 s, or limp over 19 s (0x8225CAE0).
    pub fn settled(&self) -> bool {
        self.still > LIMP_STILL || self.limp > LIMP_LONGEST
    }
}

/// A limp body's root (its first node), for [`LimpTimers`].
pub fn limp_root(physics: &m2_engine::Physics, id: m2_engine::RagdollId) -> Option<Vec3> {
    physics
        .ragdoll_nodes(id)?
        .first()
        .map(|m| m.w_axis.truncate())
}

/// Seconds the fall into a knockdown takes (`Upright` `KnockDown`): the
/// stand-in clip's length ([`FightClips::stand_in`]) when the rig has it,
/// else this, its length (from samples: 0x9D886544 is 0.30 s; Xenia:
/// `KnockedDown` 0.28 to 0.35 s after the body goes limp).
pub const FALL_SECONDS: f32 = 0.30;
/// Time down for a knockdown given none (a check's own knockdown): the
/// registered `TossGetupSeconds` (from the 360 code, 0x823EAE98) at the
/// middle of its spread ([`m2_engine::melee::knockdown_seconds`]; the
/// middle is inferred, the 360 always rolls one). The time down the 360
/// sets counts from when they lie (`KnockedDown` `Idle`), after the fall.
const KNOCKED_SECONDS: f32 = m2_engine::melee::TOSS_GETUP_SECONDS;
/// Seconds getting up takes (`KnockedDown` `Getup`, mode `NONE`): its
/// clip's length ([`FightClips::getup`]) when the rig has it, else this,
/// its length (from samples: 0xAEB6C9BD is 0.93 s; Xenia: the get-up
/// action 0xA43386B8 held 0.94 to 0.98 s before `Upright` `Idle`).
pub const GETUP_SECONDS: f32 = 0.93;

/// How long a person's knockdown lasts from going limp to standing in
/// `Upright` `Idle`, as the 360's human states run it: the fall into
/// `KnockedDown` (`fall`, the stand-in's length), then lying until both
/// their time down (`down`, 0x8225CAE0 against the record's +0x38) is
/// over and their limp body has `settled` (it lain still over 0.5 s, or
/// been limp over 19 s: [`LimpTimers::settled`], counted from the limp
/// itself), then the get-up clip (`getup`).
#[cfg(test)]
pub fn down_to_idle(fall: f32, down: f32, settled: f32, getup: f32) -> f32 {
    let lying = down.max(settled - fall).max(0.0);
    fall + lying + getup
}

/// Which of [`FightClips::carried`] the one carried plays while their
/// carrier moves at `gait`: `Idle` standing, `Walk`, and `Jog` from the jog
/// up (the carrier's `CarryMove*`).
pub fn carried_slot(gait: m2_engine::blend::LocoGait) -> usize {
    use m2_engine::blend::LocoGait;
    match gait {
        LocoGait::Still => 1,
        LocoGait::Walk => 2,
        _ => 3,
    }
}

impl Down {
    /// The human state (`Stance.Action`) it is.
    pub fn state(self) -> &'static str {
        match self {
            Down::Falling(_) => "Upright.KnockDown",
            Down::Knocked(_) => "KnockedDown.Idle",
            Down::GettingUp(_) => "KnockedDown.Getup",
            Down::Subduing(_) => "KnockedDown.SubdueDefender",
            Down::Subdued => "Subdued.Idle",
            Down::Carried => "Carried.Idle",
        }
    }
}

impl Npc {
    pub(crate) fn new(
        kind: usize,
        rig: &Rig,
        at: Vec3,
        facing: f32,
        brain: Brain,
        spawn: Option<u32>,
    ) -> Self {
        let mut rig = rig.clone();
        rig.set_gait(Gait::Idle);
        let clips = FightClips::find(&rig);
        let hand = rig.rifle_hand();
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let uid = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self {
            clips,
            hand,
            attach: crate::combat::right_attach(&rig.skeleton),
            shooter: shooter_number(at, facing),
            dead_for: 0.0,
            listed: false,
            ragdoll: None,
            fling: None,
            launch: None,
            rise: false,
            seat: None,
            seat_of: None,
            at_gun: None,
            limp: LimpTimers::default(),
            last_hit: None,
            dying: None,
            face: {
                let mut face = m2_engine::face_expression::Face::default();
                let r = |k: u64| {
                    ((uid.wrapping_mul(0x9e37_79b9).wrapping_add(k * 7919)) % 1000) as f32 / 1000.0
                };
                face.play(
                    m2_engine::face_expression::BLINK,
                    1.0,
                    -1.0,
                    [r(1), r(2), r(3), r(4)],
                );
                face
            },
            uid,
            face_seed: uid.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1,
            civ_meter: CIV_METER,
            casualty: None,
            counted: None,
            how: How::Other,
            cry: None,
            chat: None,
            chat_step: None,
            chat_ready: 0.0,
            fake_dead: None,
            casualty_down: false,
            civ_label: None,
            scared: None,
            stagger: None,
            since_stagger: None,
            driven: None,
            using: None,
            use_meter: Default::default(),
            shouted: false,
            closing_in_said: false,
            died: false,
            template: None,
            fall_from: None,
            shoved: Vec3::ZERO,
            kind,
            soldier: spawn.is_some(),
            character: Character::new(at),
            facing,
            rig,
            landed: false,
            dropped: false,
            fall: m2_engine::on_foot::FallWatch::default(),
            reported_hp: None,
            spawn,
            layer: None,
            held: false,
            steady: false,
            faction: None,
            slot: m2_engine::ai_target::Slot::default(),
            heat: m2_engine::ai_target::Heat::default(),
            attitudes: Vec::new(),
            heed: None,
            sent_at: None,
            pace: None,
            foe_at: None,
            foe_armour: None,
            foe_body: None,
            lanes: m2_engine::ai_target::Lanes::default(),
            senses: m2_engine::ai_sense::SenseTable::default(),
            stim_timers: {
                let mut r = Rng(uid.wrapping_mul(0x2545_f491_4f6c_dd1d) | 1);
                m2_engine::mind_timers::MindTimers::new(|| r.next())
            },
            goals: m2_engine::ai_goals::Goals::default(),
            handled: HashMap::new(),
            loudest: m2_engine::stimulus::Loudest::default(),
            danger: Default::default(),
            mind_clock: 0.0,
            diving: false,
            plan: None,
            plan_for: None,
            board_to: None,
            foe_reach: None,
            shot_by: None,
            heard: None,
            provoked: false,
            her_attitude: None,
            living_world: true,
            post_at: None,
            returning: false,
            distance: PERSON_DISTANCE,
            listed_spawn: None,
            hurt_by_her: false,
            tally: m2_engine::infractions::Tally::default(),
            killed_by_her: false,
            reported_dead: false,
            gun: None,
            launcher: None,
            launches: false,
            seeking: Default::default(),
            launcher_wait: 0.0,
            hp: 100.0,
            unkillable: false,
            most_hp: 100.0,
            alive: true,
            alert: false,
            fires: false,
            aim_wander: Default::default(),
            lead: Default::default(),
            lead_on_her: true,
            bloom: Default::default(),
            pace_now: m2_engine::on_foot::Pace::Still,
            off_screen: OffScreen::default(),
            cooldown: 0.0,
            ai: AiProfile::default(),
            last_seen: None,
            unseen: 0.0,
            unsensed: f32::INFINITY,
            aware_look: 0.0,
            look: 0.0,
            mover: None,
            step_speed: None,
            investigate: None,
            keeps_place: false,
            step: None,
            throws: None,
            outfit: Vec::new(),
            voice: None,
            grenade_pause: 0.0,
            grenade_pause_set: None,
            smart: SmarterAi::default(),
            target_armour: 1,
            target_hint: m2_engine::ai_target::HUMAN,
            target_takes: [1.0; 2],
            weapon: None,
            weapon_wait: 0.0,
            her_visibility: ON_FOOT_VISIBILITY,
            her_audibility: 0.0,
            her_body: None,
            her_remarked: false,
            spotted: false,
            cover: None,
            hit: false,
            route: Route::default(),
            fire_cycle: FireCycle::default(),
            in_view: true,
            walker: Walker::default(),
            since_shot: f32::INFINITY,
            flee: None,
            panic_flag: None,
            panic_run: None,
            watching: None,
            last_hp: 0.0,
            panic_parts: crate::ped_panic::PanicParts::default(),
            getting_up: 0.0,
            anchor: None,
            squad: None,
            anchor_reset: None,
            alarm: None,
            put_out: false,
            out_of: None,
            waiting: None,
            death_posted: false,
            down: None,
            carried_gait: m2_engine::blend::LocoGait::Still,
            carried_clip: None,
            carried_pickup: 0.0,
            brain,
            spun: 0.0,
            route_near: f32::INFINITY,
            route_stall: 0.0,
            route_round: false,
            reached: false,
            follow_to: Vec3::ZERO,
            ended: false,
            through: false,
            swim: None,
            ai_run: false,
            swim_speed: crate::player::SWIM_SPEED,
            swim_full: default_swim_full(),
            swim_paces: crate::player::SWIM_SPEEDS,
            cover_ask: None,
            cover_spot: None,
            cover_best: f32::INFINITY,
            cover_stuck: 0.0,
            cover_kind: 0,
            cover_clips: [0; 3],
            cover_stance: CoverStance::Left,
            cover_clip: 0.0,
            cover_claim: None,
            cover_retry: 0.0,
            motion: m2_engine::on_foot::HumanMotion::default(),
            limp_fall: m2_engine::on_foot::LimpFallWatch::default(),
            placed: None,
            spawn_fell: false,
            ground: Vec2::ZERO,
            pushed: 0.0,
            dither: Default::default(),
            close: Default::default(),
            striking: 0.0,
            bash_pending: false,
            melee: false,
            blocker: None,
            lof: 0.0,
            remember: 0.0,
            fire_at: None,
            stalled: 0,
            way: Vec2::Y,
            turning: m2_engine::on_foot::Turn::default(),
            feet: None,
            lean: Default::default(),
            lean_feet: None,
            shuffle: None,
            last_heads: (0.0, 0.0),
            stand: m2_engine::stand_idle::StandIdle::new(0.5),
            fidgeted: 0.0,
            run_stop: m2_engine::on_foot::RunStop::people(),
            climbing: 0.0,
            knocked_for: None,
        }
    }

    /// The scripts put them at `at`, still doing what they were: onto the
    /// ground there on their next tick, which is their post's spot now or
    /// where they stroll about. What they had found out from the old place
    /// (the way they took, how near their route's next point they got, that
    /// they were stuck short of it) goes.
    fn moved_to(&mut self, at: Vec3) {
        self.character.position = at;
        self.character.velocity = Vec3::ZERO;
        self.landed = false;
        self.post_at = None;
        self.returning = false;
        self.route = Route::default();
        self.route_near = f32::INFINITY;
        self.route_stall = 0.0;
        self.through = false;
        if let Brain::Wander { home, target, .. } = &mut self.brain {
            *home = at;
            *target = at;
        }
    }

    /// Whether they swim.
    pub fn swimming(&self) -> bool {
        self.swim.is_some()
    }

    /// Where a swimmer's task sends them: the combat mover's destination
    /// in a fight, else their post, their route's next point, or where
    /// they stroll to; `None` (they hold where they are) following her or
    /// at a post not yet stood at.
    ///
    /// From the 360 code: no AI code steers a swimmer to a shore. The
    /// mind's stance class (bits 0x7800 of +0x14, set by 0x822BBAB8: 2
    /// for `Swim`) is read only as "not upright" (0x822B2BF8, the combat
    /// tasks) or "crouched" (0x822D19C8); the `AiWaterZone` table
    /// (0x83653C00) has no reader past its loaders. A path request
    /// (0x822BEA78) builds its search (0x822E64A8, 0x822E6600) from the
    /// person's own position to the task's goal, and the point fix-up
    /// every search point goes through (0x822E4120) lifts a point under
    /// the water to its surface (`Water_HeightAt`'s grid, 0x821D28D8):
    /// water is a floor to the planner. So a swimmer goes on with their
    /// task, across the water. Inferred: the straight way to that goal
    /// (the planner's probes round what is in the way are not ported).
    fn swim_goal(&self) -> Option<Vec3> {
        if let Some(m) = &self.mover {
            return Some(m.dest);
        }
        match &self.brain {
            Brain::Post { .. } => self.post_at,
            Brain::Patrol { route, next, .. } => route.get(*next).copied(),
            Brain::Wander { target, .. } => Some(*target),
            Brain::Route { route, next } => route.get(*next).or(route.last()).copied(),
            Brain::Follow { .. } => None,
        }
    }

    /// Swims them where the water under them is out of their depth, as
    /// the player does ([`crate::player::SWIM_START`]): they float with
    /// their back at the surface, play the stroke with their gun away
    /// (no firing, aiming or grenades), and make for the nearest water
    /// shallow enough to stand in ([`shore`]). There they stand up with
    /// the climb-out. True while they swim or climb out: the rest of the
    /// tick (the fight, the brain's walking) is left out.
    ///
    /// Only those the game doesn't run ([`Npc::ai_run`]) get that far:
    /// the rest die as they start to swim
    /// ([`m2_engine::on_foot::swim::drowns`]).
    ///
    /// From the 360 code ([`m2_engine::on_foot::swim`]): when they swim
    /// and stand, and how their velocity and float follow the stick each
    /// step, as the player's. From samples: the stroke and the climb-out
    /// are the on-foot tables' (see [`FightClips::swim`]). Invented:
    /// making for the shore at their `SwimJogSpeed` (the game's swimming
    /// AI isn't read). Their model is drawn at their position, as hers
    /// ([`Npc::model_matrix`]).
    fn update_swim(&mut self, physics: &Physics, dt: f32) -> bool {
        if self.climbing > 0.0 {
            self.climbing -= dt;
            self.character.velocity = Vec3::ZERO;
            self.rig.advance(dt);
            return true;
        }
        let at = self.character.position;
        let Some(water) = physics.water_at(at.x, at.z) else {
            // Swum past the water's edge: back to their standing shape.
            if let Some(s) = self.swim.take() {
                self.character.height = s.stand;
            }
            return false;
        };
        let (depth, ground) = depth_under(physics, at, water);
        // Nothing under them, but ground over them: under the island (put
        // there, or through it), not out at sea.
        if ground.is_none() && physics.cast_ray(at, Vec3::Y, 400.0).is_some() {
            self.swim = None;
            return false;
        }
        use m2_engine::on_foot::swim;
        match self.swim {
            // As the player: the same human physics object swims them
            // (0x82176F38; [`swim::enters_water`], [`swim::leaves_water`]).
            None if swim::enters_water(at.y, self.character.height, water) => {
                eprintln!(
                    "people: {:08x} out of their depth ({depth:.1} m) at {at:.1}: swims",
                    self.spawn.unwrap_or(u32::MAX)
                );
                // The swim shape: a ball of their radius from their
                // position up to 2r + 0.1 (shape 3, 0x82177340).
                let stand = self.character.height;
                self.character.height = 2.0 * self.character.radius + 0.1;
                self.swim = Some(NpcSwim {
                    since: 0.0,
                    goal: None,
                    stand,
                    heading: Vec2::ZERO,
                });
                self.flee = None;
                self.step = None;
                self.cover = None;
                self.route = Route::default();
                self.through = false;
            }
            Some(s)
                if swim::leaves_water(
                    self.character.grounded,
                    at.y,
                    self.character.radius,
                    water,
                ) && physics.room_to_stand(&self.character, s.stand) =>
            {
                eprintln!(
                    "people: {:08x} in their depth ({depth:.1} m) at {at:.1}: stands",
                    self.spawn.unwrap_or(u32::MAX)
                );
                self.character.height = s.stand;
                self.swim = None;
                if let Some(g) = ground {
                    self.character.position.y = self.character.position.y.max(g);
                }
                self.character.velocity = Vec3::ZERO;
                if let Some(clip) = self.clips.swim_out {
                    self.rig.animator.play_once(clip);
                    self.climbing = self.rig.clips[clip].info.duration;
                    return true;
                }
                return false;
            }
            _ => {}
        }
        if swim::drowns(self.swim.is_some(), self.ai_run) {
            // The kill the scripts' `Object.Kill` posts, each step they
            // are in the swimming state: nobody's doing.
            self.last_hit = None;
            if self.no_casualty(|n| n.hurt_by_nobody(f32::INFINITY)) {
                eprintln!(
                    "people: {:08x} dies in water out of their depth at {at:.1}",
                    self.spawn.unwrap_or(u32::MAX)
                );
                return true;
            }
        }
        let goal = self.swim_goal();
        let Some(swim) = &mut self.swim else {
            return false;
        };
        swim.since += dt;
        swim.goal = goal;
        // Their way to where their task sends them, at their pace's share
        // of the full swimming speed, eased half way each step and
        // floating with the swim shape's bottom at the surface
        // ([`swim::swim_velocity`]); the way up a shore lifts the swim
        // shape out and they stand ([`swim::leaves_water`]). From the 360
        // code: nothing looks for a shore (see [`Npc::swim_goal`]). They
        // stop within the mover's 0.316 m of it ([`ARRIVED`]).
        swim.heading = match goal {
            Some(g) if (g - at).with_y(0.0).length_squared() > ARRIVED * ARRIVED => {
                let d = (g - at).with_y(0.0).normalize();
                Vec2::new(d.x, d.z)
            }
            _ => Vec2::ZERO,
        };
        let way = swim.heading * (self.swim_speed / self.swim_full).min(1.0);
        let next = swim::swim_velocity(self.character.velocity, way, self.swim_full, at.y, water);
        let wanted = next.with_y(0.0);
        // move_character takes gravity off what it is given.
        let v = next.y + self.character.gravity * dt;
        self.character.velocity.y = v;
        physics.move_character(&mut self.character, wanted, Some(v), dt);
        if wanted.length_squared() > 0.01 {
            self.turn_to(wanted.x.atan2(wanted.z), dt);
        }
        self.fires = false;
        self.throws = None;
        self.fire_cycle = FireCycle::default();
        self.rig.aim = None;
        self.rig.animator.set_upper(None);
        self.rig.two_handed = false;
        let moved = Vec2::new(self.character.velocity.x, self.character.velocity.z).length();
        let rate = match self
            .clips
            .swim_clip(&self.rig, self.swim_paces, moved, self.shooter)
        {
            Some((clip, rate)) => {
                self.rig.animator.play(clip);
                rate
            }
            None => 1.0,
        };
        self.rig.advance_at(dt, rate);
        true
    }

    /// The direction a hit that kills them makes them die in and its clip
    /// on their rig ([`m2_engine::death::damage_direction`],
    /// [`DEATH_CLIPS`]): `None` with no hit known or no such clip.
    fn death_clip(&self, hit: Option<(Vec3, Vec3)>) -> Option<(u32, usize)> {
        use m2_engine::death::{self, Body, Hit};
        let (at, direction) = hit?;
        let body = self.model_matrix();
        let (nodes, _) = self.rig.posed();
        let height = |node: u32| {
            let i = self
                .rig
                .skeleton
                .name_hashes
                .iter()
                .position(|&h| h == node)?;
            Some((body * *nodes.get(i)?).w_axis.y)
        };
        let direction = death::damage_direction(
            &Body {
                position: self.character.position,
                facing: self.facing,
                upper_y: height(death::UPPER_NODE),
                pelvis_y: height(death::PELVIS_NODE),
            },
            Some(&Hit {
                at,
                direction,
                age: 0.0,
                flagged: false,
            }),
        )?;
        let clips = DEATH_CLIPS.iter().find(|d| d.0 == direction)?.1;
        let clip = clips.iter().find_map(|&hash| {
            let hash = self.rig.their_clip(hash);
            self.rig.clips.iter().position(|c| c.hash == hash)
        })?;
        Some((direction, clip))
    }

    /// Came down from a fall of `distance` metres: what it costs by their
    /// template's limits ([`m2_engine::on_foot::fall_impact`]), taken as
    /// the fall's damage (no shooter's: not hers, and no fight comes of
    /// it). True if it killed.
    ///
    /// From the 360 code (0x82205F20, fed by the landing 0x8217C410 as a
    /// physics event of kind 7): the same rule for every person; the skip
    /// it makes by a record found through 0x82467B70 (+0x40 of 1 or 2) is
    /// the players' (its other callers are `Player.*` natives), so nobody
    /// here is skipped. A light or heavy fall posts `FallImpactLight` or
    /// `FallImpactHeavy` unless their action's mode is `FULL` (falling or
    /// lying knocked down, or dead); the stance table gives its clip only
    /// to the armed ([`fall_clip`]), played whole (mode `NONE`). Not
    /// ported: the camera message for each.
    pub fn land(&mut self, distance: f32) -> bool {
        let Some(fell) = m2_engine::on_foot::fall_impact(&self.motion.falls, distance) else {
            return false;
        };
        if !self.alive {
            return false;
        }
        let limp = matches!(self.down, Some(Down::Falling(_) | Down::Knocked(_)))
            || self.ragdoll.is_some();
        if let (Some(c), Some(impact)) = (
            fall_clip(fell.impact, &self.clips, self.gun.is_some(), limp),
            fell.impact,
        ) {
            self.rig.animator.set_upper(None);
            self.rig
                .animator
                .play_action(c, true, m2_assets::name_hash(impact.name()));
            self.stagger = Some(c);
        }
        eprintln!(
            "people: {:08x} falls {distance:.1} m and takes {} damage",
            self.spawn.unwrap_or(0),
            fell.damage
        );
        self.spawn_hurt(
            &format!("falls {distance:.1} m for {} damage", fell.damage),
            true,
        );
        let (was, alert) = (self.account(), self.alert);
        self.last_hit = None;
        self.how = How::Fall;
        let killed = self.hurt(fell.damage, Vec3::ZERO);
        self.not_hers(was);
        self.alert = alert;
        killed
    }

    /// A civilian hit for `damage`: their casualty meter runs down, and
    /// once it drops under 1 they count as a civilian casualty and are
    /// asked to be knocked down ([`People::casualties_down`]).
    ///
    /// From the 360 code: an AI person whose labels hold `Civ` (0xDCC8B14D)
    /// has its controller's +0x17DC bit 0 set (0x822D7D50) and +0x1754 set
    /// to 100 (0x820D9F18). Each damage event (0x82289650 → 0x822D9990)
    /// takes its amount from that meter while the person is not limp (the
    /// state record, table 0x83657B94, is not `full`), the meter is at
    /// least 1 and the controller's +0xFF4 is 0. +0xFF4 is the vehicle
    /// they ride (it is what the driver test 0x822D2E80 and the seat check
    /// 0x822EBF58 are given, with the seat at +0xFF8), so riders' meters
    /// stay whole; the port takes riders out of `npcs` while aboard
    /// ([`People::board`]), so everyone here has it 0. When the meter falls
    /// under 1 the request bit (+0x17DD, bits 3 and 4 cleared, 3 set) is
    /// raised and the faction manager's script (`MrxFactionManager`, hash
    /// 0xB2CEC5F5) gets `ResolveCivCasualty(nil, nil, attacker)`
    /// (0x823094F0; two nils pushed, then the damage's attacker,
    /// 0x822F1FB0). The call is made by the mission
    /// ([`People::take_casualties`]).
    /// The meter is theirs whose object's labels hold `Civ` as the 360
    /// finds it (the object's labels, table 0x83653C4C;
    /// [`Npc::is_civilian`]).
    ///
    /// The damage handler runs the meter before it takes the health
    /// (0x82289650: 0x82289A24, then 0x82289CE0; read for PR 1654), so a
    /// hit that kills counts too. One who dies while limp, whose meter
    /// stood still, counts as they die: the faction manager's own watch on
    /// `ObjectDeath` of `"civ && human"` charges for that with the same
    /// script function, and the brain's `FakeDead` meter (0x82301C00) runs
    /// on; ours have no labelled object to die, so the death is told the
    /// same way (inferred). Each person counts once to her account (the
    /// port's rule). Only the living are knocked down
    /// (inferred: whether `FakeDead` still starts on the hit that killed
    /// them is not traced).
    ///
    /// From the 360 code, the pedestrian brain's `FakeDead`
    /// (`AIPed_FakeDead_Enter` 0x82301990): on entry it spreads panic to
    /// those within 10 m ([`CASUALTY_PANIC`]); on exit the person panics.
    /// Here they run from where the hit came from (`push` back from them;
    /// inferred: the 360's `AIPed_Panic` takes no source).
    fn civilian_casualty(&mut self, damage: f32, push: Vec3, how: How) {
        // A character of the scripts' own with no label told is worn down
        // and knocked down as before (inferred), but not charged for.
        let told = self.is_civilian();
        if !told
            && (self.civ_label.is_some() || self.soldier || self.steady || self.faction.is_some())
        {
            return;
        }
        let limp = self.down.is_some() || self.ragdoll.is_some();
        let worn = !limp && self.civ_meter >= 1.0 && self.civ_meter - damage < 1.0;
        if !limp && self.civ_meter >= 1.0 {
            self.civ_meter -= damage;
        }
        let killed = self.hp <= 0.0;
        if let Some(c) = &mut self.casualty {
            c.killed |= killed;
            if killed {
                // Worn down by another and killed by this hit, all in one
                // frame: the kill's, hers until [`Npc::not_hers`].
                if !c.by_her {
                    (c.by_her, c.how) = (true, how);
                }
                self.casualty_down = false;
                self.fake_dead = None;
            }
            return;
        }
        // Once a person to her account; one worn down by another may
        // still die by her ([`People::spread_casualty_panic`]).
        if !(worn || killed) || self.counted == Some(true) {
            return;
        }
        let at = self.character.position;
        self.casualty = Some(Casualty {
            uid: self.uid,
            spawn: self.spawn,
            at,
            how,
            by_her: true,
            told,
            killed,
            cried: false,
            fled: 0,
        });
        if !killed {
            self.casualty_down = true;
            self.fake_dead = Some(at - push.with_y(0.0).normalize_or_zero());
        }
    }

    /// Whether they are a civilian: their object's labels hold `Civ`;
    /// where the scripts' world has not told, one of no faction who is no
    /// soldier and not the scripts' own placed character (inferred).
    fn is_civilian(&self) -> bool {
        self.civ_label
            .unwrap_or(!self.soldier && self.faction.is_none() && !self.held && !self.steady)
    }

    /// What of their hurts is hers so far, before a hit that may be
    /// another's ([`Npc::not_hers`]).
    pub fn account(&self) -> Account {
        Account {
            hurt: self.hurt_by_her,
            killed: self.killed_by_her,
            casualty: self.casualty.as_ref().map(|c| c.by_her),
            cry: self.cry,
        }
    }

    /// The hits since `was` ([`Npc::account`]) were not hers: nor is a
    /// casualty they made.
    pub fn not_hers(&mut self, was: Account) {
        self.hurt_by_her = was.hurt;
        self.killed_by_her = was.killed;
        self.casualty_not_hers(was);
    }

    /// A casualty made of them since `was` ([`Npc::account`]) is not to her
    /// account; one made before is whose it was.
    pub fn casualty_not_hers(&mut self, was: Account) {
        if let Some(c) = &mut self.casualty {
            c.by_her = was.casualty == Some(true);
        }
        if let Some(hers) = &mut self.cry {
            *hers = was.cry == Some(true);
        }
    }

    /// Runs `kill`, a death with no damage event (the scripts' kill, a body
    /// put out dead): no casualty and no cry come of it. The 360's
    /// casualty comes of the damage handler alone (0x82289650).
    fn no_casualty(&mut self, kill: impl FnOnce(&mut Self) -> bool) -> bool {
        let had = (self.casualty.take(), self.cry.take());
        let killed = kill(self);
        (self.casualty, self.cry) = had;
        killed
    }

    /// Takes `damage`; at no health left, falls: true if it killed.
    /// `push` (m/s) shoves the body if it kills or is dead already. A
    /// follower's death logs what killed them: the damage, the hit, and
    /// the code that dealt it (its caller), so a hostage's loss can be
    /// traced (OilCon002, nightly 2026-11-26).
    #[track_caller]
    /// Hurt by something that is nobody's (a falling piece: its damage
    /// event names the piece, not her): as [`Npc::hurt`], leaving who hurt
    /// them, their alert and their hit as they were.
    pub fn hurt_by_nobody(&mut self, damage: f32) -> bool {
        let (was, alert, hit) = (self.account(), self.alert, self.hit);
        let killed = self.hurt(damage, Vec3::ZERO);
        self.not_hers(was);
        self.alert = alert;
        self.hit = hit;
        killed
    }

    pub fn hurt(&mut self, damage: f32, push: Vec3) -> bool {
        let by = std::panic::Location::caller();
        let clips = self.clips;
        let last_hit = self.last_hit.take();
        let how = std::mem::take(&mut self.how);
        if !self.alive {
            // Hit again in the clip they die in: limp now.
            let kept = self.dying.take().map_or(Vec3::ZERO, |d| d.1);
            self.fling = Some(self.fling.unwrap_or_default() + kept + push);
            return false;
        }
        self.hp -= damage;
        if self.unkillable {
            self.hp = self.hp.max(UNKILLABLE_FLOOR.min(self.hp + damage));
        }
        self.hurt_by_her = true;
        self.alert = self.soldier;
        self.hit = true;
        if damage > 0.0 && self.is_civilian() {
            self.cry = Some(true);
        }
        self.civilian_casualty(damage, push, how);
        if self.hp <= 0.0 {
            self.alive = false;
            self.died = true;
            if matches!(self.brain, Brain::Follow { .. }) {
                eprintln!(
                    "people: {:08x} following her is killed at {:.1}: {damage:.1} damage, hit {last_hit:?}, push {push:.1}, dealt at {}:{}",
                    self.spawn.unwrap_or(0),
                    self.character.position,
                    by.file(),
                    by.line()
                );
            }
            self.killed_by_her = true;
            self.alert = false;
            self.flee = None;
            self.rig.animator.set_upper(None);
            self.rig.two_handed = false;
            // On her feet and the killing hit known, the 360 posts
            // `DieAnimatedRagdoll` with the hit's direction: its short
            // clip, then the ragdoll. Otherwise `Die`: limp at once.
            let directed = (self.down.is_none() && self.swim.is_none())
                .then(|| self.death_clip(last_hit))
                .flatten();
            match directed {
                Some((direction, clip)) => {
                    eprintln!(
                        "people: {:08x} dies in direction {direction:08x}, clip {:08x}",
                        self.spawn.unwrap_or(0),
                        self.rig.clips[clip].hash
                    );
                    self.rig.animator.play_action(
                        clip,
                        true,
                        m2_engine::blend::action::DIE_ANIMATED_RAGDOLL,
                    );
                    self.dying = Some((clip, push));
                }
                None => {
                    self.fling = Some(push);
                    if let Some(die) = clips.die {
                        self.rig.animator.play_once(die);
                    }
                }
            }
        } else if let Some((_, direction)) = last_hit {
            self.stagger_from(&m2_engine::stagger::Event {
                direction,
                direct: true,
                melee: false,
                key: None,
            });
        }
        !self.alive
    }

    /// A blast at `from` whose `DamageKey` is `key` takes `damage`, as
    /// [`hurt`](Self::hurt). Alive after it, they stagger as the 360 has
    /// area damage do ([`m2_engine::stagger`]): the long stagger, for an
    /// `Explosion` or `ExplosionLarge` only. The way the damage travelled
    /// is taken as from the blast to them (inferred).
    pub fn hurt_by_blast(&mut self, damage: f32, push: Vec3, key: Option<u32>, from: Vec3) -> bool {
        self.last_hit = None;
        self.how = How::Blast;
        let killed = self.hurt(damage, push);
        if self.alive {
            self.stagger_from(&m2_engine::stagger::Event {
                direction: (self.character.position - from).with_y(0.0),
                direct: false,
                melee: false,
                key,
            });
        }
        killed
    }

    /// Alive after the damage `event`: the stagger the 360 picks
    /// ([`m2_engine::stagger::pick`]), if its clip is on the rig. On
    /// their feet only: the state table leads to the staggers from
    /// `Upright` actions.
    fn stagger_from(&mut self, event: &m2_engine::stagger::Event) {
        use m2_engine::stagger::{self, Person};
        if self.down.is_some() || self.swim.is_some() || !self.landed {
            return;
        }
        let Some(pick) = stagger::pick(
            &Person {
                facing: self.facing,
                player: false,
                immune: false,
                crouched: false,
                moving: self.pace_now != m2_engine::on_foot::Pace::Still,
                since: self.since_stagger,
                cooldown: stagger::COOLDOWN,
                reset: stagger::RESET,
            },
            event,
        ) else {
            return;
        };
        // The row of what they hold: the rifle's for the armed (which
        // class the gun is, the people's rig does not say), else the
        // unarmed; then whichever the rig has.
        let order: [usize; 4] = if self.gun.is_some() {
            [2, 1, 3, 0]
        } else {
            [0, 2, 1, 3]
        };
        let Some(clip) = STAGGER_CLIPS
            .iter()
            .find(|c| (c.0, c.1) == (pick.stagger, pick.direction))
            .and_then(|c| {
                order.iter().find_map(|&i| {
                    let hash = self.rig.their_clip(c.2[i]);
                    self.rig.clips.iter().position(|r| r.hash == hash)
                })
            })
        else {
            return;
        };
        eprintln!(
            "people: {:08x} staggers {:?} {:?}, clip {:08x}",
            self.spawn.unwrap_or(0),
            pick.stagger,
            pick.direction,
            self.rig.clips[clip].hash
        );
        self.rig.animator.set_upper(None);
        self.rig
            .animator
            .play_action(clip, true, pick.stagger.action());
        // As the stagger starts they are turned at once to the heading
        // the picker chose (0x8241FE38: the heading is set, not turned
        // to).
        self.facing = pick.turn_to;
        self.show(
            m2_engine::face_expression::ANGRY,
            m2_engine::face_expression::ANGRY_SECONDS,
        );
        self.stagger = Some(clip);
        self.since_stagger = Some(0.0);
        // The short and long staggers' rows are driven (`gravity`), the
        // one in place's is not (from samples, the state table).
        self.driven = (pick.stagger != m2_engine::stagger::Stagger::InPlace)
            .then_some((self.character.position, clip));
    }

    /// Where their body is, for [`crate::held_watch`]: their hips while
    /// limp (`character.position` stands still until they get up), else
    /// [`WATCH_HIPS`] over where they stand.
    pub fn watch_body(&self, physics: &Physics) -> Vec3 {
        self.limp_hips(physics)
            .unwrap_or(self.character.position + Vec3::Y * WATCH_HIPS)
    }

    /// Their limp body's hips; its first body's place for a rig without.
    fn limp_hips(&self, physics: &Physics) -> Option<Vec3> {
        let id = self.ragdoll?;
        let names = &self.rig.skeleton.name_hashes;
        names
            .iter()
            .position(|&h| h == m2_assets::ragdoll::HIPS)
            .and_then(|i| {
                physics
                    .ragdoll_nodes(id)?
                    .get(i)
                    .map(|m| m.w_axis.truncate())
            })
            .or_else(|| physics.ragdoll_root(id).map(|r| r.0))
    }

    /// This person as [`crate::held_watch`] writes them down: where their
    /// body is and where the game has them standing, what is under and over
    /// the body, their health, what protects them, and what a blast has
    /// done to them.
    pub fn watch_line(&self, physics: &Physics, invincible: bool) -> String {
        let p = self.character.position;
        let from = self.watch_body(physics);
        let body = if self.ragdoll.is_some() {
            "limp hips"
        } else {
            "standing hips"
        };
        // From the hips, so the floor under them and a roof over them are
        // told apart.
        let under = physics
            .cast_ray(from, -Vec3::Y, 20.0)
            .map(|(d, _)| from.y - d);
        let over = physics
            .cast_ray(from, Vec3::Y, 20.0)
            .map(|(d, _)| from.y + d);
        format!(
            "{:#010x} {body} at {from:.2}, character position {p:.2}, surface under at y {under:.2?}, over at y {over:.2?}, \
             health {:.0} alive {}, unkillable {}, scripts' invincible {invincible}, civilian label {:?}, \
             soldier {}, faction {:?}, casualty meter {:.0}, down {:?}, limp {}, launch pending {}, staggering {}",
            self.spawn.unwrap_or(0),
            self.hp,
            self.alive,
            self.unkillable,
            self.civ_label,
            self.soldier,
            self.faction,
            self.civ_meter,
            self.down,
            self.ragdoll.is_some(),
            self.launch.is_some(),
            self.stagger.is_some(),
        )
    }

    /// The thing they use or are on their way to, and its seat.
    pub fn using(&self) -> Option<(usize, u32)> {
        self.using.map(|(j, _)| (j.object, j.seat))
    }

    /// Whether they are seated at a thing (getting on or off too).
    pub fn seated_at_use(&self) -> bool {
        matches!(self.using, Some((_, p)) if !matches!(p, UsePhase::Walk(_)))
    }

    /// Whether a usable thing may call them over this tick: the 360
    /// lists those standing idle whose use meter is low
    /// ([`m2_engine::social_use::is_candidate`]). Here: pausing on a
    /// stroll, calm, on their feet and free.
    pub fn use_candidate(&self, listed: usize) -> bool {
        self.alive
            && self.landed
            && !self.alert
            && !self.held
            && self.flee.is_none()
            && self.down.is_none()
            && self.swim.is_none()
            && self.using.is_none()
            && self.stagger.is_none()
            && matches!(self.brain, Brain::Wander { wait, .. } if wait > 0.0)
            && m2_engine::social_use::is_candidate(self.use_meter.0, listed)
    }

    /// Called over to use a thing: they walk to its seat's entrance.
    pub fn start_use(&mut self, job: UseJob) {
        self.using = Some((job, UsePhase::Walk(0.0)));
    }

    /// The thing they use or walk to is gone (destroyed): they give it
    /// up where they are, on their feet at its entrance if seated. The
    /// 360's use task ends when its seat is no longer usable
    /// (0x822B22E0).
    pub fn drop_use(&mut self) {
        if let Some((job, phase)) = self.using.take()
            && !matches!(phase, UsePhase::Walk(_))
        {
            self.character.position = job.entrance;
        }
    }

    /// Whether something has put them off using a thing.
    fn use_disturbed(&self) -> bool {
        self.alert || self.held || self.flee.is_some() || self.hit
    }

    /// One step of using a thing, once at its seat: getting on, seated,
    /// getting off. True while seated, when they do nothing else. The
    /// use is over when their meter says so (the 360's use step,
    /// 0x822ABD60) or something disturbs them (invented: what the 360
    /// does with a seated person who is alarmed was not traced).
    fn update_use(&mut self, dt: f32) -> bool {
        let Some((job, phase)) = self.using else {
            self.use_meter.step(dt, None);
            return false;
        };
        let over = |rig: &Rig, clip: usize| {
            rig.animator
                .current()
                .is_none_or(|(c, at)| c != clip || at + 1e-3 >= rig.clips[c].info.duration)
        };
        let leave = |n: &mut Self| match job.exit {
            Some(c) => {
                n.rig
                    .animator
                    .play_action(c, true, m2_engine::blend::action::EXIT_VEHICLE);
                Some((job, UsePhase::Exit(c)))
            }
            None => {
                n.character.position = job.entrance;
                None
            }
        };
        let next = match phase {
            UsePhase::Walk(_) => {
                self.use_meter.step(dt, None);
                return false;
            }
            UsePhase::Enter(c) if over(&self.rig, c) => {
                if job.idle < self.rig.clips.len() {
                    self.rig.animator.play(job.idle);
                }
                Some((job, UsePhase::Sit))
            }
            UsePhase::Sit if self.use_meter.done() || self.use_disturbed() => leave(self),
            UsePhase::Exit(c) if over(&self.rig, c) => {
                self.character.position = job.entrance;
                None
            }
            p => Some((job, p)),
        };
        self.using = next;
        // The meter rises while they sit, and falls again after.
        let sitting = matches!(next, Some((_, UsePhase::Enter(_) | UsePhase::Sit)));
        self.use_meter.step(dt, sitting.then_some(job.duration));
        if next.is_none() {
            return false;
        }
        self.character.position = job.seat_at;
        self.character.velocity = Vec3::ZERO;
        self.facing = job.seat_yaw;
        self.rig.advance(dt);
        true
    }

    /// Walking to the thing they were called over to: the way to its
    /// seat's entrance, `None` once there (then they get on) or once
    /// they give it up.
    fn walk_to_use(&mut self, dt: f32) -> Option<Vec3> {
        let (job, UsePhase::Walk(t)) = self.using? else {
            return None;
        };
        if self.use_disturbed() || t > USE_GIVE_UP {
            self.using = None;
            return None;
        }
        let to = (job.entrance - self.character.position).with_y(0.0);
        if to.length() > job.reach {
            self.using = Some((job, UsePhase::Walk(t + dt)));
            return Some(to.normalize());
        }
        self.rig.animator.set_upper(None);
        let phase = match job.enter {
            Some(c) => {
                self.rig
                    .animator
                    .play_action(c, true, m2_assets::name_hash("EnterVehicle"));
                UsePhase::Enter(c)
            }
            None => {
                if job.idle < self.rig.clips.len() {
                    self.rig.animator.play(job.idle);
                }
                UsePhase::Sit
            }
        };
        self.using = Some((job, phase));
        self.character.position = job.seat_at;
        self.character.velocity = Vec3::ZERO;
        self.facing = job.seat_yaw;
        None
    }

    /// An expression on their face at full weight for `seconds` (under
    /// 0: until stopped).
    pub fn show(&mut self, expression: u32, seconds: f32) {
        let r = |k: u64| {
            ((self.uid.wrapping_mul(0x9e37_79b9).wrapping_add(k * 7919)) % 1000) as f32 / 1000.0
        };
        self.face
            .play(expression, 1.0, seconds, [r(5), r(6), r(7), r(8)]);
    }

    /// The 360's `ThreatReaction` starting (a vehicle coming at them):
    /// the driver's action handler (0x8241FE38) posts `Scared` at weight
    /// 1 until stopped as the action starts, and at 0 when it is left,
    /// so their face is scared for the action's `seconds` (`None`: not
    /// known, until they settle).
    pub fn threat_reaction(&mut self, seconds: Option<f32>) {
        self.show(m2_engine::face_expression::SCARED, -1.0);
        self.scared = Some(seconds.filter(|&s| s > 0.0).unwrap_or(-1.0));
    }

    /// `dt` seconds of the threat reaction: its time up, the scared look
    /// goes with it (0x8241FE38 posts `Scared` at 0 as the action is
    /// left).
    fn scared_step(&mut self, dt: f32) {
        if let Some(left) = &mut self.scared
            && *left >= 0.0
        {
            *left -= dt;
            if *left <= 0.0 {
                self.stop_scared();
            }
        }
    }

    /// The threat reaction left: `Scared` at weight 0 (0x8241FE38).
    fn stop_scared(&mut self) {
        if self.scared.is_some() {
            eprintln!("face: person {} no longer scared", self.uid);
        }
        self.scared = None;
        self.face
            .play(m2_engine::face_expression::SCARED, 0.0, -1.0, [0.0; 4]);
    }

    /// Their mouth flapping while a line of theirs plays (`on`), as the
    /// 360's voice system has every speaker's (0x822782D8, 0x82278440).
    pub fn speak(&mut self, on: bool) {
        let r = |k: u64| {
            ((self.uid.wrapping_mul(0x9e37_79b9).wrapping_add(k * 7919)) % 1000) as f32 / 1000.0
        };
        self.face.play(
            m2_engine::face_expression::FLAP,
            if on { 1.0 } else { 0.0 },
            -1.0,
            [r(9), r(10), r(11), r(12)],
        );
    }

    /// One step of a stagger: true while its clip plays, when they do
    /// nothing else (a whole-body action). A driven one moves them by its
    /// clip's root ([`driven_walk`]), through their capsule, so walls
    /// still stop them, and they fall as they go (the rows' `gravity`).
    fn update_stagger(&mut self, physics: &Physics, dt: f32) -> bool {
        if let Some(s) = &mut self.since_stagger {
            *s += dt;
        }
        let Some(clip) = self.stagger else {
            return false;
        };
        self.rig.advance(dt);
        if self
            .rig
            .animator
            .current()
            .is_none_or(|(c, at)| c != clip || at + 1e-3 >= self.rig.clips[c].info.duration)
        {
            self.stagger = None;
            self.driven = None;
            return false;
        }
        match self.driven_now(dt) {
            Some(walk) => physics.move_character(&mut self.character, walk, None, dt),
            None => self.character.velocity = Vec3::ZERO,
        }
        true
    }

    /// The walk the driven action playing asks of them this step
    /// ([`driven_walk`]), its clip's root motion turned as their model is;
    /// `None` once its clip no longer plays (then it is over).
    fn driven_now(&mut self, dt: f32) -> Option<Vec3> {
        let (start, clip) = self.driven?;
        let Some((c, at)) = self.rig.animator.current().filter(|&(c, _)| c == clip) else {
            self.driven = None;
            return None;
        };
        let motion = self.rig.clips[c].root_motion(&self.rig.skeleton, at);
        let forward = self.rig.locomotion.as_ref().map_or(Vec2::Y, |l| l.forward);
        let turn = Quat::from_rotation_y(self.feet() - forward.x.atan2(forward.y));
        Some(driven_walk(
            start,
            turn * motion,
            self.character.position,
            dt,
        ))
    }

    /// A round from `by`, of another army, takes `damage`, as
    /// [`hurt`](Self::hurt) but not to her account.
    pub fn shot_by_army(&mut self, damage: f32, push: Vec3, by: u32) -> bool {
        let was = self.account();
        self.how = How::Shot;
        let killed = self.hurt(damage, push);
        self.not_hers(was);
        self.shot_by = Some(by);
        killed
    }

    /// Whether he looks about at all: alive, on the ground and himself
    /// (not down, not held). From the 360 code every such mind senses
    /// (0x822DB5A8), armed or not.
    fn perceives(&self) -> bool {
        self.alive && self.landed && self.down.is_none() && !self.held
    }

    /// Whether they may go for another army: armed, on their feet, an
    /// army's, no pacifist, and not held by the scripts.
    fn can_war(&self) -> bool {
        self.alive
            && self.landed
            && self.down.is_none()
            && !self.held
            && self.faction.is_some()
            && self.gun.is_some()
            && !self.ai.flags.pacifist
    }

    /// The human state they are in, as the scripts' `HumanStateTransition`
    /// events read it.
    pub fn human_state(&self) -> &'static str {
        self.down.map_or("Upright.Idle", Down::state)
    }

    /// Bashed and still alive: they fall and lie a while ([`Down`]).
    /// Someone already down stays as they are.
    /// Felled by a bash for `seconds` (the 360's knockdown time, fall
    /// included), shoved by `push` (m/s): see [`knock_down`](Self::knock_down).
    pub fn knock_down_for(&mut self, seconds: f32, push: Vec3) {
        if !self.alive || self.down.is_some() {
            return;
        }
        self.knock_down();
        self.fling = Some(push);
        self.knocked_for = Some(seconds);
    }

    pub fn knock_down(&mut self) {
        if !self.alive || self.down.is_some() {
            return;
        }
        let fall = self.clip_seconds(self.clips.stand_in, FALL_SECONDS);
        self.down = Some(Down::Falling(fall));
        // `Knockdown` is one of the actions the 360 shows `Angry` on.
        self.show(
            m2_engine::face_expression::ANGRY,
            m2_engine::face_expression::ANGRY_SECONDS,
        );
        self.alert = false;
        self.flee = None;
        self.rig.animator.set_upper(None);
        self.rig.two_handed = false;
        // `Upright` `KnockDown` and `KnockedDown` `Idle` are of the mode
        // `FULL` in the state table, as `Die` is: limp at once, and limp
        // while they lie. The clip below shows only where no limp body
        // can be made.
        self.fling = Some(Vec3::ZERO);
        self.character.velocity = Vec3::ZERO;
        if let Some(c) = self.clips.die.or(self.clips.knocked) {
            self.rig.animator.play_once(c);
        }
    }

    /// Subdued where they lie (the player's `Subdue`), over `seconds`
    /// (how long her `SubdueAttacker` clip lasts: from the 360 code,
    /// `Subdue_Finish` 0x8225C070 runs when it ends; with no clip to
    /// play, as in a check without her model, it is over at once):
    /// false if they aren't lying down
    /// (`Subdue_Start` 0x8225BE88 takes only `KnockedDown` `Idle`).
    pub fn subdue(&mut self, seconds: Option<f32>) -> bool {
        if !matches!(self.down, Some(Down::Knocked(_))) {
            return false;
        }
        self.down = Some(Down::Subduing(seconds.unwrap_or(0.0)));
        // `KnockedDown` `SubdueDefender` is a clip's (mode `NONE`).
        if let Some(c) = self.clips.subdue_defender {
            self.rig.animator.play_once(c);
            self.rig.animator.seek(0.0);
        }
        self.rise = true;
        true
    }

    /// Picked up (true) or put down again, if subdued (or carried).
    pub fn carry(&mut self, on: bool) -> bool {
        match (self.down, on) {
            (Some(Down::Subdued), true) => {
                self.down = Some(Down::Carried);
                // `Carried` `Pickup`, once, then the gait's loop.
                let pickup = self.clips.carried[0];
                eprintln!(
                    "carry: Carried clips {}",
                    FightClips::CARRIED
                        .iter()
                        .zip(self.clips.carried)
                        .map(|(a, c)| format!("{a} {}", if c.is_some() { "found" } else { "none" }))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                self.carried_pickup = self.clip_seconds(pickup, 0.0);
                self.carried_clip = pickup;
                if let Some(c) = pickup {
                    self.rig.animator.play_once(c);
                }
            }
            (Some(Down::Carried), false) => {
                self.down = Some(Down::Subdued);
                self.landed = false;
            }
            _ => return false,
        }
        true
    }

    /// Whether one of their `Carried` loops (`Idle`, `Walk`, `Jog`) is
    /// playing (for `--carry-check`).
    pub fn plays_carried_loop(&self) -> bool {
        self.rig
            .animator
            .current()
            .is_some_and(|(c, _)| self.clips.carried[1..].contains(&Some(c)))
    }

    /// Clip `clip`'s length in their rig, else `or`.
    fn clip_seconds(&self, clip: Option<usize>, or: f32) -> f32 {
        clip.and_then(|c| self.rig.clips.get(c))
            .map(|c| c.clip.header.duration)
            .filter(|&d| d > 0.0)
            .unwrap_or(or)
    }

    /// A step of being down: the fall, lying, getting up, the subdue.
    pub(crate) fn update_down(&mut self, dt: f32) {
        let Some(d) = self.down else { return };
        let clips = self.clips;
        self.down = match d {
            Down::Falling(t) if t - dt <= 0.0 => {
                if let Some(c) = clips.knocked {
                    self.rig.animator.play(c);
                }
                let lie = self.knocked_for.take().unwrap_or(KNOCKED_SECONDS);
                Some(Down::Knocked(lie))
            }
            Down::Falling(t) => Some(Down::Falling(t - dt)),
            // Their time down over, but the limp body still tumbling:
            // not yet.
            Down::Knocked(t) if t - dt <= 0.0 && self.ragdoll.is_some() && !self.limp.settled() => {
                Some(Down::Knocked(0.0))
            }
            Down::Knocked(t) if t - dt <= 0.0 => {
                // `KnockedDown.Getup` is a clip's (mode `NONE`): no
                // longer limp.
                self.rise = true;
                if let Some(c) = clips.getup {
                    // `KnockedDown.Getup`: the original snaps into it.
                    self.rig
                        .animator
                        .play_action(c, true, m2_engine::blend::action::GETUP);
                }
                Some(Down::GettingUp(
                    self.clip_seconds(clips.getup, GETUP_SECONDS),
                ))
            }
            Down::Knocked(t) => Some(Down::Knocked(t - dt)),
            Down::GettingUp(t) if t - dt <= 0.0 => {
                // Up from lying as a casualty: they panic (0x82301990's
                // exit).
                if let Some(from) = self.fake_dead.take() {
                    self.panic(from);
                }
                None
            }
            Down::GettingUp(t) => Some(Down::GettingUp(t - dt)),
            Down::Subduing(t) if t - dt <= 0.0 => {
                if let Some(c) = clips.subdued {
                    self.rig.animator.play(c);
                }
                Some(Down::Subdued)
            }
            Down::Subduing(t) => Some(Down::Subduing(t - dt)),
            Down::Carried => {
                self.carried_pickup -= dt;
                if self.carried_pickup <= 0.0 {
                    let k = carried_slot(self.carried_gait);
                    let clip = clips.carried[k].or(clips.carried[1]);
                    if clip.is_some() && clip != self.carried_clip {
                        self.carried_clip = clip;
                        if let Some(c) = clip {
                            self.rig.animator.play(c);
                        }
                    }
                }
                Some(Down::Carried)
            }
            other => Some(other),
        };
        self.rig.advance(dt);
    }

    /// Runs from `danger` (those who don't fight, but story characters
    /// and armies' soldiers standing down).
    /// Someone already running, and not towards it, keeps going the way
    /// they are.
    pub fn panic(&mut self, danger: Vec3) {
        if !self.alive || self.soldier || self.held || self.steady || self.faction.is_some() {
            return;
        }
        let at = self.character.position;
        let away = (at - danger).with_y(0.0).normalize_or(Vec3::X);
        if self.flee.is_none() {
            self.panic_parts = crate::ped_panic::PanicParts::default();
        }
        self.panic_parts.panic();
        if let Some((target, left)) = &mut self.flee {
            let going = (*target - at).with_y(0.0).normalize_or_zero();
            if going.dot(away) > -0.2 {
                *left = left.max(FLEE_TIME * 0.5);
                return;
            }
        }
        self.flee = Some((at + away * FLEE * FLEE_TIME, FLEE_TIME));
    }

    /// Whether they are running from something ([`Self::panic`]).
    #[cfg(test)]
    pub fn flees(&self) -> bool {
        self.flee.is_some()
    }

    /// A civilian who can panic ([`Self::panic`]'s test).
    fn can_panic(&self) -> bool {
        self.alive && !self.soldier && !self.held && !self.steady && self.faction.is_none()
    }

    /// Their long flee starts (`Flee`'s enter, 0x823013D0, and
    /// `RunInPanic`'s, 0x82300CD8): `seconds` long, the first run
    /// [`civ_panic::RUN_FIRST`] away from `from`.
    ///
    /// [`civ_panic::RUN_FIRST`]: m2_engine::civ_panic::RUN_FIRST
    fn start_panic_run(&mut self, from: Vec3, seconds: f32) {
        let at = self.character.position;
        let away = (at - from).with_y(0.0).normalize_or(Vec3::X);
        // The flee's parts start afresh (`AIPed_Panic`'s blocks,
        // [`crate::ped_panic`]).
        if self.flee.is_none() {
            self.panic_parts = crate::ped_panic::PanicParts::default();
        }
        self.panic_parts.panic();
        self.flee = Some((at + away * m2_engine::civ_panic::RUN_FIRST, seconds));
        self.panic_run = Some(PanicRun {
            from,
            age: 0.0,
            unseen: 0.0,
            seen: 0.0,
        });
        self.panic_flag = None;
        self.watching = None;
    }

    /// Panics at something at `threat` coming at them at `velocity` (a
    /// vehicle): the 360's `AIPed_PanicFrom`. They run aside, then wait
    /// out the 8 s block, then run or cower ([`crate::ped_panic`]). The
    /// flight lasts at least [`PANIC_FROM_TIME`].
    pub fn panic_from(&mut self, threat: Vec3, velocity: Vec3) {
        self.panic(threat);
        if let Some((_, left)) = &mut self.flee {
            *left = left.max(PANIC_FROM_TIME);
            let at = self.character.position;
            self.panic_parts.panic_from(at, threat, velocity);
        }
    }

    /// The cower clip to show now, if they are cowering or getting up
    /// from it: `Upright` `CowerKneel` once, then `Cower` `Idle` looped;
    /// `Cower` `Getup` once after ([`FightClips::COWER`]).
    fn cower_clip(&self) -> Option<(usize, bool)> {
        let c = &self.clips;
        if self.getting_up > 0.0 {
            return c.cower[2].map(|g| (g, false));
        }
        let Some(crate::ped_panic::Part::Cower { since }) = self.panic_parts.part else {
            return None;
        };
        let kneel = c.cower[0].map_or(0.0, |k| {
            self.rig.clips.get(k).map_or(0.0, |b| b.info.duration)
        });
        if self.panic_parts.clock - since < kneel {
            c.cower[0].map(|k| (k, false))
        } else {
            c.cower[1].map(|i| (i, true))
        }
    }

    /// Moves them at `wanted` (m/s) for `dt`, but not out into water (the
    /// sea, or the game's water heights: the villa's pool, rivers) out of
    /// their depth: they stop at the water's edge, as at a wall. In the
    /// air they fall in.
    ///
    /// **Invented:** the stop (playtest 8). The 360's path search has no
    /// rule against water: it lifts a point under the water to the surface
    /// and goes on (0x822E4120). Kept because the ways people are moved
    /// here aren't all the 360's, and to swim is to die
    /// ([`m2_engine::on_foot::swim::drowns`]); docs/fidelity/GAPS.md,
    /// "Still invented".
    ///
    /// As the 360's people move (a person with an `Ai` component,
    /// [`m2_engine::on_foot`]): the speed asked is taken to the nearest of
    /// their paces as its share of their full speed picks it (0x82179350),
    /// their speed builds at 7.5 m/s² and drops at once, they stop before
    /// turning back and swing round at 180 degrees a second above
    /// 1.75 m/s ([`m2_engine::on_foot::steer`]), and stopping from a run
    /// they slide 0.4 s ([`m2_engine::on_foot::RunStop`]).
    fn move_dry(&mut self, physics: &Physics, wanted: Vec3, dt: f32) {
        use m2_engine::on_foot;
        // Carried (shoved, driven, chasing) past its reset distance, the
        // anchor comes to them (0x822D7498).
        if let (Some(anchor), Some(reset)) = (self.anchor.as_mut(), self.anchor_reset) {
            anchor.reset(reset, self.character.position);
        }
        // Anchored, they go no further from their anchor than its radius:
        // where the step would take them is clamped as the 360 clamps
        // where its people want to go (822C0800).
        let wanted = match &self.anchor {
            Some(anchor) => anchor.hold(self.character.position, wanted, dt),
            None => wanted,
        };
        let asked = Vec2::new(wanted.x, wanted.z);
        let full = self.motion.full_speed().max(1e-4);
        let (picked, pace) = on_foot::pace(&self.motion, asked.length() / full, false, 1.0, false);
        self.pace_now = if pace > 0.0 {
            picked
        } else {
            on_foot::Pace::Still
        };
        let asked = asked.normalize_or_zero() * pace;
        self.ground = on_foot::steer(self.ground, asked, dt);
        if self.ground.length_squared() > 1e-8 {
            self.way = self.ground.normalize();
        }
        let (slide, stop) = self.run_stop.step(
            &self.motion,
            self.ground.length(),
            false,
            (false, false),
            dt,
        );
        let ground = if self.run_stop.sliding.is_some() || stop == on_foot::StopEvent::Began {
            self.way * slide
        } else {
            self.ground
        };
        // A step stalled short of what was asked; a few in a row are
        // what counts as walking into something (a single one is the
        // collision mesh catching the capsule at an inner edge as the
        // speed builds).
        self.stalled = if self.pushed > 0.3 && self.character.velocity.with_y(0.0).length() < 0.2 {
            self.stalled.saturating_add(1)
        } else {
            0
        };
        self.pushed = ground.length();
        // A driven action (going down to lie) moves them by its clip, not
        // by their walk.
        let wanted = match self.driven_now(dt) {
            Some(walk) => {
                self.ground = Vec2::ZERO;
                walk
            }
            None => Vec3::new(ground.x, 0.0, ground.y),
        };
        let before = self.character.position;
        let stood = self.character.grounded;
        let falling = self.fall.fallen(before.y) > self.character.radius;
        if let Some((_, t)) = &mut self.placed {
            *t += dt;
        }
        // Knocked down or killed, they fall out of it (inferred: the
        // 360's seated ragdoll isn't traced). Fleeing, they get up and
        // run (inferred, as [`Npc::use_disturbed`]: how the 360 gets a
        // seated pedestrian out on a panic is not traced; held in the
        // seat they never ran, #1641).
        if !self.alive || self.down.is_some() || self.flee.is_some() {
            self.seat = None;
        }
        if let Some(seat) = &mut self.seat {
            // In their seat: where it holds them, not where they walk.
            self.character.position = seat.step(dt);
            self.character.velocity = Vec3::ZERO;
            self.ground = Vec2::ZERO;
            self.pace_now = on_foot::Pace::Still;
        } else {
            fight_time::time(fight_time::WALK_CHARACTER, || {
                physics.move_character(&mut self.character, wanted, None, dt);
            });
        }
        let now = self.character.position;
        // Off an edge and down again: the fall hurts as hers does. Held
        // or carried, the 360's human physics' skip flag (+0x224, set
        // while grabbed, 0x8225BE88, or riding) sends no fall
        // (0x8217C410): the watch starts afresh.
        if self.held || self.seat.is_some() || matches!(self.down, Some(Down::Carried)) {
            self.fall = m2_engine::on_foot::FallWatch::default();
        } else if let Some(d) = self.fall.step(!self.character.grounded, now.y) {
            self.land(d);
        }
        // Invented (see above): out of their depth
        // ([m2_engine::on_foot::swim::enters_water]), or over ground that is (stepping off a dock or a bank): back
        // where they were, unless they were in it already (then they may
        // walk out). Well above the water (no ground that deep below),
        // nothing to stop. Only a walk is held back: one in the air over
        // it (thrown, dropped or moved there) falls in, where they swim
        // or die.
        let wade = 0.5 * self.character.height;
        let deep = |at: Vec3| {
            let Some(water) = physics.water_at(at.x, at.z) else {
                return false;
            };
            at.y < water - wade
                || (at.y < water + SEA_LOOK
                    && physics
                        .cast_ray(at + Vec3::Y, -Vec3::Y, SEA_LOOK + wade + 1.0)
                        .is_some_and(|(d, _)| at.y + 1.0 - d < water - wade))
        };
        // In it already, they walk out, not further in (stood up from a
        // swim, they went back out of their depth and swam again).
        let back = fight_time::time(fight_time::WALK_WATER, || {
            deep(now)
                && if deep(before) {
                    stood && now.y < before.y - 0.01
                } else {
                    // Rounding an edge lowers them by their radius at most.
                    !falling
                }
        });
        if back {
            self.character.position = before;
            self.character.velocity = Vec3::ZERO;
        }
    }

    /// The speed (m/s) a push of `stick` (a share of their full speed,
    /// as the 360's AI tasks push it, 0x822D19C8) asks of them, before
    /// their paces pick from it ([`Npc::move_dry`]). The `Ai` record's
    /// `PursueSpeed`, `CombatSpeed` and `SprintSpeed` are such shares (the
    /// AI object's +0x9a4/+0x9a8/+0x9ac, default 0.7, 0x822BDAD0).
    fn push(&self, stick: f32) -> f32 {
        stick * self.motion.full_speed()
    }

    /// Where node `hash` of their posed skeleton is in the world, if
    /// their rig has it.
    pub fn node_world(&self, hash: u32) -> Option<Vec3> {
        let i = self
            .rig
            .skeleton
            .name_hashes
            .iter()
            .position(|&h| h == hash)?;
        let (nodes, _) = self.rig.posed();
        Some((self.model_matrix() * *nodes.get(i)?).w_axis.truncate())
    }

    /// Chest height, where shots aim.
    pub fn chest(&self) -> Vec3 {
        // Invented: lying, his chest (where he sees and shoots from) at
        // 0.35 m.
        let high = if self.rig.prone { 0.35 } else { CHEST };
        self.character.position + Vec3::Y * high
    }

    /// Steps his lean into a turn on the run, as the 360's locomotion node
    /// leans everyone's ([`m2_engine::blend::RunLean`]): his heading the
    /// way his feet point, aimed (the node's strafing) when his rig aims.
    /// Dead, down or swimming he does not lean, and it starts afresh.
    fn step_lean(&mut self, dt: f32) {
        if !self.alive || self.down.is_some() || self.swim.is_some() {
            self.lean = Default::default();
            self.lean_feet = None;
            return;
        }
        let feet = self.feet();
        let turned = self.lean_feet.map_or(0.0, |was| {
            (feet - was + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
                - std::f32::consts::PI
        });
        self.lean_feet = Some(feet);
        let v = self.character.velocity;
        let speed = Vec2::new(v.x, v.z).length();
        self.lean.step(dt, speed, turned, self.rig.aim.is_some());
    }

    /// The entity whose seat their spawner put them in, while they are
    /// alive and in it.
    pub fn sits_in(&self) -> Option<u32> {
        self.seat_of
            .filter(|_| self.alive && self.down.is_none() && self.seat.is_some())
    }

    /// The way his feet point: his model turns to it.
    pub fn feet(&self) -> f32 {
        self.feet.unwrap_or(self.facing)
    }

    /// Steps his feet, `standing` aimed or not, the way he wants to face
    /// being `toward`: the 360's standing locomotion (0x82809D60). Aimed
    /// and still, the feet keep their own heading until they, or the
    /// wanted heading, are past 60 degrees from his body's
    /// ([`m2_engine::on_foot::Shuffle::begin`]); then a shuffle round
    /// turns them as its clip plays ([`m2_engine::on_foot::Shuffle::turn`]).
    /// `shuffles` are the clips round to the left and to the right, with
    /// their lengths (seconds). Returns the shuffle's clip, whether it
    /// starts this tick, and its play rate. Otherwise the feet go with the body (the moving steps
    /// don't use them; the stance starts them at the body's, 0x828071A8).
    fn step_feet(
        &mut self,
        standing: bool,
        aimed: bool,
        toward: f32,
        shuffles: [Option<(usize, f32)>; 2],
        dt: f32,
    ) -> Option<(usize, bool, f32)> {
        let wrap = |a: f32| {
            let a = a.rem_euclid(std::f32::consts::TAU);
            if a > std::f32::consts::PI {
                a - std::f32::consts::TAU
            } else {
                a
            }
        };
        let rates = (
            wrap(self.facing - self.last_heads.0) / dt.max(1e-4),
            wrap(toward - self.last_heads.1) / dt.max(1e-4),
        );
        self.last_heads = (self.facing, toward);
        if !standing || shuffles.iter().all(Option::is_none) {
            self.feet = None;
            self.shuffle = None;
            return None;
        }
        let feet = *self.feet.get_or_insert(self.facing);
        let off = wrap(feet - self.facing);
        if self.shuffle.is_none() {
            // Not aimed (her unseen or behind him), the 360's other test:
            // round once his feet are 5 degrees off his body, until they
            // come past it ([`m2_engine::on_foot::Shuffle::begin_unaimed`];
            // soldiers are not players, +0x15F1).
            self.shuffle = if aimed {
                m2_engine::on_foot::Shuffle::begin(off, wrap(toward - self.facing))
            } else {
                m2_engine::on_foot::Shuffle::begin_unaimed(off)
            }
            .filter(|s| shuffles[usize::from(!s.left)].is_some());
        }
        let s = self.shuffle.as_mut()?;
        let fresh = s.time == 0.0;
        let (c, length) = shuffles[usize::from(!s.left)]?;
        match s.turn(length, rates.0, rates.1, off, dt) {
            Some((by, play)) => {
                self.feet = Some(wrap(feet + by));
                if fresh {
                    eprintln!(
                        "anim: soldier shuffle {} (clip {c}), feet {:.0} deg off{}",
                        if s.left { "left" } else { "right" },
                        off.to_degrees(),
                        if s.hold { "" } else { ", not aimed" }
                    );
                }
                Some((c, fresh, play))
            }
            None => {
                self.shuffle = None;
                None
            }
        }
    }

    /// The paces their upright node picks gaits by: the template's, but a
    /// civilian's loose movement node ([`Self::loose`]) has walk, jog and
    /// run alone.
    ///
    /// From the 360 code: its init (0x8280CCB0) sets its thresholds to
    /// halfway between `UprightWalkSpeed` and `UprightJogSpeed`
    /// (`_HumanPhysics` +0x20, +0x24) and between the jog and
    /// `UprightRunSpeed` (+0x28), times 0.5 (0x82001AE8); its pick
    /// (vtable slot 0x54, 0x8280DB90) gives walk below the first, jog
    /// below the second, else run; its clips are the handles at
    /// 0x82B4DB1C: `Upright_Run_Forward`, `Upright_Jog_Forward`,
    /// `Upright_Walk_Forward` and the idle `5aac9b8d`. No sprint, though
    /// 254 templates give `UprightSprintSpeed` 8 (the `humanphysics`
    /// example), so a fleeing civilian runs where the shared node would
    /// sprint.
    fn gait_paces(&self) -> [f32; 4] {
        let mut paces = self.motion.paces;
        if self.loose() {
            paces[3] = -1.0;
        }
        paces
    }

    /// Whether their upright stance is the 360's loose movement node: a
    /// civilian's (their labels hold `Civ`). From the 360 code: the
    /// stance builder (0x8241F878) gives `Upright` the loose movement
    /// compound (`AnimLooseMovement_Create` 0x8280C7D8) in place of the
    /// shared locomotion node when the driver's +0xC2 is set, which its
    /// init (0x8241F360) sets for an entity holding the label 0xDCC8B14D
    /// (`Civ`). That node has no standing mode of fidgets, second idle or
    /// turns round (its step 0x8280D6E8: moving, or still).
    fn loose(&self) -> bool {
        self.civ_label == Some(true)
    }

    /// The standing mode's clip this step at `gait` ([`Self::stand_still`]),
    /// and whether he is a soldier at ease: calm people (not civilians,
    /// [`Self::loose`]) and soldiers with no foe stand in it; anyone else
    /// with a foe starts its waits again.
    fn stand_step(&mut self, gait: Gait, dt: f32) -> (Option<usize>, bool) {
        let at_ease = self.soldier && self.foe_at.is_none();
        let calm = !self.soldier && self.foe_at.is_none() && !self.loose();
        let clip = self.stand_still((at_ease || calm) && gait == Gait::Idle, dt);
        (clip, at_ease)
    }

    /// Standing calm (`still`): the 360's standing mode's second idle
    /// after 3 s and its fidget every 15 to 30 s ([`m2_engine::stand_idle`],
    /// 0x82809D60 states 0, 3 and 4), as hers in [`crate::player`]: the
    /// clip it plays now, if not the idle. Not still, the waits start
    /// again. Their aim rests ahead and they are never held here
    /// (inferred); the wait's random part is from where they stand
    /// (invented, as hers).
    fn stand_still(&mut self, still: bool, dt: f32) -> Option<usize> {
        use m2_engine::stand_idle::{Person, StandIdle, Standing};
        let [settled, fidget] = self.rig.standing;
        let at = self.character.position;
        let roll = ((at.x * 12.9898 + at.z * 78.233).sin() * 43_758.547)
            .fract()
            .abs();
        if !still {
            self.stand = StandIdle::new(roll);
            self.fidgeted = 0.0;
            return None;
        }
        let fidget_length = fidget.map_or(0.0, |c| self.rig.clips[c].info.duration);
        let person = Person {
            aiming: false,
            held: false,
            has_settled: settled.is_some(),
            aim_yaw: 0.0,
            fidget_done: fidget.is_none() || self.fidgeted >= fidget_length,
        };
        if self.stand.step(dt, person, roll).is_some() {
            self.fidgeted = 0.0;
        }
        match self.stand.state {
            Standing::Settled => settled,
            Standing::Fidget => {
                self.fidgeted += dt;
                fidget
            }
            Standing::Idle => None,
        }
    }

    /// His goals this update ([`m2_engine::ai_goals`]), after his senses:
    ///
    /// - From the 360 code: `attack` 9 while he has a target (0x822E0988);
    ///   on to her while she drives, the chase, `enter` 9.5 (no usable
    ///   vehicle of his is looked for here, so never `drive`); a vehicle
    ///   whose path passes within its half width + 1.2 m, `react` 9 under
    ///   4 m (when the roll allows; he dives), else 4.5 (0x822E02A0); each
    ///   heard event's record handled again only after its time
    ///   (0x822DF388); the decay, margin and idle goal each update.
    /// - Inferred: a heard event he cannot attack (an impact, a gunshot, a
    ///   crash) is scanned toward (`aimedscan`, 0x822E0D68's scan for what
    ///   he may scan but not attack); the dive's roll is even; `attack`
    ///   decays 0.99 and `react` 0.98 an update (invented for `react`).
    #[allow(clippy::too_many_arguments)]
    fn think_goals(
        &mut self,
        events: &[m2_engine::stimulus::Event],
        moving: &[(Vec3, Vec3, f32)],
        her_driving: Option<u32>,
        her: Option<Vec3>,
        usable: &[UsableVehicle],
        boarded: &mut Vec<(Option<u32>, usize, Option<&'static str>)>,
        rng: &mut Rng,
        dt: f32,
    ) {
        use m2_engine::ai_goals::{self as ag, Goal, GoalKind, Heard};
        use m2_engine::stimulus::EventKind;
        let at = self.character.position;
        let anchored = self.anchor.is_some_and(|a| a.holds());
        for t in self.handled.values_mut() {
            *t -= dt;
        }
        self.handled.retain(|_, t| *t > 0.0);
        // Heard events: each handled once in its time; the loudest of
        // them, by how well each is heard cut by its distance, picked
        // and held 5 s (`Mind_PickLoudestSound` 0x822DAB78,
        // [`m2_engine::stimulus::Loudest`]), is scanned toward.
        // Inferred: the strength is the sense record's hearing (the 360's
        // percept +0xB4 is not traced); no kind counts double (the 360's
        // kinds 0x10 and 0x18 are not tied to these events).
        let mut sounds = Vec::new();
        for e in events {
            let key = event_key(e.id);
            let Some(rec) = self.senses.get(key) else {
                continue;
            };
            let heard = match e.kind {
                EventKind::Impact => Heard::Impact,
                EventKind::Shot => Heard::Shot,
                EventKind::Crash => Heard::Crash,
                EventKind::ObjectEvent => Heard::ObjectEvent,
                EventKind::VehicleEntry => continue,
            };
            sounds.push((key, rec.hearing, rec.distance, e.at));
            self.handled.insert(key, ag::rehandle(heard));
            // The percept handler notes the way to it (0x822DE528: 0.4).
            self.danger.note(e.at - at, m2_engine::danger::NOTE);
        }
        let picked = self
            .loudest
            .pick(sounds.iter().map(|&(k, s, d, _)| (k, s, d)), dt);
        if self.slot.who.is_none()
            && let Some(&(_, _, _, p)) = picked.and_then(|k| sounds.iter().find(|s| s.0 == k))
        {
            self.goals.scan(p, p.distance(at));
        }
        // His target.
        if let Some(w) = self.slot.who {
            let _ = self
                .goals
                .post(Goal::new(GoalKind::Attack, w, 9.0, 0.99), anchored);
            if w == HER
                && let Some(v) = her_driving
            {
                // A usable vehicle under 40 m: drive it after her; else
                // get into hers (0x822E0D68).
                let near = usable
                    .iter()
                    .map(|u| (u, u.at.distance(at)))
                    .min_by(|a, b| a.1.total_cmp(&b.1));
                let mut g = match near {
                    Some((u, d)) => ag::chase(Some(d), VEHICLES + u.index as u32),
                    None => ag::chase(None, v),
                };
                g.position = near.map(|(u, _)| u.entrance).or(her);
                let _ = self.goals.post(g, anchored);
            }
        }
        // Vehicles coming at him.
        for &(c, velocity, half) in moving {
            let speed = velocity.with_y(0.0).length();
            if speed < 1.0 {
                continue;
            }
            let heading = velocity.with_y(0.0) / speed;
            let rel = (at - c).with_y(0.0);
            let ahead = rel.dot(heading);
            if ahead <= 0.0 || ahead > speed * 3.0 {
                continue;
            }
            let side = (rel - heading * ahead).length();
            let d = rel.length();
            let roll = rng.next() < 0.5 || d < 4.0;
            if let Some(p) = ag::dive(d, half, side, roll) {
                let _ = self
                    .goals
                    .post(Goal::new(GoalKind::React, 0, p, 0.98).at(c), anchored);
            }
        }
        self.goals.update(at, dt);
        self.look_at_danger(at, anchored, dt);
        self.run_plan(usable, boarded);
        // Acting on the top goal: a dive off the vehicle's line.
        let react = self
            .goals
            .acting()
            .filter(|g| g.kind == GoalKind::React && g.priority >= 9.0 * 0.98f32.powi(3))
            .copied();
        if let Some(g) = react
            && !self.diving
            && let Some(c) = g.position
        {
            self.diving = true;
            let rel = (at - c).with_y(0.0);
            let side = Vec3::new(-rel.z, 0.0, rel.x).normalize_or(Vec3::X);
            self.character.velocity = side * DIVE_SPEED;
            self.threat_reaction(None);
            eprintln!("minds: person {} dives from a vehicle", self.uid);
        } else if react.is_none() {
            self.diving = false;
        }
    }

    /// His plan for the goal he acts on (0x822D90D8, 0x822D94D8): a
    /// `drive` goal (the chase, with a vehicle to take) plans from his
    /// state, on foot and standing, a vehicle to board (bit 47), a target
    /// (44) getting away (58), to a fight (35): run, stop, board, pursue.
    /// A new goal on top, or the plan's end, plans again. Other goals keep
    /// no plan here (their tasks are run by the alpha's own brains).
    fn run_plan(
        &mut self,
        usable: &[UsableVehicle],
        boarded: &mut Vec<(Option<u32>, usize, Option<&'static str>)>,
    ) {
        use m2_engine::ai_goals::GoalKind;
        use m2_engine::ai_plan_run::{Ended, PlanRun};
        let acting = self.goals.acting().map(|g| (g.kind, g.target));
        if acting != self.plan_for {
            self.plan = None;
            self.board_to = None;
            self.plan_for = acting;
        }
        let Some((GoalKind::Drive, target)) = acting else {
            return;
        };
        let index = target.wrapping_sub(VEHICLES) as usize;
        let Some(vehicle) = usable.iter().find(|u| u.index == index).copied() else {
            return;
        };
        if self.plan.is_none() {
            // From his own state (0x822E97F0) to the controls of the
            // vehicle (bit 10, the `Board` request's goal): `Plan_Create`
            // forces run, stop and board for someone on foot (0x822EB0E0).
            // Inferred: a `drive` goal asks the controls first; the
            // pursuit's drivers take it from there once he is in.
            let now = m2_engine::ai_plan::world_state(&self.plan_person());
            let goal = m2_engine::ai_plan::Request::Board.goal();
            match m2_engine::ai_plan::plan_for(now, goal, &[]) {
                Some((steps, cost)) => {
                    eprintln!(
                        "minds: person {} plans {} (cost {cost:.1}) to take vehicle {index}",
                        self.uid,
                        steps.iter().map(|t| t.name).collect::<Vec<_>>().join(" > ")
                    );
                    self.plan = Some(PlanRun::new(steps));
                    self.board_to = Some((index, vehicle.entrance));
                }
                None => return,
            }
        }
        let Some(mut run) = self.plan.take() else {
            return;
        };
        let mut steps = BoardSteps {
            npc: self,
            vehicle,
            usable,
            boarded,
        };
        match run.think(&mut steps) {
            None => self.plan = Some(run),
            Some(Ended::Success) => {}
            Some(end) => {
                eprintln!("minds: person {}'s plan ends: {end:?}", self.uid);
                self.board_to = None;
            }
        }
    }

    /// What the planner's world state is built from for him
    /// (`Mind_BuildWorldState` 0x822E97F0, [`m2_engine::ai_plan::world_state`]):
    /// on foot (a soldier in a seat plans no chase here), his stance as his
    /// body is set, his speed on the ground, and for the chase the records
    /// a `drive` goal gives him: a target (bit 44), a vehicle to board (47)
    /// and the target getting away (58). Inferred: the weapon flag (14,
    /// record flag 0x800, meaning open) is off.
    fn plan_person(&self) -> m2_engine::ai_plan::Person {
        use m2_engine::ai_plan::{Person, Stance};
        Person {
            stance: if self.rig.prone {
                Stance::Prone
            } else if self.rig.crouched {
                Stance::Crouched
            } else {
                Stance::Upright
            },
            seat: m2_engine::ai_plan::seat::ON_FOOT,
            speed: self.character.velocity.with_y(0.0).length(),
            target: true,
            records: [false, false, true],
            getting_away: true,
            ..Person::default()
        }
    }

    /// The danger sectors' part of his mind update (0x822D9688): they
    /// fade; at ease (inferred from mind state 0: not alert and no target)
    /// and idling (inferred for the goal's flag +0x34), with the step
    /// under 0.5 s and the timer run out, he is given a `face` goal at the
    /// nearest flagged sector. A `face` goal ends once he faces its point
    /// (inferred: within the same 0.05 rad).
    fn look_at_danger(&mut self, at: Vec3, anchored: bool, dt: f32) {
        use m2_engine::ai_goals::{Goal, GoalKind};
        use m2_engine::danger;
        self.danger.fade(dt);
        let acting = self.goals.acting().map(|g| (g.kind, g.position));
        if let Some((GoalKind::Face, Some(p))) = acting {
            let d = (p - at).with_y(0.0);
            let mut off = (d.x.atan2(d.z) - self.facing).rem_euclid(std::f32::consts::TAU);
            if off > std::f32::consts::PI {
                off -= std::f32::consts::TAU;
            }
            if off.abs() <= danger::SAME_WAY {
                self.goals.drop_kind(GoalKind::Face);
            }
            return;
        }
        let idle = matches!(acting, None | Some((GoalKind::Idle, _)));
        if self.alert || self.slot.who.is_some() || !idle {
            return;
        }
        if dt >= danger::LONGEST_STEP || !self.danger.ready() {
            return;
        }
        let faces = Vec3::new(self.facing.sin(), 0.0, self.facing.cos());
        if let Some(p) = self.danger.look(at, faces) {
            let g = Goal::new(GoalKind::Face, 0, danger::LOOK_PRIORITY, 1.0).at(p);
            let _ = self.goals.post(g, anchored);
        }
    }

    /// Which way he faces to scan: toward his `aimedscan` (or `face`)
    /// goal's point, while it is what he acts on and he has no target.
    fn scan_facing(&self, at: Vec3) -> Option<f32> {
        use m2_engine::ai_goals::GoalKind;
        let g = self.goals.acting()?;
        if !matches!(g.kind, GoalKind::AimedScan | GoalKind::Face) || self.slot.who.is_some() {
            return None;
        }
        let d = (g.position? - at).with_y(0.0);
        (d.length_squared() > 1e-4).then(|| d.x.atan2(d.z))
    }

    fn turn_to(&mut self, target: f32, dt: f32) -> f32 {
        let mut turn = (target - self.facing).rem_euclid(std::f32::consts::TAU);
        if turn > std::f32::consts::PI {
            turn -= std::f32::consts::TAU;
        }
        // As the 360 turns people (0x8217BB60): building at 50 rad/s² to
        // their template's `MaxRotationSpeed`.
        let target = self.facing + turn;
        self.facing = self.turning.step(
            self.facing,
            target,
            m2_engine::on_foot::TURN_ACCEL,
            self.motion.max_rotation.to_radians(),
            dt,
        );
        turn.abs()
    }

    /// How far he sees her, metres: his `Vision` times her `Visibility`,
    /// half as far again once he is on to her (0x822E89B0).
    /// His senses for a query ([`m2_engine::ai_sense::sense`]): from his
    /// eyes, the way he faces, his `Vision`, `Hearing` and view cone. The
    /// block's scale is taken as 1 and its threshold left open: whether
    /// he sees is settled by his sight line (invented, not traced).
    pub fn sense_block(&self) -> m2_engine::ai_sense::SenseBlock {
        m2_engine::ai_sense::SenseBlock {
            origin: self.character.position + Vec3::Y * EYE,
            facing: Vec3::new(self.facing.sin(), 0.0, self.facing.cos()),
            hearing: self.ai.hearing,
            vision: self.ai.vision,
            cone_cos: (self.ai.vision_fov * 0.5).to_radians().cos(),
            scale: 1.0,
            threshold: f32::NEG_INFINITY,
        }
    }

    /// What keeps him from feeding her disguise meter
    /// ([`m2_engine::ai_sense::DisguiseGate`]): a civilian, by the `Civ`
    /// label as in the 360 (0x822D7D50) where it is known
    /// ([`is_civilian`](Self::is_civilian)), or at a wheel (not modelled:
    /// never).
    pub fn disguise_gate(&self) -> m2_engine::ai_sense::DisguiseGate {
        m2_engine::ai_sense::DisguiseGate {
            civilian: self.is_civilian(),
            task_object: false,
            aboard: false,
        }
    }

    fn her_sight(&self) -> f32 {
        let held = if self.alert { HELD_SIGHT } else { 1.0 };
        self.ai.vision * self.her_visibility * held
    }

    /// What his reaches for her count by. The 360 multiplies two factors
    /// (0x822E89B0): 1.5 for the one in his slot, and his heat's (the sense
    /// block's +0x24, the mind's +0x804, 0x822D9C10), 1.5 while he has or
    /// just had anyone in it. On to another, his heat's alone; on to her,
    /// here only the first (2.25 in the 360).
    fn her_reach(&self) -> f32 {
        if self.foe_at.is_some() {
            self.heat.factor()
        } else if self.alert {
            HELD_SIGHT
        } else {
            1.0
        }
    }

    /// Whether he hears her at `at`: within his `Hearing` times her
    /// `Audibility`, further in a fight ([`her_reach`](Self::her_reach)),
    /// every way and through walls (0x822E89B0: no ray for hearing).
    fn hears(&self, at: Vec3) -> bool {
        let reach = self.ai.hearing * self.her_audibility * self.her_reach();
        reach > 0.0 && self.character.position.distance(at) < reach
    }

    /// `dt` seconds on, whatever he does now (a fight, a scripted run,
    /// down): his percept of her, who is at `her`, ages unless he hears her
    /// or his record of her is newer. His looks at her in a fight, and
    /// [`look_for_her`](Self::look_for_her), start it again themselves.
    fn sense_her(&mut self, her: Option<Vec3>, dt: f32) {
        self.unsensed += dt;
        if let Some(r) = self.senses.get(HER) {
            self.unsensed = self.unsensed.min(r.since_update);
        }
        if her.is_some_and(|at| self.hears(at)) {
            self.unsensed = 0.0;
        }
    }

    /// `dt` seconds on: an alert soldier's look at her, who is at `her`,
    /// whenever his fight does not look at her itself: on to another
    /// army's man, on a scripted run, on his way to an alarm, swimming. A
    /// mind senses before its goals are looked at, whatever they are
    /// (0x822D9C10 -> 0x822DB5A8). It serves only
    /// [`strongly_aware`](Self::strongly_aware) and changes nothing he
    /// does. Seen in his view cone and as far as his `Vision` times her
    /// `Visibility`, further in a fight ([`her_reach`](Self::her_reach)).
    fn look_for_her(&mut self, physics: &Physics, her: Option<Vec3>, dt: f32) {
        self.aware_look -= dt;
        if self.aware_look > 0.0 || !(self.soldier && self.alert && self.landed) {
            return;
        }
        let Some(at) = her else { return };
        self.aware_look = LOOK_EVERY;
        let reach = self.ai.vision * self.her_visibility * self.her_reach();
        let head = at + Vec3::Y * (SEEN_FROM - crate::combat::TARGET_HEIGHT);
        if self.sees_within(physics, head, reach, false, LineTo::Her) {
            self.unsensed = 0.0;
        }
    }

    /// Whether his percept of her is still strong
    /// ([`m2_engine::ai_sense::STRONG_TIME`]).
    fn strongly_aware(&self) -> bool {
        self.unsensed < m2_engine::ai_sense::STRONG_TIME
    }

    /// How far they see what they look at, metres.
    fn sight(&self) -> f32 {
        self.foe_reach.unwrap_or_else(|| self.her_sight())
    }

    /// Whether he sees `target` from his head: within his
    /// [`sight`](Self::sight), inside his `VisionFOV` (unless `any_way`, as
    /// in a fight, where he keeps turning to her), and nothing static
    /// between, all the way to it (the car she sits in is no static
    /// surface, so it does not hide her).
    /// Whether he saw her at his last look (the port looks every
    /// [`LOOK_EVERY`] s; the 360's fire control leads a target seen within
    /// 0.1 s, which the port's looks can't tell apart: inferred).
    pub fn just_saw(&self) -> bool {
        self.last_seen.is_some() && self.unseen < LOOK_EVERY * 1.5
    }

    /// He senses her this moment.
    #[cfg(test)]
    pub fn senses_her_for_test(&mut self) {
        self.unsensed = 0.0;
    }

    /// He sees her at `at` this moment.
    #[cfg(test)]
    pub fn saw_for_test(&mut self, at: Vec3) {
        self.last_seen = Some(at);
        self.unseen = 0.0;
    }

    pub fn sees(&self, physics: &Physics, target: Vec3, any_way: bool) -> bool {
        self.sees_past(physics, target, any_way, None)
    }

    /// [`sees`](Self::sees) a subject that is vehicle `body`, if one: the
    /// line runs all the way to it, passing through its own body, as the
    /// 360's sight lines leave the subject out (0x822E8DF8 puts its object
    /// in the request). A person's runs to him too, through no vehicle
    /// (static surfaces only).
    pub fn sees_past(
        &self,
        physics: &Physics,
        target: Vec3,
        any_way: bool,
        body: Option<m2_engine::VehicleId>,
    ) -> bool {
        let to = body.map_or(LineTo::Person, LineTo::Vehicle);
        self.sees_within(physics, target, self.sight(), any_way, to)
    }

    /// [`sees`](Self::sees) her at `target`, on foot or at the wheel
    /// ([`LineTo::Her`]).
    fn sees_her(&self, physics: &Physics, target: Vec3, any_way: bool) -> bool {
        self.sees_within(physics, target, self.sight(), any_way, LineTo::Her)
    }

    /// Whether he sees whom he is on to at `target`: her, or while he goes
    /// for another ([`Npc::foe_at`]) that one.
    fn sees_foe(&self, physics: &Physics, target: Vec3, any_way: bool) -> bool {
        if self.foe_at.is_none() {
            self.sees_her(physics, target, any_way)
        } else {
            self.sees_past(physics, target, any_way, self.foe_body)
        }
    }

    /// Whether he sees `line`'s subject at `target`, as far as `reach`
    /// metres.
    fn sees_within(
        &self,
        physics: &Physics,
        target: Vec3,
        reach: f32,
        any_way: bool,
        line: LineTo,
    ) -> bool {
        let eye = self.character.position + Vec3::Y * EYE;
        let to = target - eye;
        let distance = to.length();
        if distance > reach || distance < 1e-3 {
            return false;
        }
        // Closer than that he sees whatever is there, facing it or not
        // (0x822E89B0).
        if !any_way && distance >= m2_engine::ai_sense::NEAR_SIGHT && !self.faces(to) {
            return false;
        }
        let hers = match line {
            LineTo::Vehicle(body) => {
                return physics
                    .cast_ray_vehicle(eye, to / distance, distance, Some(body))
                    .is_none();
            }
            LineTo::Person => None,
            LineTo::Her => self.her_body,
        };
        // All the way to her: the 360's request runs to the subject
        // (0x822E8DF8). Its mask, 0xA008651A (layers 1, 3, 4, 8, 10, 13,
        // 14, 19, 29, 31), has layer 19, which the alpha's leaves are on
        // ([`m2_engine::CollisionShape::leaves`]): foliage stops his sight,
        // as the gunners'. It has no layer 6 or 18: a chain-link fence or a
        // loose prop does not ([`Physics::mind_sight_hit`]). Nor 21:
        // people never stop it (the alpha's people are no colliders).
        physics.mind_sight_hit_past(eye, target, hers).is_none()
    }

    /// Whether what lies `to` from his eyes is within his view, his
    /// `VisionFOV` about the way he faces.
    fn faces(&self, to: Vec3) -> bool {
        let ahead = Vec2::new(self.facing.sin(), self.facing.cos());
        let flat = Vec2::new(to.x, to.z).normalize_or_zero();
        ahead.dot(flat) >= (self.ai.vision_fov * 0.5).to_radians().cos()
    }

    /// What keeps him from looking about at all just now, in words for the
    /// log: the states [`update`](Self::update) returns in before his look.
    fn cannot_look(&self) -> Option<String> {
        if let Some(d) = self.down {
            return Some(format!("he is down ({d:?})"));
        }
        if self.swim.is_some() || self.climbing > 0.0 {
            return Some("he swims or climbs out".into());
        }
        if self.stagger.is_some() {
            return Some("he staggers from a hit".into());
        }
        match self.using {
            Some((job, phase)) if !matches!(phase, UsePhase::Walk(_)) => {
                Some(format!("he is seated using object {}", job.object))
            }
            _ => None,
        }
    }

    /// Why he, a calm person of an army hostile to her, has not noticed her
    /// at `threat` ([`crate::combat`]'s aim point), in words for the log
    /// ([`UnnoticedLog`]). By what [`update`](Self::update) looks by.
    fn why_unnoticed(&self, physics: &Physics, threat: Vec3) -> String {
        if !self.soldier {
            return "he does not fight her now (a disguise, or no fighter)".into();
        }
        if self.ai.flags.pacifist {
            return "he is a pacifist".into();
        }
        if let Some(why) = self.cannot_look() {
            return format!("{why} and does not look about");
        }
        let eye = self.character.position + Vec3::Y * EYE;
        let to = threat + Vec3::Y * (SEEN_FROM - crate::combat::TARGET_HEIGHT) - eye;
        let distance = to.length();
        let hears = self.ai.hearing * self.her_audibility;
        let heard = format!("he hears her within {hears:.1} m");
        if distance > self.sight() {
            return format!("out of his sight's reach, {:.0} m; {heard}", self.sight());
        }
        if distance >= m2_engine::ai_sense::NEAR_SIGHT && !self.faces(to) {
            let ahead = Vec2::new(self.facing.sin(), self.facing.cos());
            let off = ahead.angle_to(Vec2::new(to.x, to.z)).abs().to_degrees();
            return format!(
                "she is {off:.0} degrees off the way he faces, his view is {:.0} across; {heard}",
                self.ai.vision_fov
            );
        }
        match physics.mind_sight_hit(eye, eye + to) {
            Some((t, by)) => {
                let at = eye + to / distance * t;
                let by = by.map_or("something not a static".into(), |k| format!("{k:?}"));
                format!("his sight stops at {by}, {t:.1} m off at {at:.1}; {heard}")
            }
            None => "nothing hides her from him: he should notice at his next look".into(),
        }
    }

    /// The 10 s mark a destination whose check failed leaves in his list
    /// (0x822C7CF0; read by nothing, as in the 360).
    pub fn destination_refused(&mut self, at: Vec3) {
        self.dither.mark_for(at, 10.0);
    }

    /// A patrol's move along its leg to `node` at `speed` ([`Walker`]):
    /// straight at the node, unless his sweep met something, then his
    /// way past it.
    fn walk_leg(
        &mut self,
        physics: &Physics,
        rng: &mut Rng,
        node: Vec3,
        speed: f32,
        dt: f32,
    ) -> Vec3 {
        let at = self.character.position;
        self.walker.probe -= dt;
        if self.walker.probe <= 0.0 {
            let feet = physics.path_ground(at, None).map_or(at, |(g, _)| g);
            let to = (node - at).with_y(0.0);
            let ahead = m2_engine::path_search::lookahead(2.0 * self.character.radius, speed, dt)
                .min(to.length());
            let point = feet + to.normalize_or_zero() * ahead;
            let up = Vec3::Y * (SEARCH_HEIGHT * 0.5 + 0.25);
            let half = Vec3::new(2.0 * self.character.radius, SEARCH_HEIGHT - 0.25, 0.1) * 0.5;
            match physics.sweep_obstacle(feet + up, point + up, half, None) {
                Some(o) if !o.ground => {
                    self.walker.probe = PROBE_BLOCKED;
                    if self.walker.past.is_none() {
                        let past = past_obstacle(&o, feet, node);
                        self.walker.past = Some(past);
                        eprintln!(
                            "patrol-walk: {:08x} met something at {:.1} on its leg; finding a way past it to {past:.1}",
                            self.spawn.unwrap_or(0),
                            o.point
                        );
                    }
                }
                _ => self.walker.probe = PROBE_CLEAR + rng.range(0.0, 1.0),
            }
        }
        match self.walker.past {
            Some(past) if (past - at).with_y(0.0).length() > 0.6 => self.steer_to(past, speed, dt),
            _ => {
                if self.walker.past.take().is_some() {
                    self.route = Route::default();
                }
                (node - at).with_y(0.0).normalize_or_zero() * speed
            }
        }
    }

    /// The velocity his move toward `goal` at `speed` asks for this tick,
    /// as the 360's steer gives it (0x822D19C8): at his way's point ahead
    /// when he has a way ([`Route`]), else straight at the goal; flat;
    /// eased within [`EASE_NEAR`] of it. Asks for a new way when the goal
    /// has moved far enough ([`REPATH_K`]), else moves the way's end onto
    /// it.
    ///
    /// Inferred: that people follow a way by the vehicles' lookahead
    /// ([`m2_engine::path_search::lookahead`], 0x822E2770; the 360 reads
    /// the route's current point, +0x2DC, whose stepping was not read);
    /// that every on-foot move eases (the 360 eases when its caller asks).
    /// Not ported: the "arrived" message within 3 m of the way's end
    /// (nothing here waits on it).
    fn steer_to(&mut self, goal: Vec3, speed: f32, dt: f32) -> Vec3 {
        fight_time::time(fight_time::STEER, || self.steer_to_untimed(goal, speed, dt))
    }

    fn steer_to_untimed(&mut self, goal: Vec3, speed: f32, dt: f32) -> Vec3 {
        let at = self.character.position;
        let flat = |v: Vec3| v.with_y(0.0);
        let d2 = flat(goal - at).length_squared();
        match self.route.goal {
            Some(last) if flat(goal - last).length_squared() <= REPATH_K * d2 + REPATH_ADD => {
                if flat(goal - last).length_squared() > NUDGE {
                    if let Some(end) = self.route.way.as_mut().and_then(|w| w.points.last_mut()) {
                        *end = goal;
                    }
                    self.route.goal = Some(goal);
                }
            }
            _ => {
                self.route = Route {
                    goal: Some(goal),
                    way: None,
                    asked: true,
                    pending: None,
                };
            }
        }
        let point = match &self.route.way {
            Some(w) if w.points.len() >= 2 => {
                let ahead =
                    m2_engine::path_search::lookahead(2.0 * self.character.radius, speed, dt);
                w.ahead_of(at, ahead)
            }
            _ => goal,
        };
        let to = flat(point - at);
        let d = to.length();
        let mut s = speed;
        if d < EASE_NEAR {
            s *= 1.0 - 0.1 / (d + 0.1);
        }
        if s > 0.0001 && s < SLOWEST {
            s = SLOWEST;
        }
        to * (s / (d + 0.01))
    }

    /// The step's caller after a move given up with no path held
    /// (0x822B34A8): he stops dead, and his destination goes so that the
    /// behaviour picks again.
    fn give_up_move(&mut self) {
        self.character.velocity.x = 0.0;
        self.character.velocity.z = 0.0;
        self.ground = Vec2::ZERO;
        self.step = None;
        self.route = Route::default();
        self.cover_spot = None;
    }

    /// The velocity following her asks for this tick ([`Brain::Follow`]):
    /// at a run to within `near` metres of her. Not off a ledge after her
    /// (the VIP on ChiCon001's roof died of it): they stop where the
    /// ground a step ahead falls away (invented).
    fn follow_step(&self, physics: &Physics, near: f32) -> Vec3 {
        let at = self.character.position;
        let flat = (self.follow_to - at).with_y(0.0);
        let ahead = at + flat.normalize_or_zero() * 1.0 + Vec3::Y;
        let drop = physics.cast_ray(ahead, -Vec3::Y, LEDGE + 1.0).is_none();
        if flat.length() > near && !drop {
            flat.normalize() * self.push(HUMAN_RUN)
        } else {
            Vec3::ZERO
        }
    }

    /// A soldier's tick in a fight with the player at `threat`. While he
    /// sees her within his gun's `FireRange` he turns to her, aims and
    /// fires in its bursts (no nearer than its `MinFireRange`), and
    /// every few seconds steps aside or (as `Offensive` has it) closer;
    /// otherwise he runs to where he last saw her (`PursueSpeed`). False
    /// when the fight is off: she is out of his sight's reach, or he has
    /// hunted too long without seeing her, or he is a `Pacifist`.
    fn fight(&mut self, physics: &Physics, threat: Vec3, rng: &mut Rng, dt: f32) -> bool {
        let clips = self.clips;
        let at = self.character.position;
        let to = threat - at;
        let distance = to.with_y(0.0).length();
        if self.ai.flags.pacifist || distance > self.sight() * 1.25 {
            return false;
        }
        self.look -= dt;
        if self.look <= 0.0 || self.last_seen.is_none() {
            self.look = LOOK_EVERY;
            if self.foe_at.is_none() {
                self.aware_look = LOOK_EVERY * 1.5;
            }
            if self.sees_foe(physics, threat, true) {
                self.spotted |= self.unseen > LOOK_EVERY * 1.5 || self.last_seen.is_none();
                self.last_seen = Some(threat);
                self.unseen = 0.0;
                if self.foe_at.is_none() {
                    self.unsensed = 0.0;
                }
            }
        }
        let seen = self.unseen < LOOK_EVERY * 1.5 && self.last_seen.is_some();
        if seen {
            self.remember = 0.0;
        }
        // Once a second: unseen where he last saw her, a ray from his chest
        // to there; what it meets past the half way, within reach of that
        // end, he may shoot (0x822C95D8).
        self.lof -= dt;
        if self.lof <= 0.0 {
            self.lof = LOF_EVERY;
            self.blocker = match self.last_seen.filter(|_| !seen) {
                Some(end) => {
                    let from = self.chest();
                    let to = end - from;
                    let length = to.length();
                    physics
                        .cast_ray_sight_keyed(from, to, length)
                        .and_then(|(t, _, key)| Some((t, key?)))
                        .filter(|&(t, _)| t > length - t)
                        .map(|(t, key)| (from + to.normalize_or_zero() * t, key))
                        .filter(|&(at, _)| at.distance(end) <= LOF_NEAR)
                        .map(|(at, key)| {
                            self.remember = LOF_REMEMBER;
                            let cleared = self.blocker.is_some_and(|b| b.key == key && b.cleared);
                            Blocker { at, key, cleared }
                        })
                }
                None => None,
            };
        }
        self.unseen += dt;
        // Heard or hit without seeing her: he goes to the noise.
        let goal = self.last_seen.unwrap_or(threat);
        if self.unseen > GIVE_UP {
            return false;
        }
        // Only from her: [`Self::foe_at`] is another he goes for.
        let stays = self.keeps_place && self.foe_at.is_none();
        let smart = self.smart;
        let mut wanted = Vec3::ZERO;
        // Smarter: hit, he runs for cover and stays down a while.
        if smart.enabled && smart.cover && std::mem::take(&mut self.hit) && self.cover.is_none() {
            self.cover = self
                .find_cover(physics, threat)
                .map(|spot| (spot, smart.cover_time));
        }
        let mut hiding = false;
        let sprint = self.push(self.ai.sprint_speed);
        if let Some((spot, left)) = &mut self.cover {
            let flat = (*spot - at).with_y(0.0);
            if flat.length() > 0.6 {
                wanted = flat.normalize() * sprint;
            } else {
                *left -= dt;
            }
            hiding = true;
            if *left <= 0.0 {
                self.cover = None;
            }
        }
        // Beyond his guns' reach of her, the 360's fighting mind takes
        // cover rather than attacking (0x822D8890): a spot asked of the
        // cover service ([`CoverSearch`]), gone to at his `CombatSpeed`
        // (`HumanTakeCover`, 0x822B3970), held facing her. Within reach
        // again, the attack.
        let beyond = distance > self.fire_hint().range;
        if !beyond && self.mover.is_none() {
            // Back within reach from taking cover: the combat mover starts
            // afresh and asks for its own spots.
            self.cover_spot = None;
        }
        // The cover ask (0x822C43B8, as `HumanTakeCover`'s entry state
        // makes it): none out, none held, and 5 s since the last answer
        // ([`m2_engine::ai_mover::ASK_AGAIN`]).
        self.cover_retry -= dt;
        if beyond
            && self.armed()
            && !hiding
            && self.cover_spot.is_none()
            && self.cover_ask.is_none()
            && self.cover_retry <= 0.0
        {
            self.cover_ask = Some(threat);
            self.cover_retry = m2_engine::ai_mover::ASK_AGAIN;
        }
        let to_cover = self.push(self.ai.combat_speed);
        // `HumanTakeCover` (0x822B3A70): there within the attack step's
        // 0.1 squared of the spot (0x822CB340); it fails once the mover has
        // been stuck for more than [`COVER_STUCK`] s. Inferred: stuck is
        // coming no nearer the spot by [`COVER_PROGRESS`] (the mover's
        // own stuck mode, 0xC, is not ported); the next ask waits its 5 s.
        let covered = match self.cover_spot.filter(|_| beyond && !hiding) {
            Some(spot) => {
                let d = (spot - at).with_y(0.0).length();
                if d > MOVER_THERE {
                    wanted = self.steer_to(spot, to_cover, dt);
                    if d < self.cover_best - COVER_PROGRESS {
                        self.cover_best = d;
                        self.cover_stuck = 0.0;
                    } else {
                        self.cover_stuck += dt;
                    }
                } else {
                    self.cover_stuck = 0.0;
                }
                if self.cover_stuck > COVER_STUCK {
                    eprintln!(
                        "people: {:08x} gives up on a cover spot {d:.1} m off, stuck {:.1} s",
                        self.spawn.unwrap_or(u32::MAX),
                        self.cover_stuck
                    );
                    self.cover_spot = None;
                    self.cover_best = f32::INFINITY;
                    self.cover_stuck = 0.0;
                    wanted = Vec3::ZERO;
                    false
                } else {
                    true
                }
            }
            None => {
                self.cover_best = f32::INFINITY;
                self.cover_stuck = 0.0;
                false
            }
        };
        // Heard or hit, never seen: the 360's `HumanInvestigate`
        // ([`m2_engine::ai_investigate`]): he turns to the noise, looks
        // about, walks to it at most 10 s (no further than 0.6 of his
        // anchor), calls out, and is done. Inferred: that a soldier who
        // hears her without a sighting investigates (the request's poster
        // is not traced), and that every soldier's area point is set (an
        // unanchored one walks the 10 s).
        if self.last_seen.is_some() {
            self.investigate = None;
        }
        let investigating = self.last_seen.is_none() && !hiding && !covered;
        if investigating {
            let inv = self
                .investigate
                .get_or_insert_with(|| Investigate::start(true));
            let mut off = (to.x.atan2(to.z) - self.facing).rem_euclid(std::f32::consts::TAU);
            if off > std::f32::consts::PI {
                off = std::f32::consts::TAU - off;
            }
            let anchor = self.anchor.filter(Anchor::holds);
            let sense = InvestigateSense {
                dt,
                off,
                has_area: true,
                beyond_share: anchor.is_some_and(|a| {
                    (at - a.at).with_y(0.0).length()
                        > a.radius * m2_engine::ai_investigate::AREA_SHARE
                }),
                target: threat,
            };
            match inv.step(&sense) {
                InvestigateDo::Stand => {}
                InvestigateDo::Look => {
                    eprintln!("people: {:08x} looks about", self.spawn.unwrap_or(u32::MAX));
                }
                // Kept from walking there, he is done when the walk's time is.
                InvestigateDo::Walk(_) if stays => {}
                InvestigateDo::Walk(to) => {
                    wanted = self.steer_to(to, self.push(1.0), dt);
                }
                InvestigateDo::Done { callout } => {
                    eprintln!(
                        "people: {:08x} done investigating{}",
                        self.spawn.unwrap_or(u32::MAX),
                        if callout { " (calls out)" } else { "" }
                    );
                    self.investigate = None;
                    return false;
                }
            }
        }
        if hiding || covered || investigating || stays {
            self.mover = None;
            self.step = None;
            self.rig.crouched = false;
            self.rig.prone = false;
        } else {
            // The 360's combat mover (`HumanCombat`'s move block,
            // [`m2_engine::ai_mover`]): it decides to stand, crouch or lie
            // and fight, side-steps now and then, and without a shot for
            // 2 s walks to where he last knew her to be, at his
            // `PursueSpeed`, inside his area only. The attack step moves
            // him to its destination at its speed (0x822B3130).
            let mover = self
                .mover
                .get_or_insert_with(|| Mover::start(at, self.ai.combat_speed));
            let side_axis = to.with_y(0.0).normalize_or(Vec3::Z);
            let probing = mover.probing();
            let sides = probing.then(|| {
                // Inferred: a ray from his chest for each of the 360's two
                // swept probes (0x8215A770).
                let from = self.chest();
                [Side::Left, Side::Right].map(|side| {
                    let way = side_point(at, side_axis, side) - at;
                    physics
                        .cast_ray(from, way.normalize_or_zero(), PROBE)
                        .is_none()
                })
            });
            let armed = self.armed();
            let sense = Sense {
                dt,
                at,
                target: Some(goal),
                ground_distance: (goal - at).with_y(0.0).length(),
                has_shot: seen && distance <= self.fire_hint().range,
                out_of_area: self.anchor.is_some_and(|a| a.outside(goal)),
                busy: self.striking > 0.0,
                one_shot: self.step.is_some() || self.cover_clip > 0.0,
                // Not traced: the area's flags (+0xC bits 3, 4) and mind
                // +0x70F bit 3 taken as clear. The crouched, lying and
                // cover clips are the rifle's: with no weapon he stands
                // (invented: what the 360 has him do is not traced).
                may_crouch: armed,
                may_lie: armed,
                held: false,
                combat_speed: self.ai.combat_speed,
                pursue_speed: self.ai.pursue_speed,
                sides,
                spot: self.cover_spot.filter(|_| armed).map(|at| Spot {
                    at,
                    animation: self.cover_kind,
                    clips: self.cover_clips,
                }),
                // The cover service answers every ask before his next tick
                // (`serve_cover`); one still out (none served it) counts
                // as answered with none.
                asking: {
                    self.cover_ask = None;
                    false
                },
                // Inferred: every armed soldier may ask (mind +0x7F0 bit 4).
                may_cover: armed,
                firing: self.fire_cycle.burst > 0.0,
                // `grenades` is true where no `Ai` record was read, so it
                // is no word that the data hands him any: someone with no
                // gun or launcher throws none (a template handed grenades
                // alone would be wronged by this).
                has_grenade: armed && self.ai.grenades && !self.ai.flags.no_grenades,
                grenade_pause_out: self.grenade_pause <= 0.0,
            };
            let mut roll = || rng.range(0.0, 1.0);
            let Some(mover) = self.mover.as_mut() else {
                unreachable!("set above")
            };
            let out = mover.tick(&sense, &mut roll);
            let (mut dest, speed) = (mover.dest, mover.speed);
            let standing = matches!(mover.state(), MoverState::Stand | MoverState::Crouch);
            // Fighting crouched, his body plays the crouched stance's aim
            // movement and sweeps ([`crate::scene::Rig::crouched`]).
            self.rig.crouched = mover.state() == MoverState::Crouch;
            // Lying, the `Prone` idle loop ([`FightClips::PRONE`]); going
            // down and getting up, the state table's transitions, played
            // once, standing still ([`FightClips::PRONE_DOWN`]).
            let lying = mover.state() == MoverState::Lie && clips.prone.is_some();
            if lying != self.rig.prone {
                let change = if lying {
                    clips.prone_down
                } else {
                    clips.prone_up
                };
                if let Some(clip) = change {
                    self.rig.animator.set_upper(None);
                    self.rig
                        .animator
                        .replay_action(clip, m2_engine::blend::action::UNNAMED);
                    self.striking = self.rig.clips[clip].info.duration;
                    self.rig.aim = None;
                    // Going down is driven (`Upright` `ProneTransition`,
                    // `gravity`); getting up is not (the `Prone`
                    // `UprightTransition` row leaves it unset). From
                    // samples, the state table.
                    self.driven = lying.then_some((self.character.position, clip));
                }
            }
            self.rig.prone = lying;
            if out.callout {
                self.closing_in_said = true;
                eprintln!(
                    "people: {:08x} closes in ({:08x})",
                    self.spawn.unwrap_or(u32::MAX),
                    m2_engine::ai_mover::CALLOUT
                );
            }
            if out.ask_cover {
                self.cover_ask = Some(threat);
            }
            if let Some(seconds) = out.drop_spot
                && let Some(spot) = self.cover_spot.take()
            {
                self.dither.mark_for(spot, seconds);
                self.cover_claim = None;
            }
            if let Some(pause) = out.grenade_pause {
                self.grenade_pause = pause;
                self.grenade_pause_set = Some(pause);
            }
            self.cover_clip = (self.cover_clip - dt).max(0.0);
            if let Some(action) = out.play {
                // A cover action of the spot's (or a Popup spot's
                // `ExitCover`): its clip once, a one-shot while it runs
                // (0x822C04A0 lists every one). The way in sets the cover
                // stance its `ExitCover` is in.
                use m2_engine::ai_mover as m;
                self.cover_stance = match action {
                    m::ENTER_COVER_LEFT | m::ENTER_COVER_LEFT_IN_PLACE => CoverStance::Left,
                    m::ENTER_COVER_RIGHT | m::ENTER_COVER_RIGHT_IN_PLACE => CoverStance::Right,
                    m::ENTER_COVER_KNEEL => CoverStance::Kneel,
                    _ => self.cover_stance,
                };
                let played = clips.cover_clip(action, self.cover_stance).map(|c| {
                    self.rig.animator.set_upper(None);
                    self.rig
                        .animator
                        .replay_action(c, m2_engine::blend::action::UNNAMED);
                    self.rig.clips[c].info.duration
                });
                eprintln!(
                    "people: {:08x} cover action {action:08x} ({})",
                    self.spawn.unwrap_or(u32::MAX),
                    played.map_or("no clip".to_owned(), |d| format!("clip {d:.2} s"))
                );
                self.cover_clip = played.unwrap_or(0.0);
            }
            if let Some(at) = out.throw {
                eprintln!(
                    "people: {:08x} throws a grenade {:.0} m",
                    self.spawn.unwrap_or(u32::MAX),
                    (at - self.character.position).with_y(0.0).length()
                );
                self.throws = Some(at);
            }
            if let Some(side) = out.side_step {
                // The side-step's action (`Upright` `SidestepLeft` or
                // `SidestepRight`, [`FightClips::side_steps`]): its clip
                // plays once, and while it does he is in a one-shot
                // (0x822C04A0). His people's clips have their root motion
                // taken off, so the step's way is walked over the clip's
                // length: the probe's 2 m (inferred: the clip's own reach
                // is not read). With no clip, the walk alone at his
                // `CombatSpeed` (invented).
                let target = side_point(at, side_axis, side);
                let index = match side {
                    Side::Left => 0,
                    Side::Right => 1,
                };
                let clip = clips.side_steps[index].map(|c| {
                    self.rig.animator.set_upper(None);
                    self.rig
                        .animator
                        .replay_action(c, m2_engine::blend::action::UNNAMED);
                    self.rig.clips[c].info.duration
                });
                eprintln!(
                    "people: {:08x} side-steps {side:?} ({})",
                    self.spawn.unwrap_or(u32::MAX),
                    clip.map_or("no clip: walked".to_owned(), |d| format!("clip {d:.2} s"))
                );
                let time = clip
                    .filter(|&d| d > 0.1)
                    .unwrap_or_else(|| PROBE / self.push(self.ai.combat_speed).max(0.1) + 0.5);
                self.step = Some((target, time));
                self.step_speed = clip.map(|_| PROBE / time);
            }
            if smart.enabled && smart.flank && standing && seen && dest.distance(at) < 1e-3 {
                // Smarter (the alpha's own): his own side of her, by his
                // spawn: five ways round, 0 and +-40, +-80 degrees.
                let lane = self.spawn.unwrap_or(0).wrapping_mul(2_654_435_761) % 5;
                let angle = (lane as f32 - 2.0) * 40f32.to_radians();
                let post = threat.with_y(at.y)
                    + Quat::from_rotation_y(angle) * -side_axis * smart.flank_distance;
                if (post - at).with_y(0.0).length() > 1.0 {
                    dest = post;
                }
            }
            if let Some((target, left)) = &mut self.step {
                *left -= dt;
                let target = *target;
                if *left <= 0.0 || (target - at).with_y(0.0).length() < 0.3 {
                    self.step = None;
                } else {
                    let speed = self
                        .step_speed
                        .unwrap_or_else(|| self.push(self.ai.combat_speed));
                    wanted = self.steer_to(target, speed, dt);
                }
            } else if (dest - at).with_y(0.0).length() > MOVER_THERE {
                wanted = self.steer_to(dest, self.push(speed), dt);
            }
        }
        // Within reach of her, with nothing between: the 360's
        // close-quarters cycle (0x822B2D30, [`m2_engine::ai_close`]) moves
        // him instead, and strikes.
        let reach = 2.0 * self.character.radius + m2_engine::ai_close::REACH;
        if seen && !hiding && distance < reach && self.striking <= 0.0 {
            self.step = None;
            let toward = to.with_y(0.0).normalize_or_zero();
            match self.close.think(distance, self.ai.combat_speed, dt) {
                m2_engine::ai_close::Close::Move(k) => {
                    wanted = toward * self.push(k.abs()) * k.signum();
                }
                m2_engine::ai_close::Close::Stand => wanted = Vec3::ZERO,
                m2_engine::ai_close::Close::Strike => {
                    wanted = Vec3::ZERO;
                    // The blow lands at his clip's bash event; without
                    // the clip, at once.
                    match clips.bash {
                        Some((clip, _)) => {
                            self.rig.animator.set_upper(None);
                            self.rig
                                .animator
                                .replay_action(clip, m2_engine::blend::action::UNNAMED);
                            self.striking = self.rig.clips[clip].info.duration;
                            self.bash_pending = true;
                            self.rig.posted.clear();
                        }
                        None => self.melee = true,
                    }
                    eprintln!(
                        "people: {:08x} strikes at {distance:.1} m",
                        self.spawn.unwrap_or(u32::MAX)
                    );
                }
            }
        } else if distance >= reach {
            self.close = Default::default();
        }
        // His clips' events, read by name as the 360's melee check does.
        let posted = std::mem::take(&mut self.rig.posted);
        if self.bash_pending
            && posted.iter().any(|p| {
                p.eq_ignore_ascii_case("meleebash") || p.eq_ignore_ascii_case("MeleeBashLow")
            })
        {
            self.bash_pending = false;
            self.melee = true;
            eprintln!(
                "event: meleebash, {:08x}'s blow lands",
                self.spawn.unwrap_or(u32::MAX)
            );
        }
        // Running for cover from a hit he still does ([`SmarterAi`]).
        if stays && !hiding {
            wanted = match self.brain {
                Brain::Follow { near } => self.follow_step(physics, near),
                _ => Vec3::ZERO,
            };
        }
        if self.striking > 0.0 {
            self.striking -= dt;
            wanted = Vec3::ZERO;
            if self.striking <= 0.0 {
                self.bash_pending = false;
            }
        }
        fight_time::time(fight_time::MOVE, || self.move_dry(physics, wanted, dt));
        let moved = Vec2::new(self.character.velocity.x, self.character.velocity.z).length();
        fight_time::ticked(self.pushed > 0.3);
        // Swinging back and forth in the fight: as the 360's `HumanCombat`
        // path step does (0x822B3130), only a step to a destination that
        // made no progress counts its swings (0x822CB340, 0x822BF4D8);
        // past 8 he gives the move up, marks where he stands bad for a
        // minute, stops, and picks again ([`m2_engine::ai_dither`]).
        // Inferred: "no progress" is the stall below (pushing and not
        // moving), and his step, way round and cover spot are the
        // destination given up. The spots marked are kept but read by
        // nothing, as in the 360 (no chooser passes them over).
        let stuck = self.pushed > 0.3 && moved < 0.2;
        let way = if stuck {
            Vec2::new(wanted.x, wanted.z)
        } else {
            Vec2::ZERO
        };
        let gave_up = fight_time::time(fight_time::GIVE_UP, || self.dither.step(way, dt));
        if gave_up {
            // What he was doing, for finding which pick keeps coming back.
            let doing = if hiding {
                "hiding"
            } else if covered {
                "to cover"
            } else if self.step.is_some() {
                "side-stepping"
            } else if seen && distance < reach {
                "close in"
            } else {
                "chasing"
            };
            let way = self.route.way.as_ref().map(|w| {
                let length: f32 = w.points.windows(2).map(|p| p[0].distance(p[1])).sum();
                format!("{} points, {length:.1} m", w.points.len())
            });
            eprintln!(
                "people: {:08x} dithers at {:.1}: gives the move up ({doing}, cover spot {:.1?}, \
                 her {distance:.1} m off, seen {seen}; making for {:.1?}, way {}, search under way \
                 {}, asked {:.1}, moved {moved:.2} m/s, stalled {})",
                self.spawn.unwrap_or(u32::MAX),
                self.character.position,
                self.cover_spot,
                self.route.goal,
                way.as_deref().unwrap_or("none"),
                self.route.pending.is_some(),
                wanted,
                self.stalled
            );
            self.dither.mark(self.character.position);
            self.give_up_move();
        }
        let seen = seen && !hiding;
        let face = if seen || wanted == Vec3::ZERO {
            // Straight above or below him (a floor up), which way she is
            // is noise: he keeps facing as he was.
            if distance < 0.5 {
                self.facing
            } else {
                to.x.atan2(to.z)
            }
        } else {
            wanted.x.atan2(wanted.z)
        };
        let off = self.turn_to(face, dt);
        // The 360's locomotion node picks the gait from his speed
        // ([`loco_gait`](crate::scene::loco_gait)).
        let gait = crate::scene::loco_gait(self.motion.paces, moved);
        // He aims only at her before him: the aim turns his whole drawn body
        // onto her, and with her behind him that turn wrapped between
        // +180 and -180 degrees tick by tick, so soldiers she drove round
        // stood flipping about (playtest 8, his clip at 14:00). Behind him,
        // he turns round with the rifle ready first.
        // Empty-handed, he has nothing to aim.
        let ahead = seen && off < AIM_ARC && self.armed();
        let carry = if ahead { Carry::Aim } else { Carry::Ready };
        // Aiming, his legs go forwards or backwards by the way he moves
        // from the way he faces, as the 360's locomotion node picks
        // (0x828071A8: still at or under 0.1 m/s, its squared speed
        // against 0.01 at 0x82052394).
        let heading = (moved > m2_engine::blend::STILL).then(|| {
            let v = self.character.velocity;
            v.x.atan2(v.z)
        });
        // The node picks forwards or backwards whether he aims or not
        // (0x828071A8): unaimed, backwards plays its backward gait whole
        // ([`crate::scene::Rig::hold_rifle`]).
        self.rig.aim_walk = self.rig.aim_walk.step(heading.map(|h| h - self.facing));
        // Standing in a fight, his feet stay put while his body turns,
        // until they are past 60 degrees from it or the way he wants to
        // face (at her) is: then he shuffles round, aiming
        // ([`m2_engine::on_foot::Shuffle`]). Her past 60 degrees from his
        // body, he would hold the rifle ready ([`AIM_ARC`]); the shuffle
        // that starts at once takes him round aimed (inferred: the 360's
        // AI holding its aim state, +0x15EC, at its target throughout).
        // Crouched, the crouched node's own shuffles
        // ([`FightClips::CROUCH_SHUFFLES`]), where he has both.
        let shuffle_clips = match clips.crouch_shuffles {
            [Some(l), Some(r)] if self.rig.crouched => [Some(l), Some(r)],
            _ if self.rig.crouched => [None; 2],
            _ => clips.aim_shuffles,
        };
        let shuffles = if self.armed() && self.rig.sweep_clips().is_some() {
            shuffle_clips.map(|c| c.map(|c| (c, self.rig.clips[c].info.duration)))
        } else {
            [None; 2]
        };
        let shuffling = self.step_feet(
            self.striking <= 0.0 && gait == Gait::Idle,
            // Aimed while she is seen (the AI's aim state held at her,
            // as above); unseen, the turn round not aimed.
            seen,
            face,
            shuffles,
            dt,
        );
        // The stance the combat mover asks of his body (its +0x90: the
        // `crouch` and `GoProne` messages, 0x822C8530): standing still in
        // it, its stance's idle (the human state table's `Crouched` and
        // `Prone` `Idle`). Moving, upright (inferred: the crouched and
        // prone moves are not wired).
        // `Crouched` `Idle` is the locomotion's (its handle `None`, the
        // crouched locomotion mask db9c23dc, not ported), so crouching
        // shows only where a table gives it a clip. Prone, firing, its
        // `FireWeapon` loop. Holding cover (at the spot, or down at a
        // Popup spot) between its clips, the cover stance's `Idle`.
        let holding_cover = self.cover_clip <= 0.0
            && self.mover.is_some_and(|m| {
                m.state() == MoverState::AtSpot
                    || (m.state() == MoverState::Popup && m.stance == MoverStance::Crouch)
            });
        let cover_idle = if self.mover.is_some_and(|m| m.state() == MoverState::Popup) {
            clips.cover_idles[2]
        } else {
            clips.cover_idles[match self.cover_stance {
                CoverStance::Left => 0,
                CoverStance::Right => 1,
                CoverStance::Kneel => 2,
            }]
        };
        let crouched = self.mover.is_some_and(|m| m.stance == MoverStance::Crouch)
            && !holding_cover
            && shuffling.is_none();
        let crouch_base = if gait == Gait::Idle {
            clips.crouch[0]
        } else {
            clips.crouch[1]
        };
        let low = match self.mover.map(|m| m.stance) {
            _ if holding_cover && cover_idle.is_some() => cover_idle,
            Some(MoverStance::Crouch) => None,
            Some(MoverStance::Low) if self.fire_cycle.burst > 0.0 => {
                clips.prone_fire.or(clips.stances[1])
            }
            Some(MoverStance::Low) => clips.stances[1],
            _ => None,
        }
        .filter(|_| gait == Gait::Idle && shuffling.is_none());
        if self.striking > 0.0 {
            // A blow or a stance change playing out.
        } else if let Some(clip) = clips.prone.filter(|_| self.rig.prone) {
            // Lying, the one loop: no shuffle, no aim turned over it;
            // firing a burst, `Prone` `FireWeapon`'s loop
            // ([`FightClips::PRONE_FIRE`]).
            let clip = clips
                .prone_fire
                .filter(|_| self.fire_cycle.burst > 0.0)
                .unwrap_or(clip);
            self.rig.gait = Gait::Idle;
            self.rig.play_gait(clip);
            self.rig.aim = None;
        } else {
            match (shuffling, low) {
                // Crouched: the stance's locomotion, its `FireWeapon` over
                // the upper body while a burst is on.
                _ if crouched && crouch_base.is_some() => {
                    if let Some(c) = crouch_base {
                        self.rig.gait = gait;
                        self.rig.play_gait(c);
                    }
                    let fire = clips.crouch[2].filter(|_| self.fire_cycle.burst > 0.0);
                    let upper = fire.zip(self.rig.layers.clone());
                    self.rig.animator.set_upper(upper);
                }
                (_, Some(c)) => {
                    self.rig.animator.set_upper(None);
                    self.rig.gait = gait;
                    self.rig.play_gait(c);
                }
                (Some((c, fresh, _)), None) => self.rig.shuffle_legs(c, fresh, &clips),
                (None, None) => self.hold(gait, &clips, carry),
            }
        }
        // A turn round not aimed is the clip alone, no aim over it.
        let aimed_shuffle = shuffling.is_some() && self.shuffle.is_some_and(|s| s.hold);
        if (ahead || aimed_shuffle) && self.striking <= 0.0 && !self.rig.prone {
            self.rig.aim_along(self.feet(), Some(threat - self.chest()));
        }
        // For play checks: a gait undone before its blend was through
        // (A-B-A), with what the gait was picked from.
        let bounces = self.rig.animator.take_bounces();
        if bounces > 0 && BOUNCE_LOGS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 60 {
            let v = self.character.velocity;
            eprintln!(
                "anim bounce: fighter at [{:.1}, {:.1}, {:.1}] x{bounces}: gait {gait:?} at {moved:.3} m/s, velocity [{:.3}, {:.3}, {:.3}], wanted [{:.2}, {:.2}], ahead {ahead} ({off:.2} rad off), aim walk {:?}, clip {:?}",
                self.character.position.x,
                self.character.position.y,
                self.character.position.z,
                v.x,
                v.y,
                v.z,
                wanted.x,
                wanted.z,
                self.rig.aim_walk,
                self.rig.animator.current().map(|(c, _)| c),
            );
        }
        self.cooldown -= dt;
        self.launcher_wait -= dt;
        self.fire_cycle.tick(dt);
        let control = self.control_hint();
        self.choose_weapon(distance, rng, dt);
        // His launcher, when he has it up, within its range, once its
        // pause since the last is out.
        if let Some(l) = self.launcher.filter(|_| self.weapon == Some(1)) {
            if seen
                && off < self.fire_arc()
                && self.launcher_wait <= 0.0
                && distance < l.hint.range
                && distance >= l.hint.min_range
            {
                self.launches = true;
                self.since_shot = 0.0;
                // Its hint's pause at that distance, doubled out of her
                // view (0x822F0098), no less than [`LAUNCHER_GAP`].
                let (_, mut pause) = FireHint::cycle(Some(&l.hint), to.length());
                if !self.in_view {
                    pause *= 2.0;
                }
                self.launcher_wait = pause.max(LAUNCHER_GAP);
            }
        } else if let Some(b) = self
            .blocker
            .filter(|b| b.cleared && !seen && self.gun.is_some())
        {
            // A blocker cleared as worth it: he shoots it, with his gun's
            // rhythm, as at her.
            if self.cooldown <= 0.0 {
                self.fires = true;
                self.fire_at = Some(b.at);
                self.since_shot = 0.0;
                self.cooldown = self.burst_gap();
            }
        } else if self.last_seen.is_some()
            && self.unseen < LOST_PERSON
            && self.weapon == Some(0)
            && self.cooldown <= 0.0
            && off < self.fire_arc()
            && reaches(control.as_ref(), distance)
        {
            // His fire control's cycle (0x822C95D8, 0x822F0098): a burst
            // and a pause by the 3D distance, the pause doubled while she
            // doesn't have him in view; the trigger held through the burst,
            // his gun firing at its own rate.
            let pulls = !matches!(
                self.fire_cycle
                    .trigger(control.as_ref(), to.length(), self.in_view, false),
                Trigger::Off
            );
            if pulls && self.cooldown <= 0.0 {
                // Unseen a moment (under [`LOST_PERSON`]): at where he
                // last saw her, as the 360's aim point stays there.
                if !seen {
                    self.fire_at = self.last_seen;
                }
                self.fires = true;
                self.since_shot = 0.0;
                self.cooldown = self.burst_gap();
            }
        }
        // His number stands in for the game's entity handle (invented).
        let rate = if self.striking > 0.0 {
            1.0
        } else if let Some((_, _, play)) = shuffling {
            play
        } else {
            self.rig.play_rate(gait, moved, self.shooter)
        };
        self.rig.advance_at(dt, rate);
        true
    }

    /// Seconds between the rounds of a burst: his gun's `RateOfFire`,
    /// else the "Assault Rifle"'s ([`BURST_GAP`]).
    fn burst_gap(&self) -> f32 {
        self.gun
            .filter(|g| g.rate_of_fire > 0.0)
            .map_or(BURST_GAP, |g| 60.0 / g.rate_of_fire)
    }

    /// What his gun and his launcher are worth against his target
    /// `distance` metres off ([`m2_engine::ai_target::weapon_worth`]):
    /// one he lacks, nothing (0x822EF4C0 goes over those he carries).
    pub fn weapon_worths(&self, distance: f32) -> [f32; 2] {
        use m2_engine::ai_target::weapon_worth;
        let to = self.target_hint;
        let hint = self.fire_hint();
        let gun = self.gun.map_or(0.0, |g| {
            weapon_worth(
                g.damage * g.pellets.max(1) as f32 * self.target_takes[0],
                g.rate_of_fire,
                &hint,
                to,
                distance,
                self.weapon == Some(0),
            )
        });
        let launcher = self.launcher.map_or(0.0, |l| {
            let blast = l.ammo.blast.map_or(0.0, |b| b.damage);
            let damage = l.ammo.damage.max(blast) * self.target_takes[1];
            weapon_worth(
                damage,
                l.rate_of_fire,
                &l.hint,
                to,
                distance,
                self.weapon == Some(1),
            )
        });
        [gun, launcher]
    }

    /// Debug (`--homing-check`): he holds launcher `l` up, goes for no
    /// other army's soldier, and asks to fire it (his shot then waits for
    /// its lock, [`crate::combat`]'s `npc_seek`).
    pub fn hold_launcher(&mut self, l: m2_engine::weapons::NpcLauncher) {
        self.launcher = Some(l);
        self.weapon = Some(1);
        self.weapon_wait = 1.0e6;
        self.foe_at = None;
        self.launches = true;
    }

    /// He chooses the weapon he has up against his target `distance`
    /// metres off, at random by their worths
    /// ([`m2_engine::ai_target::pick_weapon`]): again each
    /// [`WEAPON_EVERY`](m2_engine::ai_target::WEAPON_EVERY) seconds, and
    /// [`NO_WEAPON_WAIT`](m2_engine::ai_target::NO_WEAPON_WAIT) after a
    /// change (0x822BE240, 0x822EF4C0). With none up he chooses each time.
    fn choose_weapon(&mut self, distance: f32, rng: &mut Rng, dt: f32) {
        use m2_engine::ai_target::{NO_WEAPON_WAIT, WEAPON_EVERY, pick_weapon};
        self.weapon_wait -= dt;
        if self.weapon_wait > 0.0 && self.weapon.is_some() {
            return;
        }
        self.weapon_wait = WEAPON_EVERY;
        let pick = pick_weapon(&self.weapon_worths(distance), rng.range(0.0, 1.0));
        if pick != self.weapon {
            self.weapon = pick;
            self.weapon_wait = NO_WEAPON_WAIT;
        }
    }

    /// Whether their template hands them a gun or a launcher.
    pub fn armed(&self) -> bool {
        self.gun.is_some() || self.launcher.is_some()
    }

    /// Holds what they carry at `gait` ([`crate::scene::Rig::hold_rifle`]);
    /// with nothing to carry, the gait alone, their hands empty.
    fn hold(&mut self, gait: Gait, clips: &FightClips, carry: Carry) {
        if self.armed() {
            self.rig.hold_rifle(gait, clips, carry);
            return;
        }
        self.rig.shuffling = false;
        self.rig.aim_legs = false;
        self.rig.two_handed = false;
        self.rig.aim = None;
        self.rig.animator.set_upper(None);
        self.rig.set_gait(gait);
    }

    /// The distances he fights at: his gun's `WeaponHint`, or his
    /// launcher's if that is all he has; else [`STAND_IN`]'s (invented).
    fn fire_hint(&self) -> FireHint {
        match (self.gun, self.launcher) {
            (Some(g), _) => g.hint.unwrap_or(STAND_IN),
            (None, Some(l)) => l.hint,
            (None, None) => STAND_IN,
        }
    }

    /// The hint his fire control runs on (0x822C95D8): his gun's
    /// `WeaponHint`; `None` for a gun without one (the 360's 80 m reach and
    /// 2 s bursts and pauses). With no gun he fires none
    /// ([`Self::weapon_worths`]).
    fn control_hint(&self) -> Option<FireHint> {
        self.gun.and_then(|g| g.hint)
    }

    /// How far off his facing he fires, radians: his gun's
    /// `MaxAimAngleAi` as the 360 keeps it ([`m2_engine::weapons::ai_hand_arc`]),
    /// its registered 15 degrees with no gun read.
    fn fire_arc(&self) -> f32 {
        m2_engine::weapons::ai_hand_arc(self.gun.map_or(15f32.to_radians(), |g| g.aim_ai))
    }

    /// His `Accuracy`, as the smarter soldiers have it when on.
    pub fn accuracy(&self) -> f32 {
        if self.smart.enabled {
            1.0 - (1.0 - self.ai.accuracy) / self.smart.accuracy_scale.max(0.1)
        } else {
            self.ai.accuracy
        }
    }

    /// In a fight, what he is at (for checking): shooting, chasing,
    /// stepping about, taking cover.
    pub fn fight_state(&self) -> Option<&'static str> {
        if !self.alive || !self.alert {
            return None;
        }
        Some(if self.cover.is_some() {
            "in cover"
        } else if self.unseen > LOOK_EVERY * 1.5 {
            "chasing"
        } else if self.step.is_some() {
            "side-stepping"
        } else {
            "shooting"
        })
    }

    /// Smarter: the nearest spot within `cover_search` that `threat`
    /// can't see (from her chest to his head), tried round him.
    fn find_cover(&self, physics: &Physics, threat: Vec3) -> Option<Vec3> {
        let at = self.character.position;
        let away = (at - threat).with_y(0.0).normalize_or(Vec3::Z);
        let mut best: Option<(f32, Vec3)> = None;
        for ring in [0.4, 0.7, 1.0] {
            for k in 0..12 {
                let turn = Quat::from_rotation_y(k as f32 * std::f32::consts::TAU / 12.0);
                let spot = at + turn * away * self.smart.cover_search * ring;
                // Onto the ground there.
                let top = Vec3::new(spot.x, at.y + 4.0, spot.z);
                let Some((down, _)) = physics.cast_ray(top, -Vec3::Y, 10.0) else {
                    continue;
                };
                let ground = top - Vec3::Y * down;
                let head = ground + Vec3::Y * EYE;
                let to = head - threat;
                let d = to.length();
                if d < 3.0 || physics.cast_ray(threat, to / d, d - 0.3).is_none() {
                    continue;
                }
                let cost = ground.distance(at);
                if best.is_none_or(|(c, _)| cost < c) {
                    best = Some((cost, ground));
                }
            }
            if best.is_some() {
                break;
            }
        }
        best.map(|(_, p)| p)
    }

    /// Calm again: forgets the fight.
    fn calm(&mut self) {
        self.rig.crouched = false;
        self.rig.prone = false;
        self.alert = false;
        self.last_seen = None;
        self.unseen = 0.0;
        self.mover = None;
        self.investigate = None;
        self.step = None;
        self.route = Route::default();
        self.cover = None;
        self.hit = false;
    }

    /// Told (smarter) where she is by a soldier who sees her.
    fn told(&mut self, threat: Vec3) {
        if !self.alive || !self.soldier || self.ai.flags.pacifist {
            return;
        }
        self.alert = true;
        if self.last_seen.is_none() || self.unseen > LOOK_EVERY * 1.5 {
            self.last_seen = Some(threat);
            self.unseen = LOOK_EVERY * 2.0;
            self.unsensed = 0.0;
        }
    }

    pub fn patrolling(&self) -> bool {
        matches!(self.brain, Brain::Patrol { .. })
    }

    /// Logs (`spawn-fall:`) a fall's hurt or a death within
    /// [`SPAWN_WATCH`] of being placed, with how high they were placed: a
    /// check that drops from the spawn point hurt nobody they shouldn't.
    /// Counted (`fall`) once a person, for a fall only: a death from a
    /// fall is that fall's, and one from gunfire is not the drop's.
    fn spawn_hurt(&mut self, what: &str, fall: bool) {
        if let Some((above, t)) = self.placed
            && t < SPAWN_WATCH
        {
            if fall && !self.spawn_fell {
                self.spawn_fell = true;
                SPAWNS[3].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            eprintln!(
                "spawn-fall: {:08x} placed {above:.2} m above the ground {what} {t:.1} s after",
                self.spawn.unwrap_or(0)
            );
        }
    }

    /// What they are doing, in a word or two (for checking).
    pub fn doing(&self) -> &'static str {
        if !self.alive {
            return "dead";
        }
        if !self.landed {
            return "landing";
        }
        if self.alarm.is_some() {
            return "running to raise an alarm";
        }
        if self.alert {
            return "fighting";
        }
        if self.flee.is_some() {
            return "fleeing";
        }
        match &self.brain {
            Brain::Post { .. } => "at a post",
            Brain::Patrol { wait, .. } if *wait > 0.0 => "pausing on a route",
            Brain::Patrol { .. } => "patrolling",
            Brain::Wander { wait, .. } if *wait > 0.0 => "pausing",
            Brain::Wander { .. } => "strolling",
            Brain::Route { .. } => "running where the scripts sent them",
            Brain::Follow { .. } => "following her",
        }
    }

    /// Model to world, turned so the model faces its feet ([`feet`](Self::feet)). The dead
    /// whose model has no fall clip that fits topple over backwards about
    /// their feet instead.
    pub fn model_matrix(&self) -> Mat4 {
        let forward = self.rig.locomotion.as_ref().map_or(Vec2::Y, |l| l.forward);
        // Leaning into a turn on the run, the model rolls about its z axis
        // at the feet (the 360's post node on the root bone).
        // Drawn at their position, swimming too, as hers
        // ([`crate::player::Player::model_matrix`], from the 360 code).
        // Upright on the ground (dead too, falling by his clip), his
        // stance's drop ([`crate::player::model_drop`]); lying, down,
        // swimming or in the air, none.
        let drop = if self.down.is_none() && self.swim.is_none() && self.landed {
            crate::player::model_drop("Upright")
        } else {
            0.0
        };
        let turned = Mat4::from_translation(self.character.position - Vec3::Y * drop)
            * Mat4::from_rotation_y(self.feet() - forward.x.atan2(forward.y))
            * Mat4::from_rotation_z(self.lean.angle());
        if self.alive || self.clips.die.is_some() {
            return turned;
        }
        let t = (self.dead_for / TOPPLE).min(1.0);
        // Eased: slow to start, fast at the end, as a fall is.
        turned * Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2 * t * t)
    }

    fn update(&mut self, physics: &Physics, rng: &mut Rng, threat: Option<Vec3>, dt: f32) {
        // Not walking this tick unless their walk picks a pace.
        self.pace_now = m2_engine::on_foot::Pace::Still;
        // Their face goes on while they live; a dead face stays as it
        // was.
        if self.alive {
            // Its own random numbers, so faces do not change what the
            // people's shared ones decide.
            let seed = &mut self.face_seed;
            self.face.step(dt, || {
                *seed ^= *seed << 13;
                *seed ^= *seed >> 7;
                *seed ^= *seed << 17;
                (*seed >> 40) as f32 / (1u64 << 24) as f32
            });
            self.rig.step_lip(dt);
        }
        if !self.landed && self.dropped {
            // Made in the air with their template's gravity scale: they
            // fall as anyone falls, slowly, and the landing hurts as any
            // fall does.
            physics.move_character(&mut self.character, Vec3::ZERO, None, dt);
            let p = self.character.position;
            let fell = self.fall.step(!self.character.grounded, p.y);
            // Into the sea, or under the island: down where they are.
            let wet = physics.water_at(p.x, p.z).is_some_and(|w| p.y < w);
            if self.character.grounded || wet || p.y < LOWEST {
                self.landed = true;
                self.dropped = false;
                self.fall = m2_engine::on_foot::FallWatch::default();
                if let Some(d) = fell {
                    self.land(d);
                }
            }
            self.rig.advance(dt);
            return;
        }
        if !self.landed {
            // Onto the ground (or the roof or floor of their post) under
            // where they were placed.
            let p = self.character.position;
            let from = Vec3::new(p.x, p.y + 2.0, p.z);
            let hit = physics
                .cast_ray(from, -Vec3::Y, 60.0)
                .map(|(d, _)| from.y - d)
                .or_else(|| {
                    physics
                        .cast_ray(Vec3::new(p.x, 3000.0, p.z), -Vec3::Y, 6000.0)
                        .map(|(d, _)| 3000.0 - d)
                })
                // Of something over their feet, the floor under it if they
                // stand below it: a cage's roof is not ground they are in.
                .map(|y| {
                    if y <= p.y + FLOOR_BY_FEET {
                        return y;
                    }
                    let Some(floor) = floor_under_roof(physics, p, self.character.height) else {
                        return y;
                    };
                    eprintln!(
                        "spawn-roof: {:08x} placed at {p:.1} stays under what is over them (its top at {y:.2}), on the floor at {floor:.2}",
                        self.spawn.unwrap_or(0)
                    );
                    floor
                });
            // Never onto the sea bed: placed on a dock or deck whose
            // collision isn't in yet, they wait for it (not drawn while
            // they do), and nobody stands under the water (playtest 8).
            let dry = |y: f32| physics.water_at(p.x, p.z).is_none_or(|w| y >= w - WET);
            if let Some(y) = hit.filter(|&y| dry(y)) {
                // From the 360 code: a person is made where their spawn
                // puts them (0x823FE2A0, 0x82176F38, placed by 0x821831B0
                // with no look for the ground), and their character drops
                // from there (0x8217C4A8), the fall from that height
                // counting as any other ([`m2_engine::on_foot::FallWatch`]).
                // Only one placed into the ground is lifted onto it
                // (invented: the capsule would drop through), and
                // one under a roof they fit under is not in the ground
                // ([`floor_under_roof`]).
                let above = p.y - y;
                if above < 0.0 {
                    if above <= -SPAWN_LIFT_LOG {
                        eprintln!(
                            "spawn-lift: {:08x} placed at {p:.1} is lifted {:.2} m onto what is over them",
                            self.spawn.unwrap_or(0),
                            -above
                        );
                    }
                    self.character.position.y = y + 0.05;
                }
                let above = above.max(0.0);
                {
                    use std::sync::atomic::Ordering::Relaxed;
                    SPAWNS[0].fetch_add(1, Relaxed);
                    SPAWNS[2].fetch_max((above * 100.0) as u32, Relaxed);
                    if above >= SPAWN_DROP_LOG {
                        SPAWNS[1].fetch_add(1, Relaxed);
                    }
                }
                if above >= SPAWN_DROP_LOG {
                    eprintln!(
                        "spawn-drop: {:08x} placed {above:.2} m above the ground at {p:.1}",
                        self.spawn.unwrap_or(0)
                    );
                }
                self.placed = Some((above, 0.0));
                self.landed = true;
            } else if self.put_out && hit.is_some() {
                // Put out of a boat over deep water: into it, to swim
                // (the next tick finds them out of their depth).
                // Put in just out of their depth ([m2_engine::on_foot::swim::enters_water]),
                // so they swim at once and rise to the surface (where
                // the port puts them is invented: the 360's put-out from
                // a boat over deep water isn't read).
                if let Some(w) = physics.water_at(p.x, p.z) {
                    self.character.position.y = w - 0.5 * self.character.height - 0.01;
                    self.landed = true;
                }
            }
            return;
        }
        if !self.alive {
            if self.dead_for == 0.0 {
                if self.spawn_fell {
                    self.spawn_hurt("dies of the fall", false);
                } else {
                    self.spawn_hurt("dies, not of a fall (not counted)", false);
                }
            }
            self.dead_for += dt;
            self.rig.advance(dt);
            // The clip they die in over (the action's `ON_END`): limp.
            if let Some((clip, push)) = self.dying
                && self
                    .rig
                    .animator
                    .current()
                    .is_none_or(|(c, at)| c != clip || at + 1e-3 >= self.rig.clips[c].info.duration)
            {
                self.dying = None;
                self.fling = Some(push);
            }
            return;
        }
        if self.down.is_some() {
            self.stagger = None;
            self.using = None;
            self.update_down(dt);
            return;
        }
        let mut lap = crate::spans::Lap::new();
        let swims = self.update_swim(physics, dt);
        lap.mark("person: depth check and swim");
        if swims {
            return;
        }
        if self.update_stagger(physics, dt) {
            return;
        }
        if self.update_use(dt) {
            return;
        }
        self.since_shot += dt;
        // Whom they go for, if not her ([`People::war`]).
        let threat = self.foe_at.or(threat);
        // A soldier on watch who catches sight of her turns on her.
        if self.soldier && !self.alert && !self.ai.flags.pacifist {
            self.look -= dt;
            if self.look <= 0.0 {
                self.look = LOOK_EVERY;
                // Her, seen at her stance height; another foe at the
                // point he holds for it.
                let seen_at = |t: Vec3| match self.foe_at {
                    None => t + Vec3::Y * (SEEN_FROM - crate::combat::TARGET_HEIGHT),
                    Some(_) => t,
                };
                if let Some(t) = threat
                    && (self.sees_foe(physics, seen_at(t), false) || self.hears(t))
                {
                    self.alert = true;
                    self.spotted = true;
                    self.last_seen = Some(t);
                    if self.foe_at.is_none() {
                        self.unsensed = 0.0;
                    }
                }
            }
        }
        // Sent along a route by the scripts (their goals are `hiPri`): they
        // run it to its end first, and fight from there (inferred: the
        // villa's waves come in to the hall).
        let sent = matches!(self.brain, Brain::Route { .. });
        lap.mark("person: look");
        // Running to raise an alarm (its goal, 9.9, outranks the fight;
        // [`People::raise_alarms`]).
        if self.alert && !sent && self.alarm.is_none() {
            let fights = threat.is_some_and(|t| {
                fight_time::time(fight_time::FIGHT, || self.fight(physics, t, rng, dt))
            });
            lap.mark("person: fight");
            match threat {
                Some(_) if fights => return,
                _ => {
                    fight_time::walked(usize::from(threat.is_some()) ^ 1, self.soldier);
                    self.slot.clear();
                    self.foe_at = None;
                    self.foe_reach = None;
                    self.foe_armour = None;
                    self.foe_body = None;
                    self.calm();
                }
            }
        }
        let walk_t0 = std::time::Instant::now();
        let reason = if self.alarm.is_some() {
            2
        } else if self.flee.is_some() {
            3
        } else {
            match self.brain {
                Brain::Post { .. } => 4,
                Brain::Patrol { .. } => 5,
                Brain::Wander { .. } => 6,
                Brain::Route { .. } => 7,
                Brain::Follow { .. } => 8,
            }
        };
        fight_time::walked(reason, self.soldier);
        let at = self.character.position;
        let mut wanted = Vec3::ZERO;
        let mut face = None;
        self.scared_step(dt);
        let mut speed = self.push(HUMAN_WALK);
        let run = self.push(HUMAN_RUN);
        let roll = rng.next();
        if let Some((target, left)) = &mut self.flee {
            *left -= dt;
            let mut to = (*target - at).with_y(0.0);
            // In a long flee, a leg run with time left: another
            // [`civ_panic::RUN_LEG`] on, away from what they run from
            // (`RunInPanic`'s step, 0x82300E00).
            if *left > 0.0
                && to.length() < 1.0
                && let Some(run) = &self.panic_run
            {
                let away = (at - run.from).with_y(0.0).normalize_or(Vec3::X);
                *target = at + away * m2_engine::civ_panic::RUN_LEG;
                to = (*target - at).with_y(0.0);
            }
            if *left <= 0.0 || to.length() < 1.0 {
                self.panic_run = None;
                // Settle down where they ran to.
                self.brain = Brain::Wander {
                    home: at,
                    target: at,
                    wait: rng.range(PAUSE.0, PAUSE.1),
                };
                self.flee = None;
                // Out of the way: a scared look of no known length goes.
                if self.scared.is_some_and(|s| s < 0.0) {
                    self.stop_scared();
                }
            } else {
                speed = self.push(HUMAN_RUN);
                wanted = to.normalize() * speed;
            }
        }
        // Watching another's panic: they stand and face it.
        let mut watched = None;
        if self.flee.is_none()
            && let Some((spot, left)) = &mut self.watching
        {
            *left -= dt;
            let way = (*spot - at).with_y(0.0);
            watched = Some(if way.length() > 0.1 {
                way.x.atan2(way.z)
            } else {
                self.facing
            });
        }
        if self.watching.is_some_and(|w| w.1 <= 0.0) {
            self.watching = None;
        }
        // The flight's parts: running away is what is above; running
        // aside goes 10 m sideways; cowering, or no part wanting to run,
        // they stay put ([`crate::ped_panic`]).
        let stepped = if self.flee.is_some() {
            let s = self.panic_parts.step(dt, at, roll);
            use crate::ped_panic::Part;
            match self.panic_parts.part {
                Some(Part::RunInPanic) => {}
                Some(Part::RunInDir { to, .. }) => {
                    let off = (to - at).with_y(0.0);
                    wanted = if off.length() > 0.5 {
                        off.normalize() * run
                    } else {
                        Vec3::ZERO
                    };
                }
                Some(Part::Cower { .. }) | None => wanted = Vec3::ZERO,
            }
            s
        } else if self.panic_parts != crate::ped_panic::PanicParts::default() {
            self.panic_parts.end()
        } else {
            crate::ped_panic::Stepped::default()
        };
        if stepped.stood {
            self.getting_up = self.clips.cower[2].map_or(0.0, |g| {
                self.rig.clips.get(g).map_or(0.0, |b| b.info.duration)
            });
        }
        if self.getting_up > 0.0 {
            self.getting_up -= dt;
            wanted = Vec3::ZERO;
        }
        let mut arrived = false;
        let mut glide = None;
        if self.flee.is_some() || !matches!(self.brain, Brain::Post { .. }) {
            self.post_at = None;
            self.returning = false;
        }
        let scan = self.scan_facing(at);
        // The node a patrol walks to this tick, and at what speed.
        let mut leg: Option<(Vec3, f32)> = None;
        // The place they are sent to, and their pace.
        let mut sought: Option<(Vec3, f32)> = None;
        match &mut self.brain {
            _ if self.flee.is_some() => {}
            // Running to a vehicle to board (`HumanRun`, full speed).
            _ if self.board_to.is_some() => {
                let to = self.board_to.map_or(at, |b| b.1);
                let off = (to - at).with_y(0.0);
                if off.length() >= BOARD_REACH * 0.5 {
                    wanted = off.normalize_or_zero() * run;
                }
            }
            _ if self.alarm.is_some() => {
                let to = self.alarm.as_ref().map_or(at, |r| r.to);
                if !m2_engine::alarm_goal::reached(at.to_array(), to.to_array()) {
                    wanted = (to - at).with_y(0.0).normalize_or_zero() * run;
                }
            }
            // Told to face something: they stand and turn to it.
            _ if self.heed.is_some() => {
                let d = self.heed.map_or(Vec3::ZERO, |to| to - at).with_y(0.0);
                if d.length_squared() > 1e-4 {
                    let yaw = d.x.atan2(d.z);
                    face = Some(yaw);
                    if let Brain::Post { facing } = &mut self.brain {
                        *facing = yaw;
                    }
                }
            }
            // From the 360 code (0x822B1BD0): the spot is kept when they
            // first stand there; while more than 1 m from it (squared, in
            // 3D) and in the living world, they walk back to it, and stop
            // once within it again: the same test each think, no other
            // arrival.
            Brain::Post { facing } => {
                let spot = *self.post_at.get_or_insert(at);
                let off = spot - at;
                self.returning = self.living_world
                    && off.length_squared() > LIVING_WORLD_SLACK * LIVING_WORLD_SLACK;
                let flat = off.with_y(0.0);
                if self.returning && flat.length() > 0.0 {
                    wanted = flat.normalize() * speed;
                } else {
                    self.returning = false;
                    face = Some(scan.unwrap_or(*facing));
                }
            }
            Brain::Patrol {
                route,
                next,
                step,
                wait,
            } => {
                if *wait > 0.0 {
                    *wait -= dt;
                } else {
                    let to = route[*next] - at;
                    let flat = Vec3::new(to.x, 0.0, to.z);
                    if flat.length() < 0.6 {
                        let last = route.len() - 1;
                        let closed = route.len() > 2 && route[0].distance(route[last]) < 2.0;
                        let n = *next as isize + *step;
                        if n < 0 || n > last as isize {
                            if closed {
                                *next = if *step > 0 { 0 } else { last };
                            } else {
                                *step = -*step;
                                *next = (*next as isize + *step) as usize;
                                *wait = rng.range(PAUSE.0, PAUSE.1);
                            }
                        } else {
                            *next = n as usize;
                        }
                        self.walker.leg_done();
                    } else {
                        leg = Some((route[*next], speed));
                    }
                }
            }
            Brain::Wander { .. } if self.chat_step.is_some() => {
                // Stopped to chat: keeping their gap, facing the other.
                if let Some(s) = self.chat_step {
                    wanted = s.ease;
                    face = Some(s.face.x.atan2(s.face.z));
                }
            }
            Brain::Wander { home, target, wait } => {
                if *wait > 0.0 {
                    *wait -= dt;
                } else {
                    let to = *target - at;
                    let flat = Vec3::new(to.x, 0.0, to.z);
                    if flat.length() < 0.8 {
                        *wait = rng.range(PAUSE.0, PAUSE.1);
                        *target = *home + rng.disc(WANDER);
                    } else {
                        wanted = flat.normalize() * speed;
                    }
                }
            }
            Brain::Follow { near } => {
                let near = *near;
                wanted = self.follow_step(physics, near);
            }
            Brain::Route { route, next } => {
                let point = route[*next];
                let flat = (point - at).with_y(0.0);
                if flat.length() < WAY_REACH {
                    self.route_near = f32::INFINITY;
                    self.route_stall = 0.0;
                    // Over what stopped them: onto the floor under the
                    // point they made for.
                    if std::mem::take(&mut self.through) {
                        self.landed = false;
                    }
                    if *next + 1 < route.len() {
                        *next += 1;
                    } else {
                        arrived = true;
                    }
                } else {
                    // Sent to a place, they look for a way there as any
                    // move of the mind's does (`HumanRun`, `HumanWalk` and
                    // `HumanUse` all go through 0x822BF7A8); along a path,
                    // they keep to its points.
                    let seeks = route.len() == 1;
                    let round = self.route.way.as_ref().filter(|_| seeks);
                    if round.is_some() != self.route_round {
                        self.route_round = round.is_some();
                        self.route_near = f32::INFINITY;
                    }
                    let left = round.map_or(flat.length(), |w| w.left_from(at));
                    if left < self.route_near - 0.1 {
                        self.route_near = left;
                        self.route_stall = 0.0;
                    } else if !(seeks && (self.route.asked || self.route.pending.is_some())) {
                        self.route_stall += dt;
                    }
                    // Getting no nearer the next point (a wall, a door, a
                    // ledge their path climbs, which the game's own
                    // vaults and climbs would take): they go on over or
                    // through it to the point (invented: the alpha has no
                    // climbing, nor the game's navigation).
                    if self.route_stall > ROUTE_STALL {
                        self.through = true;
                    }
                    if self.through {
                        glide = Some(point);
                        face = Some(flat.x.atan2(flat.z));
                    } else {
                        // At a run, as the scripts' `Haste` 1 asks
                        // (the `HumanRun` push).
                        let pace = self.pace.unwrap_or(run);
                        if seeks {
                            sought = Some((point, pace));
                        } else {
                            wanted = flat.normalize() * pace;
                        }
                    }
                }
            }
        }
        if arrived {
            self.brain = Brain::Post {
                facing: self.facing,
            };
            self.reached = true;
            self.ended = true;
        }
        if let Some((place, pace)) = sought {
            wanted = self.steer_to(place, pace, dt);
        }
        if let Some((node, speed)) = leg {
            wanted = self.walk_leg(physics, rng, node, speed, dt);
        } else {
            self.walker = Walker::default();
        }
        // Called over to a thing: to its seat's entrance, at a walk.
        if let Some(way) = self.walk_to_use(dt) {
            wanted = way * self.push(HUMAN_WALK);
            glide = None;
        } else if self.seated_at_use() {
            // Got on this step.
            return;
        }
        fight_time::time(fight_time::WALK_MOVE, || match glide {
            Some(point) => {
                let to = point - self.character.position;
                let d = to.length();
                let step = to / d.max(1e-3) * (FLEE * dt).min(d);
                self.character.position += step;
                self.character.velocity = step / dt;
            }
            None => self.move_dry(physics, wanted, dt),
        });
        fight_time::add(fight_time::WALK, walk_t0.elapsed());
        lap.mark("person: walk");
        let stall_t0 = std::time::Instant::now();
        // Walked into something: give up on that point (strolls) or wait
        // and try again (routes).
        let moved = Vec2::new(self.character.velocity.x, self.character.velocity.z).length();
        if self.pushed > 0.3 && moved < 0.2 && self.stalled >= STALLED {
            match (&mut self.flee, &mut self.brain) {
                // Ran into a wall: along it, the clearer way, or back the
                // way they came if it is a corner (not stood against it).
                (Some((target, left)), _) => {
                    let ahead = (*target - at).with_y(0.0).normalize_or(Vec3::X);
                    let side = Vec3::new(ahead.z, 0.0, -ahead.x);
                    let waist = self.character.position + Vec3::Y * 0.9;
                    let clear =
                        |d: Vec3| physics.cast_ray(waist, d, CLEAR).map_or(CLEAR, |(t, _)| t);
                    let (l, r) = (clear(side), clear(-side));
                    let way = match () {
                        _ if l.max(r) < 1.0 => -ahead,
                        _ if l >= r => side,
                        _ => -side,
                    };
                    *target = self.character.position + way * FLEE * *left;
                }
                // A new spot after a pause, not one every tick (which turned
                // them on the spot while blocked; playtest 8).
                (None, Brain::Wander { home, target, wait }) => {
                    *target = *home + rng.disc(WANDER);
                    *wait = 1.0;
                }
                (None, Brain::Patrol { wait, .. }) => *wait = 1.0,
                (None, Brain::Post { .. } | Brain::Route { .. } | Brain::Follow { .. }) => {}
            }
        }
        fight_time::add(fight_time::WALK_STALL, stall_t0.elapsed());
        if let Some(f) = watched {
            wanted = Vec3::ZERO;
            face = Some(f);
        }
        if wanted.length_squared() > 0.01 {
            face = Some(wanted.x.atan2(wanted.z));
        }
        if let Some(target) = face {
            self.turn_to(target, dt);
        }
        // The 360's locomotion node picks the gait from his speed
        // ([`loco_gait`](crate::scene::loco_gait)); a civilian's loose
        // movement node from its three ([`Self::gait_paces`]).
        let gait = crate::scene::loco_gait(self.gait_paces(), moved);
        // A soldier at ease (no foe) stands in the same standing mode:
        // his clips by the rifle he holds ([`Rig::for_character`]).
        let (standing, at_ease) = self.stand_step(gait, dt);
        let cower = self.cower_clip();
        if let Some((clip, looped)) = cower {
            if self.rig.animator.current().map(|(c, _)| c) != Some(clip) {
                if looped {
                    self.rig.animator.play(clip);
                } else {
                    self.rig.animator.play_once(clip);
                }
            }
        } else if let Some(c) = standing.filter(|_| at_ease) {
            let fresh = self.rig.animator.current().is_none_or(|(i, _)| i != c);
            self.rig.shuffling = false;
            self.rig.aim_legs = false;
            self.rig.aim = None;
            self.rig.gait = gait;
            self.rig.play_gait(c);
            self.rig.animator.set_upper(None);
            // Both hands on it, as his ready idle (a pistol in one).
            self.rig.two_handed = self.rig.barrel && self.armed();
            if fresh {
                self.rig.animator.restart();
                if STAND_LOGS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 20 {
                    eprintln!(
                        "anim: soldier at ease {:?} (clip {:08x})",
                        self.stand.state, self.rig.clips[c].hash
                    );
                }
            }
        } else if self.soldier || self.foe_at.is_some() {
            let clips = self.clips;
            self.hold(gait, &clips, Carry::Ready);
        } else if let Some(c) = standing {
            // Calm and standing: the second idle or the fidget, a clip of
            // the locomotion node's as its gaits are, from its start.
            let fresh = self.rig.animator.current().is_none_or(|(i, _)| i != c);
            self.rig.gait = gait;
            self.rig.play_gait(c);
            if fresh {
                self.rig.animator.restart();
                if STAND_LOGS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 20 {
                    eprintln!(
                        "anim: calm standing {:?} (clip {:08x})",
                        self.stand.state, self.rig.clips[c].hash
                    );
                }
            }
        } else {
            self.rig.set_gait(gait);
        }
        let bounces = self.rig.animator.take_bounces();
        if bounces > 0 && BOUNCE_LOGS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 60 {
            let v = self.character.velocity;
            eprintln!(
                "anim bounce: walker at [{:.1}, {:.1}, {:.1}] x{bounces}: gait {gait:?} at {moved:.3} m/s, velocity [{:.3}, {:.3}, {:.3}], clip {:?}",
                self.character.position.x,
                self.character.position.y,
                self.character.position.z,
                v.x,
                v.y,
                v.z,
                self.rig.animator.current().map(|(c, _)| c),
            );
        }
        // His number stands in for the game's entity handle (invented).
        let rate = if cower.is_some() {
            1.0
        } else {
            self.rig.play_rate(gait, moved, self.shooter)
        };
        lap.mark("person: steer and gait");
        self.rig.advance_at(dt, rate);
        lap.mark("person: animation");
    }
}

/// How many gait bounces the people have logged (at most 60 a run).
/// How many calm people's second idles and fidgets starting have been
/// logged (the first 20).
static STAND_LOGS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static BOUNCE_LOGS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// A follower keeps off a drop deeper than this (metres).
const LEDGE: f32 = 3.0;

/// How long the `ThreatReaction` action lasts for someone unarmed:
/// the clip the on-foot table `t` gives the action's handle in the stance
/// and action table `actions` (`Upright` `ThreatReaction`, handle
/// f796ff3b: clip edec954e, 4.54 s, standing still), of those `length`
/// knows (clip hash to seconds).
pub fn threat_reaction_seconds(
    t: &m2_assets::animation_table::AnimationTable,
    actions: &m2_assets::animation_table::AnimationTable,
    length: impl Fn(u32) -> Option<f32>,
) -> Option<f32> {
    use m2_assets::animation_table as table;
    let handle = table::action_handle(actions, "Upright", "ThreatReaction")?;
    let clip = table::handle_clip(t, handle, (table::ANY, table::ANY), table::UNARMED, |c| {
        length(c).is_some()
    })?;
    length(clip.clip)
}

/// A person's way to where he is going: the goal it was asked for, the
/// way found (none yet, or none to be had: he goes straight at the goal,
/// and a blocked straight line ends in the 8-swing give-up, as in the
/// 360), and whether a search is wanted.
#[derive(Clone, Debug, Default)]
pub struct Route {
    goal: Option<Vec3>,
    way: Option<m2_engine::path_search::Way>,
    asked: bool,
    /// The search under way, stepped by the manager
    /// ([`People::serve_paths`]); meanwhile he heads straight at the goal.
    pending: Option<Box<m2_engine::path_search::Pending>>,
}

/// A patrol's look along its leg for what is in its way, as the 360's
/// on-foot mover keeps it (0x822E2770 on the list 0x822C1390 made).
///
/// From the 360 code: the mover steers at a point ahead on its list
/// (0x822D19C8). 0x822E2770 sweeps a box toward that point (0x82166880,
/// the path layers 0x6008651E) again 0.5 s after it met something, else
/// 0.5 to 1.5 s (at random) after. While it meets something, 0x822BED80
/// asks for a way past it: to the point on the list 1.6 m beyond the
/// furthest of what a 0.8 m wide, 1.5 m high box swept 8 m on along the
/// list meets (0x822E2DF8, 0x822E38F0), by the path search
/// (0x822E64A8), whose way 0x822BF1C0 splices into the list. Nothing in
/// it keeps him off a drop; the search's ledge check does
/// ([`m2_engine::path_search::Pending::begin_on_foot`]).
///
/// Stand-ins: the sweep's box is the search's (his width, 1.25 m high,
/// 0x822E6FD8's), toward the point [`m2_engine::path_search::lookahead`]
/// on along the leg; the goal past the obstacle is on the leg, at most
/// its node (the 360's list goes on past it), measured from the met
/// body's own box rather than a second 8 m box sweep; the way is
/// followed with [`Npc::steer_to`] (no way found: straight at the goal,
/// as there).
#[derive(Clone, Copy, Debug, Default)]
pub struct Walker {
    /// Seconds to the next sweep.
    probe: f32,
    /// The point past what was in the way that he is finding his way to.
    past: Option<Vec3>,
}

/// After a sweep that met something, the next is this soon, seconds
/// (0x822E2770).
pub const PROBE_BLOCKED: f32 = 0.5;
/// After a clear sweep, the next is this soon plus up to a second more
/// at random (0x822E2770).
pub const PROBE_CLEAR: f32 = 0.5;
/// How far beyond the far side of what is in the way the goal is, metres
/// (0x822E2DF8's 1.6).
pub const PAST_BEYOND: f32 = 1.6;

impl Walker {
    /// Reached the node: the next leg starts clear.
    fn leg_done(&mut self) {
        self.past = None;
    }
}

/// The goal past `o` for someone at `from` walking toward `node`
/// (0x822E2DF8): [`PAST_BEYOND`] beyond the furthest of `o`'s box corners
/// along the leg, at most `node`; `node` when nothing of it lies ahead.
pub fn past_obstacle(o: &m2_engine::path_search::Obstacle, from: Vec3, node: Vec3) -> Vec3 {
    let leg = (node - from).with_y(0.0);
    let len = leg.length();
    if len < 1e-3 {
        return node;
    }
    let dir = leg / len;
    let (at, turn) = o.pose;
    let far = (0..8)
        .map(|i| {
            let c = Vec3::new(
                if i & 4 != 0 { o.max.x } else { o.min.x },
                if i & 2 != 0 { o.max.y } else { o.min.y },
                if i & 1 != 0 { o.max.z } else { o.min.z },
            );
            (at + turn * c - from).with_y(0.0).dot(dir)
        })
        .fold(f32::MIN, f32::max);
    if far <= 0.0 {
        return node;
    }
    let d = (far + PAST_BEYOND).min(len);
    from + dir * d + Vec3::Y * (node.y - from.y) * (d / len)
}

/// Where the soldiers' fight time goes, by part, since last logged (the
/// `soldier time:` line every 30 s), and how many fight ticks moved him:
/// for finding what #752/#754 made dearer. Measuring only.
pub mod fight_time {
    use std::cell::RefCell;
    use std::time::{Duration, Instant};

    /// The parts timed.
    pub const PARTS: [&str; 12] = [
        "fight (whole)",
        "steer",
        "move",
        "give-up check",
        "cover claims",
        "cover service",
        "path searches",
        "walk (whole)",
        "walk move",
        "walk stall",
        "walk: character move",
        "walk: water check",
    ];
    pub const FIGHT: usize = 0;
    pub const STEER: usize = 1;
    pub const MOVE: usize = 2;
    pub const GIVE_UP: usize = 3;
    pub const CLAIMS: usize = 4;
    pub const COVER: usize = 5;
    pub const PATHS: usize = 6;
    pub const WALK: usize = 7;
    pub const WALK_MOVE: usize = 8;
    pub const WALK_STALL: usize = 9;
    pub const WALK_CHARACTER: usize = 10;
    pub const WALK_WATER: usize = 11;

    /// Why a person walked this tick rather than fight: kinds counted.
    pub const REASONS: [&str; 9] = [
        "lost the fight (fight false)",
        "alerted, no threat",
        "raising an alarm",
        "fleeing",
        "post",
        "patrol",
        "wander",
        "route",
        "follow",
    ];

    thread_local! {
        static SPENT: RefCell<([Duration; 12], [u64; 12])> =
            const { RefCell::new(([Duration::ZERO; 12], [0; 12])) };
        /// Walk ticks by [`REASONS`], and those of soldiers.
        static WALKED: RefCell<([u64; 9], u64)> = const { RefCell::new(([0; 9], 0)) };
        /// Fight ticks, and those in which he pushed to move.
        static MOVING: RefCell<(u64, u64)> = const { RefCell::new((0, 0)) };
    }

    /// Runs `f`, adding its time to part `i`, and as a span of that name.
    pub fn time<T>(i: usize, f: impl FnOnce() -> T) -> T {
        let t0 = Instant::now();
        let out = crate::spans::time(PARTS[i], f);
        let took = t0.elapsed();
        SPENT.with(|s| {
            let mut s = s.borrow_mut();
            s.0[i] += took;
            s.1[i] += 1;
        });
        out
    }

    /// Adds `took` to part `i` (for parts timed by hand).
    pub fn add(i: usize, took: Duration) {
        SPENT.with(|s| {
            let mut s = s.borrow_mut();
            s.0[i] += took;
            s.1[i] += 1;
        });
    }

    /// A walk tick for reason `r` ([`REASONS`]), by a soldier or not.
    pub fn walked(r: usize, soldier: bool) {
        WALKED.with(|w| {
            let mut w = w.borrow_mut();
            w.0[r] += 1;
            w.1 += u64::from(soldier);
        });
    }

    /// A fight tick, and whether he pushed to move in it.
    pub fn ticked(moving: bool) {
        MOVING.with(|m| {
            let mut m = m.borrow_mut();
            m.0 += 1;
            m.1 += u64::from(moving);
        });
    }

    /// The tally since last taken, as a log line's body, over `seconds`.
    pub fn take(seconds: f32) -> String {
        let (spent, calls) = SPENT.with(|s| std::mem::take(&mut *s.borrow_mut()));
        let (ticks, moving) = MOVING.with(|m| std::mem::take(&mut *m.borrow_mut()));
        let mut parts: Vec<String> = PARTS
            .iter()
            .enumerate()
            .map(|(i, name)| {
                format!(
                    "{name} {:.3} ms a second ({} calls)",
                    spent[i].as_secs_f64() * 1e3 / f64::from(seconds.max(1e-3)),
                    calls[i]
                )
            })
            .collect();
        parts.push(format!("{moving} of {ticks} fight ticks moving"));
        let (rest, full) = m2_engine::physics::take_character_moves();
        parts.push(format!(
            "character moves: {rest} kept at rest, {full} moved"
        ));
        let (why, soldiers) = WALKED.with(|w| std::mem::take(&mut *w.borrow_mut()));
        let why: Vec<String> = REASONS
            .iter()
            .zip(why)
            .filter(|(_, n)| *n > 0)
            .map(|(r, n)| format!("{r} {n}"))
            .collect();
        parts.push(format!(
            "walk ticks: {} ({soldiers} by soldiers)",
            why.join(", ")
        ));
        parts.join(", ")
    }
}

/// The search manager's tally since it was last logged: searches begun,
/// ended with a way, ended with none; nodes stepped; time taken; the most
/// nodes and time in one tick; the ticks.
#[derive(Clone, Copy, Debug, Default)]
pub struct PathStats {
    begun: u32,
    found: u32,
    none: u32,
    steps: u32,
    time: std::time::Duration,
    most_steps: u32,
    most_time: std::time::Duration,
    ticks: u32,
}

/// A path search's world for a person on foot: the physics, his hints.
struct OnFoot<'a> {
    physics: &'a Physics,
    hints: crate::pursuers::Hints<'a>,
}

impl m2_engine::path_search::PathWorld for OnFoot<'_> {
    fn sweep(
        &mut self,
        from: Vec3,
        to: Vec3,
        half: Vec3,
    ) -> Option<m2_engine::path_search::Obstacle> {
        self.physics.sweep_obstacle(from, to, half, None)
    }
    fn ground(&mut self, at: Vec3) -> Option<(Vec3, Option<u64>)> {
        self.physics.path_ground(at, None)
    }
    fn hints(&mut self, id: u64) -> Vec<(u32, Vec3)> {
        self.physics
            .obstacle_key(id)
            .map_or_else(Vec::new, self.hints)
    }
    fn body(&mut self, id: u64) -> Option<m2_engine::path_search::Obstacle> {
        self.physics.obstacle(id)
    }
    fn under(&mut self, at: Vec3) -> Option<m2_engine::path_search::Obstacle> {
        self.physics.path_under(at, None)
    }
    fn floor_at(&mut self, top: Vec3, len: f32) -> Option<f32> {
        self.physics.path_floor(top, len, None)
    }
}

/// How a person out of view is stepped, as the 360's frame has it.
///
/// From the 360 code: `Humans_FrameUpdate` (0x8217B628) first marks who
/// is in view (`Humans_MarkVisible` 0x8217BA78: a 2 m sphere at each
/// person against the view, flag +0x419). `HumanPhys_Step` (0x8217A2D0)
/// then steps a person not in view only every third frame: the two
/// frames between add their time to a store (+0x1D0), and the third
/// steps with all three frames' time. People in view step every frame.
///
/// Stand-ins: the view is the last frame drawn (the 360 marks it before
/// the step); the whole of their update waits, their thinking as well as
/// their body (the 360's store is the physics step's).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OffScreen {
    /// Frames out of view since the last step.
    frames: u8,
    /// The time those frames add up to, seconds.
    held: f32,
}

/// The radius of the sphere at a person tested against the view, metres
/// (`Humans_MarkVisible` 0x8217BA78).
pub const VIEW_SPHERE: f32 = 2.0;
/// Out of view, a person steps every this many frames.
pub const OFF_SCREEN_EVERY: u8 = 3;

impl OffScreen {
    /// This frame of `dt` for someone `seen` or not: the time to step them
    /// with, or `None` to hold this frame over.
    pub fn frame(&mut self, seen: bool, dt: f32) -> Option<f32> {
        if seen {
            let t = dt + self.held;
            *self = Self::default();
            return Some(t);
        }
        self.frames += 1;
        self.held += dt;
        if self.frames >= OFF_SCREEN_EVERY {
            let t = self.held;
            *self = Self::default();
            Some(t)
        } else {
            None
        }
    }
}

/// How many dead bodies the 360's debris manager lists at most.
///
/// From the 360 code: a death read by the debris manager's update
/// (0x822089B0) puts the dead body in its list (0x8220A270) unless the
/// scripts keep it (tag 0xFAF6DA61, `Human.SetAllowCorpseCleanup`) or its
/// physics is not a person's (virtual +0xE0 of its 0x836571D4 component;
/// `HumanPhys` answers 1). The list holds 64 (0x82B815C8). One coming
/// into a full list trims it first; when it is still full every body in
/// it goes (0x8220A6E8).
pub const CORPSE_LIST: usize = 64;
/// How many dead bodies the list is trimmed to each update.
///
/// Invented: the 360's trim (0x8220A578) keeps the list to a limit read
/// at 0x83133ED8, whose writer was not found. Below the list's 64, as a
/// limit of 64 would leave nothing to trim before the whole list goes.
pub const CORPSE_LIMIT: usize = 32;
/// How much more an unseen body's distance weighs in the trim.
pub const CORPSE_UNSEEN: f32 = 1000.0;

/// A listed body's weight in the trim (from the 360 code, 0x8220A3F8):
/// one a player can see weighs -1 and is never taken; one none sees
/// weighs its distance x [`CORPSE_UNSEEN`] (`Players_NoneSee` 0x822080C8,
/// a 2 m sphere against each view).
///
/// Not ported: a seen body whose 0x8365726C component has +0x130 set and
/// +0x308 over 3 weighs its plain distance; a body riding something
/// weighs -1. Inferred: the distance is from the focus (the 360's
/// 0x822669F8 is not read).
pub fn corpse_score(seen: bool, distance: f32) -> f32 {
    if seen { -1.0 } else { distance * CORPSE_UNSEEN }
}

/// Which listed bodies (by their place in `scores`) the trim takes over
/// `limit` (from the 360 code, 0x8220A578): the heaviest first, never one
/// weighing under 0.
pub fn corpses_to_trim(scores: &[f32], limit: usize) -> Vec<usize> {
    let over = scores.len().saturating_sub(limit);
    let mut order: Vec<usize> = (0..scores.len()).collect();
    order.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));
    order
        .into_iter()
        .take(over)
        .take_while(|&i| scores[i] >= 0.0)
        .collect()
}

/// Sets AI state `state` on `n` (of spawn `entity`), logging it when it
/// changes how they act (for checks: a scripted state taken in play).
fn apply_ai_state(n: &mut Npc, entity: u32, state: &str, on: bool) {
    if n.ai.flags.get(state).is_some_and(|was| was != on) {
        n.ai.flags.set(state, on);
        eprintln!("people: {entity:#x} in play takes the scripts' {state} = {on}");
    }
}

/// Everyone on the island but the player.
#[derive(Debug, Default)]
pub struct People {
    /// Story characters followed after a blast, for the log.
    pub watch: crate::held_watch::HeldWatch,
    /// The view last drawn: who is in it steps every frame, who isn't
    /// every third ([`OffScreen`]). None (no view yet, or a check with
    /// none) steps everyone every frame.
    pub view: Option<m2_engine::Frustum>,
    /// The cover spots claimed ([`m2_engine::ai_cover::Claims`]).
    pub cover_claims: m2_engine::ai_cover::Claims,
    /// Seconds until any soldier may start a grenade throw. From the 360
    /// code: one global (0x83134260) for all of them, counted down once a
    /// frame before their turns (0x822F7E28), which the grenade gate reads
    /// (0x822C6B78) and whoever starts a throw sets in his own turn
    /// (0x822C7208), so that the next one's gate is shut in the same frame.
    grenade_pause: f32,
    /// Whose search the manager steps first next tick, and its tally.
    path_next: usize,
    path_stats: PathStats,
    pub kinds: Vec<PersonKind>,
    pub npcs: Vec<Npc>,
    /// How long the `ThreatReaction` action lasts, seconds: its clip's
    /// length by the on-foot table ([`threat_reaction_seconds`]), `None`
    /// when not known. Someone getting out of a vehicle's way looks
    /// scared for as long.
    pub threat_seconds: Option<f32>,
    /// The cars (indices into what [`People::traffic`] was given) that hit
    /// someone for at least [`VEHICLE_HIT_GIVES_AWAY`] since last taken.
    pub vehicle_hits: Vec<usize>,
    /// Those the scripts keep from dying (`Object.SetUnkillable`), by
    /// spawn entity, here or still to come.
    unkillable: HashSet<u32>,
    /// The `AiBehavior` switches the scripts set (`Ai.SetState`), by
    /// spawn entity, here or still to come: each over the template's.
    ai_states: HashMap<u32, Vec<(String, bool)>>,
    /// Those the scripts took out of the living world (`Ai.LivingWorld`
    /// off), by spawn entity, here or still to come.
    out_of_living_world: HashSet<u32>,
    /// Those whose bodies the scripts keep (`Human.SetAllowCorpseCleanup`
    /// false), by spawn entity: kept out of the dead bodies' list.
    keep_body: HashSet<u32>,
    /// Dead bodies cleared away ([`People::clean_corpses`]) since made.
    pub corpses_cleared: usize,
    /// Soldiers (by spawn entity) killed: they stay dead.
    pub killed: HashSet<u32>,
    /// Spawns a mission wants soldiers at though their names don't say
    /// so (`vza_beachguard_1`): they fight, in their template's model (a
    /// plain VZ soldier's when it has none).
    pub mission_soldiers: HashSet<u32>,
    /// The layers in, by name hash (state layers and static sub-layers): a
    /// layer's people stand only while it is. `None` when that isn't
    /// known (all of them stand).
    pub state_layers: Option<HashSet<u32>>,
    /// Templates' own models to load: model and template name (taken by
    /// the scene).
    pub wanted: Vec<(u32, String)>,
    /// Models asked for so far, each by the template it is for: several
    /// templates share a model (the guerrillas' men and the GR
    /// Defenders), and each becomes a kind of its own.
    asked: HashSet<(u32, String)>,
    /// Templates' own models that won't do (they didn't load, or the
    /// clips don't fit their skeleton), by model and template.
    refused: HashSet<(u32, String)>,
    /// Whom spawns stand as, said once per kind and template (for
    /// checking against the data).
    told: HashSet<(usize, String)>,
    /// Static sub-layers said (in the log) not to be loaded where their
    /// people would stand.
    unloaded: HashSet<u32>,
    /// Where the scripts last put people, by spawn entity: there they
    /// stand, not where their layer has them.
    moved: HashMap<u32, Vec3>,
    /// Where the scripts last sent people ([`People::walk`]), by spawn
    /// entity.
    routes: HashMap<u32, Vec<Vec3>>,
    /// People the scripts made (`Pg.Spawn`: GurCon002's Mendez), standing
    /// as a layer's would ([`People::scripted_spawn`]).
    scripted: Vec<SpawnPoint>,
    /// Those of theirs near but not yet drawn, said once each.
    scripted_undrawn: HashSet<u32>,
    /// Of those, the ones made in the air whose template scales gravity
    /// (`PhysicsPropertyGravityScaler`: the paratroopers' 0.2), by spawn
    /// entity: they fall from where they were made, pulled that much
    /// ([`Npc::dropped`]).
    drops: HashMap<u32, f32>,
    /// Those the scripts have following her, by spawn entity, and how near
    /// they keep ([`People::follow`]).
    following: HashMap<u32, f32>,
    /// Their `Follow` roles ([`m2_game::follow_role`]), by spawn entity.
    roles: HashMap<u32, FollowRole>,
    /// Followers riding her vehicle (`Vehicle.Enter` by `MrxFollow`): out
    /// of play until they get out ([`People::board`]); and those the
    /// scripts made in a helicopter's seats ([`People::seat_made`]).
    aboard: HashSet<u32>,
    /// Of [`aboard`](Self::aboard), those made in a script helicopter's
    /// seats (a soldier delivery's crew and soldiers): they ride it, not
    /// her vehicle, and get out at its exit ([`People::set_out`]).
    seat_made: HashSet<u32>,
    /// Her camera: where it is and its heading, set each frame by the
    /// game; each person is in her view when they lie within 90 degrees
    /// of the heading, seen from above (0x822EC720). `None`: everyone is.
    pub camera: Option<(Vec3, Vec3)>,
    /// Riders killed aboard, set out at their seat's exit: they come into
    /// play there dead ([`People::killed_at_exit`]).
    dead_in: HashSet<u32>,
    /// Those aboard who came at her horn, to man her vehicle's guns
    /// ([`People::man_guns`]).
    gunners: HashSet<u32>,
    /// The `Accuracy` and `Honorable` of each who got in out of play
    /// ([`People::gunner_aims`]).
    aboard_aim: HashMap<u32, (f32, f32)>,
    active: HashSet<u32>,
    /// Live spawners sending from a list, by entity ([m2_engine::spawner_look]).
    looks: HashMap<u32, m2_engine::spawner_look::Live>,
    /// Spawners whose last look sent one, waiting for [People::populate].
    ready: HashSet<u32>,
    /// Spawners done until their owner wakes again (off or used up).
    used_up: HashSet<u32>,
    /// The spawners whose owner is awake and whose layer is in.
    awake: HashSet<u32>,
    /// The vehicles' live spawners in each list of the pool they share
    /// with the people's ([`crate::traffic`]).
    pub vehicle_pool: [usize; 4],
    /// The path groups' people after their first, and what each is of.
    group: Vec<SpawnPoint>,
    group_of: HashMap<u32, GroupPlace>,
    groups_made: u32,
    /// Spawners whose one waits only for a model.
    loading_model: HashSet<u32>,
    /// What each spawner asked for, had made, and why nothing is out.
    spawn_log: crate::spawn_log::SpawnLog,
    /// Those asleep out of her reach, by spawn entity ([`Asleep`]).
    asleep: HashMap<u32, Asleep>,
    /// How many have woken again where they slept, for the log.
    woken: u32,
    /// The `Distance`s the scripts gave (`Object.SetHibernationDistance`),
    /// metres, by entity: the game fills it.
    pub set_distances: HashMap<u32, f32>,
    /// Each spawner's draw from its list for its next send, kept while
    /// it waits for a model.
    picks: HashMap<u32, usize>,
    /// The live spawners' kinds (the 360's four lists,
    /// [`SPAWNER_CAPS`]), by spawn entity.
    live_kind: HashMap<u32, usize>,
    /// Hardpoint and seat spawners' owners' health (most, left), by
    /// owner entity, as the game last gave it; `None`: the port doesn't
    /// know it ([`m2_engine::spawner_look::Owner::of`]).
    pub owners: HashMap<u32, Option<(f32, f32)>>,
    /// Those owners' hardpoints (owner entity, name hash), world place
    /// and turn, as the game last gave them: `None` where the owner's
    /// model has loaded without one of that name (the 360's start fails);
    /// absent while the port can't tell.
    pub hardpoints: HashMap<(u32, u32), Option<(Vec3, Quat)>>,
    /// The emplaced gun she mans: its spawner sends nobody into the seat
    /// she is in.
    pub her_gun: Option<u32>,
    /// The owners of the spawners that sent someone since last taken, for
    /// `DangerousBuilding.OccupiedBuildingSpawnCallback`
    /// (`m2_game::mission::Mission::spawner_sent`).
    pub spawned_by: Vec<u32>,
    /// The squads the layers place ([`m2_engine::population::Squad`]),
    /// by entity.
    pub squads: HashMap<u32, m2_engine::population::Squad>,
    /// The squad each `SpawnerType` 3 spawner picked for the one it sent.
    squad_picks: HashMap<u32, u32>,
    /// Spawners started this step whose record sets word 104: their spawn
    /// place, rotation and owner, for their `WindowSpawner` decal
    /// ([`m2_engine::decals::window_decal`]; the game drains it).
    pub window_decals: Vec<(Vec3, Quat, u32)>,
    /// The pick decks (modes 2 to 4): per owner (`false`) or per list
    /// (`true`).
    decks: HashMap<(bool, u32), Option<m2_engine::spawner_look::Deck>>,
    /// Where each spawner's spawn entity stands with the scripts'
    /// changes (its owner, group, state and chance), from the world's
    /// index ([`m2_engine::world::WorldIndex::spawner_slots`]).
    pub spawner_slots: HashMap<u32, SpawnerSlot>,
    /// The layers' anchors by entity: the radius a placed person is held
    /// within about their place ([`m2_engine::world::WorldIndex::anchors`]).
    pub layer_anchors: HashMap<u32, f32>,
    /// Their `AnchorResetDist`s, by entity
    /// ([`m2_engine::world::WorldIndex::anchor_resets`]).
    pub layer_anchor_resets: HashMap<u32, f32>,
    /// What the scripts changed of each object's attached spawners, by
    /// the object ([`People::tweak_spawners`]).
    spawner_records: HashMap<u32, SpawnerRecord>,
    /// Anchors the scripts gave, by entity (`Ai.Anchor`): theirs when
    /// they stand, too.
    anchors: HashMap<u32, Anchor>,
    /// Each spawner's roll against its chance of staying out, by spawn
    /// entity: made once, and again after its object's record changes.
    spawner_rolls: HashMap<u32, f32>,
    /// How many passers-by the traffic zone where she is asks for (its
    /// people count, [`m2_engine::population::DensityZone`]).
    pub walker_cap: usize,
    /// Passers-by the people placer put out on the roads
    /// ([`crate::roads::RoadTraffic`]), each with the seconds it has
    /// waited to come in (-1 once in).
    placed: Vec<(SpawnPoint, f32)>,
    rng: Rng,
    /// Civilian panic ([`m2_engine::civ_panic`]): seconds left in which
    /// unforced alerts are ignored, after a forced one (0x831342CC);
    /// seconds to the civilians' next brain choice; the crowd's panic
    /// share at the last update and seconds since its last cue.
    panic_block: f32,
    panic_choice: f32,
    crowd_share: f32,
    crowd_since: f32,
    /// Where the camera is and the way it looks, for how well she sees a
    /// fleeing civilian (set by the game each frame).
    pub panic_view: Option<(Vec3, Vec3)>,
    /// The enhanced, smarter soldiers' settings (off: the original's).
    pub smarter: SmarterAi,
    /// The armour class of what she is in, 1 to 4 (`ObjectHint`'s
    /// `Armor`: 1 on foot or in a car, 2 a helicopter or a light truck, 3
    /// the APCs, 4 the tanks): what soldiers' weapons are worth against
    /// her goes by it ([`Npc::weapon_worths`]). 0 (unset) is taken as 1.
    /// From how far she can be heard, metres: her own `Audibility` as
    /// she moves, or her vehicle's.
    pub her_audibility: f32,
    /// Where her horn sounds while she holds it ([`HORN`]).
    pub horn: Option<Vec3>,
    /// The event stimuli alive now, and the noise each one made
    /// ([`m2_engine::stimulus`]).
    pub stimuli: m2_engine::stimulus::Store,
    /// The vehicle she drives (its record number), while she drives one:
    /// soldiers on to her chase it ([`m2_engine::ai_goals::chase`]).
    pub her_driving: Option<u32>,
    /// That vehicle's body, which does not hide her ([`LineTo::Her`]).
    pub her_body: Option<m2_engine::VehicleId>,
    /// The vehicles moving near the people this frame: where, how fast,
    /// half their width ([`Self::vehicles_near`]).
    pub moving_vehicles: Vec<(Vec3, Vec3, f32)>,
    /// The vehicles a soldier may take to chase her: each one's index
    /// among the scene's vehicles, where it is, and the entrance he goes
    /// to ([`UsableVehicle`]).
    pub usable_vehicles: Vec<UsableVehicle>,
    /// Soldiers who boarded a vehicle this frame: his spawn and the
    /// vehicle's index, for the scene to seat him and hand it to the
    /// pursuit's drivers.
    pub boarded: Vec<(Option<u32>, usize, Option<&'static str>)>,
    /// The AI's time budget a frame ([`m2_engine::ai_goals::Budget`]).
    pub budget: m2_engine::ai_goals::Budget,
    /// Minds the budget skipped, since the start (log).
    pub skipped: u64,
    /// Sighting calls made, since the start (log).
    pub sighting_calls: u64,
    /// Chatter lines posted this update, for [`People::take_posts`].
    posts: Vec<LinePost>,
    /// The object deaths posted as stimuli: what each was, by event id.
    deaths: HashMap<u32, Destroyed>,
    /// Answers said, since the start (log).
    pub answers_said: u64,
    /// Each kind's own chatter table, by its place in `kinds`: civilians'
    /// voices ([`People::set_chatter`]).
    kind_chatter: Vec<Option<m2_assets::chatter::ChatterTable>>,
    /// The civilian casualties not yet told to the scripts
    /// ([`People::take_casualties`]).
    casualties: Vec<Casualty>,
    /// Each army's chatter table ([`People::set_chatter`]).
    chatter: HashMap<&'static str, m2_assets::chatter::ChatterTable>,
    /// Her hero's word for the chatter keys (`Jen`, `Chris`, `Mattias`).
    pub her_word: Option<u32>,
    /// Where she is this update, for whether a line is heard by her.
    her_now: Option<Vec3>,
    pub noise: m2_engine::stimulus::Noise,
    /// Soldiers who noticed an event stimulus, by its kind (each soldier
    /// once an event), for the log and the measurement.
    pub noticed: std::collections::HashMap<m2_engine::stimulus::EventKind, u32>,
    /// Her faction record hides her (a disguise, flag 0x1000000): both her
    /// radii are 0 ([`m2_engine::stimulus::hidden_radii`]).
    pub her_hidden: bool,
    /// From how far she can be seen, metres: her vehicle's `Visibility`
    /// while she drives one that has one.
    pub her_visibility: Option<f32>,
    pub target_armour: u32,
    /// What soldiers near her have been at (for checking).
    pub idle: IdleTally,
    /// Why calm people near her have not noticed her, for the log.
    unnoticed: UnnoticedLog,
    /// What shouldn't happen to anyone (for checking).
    pub checks: Checks,
    /// Each person template's mixer profile, by name, lower case
    /// ([`m2_engine::world::Templates::mixer_profiles`]).
    pub mixer_profiles: HashMap<String, u32>,
    /// Whose voice each look has ([`m2_engine::world::Templates::voices`]).
    pub voices: m2_engine::chatter_lines::VoicesByLook,
    /// The chatter tables [`voices`](Self::voices) names, by asset hash
    /// ([`People::set_chatter`]).
    voice_tables: HashMap<u32, m2_assets::chatter::ChatterTable>,
    /// The kinds said to have had a line to say and no table to say it
    /// from (log).
    voiceless: HashSet<usize>,
    /// What each template that is handed a weapon carries, by its name in
    /// lower case ([`carried`]).
    pub carried: HashMap<String, Carried>,
    /// The looks spawned so far, each by kind and parts picked (for
    /// checking: each new one is said once).
    pub looks_seen: HashSet<(usize, Vec<usize>)>,
    /// The factions (the faction manager's abbreviations, `Vza`, `All`) the
    /// scripts have hostile to her, as they last said
    /// ([`People::set_hostile`]); `None` before they have: then only the
    /// Venezuelans fight.
    pub hostile: Option<HashSet<&'static str>>,
    /// How the factions regard each other ([`People::set_relations`]).
    relations: HashMap<(&'static str, &'static str), f32>,
    /// Those set for one person ([`People::set_own_relations`]).
    own_relations: HashMap<(Regards, Regards), f32>,
    /// Who drives each vehicle, both by guid, while any relation is set
    /// for one person ([`People::set_own_relations`]).
    pub vehicle_drivers: HashMap<u32, u32>,
    /// The armies' vehicles about, for those at war with them to see;
    /// their order may change, so a soldier's hold on one lasts a look.
    pub vehicle_subjects: Vec<VehicleSubject>,
    /// What she carries, for her threat to soldiers; `None` is
    /// [`HER_ON_FOOT`].
    pub her_arms: Option<Arms>,
    /// The game's damage table, for what each target takes of a
    /// soldier's weapons (their worth, [`Npc::weapon_worths`]).
    pub damage_table: Option<m2_engine::tuning::DamageTable>,
    /// Her row of it: her vehicle's `ModifierKey` while she drives one,
    /// else `Hero`'s.
    pub her_row: Option<u32>,
    /// The minds that had records last update, by number, and those that
    /// went or were reset at it ([`take_dropped_minds`](Self::take_dropped_minds)).
    sensing: HashSet<u32>,
    dropped_minds: Vec<u32>,
    /// The scripts' objects made priority targets (`Ai.SetPriorityTarget`),
    /// by guid.
    pub priority: std::collections::HashSet<u32>,
    /// As the templates have it.
    authored: HashMap<(&'static str, &'static str), f32>,
    /// Rounds between the armies since the start: fired, hit, killed.
    pub war_tally: (u32, u32, u32),
    /// Until the war's next log line, seconds.
    war_log: f32,
    /// The faction she passes for, disguised in its vehicle
    /// ([`People::set_disguise`]).
    pub disguised_as: Option<&'static str>,
    /// Factions she provoked (hurt one of theirs): their soldiers fight her
    /// for this many seconds more ([`PURSUIT_SECONDS`]), but not while she
    /// passes for one of theirs.
    pub pursuit: HashMap<&'static str, f32>,
    /// What she did to the factions' people since the mission last took
    /// them ([`People::take_infractions`]), for their reporters.
    pub infractions: Vec<Infraction>,
    /// Deeds of hers not yet perceived ([`People::witness`]).
    deeds: Vec<Infraction>,
    /// The car she drives, as an index into what [`People::traffic`] is
    /// given: its hits on people are her deeds.
    pub her_car: Option<usize>,
    /// Whether [`People::witness`] has said it is tallying.
    witness_told: bool,
}

/// Soldier-seconds near her, by what the soldiers were at (for checking
/// soldiers who stand about in a fight): those on alert within
/// `FIRE_RANGE` of her shooting (a round within [`STILL_AFTER`]),
/// moving, or neither, with her in sight or not; and those not on alert
/// within [`UNAWARE_RANGE`] with her in sight.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct IdleTally {
    pub fighting: f32,
    pub shooting: f32,
    pub moving: f32,
    pub still_seen: f32,
    pub still_unseen: f32,
    pub unaware: f32,
}

/// A soldier who hasn't fired for this long, seconds, isn't shooting (his
/// longest pause between bursts is 1.7 s).
const STILL_AFTER: f32 = 3.0;
/// How near her a calm soldier who could see her counts, metres.
const UNAWARE_RANGE: f32 = 30.0;

impl IdleTally {
    /// The tally in a line.
    pub fn line(&self) -> String {
        format!(
            "soldier-seconds near her: {:.0} fighting ({:.0} shooting, {:.0} moving, {:.0} still with her in sight, {:.0} still without); {:.0} calm with her in sight",
            self.fighting,
            self.shooting,
            self.moving,
            self.still_seen,
            self.still_unseen,
            self.unaware
        )
    }

    fn count(&mut self, physics: &Physics, n: &Npc, threat: Vec3, dt: f32) {
        if !n.alive || !n.soldier || !n.landed {
            return;
        }
        let d = n.character.position.distance(threat);
        if n.alert && d < FIRE_RANGE {
            self.fighting += dt;
            let speed = Vec2::new(n.character.velocity.x, n.character.velocity.z).length();
            if n.since_shot < STILL_AFTER {
                self.shooting += dt;
            } else if speed > 0.3 {
                self.moving += dt;
            } else if n.sees_her(physics, threat, true) {
                self.still_seen += dt;
            } else {
                self.still_unseen += dt;
            }
        } else if !n.alert && d < UNAWARE_RANGE && n.sees_her(physics, threat, true) {
            self.unaware += dt;
        }
    }
}

/// Calm people of an army hostile to her, near her on foot: why each has
/// not noticed her, for the log (a playtest: soldiers of a
/// base let her stand among them, and the log did not say why). One line
/// a person at most each [`UNNOTICED_EVERY`]. For checking only.
#[derive(Debug, Default)]
struct UnnoticedLog {
    /// How long each has stood so, by his number, and whether it was said.
    near: HashMap<u32, (f32, bool)>,
}

/// A person is logged once he has been calm within [`UNAWARE_RANGE`] of
/// her for this long, seconds, and again no sooner than after
/// [`UNNOTICED_EVERY`] more.
const UNNOTICED_AFTER: f32 = 3.0;
const UNNOTICED_EVERY: f32 = 15.0;

impl UnnoticedLog {
    /// `n` for `dt` seconds more, she at `threat`, his army `hostile` to
    /// her or not: the line, when it is time for one.
    fn step(
        &mut self,
        physics: &Physics,
        n: &Npc,
        hostile: bool,
        threat: Vec3,
        dt: f32,
    ) -> Option<String> {
        let d = n.character.position.distance(threat);
        if !hostile || !n.alive || !n.landed || n.alert || d > UNAWARE_RANGE {
            self.near.remove(&n.shooter);
            return None;
        }
        let (t, said) = self.near.entry(n.shooter).or_default();
        *t += dt;
        if *t
            < if *said {
                UNNOTICED_EVERY
            } else {
                UNNOTICED_AFTER
            }
        {
            return None;
        }
        (*t, *said) = (0.0, true);
        Some(format!(
            "unnoticed: {:08x} of {} at {:.1} is calm {d:.0} m from her: {}",
            n.spawn.unwrap_or(0),
            n.faction.unwrap_or("no army"),
            n.character.position,
            n.why_unnoticed(physics, threat)
        ))
    }
}

/// Seconds over which turning on the spot fades by half, for
/// [`Checks`]: someone who turns a whole circle and more standing still
/// within a few seconds is spinning (one turn to face somewhere is half
/// a circle at most).
const SPIN_FADE: f32 = 2.0;
/// How deep in the sea someone's feet may be before they count as stood
/// in it, metres (a wade at the water's edge is fine).
const WET: f32 = 1.0;

/// Seconds after being placed in which a fall's hurt or a death is logged
/// (`spawn-fall:`). Invented, for checking only.
pub const SPAWN_WATCH: f32 = 10.0;

/// Placed this high above the ground or more, m, a person's drop is logged
/// (`spawn-drop:`). Invented, for checking only.
pub const SPAWN_DROP_LOG: f32 = 0.5;

/// Placed this far under the surface they are put on or more, m, a
/// person's lift onto it is logged (`spawn-lift:`): onto the top of
/// something they were in or under. Invented, for checking only.
const SPAWN_LIFT_LOG: f32 = 0.5;

/// How far over or under their feet the floor a person is placed on may
/// lie, m, for [`floor_under_roof`] (invented).
const FLOOR_BY_FEET: f32 = 0.5;

/// The floor by the feet of someone `height` tall placed at `p`, if they
/// have room to stand on it: then what is over them is a roof, not ground
/// they were placed into.
///
/// From the 360 code: a person is made where they are put, with no look
/// for the ground (0x823FE2A0, 0x82176F38, 0x821831B0), so one in a cage
/// stays in it. The port's look starts 2 m over their feet, to lift those
/// placed into the ground (invented), and took a lower roof for the ground:
/// Carmona, waking in his cage, was stood on top of it (#1760).
fn floor_under_roof(physics: &Physics, p: Vec3, height: f32) -> Option<f32> {
    let from = p + Vec3::Y * FLOOR_BY_FEET;
    let (d, _) = physics.cast_ray(from, -Vec3::Y, 2.0 * FLOOR_BY_FEET)?;
    let floor = from.y - d;
    // From just over the floor, so as not to meet it.
    physics
        .cast_ray(p.with_y(floor + 0.05), Vec3::Y, (height - 0.05).max(0.0))
        .is_none()
        .then_some(floor)
}

/// Over the run: everyone placed, those placed [`SPAWN_DROP_LOG`] or more
/// up, the highest placed (cm), and the people a fall hurt or killed
/// within [`SPAWN_WATCH`] of being placed (each once; deaths by gunfire
/// not counted). For `--spawn-check`.
static SPAWNS: [std::sync::atomic::AtomicU32; 4] = [
    std::sync::atomic::AtomicU32::new(0),
    std::sync::atomic::AtomicU32::new(0),
    std::sync::atomic::AtomicU32::new(0),
    std::sync::atomic::AtomicU32::new(0),
];

/// Most people hurt or killed soon after being placed for
/// `--spawn-check` to pass. Invented: "a handful".
pub const SPAWN_CHECK_MOST_HURT: u32 = 3;

/// The `--spawn-check` line for the run so far: how many were placed, how
/// many up in the air and how high, and how many were hurt or killed
/// within [`SPAWN_WATCH`]; PASS while that is at most
/// [`SPAWN_CHECK_MOST_HURT`] of at least one placed.
pub fn spawn_check_line() -> String {
    use std::sync::atomic::Ordering::Relaxed;
    let [placed, up, highest, hurt] = [0, 1, 2, 3].map(|i| SPAWNS[i].load(Relaxed));
    let ok = placed > 0 && hurt <= SPAWN_CHECK_MOST_HURT;
    format!(
        "spawn-check: {placed} placed, {up} of them {SPAWN_DROP_LOG} m or more above the ground (highest {:.2} m), \
         {hurt} hurt or killed by a fall within {SPAWN_WATCH} s: {}",
        highest as f32 / 100.0,
        if ok { "PASS" } else { "FAIL" }
    )
}
/// How high above the sea someone looks down for deep water under them
/// before a step, metres (invented, with the stop itself:
/// [`Npc::move_dry`]).
const SEA_LOOK: f32 = 8.0;
/// How far from where they are sent a swimmer stops, metres: the combat
/// mover's arrival (squared distance 0.1, 0x822CB340).
const ARRIVED: f32 = 0.316;
/// How far the test harness's shore search looks ([`shore`]): rings of
/// [`SHORE_WAYS`] points at these radii, metres. Invented; only the
/// `--swim-ashore` harness uses it.
const SHORE_RINGS: [f32; 6] = [3.0, 6.0, 12.0, 24.0, 48.0, 96.0];
const SHORE_WAYS: usize = 16;
/// How far over the water the shore's ground is looked down for, metres.
const SHORE_LOOK_HIGH: f32 = 30.0;
/// How far over a swimmer's origin the way to a shore is looked along,
/// metres: about his chest, over the water (invented).
const SHORE_CLEAR_UP: f32 = 0.6;

/// How deep the water at `water` is over the ground under `at`, metres
/// (infinite with no ground under), and the ground's height.
fn depth_under(physics: &Physics, at: Vec3, water: f32) -> (f32, Option<f32>) {
    let top = at.y.max(water) + 1.0;
    let ground = physics
        .cast_ray(at.with_y(top), Vec3::NEG_Y, 400.0)
        .map(|(d, _)| top - d);
    (ground.map_or(f32::INFINITY, |g| water - g), ground)
}

/// The nearest point to `at` where a swimmer of `radius` stands up (ground
/// more than `radius` over the water, or dry ground), looking out
/// ring by ring ([`SHORE_RINGS`]); within a ring, the first found going
/// round from +z, of those with nothing but climbable ground in the way
/// at the swimmer's chest short of the last metre (by the first contract's river, one
/// aimed through a bank's rocks swam 0.5 m/s against them). `None` if
/// there is none within the last ring.
pub(crate) fn shore(physics: &Physics, at: Vec3, radius: f32) -> Option<Vec3> {
    SHORE_RINGS.iter().find_map(|&r| {
        (0..SHORE_WAYS).find_map(|k| {
            let a = k as f32 / SHORE_WAYS as f32 * std::f32::consts::TAU;
            let way = Vec3::new(a.sin(), 0.0, a.cos());
            let p = at + way * r;
            // Looked down on from well above (a bank higher than the
            // water). Where the 360 stands a swimmer: ground holding the
            // swim shape more than its radius over the water
            // ([m2_engine::on_foot::swim::leaves_water]).
            let (stands, ground) = match physics.water_at(p.x, p.z) {
                Some(w) => {
                    let (depth, ground) = depth_under(physics, p.with_y(w + SHORE_LOOK_HIGH), w);
                    (ground.is_some() && depth < -radius, ground)
                }
                None => (true, None),
            };
            if !stands {
                return None;
            }
            // Nothing in the way at chest height, along the ground up to
            // it, short of the last metre.
            let chest = at + Vec3::Y * SHORE_CLEAR_UP;
            let to = p.with_y(ground.unwrap_or(p.y)) + Vec3::Y * SHORE_CLEAR_UP;
            let along = to - chest;
            let reach = (along.length() - 1.0).max(0.1);
            if physics
                .cast_ray(chest, along.normalize_or_zero(), reach)
                .is_some()
            {
                return None;
            }
            Some(p)
        })
    })
}
/// Seconds without getting nearer the next point of a route the scripts
/// gave before a runner counts as stuck.
const STALL: f32 = 3.0;
/// Seconds a runner on such a route gets no nearer its next point before
/// going over or through what stops them (invented).
const ROUTE_STALL: f32 = 1.5;

/// What shouldn't happen to people, tallied (for checking, playtest 8):
/// spinning on the spot, standing in the sea, and runners the scripts
/// sent along a route not getting to its end. Each by the spawn entities
/// it happened to, and person-seconds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Checks {
    pub spinning: f32,
    pub spinners: HashSet<u32>,
    /// Aiming at her behind him, the drawn body flipping (person-seconds,
    /// and who).
    pub aim_behind: f32,
    pub aimed_behind: HashSet<u32>,
    pub wet: f32,
    pub wetted: HashSet<u32>,
    /// Swimming (person-seconds, and who): out of their depth, not stood
    /// in it.
    pub swum: f32,
    pub swimmers: HashSet<u32>,
    /// Runners sent along a route, those who got to its end, and those
    /// who stuck on the way (once each).
    pub sent: HashSet<u32>,
    pub arrived: HashSet<u32>,
    pub stuck: HashSet<u32>,
}

impl Checks {
    /// The tally in a line.
    pub fn line(&self) -> String {
        format!(
            "people checks: spinning {:.1} s ({} people), aiming behind {:.1} s ({} people), in water {:.1} s ({} people), swimming {:.1} s ({} people); runners {} sent, {} at their route's end, {} stuck on the way",
            self.spinning,
            self.spinners.len(),
            self.aim_behind,
            self.aimed_behind.len(),
            self.wet,
            self.wetted.len(),
            self.swum,
            self.swimmers.len(),
            self.sent.len(),
            self.arrived.len(),
            self.stuck.len()
        )
    }

    /// Counts `n`'s tick: they faced `facing` before it, and the sea is at
    /// `sea`.
    fn count(&mut self, n: &mut Npc, facing: f32, sea: Option<f32>, dt: f32) {
        let fade = 0.5f32.powf(dt / SPIN_FADE);
        n.spun *= fade;
        if !n.alive || !n.landed {
            n.spun = 0.0;
            return;
        }
        let id = n.spawn.unwrap_or(u32::MAX);
        let speed = Vec2::new(n.character.velocity.x, n.character.velocity.z).length();
        if speed < 0.3 {
            let turn = (n.facing - facing + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
                - std::f32::consts::PI;
            n.spun += turn.abs();
        }
        // Aiming at her behind him (more than a right angle off the way he
        // faces): the aim pose turns his drawn body onto her, which flips
        // there (his clip at 14:00).
        if let Some(aim) = n.rig.aim {
            let ahead = n.rig.locomotion.as_ref().map_or(Vec2::Y, |l| l.forward);
            let off = (aim.x.atan2(aim.z) - ahead.x.atan2(ahead.y) + std::f32::consts::PI)
                .rem_euclid(std::f32::consts::TAU)
                - std::f32::consts::PI;
            if off.abs() > std::f32::consts::FRAC_PI_2 {
                self.aim_behind += dt;
                if self.aimed_behind.insert(id) {
                    eprintln!(
                        "people check: {id:08x} aims at her behind him at {:.1}",
                        n.character.position
                    );
                }
            }
        }
        if n.spun > std::f32::consts::TAU {
            self.spinning += dt;
            if self.spinners.insert(id) {
                eprintln!(
                    "people check: {id:08x} spins on the spot at {:.1} ({})",
                    n.character.position,
                    n.doing()
                );
            }
        }
        if n.swimming() {
            self.swum += dt;
            self.swimmers.insert(id);
        } else if n.climbing <= 0.0 && sea.is_some_and(|s| n.character.position.y < s - WET) {
            self.wet += dt;
            if self.wetted.insert(id) {
                eprintln!(
                    "people check: {id:08x} stands in the sea at {:.1} ({})",
                    n.character.position,
                    n.doing()
                );
            }
        }
        if std::mem::take(&mut n.reached) && self.arrived.insert(id) {
            eprintln!(
                "people check: {id:08x} at its route's end, {:.1}",
                n.character.position
            );
        }
        if let Brain::Route { route, next } = &n.brain {
            self.sent.insert(id);
            let d = (route[*next] - n.character.position).with_y(0.0).length();
            if n.route_stall > STALL && self.stuck.insert(id) {
                eprintln!(
                    "people check: {id:08x} stuck on its route at {:.1}, {:.1} m short of point {} of {}",
                    n.character.position,
                    d,
                    next + 1,
                    route.len()
                );
            }
        }
    }
}

/// The weapons a template's `EquipmentLink`s hand its people.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Carried {
    pub gun: Option<HandGun>,
    pub launcher: Option<NpcLauncher>,
}

/// Every template that hands its people a gun or a launcher, by its name
/// in lower case (the lowest id's, where several share one). A template
/// not here hands them neither.
pub fn carried(db: &m2_engine::world::Templates) -> HashMap<String, Carried> {
    let mut ids: Vec<(&u32, &String)> = db.names.iter().collect();
    ids.sort_unstable();
    let mut out: HashMap<String, Carried> = HashMap::new();
    for (&id, name) in ids {
        let gun = db.rifle_of(id).map(|(_, g)| g);
        let launcher = db.launcher_of(id);
        if gun.is_some() || launcher.is_some() {
            let own = out.entry(name.to_ascii_lowercase()).or_default();
            own.gun = own.gun.or(gun);
            own.launcher = own.launcher.or(launcher);
        }
    }
    out
}

/// Who a spawn stands as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Who {
    /// A kind; whether they fight; which of a spawner's list they are, if
    /// sent out by one.
    Kind {
        kind: usize,
        fights: bool,
        listed: Option<usize>,
    },
    /// Their model (or a spawner's pick's) is loading.
    Waiting,
    /// Nobody: a vehicle's spawn, a person of no model, another army's.
    Nobody,
}

/// Whether a person of template or entity name `name` is a Venezuelan
/// (`VZ Soldier`, `VZ Tank Crew`): they fight. For people in a
/// template's own model, where [`role_for`]'s vehicle words don't apply.
fn venezuelan(name: &str) -> bool {
    name.to_ascii_lowercase().starts_with("vz ")
}

/// The faction a person of template or entity name `name` is of, as the
/// faction manager (`MrxFactionManager`) abbreviates it: `Vza` (`VZ
/// Soldier`), `All` (`Allied Soldier`), `Chi` (`Chinese Soldier`), `Gur`
/// (`Guerilla Soldier`), `Oil` (`OC Soldier`), `Pir` (`Pirate ..`).
/// From samples: the faction manager's `sFactionTemplate`s (`Allied`,
/// `China`, `Guerilla`, `OC`, `Pirate`, `VZ`) and the layers' person
/// templates, which begin with them (inferred: a template's own faction
/// link isn't read).
pub fn faction_of(name: &str) -> Option<&'static str> {
    let n = name.to_ascii_lowercase();
    [
        ("vz ", "Vza"),
        ("allied ", "All"),
        ("chinese ", "Chi"),
        ("china ", "Chi"),
        ("guerilla ", "Gur"),
        ("guerrilla ", "Gur"),
        ("oc ", "Oil"),
        ("pirate ", "Pir"),
    ]
    .into_iter()
    .find_map(|(prefix, f)| n.starts_with(prefix).then_some(f))
}

/// An attitude over this is friendly (the bands' +33,
/// `docs/fidelity/ai-minds.md`).
pub const FRIENDLY_ABOVE: f32 = 33.0;

/// Something she did to one of a faction's people or things, for its
/// witnesses to tally ([`People::witness`]) and report
/// ([`m2_game::report`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Infraction {
    /// The faction, as [`faction_of`] has it.
    pub faction: &'static str,
    /// The deed event: [`m2_engine::infractions::DAMAGE`] (her vehicle
    /// meeting them), [`m2_engine::infractions::DESTROY`] (their death or
    /// wreck), [`m2_engine::infractions::HIJACK`] (her taking a vehicle).
    pub event: u32,
    /// The event's own amount (1, or a contact's
    /// [`m2_engine::infractions::crash_amount`]).
    pub amount: f32,
    /// What the victim is, for the amount.
    pub target: m2_engine::infractions::Victim,
    /// Where the victim was.
    pub at: Vec3,
    /// How far the deed's stimulus is perceived from, metres.
    pub heard: f32,
    /// The victim's spawn entity, if a layer's person.
    pub victim: Option<u32>,
    /// How many of the faction's people perceived and tallied it.
    pub witnesses: usize,
}

impl Infraction {
    /// A deed against a person: their death (heard as the death queue's
    /// object event, from [`m2_engine::stimulus::OBJECT_EVENT_HEARD`]) or
    /// her vehicle's hit (a person's contact of size
    /// [`m2_engine::infractions::PERSON_CONTACT_SIZE`], heard from 50 m,
    /// [`m2_engine::stimulus::crash_radii`]).
    pub fn person(faction: &'static str, event: u32, at: Vec3, victim: Option<u32>) -> Self {
        use m2_engine::{infractions as inf, stimulus as st};
        let heard = if event == inf::DESTROY {
            st::OBJECT_EVENT_HEARD
        } else {
            st::crash_radii(inf::PERSON_CONTACT_SIZE, st::CRASH_DIAGONAL).0
        };
        Self {
            faction,
            event,
            amount: 1.0,
            target: inf::Victim::Person,
            at,
            heard,
            victim,
            witnesses: 0,
        }
    }

    /// The kind it is tallied as.
    pub fn kind(&self) -> m2_engine::infractions::Kind {
        m2_engine::infractions::Kind::of(
            self.event,
            self.target == m2_engine::infractions::Victim::Person,
        )
    }
}

/// The faction's label as the faction manager names it (`Object.HasLabel`
/// with its `sFactionTemplate`: `OC`, `Allied`) from [`faction_of`]'s
/// abbreviation.
pub fn faction_label(f: &str) -> &'static str {
    match f {
        "All" => "Allied",
        "Chi" => "China",
        "Gur" => "Guerilla",
        "Oil" => "OC",
        "Pir" => "Pirate",
        _ => "VZ",
    }
}

/// The guid of the faction [`faction_of`] abbreviates, as the scripts know
/// it: its template's name hash ([`m2_game::api::FACTIONS`]).
pub fn faction_guid(f: &str) -> u32 {
    m2_assets::name_hash(faction_label(f))
}

/// The faction a faction template names (`OC`, as `Pg.GetGuidByName`
/// takes it, in any case: templates are kept in lower case),
/// the other way from [`faction_label`].
pub fn faction_by_label(label: &str) -> Option<&'static str> {
    Some(match label.to_ascii_lowercase().as_str() {
        "allied" => "All",
        "china" => "Chi",
        "guerilla" => "Gur",
        "oc" => "Oil",
        "pirate" => "Pir",
        "vz" => "Vza",
        _ => return None,
    })
}

/// What one unit of an infraction (`Ai.AddInfraction`'s amount, kind 6)
/// takes from an attitude to her, before the faction's multiplier: the
/// 360's 80 (0x820BAF98, 0x822DD4D8).
pub const INFRACTION_COST: f32 = 80.0;
/// How recently a person must have sensed her to note an infraction the
/// scripts add, seconds (their record's +0x8C below 0.5: 0x820D9EDC,
/// 0x822F6FB8).
pub const INFRACTION_SEEN_WITHIN: f32 = 0.5;
/// Her army as the faction manager names it (`GetRelation(f, "Pmc")`).
pub const PMC: &str = "Pmc";
/// How far a person at a post may be pushed from their spot before they
/// walk back to it, metres (0x822B1BD0 against 1.0, 0x820BAEE8, squared).
pub const LIVING_WORLD_SLACK: f32 = 1.0;

/// Seconds the soldiers of a faction she provoked fight her: the first of
/// the pursuit level times the faction manager sets
/// (`Pg.SetPursuitLevelTimes(120, 300)`, from the scripts; which level is
/// which is inferred).
pub const PURSUIT_SECONDS: f32 = 120.0;

/// Whether spawn `s` (a `target` of a mission's or not) is in its
/// template's own model but left out: of those who don't fight, a story
/// character (a one-word template, `Carmona`) and an army's soldier (one
/// with an `Ai` of a faction, [`faction_of`]) stand, not a passer-by
/// (`GR Defender` without one).
fn left_out(s: &SpawnPoint, target: bool) -> bool {
    let names = [s.template.as_deref(), Some(s.name.as_str())];
    let fights = target || names.iter().flatten().any(|n| venezuelan(n));
    let army = s.ai.is_some() && names.iter().flatten().any(|n| faction_of(n).is_some());
    s.model.is_some() && !fights && !army && s.template.as_deref().is_some_and(|t| t.contains(' '))
}

/// The role a name asks for when it is a Venezuelan's (`VZ Heavy ..`):
/// the catalogue's model for soldiers whose template has none of its own.
/// Spawns of vehicles, targets, buildings and other armies ask for none.
fn role_for(name: &str) -> Option<&'static str> {
    let n = name.to_ascii_lowercase();
    let other = [
        "amx30", "scorpion", "hind", "m151", "boat", "target", "_bld_", "heli", "tank", "truck",
    ];
    if other.iter().any(|w| n.contains(w)) || !n.starts_with("vz ") {
        return None;
    }
    // A "mook" is a plain VZ soldier (their `Health` of 75), not a death
    // squad's.
    Some(if n.contains("deathsquad") {
        "vz_hum_deathsquad"
    } else if n.contains("heavy") || n.contains("elite") {
        "vz_hum_soldierelite"
    } else {
        "vz_hum_soldier"
    })
}

/// Whether someone whose feet are at `local`, in a vehicle's space, with
/// their proxy capsule `(radius, height)` (their template's
/// `_HumanPhysics`), is in the way of its hull `(lo, hi)`: the capsule's
/// box meets the hull's. Inferred: the 360 finds the contact between the
/// proxy and the hull's shapes; here both are taken as their boxes.
pub fn in_ram(local: Vec3, (radius, height): (f32, f32), (lo, hi): (Vec3, Vec3)) -> bool {
    let (blo, bhi) = (
        local - Vec3::new(radius, 0.0, radius),
        local + Vec3::new(radius, height, radius),
    );
    bhi.cmpge(lo).all() && blo.cmple(hi).all()
}

/// A proxy capsule's radius and whole height, from its motion record.
pub fn capsule(m: &m2_engine::on_foot::HumanMotion) -> (f32, f32) {
    (
        m.capsule_radius,
        m.capsule_height.max(2.0 * m.capsule_radius),
    )
}

/// A person's proxy mass, kg: `_HumanPhysics` `Mass`'s registered default
/// (0x823EAE98); the person templates' own are not read for people.
pub const PERSON_MASS: f32 = 100.0;

impl People {
    /// A way for `npc` to the goal he asked for (0x822C1520: at his own
    /// width, 1.5 m high on foot), through the path search vehicles use
    /// ([`m2_engine::path_search`], manager 0x822E7CE0). None found, he
    /// goes straight at the goal. Inferred: his width is his capsule's
    /// (the 360 reads his own box's x extent, +0x2AC - +0x2A0).
    #[cfg(test)]
    fn find_way(physics: &Physics, hints: crate::pursuers::Hints<'_>, npc: &mut Npc) {
        npc.route.asked = false;
        let Some(goal) = npc.route.goal else { return };
        let size = m2_engine::path_search::Size {
            width: 2.0 * npc.character.radius,
            height: SEARCH_HEIGHT,
        };
        let mut world = OnFoot { physics, hints };
        npc.route.way =
            m2_engine::path_search::find(&mut world, size, npc.character.position, goal);
    }

    /// The search manager's tick (0x822E7CE0): the searches asked for
    /// begin, then each one under way is given [`search_steps`] steps,
    /// a step at a time, and the tick stops once [`PATH_TIME`] is spent
    /// (checked after each step); the next tick goes on from where this
    /// one stopped. A search that ends gives its person his way (or none:
    /// he goes straight at the goal). Inferred: the order. The 360 sorts
    /// its searches by a value of each (not traced); here the turn goes
    /// round the people.
    fn serve_paths(&mut self, physics: &Physics, hints: crate::pursuers::Hints<'_>) {
        let t0 = std::time::Instant::now();
        for npc in &mut self.npcs {
            if !std::mem::take(&mut npc.route.asked) {
                continue;
            }
            let Some(goal) = npc.route.goal else { continue };
            let size = m2_engine::path_search::Size {
                width: 2.0 * npc.character.radius,
                height: SEARCH_HEIGHT,
            };
            let mut world = OnFoot { physics, hints };
            npc.route.pending = Some(Box::new(m2_engine::path_search::Pending::begin_on_foot(
                &mut world,
                size,
                npc.character.position,
                goal,
            )));
            self.path_stats.begun += 1;
        }
        let n = self.npcs.len();
        let mut left = self
            .npcs
            .iter()
            .filter(|n| n.route.pending.is_some())
            .count();
        let mut stepped = 0;
        let mut spent = false;
        for k in 0..n {
            let i = (self.path_next + k) % n;
            if spent {
                self.path_next = i;
                break;
            }
            let npc = &mut self.npcs[i];
            let Some(p) = npc.route.pending.as_mut() else {
                continue;
            };
            let mut world = OnFoot { physics, hints };
            let mut over = None;
            for _ in 0..search_steps(t0.elapsed(), left) {
                let (done, used) = p.step(&mut world, 1);
                stepped += used;
                spent = t0.elapsed() > PATH_TIME;
                if done.is_some() {
                    over = done;
                    break;
                }
                if spent {
                    break;
                }
            }
            left -= 1;
            if let Some(way) = over {
                if way.is_some() {
                    self.path_stats.found += 1;
                } else {
                    self.path_stats.none += 1;
                }
                npc.route.way = way;
                npc.route.pending = None;
                self.path_next = (i + 1) % n;
            } else {
                self.path_next = i;
            }
        }
        let took = t0.elapsed();
        let st = &mut self.path_stats;
        st.steps += stepped;
        st.time += took;
        st.most_steps = st.most_steps.max(stepped);
        st.most_time = st.most_time.max(took);
        st.ticks += 1;
    }

    /// While he heads for a cover spot, his claim on it is made again each
    /// update from where he is, for its first
    /// [`m2_engine::ai_cover::CLAIM_AGE`] seconds (0x822C7CF0 ->
    /// 0x822EDA60); refused, the spot goes into his list for 10 s and he
    /// has none. Not ported: the sweep re-check (0x822CC840) in the same
    /// window, and what happens past the window (read as: the claim stands).
    fn renew_cover_claim(
        claims: &mut m2_engine::ai_cover::Claims,
        owner: u32,
        npc: &mut Npc,
        dt: f32,
    ) {
        let (Some(spot), Some((object, age))) = (npc.cover_spot, npc.cover_claim) else {
            npc.cover_claim = None;
            return;
        };
        if age > m2_engine::ai_cover::CLAIM_AGE {
            return;
        }
        npc.cover_claim = Some((object, age + dt));
        if !claims.claim(owner, object, npc.character.position, spot) {
            eprintln!(
                "people: {:08x} drops cover at {spot:.1}: claimed by another",
                npc.spawn.unwrap_or(u32::MAX)
            );
            npc.destination_refused(spot);
            npc.cover_spot = None;
            npc.cover_claim = None;
        }
    }

    /// The kind of the catalogue's model a name's role asks for
    /// ([`role_for`]), for soldiers whose template has no model of its own.
    pub fn kind_for(&self, name: &str) -> Option<usize> {
        let role = role_for(name)?;
        self.kinds.iter().position(|k| !k.named && k.role == role)
    }

    /// What template `template`, drawn as kind `kind`, is handed: its gun,
    /// or, with no gun, its launcher (the "VZ Deathsquad (Mook) w/ RPG").
    /// Nothing where the data names neither. That a launcher beside a gun
    /// is left out here is the port's own limit, as before.
    fn weapons_of(&self, kind: usize, template: &str) -> (Option<HandGun>, Option<NpcLauncher>) {
        let own = self
            .carried
            .get(&template.to_ascii_lowercase())
            .copied()
            .unwrap_or_default();
        let gun = self.kinds[kind].gun.or(own.gun);
        (gun, own.launcher.filter(|_| gun.is_none()))
    }

    /// Whether `npcs[i]` is a woman (her model's role or template says
    /// so: `civ_hum_*female`).
    pub fn is_woman(&self, i: usize) -> bool {
        self.npcs
            .get(i)
            .and_then(|n| self.kinds.get(n.kind))
            .is_some_and(|k| k.role.to_ascii_lowercase().contains("female"))
    }

    /// The kind a vehicle's rider of template `template` is drawn as: its
    /// own model `model` when it has one (asked for the first time; `None`
    /// until it is in), else its name's role ([`kind_for`](Self::kind_for)).
    pub(crate) fn rider_kind(&mut self, template: &str, model: Option<u32>) -> Option<usize> {
        match model {
            Some(m) if !self.refused.contains(&(m, template.to_owned())) => self.own(template, m),
            _ => self.kind_for(template),
        }
    }

    /// The kind of template `template` in its own model `model`, once
    /// that is in; asks for the model the first time.
    fn own(&mut self, template: &str, model: u32) -> Option<usize> {
        if let Some(k) = self
            .kinds
            .iter()
            .position(|k| k.named && k.role == template)
        {
            return Some(k);
        }
        let key = (model, template.to_owned());
        if !self.refused.contains(&key) && self.asked.insert(key.clone()) {
            self.wanted.push(key);
        }
        None
    }

    /// Someone of the scripts' own, `guid` (template `template`, its own
    /// model `model`), stands at `at` facing `facing` as they have them:
    /// the HQ's starter out of her seat for her briefing. Brought in
    /// (in the looks `outfit`, if given) the first time; moved and turned
    /// after. They don't fight or run (a story character). False when
    /// their kind isn't in yet.
    pub(crate) fn stand_scripted(
        &mut self,
        guid: u32,
        template: &str,
        model: Option<u32>,
        outfit: Option<Vec<bool>>,
        at: Vec3,
        facing: f32,
    ) -> bool {
        if let Some(n) = self.npcs.iter_mut().find(|n| n.spawn == Some(guid)) {
            if n.character.position.distance(at) > 0.25 || (n.facing - facing).abs() > 0.01 {
                n.character.velocity = Vec3::ZERO;
                n.facing = facing;
                n.brain = Brain::Post { facing };
            }
            return true;
        }
        let Some(kind) = self.rider_kind(template, model) else {
            return false;
        };
        let mut n = Npc::new(
            kind,
            &self.kinds[kind].rig,
            at,
            facing,
            Brain::Post { facing },
            Some(guid),
        );
        n.outfit = outfit.unwrap_or_else(|| self.dress_as(kind, template));
        n.voice = self.voice_of(kind, template, &n.outfit);
        n.held = true;
        // Unarmed and not fighting (inferred: the scripts give the HQ's
        // starters no weapon).
        n.soldier = false;
        n.gun = None;
        eprintln!("people: {template} ({guid:#x}) stands at {at:.1}, as the scripts have them");
        self.npcs.push(n);
        true
    }

    /// The scripts moved `guid`, one [`People::stand_scripted`] stands: at
    /// once if in play, else they come in where the scripts have them.
    pub(crate) fn move_standing(&mut self, guid: u32, at: Vec3) {
        if let Some(n) = self.npcs.iter_mut().find(|n| n.spawn == Some(guid)) {
            n.moved_to(at);
        }
    }

    /// A soldier of the scripts' own, `guid` (template `template`, its own
    /// model `model`), on foot at `at`: a soldier delivery's, set down by
    /// `Ai.Deploy`. Brought into play the first time as one of their
    /// template's faction, running any route the scripts already gave
    /// them ([`People::walk`]: an outpost's rushers); moved after. False
    /// when their kind isn't in yet.
    ///
    /// They fight her as a layer's person does ([`People::refresh_sides`]):
    /// when their faction does, or as a mission's target, but not while she
    /// passes for one of that faction. From the 360 code: a pair of sides
    /// with no relation record is at 0, or 100 when both come from the same
    /// one (`Relation_Get` 0x822F0440), and only one below -33 is hostile
    /// (0x82163CE0, `docs/fidelity/ai-minds.md`). Before, everyone brought in so fought
    /// her: Fiona, out of her seat for a talk, shot at her through it.
    pub(crate) fn bring_scripted(
        &mut self,
        guid: u32,
        template: &str,
        model: Option<u32>,
        at: Vec3,
    ) -> bool {
        if let Some(n) = self.npcs.iter_mut().find(|n| n.spawn == Some(guid)) {
            n.moved_to(at);
            return true;
        }
        let Some(kind) = self.rider_kind(template, model) else {
            return false;
        };
        let brain = match (self.following.get(&guid), self.routes.get(&guid)) {
            (Some(&near), _) => Brain::Follow { near },
            (None, Some(route)) => Brain::Route {
                route: route.clone(),
                next: 0,
            },
            (None, None) => Brain::Post { facing: 0.0 },
        };
        let mut n = Npc::new(kind, &self.kinds[kind].rig, at, 0.0, brain, Some(guid));
        n.outfit = self.dress_as(kind, template);
        n.voice = self.voice_of(kind, template, &n.outfit);
        n.soldier = true;
        n.template = Some(template.to_owned());
        n.faction = faction_of(template);
        let side_fights = n.faction.is_some_and(|f| self.fights_for(f));
        let target =
            self.mission_soldiers.contains(&guid) && !n.faction.is_some_and(|f| self.passes_for(f));
        if !side_fights && !target {
            n.soldier = false;
            n.steady = n.faction.is_none();
        }
        (n.gun, n.launcher) = self.weapons_of(kind, template);
        eprintln!(
            "people: the scripts' {template} ({guid:#x}) comes into play at {at:.1}, side {}, {}",
            n.faction.unwrap_or("none"),
            if n.soldier {
                "fights her"
            } else {
                "doesn't fight her"
            }
        );
        self.npcs.push(n);
        true
    }

    /// The scripts' own `guid` ([`People::stand_scripted`]) is no longer
    /// on foot (back in a seat, or gone).
    pub(crate) fn unstand_scripted(&mut self, physics: &mut Physics, guid: u32) {
        self.npcs.retain(|n| {
            if n.spawn != Some(guid) {
                return true;
            }
            if let Some(doll) = n.ragdoll {
                physics.remove_ragdoll(doll);
            }
            false
        });
    }

    /// Whether faction `f` takes her for one of its own: she is disguised in
    /// its vehicle. Then none of it fights her, whatever she did to it before.
    /// On the 360 a mind that perceives a disguised player judges by its
    /// relation to the player's vehicle (0x822D57A8), read in place of its own
    /// feeling (0x822CED18), and drops a target that relation does not let it
    /// attack (0x822E0D68). Its own feeling is kept and counts again after.
    /// Left out: there one who already had her as a person for a target, with
    /// her in a zone of his faction, keeps it a while
    /// (`docs/fidelity/gaps/provoked-faction-and-disguise.md`).
    fn passes_for(&self, f: &str) -> bool {
        self.disguised_as == Some(f)
    }

    /// Whether soldiers of faction `f` fight her now: their faction is
    /// hostile to her (the scripts' attitudes; before they say, only the
    /// Venezuelans), or she provoked them a while ago ([`PURSUIT_SECONDS`]);
    /// but not while she passes for one of theirs, provoked or not.
    pub fn fights_for(&self, f: &str) -> bool {
        !self.passes_for(f) && self.at_odds(f)
    }

    /// Whether soldiers of faction `f` fight her when she passes for none of
    /// them: [`fights_for`](Self::fights_for) but for her disguise.
    fn at_odds(&self, f: &str) -> bool {
        self.hostile_faction(f) || self.pursuit.contains_key(f)
    }

    /// Whether faction `f` is hostile to her by the scripts' attitudes
    /// (before they say, only the Venezuelans).
    fn hostile_faction(&self, f: &str) -> bool {
        match &self.hostile {
            Some(set) => set.contains(f),
            None => f == "Vza",
        }
    }

    /// Whether `n`, alert to her, does not walk after her as a fighter does:
    /// he is empty-handed, of an army not hostile to her, no target of the
    /// scripts', and his attitude to her is above
    /// [`m2_engine::ai_investigate::INVESTIGATES_AT`]. He turns to her where
    /// he stands, or, following her ([`Brain::Follow`]), goes on following.
    /// ChiCon001's VIP, made a fighter by the port's pursuit
    /// ([`PURSUIT_SECONDS`]), went to look for her and walked off his roof.
    ///
    /// Inferred, not the 360's rule: there a mind above that attitude turns
    /// to a noise and one at or below it goes to look (0x822DAFD0), but
    /// only one with a percept of the source is judged so; with none he
    /// goes to look however friendly. That he has one of her, that his
    /// attitude is his army's relation to her PMC until he has his own
    /// (0x822D5948), and that he does not walk after her once he has seen
    /// her either, are assumed. So is that a follower follows through it:
    /// the 360's role gives up on a hostile leader (0x822D12A8). The armed
    /// are as before (`docs/fidelity/gaps/vip-walks-off-roof.md`).
    fn keeps_his_place(&self, n: &Npc) -> bool {
        let Some(f) = n.faction else { return false };
        let attitude = n.her_attitude.map_or(self.relation(f, PMC), |a| a.0);
        !n.armed()
            && !self.hostile_faction(f)
            && !n.spawn.is_some_and(|s| self.mission_soldiers.contains(&s))
            && !m2_engine::ai_investigate::investigates(attitude)
    }

    /// The factions hostile to her, as the scripts' attitudes now have
    /// them (asked of the faction manager once a second, `crate::mission`): their
    /// soldiers about fight her, the rest's stand down.
    pub fn set_hostile(&mut self, hostile: HashSet<&'static str>) {
        if self.hostile.as_ref() != Some(&hostile) {
            eprintln!("people: factions hostile to her now {hostile:?}");
            self.hostile = Some(hostile);
            self.refresh_sides();
        }
    }

    /// The faction she passes for in its vehicle ([`crate::disguise`]):
    /// its soldiers stand down while it holds, those she provoked too.
    pub fn set_disguise(&mut self, faction: Option<&'static str>) {
        if self.disguised_as != faction {
            eprintln!("people: she passes for {faction:?}");
            self.disguised_as = faction;
            self.refresh_sides();
        }
    }

    /// How the factions regard each other, from the templates'
    /// `Relationship` records: the two armies' relation, -100 to 100, by
    /// the manager's abbreviations, the rest left out.
    pub fn set_authored_relations(&mut self, records: &[(String, String, f32)]) {
        if !self.authored.is_empty() {
            return;
        }
        let relations = records
            .iter()
            .filter_map(|(a, b, r)| Some(((faction_by_label(a)?, faction_by_label(b)?), *r)))
            .collect();
        self.authored = relations;
        self.set_relations(HashMap::new());
    }

    /// What the scripts set of how the factions regard each other, over
    /// the templates' ([`set_authored_relations`](Self::set_authored_relations)):
    /// the 360's `Ai.SetRelation` writes the same table. A pair the
    /// scripts have at 0 here is one they never set (`Ai.GetRelation`
    /// answers 0 for those), and keeps the templates' value.
    pub fn set_relations(&mut self, set: HashMap<(&'static str, &'static str), f32>) {
        let mut relations = self.authored.clone();
        relations.extend(set.into_iter().filter(|(_, r)| *r != 0.0));
        if self.relations != relations {
            let mut hostile: Vec<_> = relations
                .iter()
                .filter(|(_, r)| m2_engine::ai_target::attacks(**r))
                .map(|(pair, _)| *pair)
                .collect();
            hostile.sort_unstable();
            eprintln!("people: armies at war now {hostile:?}");
            self.relations = relations;
        }
    }

    /// Whether faction `a`'s people may attack faction `b`'s: how `a`
    /// regards `b`, each way apart (0x822F0440 takes the pair in order).
    fn at_war(&self, a: &str, b: &str) -> bool {
        a != b && m2_engine::ai_target::attacks(self.relation(a, b))
    }

    /// Whether faction `f` and her PMC stand against each other: the
    /// chatter's `Hostile`, a relation below 0 (0x822F0A70, sign tested at
    /// 0x82254450), not low enough to attack ([`Self::at_war`]). Inferred:
    /// either way round counts; the 360 asks hers to the target.
    pub fn hostile_to_pmc(&self, f: &str) -> bool {
        self.relation(PMC, f) < 0.0 || self.relation(f, PMC) < 0.0
    }

    /// How faction `a` regards faction `b`, -100 to 100; 0 for a pair
    /// nobody set (0x822F0440 answers 0 for those).
    fn relation(&self, a: &str, b: &str) -> f32 {
        self.relations
            .iter()
            .find(|((x, y), _)| *x == a && *y == b)
            .map_or(0.0, |(_, r)| *r)
    }

    /// What the scripts set between one person and an army or another
    /// person (`Ai.SetRelation`), in order, by their guids.
    pub fn set_own_relations(&mut self, own: HashMap<(Regards, Regards), f32>) {
        if self.own_relations != own {
            eprintln!("people: {} relations set for one person", own.len());
            self.own_relations = own;
        }
    }

    /// How the one of guid `from` (of army `side`) regards the one of guid
    /// `to` (of army `f`), where the scripts set it for either of them
    /// alone: each tried before their army, the one regarded first (from
    /// the 360 code, 0x822F02C0).
    fn own_relation(
        &self,
        (from, side): (Option<u32>, &'static str),
        (to, f): (Option<u32>, &'static str),
    ) -> Option<f32> {
        if self.own_relations.is_empty() {
            return None;
        }
        let sides = |g: Option<u32>, army| [g.map(Regards::One), Some(Regards::Army(army))];
        let to = sides(to, f);
        sides(from, side)
            .into_iter()
            .flatten()
            .flat_map(|a| to.into_iter().flatten().map(move |b| (a, b)))
            .find_map(|pair| self.own_relations.get(&pair).copied())
    }

    /// Whether person `i` may attack the one of guid `who`, of army `f`:
    /// as the scripts set it for that person alone, else as any of `f`.
    fn hostile_to(&self, i: usize, who: Option<u32>, f: &'static str) -> bool {
        let n = &self.npcs[i];
        n.faction
            .and_then(|side| self.own_relation((n.spawn, side), (who, f)))
            .map_or_else(|| self.hostile(i, f), m2_engine::ai_target::attacks)
    }

    /// Whether person `i` may attack those of army `f` now: by their own
    /// attitude to it once they have perceived one of them, else by their
    /// army's relation.
    fn hostile(&self, i: usize, f: &str) -> bool {
        let n = &self.npcs[i];
        match n.attitudes.iter().find(|(x, _)| *x == f) {
            Some((_, a)) => a.attacks(),
            None => n.faction.is_some_and(|side| self.at_war(side, f)),
        }
    }

    /// Person `i` perceives one of army `f`: a new attitude to it takes
    /// the relation as it is (0x822D5948).
    fn perceive(&mut self, i: usize, f: &'static str) {
        let Some(side) = self.npcs[i].faction else {
            return;
        };
        if side != f && !self.npcs[i].attitudes.iter().any(|(x, _)| *x == f) {
            let a = m2_engine::ai_target::Attitude::new(self.relation(side, f));
            self.npcs[i].attitudes.push((f, a));
        }
    }

    /// The scripts add an infraction against her (`Ai.AddInfraction(her,
    /// faction, amount)`): from the 360 code (0x823137C8, 0x822F6FB8), each
    /// person of `faction` (any, for `None`) whose record of her was
    /// merged under [`INFRACTION_SEEN_WITHIN`] seconds ago notes it (kind
    /// 6), and their attitude to her drops by `amount` times
    /// [`INFRACTION_COST`] (0x822DD4D8, with the faction's multiplier,
    /// 1 unless set), kept within -100..100 (0x822D52E0). How many noted
    /// it. AllCon003 turns China on her this way (100); a munitions
    /// pickup of another faction's crate, by 5 (`MrxMunitionsPickup`).
    pub fn add_infraction(&mut self, faction: Option<&str>, amount: f32) -> usize {
        let mut noted = 0;
        for i in 0..self.npcs.len() {
            let n = &self.npcs[i];
            let Some(side) = n.faction else { continue };
            if !n.alive
                || faction.is_some_and(|f| f != side)
                || !n
                    .senses
                    .get(HER)
                    .is_some_and(|r| r.since_update < INFRACTION_SEEN_WITHIN)
            {
                continue;
            }
            let start = m2_engine::ai_target::Attitude::new(self.relation(side, PMC));
            let n = &mut self.npcs[i];
            n.tally
                .add(m2_engine::infractions::Kind::SpecialEvent, amount);
            let was = n.her_attitude.unwrap_or(start);
            n.her_attitude = Some(m2_engine::ai_target::Attitude(
                (was.0 - amount * INFRACTION_COST).clamp(-100.0, 100.0),
            ));
            noted += 1;
        }
        if noted > 0 {
            eprintln!(
                "people: an infraction of {amount} against her, noted by {noted} of {}",
                faction.unwrap_or("every faction")
            );
            self.refresh_sides();
        }
        noted
    }

    /// Each person's attitudes follow their army's relations, `dt`
    /// seconds on (0x822DE240 then 0x822D5948).
    fn calm(&mut self, dt: f32) {
        // Their attitude to her too, toward their faction's relation to
        // the PMC; no longer attacking, they stand down.
        let mut calmed = false;
        for i in 0..self.npcs.len() {
            let (Some(side), Some(mut a)) = (self.npcs[i].faction, self.npcs[i].her_attitude)
            else {
                continue;
            };
            let was = a.attacks();
            a.think(self.relation(side, PMC), dt);
            calmed |= was && !a.attacks();
            self.npcs[i].her_attitude = Some(a);
        }
        if calmed {
            self.refresh_sides();
        }
        for i in 0..self.npcs.len() {
            let Some(side) = self.npcs[i].faction else {
                continue;
            };
            let mut attitudes = std::mem::take(&mut self.npcs[i].attitudes);
            for (f, a) in &mut attitudes {
                let was = a.attacks();
                a.think(self.relation(side, f), dt);
                if was && !a.attacks() {
                    eprintln!("war: a {side} soldier calms toward the {f}");
                }
            }
            self.npcs[i].attitudes = attitudes;
        }
    }

    /// From how far she can be seen now, metres.
    pub fn seen_at(&self) -> f32 {
        self.her_visibility.unwrap_or(ON_FOOT_VISIBILITY)
    }

    /// Those army `side` is at war with near `at`: people and vehicles,
    /// each with their number, where they are and their `Visibility`.
    pub fn foes_of(&self, side: &'static str, at: Vec3) -> Vec<(u32, Vec3, f32)> {
        let mut foes: Vec<(u32, Vec3, f32)> = self
            .npcs
            .iter()
            .filter(|n| n.alive && n.landed)
            .filter(|n| {
                n.faction.is_some_and(|f| {
                    self.own_relation((None, side), (n.spawn, f))
                        .map_or_else(|| self.at_war(side, f), m2_engine::ai_target::attacks)
                })
            })
            .map(|n| (n.shooter, n.chest(), n.ai.visibility))
            .chain(
                self.vehicle_subjects
                    .iter()
                    .enumerate()
                    .filter(|(_, v)| {
                        self.own_relation((None, side), (v.judged_by, v.faction))
                            .map_or_else(
                                || self.at_war(side, v.faction),
                                m2_engine::ai_target::attacks,
                            )
                    })
                    .map(|(i, v)| (VEHICLES + i as u32, v.at, v.visibility)),
            )
            .collect();
        foes.sort_by(|a, b| a.1.distance(at).total_cmp(&b.1.distance(at)));
        foes.truncate(FOE_LOOKS);
        foes
    }

    /// How many on foot count for the combat music: those hostile to her
    /// whose percept of her is strong, up to
    /// [`m2_engine::ai_sense::STRONG_TIME`] after they last saw or heard
    /// her (0x822DD7C8).
    pub fn aware_of_her(&self) -> u32 {
        self.npcs
            .iter()
            .filter(|n| n.alive && n.soldier && n.strongly_aware())
            .count() as u32
    }

    /// Civilians within `reach` of `at` are flagged to panic (the 360's
    /// AIPed messages, 0x82305550, flagging by 0x82304DE8): `forced` for a
    /// shot or an impact, after which unforced alerts (damage, a panic
    /// spreading) are ignored for [`civ_panic::FORCED_BLOCK`] seconds.
    /// Those already in a long flee aren't flagged again.
    ///
    /// [`civ_panic::FORCED_BLOCK`]: m2_engine::civ_panic::FORCED_BLOCK
    pub fn alert_civilians(&mut self, at: Vec3, reach: f32, forced: bool) {
        if !forced && self.panic_block > 0.0 {
            return;
        }
        for n in &mut self.npcs {
            // On the ground plane (0x82304D28).
            let far = (n.character.position - at).with_y(0.0).length();
            if n.can_panic() && n.panic_run.is_none() && far < reach {
                n.panic_flag = Some(at);
            }
        }
        if forced {
            self.panic_block = m2_engine::civ_panic::FORCED_BLOCK;
        }
    }

    /// A shot fired at `at` or an impact there (`event` its chatter,
    /// [`SHOT_CHATTER`] or [`IMPACT_CHATTER`]): civilians within 20 m are
    /// flagged to panic, by force, and each posts the event (0x82305438,
    /// 0x823052A0). `Impact` is heard within 50 m; the shot's reach is
    /// inferred to be the chatter's own 50 m, and what the 360 names as
    /// either's target is not traced, so lines that test one are not said.
    pub fn fright(&mut self, at: Vec3, event: u32) {
        let reach = m2_engine::civ_panic::SHOT_REACH;
        self.alert_civilians(at, reach, true);
        for i in 0..self.npcs.len() {
            let n = &self.npcs[i];
            if n.can_panic() && (n.character.position - at).with_y(0.0).length() < reach {
                let facts = m2_engine::chatter_lines::Facts {
                    speaker_tag: self.speaker_tag(i),
                    ..Default::default()
                };
                self.post(i, event, &facts, None, m2_engine::chatter::RADIUS, 0);
            }
        }
    }

    /// The civilians hurt since the last call each post a line about
    /// themselves: `Damage` alive, `Destroy` killed, heard within 50 m
    /// (the damage's own chatter, 0x822882C0, read for PR 1654; the dying's
    /// `Destroy` set also in `Chatter_OnDeaths` 0x82253040). She is the
    /// second object where the hit was hers (inferred, as
    /// [`People::remark_struck`]).
    fn cry_out(&mut self) {
        use m2_engine::chatter_lines::{DAMAGE, DESTROY};
        for i in 0..self.npcs.len() {
            let Some(hers) = self.npcs[i].cry.take() else {
                continue;
            };
            let (me, alive) = (self.npcs[i].shooter, self.npcs[i].alive);
            let mut facts = self.chatter_facts(i, Some(me));
            if hers {
                facts.second = self.her_words();
            }
            let event = if alive { DAMAGE } else { DESTROY };
            let said = self.post_line(i, event, &facts, Some(me), m2_engine::chatter::RADIUS, 0);
            if let Some(c) = &mut self.npcs[i].casualty {
                c.cried = said;
            }
        }
    }

    /// The civilians' panic each update ([`m2_engine::civ_panic`]):
    ///
    /// - Damage over 5 to one of them alerts those within its reach
    ///   (0x82304D28), unforced.
    /// - At each brain choice (every [`PANIC_CHOICE`] seconds, invented:
    ///   the brain's cadence isn't traced), one flagged flees with a 60%
    ///   chance (0x82301360), for 25 to 35 s (0x823013D0).
    /// - Each flee's step (0x82301428): panic spreads within 10 m,
    ///   unforced; civilians within 30 m who aren't fleeing watch for 4
    ///   to 6 s (0x82304C30); the flee's view timers (0x82301500): it ends
    ///   once she has seen them without a break longer than 2, 5, 10 or 15
    ///   s by how well she sees them, or once it has run longer than 10,
    ///   10, 30 or 999 s. Inferred: which value of the 360's view flag
    ///   means seen (0x82303F90 is not read), and that seen is inside the
    ///   camera's cone. Not ported: at the two nearest levels, unseen over
    ///   4 s, the 360 posts them to a queue (0x8357F9B8: taken away,
    ///   inferred).
    /// - The crowd's cue (0x82300838) as the share fleeing passes 0.2 or
    ///   0.4, 2 s apart: logged (the scripts' queue isn't fed).
    fn panic_step(&mut self, focus: Vec3, dt: f32) {
        use m2_engine::civ_panic as cp;
        self.panic_block -= dt;
        self.panic_choice -= dt;
        self.crowd_since += dt;
        // Damage alerts.
        let mut alerts = Vec::new();
        for n in &mut self.npcs {
            let lost = n.last_hp - n.hp;
            n.last_hp = n.hp;
            if (n.can_panic() || !n.alive)
                && let Some(reach) = cp::damage_reach(lost)
            {
                alerts.push((n.character.position, reach));
            }
        }
        for (at, reach) in alerts {
            self.alert_civilians(at, reach, false);
        }
        // Brain choices.
        if self.panic_choice <= 0.0 {
            self.panic_choice = PANIC_CHOICE;
            for i in 0..self.npcs.len() {
                let Some(from) = self.npcs[i].panic_flag else {
                    continue;
                };
                if !self.npcs[i].can_panic() || self.npcs[i].panic_run.is_some() {
                    self.npcs[i].panic_flag = None;
                    continue;
                }
                if self.rng.next() > 1.0 - cp::FLEE_CHANCE {
                    let seconds = cp::flee_seconds(self.rng.next());
                    self.npcs[i].start_panic_run(from, seconds);
                    eprintln!(
                        "people: civilian {} panics and flees for {seconds:.1} s, {:.1} m from what frightened them",
                        self.npcs[i].uid,
                        self.npcs[i].character.position.distance(from)
                    );
                }
            }
        }
        // Each flee's step.
        let (eye, look) = self.panic_view.unwrap_or((focus, Vec3::ZERO));
        let cone = (cp::VIEW_CONE_DEGREES.to_radians() * 0.5).cos();
        let mut spread = Vec::new();
        let mut running = 0usize;
        let mut civilians = 0usize;
        for n in &mut self.npcs {
            if n.can_panic() {
                civilians += 1;
            }
            let Some(run) = &mut n.panic_run else {
                continue;
            };
            running += 1;
            run.age += dt;
            let to = n.character.position - eye;
            let d = to.length();
            let in_cone = d > 1e-3 && look != Vec3::ZERO && to.dot(look) / d >= cone;
            let level = cp::view_level(d, in_cone).min(3);
            if in_cone {
                run.seen += dt;
                run.unseen = 0.0;
            } else {
                run.unseen += dt;
                run.seen = 0.0;
            }
            if (run.seen > cp::SEEN_LIMIT[level] || run.age > cp::RUN_CAP[level])
                && let Some((_, left)) = &mut n.flee
            {
                *left = 0.0;
            }
            spread.push(n.character.position);
        }
        for at in &spread {
            self.alert_civilians(*at, cp::SPREAD, false);
            for i in 0..self.npcs.len() {
                let r = self.rng.next();
                let n = &mut self.npcs[i];
                let d = n.character.position.distance(*at);
                if n.can_panic()
                    && n.panic_run.is_none()
                    && n.watching.is_none()
                    && d < cp::WATCH_REACH
                    && d > 0.01
                {
                    n.watching = Some((*at, cp::watch_seconds(r)));
                }
            }
        }
        let share = if civilians == 0 {
            0.0
        } else {
            running as f32 / civilians as f32
        };
        if cp::crowd_cue(self.crowd_share, share, self.crowd_since) {
            self.crowd_since = 0.0;
            eprintln!("people: crowd panic cue at {share:.2} of the civilians fleeing");
        }
        self.crowd_share = share;
    }

    /// Person `i` fired from `from`: those of armies at war with theirs who
    /// hear it (within `reach`, whatever their `Hearing`: the 360's shot
    /// message, 0x822FA410) perceive the shooter, as if they had seen them.
    pub fn heard_shot(&mut self, i: usize, from: Vec3, reach: f32) {
        let (Some(side), by) = (self.npcs[i].faction, self.npcs[i].shooter) else {
            return;
        };
        let near: Vec<usize> = (0..self.npcs.len())
            .filter(|&j| j != i && self.npcs[j].alive)
            .filter(|&j| self.npcs[j].faction.is_some_and(|f| f != side))
            .filter(|&j| self.npcs[j].character.position.distance(from) < reach)
            .collect();
        for j in near {
            self.perceive(j, side);
            if self.hostile_to(j, self.npcs[i].spawn, side) {
                self.npcs[j].heard = Some(by);
            }
        }
    }

    /// Whether persons `i` and `j` are of armies at war.
    /// The minds that sense a signal of `scale` from `from` at `at`
    /// (0x822DE528): minds of war other than the caller (the handler
    /// drops its own), not hostile to it, that hear or see the stimulus
    /// through their own senses (heard within `scale x 40` m, seen within
    /// 1.2 times that). The 360 lets a mind react only where its attitude
    /// band toward the caller has flag 8 (`Attitude_FlagsFor`
    /// 0x82163CE0); which bands those are is not traced, so ours takes
    /// every band but hostile.
    fn hearers(&self, from: usize, at: Vec3, scale: f32) -> Vec<usize> {
        use m2_engine::ai_sense::{Subject, sense};
        let (heard, seen) = m2_engine::mind_timers::radii(scale);
        let call = Subject {
            position: at,
            visibility: seen,
            audibility: heard,
            person: false,
            object: true,
            forgotten: false,
        };
        (0..self.npcs.len())
            .filter(|&j| j != from && self.npcs[j].can_war() && !self.enemies(j, from))
            .filter(|&j| {
                sense(&self.npcs[j].sense_block(), &call, false, true).is_some_and(|r| r.perceived)
            })
            .collect()
    }

    /// Delivers sighting calls (0x822DE528, kind 0x18): each mind that
    /// hears the call ([`People::hearers`], loudness 0.8) counts the one
    /// it names as in sight for 0.9 s
    /// ([`m2_engine::ai_sense::SenseTable::tell_seen`]).
    fn hear_sighting_calls(&mut self, calls: &[(usize, Vec3, u32, Vec3)]) {
        use m2_engine::ai_sense::{Subject, sense};
        for &(from, at, who, target) in calls {
            let mut told = 0;
            for j in self.hearers(from, at, SIGHTING_CALL_SCALE) {
                let n = &mut self.npcs[j];
                let named = Subject {
                    position: target,
                    visibility: 1.0,
                    audibility: 0.0,
                    person: who == HER || who < VEHICLES,
                    object: false,
                    forgotten: false,
                };
                if let Some(r) = sense(&n.sense_block(), &named, false, false) {
                    n.senses.tell_seen(who, r);
                    told += 1;
                }
            }
            self.sighting_calls += 1;
            if told > 0 {
                let side = self.npcs[from].faction.unwrap_or("no");
                eprintln!("minds: a {side} soldier calls out his target; {told} hear it");
            }
        }
    }

    /// Takes the chatter tables people's looks give them
    /// ([`People::voice_of`]) and, for those whose looks give none, each
    /// army's from the templates' `ChatterSet`s (once): the table of the army's soldier template (`VZ Soldier`,
    /// `Allied Soldier`, ...; inferred: the port keeps no template for
    /// each person, so his army's soldier stands for him). A civilian has
    /// their own template's, where they stand in its model.
    pub fn set_chatter(&mut self, templates: &m2_engine::world::Templates) {
        // Each template's own table, for its civilians, as its kind comes.
        while let Some(kind) = self.kinds.get(self.kind_chatter.len()) {
            let table = templates
                .chatter_of
                .get(&kind.role.to_ascii_lowercase())
                .filter(|_| kind.named)
                .and_then(|h| templates.chatter_tables.get(h))
                .cloned();
            eprintln!(
                "voice: {:?}'s own chatter table: {} sets",
                kind.role,
                table.as_ref().map_or(0, |t| t.sets.len())
            );
            self.kind_chatter.push(table);
        }
        if !self.chatter.is_empty() {
            return;
        }
        self.voice_tables = templates
            .voices
            .tables()
            .filter_map(|h| Some((h, templates.chatter_tables.get(&h)?.clone())))
            .collect();
        eprintln!(
            "voice: {} chatter tables by people's looks",
            self.voice_tables.len()
        );
        for (side, name) in CHATTER_TEMPLATES {
            if let Some(t) = templates
                .chatter_of
                .get(name)
                .and_then(|h| templates.chatter_tables.get(h))
            {
                self.chatter.insert(side, t.clone());
            }
        }
    }

    /// The words true of her (`Merc`, `Hero` and 0xF5DB72BE for a
    /// `Human` tagged `Hero`; her hero's name).
    fn her_words(&self) -> Vec<u32> {
        use m2_engine::chatter_lines::TargetWord;
        [
            TargetWord::Merc.hash(),
            TargetWord::Hero.hash(),
            0xf5db_72be,
        ]
        .into_iter()
        .chain(self.her_word)
        .collect()
    }

    /// The words true of person `j` as her victim, for her own chatter
    /// table's `Destroy` sets ([`crate::sound::hero_event`]): `Civilians`
    /// for one who is not a soldier, else his faction's people, and
    /// `Soldier`.
    pub fn victim_words(&self, j: usize) -> Vec<u32> {
        self.npcs.get(j).map_or_else(Vec::new, victim_words)
    }

    /// The words true of person `j` to speaker `i` (`Chatter_TargetMatches`
    /// 0x82254450): `Self`, `Soldier` (or `Civilians` for one who is not,
    /// inferred), his faction's people, `Friend` or `Enemy`.
    fn person_words(&self, i: usize, j: usize) -> Vec<u32> {
        use m2_engine::chatter_lines::{TargetWord, faction_word};
        let m = &self.npcs[j];
        let mut words = Vec::new();
        if i == j {
            words.push(TargetWord::Myself.hash());
        }
        words.push(if m.soldier {
            TargetWord::Soldier.hash()
        } else {
            TargetWord::Civilians.hash()
        });
        if let Some(w) = m
            .faction
            .and_then(|f| CHATTER_TAGS.iter().find(|t| t.0 == f))
            .and_then(|t| faction_word(t.1))
        {
            words.push(w);
        }
        if i != j {
            words.push(if self.enemies(i, j) {
                TargetWord::Enemy.hash()
            } else {
                TargetWord::Friend.hash()
            });
        }
        words
    }

    /// Person `i`'s tag as a speaker: his army's, or `Civ` (inferred: it
    /// is a civilian's label, and key 5 tests the speaker's tags).
    fn speaker_tag(&self, i: usize) -> Option<u32> {
        let n = &self.npcs[i];
        match n.faction {
            Some(f) => CHATTER_TAGS
                .iter()
                .find(|t| t.0 == f)
                .map(|t| m2_assets::name_hash(t.1)),
            None => n.is_civilian().then(|| m2_assets::name_hash("Civ")),
        }
    }

    /// The chatter table person `i` speaks from: the one his looks give
    /// him, else his army's, or a civilian's own template's.
    fn table_of(&self, i: usize) -> Option<&m2_assets::chatter::ChatterTable> {
        let n = &self.npcs[i];
        if let Some(t) = n.voice.and_then(|h| self.voice_tables.get(&h)) {
            return Some(t);
        }
        match n.faction {
            Some(f) => self.chatter.get(f),
            None if n.is_civilian() => self.kind_chatter.get(n.kind)?.as_ref(),
            None => None,
        }
    }

    /// What person `i`'s chatter keys see of `who` as the target
    /// (0x821AC6F8): her words, or a person's ([`People::person_words`]);
    /// how he stands to them; his army's tag.
    fn chatter_facts(&self, i: usize, who: Option<u32>) -> m2_engine::chatter_lines::Facts {
        use m2_engine::chatter_lines::Facts;
        let n = &self.npcs[i];
        let speaker_tag = self.speaker_tag(i);
        let (target, hostile) = match who {
            Some(HER) => (
                self.her_words(),
                Some(n.alert || n.slot.who == Some(HER)).filter(|&h| h),
            ),
            Some(w) => match self.npcs.iter().position(|m| m.shooter == w) {
                Some(j) => (self.person_words(i, j), Some(self.enemies(i, j))),
                None => (Vec::new(), None),
            },
            None => (Vec::new(), None),
        };
        Facts {
            target,
            hostile,
            speaker_tag,
            ..Facts::default()
        }
    }

    /// Person `i` posts a chatter line for `event` (`Chatter_Post`
    /// 0x82253960) with `facts`, naming `who`, heard within `radius`,
    /// with `mode` for its hold's end: posted if he is alive, she is within
    /// `radius` (`ChatterList_AddInRange` 0x82253888) and some set of his
    /// table matches. Its line is chosen when it plays.
    fn post(
        &mut self,
        i: usize,
        event: u32,
        facts: &m2_engine::chatter_lines::Facts,
        who: Option<u32>,
        radius: f32,
        mode: u8,
    ) -> bool {
        self.npcs[i].alive && self.post_line(i, event, facts, who, radius, mode)
    }

    /// As [`post`](Self::post), the dying too.
    fn post_line(
        &mut self,
        i: usize,
        event: u32,
        facts: &m2_engine::chatter_lines::Facts,
        who: Option<u32>,
        radius: f32,
        mode: u8,
    ) -> bool {
        let n = &self.npcs[i];
        if self
            .her_now
            .is_none_or(|h| h.distance(n.character.position) > radius)
        {
            return false;
        }
        let Some(table) = self.table_of(i) else {
            let kind = n.kind;
            if self.voiceless.insert(kind)
                && let Some(k) = self.kinds.get(kind)
            {
                eprintln!(
                    "voice: {:?} (model {:08x}) has a line to say for {event:08x} and no chatter table",
                    k.role, k.model.hash
                );
            }
            return false;
        };
        let sets = m2_engine::chatter_lines::matching(table, event, facts);
        if sets.is_empty() {
            return false;
        }
        self.posts.push(LinePost {
            sets,
            at: n.character.position + Vec3::Y * 1.7,
            radius,
            priority: m2_engine::chatter_lines::priority(event),
            tag: LineTag {
                speaker: i,
                event,
                who,
                mode,
            },
        });
        true
    }

    /// The chatter lines posted since the last call.
    pub fn take_posts(&mut self) -> Vec<LinePost> {
        std::mem::take(&mut self.posts)
    }

    /// Remarks on first sightings (`Chatter_FromStimulus` 0x822D2B20, from
    /// 0x822DAEE8): `Spot` (0x7962CAF5) for one 10 m or more away,
    /// 0x939E5ED5 for one nearer, heard within 25 m (0x820F02E4), posted
    /// with mode 2: once the line's hold ends, [`People::line_ended`].
    fn remark_sightings(&mut self, spotted: &[(usize, u32, f32)]) {
        use m2_engine::mind_timers::{REMARK_939E, SPOT};
        for &(i, who, d) in spotted {
            let event = if d < SPOT_NEAR { REMARK_939E } else { SPOT };
            let facts = self.chatter_facts(i, Some(who));
            self.post(i, event, &facts, Some(who), SPOT_RADIUS, 2);
        }
    }

    /// A soldier's closing-in callout (0x822C53F8): his line for it, heard
    /// within 50 m, posted with mode 2.
    fn answer_callouts(&mut self) {
        use m2_engine::chatter_lines::Facts;
        use m2_engine::mind_timers::{ANSWER_RADIUS, CLOSING_IN};
        for i in 0..self.npcs.len() {
            if std::mem::take(&mut self.npcs[i].closing_in_said) {
                let facts = self.chatter_facts(i, None);
                let facts = Facts {
                    speaker_tag: facts.speaker_tag,
                    ..Facts::default()
                };
                self.post(i, CLOSING_IN, &facts, None, ANSWER_RADIUS, 2);
            }
        }
    }

    /// A line's hold has run out (`Chatter_TickTalking` 0x82253A58 to
    /// 0x822F9260): with mode 2 or 3, the speaker's remark step sends its
    /// stimulus (0x822DAA18; kind 0x60 through timer 8 for `Spot` and
    /// 0x939E5ED5, 0x68 through timer 9 for the closing-in callout), and
    /// each soldier who senses it answers (0x822DE528): 0x5BB12A5A about
    /// the one the line named, or 0xDC7060F2, heard within 50 m, mode 0.
    pub fn line_ended(&mut self, tag: LineTag) {
        use m2_engine::mind_timers::{ANSWER_RADIUS, UP, answer, remark_signal};
        let i = tag.speaker;
        let Some(sender) = remark_signal(tag.event, tag.mode) else {
            return;
        };
        if !self.npcs.get(i).is_some_and(|n| n.alive && n.can_war())
            || !self.npcs[i].stim_timers.emit(sender.timer, self.rng.next())
        {
            return;
        }
        let at = self.npcs[i].character.position + Vec3::Y * UP;
        let Some(line) = answer(sender.kind) else {
            return;
        };
        let mut said = 0;
        for j in self.hearers(i, at, sender.scale) {
            if !self.npcs[j].soldier {
                continue;
            }
            let facts = self.chatter_facts(j, tag.who.filter(|_| sender.kind == 0x60));
            if self.post(j, line, &facts, tag.who, ANSWER_RADIUS, 0) {
                said += 1;
            }
        }
        if said > 0 {
            eprintln!("minds: {said} answer a {:08x} line ({line:08x})", tag.event);
        }
        self.answers_said += said;
    }

    /// Those a vehicle struck who are still standing, each by the car's
    /// number in [`People::traffic`]: a contact stimulus tied to them
    /// (0x822F2AE0, kind 0x23) that each remarks on as `Damage`
    /// (`Chatter_FromStimulus`): himself the target, the vehicle's driver
    /// the second object (her, if she drives it; inferred: none for
    /// another's), the vehicle the third; heard within 50 m.
    fn remark_struck(&mut self, struck: &[(usize, usize)]) {
        use m2_engine::chatter_lines::{DAMAGE, TargetWord};
        for &(j, car) in struck {
            let mut facts = self.chatter_facts(j, Some(self.npcs[j].shooter));
            if self.her_car == Some(car) {
                facts.second = self.her_words();
            }
            facts.third = vec![TargetWord::Vehicle.hash()];
            let me = self.npcs[j].shooter;
            // This line for the hit, not another ([`People::cry_out`]).
            self.npcs[j].cry = None;
            let said = self.post(j, DAMAGE, &facts, Some(me), 50.0, 0);
            if let Some(c) = &mut self.npcs[j].casualty {
                c.cried = said;
            }
        }
    }

    /// One thrown out of his seat by her hijack (`Vehicle.HijackComplete`
    /// 0x82347AD8 to 0x822A39E8 to 0x822F2EC8): the first of them says
    /// `Hijack` about himself, she the second object, heard within 50 m.
    pub fn say_hijacked(&mut self, j: usize) {
        use m2_engine::chatter_lines::HIJACK;
        let Some(n) = self.npcs.get(j) else {
            return;
        };
        let me = n.shooter;
        let mut facts = self.chatter_facts(j, Some(me));
        facts.second = self.her_words();
        self.post(j, HIJACK, &facts, Some(me), 50.0, 0);
    }

    /// The newly dead, each as an object event (death queue 0x831B21C0
    /// to `Stimulus_PumpEvents` 0x822F2F90, kind 0x2B): heard within 40 m,
    /// seen within [`DEATH_SEEN`] (inferred: 4 x a person's box diagonal).
    fn post_deaths(&mut self) {
        for j in 0..self.npcs.len() {
            let n = &mut self.npcs[j];
            if n.alive || n.death_posted {
                continue;
            }
            n.death_posted = true;
            let at = n.character.position + Vec3::Y;
            let id = self.stimuli.object_event(at, DEATH_SEEN, 0.0);
            self.deaths.insert(id, Destroyed::Person(j));
        }
    }

    /// A vehicle wrecked at `at`: an object event like a death, with the
    /// words true of it (`words`), whether it is hers, and its riders' army.
    pub fn vehicle_destroyed(
        &mut self,
        at: Vec3,
        words: Vec<u32>,
        hers: bool,
        side: Option<&'static str>,
    ) {
        let id = self.stimuli.object_event(at, DEATH_SEEN, 0.0);
        self.deaths
            .insert(id, Destroyed::Vehicle { words, hers, side });
    }

    /// Minds that noticed an object's death remark on it as `Destroy`
    /// (`Chatter_FromStimulus` 0x822D2B20, the death's percept): the dead
    /// the target (inferred: the code names what 0x823F7B88 finds of the
    /// record's +0x48), no second object, heard within 50 m.
    fn remark_deaths(&mut self, noticed: &[(usize, m2_engine::stimulus::Event, f32)]) {
        use m2_engine::chatter_lines::{DESTROY, Facts};
        for &(i, e, _) in noticed {
            if e.kind != m2_engine::stimulus::EventKind::ObjectEvent {
                continue;
            }
            let Some(dead) = self.deaths.get(&e.id).cloned() else {
                continue;
            };
            let base = self.chatter_facts(i, None);
            let (facts, who) = match dead {
                Destroyed::Person(j) => {
                    let who = self.npcs[j].shooter;
                    (self.chatter_facts(i, Some(who)), Some(who))
                }
                Destroyed::Vehicle { words, hers, side } => {
                    let n = &self.npcs[i];
                    let hostile = if hers {
                        Some(n.alert || n.slot.who == Some(HER)).filter(|&h| h)
                    } else {
                        side.map(|f| n.faction.is_some_and(|me| me != f) && self.hostile(i, f))
                    };
                    (
                        Facts {
                            target: words,
                            hostile,
                            ..base
                        },
                        None,
                    )
                }
            };
            self.post(i, DESTROY, &facts, who, 50.0, 0);
        }
        self.deaths
            .retain(|id, _| self.stimuli.events.iter().any(|e| e.id == *id));
    }

    pub fn enemies(&self, i: usize, j: usize) -> bool {
        match (self.npcs[i].faction, self.npcs[j].faction) {
            (Some(a), Some(b)) => a != b && self.hostile_to(i, self.npcs[j].spawn, b),
            _ => false,
        }
    }

    /// Mind `i`'s look over its subjects when it does not fight: on its
    /// lanes (0x822DB5A8), each due subject measured by the sense query
    /// (0x822E89B0) after a sight line while the frame's
    /// ([`m2_engine::ai_target::LOOKS_PER_FRAME`], 0x822E8DF8) last, and
    /// merged into its records (0x822D6030); those it no longer finds age
    /// out (0x822DE240). `subjects` are (number, chest, `Visibility`,
    /// person, lane); `her` her chest and lane. Sight lines go
    /// to a person's [`SEEN_FROM`] height.
    fn look_about(
        &mut self,
        i: usize,
        physics: &Physics,
        subjects: &[(u32, Vec3, f32, bool, usize)],
        her: Option<(Vec3, usize)>,
        looks: &mut usize,
        dt: f32,
    ) {
        use m2_engine::ai_target::LOOKS_PER_FRAME;
        let n = &mut self.npcs[i];
        n.senses.tick(dt);
        n.her_remarked &= n.senses.knows(HER);
        let due = n.lanes.tick(dt);
        let known: Vec<u32> = n.senses.sighted().collect();
        let block = n.sense_block();
        let me = n.shooter;
        let mut keep = Vec::new();
        let her_subject = her.map(|(at, lane)| (HER, at, n.her_visibility, true, lane));
        for (who, at, visibility, person, lane) in subjects
            .iter()
            .copied()
            .filter(|s| s.0 != me)
            .chain(her_subject)
        {
            if !due[lane] {
                if known.contains(&who) {
                    keep.push(who);
                }
                continue;
            }
            *looks += 1;
            // A person is seen at their stance height, not their chest
            // (`Stimulus_HeadXform` 0x822F3F70, as in [`People::war`]).
            let seen_at = if person {
                at + Vec3::Y * (SEEN_FROM - CHEST)
            } else {
                at
            };
            let sees = if who == HER { Npc::sees_her } else { Npc::sees };
            if *looks > LOOKS_PER_FRAME || !sees(n, physics, seen_at, false) {
                continue;
            }
            let audibility = if who == HER { n.her_audibility } else { 0.0 };
            let subject = m2_engine::ai_sense::Subject {
                position: at,
                visibility,
                audibility,
                person,
                object: false,
                forgotten: false,
            };
            if let Some(r) = m2_engine::ai_sense::sense(&block, &subject, false, true) {
                n.senses.merge(who, r);
                keep.push(who);
            }
        }
        for w in known.iter().filter(|w| !keep.contains(w)) {
            n.senses.lose(*w);
        }
    }

    /// Armies fight each other: each fighter looks over whom they can see
    /// of the armies theirs is at war with, her too if theirs fights her,
    /// and goes for the one their attack slot settles on
    /// ([`m2_engine::ai_target`]).
    fn war(&mut self, physics: &Physics, threat: Option<Vec3>, dt: f32) {
        type Subject = (u32, &'static str, Vec3, f32, Arms, usize, Option<u32>);
        use m2_engine::ai_target::{LOOKS_PER_FRAME, lane};
        // Each subject's perception lane, by its speed (0x822F1198; how
        // new it is and the record's flags are not kept: taken as old
        // and unflagged).
        let lane_of = |speed: f32| lane(speed, f32::INFINITY, false, false);
        let all: Vec<Subject> = self
            .npcs
            .iter()
            .filter(|n| n.alive && n.landed)
            .filter_map(|n| {
                let arms = Arms::Person([n.gun.map(|_| n.fire_hint()), n.launcher.map(|l| l.hint)]);
                let speed = n.character.velocity.length();
                Some((
                    n.shooter,
                    n.faction?,
                    n.chest(),
                    n.ai.visibility,
                    arms,
                    lane_of(speed),
                    n.spawn,
                ))
            })
            .chain(self.vehicle_subjects.iter().enumerate().map(|(i, v)| {
                let arms = Arms::Vehicle {
                    threat: v.threat,
                    priority: v.priority,
                };
                (
                    VEHICLES + i as u32,
                    v.faction,
                    v.at,
                    v.visibility,
                    arms,
                    lane_of(v.speed),
                    v.judged_by,
                )
            }))
            .collect();
        let her_arms = self.her_arms.unwrap_or(HER_ON_FOOT);
        // A player, and a vehicle with one aboard, is looked at on every
        // think, however slow: 0x822F4178 sets its flag 0x4000000000,
        // which 0x822F1198 puts in lane 0.
        let her_lane = lane(0.0, f32::INFINITY, false, true);
        let horn = self.horn;
        self.post_deaths();
        let events = self.stimuli.events.clone();
        let mut noticed: Vec<(usize, m2_engine::stimulus::Event, f32)> = Vec::new();
        let moving = self.moving_vehicles.clone();
        let usable = self.usable_vehicles.clone();
        let mut boarded = Vec::new();
        // Sighting calls made this update: caller, where it is heard
        // from, whom it names and where he is.
        let mut calls: Vec<(usize, Vec3, u32, Vec3)> = Vec::new();
        // Minds that perceive someone for the first time: who, whom, how
        // far (0x822DAEE8's percepts not yet remarked on).
        let mut spotted: Vec<(usize, u32, f32)> = Vec::new();
        self.her_now = threat;
        // Everyone's, soldier or not: the clock of one whose side stands
        // down runs on until it fights her again.
        for n in self.npcs.iter_mut().filter(|n| n.alive) {
            n.her_body = self.her_body;
            n.sense_her(threat, dt);
            n.look_for_her(physics, threat, dt);
        }
        let her_driving = self.her_driving;
        let disguised = self.disguised_as.is_some();
        self.budget.start(self.npcs.len());
        // Sight checks so far this frame, across all of them.
        let mut looks = 0usize;
        let bodies: Vec<_> = self.vehicle_subjects.iter().map(|v| v.vehicle).collect();
        self.calm(dt);
        for i in (0..self.npcs.len()).rev() {
            // The AI's budget (0x822F8270): minds are stepped last to
            // first; one past it neither senses nor thinks now, and keeps
            // its time for its next update.
            if !self.budget.may_run() {
                self.npcs[i].mind_clock += dt;
                self.skipped += 1;
                continue;
            }
            let started = std::time::Instant::now();
            let mind_dt = std::mem::take(&mut self.npcs[i].mind_clock) + dt;
            let dt = mind_dt;
            // From the 360 code: every mind looks over its subjects on its
            // lanes (0x822DB5A8 -> 0x822DB8C0 -> 0x822E8DF8, within the
            // frame's queries), armed or not, at war or not. Those that
            // can't fight only keep their records ([`Npc::perceives`]).
            if (!self.npcs[i].can_war() || self.relations.is_empty()) && self.npcs[i].perceives() {
                if !self.npcs[i].can_war() && self.npcs[i].foe_at.take().is_some() {
                    self.npcs[i].slot.clear();
                    self.npcs[i].foe_reach = None;
                }
                let subjects: Vec<(u32, Vec3, f32, bool, usize)> = all
                    .iter()
                    .map(|c| (c.0, c.2, c.3, matches!(c.4, Arms::Person(_)), c.5))
                    .collect();
                self.look_about(
                    i,
                    physics,
                    &subjects,
                    threat.map(|t| (t, her_lane)),
                    &mut looks,
                    dt,
                );
                self.budget.ran(started.elapsed().as_secs_f32() * 1000.0);
                continue;
            }
            if !self.npcs[i].can_war() {
                self.npcs[i].senses.forget_all();
                if self.npcs[i].foe_at.take().is_some() {
                    self.npcs[i].slot.clear();
                    self.npcs[i].foe_reach = None;
                }
                continue;
            }
            let me = self.npcs[i].shooter;
            let side = self.npcs[i].faction.unwrap_or_default();
            let at = self.npcs[i].chest();
            let held = self.npcs[i].slot.who.filter(|&w| w != HER);
            let foe = held.and_then(|w| all.iter().find(|c| c.0 == w));
            if held.is_some() && foe.is_none_or(|c| !self.hostile_to(i, c.6, c.1)) {
                let n = &mut self.npcs[i];
                n.slot.clear();
                n.foe_at = None;
                n.foe_reach = None;
                n.alert = n.soldier && n.alert;
            }
            let n = &mut self.npcs[i];
            // Heat, each update whether he looks or not (0x822D9C10).
            n.heat.tick(n.slot.who.is_some());
            // His stimulus timers count down each update (0x822D7238).
            n.stim_timers.tick(dt);
            // Which lanes he looks over now (0x822DB5A8): the one in his
            // slot each think, the rest as their lane comes due.
            let due = n.lanes.tick(dt);
            let shot = n.shot_by.take();
            let heard = n.heard.take();
            // As far as they can see each: their `Vision` times its
            // `Visibility`, half as far again for the one in the slot
            // (0x822E89B0).
            let vision = n.ai.vision;
            let held_now = n.slot.who;
            n.senses.tick(dt);
            n.her_remarked &= n.senses.knows(HER);
            let known: Vec<u32> = n.senses.sighted().collect();
            let block = n.sense_block();
            let mut keep: Vec<u32> = Vec::new();
            let reach = |c: &Subject| {
                let hold = if held_now == Some(c.0) { 1.5 } else { 1.0 };
                vision * c.3 * hold
            };
            let mut seen: Vec<_> = all
                .iter()
                .filter(|c| c.0 != me && c.1 != side)
                .filter(|c| {
                    due[c.5]
                        || held_now == Some(c.0)
                        || Some(c.0) == heard
                        || Some(c.0) == shot
                        || known.contains(&c.0)
                })
                .map(|c| {
                    (
                        c.2.distance(at),
                        c.0,
                        c.2,
                        c.1,
                        reach(c),
                        c.4,
                        due[c.5],
                        c.3,
                        c.6,
                    )
                })
                .filter(|c| c.0 <= c.4 || Some(c.1) == heard || Some(c.1) == shot)
                .collect();
            seen.sort_by(|a, b| a.0.total_cmp(&b.0));
            for c in &seen {
                self.perceive(i, c.3);
            }
            // Those he is not hostile to now he still remembers, for when
            // he is again (the records outlast the attitude).
            let calm: Vec<u32> = seen
                .iter()
                .filter(|c| !self.hostile_to(i, c.8, c.3) && known.contains(&c.1))
                .map(|c| c.1)
                .collect();
            seen.retain(|c| self.hostile_to(i, c.8, c.3));
            let n = &mut self.npcs[i];
            keep.extend(calm);
            let current = n.foe_at.map(|f| f.distance(at));
            let alert = n.alert;
            let hot = n.heat.factor();
            for (d, who, chest, _, far, arms, fresh, visibility, _) in seen {
                let in_slot = n.slot.who == Some(who);
                n.foe_reach = Some(far);
                let perceived = shot == Some(who) || heard == Some(who);
                let body = matches!(arms, Arms::Vehicle { .. })
                    .then(|| bodies.get(who.wrapping_sub(VEHICLES) as usize).copied())
                    .flatten()
                    .flatten();
                // A sight line, while the frame's are not used up
                // (0x822E8DF8); past them, unseen.
                // Another's sighting call holds him in sight for 0.9 s
                // whatever his own looks find (0x822DE528, 0x822DDF50).
                let told = n.senses.told(who);
                let mut look = || {
                    looks += 1;
                    looks <= LOOKS_PER_FRAME
                };
                // One his lane does not bring up now he rates as last seen.
                // A person is seen at their stance height.
                let seen_at = match arms {
                    Arms::Person(_) => chest + Vec3::Y * (SEEN_FROM - CHEST),
                    Arms::Vehicle { .. } => chest,
                };
                let looked = if fresh {
                    look() && n.sees_past(physics, seen_at, alert, body)
                } else {
                    known.contains(&who)
                };
                let sighted = told || looked;
                if sighted {
                    keep.push(who);
                }
                if looked && fresh {
                    // A people's or vehicle's `Audibility` is not kept here.
                    let subject = m2_engine::ai_sense::Subject {
                        position: chest,
                        visibility,
                        audibility: 0.0,
                        person: !matches!(arms, Arms::Vehicle { .. }),
                        object: false,
                        forgotten: false,
                    };
                    if let Some(r) = m2_engine::ai_sense::sense(&block, &subject, in_slot, true) {
                        if !n.senses.knows(who) {
                            spotted.push((i, who, r.distance));
                        }
                        n.senses.merge(who, r);
                    }
                }
                if in_slot || perceived || sighted {
                    // What it is worth and how well seen (the record's
                    // +0xC8 and +0x68, 0x822D56B0 and 0x822E89B0), by his
                    // heat (+0x804).
                    let seen = m2_engine::ai_target::visible(d, far) * hot;
                    let score =
                        m2_engine::ai_target::score(d, current, in_slot, arms.worth(d), seen);
                    n.slot.offer(who, score);
                }
            }
            n.foe_reach = None;
            // Her: whoever they are to her, at peace, fooled by her disguise
            // or on to her already, each looks at her and keeps a record
            // (0x822DB5A8, 0x822DB8C0); her disguise wears down by it
            // ([`People::watchers`]). Only one who fights her goes for her.
            if let Some(t) = threat {
                let d = t.distance(at);
                let in_slot = n.slot.who == Some(HER);
                let far = n.her_sight();
                let fresh = due[her_lane];
                let told = n.senses.told(HER);
                let looked = if fresh {
                    looks += 1;
                    looks <= LOOKS_PER_FRAME && n.sees_her(physics, t, false)
                } else {
                    known.contains(&HER)
                };
                let sighted = told || looked;
                if d <= far && sighted {
                    keep.push(HER);
                    if looked && fresh {
                        let subject = m2_engine::ai_sense::Subject {
                            position: t,
                            visibility: n.her_visibility,
                            audibility: n.her_audibility,
                            person: true,
                            object: false,
                            forgotten: false,
                        };
                        if let Some(r) = m2_engine::ai_sense::sense(&block, &subject, in_slot, true)
                        {
                            // His first remark on her (0x822DAEE8): while
                            // she is disguised he passes her over without
                            // counting it as made (0x822F1898), so it comes
                            // once the disguise is gone, however long he has
                            // watched her. The port's have it only to her
                            // foes.
                            if n.soldier && !disguised && !n.her_remarked {
                                n.her_remarked = true;
                                spotted.push((i, HER, r.distance));
                            }
                            n.senses.merge(HER, r);
                        }
                    }
                }
                if n.soldier && d <= far && (in_slot || n.alert || sighted) {
                    let seen = m2_engine::ai_target::visible(d, far) * hot;
                    let worth = her_arms.worth(d);
                    n.slot.offer(
                        HER,
                        m2_engine::ai_target::score(d, current, in_slot, worth, seen),
                    );
                }
            }
            // Her horn, heard and seen as any world object is (0x822E89B0):
            // a record of it in every mind in reach. What the 360's minds
            // then do with it is not traced (see [`HORN`]).
            if let Some(h) = horn {
                let subject = m2_engine::ai_sense::Subject {
                    position: h,
                    visibility: HORN_SEEN_FROM,
                    audibility: HORN_HEARD_FROM,
                    person: false,
                    object: true,
                    forgotten: false,
                };
                if let Some(r) = m2_engine::ai_sense::sense(&block, &subject, false, true) {
                    n.senses.merge(HORN, r);
                    keep.push(HORN);
                }
            }
            // The event stimuli (impacts, gunshots, crashes, vehicle
            // entries) as world objects: each in reach of his `Hearing`
            // or in sight within his `Vision` makes a record
            // (0x822E89B0). What his mind then does with it is not traced
            // (`docs/fidelity/ai-minds.md`).
            for e in &events {
                let subject = m2_engine::ai_sense::Subject {
                    position: e.at,
                    visibility: e.seen,
                    audibility: e.heard,
                    person: false,
                    object: true,
                    forgotten: false,
                };
                let key = event_key(e.id);
                if let Some(r) = m2_engine::ai_sense::sense(&block, &subject, false, true)
                    && r.perceived
                {
                    if !known.contains(&key) && n.senses.get(key).is_none() {
                        noticed.push((i, *e, r.distance));
                    }
                    n.senses.merge(key, r);
                    keep.push(key);
                }
            }
            // Those his looks no longer find stay on record, ageing out
            // over 30 s (0x822DE240), but are not rated as in sight.
            for w in known.iter().filter(|w| !keep.contains(w)) {
                n.senses.lose(*w);
            }
            n.think_goals(
                &events,
                &moving,
                her_driving,
                threat,
                &usable,
                &mut boarded,
                &mut self.rng,
                dt,
            );
            self.budget.ran(started.elapsed().as_secs_f32() * 1000.0);
            match n.slot.who.filter(|&w| w != HER) {
                Some(w) => {
                    let c = all.iter().find(|c| c.0 == w);
                    n.foe_at = c.map(|c| c.2);
                    // A vehicle by its record, not its number: people's numbers
                    // are hashes and may lie above [`VEHICLES`] too.
                    let vehicle = c.is_some_and(|c| matches!(c.4, Arms::Vehicle { .. }));
                    n.foe_armour = vehicle
                        .then(|| self.vehicle_subjects.get((w - VEHICLES) as usize))
                        .flatten()
                        .map(|v| v.armour);
                    n.foe_body = vehicle
                        .then(|| self.vehicle_subjects.get((w - VEHICLES) as usize))
                        .flatten()
                        .and_then(|v| v.vehicle);
                    n.foe_reach = c.map(|c| vision * c.3 * 1.5);
                    if !n.alert {
                        n.alert = true;
                        n.spotted = true;
                        n.last_seen = n.foe_at;
                        if let Some(c) = c {
                            let d = c.2.distance(at);
                            let what = if vehicle { "vehicle" } else { "soldier" };
                            eprintln!(
                                "war: a {side} soldier goes for a {} {what} at {d:.0} m",
                                c.1
                            );
                        }
                    }
                }
                None => {
                    n.foe_at = None;
                    n.foe_reach = None;
                    n.foe_armour = None;
                    n.foe_body = None;
                }
            }
            // Ordered at something: before her or another he sees only if
            // the order outranks them ([`crate::orders`]).
            if let Some((to, first)) = n.sent_at
                && (first || n.slot.who.is_none())
            {
                n.slot.clear();
                n.foe_at = Some(to);
                n.foe_reach = None;
                n.foe_armour = None;
                n.foe_body = None;
                n.alert = true;
            }
            // His sighting call (0x822D8890): with his target in sight,
            // timer 0 lets a kind-0x18 call go out naming it (0x822D71A0).
            // One only told of him by another's call does not pass it on
            // (ours: whether the 360's told percept passes 0x822D5370's
            // test is not settled).
            let n = &mut self.npcs[i];
            if let Some(w) = n.slot.who
                && keep.contains(&w)
                && !n.senses.told(w)
                && let Some(t) = if w == HER { threat } else { n.foe_at }
                && n.stim_timers.emit(0, self.rng.next())
            {
                let up = Vec3::Y * m2_engine::mind_timers::UP;
                calls.push((i, n.character.position + up, w, t));
            }
        }
        self.budget.end();
        self.hear_sighting_calls(&calls);
        self.remark_sightings(&spotted);
        self.answer_callouts();
        self.remark_deaths(&noticed);
        self.boarded.extend(boarded);
        for (i, e, d) in noticed {
            *self.noticed.entry(e.kind).or_default() += 1;
            let side = self.npcs[i].faction.unwrap_or("no");
            eprintln!(
                "senses: a {side} soldier notices a {} at {d:.0} m",
                e.kind.name()
            );
        }
        // Minds gone or reset since the last update: their watchers are
        // dropped (0x822F8A10).
        let now: HashSet<u32> = self
            .npcs
            .iter()
            .filter(|n| n.perceives())
            .map(|n| n.shooter)
            .collect();
        self.dropped_minds = self.sensing.difference(&now).copied().collect();
        self.sensing = now;
    }

    /// Those who watch her in a vehicle whose disguise reaches `radius`
    /// metres: a fresh, seen record of her within it, and no civilian's
    /// ([`m2_engine::ai_sense::feeds_disguise`], 0x822DF988).
    pub fn watchers(&self, radius: f32) -> Vec<crate::disguise::Watching> {
        (self.npcs.iter().enumerate())
            .filter(|(_, n)| n.alive)
            .filter_map(|(person, n)| {
                let rec = n.senses.get(HER)?;
                m2_engine::ai_sense::feeds_disguise(rec, &n.disguise_gate(), radius).then_some(
                    crate::disguise::Watching {
                        person,
                        who: n.spawn.unwrap_or(n.shooter),
                        named: n.spawn.is_some(),
                        distance: rec.distance,
                    },
                )
            })
            .collect()
    }

    /// Each of `watchers` remarks on her (0x822DF988), she the target,
    /// heard within 50 m: disguised (0x4E1A2D0D, through 0x822D2988), with
    /// her vehicle the third object (`vehicle`, the words true of it); her
    /// disguise just worn off (0x2E16ACCD, through 0x822D2920), with none.
    /// Not ported: the gesture 0x245A306A the first one makes (0x822D29F8).
    pub fn remark_watched(
        &mut self,
        watchers: &[crate::disguise::Watching],
        seen: m2_engine::ai_sense::SeenOutcome,
        vehicle: &[u32],
    ) {
        use m2_engine::ai_sense::{
            EVENT_STRENGTH, SEEN_THROUGH_DISGUISE, SEEN_UNDISGUISED, SeenOutcome,
        };
        let (event, third) = match seen {
            SeenOutcome::SeenThroughDisguise => (SEEN_THROUGH_DISGUISE, vehicle),
            SeenOutcome::SeenUndisguised => (SEEN_UNDISGUISED, &[][..]),
        };
        for w in watchers {
            let mut facts = self.chatter_facts(w.person, Some(HER));
            facts.third = third.to_vec();
            self.post(w.person, event, &facts, Some(HER), EVENT_STRENGTH, 0);
        }
    }

    /// Person `i`'s record of her ([`m2_engine::ai_sense::SenseRecord`]),
    /// for her disguise meter, with what may keep him from feeding it.
    #[cfg(test)]
    pub fn her_record(
        &self,
        i: usize,
    ) -> Option<(
        m2_engine::ai_sense::SenseRecord,
        m2_engine::ai_sense::DisguiseGate,
    )> {
        let n = self.npcs.get(i)?;
        Some((*n.senses.get(HER)?, n.disguise_gate()))
    }

    /// The minds gone or reset at the last update, by number: her
    /// watchers drop them (0x822F8A10 calling 0x82446008).
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "read by the vehicle disguise once both are in")
    )]
    pub fn take_dropped_minds(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.dropped_minds)
    }

    /// Faction soldiers fight her or stand down as their faction now
    /// does ([`fights_for`](Self::fights_for)), one she hurt fights on;
    /// the scripts' targets always fight. None of a faction she passes for
    /// does, those included ([`passes_for`](Self::passes_for)); nor do they
    /// keep her as their target.
    fn refresh_sides(&mut self) {
        let fights: Vec<bool> = self
            .npcs
            .iter()
            .map(|n| match n.faction {
                Some(f) => {
                    !self.passes_for(f)
                        && (n.provoked
                            || n.her_attitude.is_some_and(|a| a.attacks())
                            || self.fights_for(f)
                            || n.spawn.is_some_and(|s| self.mission_soldiers.contains(&s)))
                }
                None => n.soldier,
            })
            .collect();
        for (n, fights) in self.npcs.iter_mut().zip(fights) {
            if n.soldier != fights {
                n.soldier = fights;
                if !fights {
                    // Up from his crouch or cover, the fight forgotten.
                    if n.alert && n.foe_at.is_none() {
                        n.calm();
                    }
                    n.alert = false;
                    // Else he goes on wanting to attack and chase her.
                    if n.slot.who == Some(HER) {
                        n.slot.clear();
                    }
                }
            }
        }
    }

    /// What she did to the factions' people since the last call.
    pub fn take_infractions(&mut self) -> Vec<Infraction> {
        std::mem::take(&mut self.infractions)
    }

    /// The scripts set faction `f` pursuing her for `seconds`, or until
    /// they clear it (`None`) ([`m2_game::api::Pursuit`]).
    pub fn scripted_pursuit(&mut self, f: &'static str, seconds: Option<f32>) {
        let left = seconds.unwrap_or(f32::INFINITY);
        let e = self.pursuit.entry(f).or_insert(0.0);
        *e = e.max(left);
        eprintln!("people: the scripts set {f} pursuing her for {left:.0} s");
        self.refresh_sides();
    }

    /// The scripts' locked pursuits end.
    pub fn clear_scripted_pursuit(&mut self) {
        let before = self.pursuit.len();
        self.pursuit.retain(|_, left| left.is_finite());
        if self.pursuit.len() != before {
            self.refresh_sides();
        }
    }

    /// A deed of hers against a faction's thing (a vehicle, a building),
    /// for its people to perceive at the next [`Self::witness`].
    pub fn object_deed(&mut self, deed: Infraction) {
        self.deeds.push(deed);
    }

    /// Her deeds as their faction's people perceive them: each alive
    /// member of the victim's faction within the deed's heard radius, and
    /// the victim if still alive, tallies it (`AiPercept_RecordInfraction`
    /// 0x822DEFC0: the victim of the agent's faction, the attacker of
    /// another, the amount by [`m2_engine::infractions::Deed::recorded`]).
    /// A hijack is not held against her by those friendly to her (the
    /// 360 skips event 2 for a percept whose attitude flags carry bit 8,
    /// 0x82163CE0; inferred: that is the friendly band, over +33).
    pub fn witness(&mut self) {
        use m2_engine::infractions::{Deed, HIJACK};
        if !self.witness_told {
            self.witness_told = true;
            eprintln!("witness: her deeds are tallied by each witness of the victim's faction");
        }
        for mut d in std::mem::take(&mut self.deeds) {
            let deed = Deed {
                event: d.event,
                amount: d.amount,
                victim: d.target,
            };
            let mut amount = 0.0;
            for n in self.npcs.iter_mut().filter(|n| n.alive) {
                let own = d.victim.is_some() && n.spawn == d.victim;
                if n.faction != Some(d.faction)
                    || !(own || n.character.position.distance(d.at) <= d.heard)
                    || (d.event == HIJACK && n.her_attitude.is_some_and(|a| a.0 > FRIENDLY_ABOVE))
                {
                    continue;
                }
                if let Some((_, a)) = n.tally.record(deed) {
                    d.witnesses += 1;
                    amount = a;
                }
            }
            eprintln!(
                "witness: {} against {} tallied by {} of theirs ({amount:.2} each)",
                d.kind().name(),
                faction_label(d.faction),
                d.witnesses
            );
            self.infractions.push(d);
        }
    }

    /// The pursuits: a faction member she hurt starts one for their
    /// faction ([`PURSUIT_SECONDS`]), and each runs down by `dt`.
    pub(crate) fn pursue(&mut self, dt: f32) {
        let mut started = Vec::new();
        for n in &mut self.npcs {
            let Some(f) = n.faction else { continue };
            let hurt = std::mem::take(&mut n.hurt_by_her);
            // Their death is a deed of hers their faction's witnesses
            // tally (the death queue's object event, event 1); a hurt
            // that doesn't kill is not one (rounds' impacts make none:
            // 0x822DF388), her vehicle's hits are ([`Self::traffic`]).
            if !n.alive && !n.reported_dead && (hurt || n.killed_by_her) {
                n.reported_dead = true;
                self.deeds.push(Infraction::person(
                    f,
                    m2_engine::infractions::DESTROY,
                    n.character.position,
                    n.spawn,
                ));
            }
            if hurt && !n.provoked {
                n.provoked = true;
                started.push(f);
            }
        }
        let before = self.pursuit.len();
        for f in started {
            if self.pursuit.insert(f, PURSUIT_SECONDS).is_none() {
                eprintln!("people: she provoked {f}: they fight her for {PURSUIT_SECONDS:.0} s");
            }
        }
        let mut ended = Vec::new();
        self.pursuit.retain(|f, left| {
            *left -= dt;
            if *left <= 0.0 {
                eprintln!("people: {f} give up the pursuit");
                ended.push(*f);
            }
            *left > 0.0
        });
        for n in &mut self.npcs {
            if n.faction.is_some_and(|f| ended.contains(&f)) {
                n.provoked = false;
            }
        }
        if self.pursuit.len() != before || self.npcs.iter().any(|n| n.provoked && !n.soldier) {
            self.refresh_sides();
        }
        self.witness();
    }

    /// A rider of template `template` (its own model `model`) put out of
    /// their seat at `at`: they stand there, in the looks their seat had
    /// (`outfit`), and run from `from` (invented: no car hijack in the
    /// data says what a driver does). One of a faction that fights her
    /// fights her instead (inferred: from the 360 code their goal is only
    /// `exit`, with her percept held, 0x822D8F10; out, they are a hostile
    /// mind like any other; a soldier pulled from the wheel too, though that
    /// code is only for passengers and gunners). While she passes for that
    /// faction he only stands there, as its others do, and fights her after
    /// (inferred). False when their kind isn't in.
    pub(crate) fn put_out(
        &mut self,
        template: &str,
        model: Option<u32>,
        outfit: Option<Vec<bool>>,
        at: Vec3,
        from: Vec3,
    ) -> bool {
        let Some(kind) = self.rider_kind(template, model) else {
            return false;
        };
        let away = (at - from).with_y(0.0);
        let facing = away.x.atan2(away.z);
        let mut n = Npc::new(
            kind,
            &self.kinds[kind].rig,
            at,
            facing,
            Brain::Post { facing },
            None,
        );
        n.outfit = outfit.unwrap_or_else(|| self.dress_as(kind, template));
        n.voice = self.voice_of(kind, template, &n.outfit);
        n.put_out = true;
        n.template = Some(template.to_owned());
        if let Some(f) = faction_of(template).filter(|f| self.at_odds(f)) {
            n.faction = Some(f);
            n.soldier = !self.passes_for(f);
            n.gun = self.kinds[kind].gun;
        }
        n.panic(from);
        self.npcs.push(n);
        true
    }

    /// Someone of template `template` killed in a seat that leaves a body
    /// ([`m2_engine::seats::DieAction::leaves_body`]): it goes limp where
    /// they sat, `at`, facing `facing`, in their looks, from the pose
    /// (nodes, in the world) they died in, at `velocity` (inferred: the
    /// vehicle's). Their death is told apart (an emplaced gunner's:
    /// [`crate::scene::Scene::gunners_killed`]).
    /// So with one killed at the exit of a destroyed vehicle, who goes down
    /// from their stand (no `pose`), in fresh looks where they had none.
    /// A foe counts as a soldier here ([`put_out`](Self::put_out)), but his is
    /// no death of [`take_deaths`](Self::take_deaths): what he leaves goes by
    /// [`crate::scene::Scene::seat_deaths`], told whether he was in the seat.
    pub(crate) fn fall_dead(
        &mut self,
        template: &str,
        model: Option<u32>,
        outfit: Option<Vec<bool>>,
        (at, facing): (Vec3, f32),
        (pose, velocity): (Vec<Mat4>, Vec3),
    ) -> bool {
        let made = self.put_out(template, model, outfit, at, at);
        if let Some(n) = self.npcs.last_mut().filter(|_| made) {
            n.facing = facing;
            n.landed = true;
            n.no_casualty(|n| n.hurt(n.hp + 1.0, velocity));
            n.fall_from = Some(pose).filter(|p| p.len() == n.rig.skeleton.parents.len());
            n.killed_by_her = false;
            n.hurt_by_her = false;
            n.died = false;
        }
        made
    }

    /// Template `template`'s own model `model` won't do (it didn't load,
    /// or the clips don't fit its skeleton): its soldiers stand as their
    /// name's role instead, the rest not at all.
    pub fn refuse(&mut self, model: u32, template: String) {
        self.refused.insert((model, template));
    }

    /// The pursuit tick's step for its people on foot. From the 360 code:
    /// one sent in a car or a tank and out of it waits (0x82236588,
    /// `sent_as` telling what the vehicle of an entity was sent as), and
    /// waiting ones no player sees go past 100 m, or at any distance once
    /// 64 of their kind wait (0x82236D40, 0x82236E08,
    /// [`m2_engine::pursuit_units::pruned`]). Returns how many went.
    ///
    /// Inferred: seen is in the view last drawn, walls or not, as for the
    /// passers-by (with no view yet, all are seen); a dead one no longer
    /// waits. Only those put out of a seat come here: nobody else sent
    /// leaves his vehicle in the port.
    pub fn prune_waiting(
        &mut self,
        mut physics: Option<&mut Physics>,
        sent_as: impl Fn(u32) -> Option<m2_engine::pursuit_units::Kind>,
        her: Vec3,
    ) -> usize {
        use m2_engine::pursuit_units::{SEEN_BALL, Waiting, pruned, waits};
        for n in &mut self.npcs {
            if let Some(vehicle) = n.out_of.take() {
                n.waiting = sent_as(vehicle).filter(|&k| waits(k));
            }
            if !n.alive {
                n.waiting = None;
            }
        }
        let view = self.view.as_ref();
        let waiting: Vec<Waiting> = self
            .npcs
            .iter()
            .filter_map(|n| {
                let at = n.character.position;
                Some(Waiting {
                    kind: n.waiting?,
                    seen: view.is_none_or(|v| v.sees(at + Vec3::Y * 0.9, SEEN_BALL)),
                    distance: at.distance(her),
                })
            })
            .collect();
        let mut gone = pruned(&waiting).into_iter();
        let before = self.npcs.len();
        self.npcs.retain(|n| {
            let Some(kind) = n.waiting else {
                return true;
            };
            if !gone.next().unwrap_or(false) {
                return true;
            }
            eprintln!(
                "pursuers: one out of a pursuit's {kind:?} waits unseen, {:.0} m from her: removed",
                n.character.position.distance(her)
            );
            if let (Some(doll), Some(physics)) = (n.ragdoll, physics.as_deref_mut()) {
                physics.remove_ragdoll(doll);
            }
            false
        });
        before - self.npcs.len()
    }

    /// Who spawn `s` stands as: their template's own model, once it is in;
    /// a spawner's pick from its list; else (no model of their own, or one
    /// that won't do) the catalogue's model for the role their name asks
    /// for, a plain soldier's for a mission's `target`. The Venezuelans
    /// (by name) and a mission's targets fight; of the rest in a model of
    /// their own, only story characters stand ([`left_out`]).
    fn who(&mut self, s: &SpawnPoint, target: bool) -> Who {
        let names = [s.template.as_deref(), Some(s.name.as_str())];
        if let (Some(template), Some(model)) = (s.template.as_deref(), s.model) {
            // One the scripts have following her (a VIP released) stands.
            // Nor one the scripts made themselves: they asked for them (the
            // HQ's "OC Boss (phone)", a many-worded story character).
            let theirs = s.entity >= m2_game::api::FIRST_SPAWNED
                && !is_walker(s.entity)
                && !is_group_member(s.entity);
            if left_out(s, target) && !theirs && !self.following.contains_key(&s.entity) {
                return Who::Nobody;
            }
            let fights = target
                || names
                    .iter()
                    .flatten()
                    .any(|n| faction_of(n).is_some_and(|f| self.fights_for(f)));
            if let Some(kind) = self.own(template, model) {
                return Who::Kind {
                    kind,
                    fights,
                    listed: None,
                };
            }
            if !self.refused.contains(&(model, template.to_owned())) {
                return Who::Waiting;
            }
        } else if !s.list.is_empty() {
            return self.listed(s);
        }
        let role = names
            .iter()
            .flatten()
            .find_map(|n| self.kind_for(n))
            .or_else(|| target.then(|| self.kind_for("vz soldier")).flatten());
        match role {
            Some(kind) => Who::Kind {
                kind,
                fights: true,
                listed: None,
            },
            None => Who::Nobody,
        }
    }

    /// Who a spawner of people sends out: one of its list by weight, in
    /// their template's own model (the whole list's are asked for at
    /// once, so a spawner isn't held up model by model). The factions'
    /// attitudes aren't in yet, so only the Venezuelans fight.
    fn listed(&mut self, s: &SpawnPoint) -> Who {
        let weights: Vec<(u32, f32)> = s
            .list
            .iter()
            .enumerate()
            .map(|(i, (_, _, w))| (i as u32, *w))
            .collect();
        for (template, model, _) in &s.list {
            self.own(template, *model);
        }
        // One of a path group after its first is picked by its spawner's
        // rules, from its spawner's deck.
        let (spawner, rules) = match self.group_of.get(&s.entity) {
            Some(place) => (place.leader, place.rules),
            None => (s.entity, s.rules),
        };
        let i = if let Some(rules) = rules {
            // The 360's pick by the record's mode (field 72,
            // [`m2_engine::spawner_look::pick`]), drawn once per send: one
            // still waiting for its model keeps its draw.
            match self.picks.get(&s.entity) {
                Some(&i) => i as u32,
                None => {
                    use m2_engine::spawner_look::{Owner, Pick, pick_with};
                    // Modes 5 to 8 go by the owner's health (1 for a
                    // free-standing spawner).
                    let fraction = if rules.attached {
                        let owner = self.owner_of(spawner);
                        Owner::of(self.owners.get(&owner).copied().flatten()).fraction
                    } else {
                        1.0
                    };
                    let key = match rules.looks.pick {
                        4 => (true, rules.list),
                        _ => (false, self.owner_of(spawner)),
                    };
                    let list: Vec<f32> = s.list.iter().map(|(_, _, w)| *w).collect();
                    let (decks, rng) = (&mut self.decks, &mut self.rng);
                    let deck = decks.entry(key).or_default();
                    let mut below =
                        |n: u32| (rng.range(0.0, n as f32) as u32).min(n.saturating_sub(1));
                    match pick_with(rules.looks.pick, &list, deck, fraction, &mut below) {
                        Pick::Entry(i) => {
                            self.picks.insert(s.entity, i);
                            i as u32
                        }
                        Pick::Nothing => return Who::Nobody,
                        Pick::UsedUp => {
                            // A path group's is, once it has fired.
                            if spawner == s.entity {
                                self.used_up.insert(s.entity);
                            }
                            return Who::Nobody;
                        }
                    }
                }
            }
        } else {
            let roll = self.rng.range(0.0, 1.0);
            let Some(i) = m2_engine::population::pick(&weights, roll) else {
                return Who::Nobody;
            };
            i
        };
        let (template, model, _) = &s.list[i as usize];
        let fights = faction_of(template).is_some_and(|f| self.fights_for(f));
        if let Some(kind) = self.own(template, *model) {
            return Who::Kind {
                kind,
                fights,
                listed: Some(i as usize),
            };
        }
        if !self.refused.contains(&(*model, template.clone())) {
            return Who::Waiting;
        }
        match self.kind_for(template) {
            Some(kind) => Who::Kind {
                kind,
                fights: true,
                listed: Some(i as usize),
            },
            None => Who::Nobody,
        }
    }

    /// Who spawn `s` stands as, in words (for checking): their template's
    /// own model, the role their name asks for, a spawner's list, or
    /// nobody.
    pub fn stands_as(&self, s: &SpawnPoint) -> String {
        if let Some(n) = self.npcs.iter().find(|n| n.spawn == Some(s.entity)) {
            let k = &self.kinds[n.kind];
            let how = if k.named {
                "own model"
            } else {
                "role, by name"
            };
            let what = match (n.soldier, n.held) {
                (true, _) => "fights",
                (false, true) => "a story character",
                (false, false) => "doesn't fight",
            };
            return format!("{:?} ({how} {:08x}), {what}", k.role, k.model.hash);
        }
        let target = self.mission_soldiers.contains(&s.entity);
        if left_out(s, target) {
            return "nobody (in a model of its own, not fighting, not a story character)"
                .to_owned();
        }
        if let (Some(template), Some(model)) = (s.template.as_deref(), s.model) {
            let key = (model, template.to_owned());
            let state = if self.refused.contains(&key) {
                "won't do"
            } else if self.asked.contains(&key) {
                "asked for"
            } else {
                "not asked for yet"
            };
            return format!("its own model {model:08x} ({state})");
        }
        if !s.list.is_empty() {
            return format!("a spawner of {} templates", s.list.len());
        }
        let role = [s.template.as_deref(), Some(s.name.as_str())]
            .iter()
            .flatten()
            .find_map(|n| role_for(n))
            .or(target.then_some("vz_hum_soldier"));
        match role {
            Some(role) => format!("the catalogue's {role}, by name"),
            None => "nobody".to_owned(),
        }
    }

    pub fn add_kind(&mut self, kind: PersonKind) {
        eprintln!("people: kind {:?}: {}", kind.role, kind.rig.idle_line());
        self.kinds.push(kind);
    }

    /// This tick's candidates for the usable things, in the people's
    /// order: who (index into `npcs`) and where
    /// ([`Npc::use_candidate`]).
    pub fn use_candidates(&self) -> Vec<(usize, Vec3)> {
        let mut out = Vec::new();
        for (i, n) in self.npcs.iter().enumerate() {
            if n.use_candidate(out.len()) {
                out.push((i, n.character.position));
            }
        }
        out
    }

    /// A random number in [0, 1) of the people's own.
    pub fn random(&mut self) -> f32 {
        self.rng.next()
    }

    /// One fixed tick: people come and go around `focus`, then move;
    /// soldiers on alert fight the player at `threat` (her chest; `None`
    /// while she is down or not playing).
    #[cfg(test)]
    pub fn update(
        &mut self,
        physics: &mut Physics,
        spawns: &[SpawnPoint],
        focus: Vec3,
        threat: Option<Vec3>,
        dt: f32,
    ) {
        self.update_with_hints(physics, spawns, focus, threat, &|_| Vec::new(), dt);
    }

    /// Walkers who meet stop to chat, and those chatting go on with it
    /// ([`m2_engine::ped_chat`], the pedestrian brain's `StopAndChat`
    /// 0x82302D90): civilians strolling (`Wander`, not pausing), alive,
    /// not running or down. Inferred: the port's strolling civilians are
    /// the 360's sidewalk walkers; the remark is logged (no chatter yet).
    pub fn chat(&mut self, dt: f32) {
        use m2_engine::ped_chat::{self, Chat};
        let free = |n: &Npc| {
            n.alive
                && !n.soldier
                && n.faction.is_none()
                && n.flee.is_none()
                && n.down.is_none()
                && n.chat.is_none()
                && n.chat_ready <= 0.0
                && matches!(n.brain, Brain::Wander { wait, .. } if wait <= 0.0)
        };
        for n in &mut self.npcs {
            n.chat_step = None;
            if n.chat_ready > 0.0 {
                n.chat_ready -= dt;
            }
        }
        // Go on with the chats.
        for i in 0..self.npcs.len() {
            let Some(mut c) = self.npcs[i].chat else {
                continue;
            };
            // Their partner by index, checked to be chatting back (the
            // list may have changed since).
            let me = self.npcs[i].character.position;
            let (still, there) = match self.npcs.get(c.with) {
                Some(o) => (
                    o.alive
                        && o.flee.is_none()
                        && o.down.is_none()
                        && o.chat.is_some_and(|x| x.with == i),
                    o.character.position,
                ),
                None => (false, me),
            };
            let s = c.step(me, there, &mut || self.rng.next(), dt);
            let n = &mut self.npcs[i];
            if s.remark {
                eprintln!("people: {:08x} chats (Idle)", n.spawn.unwrap_or(0));
            }
            if s.over || !still || !n.alive || n.flee.is_some() || n.down.is_some() {
                n.chat = None;
                n.chat_ready = ped_chat::again_after(self.rng.next());
            } else {
                n.chat = Some(c);
                n.chat_step = Some(s);
            }
        }
        // New chats.
        let walkers: Vec<usize> = (0..self.npcs.len())
            .filter(|&i| free(&self.npcs[i]))
            .collect();
        for (k, &a) in walkers.iter().enumerate() {
            for &b in &walkers[k + 1..] {
                let (na, nb) = (&self.npcs[a], &self.npcs[b]);
                if na.chat.is_some() || nb.chat.is_some() {
                    continue;
                }
                let (va, vb) = (na.character.velocity, nb.character.velocity);
                if va.length_squared() < 0.01 || vb.length_squared() < 0.01 {
                    continue;
                }
                if ped_chat::meet(na.character.position, va, nb.character.position, vb) {
                    let ca = Chat::new(b, true, &mut || self.rng.next());
                    let cb = Chat::new(a, false, &mut || self.rng.next());
                    self.npcs[a].chat = Some(ca);
                    self.npcs[b].chat = Some(cb);
                }
            }
        }
    }

    /// Those within [`CASUALTY_PANIC`] of a civilian just made a casualty
    /// panic, away from them (`AIPed_FakeDead_Enter` 0x82301990 spreads
    /// panic within 10 m). They run at once and are flagged for the long
    /// flee ([`People::panic_step`]) as any alert flags them (0x82304DE8);
    /// running at once is the port's (inferred). Each casualty is then
    /// kept for the scripts ([`People::take_casualties`]).
    pub fn spread_casualty_panic(&mut self) {
        self.cry_out();
        let made: Vec<(usize, Casualty)> = self
            .npcs
            .iter_mut()
            .enumerate()
            .filter_map(|(i, n)| Some((i, n.casualty.take()?)))
            .collect();
        for (i, mut c) in made {
            // Told already, and this death is not hers either.
            if self.npcs[i].counted.is_some() && !c.by_her {
                continue;
            }
            self.npcs[i].counted = Some(c.by_her);
            for (j, n) in self.npcs.iter_mut().enumerate() {
                if j != i && n.can_panic() && n.character.position.distance(c.at) <= CASUALTY_PANIC
                {
                    n.panic(c.at);
                    if n.panic_run.is_none() {
                        n.panic_flag = Some(c.at);
                    }
                    c.fled += usize::from(n.flee.is_some());
                }
            }
            if c.told {
                self.casualties.push(c);
            }
        }
    }

    /// The civilian casualties since the last call, their panic spread,
    /// for the scripts' faction manager.
    pub fn take_casualties(&mut self) -> Vec<Casualty> {
        self.spread_casualty_panic();
        std::mem::take(&mut self.casualties)
    }

    /// A blast at `at` reaching `reach` metres is about to hurt people:
    /// each story character within twice that is written down as they are
    /// now and followed ([`crate::held_watch`]). Logging only.
    pub fn watch_blast(&mut self, physics: &Physics, at: Vec3, reach: f32) {
        for n in &self.npcs {
            let body = n.watch_body(physics);
            let d = body.distance(at);
            if !n.held || d > reach * 2.0 {
                continue;
            }
            let spawn = n.spawn.unwrap_or(0);
            let line = n.watch_line(physics, self.watch.invincible(spawn));
            self.watch.say(format!(
                "blast at {at:.1} reach {reach:.0} m, {d:.1} m off; before it {line}"
            ));
            self.watch.follow(spawn, body);
        }
    }

    /// Writes down those followed after a blast, as they are due.
    fn watch_step(&mut self, physics: &Physics, dt: f32) {
        if self.watch.followed.is_empty() {
            return;
        }
        let at: HashMap<u32, Vec3> = self
            .npcs
            .iter()
            .filter(|n| n.held)
            .map(|n| (n.spawn.unwrap_or(0), n.watch_body(physics)))
            .collect();
        for (spawn, since, across, up) in self.watch.due(dt, &at) {
            if let Some(n) = self.npcs.iter().find(|n| n.spawn.unwrap_or(0) == spawn) {
                let line = n.watch_line(physics, self.watch.invincible(spawn));
                self.watch.say(format!(
                    "{since:.1} s after, {across:.1} m across and {up:+.1} m up from where the blast found them: {line}"
                ));
            }
        }
    }

    /// Makes the people on foot, and `her` where she is, solid to each
    /// other's walks as they stand now ([`m2_engine::people_solid`]). Not
    /// solid, as the 360's: the limp, who have no proxy, and those riding,
    /// held in a seat or carried (its skip flag, +0x224). Inferred: one
    /// lying knocked down or subdued by clip alone counts as limp.
    pub fn make_solid(&mut self, physics: &mut Physics, her: Option<&mut Character>) {
        use m2_engine::people_solid::SolidPerson;
        let solid = |c: &mut Character, id: u32| {
            c.person = Some(id);
            SolidPerson {
                id,
                at: c.position,
                radius: c.radius,
                height: c.height,
            }
        };
        let mut people: Vec<SolidPerson> = her.map(|c| solid(c, 0)).into_iter().collect();
        for (i, n) in self.npcs.iter_mut().enumerate() {
            let riding = n.seat.is_some()
                || n.using
                    .as_ref()
                    .is_some_and(|(_, phase)| !matches!(phase, UsePhase::Walk(_)));
            n.character.person = None;
            if n.alive && n.landed && n.ragdoll.is_none() && n.down.is_none() && !riding {
                people.push(solid(&mut n.character, i as u32 + 1));
            }
        }
        physics.set_people(people);
    }

    /// [`update`](Self::update), their path searches meeting the
    /// `AiHintNode` points `hints` gives ([`crate::path_hints`]).
    pub fn update_with_hints(
        &mut self,
        physics: &mut Physics,
        spawns: &[SpawnPoint],
        focus: Vec3,
        threat: Option<Vec3>,
        hints: crate::pursuers::Hints<'_>,
        dt: f32,
    ) {
        let mut lap = crate::spans::Lap::new();
        self.pursue(dt);
        lap.mark("people: pursuit");
        self.war(physics, threat, dt);
        self.chat(dt);
        self.spread_casualty_panic();
        // The stimuli age, and the noise timers run down (0x822F38D8).
        self.stimuli.age(dt);
        self.noise.decay(dt);
        lap.mark("people: war");
        self.war_log -= dt;
        if self.war_log <= 0.0 {
            self.war_log = 30.0;
            eprintln!("soldier time: {}", fight_time::take(30.0));
            // The search manager's tally over the last 30 s.
            let st = std::mem::take(&mut self.path_stats);
            let pending = self
                .npcs
                .iter()
                .filter(|n| n.route.pending.is_some())
                .count();
            eprintln!(
                "paths: {} searches begun, {} found a way, {} none, {pending} under way; \
                 {} nodes over {} ticks ({:.2} a tick, most {}), {:.1} ms ({:.3} ms a tick, most {:.3})",
                st.begun,
                st.found,
                st.none,
                st.steps,
                st.ticks,
                f64::from(st.steps) / f64::from(st.ticks.max(1)),
                st.most_steps,
                st.time.as_secs_f64() * 1e3,
                st.time.as_secs_f64() * 1e3 / f64::from(st.ticks.max(1)),
                st.most_time.as_secs_f64() * 1e3
            );
            let fighting = self.npcs.iter().filter(|n| n.foe_at.is_some()).count();
            let mut sides: Vec<(&str, usize)> = Vec::new();
            for n in self.npcs.iter().filter(|n| n.alive) {
                let f = n.faction.unwrap_or("-");
                match sides.iter_mut().find(|s| s.0 == f) {
                    Some(s) => s.1 += 1,
                    None => sides.push((f, 1)),
                }
            }
            let (fired, hit, killed) = self.war_tally;
            // Those whose slot holds a vehicle the scripts made a priority
            // target (its armour is only known for a vehicle).
            let on_priority = self
                .npcs
                .iter()
                .filter(|n| n.alive && n.foe_armour.is_some())
                .filter_map(|n| n.slot.who)
                .filter(|&w| {
                    w >= VEHICLES
                        && self
                            .vehicle_subjects
                            .get((w - VEHICLES) as usize)
                            .is_some_and(|v| v.priority)
                })
                .count();
            // Each priority target's nearest foe on foot, metres.
            let nearest: Vec<f32> = self
                .vehicle_subjects
                .iter()
                .filter(|v| v.priority)
                .map(|v| {
                    self.npcs
                        .iter()
                        .filter(|n| n.alive && n.landed)
                        .filter(|n| n.faction.is_some_and(|f| self.at_war(f, v.faction)))
                        .map(|n| n.chest().distance(v.at))
                        .fold(f32::INFINITY, f32::min)
                })
                .collect();
            eprintln!("war: priority targets' nearest foes on foot: {nearest:.0?} m");
            eprintln!(
                "war: {sides:?}: {fighting} fighting ({on_priority} on a priority target), {fired} rounds, {hit} hit, {killed} killed"
            );
        }
        self.refill(spawns, focus, dt);
        self.populate(physics, spawns, focus);
        // The rest of each path group its first person was made with.
        if !self.group.is_empty() {
            let group = std::mem::take(&mut self.group);
            self.populate(physics, &group, focus);
            self.group = group;
            // Those let go meanwhile.
            let of = &self.group_of;
            self.group.retain(|m| of.contains_key(&m.entity));
            self.picks
                .retain(|e, _| !is_group_member(*e) || of.contains_key(e));
        }
        for line in self.spawn_log.report("people", dt) {
            eprintln!("{line}");
        }
        // Passers-by the placer put out come in as any spawn does. One
        // taken or killed is let go (the 360's placer makes each afresh),
        // as is one not in within PLACED_WAIT.
        if !self.placed.is_empty() {
            let placed: Vec<SpawnPoint> = self.placed.iter().map(|(s, _)| s.clone()).collect();
            self.populate(physics, &placed, focus);
            let (active, killed) = (&self.active, &self.killed);
            let layers = self.state_layers.as_ref();
            self.placed.retain_mut(|(s, waited)| {
                if active.contains(&s.entity) {
                    *waited = -1.0;
                    true
                } else if *waited < 0.0 || killed.contains(&s.entity) {
                    false
                } else {
                    *waited += dt;
                    let waits = *waited < PLACED_WAIT;
                    if !waits {
                        eprintln!(
                            "passers-by: {:?} never came in at ({:.0}, {:.0}), layer {:08x?} {}",
                            s.name,
                            s.position.x,
                            s.position.z,
                            s.layer,
                            if s.layer
                                .is_none_or(|l| layers.is_none_or(|set| set.contains(&l)))
                            {
                                "loaded: out of view, their model still loading, or no room"
                            } else {
                                "not loaded"
                            }
                        );
                    }
                    waits
                }
            });
        }
        lap.mark("people: spawning");
        self.clean_corpses(physics, focus);
        lap.mark("people: dead bodies");
        // Those the scripts keep from dying, as they come into play.
        for n in &mut self.npcs {
            n.unkillable = n.spawn.is_some_and(|e| self.unkillable.contains(&e));
        }
        // The switches the scripts set, over the template's.
        if !self.ai_states.is_empty() {
            for n in &mut self.npcs {
                if let Some(e) = n.spawn
                    && let Some(states) = self.ai_states.get(&e)
                {
                    for (state, on) in states {
                        apply_ai_state(n, e, state, *on);
                    }
                }
            }
        }
        for n in &mut self.npcs {
            n.living_world = !n
                .spawn
                .is_some_and(|e| self.out_of_living_world.contains(&e));
        }
        let scripted = std::mem::take(&mut self.scripted);
        if !scripted.is_empty() {
            self.populate(physics, &scripted, focus);
        }
        self.scripted = scripted;
        for n in &mut self.npcs {
            n.follow_to = focus;
            n.in_view = in_view(self.camera, n.character.position);
        }
        self.panic_step(focus, dt);
        // Each tick, so that it follows every change of an attitude.
        for i in 0..self.npcs.len() {
            self.npcs[i].keeps_place = self.keeps_his_place(&self.npcs[i]);
        }
        let mut callouts = Vec::new();
        // Each person's row of the damage table, by number.
        let human = m2_assets::name_hash("Human");
        let rows: HashMap<u32, u32> = self
            .npcs
            .iter()
            .map(|n| (n.shooter, n.ai.modifier.unwrap_or(human)))
            .collect();
        self.grenade_pause -= dt;
        for (i, npc) in self.npcs.iter_mut().enumerate() {
            npc.smart = self.smarter;
            npc.target_armour = npc.foe_armour.unwrap_or(self.target_armour).max(1);
            // What his target is and what it takes of his weapons: a
            // vehicle's own `ObjectHint` and row; a person's, `human`'s
            // with his own row; hers, `human`'s with the armour of what
            // she is in (inferred: which of her and her vehicle the 360
            // rates is not settled).
            let subject = npc
                .slot
                .who
                .filter(|_| npc.foe_armour.is_some())
                .and_then(|w| self.vehicle_subjects.get(w.wrapping_sub(VEHICLES) as usize));
            let (hint, row) = match (subject, npc.slot.who) {
                (Some(v), _) => (v.hint, v.row),
                (None, Some(w)) if w != HER => (m2_engine::ai_target::HUMAN, rows.get(&w).copied()),
                _ => (
                    m2_engine::ai_target::Hint {
                        armour: self.target_armour.clamp(1, 4),
                        ..m2_engine::ai_target::HUMAN
                    },
                    self.her_row,
                ),
            };
            let takes = |key: Option<u32>| match (&self.damage_table, row, key) {
                (Some(t), Some(row), Some(key)) => t.scale(row, key).unwrap_or(1.0),
                _ => 1.0,
            };
            let bullet = m2_assets::name_hash("Bullet");
            npc.target_hint = hint;
            npc.target_takes = [
                takes(Some(npc.gun.and_then(|g| g.damage_key).unwrap_or(bullet))),
                takes(npc.launcher.and_then(|l| l.ammo.key)),
            ];
            // Her radii as the 360 keeps them: 0 while her disguise hides
            // her (0x822F4178).
            (npc.her_visibility, npc.her_audibility) = m2_engine::stimulus::hidden_radii(
                self.her_hidden,
                self.her_visibility.unwrap_or(ON_FOOT_VISIBILITY),
                self.her_audibility,
            );
            let paces = self
                .kinds
                .get(npc.kind)
                .and_then(|k| k.swim)
                .unwrap_or(crate::player::SWIM_SPEEDS);
            npc.swim_speed = paces[1];
            npc.swim_full = m2_engine::on_foot::swim::swim_full(paces[2], paces[3]);
            npc.swim_paces = paces;
            npc.ai_run |= self.kinds.get(npc.kind).is_some_and(|k| k.ai);
            npc.motion = self
                .kinds
                .get(npc.kind)
                .and_then(|k| k.motion)
                .unwrap_or_default();
            npc.character.radius = npc.motion.capsule_radius;
            npc.character.strength = npc.motion.strength;
            npc.character.mass = npc.motion.mass;
            npc.character.height = npc
                .motion
                .capsule_height
                .max(2.0 * npc.motion.capsule_radius);
            let facing = npc.facing;
            let seen = self
                .view
                .is_none_or(|v| v.sees(npc.character.position + Vec3::Y * 0.9, VIEW_SPHERE));
            npc.grenade_pause = self.grenade_pause;
            if let Some(step) = npc.off_screen.frame(seen, dt) {
                crate::spans::time("people: each one's update", || {
                    npc.update(physics, &mut self.rng, threat, step)
                });
            }
            fight_time::time(fight_time::CLAIMS, || {
                Self::renew_cover_claim(&mut self.cover_claims, i as u32, npc, dt)
            });
            if let Some(pause) = npc.grenade_pause_set.take() {
                self.grenade_pause = pause;
            }

            let p = npc.character.position;
            crate::spans::time("people: checks", || {
                self.checks
                    .count(npc, facing, physics.water_at(p.x, p.z), dt);
                if let Some(t) = threat {
                    self.idle.count(physics, npc, t, dt);
                    let hostile = npc.faction.is_some_and(|f| match &self.hostile {
                        Some(set) => set.contains(f),
                        None => f == "Vza",
                    });
                    if self.her_driving.is_some() {
                        // Only on foot.
                    } else if let Some(line) = self.unnoticed.step(physics, npc, hostile, t, dt) {
                        eprintln!("{line}");
                    }
                }
            });
            if std::mem::take(&mut npc.spotted) && npc.alive && self.smarter.enabled {
                callouts.push(npc.character.position);
            }
            // How long the living's limp body has lain still, and been
            // limp.
            match npc.ragdoll.filter(|_| npc.alive) {
                Some(id) => {
                    npc.limp.step(limp_root(physics, id), dt);
                    // A limp body's fall (0x82191560): from the top of its
                    // arc, landed when touching something no faster than
                    // 5 m/s down; its damage as any fall's (0x82205F20,
                    // [`Npc::land`]: nobody's, the impact's clip skipped as
                    // they are limp, `FULL`); a deadly one kills.
                    if let (Some(touching), Some((at, v))) =
                        (physics.ragdoll_touching(id), physics.ragdoll_root(id))
                        && let Some(d) = npc.limp_fall.step(touching, at.y, v.y)
                    {
                        eprintln!("people: {:08x} limp falls {d:.1} m", npc.spawn.unwrap_or(0));
                        npc.land(d);
                    }
                }
                None => {
                    npc.limp = LimpTimers::default();
                    npc.limp_fall = m2_engine::on_foot::LimpFallWatch::default();
                }
            }
            // Up from a knockdown (or subdued): where the limp body lay,
            // on the ground under it.
            if std::mem::take(&mut npc.rise)
                && npc.alive
                && let Some(id) = npc.ragdoll.take()
            {
                let nodes = physics.ragdoll_nodes(id);
                if let Some(at) = nodes.as_deref().and_then(limp_middle) {
                    let from = at + Vec3::Y;
                    let y = physics
                        .cast_ray(from, -Vec3::Y, 6.0)
                        .map_or(npc.character.position.y, |(d, _)| from.y - d + 0.05);
                    npc.character.position = Vec3::new(at.x, y, at.z);
                    npc.character.velocity = Vec3::ZERO;
                }
                if let Some(yaw) = nodes
                    .as_deref()
                    .and_then(|n| getup_yaw(n, &npc.rig.skeleton.name_hashes))
                {
                    npc.facing = yaw;
                }
                physics.remove_ragdoll(id);
                // For checks: up again from a limp body (after
                // [`LimpTimers`]' limp time).
                eprintln!(
                    "people: {:08x} gets up from limp after {:.1} s, at {:.1}",
                    npc.spawn.unwrap_or(0),
                    npc.limp.limp,
                    npc.character.position
                );
            }
            // A blast's launch: thrown once limp (a body limp already
            // next update), dropped when the blast's window passes without
            // (from the 360 code: 0x8215C560, 0x82428910).
            if let Some(mut l) = npc.launch.take() {
                match npc.ragdoll.filter(|_| npc.fling.is_none()) {
                    Some(id) => physics.launch_ragdoll(id, l.velocity, l.point),
                    None if npc.fling.is_some() => npc.launch = Some(l),
                    None => {
                        if l.wait(dt) {
                            npc.launch = Some(l);
                        }
                    }
                }
            }
            // The dead, and the knocked down, go limp from where they
            // stood, shoved as they were hit (by a blast: launched).
            let Some(push) = npc.fling.take() else {
                continue;
            };
            let push = if npc.launch.is_some() {
                Vec3::ZERO
            } else {
                push
            };
            match npc.ragdoll {
                Some(id) => physics.push_ragdoll(id, push),
                None => {
                    let (nodes, _) = npc.rig.posed();
                    let body = npc.model_matrix();
                    let world: Vec<Mat4> = npc
                        .fall_from
                        .take()
                        .unwrap_or_else(|| nodes.iter().map(|m| body * *m).collect());
                    let id = physics.add_ragdoll_named(
                        &npc.rig.skeleton.name_hashes,
                        &npc.rig.skeleton.parents,
                        &world,
                        Some(&npc.rig.skeleton.inverse_bind),
                        push,
                    );
                    // The living go down with their joint motors on, the
                    // dead limp (0x82421E98: health over 0.01).
                    physics.power_ragdoll(id, npc.alive && npc.hp > 0.01);
                    npc.ragdoll = Some(id);
                    // For checks: a living body gone limp (knocked down).
                    if npc.alive {
                        eprintln!(
                            "people: {:08x} goes limp, knocked down",
                            npc.spawn.unwrap_or(0)
                        );
                    }
                }
            }
            if let (Some(l), Some(id)) = (npc.launch.take(), npc.ragdoll) {
                physics.launch_ragdoll(id, l.velocity, l.point);
            }
        }
        for npc in &mut self.npcs {
            npc.step_lean(dt);
        }
        fight_time::time(fight_time::PATHS, || self.serve_paths(physics, hints));
        self.watch_step(physics, dt);
        // Smarter: those near a soldier who spots her are told where she is.
        if let Some(t) = threat {
            let range = self.smarter.callout_range;
            for from in callouts {
                for npc in &mut self.npcs {
                    if npc.character.position.distance(from) < range {
                        npc.told(t);
                    }
                }
            }
        }
    }

    /// The soldiers fighting by what they are at, in a line (for checking).
    pub fn fight_summary(&self) -> String {
        let mut counts: Vec<(&str, usize)> = Vec::new();
        for state in self.npcs.iter().filter_map(Npc::fight_state) {
            match counts.iter_mut().find(|c| c.0 == state) {
                Some(c) => c.1 += 1,
                None => counts.push((state, 1)),
            }
        }
        if counts.is_empty() {
            return "no soldier fighting".to_owned();
        }
        let parts: Vec<String> = counts.iter().map(|(s, n)| format!("{n} {s}")).collect();
        format!("soldiers {}", parts.join(", "))
    }

    /// Vehicles going through people: `cars` are (model to world,
    /// velocity, model-space hull box, mass in kg) of each one moving.
    /// Anyone a car's hull touches (their capsule, [`in_ram`]) takes the
    /// 360's proxy-contact damage ([`m2_engine::run_over`]: from 6 m/s of
    /// closing, a hundredth of the contact's size times their row's cell
    /// in the damage table `table` for the vehicle's kind) every contact
    /// update, and is knocked flying if it kills; alive, pushed out of its
    /// way and, as the 360 reacts (0x824203F0), knocked down when it took
    /// [`m2_engine::durability::KNOCKDOWN_DAMAGE`] or more, else staggered;
    /// without the table, as before, it kills. Those who don't fight in its path (as wide as it is, and a
    /// little more) dive out of the way, but story characters. The number
    /// of soldiers killed.
    /// The vehicles moving this frame, as [`Self::traffic`] takes them,
    /// for the minds' step-aside and dive ([`m2_engine::ai_goals`]).
    pub fn vehicles_near(&mut self, cars: &[(Mat4, Vec3, (Vec3, Vec3), f32)]) {
        self.moving_vehicles = cars
            .iter()
            .map(|&(at, velocity, (lo, hi), _)| {
                (
                    at.transform_point3((lo + hi) * 0.5),
                    velocity,
                    (hi.x - lo.x) * 0.5,
                )
            })
            .collect();
    }

    pub fn traffic(
        &mut self,
        cars: &[(Mat4, Vec3, (Vec3, Vec3), f32)],
        table: Option<&m2_engine::tuning::DamageTable>,
    ) -> usize {
        let human = m2_assets::name_hash("Human");
        let any = m2_assets::name_hash("Any");
        let kind = m2_assets::name_hash(m2_engine::durability::RAM_KIND);
        let mut killed = 0;
        let her_car = self.her_car;
        let mut deeds = Vec::new();
        let mut struck = Vec::new();
        for (car, &(at, velocity, (lo, hi), mass)) in cars.iter().enumerate() {
            let speed = velocity.length();
            if speed < RUN_OVER {
                continue;
            }
            let to_car = at.inverse();
            let centre = at.transform_point3((lo + hi) * 0.5);
            let heading = velocity.with_y(0.0).normalize_or_zero();
            let width = (hi.x - lo.x) * 0.5;
            for (k, n) in self
                .npcs
                .iter_mut()
                .enumerate()
                .filter(|(_, n)| n.alive && n.landed)
            {
                let p = n.character.position;
                let local = to_car.transform_point3(p);
                if in_ram(local, capsule(&n.motion), (lo, hi)) {
                    // The 360's proxy contact (`m2_engine::run_over`): each
                    // update the hull touches them makes an event, and
                    // the crash step hurts them by its size times their
                    // row's cell for the vehicle's kind, only from 6 m/s
                    // of closing. Inferred: the contact point is the
                    // hull's box nearest their middle and the normal
                    // points from it to them, level; the vehicle's spin
                    // is left out.
                    let middle = p + Vec3::Y * (capsule(&n.motion).1 * 0.5);
                    let point = at.transform_point3(to_car.transform_point3(middle).clamp(lo, hi));
                    let normal = (middle - point).with_y(0.0);
                    let normal = if normal.length_squared() > 1e-6 {
                        normal.normalize()
                    } else {
                        (middle - centre).with_y(0.0).normalize_or(heading)
                    };
                    let touch = m2_engine::run_over::Touch {
                        person_mass: PERSON_MASS,
                        // One the hull already takes along moves with it.
                        person_velocity: n.character.velocity + n.shoved,
                        body_mass: mass,
                        body_velocity: velocity,
                        normal,
                    };
                    let damage = match (touch.event(), table) {
                        (Some(event), Some(t)) => {
                            let row = n.ai.modifier.unwrap_or(human);
                            let cell = t
                                .scale(row, kind)
                                .or_else(|| t.scale(human, kind))
                                .or_else(|| t.scale(row, any))
                                .unwrap_or(1.0);
                            m2_engine::run_over::person_damage(&event, speed, cell)
                        }
                        // Without the table, as before: it kills.
                        (Some(event), None)
                            if event.closing >= m2_engine::run_over::PERSON_CLOSING =>
                        {
                            1000.0
                        }
                        _ => 0.0,
                    };
                    if damage <= 0.0 {
                        continue;
                    }
                    let push = velocity * 1.1 + Vec3::Y * (2.0 + speed * 0.15);
                    // Thrown on at least at the vehicle's speed along the
                    // normal (inferred: what their proxy had when the
                    // ragdoll takes over from it).
                    let along = normal.dot(n.character.velocity);
                    let closing = normal.dot(velocity);
                    if closing > along {
                        n.character.velocity += normal * (closing - along);
                    }
                    // Upright, this is a new hit: its deed, remark and
                    // reaction come once. Down already, the contact only
                    // hurts (inferred: the 360 posts a contact event each
                    // update; how often it counts a deed is not traced).
                    let upright = n.down.is_none();
                    if damage >= VEHICLE_HIT_GIVES_AWAY && !self.vehicle_hits.contains(&car) {
                        self.vehicle_hits.push(car);
                    }
                    // Her car's hit is a contact deed against their
                    // faction (event 0; a person's contact counts whole).
                    if upright
                        && her_car == Some(car)
                        && let Some(f) = n.faction
                    {
                        deeds.push(Infraction::person(
                            f,
                            m2_engine::infractions::DAMAGE,
                            p,
                            n.spawn,
                        ));
                    }
                    // Another's vehicle hurts them on its driver's
                    // account, not hers: no pursuit and no death deed
                    // of hers follow (AllCon001, nightly 2026-12-12: an
                    // Allied vehicle's hit at the Allied HQ became her
                    // `DestroyPerson` and the contract was cancelled).
                    let was = n.account();
                    n.how = How::RunOver;
                    let dead = n.hurt(damage, push);
                    if her_car != Some(car) {
                        n.not_hers(was);
                    }
                    if dead {
                        killed += usize::from(n.soldier);
                    } else if upright {
                        struck.push((k, car));
                        // The 360's reaction to a vehicle's hit
                        // (0x824203F0): from [`m2_engine::durability::KNOCKDOWN_DAMAGE`] up a
                        // `Knockdown` for 0x82423848(5) (0x82422480),
                        // else the stagger the picker gives (0x824220B0).
                        // Already down, a new one changes nothing.
                        let knocked = damage >= m2_engine::durability::KNOCKDOWN_DAMAGE;
                        eprintln!(
                            "run over: a vehicle runs into {:08x} at {closing:.1} m/s for {damage:.1}: {}",
                            n.spawn.unwrap_or(0),
                            if knocked { "Knockdown" } else { "stagger" }
                        );
                        n.panic(centre);
                        if knocked {
                            let seconds = m2_engine::melee::knockdown_seconds(
                                m2_engine::durability::KNOCKDOWN_SECONDS,
                                false,
                                self.rng.next(),
                            );
                            let fling = n.character.velocity;
                            n.knock_down_for(seconds, fling);
                        } else {
                            n.stagger_from(&m2_engine::stagger::Event {
                                direction: velocity.with_y(0.0),
                                direct: true,
                                melee: false,
                                key: Some(kind),
                            });
                        }
                    }
                    continue;
                }
                // In its path in the next couple of seconds: off the line
                // it drives along.
                let rel = (p - centre).with_y(0.0);
                let ahead = rel.dot(heading);
                let side = (rel - heading * ahead).length();
                if ahead > 0.0 && ahead < speed * DODGE_TIME && side < width + 1.5 {
                    let calm = n.flee.is_none();
                    n.panic_from(centre + heading * ahead, velocity);
                    // Getting out of a vehicle's way is the 360's
                    // `ThreatReaction` (request 0x24 from the AI's sense
                    // of a vehicle coming at them, 0x822E02A0), and
                    // `Scared` shows while it lasts (0x8241FE38).
                    if calm && n.flee.is_some() {
                        n.threat_reaction(self.threat_seconds);
                        eprintln!(
                            "face: person {} scared by a vehicle for {}",
                            n.uid,
                            self.threat_seconds
                                .map_or("? s (until settled)".to_owned(), |s| format!("{s:.2} s"))
                        );
                    }
                }
            }
        }
        self.deeds.extend(deeds);
        self.remark_struck(&struck);
        killed
    }

    /// Vehicles moving into people take them along, however slowly
    /// ([`Physics::shove_by_vehicles`]); after
    /// [`traffic`](Self::traffic), whose hits go by how they moved before.
    /// Not the limp (no proxy: their body meets the hull itself), nor
    /// those riding or held in a seat; those about to go limp still are.
    pub fn shove(&mut self, physics: &Physics, dt: f32) {
        for n in &mut self.npcs {
            n.shoved = Vec3::ZERO;
            let riding = n.seat.is_some()
                || n.using
                    .as_ref()
                    .is_some_and(|(_, phase)| !matches!(phase, UsePhase::Walk(_)));
            let up = n.alive && n.down.is_none();
            let falling = n.fall_from.is_none() && (n.fling.is_some() || n.dying.is_some());
            if n.landed && n.ragdoll.is_none() && !riding && (up || falling) {
                n.shoved = physics
                    .shove_by_vehicles(&mut n.character, dt)
                    .unwrap_or_default();
            }
        }
    }

    /// Who shouts this tick: a soldier the first tick they are on alert,
    /// a civilian the first tick they run (once until they calm down).
    /// Index into `npcs`, what, and where (their head).
    pub fn take_shouts(&mut self) -> Vec<(usize, Shout, Vec3)> {
        let mut out = Vec::new();
        for (i, n) in self.npcs.iter_mut().enumerate() {
            let calm = !n.alive || (!n.alert && n.flee.is_none());
            if calm {
                n.shouted = false;
                continue;
            }
            if !n.shouted {
                n.shouted = true;
                let what = if n.soldier { Shout::Alert } else { Shout::Flee };
                out.push((i, what, n.character.position + Vec3::Y * 1.7));
            }
        }
        out
    }

    /// Who `npcs[i]` is, for the log of the stand-in shouts.
    pub fn speaker(&self, i: usize) -> String {
        let Some(n) = self.npcs.get(i) else {
            return "nobody".into();
        };
        format!(
            "{} ({:x}), side {}",
            self.kinds.get(n.kind).map_or("?", |k| k.role.as_str()),
            n.spawn.unwrap_or(0),
            n.faction.unwrap_or("none")
        )
    }

    /// Every soldier killed so far, about or not.
    pub fn all_killed(&self) -> Vec<u32> {
        let mut out: Vec<u32> = self
            .killed
            .iter()
            .copied()
            .chain(
                self.npcs
                    .iter()
                    .filter(|n| !n.alive)
                    .filter_map(|n| n.spawn),
            )
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The scripts put the person a layer places, of spawn `entity`, at
    /// `at`: they stand there, at a post facing the way they do, and there
    /// they stand when they next come. One the scripts have following her
    /// or on a route goes on with it from there, as they would coming into
    /// play there ([`People::update`]); a move ends neither (inferred: the
    /// scripts end them with `Ai.Role` and `Ai.RemoveGoal`).
    pub fn put(&mut self, entity: u32, at: Vec3) {
        self.move_to(entity, at);
        for n in self
            .npcs
            .iter_mut()
            .filter(|n| n.spawn == Some(entity) && n.alive)
        {
            if !matches!(n.brain, Brain::Follow { .. } | Brain::Route { .. }) {
                n.flee = None;
                n.brain = Brain::Post { facing: n.facing };
            }
        }
    }

    /// Records `at` as the place of the person of spawn `entity`, and moves
    /// them there if they are in play, still doing what they were
    /// ([`Npc::moved_to`]).
    fn move_to(&mut self, entity: u32, at: Vec3) {
        self.moved.insert(entity, at);
        if let Some(a) = self.asleep.get_mut(&entity) {
            a.at = at;
            a.post_at = None;
        }
        for n in self
            .npcs
            .iter_mut()
            .filter(|n| n.spawn == Some(entity) && n.alive)
        {
            n.moved_to(at);
        }
        eprintln!("people: the scripts put {entity:08x} at {at:.1}");
    }

    /// The scripts made a person (`Pg.Spawn` of a person's template): they
    /// come into play as a layer's spawn does, once she is near.
    ///
    /// `gravity_scale` is their template's `PhysicsPropertyGravityScaler`
    /// if it has one: then they come into play where they were made, in
    /// the air or not, and fall from there pulled that much
    /// ([`m2_engine::on_foot::scaled_gravity`]), as the 360 has every
    /// object fall. Those without one are set on the ground under where
    /// they were made, as a layer's are (the port's way; invented).
    pub fn scripted_spawn(&mut self, spawn: SpawnPoint, gravity_scale: Option<f32>) {
        eprintln!(
            "people: the scripts make {:?} ({:08x}) at {:.1}{}",
            spawn.name,
            spawn.entity,
            spawn.position,
            gravity_scale.map_or(String::new(), |g| format!(", falling at {g} x gravity"))
        );
        match gravity_scale {
            Some(g) => self.drops.insert(spawn.entity, g),
            None => self.drops.remove(&spawn.entity),
        };
        self.scripted.retain(|s| s.entity != spawn.entity);
        self.scripted.push(spawn);
    }

    /// Says once why a person the scripts made, near enough to stand,
    /// doesn't yet.
    fn say_undrawn(&mut self, s: &SpawnPoint, why: &str) {
        if s.entity >= m2_game::api::FIRST_SPAWNED
            && !is_walker(s.entity)
            && !is_group_member(s.entity)
            && self.scripted_undrawn.insert(s.entity)
        {
            eprintln!(
                "people: the scripts' {:?} ({:08x}) isn't drawn: {why} (model {:08x?})",
                s.template.as_deref().unwrap_or(&s.name),
                s.entity,
                s.model
            );
        }
    }

    /// Whether the scripts made a person as `entity`.
    pub fn made_by_scripts(&self, entity: u32) -> bool {
        self.scripted.iter().any(|s| s.entity == entity)
    }

    /// The scripts moved `entity`. True when it is a person they made and
    /// [`People::update`] has their place from here: one still to come into
    /// play comes in there (their model may still be loading), one in play
    /// is moved and goes on with what they were doing (following her, a
    /// route, running off). False for anyone else, and for one of theirs riding.
    pub fn move_scripted(&mut self, entity: u32, at: Vec3) -> bool {
        if self.aboard.contains(&entity) || !self.made_by_scripts(entity) {
            return false;
        }
        self.move_to(entity, at);
        true
    }

    /// The scripts turned a person they made to `yaw` (radians): as they
    /// stand, or as they will when they come in.
    pub fn turn_scripted(&mut self, entity: u32, yaw: f32) {
        let Some(s) = self.scripted.iter_mut().find(|s| s.entity == entity) else {
            return;
        };
        s.rotation = Quat::from_rotation_y(yaw);
        for n in self.npcs.iter_mut().filter(|n| n.spawn == Some(entity)) {
            n.facing = yaw;
            if matches!(n.brain, Brain::Post { .. }) {
                n.brain = Brain::Post { facing: yaw };
            }
        }
    }

    /// The scripts took away a person they made (`Object.Remove`): they
    /// go, and don't come again.
    pub fn scripted_gone(&mut self, physics: Option<&mut Physics>, entity: u32) {
        self.scripted.retain(|s| s.entity != entity);
        self.drops.remove(&entity);
        let gone: Vec<Option<RagdollId>> = self
            .npcs
            .iter()
            .filter(|n| n.spawn == Some(entity))
            .map(|n| n.ragdoll)
            .collect();
        if gone.is_empty() {
            return;
        }
        if let Some(physics) = physics {
            for doll in gone.into_iter().flatten() {
                physics.remove_ragdoll(doll);
            }
        }
        self.npcs.retain(|n| n.spawn != Some(entity));
        self.active.remove(&entity);
    }

    /// The people whose health changed since the scripts last heard it,
    /// by spawn entity, with their health now: the scripts read it
    /// (`Object.GetHealth`) and watch it (`Event.ObjectHealth`: the
    /// paratrooper sheds his chute below 100). Each is told once a change.
    pub fn take_health_changes(&mut self) -> Vec<(u32, f32)> {
        self.npcs
            .iter_mut()
            .filter_map(|n| {
                let entity = n.spawn?;
                let hp = n.hp.max(0.0);
                if n.reported_hp == Some(hp) || (n.reported_hp.is_none() && hp >= n.most_hp) {
                    return None;
                }
                n.reported_hp = Some(hp);
                Some((entity, hp))
            })
            .collect()
    }

    /// The people who got to the end of a route the scripts sent them
    /// along since the last call: spawn entity, and where they stand. The
    /// scripts hear their goal is done (an outpost's rushers at its flag).
    pub fn take_route_ends(&mut self) -> Vec<(u32, Vec3)> {
        self.npcs
            .iter_mut()
            .filter_map(|n| {
                std::mem::take(&mut n.ended).then_some((n.spawn?, n.character.position))
            })
            .collect()
    }

    /// The scripts have the person of spawn `entity` follow her, keeping
    /// within `near` metres (`Ai.Role` `Follow`), or stop (`None`: another
    /// role). One not yet in play follows once they come.
    /// With `role`, what the role does each think ([`People::follow_steps`]).
    pub fn follow(&mut self, entity: u32, near: Option<f32>, role: Option<FollowRole>) {
        match near {
            Some(near) => {
                self.following.insert(entity, near);
            }
            None => {
                self.following.remove(&entity);
            }
        }
        match role.filter(|_| near.is_some()) {
            Some(r) => {
                eprintln!(
                    "people: {entity:08x} follows her (role: move {:.1} m, max {:.1} m, priority \
                     {:.2}{})",
                    r.move_distance,
                    r.max_distance,
                    r.priority,
                    if r.hard { ", hard" } else { "" }
                );
                self.roles.insert(entity, r);
            }
            None => {
                self.roles.remove(&entity);
            }
        }
        for n in self.npcs.iter_mut().filter(|n| n.spawn == Some(entity)) {
            n.flee = None;
            n.brain = match near {
                Some(near) => Brain::Follow { near },
                None => Brain::Post { facing: n.facing },
            };
        }
        eprintln!(
            "people: {entity:08x} {}",
            if near.is_some() {
                "follows her"
            } else {
                "stops following her"
            }
        );
    }

    /// One think of each `Follow` role (0x822D12A8), with her place and
    /// whether she drives (`None`: she is gone): what each follower in
    /// play or aboard does that is more than standing or walking after her
    /// (those their [`Brain::Follow`] does). A role that ends is dropped
    /// here. Inferred: her vehicle has a seat for them (seats aren't kept
    /// for riders).
    pub fn follow_steps(&mut self, her: Option<(Vec3, bool)>) -> Vec<(u32, FollowStep)> {
        let mut steps = Vec::new();
        for (&e, role) in &self.roles {
            let aboard = self.aboard.contains(&e);
            let leader = match her {
                None => Leader::Gone,
                Some((at, driving)) => {
                    let from = if aboard {
                        Some(at)
                    } else {
                        self.npcs
                            .iter()
                            .find(|n| n.spawn == Some(e) && n.alive)
                            .map(|n| n.character.position)
                    };
                    let Some(from) = from else { continue };
                    let distance = from.with_y(0.0).distance(at.with_y(0.0));
                    if driving {
                        Leader::InVehicle {
                            distance,
                            ours: aboard,
                            seat: true,
                        }
                    } else {
                        Leader::OnFoot { distance }
                    }
                }
            };
            match role.think(leader, aboard) {
                FollowStep::Stay | FollowStep::MoveTo(_) => {}
                step => steps.push((e, step)),
            }
        }
        for (e, step) in &steps {
            if let FollowStep::End(_) = step {
                self.roles.remove(e);
            }
        }
        steps
    }

    /// Those following her in play within `reach` metres (flat) of `at`,
    /// by spawn entity.
    pub fn followers_within(&self, at: Vec3, reach: f32) -> Vec<u32> {
        self.npcs
            .iter()
            .filter(|n| n.alive && matches!(n.brain, Brain::Follow { .. }))
            .filter(|n| n.character.position.with_y(0.0).distance(at.with_y(0.0)) <= reach)
            .filter_map(|n| n.spawn)
            .collect()
    }

    /// Person `entity`, aboard, mans one of her vehicle's guns.
    pub fn man_guns(&mut self, entity: u32) {
        if self.aboard.contains(&entity) {
            self.gunners.insert(entity);
        }
    }

    /// How many aboard man her vehicle's guns.
    pub fn gunners(&self) -> usize {
        self.gunners.len()
    }

    /// One aboard at her vehicle's gun, who aims by `aims`.
    #[cfg(test)]
    pub fn seat_gunner(&mut self, entity: u32, aims: (f32, f32)) {
        self.aboard.insert(entity);
        self.man_guns(entity);
        self.aboard_aim.insert(entity, aims);
    }

    /// Their `Accuracy` and `Honorable`, in the order of their entities
    /// (inferred: which of them has which gun is not kept). One never in
    /// play before getting in has the port's stand-in, a plain VZ
    /// soldier's.
    pub fn gunner_aims(&self) -> Vec<(f32, f32)> {
        let mut who: Vec<u32> = self.gunners.iter().copied().collect();
        who.sort_unstable();
        let d = m2_engine::ai::AiProfile::default();
        who.iter()
            .map(|g| (self.aboard_aim.get(g).copied()).unwrap_or((d.accuracy, d.honorable)))
            .collect()
    }

    /// Those riding her vehicle out of play ([`People::board`]): not a
    /// script helicopter's own riders ([`People::seat_made`]). Before, a
    /// soldier delivery's pilots and soldiers counted, and were set out at
    /// her side the moment they were made, the helicopter left crewless
    /// on its pad (ChiCon051, nightly 2026-12-12).
    pub fn aboard(&self) -> Vec<u32> {
        (self.aboard.iter())
            .filter(|g| !self.seat_made.contains(g))
            .copied()
            .collect()
    }

    /// Where those following her are.
    pub fn followers(&self) -> Vec<Vec3> {
        self.npcs
            .iter()
            .filter(|n| n.alive && matches!(n.brain, Brain::Follow { .. }))
            .map(|n| n.character.position)
            .collect()
    }

    /// Those coming after her on foot by a role: who, where they are, and
    /// the role (its `MaxDistance` is where they give up). Not one the
    /// scripts sent elsewhere meanwhile, whose role stands.
    pub fn follow_ranges(&self) -> Vec<(u32, Vec3, FollowRole)> {
        (self.npcs.iter())
            .filter(|n| n.alive && matches!(n.brain, Brain::Follow { .. }))
            .filter_map(|n| {
                let who = n.spawn?;
                Some((who, n.character.position, *self.roles.get(&who)?))
            })
            .collect()
    }

    /// Those following her are put at `at` (a step apart): for the
    /// autoplay's hops, which she makes past what the alpha can't climb
    /// (a test driver's shortcut, logged as one). How many.
    pub fn bring_followers(&mut self, at: Vec3) -> usize {
        let mut k = 0;
        for n in &mut self.npcs {
            if matches!(n.brain, Brain::Follow { .. }) {
                let a = k as f32 * 1.3 + 1.0;
                n.character.position = at + Vec3::new(a.sin(), 0.2, a.cos()) * 1.5;
                n.character.velocity = Vec3::ZERO;
                n.landed = false;
                k += 1;
            }
        }
        k
    }

    /// The person of spawn `entity` gets into a vehicle (`aboard`: out of
    /// play while they ride, `Vehicle.Enter` by `MrxFollow` as she drives)
    /// or out of it at `at`. Whether they were in play or aboard.
    pub fn board(&mut self, physics: &mut Physics, entity: u32, aboard: bool, at: Vec3) -> bool {
        if aboard {
            let mut was = false;
            self.npcs.retain(|n| {
                if n.spawn != Some(entity) {
                    return true;
                }
                if let Some(doll) = n.ragdoll {
                    physics.remove_ragdoll(doll);
                }
                was = true;
                self.aboard_aim
                    .insert(entity, (n.ai.accuracy, n.ai.honorable));
                false
            });
            if was {
                self.active.remove(&entity);
                self.aboard.insert(entity);
            }
            was
        } else if self.aboard.remove(&entity) {
            self.seat_made.remove(&entity);
            self.gunners.remove(&entity);
            self.moved.insert(entity, at);
            if let Some(a) = self.asleep.get_mut(&entity) {
                a.at = at;
            }
            true
        } else {
            false
        }
    }

    /// Knocks down the civilians worn down to a casualty since the last
    /// update, unless limp or dead by now: the controller's update
    /// (0x822D9C10) on the request bit, `KnockDown` for
    /// 0x82423848(5, not a player): about 5 s spread by one draw of the
    /// engine's random numbers `rng` (stream 1, 0x8215E260(1), the stream
    /// the other knockdowns draw from).
    pub fn casualties_down(&mut self, rng: &mut m2_game::script_math::EngineRng) {
        for n in &mut self.npcs {
            if !std::mem::take(&mut n.casualty_down) || !n.alive || n.ragdoll.is_some() {
                continue;
            }
            let seconds = m2_engine::melee::knockdown_seconds(
                m2_engine::durability::KNOCKDOWN_SECONDS,
                false,
                rng.unit(),
            );
            eprintln!(
                "people: {:08x} civilian casualty: down {seconds:.1} s",
                n.spawn.unwrap_or(0)
            );
            n.knock_down_for(seconds, Vec3::ZERO);
        }
    }

    /// The person the scripts made as `entity` ([`People::scripted_spawn`])
    /// is seated at once, before they came into play (a soldier
    /// delivery's riders, made with their helicopter in the air): aboard
    /// from the start, so they don't come into play where they were made,
    /// as the 360 makes them in their seats. Whether they were such a one.
    pub fn seat_made(&mut self, entity: u32) -> bool {
        let made = !self.active.contains(&entity)
            && !self.npcs.iter().any(|n| n.spawn == Some(entity))
            && self.scripted.iter().any(|s| s.entity == entity);
        if made {
            self.aboard.insert(entity);
            self.seat_made.insert(entity);
        }
        made
    }

    /// The person of spawn `entity`, aboard ([`People::board`],
    /// [`People::seat_made`]), is set out
    /// of their seat at `at`: they come into play there (when she is
    /// near), falling from there if `falls` (as one made in the air, at
    /// full gravity), else stood there. Whether they were aboard.
    pub fn set_out(&mut self, entity: u32, at: Vec3, falls: bool) -> bool {
        if !self.aboard.remove(&entity) {
            return false;
        }
        self.seat_made.remove(&entity);
        self.gunners.remove(&entity);
        self.moved.insert(entity, at);
        if let Some(a) = self.asleep.get_mut(&entity) {
            a.at = at;
        }
        if falls {
            self.drops.insert(entity, 1.0);
        } else {
            self.drops.remove(&entity);
        }
        true
    }

    /// The person of spawn `entity` gets into a vehicle that isn't hers: out
    /// of play while they ride, in play before or not, and not set out at
    /// her side as those riding with her are ([`People::aboard`]).
    pub fn ride_elsewhere(&mut self, physics: &mut Physics, entity: u32, at: Vec3) {
        self.board(physics, entity, true, at);
        self.aboard.insert(entity);
        self.seat_made.insert(entity);
    }

    /// Whether the scripts have the person of spawn `entity` follow her.
    pub fn follows_her(&self, entity: u32) -> bool {
        self.following.contains_key(&entity)
    }

    /// The person of spawn `entity` in play and alive, among `npcs`.
    pub fn index_of(&self, entity: u32) -> Option<usize> {
        let it = |n: &Npc| n.spawn == Some(entity) && n.alive;
        self.npcs.iter().position(it)
    }

    fn one(&self, entity: u32) -> Option<&Npc> {
        Some(&self.npcs[self.index_of(entity)?])
    }

    fn one_mut(&mut self, entity: u32) -> Option<&mut Npc> {
        let i = self.index_of(entity)?;
        self.npcs.get_mut(i)
    }

    /// Where the person of spawn `entity` stands, in play.
    pub fn place_of(&self, entity: u32) -> Option<Vec3> {
        self.one(entity).map(|n| n.character.position)
    }

    /// How fast they go, m/s.
    pub fn speed(&self, entity: u32) -> Option<f32> {
        self.one(entity).map(|n| n.character.velocity.length())
    }

    /// An order ([`crate::orders`]) has them face `to`.
    pub fn heed(&mut self, entity: u32, to: Vec3) {
        if let Some(n) = self.one_mut(entity) {
            n.heed = Some(to);
        }
    }

    /// How far off facing `to` they are, radians.
    pub fn off_heading(&self, entity: u32, to: Vec3) -> Option<f32> {
        use std::f32::consts::{PI, TAU};
        let n = self.one(entity)?;
        let d = (to - n.character.position).with_y(0.0);
        let off = d.x.atan2(d.z) - n.facing;
        Some(((off + PI).rem_euclid(TAU) - PI).abs())
    }

    /// An order has them go for what is at `to`, `first` if before a foe
    /// they see.
    pub fn send_at(&mut self, entity: u32, to: Vec3, first: bool) {
        if let Some(n) = self.one_mut(entity) {
            n.sent_at = Some((to, first));
        }
    }

    /// The speed they run to a vehicle at (`HumanUse`): their
    /// `PursueSpeed`, or `SprintSpeed` when `faster` says it goes faster
    /// than they can.
    pub fn hurry(&self, entity: u32, faster: impl Fn(f32) -> bool) -> f32 {
        self.one(entity).map_or(HUMAN_RUN, |n| {
            let sprint = faster(n.motion.full_speed());
            n.push(if sprint {
                n.ai.sprint_speed
            } else {
                n.ai.pursue_speed
            })
        })
    }

    /// The end of the way they are on ([`People::walk`]) is now `to`, and
    /// they take it at `pace`, m/s.
    pub fn steer(&mut self, entity: u32, to: Vec3, pace: f32) {
        if let Some(last) = self.routes.get_mut(&entity).and_then(|r| r.last_mut()) {
            *last = to;
        }
        if let Some(n) = self.one_mut(entity) {
            n.pace = Some(pace);
            if let Brain::Route { route, .. } = &mut n.brain
                && let Some(last) = route.last_mut()
            {
                *last = to;
            }
        }
    }

    /// They have no order any more: what it had them do is over.
    pub fn release(&mut self, entity: u32) {
        if let Some(n) = self.one_mut(entity) {
            n.heed = None;
            n.sent_at = None;
            n.pace = None;
        }
    }

    /// The person of spawn `entity` rides a vehicle, if they weren't known
    /// to (one of its crew from the start).
    pub fn rides(&mut self, entity: u32) {
        self.aboard.insert(entity);
    }

    /// Where the person of spawn `entity` was last put.
    pub fn put_at(&self, entity: u32) -> Option<Vec3> {
        self.moved.get(&entity).copied()
    }

    /// The scripts send the person of spawn `entity` along `route`
    /// (`Ai.Goal` `PathMove`, or `MoveTo` a point): they run it, then stand
    /// at its end. One not yet in play runs it when they come.
    pub fn walk(&mut self, entity: u32, route: Vec<Vec3>) {
        // The mover's trail keeps the path's points at least √0.3 m apart
        // ([`m2_engine::path_trail::spaced`]).
        let route = m2_engine::path_trail::spaced(&route);
        if route.is_empty() {
            return;
        }
        self.routes.insert(entity, route.clone());
        let mut here = false;
        for n in self
            .npcs
            .iter_mut()
            .filter(|n| n.spawn == Some(entity) && n.alive)
        {
            here = true;
            eprintln!(
                "people: {entity:08x} sent from {:.1} along {} points, first {:.1}",
                n.character.position,
                route.len(),
                route[0]
            );
            n.flee = None;
            n.ended = false;
            n.route = Route::default();
            n.route_near = f32::INFINITY;
            n.route_stall = 0.0;
            n.through = false;
            n.brain = Brain::Route {
                route: route.clone(),
                next: 0,
            };
        }
        if !here {
            eprintln!(
                "people: {entity:08x} sent along {} points, first {:.1}, not in play yet",
                route.len(),
                route[0]
            );
        }
    }

    /// The scripts keep the body of `entity` once dead, or let it be
    /// cleared away (`Human.SetAllowCorpseCleanup`).
    pub fn set_corpse_cleanup(&mut self, entity: u32, allow: bool) {
        if allow {
            self.keep_body.remove(&entity);
        } else {
            self.keep_body.insert(entity);
        }
    }

    /// The dead bodies' list, as the 360's debris manager keeps it
    /// ([`CORPSE_LIST`]): the newly dead come in, and the list is trimmed
    /// to [`CORPSE_LIMIT`], unseen bodies farthest from `focus` first.
    /// Those cleared away are gone for good, as killed.
    fn clean_corpses(&mut self, physics: &mut Physics, focus: Vec3) {
        let mut gone = vec![false; self.npcs.len()];
        for i in 0..self.npcs.len() {
            let n = &self.npcs[i];
            if n.alive || n.listed || n.spawn.is_some_and(|e| self.keep_body.contains(&e)) {
                continue;
            }
            if self.listed_count(&gone) >= CORPSE_LIST {
                self.trim_corpses(focus, &mut gone);
                if self.listed_count(&gone) >= CORPSE_LIST {
                    // Still full: every body in the list goes
                    // (0x8220A6E8).
                    for (j, n) in self.npcs.iter().enumerate() {
                        gone[j] |= n.listed;
                    }
                }
            }
            self.npcs[i].listed = true;
        }
        self.trim_corpses(focus, &mut gone);
        if !gone.contains(&true) {
            return;
        }
        let (active, killed) = (&mut self.active, &mut self.killed);
        let mut i = 0;
        let mut cleared = 0;
        self.npcs.retain(|n| {
            let go = gone[i];
            i += 1;
            if go {
                if let Some(doll) = n.ragdoll {
                    physics.remove_ragdoll(doll);
                }
                if let Some(e) = n.spawn {
                    active.remove(&e);
                    killed.insert(e);
                }
                cleared += 1;
            }
            !go
        });
        self.corpses_cleared += cleared;
    }

    /// Bodies in the list not yet marked `gone`.
    fn listed_count(&self, gone: &[bool]) -> usize {
        self.npcs
            .iter()
            .zip(gone)
            .filter(|(n, g)| n.listed && !**g)
            .count()
    }

    /// Marks `gone` the bodies over [`CORPSE_LIMIT`] the trim takes
    /// ([`corpses_to_trim`]).
    fn trim_corpses(&self, focus: Vec3, gone: &mut [bool]) {
        let listed: Vec<usize> = (0..self.npcs.len())
            .filter(|&i| self.npcs[i].listed && !gone[i])
            .collect();
        if listed.len() <= CORPSE_LIMIT {
            return;
        }
        let scores: Vec<f32> = listed
            .iter()
            .map(|&i| {
                let p = self.npcs[i].character.position;
                let seen = self
                    .view
                    .is_some_and(|v| v.sees(p + Vec3::Y * 0.9, VIEW_SPHERE));
                corpse_score(seen, p.distance(focus))
            })
            .collect();
        for k in corpses_to_trim(&scores, CORPSE_LIMIT) {
            gone[listed[k]] = true;
        }
    }

    /// The scripts keep the person of spawn `entity` from dying, or let
    /// them die again (`Object.SetUnkillable`): one in play at once, one
    /// still to come when they come.
    /// The scripts set AI state `state` of the person of spawn `entity`
    /// (`Ai.SetState`): an `AiBehavior` switch (`Pacifist`,
    /// `NoGrenades`, ...) is kept over the template's, here or still to
    /// come; whether it is one the people here have. From the 360 code
    /// (0x822D7800): the mind's states are bits of one flag word, the
    /// `AiBehavior` switches among them.
    pub fn set_ai_state(&mut self, entity: u32, state: &str, on: bool) -> bool {
        if m2_engine::ai::AiFlags::default().get(state).is_none() {
            return false;
        }
        let states = self.ai_states.entry(entity).or_default();
        states.retain(|(s, _)| !s.eq_ignore_ascii_case(state));
        states.push((state.to_owned(), on));
        for n in self.npcs.iter_mut().filter(|n| n.spawn == Some(entity)) {
            apply_ai_state(n, entity, state, on);
        }
        true
    }

    pub fn set_unkillable(&mut self, entity: u32, on: bool) {
        if on {
            self.unkillable.insert(entity);
        } else {
            self.unkillable.remove(&entity);
        }
        for n in self.npcs.iter_mut().filter(|n| n.spawn == Some(entity)) {
            n.unkillable = on;
        }
    }

    /// The scripts cleared every goal of the person of spawn `entity`
    /// (`Ai.RemoveGoal` with `Handle` 0: the 360 code, 0x822F9188 and
    /// 0x822CEE48, empties the AI's goal list): a route they were sent
    /// along is dropped, here or still to come, and one running it stands
    /// where they are. Following her is a role (`Ai.Role`), not a goal, so
    /// it stays. Whether they had a route.
    pub fn clear_goals(&mut self, entity: u32) -> bool {
        let mut had = self.routes.remove(&entity).is_some();
        for n in self.npcs.iter_mut().filter(|n| n.spawn == Some(entity)) {
            n.ended = false;
            if matches!(n.brain, Brain::Route { .. }) {
                had = true;
                n.route = Route::default();
                n.brain = Brain::Post { facing: n.facing };
            }
        }
        if had {
            eprintln!("people: {entity:08x} has its goals cleared");
        }
        had
    }

    /// The scripts put the person of spawn `entity` into the living world
    /// or take them out (`Ai.LivingWorld` with `Attrib =
    /// "LivingWorldBehaviour"`; `MrxFollow` takes out one following her):
    /// one in play at once, one still to come when they come.
    pub fn set_living_world(&mut self, entity: u32, on: bool) {
        if on {
            self.out_of_living_world.remove(&entity);
        } else {
            self.out_of_living_world.insert(entity);
        }
        for n in self.npcs.iter_mut().filter(|n| n.spawn == Some(entity)) {
            n.living_world = on;
        }
    }

    /// A rider aboard, set out at their seat's exit ([`People::set_out`])
    /// as they were killed in it, comes into play there dead: their body.
    /// From the 360 code: the rider death handler (0x822A5D98) pulls a
    /// seated rider out at the exit (0x822A1280, place 1) before the
    /// kill. Whether they were set out.
    pub fn killed_at_exit(&mut self, entity: u32) -> bool {
        let out = self.moved.contains_key(&entity) && !self.aboard.contains(&entity);
        if out {
            self.dead_in.insert(entity);
        }
        out
    }

    /// The scripts killed the soldier of spawn `entity` (or took it away,
    /// `gone`): dead where they stand, or not there at all. Either way they
    /// don't come back.
    pub fn script_kill(&mut self, physics: &mut Physics, entity: u32, gone: bool) {
        self.killed.insert(entity);
        self.asleep.remove(&entity);
        // Aboard a vehicle that died: they go down with it.
        self.aboard.remove(&entity);
        self.seat_made.remove(&entity);
        self.gunners.remove(&entity);
        if gone {
            let (npcs, active) = (&mut self.npcs, &mut self.active);
            npcs.retain(|n| {
                if n.spawn != Some(entity) {
                    return true;
                }
                if let Some(doll) = n.ragdoll {
                    physics.remove_ragdoll(doll);
                }
                active.remove(&entity);
                false
            });
        } else if let Some(n) = self.npcs.iter_mut().find(|n| n.spawn == Some(entity)) {
            let hers = n.killed_by_her;
            n.no_casualty(|n| n.hurt(f32::INFINITY, Vec3::ZERO));
            // The scripts' doing, not hers.
            n.killed_by_her = hers;
        }
    }

    /// The soldiers (by spawn entity) she killed herself.
    /// A layer went out of the world (unloaded, or unloaded to be read
    /// afresh, as a Retry does): the people of its spawns (`entities`)
    /// go with it, the dead and those following her too, and every record
    /// of them as killed, moved, following or aboard is forgotten, so the
    /// layer loaded again brings them fresh. How many went from play.
    ///
    /// As its vehicles go ([`crate::mission`]'s `drop_layer_vehicles`):
    /// from the 360 code, a layer's release (0x82422978) frees every
    /// instance record it made, and a layer with a damaged object is read
    /// afresh when reloaded (0x8230AD60 mode 2, the bit 0x823F8670 sets).
    /// Kept as killed, a person was told to the scripts as dead again
    /// each tick ([`all_killed`](Self::all_killed)), and the contract
    /// restarted by a Retry, its watcher on him new, was cancelled at once
    /// (the 12-14 nightly's OilCon003: `OilCon003_deliv` 0xc7374, killed
    /// following her, cancelled it again after each of its Retries).
    pub fn layer_gone(&mut self, physics: &mut Physics, entities: &HashSet<u32>) -> usize {
        let before = self.npcs.len();
        self.npcs.retain(|n| match n.spawn {
            Some(e) if entities.contains(&e) => {
                if let Some(doll) = n.ragdoll {
                    physics.remove_ragdoll(doll);
                }
                false
            }
            _ => true,
        });
        for e in entities {
            self.active.remove(e);
            self.killed.remove(e);
            self.moved.remove(e);
            self.asleep.remove(e);
            self.routes.remove(e);
            self.drops.remove(e);
            self.following.remove(e);
            self.roles.remove(e);
            self.aboard.remove(e);
            self.seat_made.remove(e);
            self.dead_in.remove(e);
            self.gunners.remove(e);
        }
        before - self.npcs.len()
    }

    pub fn her_kills(&self) -> HashSet<u32> {
        self.npcs
            .iter()
            .filter(|n| !n.alive && n.killed_by_her)
            .filter_map(|n| n.spawn)
            .collect()
    }

    /// Starts over with these soldiers dead and nobody about (they come
    /// back round the player on the next tick).
    #[cfg(test)]
    pub fn reset(&mut self, killed: impl IntoIterator<Item = u32>) {
        self.npcs.clear();
        self.active.clear();
        self.killed = killed.into_iter().collect();
    }

    /// Those killed on foot since the last call, whoever they are and
    /// whatever side they were on: where each fell, the layer entity that
    /// placed them, their template, and whether they fought her (all there
    /// is to tell a soldier by where no template is known).
    pub fn take_deaths(&mut self) -> Vec<(Vec3, Option<u32>, Option<String>, bool)> {
        self.npcs
            .iter_mut()
            .filter_map(|n| {
                std::mem::take(&mut n.died).then(|| {
                    let at = n.character.position;
                    (at, n.spawn, n.template.clone(), n.soldier)
                })
            })
            .collect()
    }

    /// Calls off every fight (the player went down).
    pub fn stand_down(&mut self) {
        for n in &mut self.npcs {
            n.alert = false;
        }
    }

    /// Whether a spawn of layer `layer` (a state layer or a static
    /// sub-layer; `None`: none known) can stand now: it is in, or which
    /// are in isn't known.
    pub fn layer_in(&self, layer: Option<u32>) -> bool {
        layer.is_none_or(|l| {
            self.state_layers
                .as_ref()
                .is_none_or(|set| set.contains(&l))
        })
    }

    /// The scripts anchor person `entity` (`Ai.Anchor`): within `radius`
    /// metres of `at`, or of where they stand if no place was given.
    /// Whether there was a place to anchor to (one not in play, and no
    /// place given: no).
    pub fn anchor(&mut self, entity: u32, at: Option<Vec3>, radius: f32) -> bool {
        let live = self
            .npcs
            .iter_mut()
            .find(|n| n.spawn == Some(entity) && n.alive);
        let Some(at) = at.or_else(|| live.as_ref().map(|n| n.character.position)) else {
            return false;
        };
        let anchor = Anchor { at, radius };
        self.anchors.insert(entity, anchor);
        if let Some(n) = live {
            n.anchor = Some(anchor);
        }
        true
    }

    /// The scripts changed object `owner`'s attached spawners
    /// (`Ai.TweakAttachedSpawners`): its record as it now stands, empty
    /// for none. Its spawners roll their chance of staying out anew.
    pub fn tweak_spawners(&mut self, owner: u32, record: SpawnerRecord) {
        if record.is_empty() {
            self.spawner_records.remove(&owner);
        } else {
            self.spawner_records.insert(owner, record);
        }
        let slots = &self.spawner_slots;
        self.spawner_rolls
            .retain(|e, _| slots.get(e).is_none_or(|s| s.owner != owner));
    }

    /// The people's live spawners in each of the pool's lists.
    pub fn spawner_pool(&self) -> [usize; 4] {
        let mut n = [0; 4];
        for &k in self.live_kind.values() {
            n[k] += 1;
        }
        n
    }

    /// Whether spawner `entity` is held off by its data or the scripts
    /// ([`spawner_starts`]), as [`refill`](Self::refill) last rolled for
    /// it; held while it has not.
    pub fn spawner_held(&self, entity: u32) -> bool {
        self.spawner_slots.get(&entity).is_some_and(|slot| {
            self.spawner_rolls.get(&entity).is_none_or(|&roll| {
                !spawner_starts(slot, self.spawner_records.get(&slot.owner), roll)
            })
        })
    }

    /// Those on their way to board the vehicle that was in slot `i` of the
    /// scene's plan again: another has it now.
    pub fn forget_vehicle(&mut self, i: usize) {
        for n in &mut self.npcs {
            if n.board_to.is_some_and(|b| b.0 == i) {
                (n.plan, n.plan_for, n.board_to) = (None, None, None);
            }
        }
    }

    /// These spawners stopped: they roll their chance of staying out anew
    /// when they start again (the start test is run at every start,
    /// `Spawner_StartTest` 0x82241C38).
    pub fn forget_rolls(&mut self, spawners: &[u32]) {
        for e in spawners {
            self.spawner_rolls.remove(e);
        }
    }

    /// Whether one of path group `leader`'s people after its first lives,
    /// about or asleep.
    fn group_lives(&self, leader: u32) -> bool {
        self.group_of
            .iter()
            .filter(|(_, of)| of.leader == leader)
            .any(|(e, _)| {
                self.asleep.contains_key(e)
                    || (!self.killed.contains(e)
                        && !self.npcs.iter().any(|n| n.spawn == Some(*e) && !n.alive))
            })
    }

    /// The people of path group `s` after its first, who was made `t` of
    /// the way along: `PathCount` in all (at most [`GROUP_MOST`]), each
    /// `1 / PathCount` of the path on, wrapping round (0x822413A0). Not
    /// ported: `PathSpacing` where that is shorter (0, none, on every
    /// template).
    fn make_group(&mut self, s: &SpawnPoint, t: f32) {
        // The last group's places go, with any whose layer went.
        let of = &mut self.group_of;
        of.retain(|_, p| p.leader != s.entity);
        self.group.retain(|m| of.contains_key(&m.entity));
        let n = s.path_count.min(GROUP_MOST);
        for i in 1..n {
            let along = (t + f32::from(i) / f32::from(n)).fract();
            let (position, piece) = route_point(&s.route, along);
            self.groups_made += 1;
            let entity = GROUP_BASE | (self.groups_made & 0x00ff_ffff);
            self.group_of.insert(
                entity,
                GroupPlace {
                    leader: s.entity,
                    next: (piece + 1).min(s.route.len() - 1),
                    rules: s.rules,
                },
            );
            // No rules of their own: they are no spawner, and send nobody
            // after them.
            self.group.push(SpawnPoint {
                entity,
                position,
                path_count: 0,
                rules: None,
                ..s.clone()
            });
        }
    }

    /// The spawn entities whose spawner sends nobody now
    /// ([`spawner_starts`]).
    fn spawners_held(&mut self) -> HashSet<u32> {
        let mut held = HashSet::new();
        for (&entity, slot) in &self.spawner_slots {
            let roll = match self.spawner_rolls.get(&entity) {
                Some(&r) => r,
                None => {
                    let r = self.rng.range(0.0, 1.0);
                    self.spawner_rolls.insert(entity, r);
                    r
                }
            };
            if !spawner_starts(slot, self.spawner_records.get(&slot.owner), roll) {
                held.insert(entity);
            }
        }
        held
    }

    /// Each spawner sending from its list (not a mission's target) looks
    /// to send its next as the 360's live spawners do
    /// ([`m2_engine::spawner_look`]): its wait, its one out (gone when
    /// dead, or let go past its leash), its radius, its start delay, its
    /// cycle, its skip roll and its deactivate roll. A look that sends
    /// lets its fallen one lie, no longer the spawner's, and readies it
    /// ([`populate`](Self::populate) sends the one); one off or used up is
    /// done for good.
    ///
    /// A hardpoint or seat spawner lives by its owner's health as the
    /// game gives it ([`owners`](Self::owners)): held by the damage gate
    /// (a destroyer's crew, state 3, until the ship is hurt), freed once
    /// the owner is destroyed. **Inferred**: an owner whose health the
    /// port doesn't know is taken as whole.
    fn refill(&mut self, spawns: &[SpawnPoint], focus: Vec3, dt: f32) {
        use m2_engine::spawner_look::{Live, Look, Occupant, Owner};
        let owners = std::mem::take(&mut self.owners);
        // Those whose owner is awake and whose layer is in, nearest first
        // (the port's own order: the 360 starts them as their owners
        // wake). A layer not in has no objects, so no spawners: neither
        // takes a place in the pool nor is used up meanwhile.
        let mut awake: Vec<(f32, &SpawnPoint, m2_engine::spawner_look::Rules)> = Vec::new();
        for s in spawns {
            let Some(rules) = s.rules.filter(|_| !s.list.is_empty()) else {
                continue;
            };
            let id = s.entity;
            let far = Vec2::new(s.position.x - focus.x, s.position.z - focus.z).length();
            let was = self.awake.contains(&id);
            let near = m2_engine::population::hibernation_awake(was, far, self.owner_distance(s));
            if near && self.layer_in(s.layer) {
                self.awake.insert(id);
                awake.push((far, s, rules));
                continue;
            }
            if near {
                self.log_stands(s, "its layer isn't in");
            }
            // Its owner goes to sleep: it stops (`Spawner_StopOwner`
            // 0x822457B8 from `Spawners_FrameStep` 0x82243BB0), to start
            // afresh, from its record, when it wakes.
            if was {
                self.awake.remove(&id);
                self.stop_spawner(id);
                self.used_up.remove(&id);
                self.forget_rolls(&[id]);
                if near {
                    // Its people went with the layer: no group is left.
                    self.group_of.retain(|_, of| of.leader != id);
                } else {
                    self.log_stands(s, "its owner is asleep");
                }
            }
        }
        awake.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.entity.cmp(&b.1.entity)));
        // The live spawners in each of the 360's four lists.
        let mut running = self.spawner_pool();
        for (n, vehicles) in running.iter_mut().zip(self.vehicle_pool) {
            *n += vehicles;
        }
        let held = self.spawners_held();
        for (_, s, mut rules) in awake {
            let id = s.entity;
            if self.mission_soldiers.contains(&id) {
                continue;
            }
            if self.used_up.contains(&id) {
                self.log_stands(s, "used up");
                continue;
            }
            // Held off by the data or the scripts: not started (a start
            // later takes the record afresh).
            if held.contains(&id) {
                if let Some(k) = self.live_kind.get(&id) {
                    running[*k] -= 1;
                }
                self.stop_spawner(id);
                self.log_stands(s, "held off by its data or the scripts");
                continue;
            }
            // Its owner destroyed, it is freed, whatever else it waits for
            // (the first test of `SpawnerA_Update` 0x82240918 and
            // `SpawnerD_Update` 0x822418A8): one it sent who is still to
            // come in doesn't come.
            let owner = owners.get(&self.owner_of(id)).copied().flatten();
            if rules.attached && Owner::of(owner).fraction <= 0.0 {
                if let Some(k) = self.live_kind.get(&id) {
                    running[*k] -= 1;
                }
                self.used_up.insert(id);
                self.stop_spawner(id);
                self.log_stands(s, "its owner is destroyed");
                continue;
            }
            // One whose owner's hardpoint the game can't tell yet (its
            // model not loaded) waits for it: from the 360 code, a
            // spawner's place is its owner's hardpoint, set as it starts
            // (`Spawner_SpawnPlace` 0x82243740 from `SpawnerA_Start`
            // 0x82244B18; inferred: there its owner, model and all, is in
            // the world whenever its spawner starts). Sent from its owner's own place
            // instead, a guard tower's crew came at the tower's foot,
            // 4.6-4.9 m over the ground, and died of the fall (GurCon052,
            // nightly 2026-12-11).
            if self.spawn_place(s).is_none()
                && rules.attached
                && rules.looks.hardpoint != 0
                && !s.list.is_empty()
                && !self.moved.contains_key(&id)
            {
                self.log_stands(s, "its owner's model isn't in yet");
                continue;
            }
            // Not yet live: it starts while its list of the pool has room
            // ([`SPAWNER_CAPS`]; `SpawnerA/B/C/D_Start`).
            if !self.live_kind.contains_key(&id) {
                let k = spawner_list(&rules, s.path_count);
                if running[k] >= SPAWNER_CAPS[k] || running.iter().sum::<usize>() >= SPAWNER_POOL {
                    self.log_stands(s, "no room among the live spawners");
                    continue;
                }
                running[k] += 1;
                self.live_kind.insert(id, k);
            }
            // She is in the seat it fills: it waits until she is out of it
            // (inferred: the 360's seat holds one rider; what its spawner
            // does meanwhile isn't traced).
            if rules.attached && self.her_gun == Some(self.owner_of(id)) {
                self.log_stands(s, "she is in its seat");
                continue;
            }
            // Its look sent one that is still to come in (their model
            // loading, or she not yet within their `Distance`): on the 360
            // they are made there and then, so it has its one. Looked at
            // meanwhile, one that sends once was freed with nobody sent.
            if self.ready.contains(&id) {
                let why = if self.loading_model.contains(&id) {
                    "sent, the model still loading"
                } else {
                    "sent, asleep until she is nearer"
                };
                self.log_stands(s, why);
                continue;
            }
            if let Some(slot) = self.spawner_slots.get(&id) {
                rules.kind = slot.kind;
                // The scripts' cycle for its group, if they set one
                // (`SecondsPerCycle`; from the 360 code, 82243110).
                if let Some(cycle) = self
                    .spawner_records
                    .get(&slot.owner)
                    .and_then(|r| r.groups.get(slot.group as usize)?.seconds_per_cycle)
                {
                    rules.cycle = cycle;
                }
            }
            // Started though off in the data: the scripts turned it on.
            if rules.looks.state == 0 {
                rules.looks.state = 1;
            }
            // A hardpoint or seat spawner whose owner's model has no such
            // hardpoint never starts (`SpawnerA_Start` 0x82244B18,
            // `SpawnerD_Start` 0x82245188).
            let hardpoint = self.spawn_place(s);
            if hardpoint == Some(None) {
                eprintln!(
                    "people: {id:08x}'s owner has no hardpoint {:08x}: the spawner never starts",
                    rules.looks.hardpoint
                );
                self.used_up.insert(id);
                if let Some(k) = self.live_kind.remove(&id) {
                    running[k] -= 1;
                }
                continue;
            }
            let mut owner = Owner::of(owner);
            // `SpawnerType` 3: one of its owner's squads with room.
            let squad = (rules.kind == 3).then(|| self.squad_for(id)).flatten();
            owner.squad = rules.kind != 3 || squad.is_some();
            let place = self
                .moved
                .get(&id)
                .copied()
                .or(hardpoint.flatten().map(|(p, _)| p))
                .unwrap_or(s.position);
            let out = self.npcs.iter().position(|n| n.spawn == Some(id));
            let occupant = match (out, self.asleep.get(&id)) {
                (Some(j), _) => Occupant::Out {
                    alive: self.npcs[j].alive,
                    distance: self.npcs[j].character.position.distance(place),
                },
                // Asleep further off, still its one.
                (None, Some(a)) => Occupant::Out {
                    alive: true,
                    distance: a.at.distance(place),
                },
                (None, None) => Occupant::None,
            };
            // A path group waits for all of its people (0x822413A0).
            let occupant = match occupant {
                Occupant::Out { alive: true, .. } => occupant,
                _ if s.path_count > 0 && self.group_lives(id) => Occupant::Out {
                    alive: true,
                    distance: 0.0,
                },
                _ => occupant,
            };
            let player = Vec2::new(place.x - focus.x, place.z - focus.z).length();
            let (looks, rng) = (&mut self.looks, &mut self.rng);
            let live = looks
                .entry(id)
                .or_insert_with(|| Live::new(&rules, rng.range(0.0, 1.0)));
            let owner = if rules.attached {
                owner
            } else {
                Owner {
                    squad: owner.squad,
                    ..Owner::default()
                }
            };
            let look = live.look(&rules, dt, (occupant, player, owner), &mut || {
                rng.range(0.0, 1.0)
            });
            // A path group is used up once it has fired (state 5).
            let group = s.path_count > 0 && s.route.len() >= 2;
            if look == Look::Spawn && group {
                live.state = 5;
            }
            let why = match (look, occupant) {
                (Look::Spawn, _) => "sent",
                (_, Occupant::Out { alive: true, .. }) => "its one is out",
                _ => live.waits_for(&rules, player, owner),
            };
            let to_squad = std::mem::take(&mut live.to_squad);
            self.log_stands(s, why);
            if to_squad && let Some(j) = out {
                self.join_squad(id, j);
            }
            if look == Look::Spawn
                && let Some(squad) = squad
            {
                self.squad_picks.insert(id, squad);
            }
            match look {
                Look::Release | Look::Spawn => {
                    self.asleep.remove(&id);
                    if let Some(j) = out {
                        if look == Look::Release {
                            eprintln!(
                                "people: {id:08x}'s one is past its leash ({:.0} m): let go",
                                rules.leash.unwrap_or(0.0)
                            );
                        }
                        self.npcs[j].spawn = None;
                        self.active.remove(&id);
                    }
                    if look == Look::Spawn {
                        self.ready.insert(id);
                        self.spawn_log.asked(id, wants(s));
                    }
                }
                Look::Freed => {
                    self.used_up.insert(id);
                    if let Some(k) = self.live_kind.get(&id) {
                        running[*k] -= 1;
                    }
                    self.stop_spawner(id);
                }
                // The start delay ended: a spawner whose record sets word
                // 104 casts its `WindowSpawner` decal (`Spawner_StartEffect`
                // 0x82240118). Its start template is not spawned yet.
                Look::Started => {
                    if rules.looks.rise_in {
                        let rotation = hardpoint.flatten().map_or(s.rotation, |(_, q)| q);
                        let owner = self.owner_of(id);
                        self.window_decals.push((place, rotation, owner));
                    }
                }
                Look::Wait => {}
            }
        }
        self.owners = owners;
    }

    /// Of the squads of `SpawnerType` 3 spawner `id`'s owner, the one it
    /// feeds now ([`m2_engine::spawner_look::pick_squad`]): its members
    /// those alive it was handed, and the spawner's own one still out, who
    /// joins at this look (the 360 hands them over before it asks for
    /// room, 0x822418A8).
    fn squad_for(&self, id: u32) -> Option<u32> {
        let owner = self.owner_of(id);
        let joining = self
            .squad_picks
            .get(&id)
            .filter(|_| self.npcs.iter().any(|n| n.alive && n.spawn == Some(id)))
            .copied();
        let mut mine: Vec<(u32, u32, u32)> = self
            .squads
            .iter()
            .filter(|(_, s)| s.owners.contains(&owner))
            .map(|(&id, s)| {
                let members = self
                    .npcs
                    .iter()
                    .filter(|n| n.alive && n.squad == Some(id))
                    .count() as u32
                    + u32::from(joining == Some(id));
                (id, s.size, members)
            })
            .collect();
        // The 360 keeps them in the order they were mapped; here by id.
        mine.sort_unstable();
        m2_engine::spawner_look::pick_squad(mine)
    }

    /// Spawn `id`'s one (`self.npcs[j]`) joins the squad its spawner
    /// picked (`Spawner_OccupantGone` 0x82243320): no longer the
    /// spawner's, they go to the squad's place, anchored within
    /// [`SPAWNER_RADIUS`] of it.
    fn join_squad(&mut self, id: u32, j: usize) {
        let Some(squad) = self.squad_picks.remove(&id) else {
            return;
        };
        let Some(at) = self.squads.get(&squad).map(|s| s.at) else {
            return;
        };
        // A point within 0.5 m of it (inferred from the goal's random
        // offset, 0x82243320).
        let (r, a) = (
            self.rng.range(0.0, 0.5),
            self.rng.range(0.0, std::f32::consts::TAU),
        );
        let goal = at + Vec3::new(r * a.cos(), 0.0, r * a.sin());
        let n = &mut self.npcs[j];
        n.spawn = None;
        n.squad = Some(squad);
        n.anchor = Some(Anchor {
            at,
            radius: SPAWNER_RADIUS,
        });
        n.brain = Brain::Route {
            route: vec![goal],
            next: 0,
        };
        self.active.remove(&id);
        eprintln!("people: {id:08x}'s one joins squad {squad:08x}, going to {goal:.1}");
    }

    /// Spawner `id` is no longer live: its look, its readiness, its draw
    /// and its squad pick go.
    fn stop_spawner(&mut self, id: u32) {
        // Its one still in its seat is asked out (`Spawner_EjectHeldRider`
        // 0x822424B0): they climb out and are on foot.
        for n in self.npcs.iter_mut().filter(|n| n.spawn == Some(id)) {
            if n.seat.take().is_some() {
                eprintln!("people: {id:08x} stopped: its one gets out of the seat");
            }
        }
        self.looks.remove(&id);
        self.live_kind.remove(&id);
        self.loading_model.remove(&id);
        self.ready.remove(&id);
        self.picks.remove(&id);
        self.squad_picks.remove(&id);
    }

    /// Spawner `s` stands as `why` says, for the log.
    fn log_stands(&mut self, s: &SpawnPoint, why: &'static str) {
        let name = s.template.as_deref().unwrap_or(&s.name);
        self.spawn_log.stands(s.entity, name, wants(s), why);
    }

    /// The `Distance` spawn `s`'s person wakes by: the scripts', else the
    /// data's ([`SpawnPoint::distance`]).
    fn distance_of(&self, s: &SpawnPoint) -> f32 {
        let own = self.set_distances.get(&s.entity).copied();
        own.filter(|_| s.list.is_empty()).unwrap_or(s.distance)
    }

    /// The `Distance` the owner of spawner `s` wakes by.
    fn owner_distance(&self, s: &SpawnPoint) -> f32 {
        let set = self.set_distances.get(&self.owner_of(s.entity));
        set.copied().unwrap_or(s.owner_distance)
    }

    /// The entity owning spawn `id`'s spawner record (`id` itself for an
    /// entity's own).
    fn owner_of(&self, id: u32) -> u32 {
        self.spawner_slots.get(&id).map_or(id, |s| s.owner)
    }

    /// Where hardpoint or seat spawner `s` sends its one from
    /// ([`m2_engine::spawner_look::place`]): `Some(None)` where its owner
    /// has no such hardpoint, `None` for any other spawn or while the
    /// game can't tell.
    fn spawn_place(&self, s: &SpawnPoint) -> Option<Option<(Vec3, Quat)>> {
        let rules = s
            .rules
            .filter(|r| r.attached && r.looks.hardpoint != 0 && !s.list.is_empty())?;
        let at = self
            .hardpoints
            .get(&(self.owner_of(s.entity), rules.looks.hardpoint))?;
        Some(at.map(|at| m2_engine::spawner_look::place(at, rules.looks.rise_in)))
    }

    /// The owners' hardpoints the hardpoint and seat spawners within
    /// reach of `focus` send from, (owner entity, name hash), for the game
    /// to fill [`hardpoints`](Self::hardpoints) and
    /// [`owners`](Self::owners) with.
    pub fn owners_wanted(&self, spawns: &[SpawnPoint], focus: Vec3) -> Vec<(u32, u32)> {
        let mut out: Vec<(u32, u32)> = spawns
            .iter()
            .filter(|s| {
                s.rules
                    .is_some_and(|r| r.attached && r.looks.hardpoint != 0)
                    && !s.list.is_empty()
                    && !self.used_up.contains(&s.entity)
                    && m2_engine::population::hibernation_awake(
                        true,
                        Vec2::new(s.position.x - focus.x, s.position.z - focus.z).length(),
                        self.owner_distance(s),
                    )
            })
            .filter_map(|s| Some((self.owner_of(s.entity), s.rules?.looks.hardpoint)))
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Whether spawn `entity` at `at` may come into play by the passers-by
    /// rule: anyone not a passer-by; a passer-by within [`PERSON_KEEP`]
    /// of `focus`, or beyond it only where a player sees them. Inferred
    /// from the 360's: its far ring places people where they come out in
    /// sight (0x8226A438's flags), and its keep test takes them beyond
    /// 50 m unseen (0x82263318), so one is never made only to be taken.
    ///
    /// [`PERSON_KEEP`]: m2_engine::population::PERSON_KEEP
    fn walker_comes(&self, entity: u32, at: Vec3, focus: Vec3) -> bool {
        use m2_engine::population::{PERSON_KEEP, PERSON_SEEN_BALL};
        !is_walker(entity)
            || Vec2::new(at.x - focus.x, at.z - focus.z).length() <= PERSON_KEEP
            || self
                .view
                .as_ref()
                .is_none_or(|v| v.sees(at + Vec3::Y * 0.9, PERSON_SEEN_BALL))
    }

    /// Passers-by about, and those put out and still to come in.
    pub fn walkers_out(&self) -> usize {
        let about = self
            .npcs
            .iter()
            .filter(|n| n.spawn.is_some_and(is_walker))
            .count();
        about
            + self
                .placed
                .iter()
                .filter(|(s, _)| !self.active.contains(&s.entity))
                .count()
    }

    /// A retry load's transients (`World_RemoveTransients`, 0x82211670):
    /// every passer-by goes, those about and those put out still to come
    /// in, as the 360 removes every object its people placer made (flag
    /// 0x40, set at 0x8226C3C4). Returns how many went.
    pub fn remove_walkers(&mut self, physics: &mut Physics) -> usize {
        // Those put out and not yet in (one in keeps its placed entry).
        let mut gone = self
            .placed
            .iter()
            .filter(|(s, _)| is_walker(s.entity) && !self.active.contains(&s.entity))
            .count();
        self.placed.retain(|(s, _)| !is_walker(s.entity));
        let (active, following) = (&mut self.active, &mut self.following);
        self.npcs.retain(|n| match n.spawn {
            Some(id) if is_walker(id) => {
                if let Some(doll) = n.ragdoll {
                    physics.remove_ragdoll(doll);
                }
                active.remove(&id);
                following.remove(&id);
                gone += 1;
                false
            }
            _ => true,
        });
        gone
    }

    /// A passer-by the people placer put out: they come in as a spawn.
    pub fn place_walker(&mut self, s: SpawnPoint) {
        self.placed.push((s, 0.0));
    }

    fn populate(&mut self, physics: &mut Physics, spawns: &[SpawnPoint], focus: Vec3) {
        let far = |p: Vec3, d: f32| Vec2::new(p.x - focus.x, p.z - focus.z).length() > d;
        // People out of range, or whose layer went, go.
        let layers = self.state_layers.as_ref();
        let (active, killed) = (&mut self.active, &mut self.killed);
        let following = &self.following;
        let view = self.view.as_ref();
        let mut walkers_taken = 0;
        let passes_for = self.disguised_as;
        // Going to sleep: past their wake radius and the margin.
        let asleep = &mut self.asleep;
        let sleeps = |n: &Npc| {
            let p = n.character.position;
            !m2_engine::population::hibernation_awake(
                true,
                Vec2::new(p.x - focus.x, p.z - focus.z).length(),
                n.distance,
            )
        };
        self.npcs.retain(|n| match n.spawn {
            // Following her, they stay with her.
            Some(id) if following.contains_key(&id) => true,
            // A passer-by goes past 100 m, or past 50 m unseen, two at
            // most a pass (0x82263318, 0x82263590). The viewer's point is
            // where she is (inferred; the 360's is her camera or the point
            // ahead of it on foot, the nearer).
            Some(id)
                if is_walker(id)
                    && walkers_taken < m2_engine::population::PERSON_MOST_TAKEN
                    && m2_engine::population::person_goes(
                        Vec2::new(
                            n.character.position.x - focus.x,
                            n.character.position.z - focus.z,
                        )
                        .length(),
                        view.is_none_or(|v| {
                            v.sees(
                                n.character.position + Vec3::Y * 0.9,
                                m2_engine::population::PERSON_SEEN_BALL,
                            )
                        }),
                    ) =>
            {
                walkers_taken += 1;
                if let Some(doll) = n.ragdoll {
                    physics.remove_ragdoll(doll);
                }
                active.remove(&id);
                if !n.alive {
                    killed.insert(id);
                }
                false
            }
            Some(id)
                if sleeps(n)
                    || n.layer
                        .zip(layers)
                        .is_some_and(|(l, set)| !set.contains(&l)) =>
            {
                let layer_out = n
                    .layer
                    .zip(layers)
                    .is_some_and(|(l, set)| !set.contains(&l));
                if n.alive && !layer_out && !is_walker(id) && n.seat.is_none() {
                    asleep.insert(
                        id,
                        Asleep {
                            at: n.character.position,
                            facing: n.facing,
                            hp: n.hp,
                            kind: n.kind,
                            soldier: n.soldier,
                            fooled: n.faction.is_some() && n.faction == passes_for,
                            listed: n.listed_spawn,
                            post_at: n.post_at,
                            subdued: n.down == Some(Down::Subdued),
                        },
                    );
                }
                if let Some(doll) = n.ragdoll {
                    physics.remove_ragdoll(doll);
                }
                active.remove(&id);
                if !n.alive {
                    killed.insert(id);
                }
                false
            }
            // Put out of a seat, they go once out of range too.
            None if n.put_out && sleeps(n) => {
                if let Some(doll) = n.ragdoll {
                    physics.remove_ragdoll(doll);
                }
                false
            }
            _ => true,
        });
        // Said once each, for checking against the layers the game loads:
        // static sub-layers whose people near here don't stand (not while
        // which are in is still to come).
        if self
            .state_layers
            .as_ref()
            .is_some_and(|set| !set.is_empty())
        {
            for s in spawns
                .iter()
                .filter(|s| s.static_layer && !far(s.position, come_within(s.entity, s.distance)))
            {
                if let Some(l) = s.layer
                    && !self.layer_in(s.layer)
                    && self.unloaded.insert(l)
                {
                    eprintln!(
                        "people: static layer {l:08x} isn't loaded: {:?} and its other people don't stand",
                        s.name
                    );
                }
            }
        }
        // One the scripts made a mission's target after they stood (a
        // guard whose objective comes later) fights from then on; one she
        // passes for, once she no longer does.
        for n in &mut self.npcs {
            if !n.soldier
                && (n.faction.is_none() || n.faction != passes_for)
                && n.spawn.is_some_and(|e| self.mission_soldiers.contains(&e))
            {
                n.soldier = true;
                n.held = false;
                eprintln!(
                    "people: {:?} ({:08x}) is a mission's target now: fights",
                    self.kinds[n.kind].role,
                    n.spawn.unwrap_or(0)
                );
            }
        }
        // People who come into range: a mission's targets first, then the
        // nearest. Where the scripts put someone, they stand. Those whose
        // layer went out wake no more.
        if let Some(set) = &self.state_layers
            && !self.asleep.is_empty()
        {
            for s in spawns {
                if s.layer.is_some_and(|l| !set.contains(&l)) {
                    self.asleep.remove(&s.entity);
                }
            }
        }
        let walkers = self
            .npcs
            .iter()
            .filter(|n| n.spawn.is_some_and(is_walker))
            .count();
        // Spawners the data or the scripts hold off send nobody.
        let held = self.spawners_held();
        let mut near: Vec<(f32, &SpawnPoint, Vec3)> = spawns
            .iter()
            .map(|s| {
                let slept = self.asleep.get(&s.entity).map(|a| a.at);
                (s, slept.or(self.moved.get(&s.entity).copied()))
            })
            .filter(|&(s, moved)| {
                !self.active.contains(&s.entity)
                    // One of the scripts' brought in another way
                    // ([`People::bring_scripted`]) is in play already.
                    && !(s.entity >= m2_game::api::FIRST_SPAWNED
                        && self.npcs.iter().any(|n| n.spawn == Some(s.entity)))
                    && !held.contains(&s.entity)
                    // A spawner sending from its list goes by its looks,
                    // not by its last one having fallen.
                    && (!self.killed.contains(&s.entity)
                        || (s.rules.is_some() && !s.list.is_empty()))
                    && !self.aboard.contains(&s.entity)
                    && !far(
                        moved.unwrap_or(s.position),
                        come_within(s.entity, self.distance_of(s)),
                    )
                    && self.walker_comes(s.entity, moved.unwrap_or(s.position), focus)
                    && self.layer_in(s.layer)
            })
            .map(|(s, moved)| {
                let at = moved.unwrap_or(s.position);
                (at.distance(focus), s, at)
            })
            .collect();
        // A mission's targets, and those the scripts sent somewhere (the
        // villa's waves, `Ai.Goal` `PathMove`), come first.
        let (targets, routes, following) = (&self.mission_soldiers, &self.routes, &self.following);
        let drops = &self.drops;
        let wanted = |e: &u32| {
            targets.contains(e)
                || routes.contains_key(e)
                || following.contains_key(e)
                || drops.contains_key(e)
        };
        near.sort_by(|a, b| {
            (!wanted(&a.1.entity))
                .cmp(&!wanted(&b.1.entity))
                .then(a.0.total_cmp(&b.0))
        });
        // Passers-by: as many as the zone wants (the 360 holds 512 brains,
        // [`civilians`](m2_engine); no other cap).
        let mut walker_room = self.walker_cap.saturating_sub(walkers);
        for (_, s, at) in near {
            let target = self.mission_soldiers.contains(&s.entity);
            // Sent somewhere, or following her (a VIP released), or made
            // in the air by the scripts (a paratrooper: the 360's script
            // objects are in the world from creation, 0x823FE2A0).
            let sent = self.routes.contains_key(&s.entity)
                || self.following.contains_key(&s.entity)
                || self.drops.contains_key(&s.entity);
            // A spawner sending from its list sends only when its look
            // says so ([`People::refill`]).
            let listed = s.rules.is_some() && !s.list.is_empty();
            let slept = self.asleep.get(&s.entity).copied();
            if listed && !target && !sent && slept.is_none() && !self.ready.contains(&s.entity) {
                continue;
            }
            // Nor into the seat she is in ([`People::refill`]).
            if listed
                && s.rules.is_some_and(|r| r.attached)
                && self.her_gun == Some(self.owner_of(s.entity))
            {
                continue;
            }
            let walks = is_walker(s.entity);
            if walks && walker_room == 0 && !target && !sent {
                continue;
            }
            let who = match slept {
                // As they were, though a mission's target by now fights.
                Some(a) => Who::Kind {
                    kind: a.kind,
                    fights: a.soldier || target,
                    listed: a.listed,
                },
                None => self.who(s, target),
            };
            let (kind, fights, listed) = match who {
                Who::Kind {
                    kind,
                    fights,
                    listed,
                } => (kind, fights, listed),
                // One whose model is still loading keeps their place, so
                // spawns further off don't take it meanwhile.
                Who::Waiting => {
                    walker_room = walker_room.saturating_sub(usize::from(walks));
                    if self.ready.contains(&s.entity) {
                        self.loading_model.insert(s.entity);
                    }
                    self.say_undrawn(s, "their model is still loading");
                    continue;
                }
                Who::Nobody => {
                    self.say_undrawn(s, "no model to draw them in");
                    // A spawner's pick that comes to nobody is over: it
                    // draws again after its cycle.
                    if self.ready.remove(&s.entity) {
                        self.picks.remove(&s.entity);
                        self.loading_model.remove(&s.entity);
                        eprintln!(
                            "people: {:08x} ({}) sent one who can't be drawn: nobody comes",
                            s.entity, s.name
                        );
                    } else if is_group_member(s.entity) {
                        // One of a path group's is over for good: the
                        // group goes on without them.
                        self.group_of.remove(&s.entity);
                    }
                    continue;
                }
            };
            walker_room = walker_room.saturating_sub(usize::from(walks));
            self.asleep.remove(&s.entity);
            if s.entity >= m2_game::api::FIRST_SPAWNED && !walks && !is_group_member(s.entity) {
                eprintln!(
                    "people: the scripts' {:?} ({:08x}) comes into play as {:?}",
                    s.template.as_deref().unwrap_or(&s.name),
                    s.entity,
                    self.kinds[kind].role
                );
            }
            // A path spawner's person is made on its path, at a random
            // point along it, not at the spawner's own place (0x822413A0,
            // [`m2_engine::population::Spawner::path_count`]); they walk
            // on from there.
            let on_path = s.path_count > 0
                && s.route.len() >= 2
                && !self.moved.contains_key(&s.entity)
                && slept.is_none()
                && !sent;
            let (at, first) = if on_path {
                let t = self.rng.range(0.0, 1.0);
                let (p, seg) = route_point(&s.route, t);
                eprintln!(
                    "people: {:08x} made on its spawner's path at {p:.1} ({:.0}% along)",
                    s.entity,
                    t * 100.0
                );
                self.make_group(s, t);
                (p, (seg + 1).min(s.route.len() - 1))
            } else {
                // One of a path group's people starts on the path too.
                let next = self.group_of.get(&s.entity).map_or(0, |p| p.next);
                (at, next)
            };
            // A hardpoint or seat spawner's one comes at its owner's
            // hardpoint, facing as it does ([`Self::spawn_place`]).
            let placed = if sent || on_path || slept.is_some() || self.moved.contains_key(&s.entity)
            {
                None
            } else {
                self.spawn_place(s).flatten()
            };
            let at = placed.map_or(at, |(p, _)| p);
            let forward = placed.map_or(s.rotation, |(_, q)| q) * Vec3::Z;
            let facing = forward.x.atan2(forward.z);
            let brain = if let Some(&near) = self.following.get(&s.entity) {
                Brain::Follow { near }
            } else if let Some(route) = self.routes.get(&s.entity) {
                eprintln!(
                    "people: {:08x} comes in at {at:.1} to run the route the scripts gave",
                    s.entity
                );
                Brain::Route {
                    route: route.clone(),
                    next: 0,
                }
            } else if s.route.len() >= 2 && !self.moved.contains_key(&s.entity) {
                Brain::Patrol {
                    route: s.route.clone(),
                    next: first,
                    step: 1,
                    wait: 0.0,
                }
            } else {
                Brain::Post { facing }
            };
            self.active.insert(s.entity);
            self.loading_model.remove(&s.entity);
            if let Some(leader) = self.group_of.get(&s.entity).map(|p| p.leader)
                && slept.is_none()
            {
                self.spawn_log.made(leader);
            }
            if self.ready.remove(&s.entity) {
                self.spawn_log.made(s.entity);
                let owner = self.owner_of(s.entity);
                // Kept for the mission to take; not past 256 without one.
                if self.spawned_by.len() >= 256 {
                    self.spawned_by.remove(0);
                }
                self.spawned_by.push(owner);
            }
            self.picks.remove(&s.entity);
            let mut npc = Npc::new(
                kind,
                &self.kinds[kind].rig,
                at,
                facing,
                brain,
                Some(s.entity),
            );
            npc.layer = s.layer;
            npc.distance = self.distance_of(s);
            npc.listed_spawn = listed;
            if let Some(ai) = s.ai {
                npc.ai = ai;
                npc.ai_run = true;
            }
            // Their template's `Health` (a plain VZ soldier's 100 when none
            // speaks for them).
            npc.hp = npc.ai.health;
            npc.most_hp = npc.ai.health;
            // Awake again: as they went to sleep.
            if let Some(a) = slept {
                npc.hp = a.hp;
                npc.facing = a.facing;
                npc.post_at = a.post_at;
                npc.down = a.subdued.then_some(Down::Subdued);
                self.woken += 1;
                if self.woken.is_power_of_two() {
                    eprintln!(
                        "people: {} woke where they slept (last {:08x}, health {:.0}); {} about, {} asleep",
                        self.woken,
                        s.entity,
                        a.hp,
                        self.npcs.len(),
                        self.asleep.len()
                    );
                }
            }
            npc.soldier = fights;
            // An army's soldier (by their template's name): they fight as
            // their faction does.
            // One of a list is whom the pick made them: a civilian from a
            // list with soldiers in it is no soldier (before, all were of
            // the first entry's army).
            let pick = listed.and_then(|i| s.list.get(i)).map(|p| p.0.as_str());
            npc.template = pick.or(s.template.as_deref()).map(str::to_owned);
            npc.faction = match pick {
                Some(t) => faction_of(t),
                None => [s.template.as_deref(), Some(s.name.as_str())]
                    .into_iter()
                    .flatten()
                    .chain(s.list.first().map(|(t, _, _)| t.as_str()))
                    .find_map(faction_of),
            };
            // None of a faction she passes for fights her; one who went to
            // sleep while she did, and wakes when she no longer does, fights
            // as his faction does. Any other sleeper fights if he did as he
            // went to sleep, or is a mission's target by now; what she did to
            // him alone is not kept, so the next change of sides goes by who he
            // is ([`Self::refresh_sides`]).
            if let Some(f) = npc.faction {
                npc.soldier = !self.passes_for(f)
                    && (fights || (slept.is_some_and(|a| a.fooled) && self.fights_for(f)));
            }
            // A story character the layers place is the scripts': where
            // they are put, they stay.
            npc.held = !fights && listed.is_none() && npc.faction.is_none();
            // Their own template's gun (in the catalogue's model too); a
            // spawner's pick's, by their template. None: empty-handed.
            (npc.gun, npc.launcher) = match pick {
                Some(t) => self.weapons_of(kind, t),
                None => (s.gun.or(self.kinds[kind].gun), s.launcher),
            };
            npc.outfit = self.dress(kind, s);
            npc.voice = self.voice_of(kind, s.template.as_deref().unwrap_or(&s.name), &npc.outfit);
            // Anchored by the scripts before they stood, else by their
            // spawner if it is of the type that anchors whom it sends
            // (from the 360 code, 82243320: to its place, within 50 m),
            // else by their layer's or template's `Anchor` (0x822D7310:
            // to where they stand, within `AnchorDist`).
            npc.anchor = self
                .anchors
                .get(&s.entity)
                .copied()
                .or_else(|| {
                    self.spawner_slots
                        .get(&s.entity)
                        .filter(|slot| slot.kind == ANCHORING_SPAWNER)
                        .map(|_| Anchor {
                            at: s.position,
                            radius: SPAWNER_RADIUS,
                        })
                })
                .or_else(|| {
                    self.layer_anchors.get(&s.entity).map(|&radius| {
                        npc.anchor_reset = self.layer_anchor_resets.get(&s.entity).copied();
                        Anchor {
                            at: s.position,
                            radius,
                        }
                    })
                });
            // A seat spawner's one sits in its owner's seat; a rise-in
            // spawner's (`SpawnerType` 0) in its helper's, sliding up into
            // it ([`m2_engine::spawner_look::seated`]). **Inferred**: the
            // helper (template 0x2A8EFC41) isn't made; its seat is taken
            // as the spawn place.
            if let (Some(at), Some(rules)) = (placed, s.rules) {
                let kind = self
                    .spawner_slots
                    .get(&s.entity)
                    .map_or(rules.kind, |slot| slot.kind);
                npc.seat =
                    m2_engine::spawner_look::seated(spawner_list(&rules, s.path_count), kind, at);
                npc.seat_of = npc.seat.map(|_| self.owner_of(s.entity));
                if let Some(seat) = &npc.seat {
                    npc.character.position = seat.place();
                    eprintln!(
                        "people: {:08x}'s one is seated at {:.1}{}",
                        s.entity,
                        seat.at,
                        if seat.progress < 1.0 {
                            ", rising in"
                        } else {
                            ""
                        }
                    );
                }
            }
            // Made in the air with a gravity scale (a paratrooper): falling
            // from where they were made, pulled that much of their
            // template's `Gravity`.
            if let Some(&scale) = self.drops.get(&s.entity) {
                let gravity = self.kinds[kind]
                    .motion
                    .map_or(m2_engine::physics::GRAVITY, |m| m.gravity);
                npc.dropped = true;
                npc.character.gravity = m2_engine::on_foot::scaled_gravity(gravity, scale);
            }
            // Killed in their seat: their body lies at the exit.
            if self.dead_in.remove(&s.entity) {
                npc.no_casualty(|n| n.hurt(f32::INFINITY, Vec3::ZERO));
                eprintln!("people: {:08x} comes in dead at {at:.1}", s.entity);
            }
            self.tell(s, &npc);
            self.npcs.push(npc);
        }
    }

    /// A look for one of kind `kind` spawned at `s`: of the parts their
    /// template's `ModelMixerProfile` lets them wear in their model (every
    /// part, for a template naming none or one the model lacks), a random
    /// pick ([`m2_engine::Looks::pick`]); empty (the model's own) for a
    /// model with no mixer. Each new look is said once.
    fn dress(&mut self, kind: usize, s: &SpawnPoint) -> Vec<bool> {
        let template = s.template.clone().unwrap_or_else(|| s.name.clone());
        self.dress_as(kind, &template)
    }

    /// A look for someone of kind `kind` spawned as template `template`
    /// (a template's own model is dressed as that template), as
    /// [`dress`](Self::dress) picks one.
    pub(crate) fn dress_as(&mut self, kind: usize, template: &str) -> Vec<bool> {
        let k = &self.kinds[kind];
        let Some(looks) = k.model.looks.clone() else {
            return Vec::new();
        };
        let template = if k.named { &k.role } else { template }.to_owned();
        let model = k.model.hash;
        let profile = self.profile_of(k, &template);
        let rng = &mut self.rng;
        let (picked, hidden) = looks.pick(profile, |n| {
            ((rng.next() * n as f32) as usize).min(n.saturating_sub(1))
        });
        let has = profile.is_some_and(|p| looks.mixer.profiles.iter().any(|x| x.0 == p));
        if self.looks_seen.insert((kind, picked.clone())) {
            eprintln!(
                "look: {template:?} in {model:08x}, profile {} ({}): parts {picked:?}; {} looks so far",
                profile.map_or_else(|| "none".to_owned(), |p| format!("{p:08x}")),
                if has { "its own" } else { "every part" },
                self.looks_seen.len()
            );
        }
        hidden
    }

    /// The mixer profile of one of kind `k` spawned as `template`.
    fn profile_of(&self, k: &PersonKind, template: &str) -> Option<u32> {
        let name = if k.named { &k.role } else { template };
        self.mixer_profiles.get(&name.to_ascii_lowercase()).copied()
    }

    /// The chatter table the looks `outfit` give one of kind `kind` spawned
    /// as `template` ([`m2_engine::chatter_lines::VoicesByLook`]); `None`
    /// for a model with no mixer or in no row.
    fn voice_of(&self, kind: usize, template: &str, outfit: &[bool]) -> Option<u32> {
        let k = &self.kinds[kind];
        let parts = &k.model.looks.as_ref()?.mixer.parts;
        self.voices
            .table(k.model.hash, self.profile_of(k, template)?, |node| {
                parts.iter().any(|p| {
                    p.name_hash == node
                        && p.node
                            .is_some_and(|n| outfit.get(usize::from(n)) == Some(&false))
                })
            })
    }

    /// Says whom spawn `s` first stands as, once per kind and template:
    /// for checking the models and guns against the data.
    fn tell(&mut self, s: &SpawnPoint, npc: &Npc) {
        let template = s.template.clone().unwrap_or_default();
        if !self.told.insert((npc.kind, template.clone())) {
            return;
        }
        let k = &self.kinds[npc.kind];
        let model = if k.named {
            format!("its template's own model {:08x}", k.model.hash)
        } else {
            format!(
                "the catalogue's {} model {:08x} (by its name: no model of its own that will do)",
                k.role, k.model.hash
            )
        };
        let what = match (npc.soldier, npc.held) {
            (true, _) => "fights",
            (false, true) => "a story character: stays where put",
            (false, false) => "doesn't fight",
        };
        let gun = match (npc.gun, npc.launcher) {
            (Some(g), _) => format!(
                "{:#x} ({:.0} a minute, {} a round)",
                g.template, g.rate_of_fire, g.damage
            ),
            (None, Some(l)) => format!("none, launcher {:#x}", l.template),
            (None, None) => "none: empty-handed".to_owned(),
        };
        eprintln!(
            "people: {:?} (template {template:?}, as {:?}) stands in {model}, {what}, gun {gun}",
            s.name, k.role
        );
    }
}

/// A small xorshift generator: where people stroll and whom spawners
/// send out need no more.
#[derive(Debug)]
struct Rng(u64);

impl Default for Rng {
    fn default() -> Self {
        Self(0x9e37_79b9_7f4a_7c15)
    }
}

impl Rng {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }

    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next()
    }

    /// A point on the ground plane between `lo` and `hi` metres away.
    fn ring(&mut self, lo: f32, hi: f32) -> Vec3 {
        let a = self.range(0.0, std::f32::consts::TAU);
        let r = self.range(lo, hi);
        Vec3::new(a.sin() * r, 0.0, a.cos() * r)
    }

    /// A point on the ground plane within `r` metres.
    fn disc(&mut self, r: f32) -> Vec3 {
        self.ring(0.0, r)
    }
}

/// A soldier's run to raise an alarm ([`People::raise_alarms`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AlarmRun {
    /// The alarm's guid.
    pub tower: u32,
    /// The hardpoint he runs to.
    pub to: Vec3,
    /// His claim on it ([`m2_engine::alarm_goal::score`]), renewed each
    /// tick.
    pub score: f32,
}

/// An alarm in play, as its soldiers see it.
#[derive(Clone, Debug, PartialEq)]
pub struct AlarmTower {
    pub guid: u32,
    pub at: Vec3,
    /// Its faction, as [`faction_of`] has it.
    pub faction: Option<&'static str>,
    /// Its flag is on.
    pub on: bool,
    /// Where its hardpoints are ([`m2_engine::alarm_goal::HARDPOINTS`]),
    /// those its model has.
    pub hardpoints: Vec<Vec3>,
}

impl People {
    /// Sends soldiers to raise their alarms and keeps those running at it
    /// ([`m2_engine::alarm_goal`]): a soldier of an alarm's faction with
    /// someone to fight, within 50 m of it while its flag is off, runs to
    /// its nearest hardpoint unless another holds it with a score he
    /// can't beat by a tenth; of several alarms, the one he scores
    /// highest. A run ends when the flag is on, the alarm goes, he is
    /// down or dead, or another takes it over; within half a metre of the
    /// hardpoint the alarm is raised. Returns the alarms to raise
    /// (`m2_game::alarm::ON`).
    ///
    /// Not ported: the use clip he plays there (0x29EFE0B5), going on to
    /// the next hardpoint when stuck (he runs straight, as the alpha's
    /// people do), and the score doubling for an AI whose +0x1010 is 0.
    pub fn raise_alarms(&mut self, towers: &[AlarmTower]) -> Vec<u32> {
        use m2_engine::alarm_goal::{
            Candidate, by_distance, may_claim, pins, proposes, reached, score,
        };
        let mut raised = Vec::new();
        for n in &mut self.npcs {
            let Some(run) = n.alarm else { continue };
            n.alarm = match towers.iter().find(|t| t.guid == run.tower) {
                Some(t) if n.alive && n.down.is_none() && !t.on => {
                    let at = n.character.position;
                    if reached(at.to_array(), run.to.to_array()) {
                        if !raised.contains(&t.guid) {
                            raised.push(t.guid);
                        }
                        None
                    } else {
                        Some(AlarmRun {
                            score: score(at.distance(t.at)),
                            ..run
                        })
                    }
                }
                _ => None,
            };
        }
        for i in 0..self.npcs.len() {
            let n = &self.npcs[i];
            let sent = matches!(n.brain, Brain::Route { .. });
            if n.alarm.is_some() || !n.alive || !n.soldier || n.down.is_some() || sent {
                continue;
            }
            let at = n.character.position;
            let pinned = n.anchor.is_some_and(|a| pins(a.radius));
            let best = towers
                .iter()
                .filter(|t| !t.hardpoints.is_empty())
                .filter_map(|t| {
                    let c = Candidate {
                        on: t.on,
                        same_faction: t.faction.is_some() && t.faction == n.faction,
                        fighting: n.alert,
                        pinned,
                        distance: at.distance(t.at),
                    };
                    let mine = score(c.distance);
                    let held = self
                        .npcs
                        .iter()
                        .filter_map(|m| m.alarm)
                        .find(|r| r.tower == t.guid)
                        .map(|r| r.score);
                    (proposes(&c) && may_claim(held, mine)).then_some((t, mine))
                })
                .max_by(|a, b| a.1.total_cmp(&b.1));
            let Some((t, mine)) = best else { continue };
            for m in &mut self.npcs {
                if m.alarm.is_some_and(|r| r.tower == t.guid) {
                    m.alarm = None;
                }
            }
            let points: Vec<[f32; 3]> = t.hardpoints.iter().map(|p| p.to_array()).collect();
            let to = Vec3::from_array(by_distance(at.to_array(), &points)[0]);
            eprintln!(
                "people: soldier at {at:.1} runs to raise alarm {:#x} ({:.1} m off)",
                t.guid,
                at.distance(t.at)
            );
            self.npcs[i].alarm = Some(AlarmRun {
                tower: t.guid,
                to,
                score: mine,
            });
        }
        raised
    }
}

/// The locking launcher `--homing-check` hands its soldier: the first a
/// person here carries, else the lowest template's of `weapons` that
/// locks on ground signatures (kind 1), else on air.
pub fn locking_launcher<'a>(
    carried: impl IntoIterator<Item = NpcLauncher>,
    weapons: impl IntoIterator<Item = (&'a u32, &'a m2_engine::weapons::WeaponSpec)>,
) -> Option<NpcLauncher> {
    let locks = |l: &NpcLauncher| l.seeker.is_some_and(|s| s.locks());
    carried.into_iter().find(locks).or_else(|| {
        weapons
            .into_iter()
            .filter_map(|(id, w)| NpcLauncher::of(w).filter(locks).map(|l| (*id, l)))
            .min_by_key(|(id, l)| (l.seeker.map_or(9, |s| s.kind), *id))
            .map(|(_, l)| l)
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Up from lying: face down (the hips' forward pointing down) they
    /// face along the line from hips to chest; on their back, the other
    /// way (0x820F97A4).
    /// Out of view a person steps every third frame with the three
    /// frames' time; in view, every frame, with any time held over
    /// (0x8217A2D0).
    #[test]
    fn people_out_of_view_step_every_third_frame() {
        let mut o = OffScreen::default();
        let dt = 1.0 / 60.0;
        let steps: Vec<Option<f32>> = (0..6).map(|_| o.frame(false, dt)).collect();
        assert_eq!(steps[0], None);
        assert_eq!(steps[1], None);
        assert!((steps[2].unwrap() - 3.0 * dt).abs() < 1e-6);
        assert_eq!(steps[3], None);
        assert!(steps[5].is_some());
        assert_eq!(o.frame(false, dt), None);
        let t = o.frame(true, dt).unwrap();
        assert!((t - 2.0 * dt).abs() < 1e-6, "{t}");
        assert!((o.frame(true, dt).unwrap() - dt).abs() < 1e-6);
        // Over a second out of view: a third of the steps, all the time.
        let mut o = OffScreen::default();
        let (mut n, mut total) = (0, 0.0);
        for _ in 0..60 {
            if let Some(t) = o.frame(false, dt) {
                n += 1;
                total += t;
            }
        }
        assert_eq!(n, 20);
        assert!((total - 1.0).abs() < 1e-4);
    }

    #[test]
    fn they_get_up_facing_along_where_the_body_lay() {
        use m2_assets::ragdoll::{CHEST, HIPS};
        let hashes = [HIPS, CHEST];
        let lying = |forward_y: f32| {
            let hips = Mat4::from_cols(
                Vec3::X.extend(0.0),
                Vec3::Z.extend(0.0),
                Vec3::new(0.0, forward_y, 0.0).extend(0.0),
                Vec3::new(0.0, 0.2, 0.0).extend(1.0),
            );
            let chest = Mat4::from_translation(Vec3::new(0.0, 0.2, 0.5));
            [hips, chest]
        };
        // Face down: along +z, hips to chest.
        let down = getup_yaw(&lying(-1.0), &hashes).unwrap();
        assert!(down.abs() < 1e-5, "{down}");
        // On the back: the other way.
        let up = getup_yaw(&lying(1.0), &hashes).unwrap();
        assert!((up.abs() - std::f32::consts::PI).abs() < 1e-5, "{up}");
    }

    /// From the 360 code (0x8220A578): over the limit, the heaviest go
    /// first, and a body a player sees (-1) never goes.
    #[test]
    fn the_corpse_trim_takes_the_farthest_unseen_first_and_never_a_seen_one() {
        let s = [
            corpse_score(false, 10.0),
            corpse_score(true, 50.0),
            corpse_score(false, 30.0),
        ];
        assert_eq!(s, [10_000.0, -1.0, 30_000.0]);
        assert_eq!(corpses_to_trim(&s, 2), vec![2]);
        assert_eq!(corpses_to_trim(&s, 1), vec![2, 0]);
        // Only the seen one is left to take: it stays.
        assert_eq!(corpses_to_trim(&s, 0), vec![2, 0]);
        assert!(corpses_to_trim(&s, 3).is_empty());
    }

    /// A layer going out (a Retry's reload) takes its people, dead or
    /// following her, and forgets them as killed: the scripts aren't told
    /// of the dead again, and the layer back brings them fresh.
    #[test]
    fn a_layer_going_out_takes_its_people_and_forgets_their_deaths() {
        let post = || Brain::Post { facing: 0.0 };
        let person = |e: u32, alive: bool| {
            let mut n = Npc::new(
                0,
                &rig(),
                Vec3::new(e as f32, 0.0, 0.0),
                0.0,
                post(),
                Some(e),
            );
            n.alive = alive;
            n
        };
        let mut physics = Physics::new();
        let mut people = People {
            // 1: dead, following her (OilCon003's 0xc7374); 2: alive, of
            // the layer; 3: of another layer, dead.
            npcs: vec![person(1, false), person(2, true), person(3, false)],
            ..Default::default()
        };
        people.follow(1, None, None);
        people.killed.insert(1);
        people.active.extend([1, 2, 3]);
        assert!(people.all_killed().contains(&1));
        let gone = people.layer_gone(&mut physics, &HashSet::from([1, 2]));
        assert_eq!(gone, 2);
        assert_eq!(
            people
                .npcs
                .iter()
                .filter_map(|n| n.spawn)
                .collect::<Vec<_>>(),
            vec![3]
        );
        assert_eq!(people.all_killed(), vec![3], "no longer told dead");
        assert!(!people.following.contains_key(&1));
        assert!(!people.active.contains(&1) && !people.active.contains(&2));
        assert!(people.active.contains(&3));
    }

    /// The dead bodies' list: trimmed to the limit, a full list emptied,
    /// and a body the scripts keep never listed.
    #[test]
    fn dead_bodies_are_cleared_to_the_limit_and_a_kept_one_stays() {
        let post = || Brain::Post { facing: 0.0 };
        let dead = |x: f32, e: u32| {
            let mut n = Npc::new(0, &rig(), Vec3::new(x, 0.0, 0.0), 0.0, post(), Some(e));
            n.alive = false;
            n
        };
        let mut physics = Physics::new();
        // No view: none is seen, so the farthest go first.
        let mut people = People {
            npcs: (0..40).map(|i| dead(i as f32, 100 + i)).collect(),
            ..Default::default()
        };
        people.set_corpse_cleanup(100 + 39, false);
        people.clean_corpses(&mut physics, Vec3::ZERO);
        assert_eq!(
            people.npcs.len(),
            CORPSE_LIMIT + 1,
            "kept body stays over the limit"
        );
        assert_eq!(people.corpses_cleared, 40 - 1 - CORPSE_LIMIT);
        assert!(
            people.npcs.iter().any(|n| n.spawn == Some(139)),
            "the kept body"
        );
        assert!(
            people
                .npcs
                .iter()
                .filter(|n| n.listed)
                .all(|n| n.character.position.x < CORPSE_LIMIT as f32)
        );
        assert!(people.killed.contains(&(100 + 38)), "cleared as killed");
        // Every body seen: none can be trimmed, and the list fills; the
        // one that finds it full empties it (0x8220A6E8).
        let mut people = People {
            npcs: (0..CORPSE_LIST as u32 + 1)
                .map(|i| dead(i as f32, 100 + i))
                .collect(),
            view: Some(m2_engine::Frustum::everything()),
            ..Default::default()
        };
        people.clean_corpses(&mut physics, Vec3::ZERO);
        assert_eq!(people.npcs.len(), 1);
        assert_eq!(people.corpses_cleared, CORPSE_LIST);
    }

    #[test]
    fn the_nearest_fighting_soldier_of_its_faction_runs_to_raise_the_alarm() {
        let post = || Brain::Post { facing: 0.0 };
        let soldier = |x: f32, faction: &'static str, alert: bool| {
            let mut n = Npc::new(0, &rig(), Vec3::new(x, 0.0, 0.0), 0.0, post(), Some(1));
            n.soldier = true;
            n.faction = Some(faction);
            n.alert = alert;
            n
        };
        let mut people = People {
            npcs: vec![
                soldier(30.0, "Vza", true), // 30 m off: score 20
                soldier(20.0, "Vza", true), // 20 m off: score 30, the nearest
                soldier(10.0, "Chi", true), // another army's
                soldier(5.0, "Vza", false), // not fighting
                soldier(60.0, "Vza", true), // beyond 50 m
            ],
            ..Default::default()
        };
        let mut tower = AlarmTower {
            guid: 0x5150,
            at: Vec3::ZERO,
            faction: Some("Vza"),
            on: false,
            hardpoints: vec![Vec3::new(-2.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 0.0)],
        };
        assert!(people.raise_alarms(std::slice::from_ref(&tower)).is_empty());
        let runs: Vec<Option<u32>> = people
            .npcs
            .iter()
            .map(|n| n.alarm.map(|r| r.tower))
            .collect();
        // One soldier only: the second in the list may take it from the
        // first by more than a tenth.
        assert_eq!(runs, [None, Some(0x5150), None, None, None]);
        assert_eq!(people.npcs[1].alarm.unwrap().to, Vec3::new(2.0, 0.0, 0.0));
        // There: raised, and his run is over.
        people.npcs[1].character.position = Vec3::new(2.3, 0.0, 0.2);
        assert_eq!(people.raise_alarms(std::slice::from_ref(&tower)), [0x5150]);
        // The flag on: nobody goes, and a run under way ends.
        tower.on = true;
        people.npcs[0].alarm = Some(AlarmRun {
            tower: 0x5150,
            to: Vec3::ZERO,
            score: 1.0,
        });
        assert!(people.raise_alarms(std::slice::from_ref(&tower)).is_empty());
        assert!(people.npcs.iter().all(|n| n.alarm.is_none()));
        // A tower without the hardpoints: nobody goes.
        tower.on = false;
        tower.hardpoints.clear();
        people.raise_alarms(std::slice::from_ref(&tower));
        assert!(people.npcs.iter().all(|n| n.alarm.is_none()));
    }

    /// Running round a bend a soldier leans into it, as she does; dead he
    /// does not.
    #[test]
    fn a_soldier_running_round_a_bend_leans() {
        let mut npc = Npc::new(
            0,
            &rig(),
            Vec3::ZERO,
            0.0,
            Brain::Post { facing: 0.0 },
            None,
        );
        let dt = 1.0 / 60.0;
        npc.character.velocity = Vec3::new(0.0, 0.0, 5.0);
        for _ in 0..90 {
            npc.facing += dt;
            npc.step_lean(dt);
        }
        assert!((npc.lean.angle() + m2_engine::blend::RunLean::ANGLE).abs() < 1e-6);
        npc.alive = false;
        npc.step_lean(dt);
        assert_eq!(npc.lean.angle(), 0.0);
    }

    /// The crouched shuffles are their own clips, kept for rebinding.
    #[test]
    fn the_crouched_shuffles_are_their_own() {
        let clips = FightClips {
            crouch_shuffles: [Some(5), Some(6)],
            ..FightClips::default()
        };
        assert_eq!(clips.all().filter(|c| [5, 6].contains(c)).count(), 2);
        for h in FightClips::CROUCH_SHUFFLES {
            assert!(!FightClips::AIM_SHUFFLES.contains(&h));
        }
    }

    /// Lying to fight, the chest drops to 0.35 m and the prone loop is
    /// kept for rebinding.
    #[test]
    fn a_soldier_lying_to_fight_sees_from_low() {
        let clips = FightClips {
            prone: Some(4),
            prone_down: Some(8),
            prone_up: Some(9),
            ..FightClips::default()
        };
        for c in [4, 8, 9] {
            assert!(clips.all().any(|a| a == c));
        }
        let mut four = vec![
            FightClips::PRONE,
            FightClips::PRONE_DOWN,
            FightClips::PRONE_UP,
            FightClips::PRONE_FIRE,
        ];
        four.sort_unstable();
        four.dedup();
        assert_eq!(four.len(), 4);
        let firing = FightClips {
            prone_fire: Some(10),
            ..FightClips::default()
        };
        assert!(firing.all().any(|c| c == 10));
        let mut npc = Npc::new(
            0,
            &rig(),
            Vec3::ZERO,
            0.0,
            Brain::Post { facing: 0.0 },
            None,
        );
        assert!((npc.chest().y - 1.3).abs() < 1e-6);
        npc.rig.prone = true;
        assert!((npc.chest().y - 0.35).abs() < 1e-6);
    }

    #[test]
    fn the_aim_gaits_are_kept_for_rebinding() {
        let clips = FightClips {
            aim_gaits: [Some(3), None, Some(5), Some(7), None, None, Some(9)],
            crouch_gaits: [None; 7],
            ..FightClips::default()
        };
        let all: Vec<usize> = clips.all().collect();
        assert_eq!(all, vec![3, 5, 7, 9]);
        // Backwards, each moving gait takes its backward clip.
        assert_eq!(FightClips::aim_gait_index(Gait::Run, true), 5);
        assert_eq!(FightClips::aim_gait_index(Gait::Run, false), 2);
        assert_eq!(FightClips::aim_gait_index(Gait::Idle, true), 0);
    }

    #[test]
    fn a_hull_padded_by_a_person_rams_them() {
        let hull = (Vec3::new(-1.0, 0.0, -2.0), Vec3::new(1.0, 1.5, 2.0));
        // The program's default proxy: 0.4 m round, 1.8 m tall.
        let cap = (0.4, 1.8);
        // Beside the bumper, within the capsule's radius.
        assert!(in_ram(Vec3::new(1.35, 0.0, 0.0), cap, hull));
        assert!(!in_ram(Vec3::new(1.45, 0.0, 0.0), cap, hull));
        // A narrower proxy must stand closer.
        assert!(!in_ram(Vec3::new(1.35, 0.0, 0.0), (0.3, 1.8), hull));
        // Standing above the roof.
        assert!(!in_ram(Vec3::new(0.0, 1.6, 0.0), cap, hull));
    }
    use m2_engine::{CollisionShape, StaticKey};
    use m2_math::glam::Quat;

    #[test]
    fn the_table_keys_follow_the_slots() {
        let names: Vec<&str> = FightClips::default().slots().iter().map(|s| s.0).collect();
        let keyed: Vec<&str> = FightClips::TABLE_KEYS.iter().map(|k| k.0).collect();
        assert_eq!(names, keyed);
    }
    use std::sync::Arc;

    // A squad standing a step apart takes all three of the assault
    // rifles' shot cues (six variants), and a person keeps their number.
    #[test]
    fn a_squad_a_step_apart_spreads_over_the_variants() {
        let at = |i: usize| Vec3::new(10.0 + i as f32, 0.0, -4.0);
        let mut cues = std::collections::HashSet::new();
        for i in 0..8 {
            cues.insert(shooter_number(at(i), 0.5) % 3);
        }
        assert_eq!(cues.len(), 3);
        assert_eq!(shooter_number(at(2), 0.5), shooter_number(at(2), 0.5));
        assert_ne!(shooter_number(at(2), 0.5), shooter_number(at(2), 0.6));
    }

    /// A tank 3 m wide, 6 m long and 2 m high on four wheels, its tuning
    /// as given.
    pub(crate) fn tank(tuning: m2_engine::tuning::VehicleTuning) -> m2_engine::VehicleSpec {
        use m2_engine::VehicleSpec;
        use m2_engine::vehicle::WheelSpec;
        let wheel = |x: f32, z: f32| WheelSpec {
            centre: Vec3::new(x, 0.4, z),
            radius: 0.4,
            width: 0.4,
            steers: false,
            up: Vec3::Y,
        };
        let hull = (Vec3::new(-1.5, 0.0, -3.0), Vec3::new(1.5, 2.0, 3.0));
        VehicleSpec {
            model: 1,
            kind: "tank".into(),
            label: "test".into(),
            node_names: Vec::new(),
            armed: Vec::new(),
            wheels: vec![
                wheel(-1.3, 2.0),
                wheel(1.3, 2.0),
                wheel(-1.3, -2.0),
                wheel(1.3, -2.0),
            ],
            bounds: hull,
            seat: None,
            door: None,
            seating: None,
            entrances: Vec::new(),
            tracked: true,
            road_wheels: Vec::new(),
            rest: Vec::new(),
            node_wheel: Vec::new(),
            node_rolls: Vec::new(),
            mass: 32_000.0,
            turret: Vec::new(),
            pivot: None,
            muzzle: Some(Vec3::new(0.0, 2.2, 5.0)),
            gun: Vec::new(),
            gun_pivot: None,
            muzzle_on_gun: false,
            elevation: (0.0, 0.0),
            hull,
            turret_box: None,
            rotors: Vec::new(),
            tilts: Vec::new(),
            bomb_bay: None,
            node_parents: Vec::new(),
            aimers: Vec::new(),
            unarmed: false,
            damage: None,
            chassis: None,
            shapes: Default::default(),
            spring_wheels: None,
            material: None,
            path_unseen: Default::default(),
            bumpers: Default::default(),
            walk: Default::default(),
            turret_shapes: Default::default(),
            turret_mass: None,
            gun_body: None,
            wreck: None,
            tuning,
        }
    }

    pub(crate) fn ground() -> Physics {
        let mut p = Physics::new();
        let h = 200.0;
        let v = [
            Vec3::new(-h, 0.0, -h),
            Vec3::new(h, 0.0, -h),
            Vec3::new(h, 0.0, h),
            Vec3::new(-h, 0.0, h),
        ];
        let shape = CollisionShape::mesh(&v, &[[0, 1, 2], [0, 2, 3]]).unwrap();
        p.add_static(StaticKey::Cell(1), &shape, Vec3::ZERO, Quat::IDENTITY);
        p.step(1.0 / 60.0);
        p
    }

    pub(crate) use super::empty_model;

    /// An [`empty_model`] hiding `hidden` of its nodes, intact and wrecked.
    pub(crate) fn model_hiding(hidden: [Vec<bool>; 2]) -> GpuModel {
        let cpu = m2_engine::CpuModel {
            hash: 0,
            pieces: Vec::new(),
            materials: Vec::new(),
            bounds: (Vec3::ZERO, Vec3::ZERO),
            skipped_groups: 0,
            lods: (0, 0),
            collision: None,
            members: Vec::new(),
            hidden,
            wind_rest: Vec::new(),
            textures: Vec::new(),
            tiny_members: Vec::new(),
            sinks: Vec::new(),
            breakup: None,
            wreck: None,
            sent_off: None,
            parts: None,
            state_fx: Default::default(),
            hardpoints: Default::default(),
            part_states: None,
            state_messages: Default::default(),
            looks: None,
            lamp_nodes: Default::default(),
        };
        let mut backend = m2_render::NullBackend::default();
        let mut materials = m2_engine::MaterialCache::new();
        GpuModel::upload(&mut backend, &mut materials, &cpu).unwrap()
    }

    /// 0x822C7CF0: heading for a cover spot another holds with a better
    /// score, his renewed claim is refused within the first 2 s and he
    /// drops the spot; past 2 s his claim is not checked again.
    #[test]
    fn a_cover_spot_another_holds_is_dropped_in_the_first_two_seconds() {
        use m2_engine::ai_cover::Claims;
        let spot = Vec3::new(0.0, 0.0, 0.0);
        let mut claims = Claims::default();
        // Soldier 1, 2 m off it, holds it (score 96).
        assert!(claims.claim(1, 7, Vec3::new(2.0, 0.0, 0.0), spot));
        let mut n = Npc::new(
            0,
            &rig(),
            Vec3::new(5.0, 0.0, 0.0),
            0.0,
            Brain::Post { facing: 0.0 },
            None,
        );
        n.cover_spot = Some(spot);
        n.cover_claim = Some((7, 0.0));
        People::renew_cover_claim(&mut claims, 0, &mut n, 0.1);
        assert_eq!(n.cover_spot, None, "refused: 75 is under 1.1 x 96");
        assert!(n.dither.bad(spot), "in his list (read by nothing)");
        // Past the window: kept, not checked.
        let mut n = Npc::new(
            0,
            &rig(),
            Vec3::new(5.0, 0.0, 0.0),
            0.0,
            Brain::Post { facing: 0.0 },
            None,
        );
        n.cover_spot = Some(spot);
        n.cover_claim = Some((7, 2.5));
        People::renew_cover_claim(&mut claims, 0, &mut n, 0.1);
        assert_eq!(n.cover_spot, Some(spot));
    }

    /// A soldier turned on someone, for the mission's tests.
    pub(crate) fn alert_soldier() -> Npc {
        let post = Brain::Post { facing: 0.0 };
        let mut n = Npc::new(0, &rig(), Vec3::Y, 0.0, post, Some(1));
        n.soldier = true;
        n.alert = true;
        n
    }

    pub(crate) fn rig() -> Rig {
        super::empty_rig()
    }

    /// A crate across a patrol's leg: his sweep meets it, he finds his
    /// way past it (0x822E2770, 0x822E2DF8) and walks on to his node,
    /// never through it.
    #[test]
    fn a_patrol_finds_his_way_round_a_crate() {
        let mut physics = ground();
        // 4 m wide, 1.5 m high, 1 m deep, across the leg at z 6.
        let shape = CollisionShape::cuboid(Vec3::new(2.0, 0.75, 0.5));
        physics.add_static(
            StaticKey::Entity(5),
            &shape,
            Vec3::new(0.0, 0.75, 6.0),
            Quat::IDENTITY,
        );
        physics.step(1.0 / 60.0);
        let route = vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 12.0)];
        let brain = Brain::Patrol {
            route,
            next: 1,
            step: 1,
            wait: 0.0,
        };
        let mut npc = Npc::new(0, &rig(), Vec3::new(0.0, 1.0, 0.0), 0.0, brain, Some(1));
        let mut rng = Rng::default();
        let dt = 1.0 / 60.0;
        let (mut furthest, mut aside, mut searched): (f32, f32, bool) = (0.0, 0.0, false);
        for _ in 0..60 * 30 {
            npc.update(&physics, &mut rng, None, dt);
            if npc.route.asked {
                searched = true;
                People::find_way(&physics, &|_| Vec::new(), &mut npc);
            }
            let p = npc.character.position;
            furthest = furthest.max(p.z);
            if (5.5..6.5).contains(&p.z) {
                aside = aside.max(p.x.abs());
            }
        }
        assert!(searched, "his sweep met the crate");
        assert!(furthest > 11.0, "got past it to his node: {furthest}");
        assert!(aside > 2.0, "round it, not through it: {aside}");
    }

    /// Nothing in his way: the sweep finds nothing and he asks no way.
    #[test]
    fn a_clear_patrol_leg_asks_no_way() {
        let physics = ground();
        let route = vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 12.0)];
        let brain = Brain::Patrol {
            route,
            next: 1,
            step: 1,
            wait: 0.0,
        };
        let mut npc = Npc::new(0, &rig(), Vec3::new(0.0, 1.0, 0.0), 0.0, brain, Some(1));
        let mut rng = Rng::default();
        for _ in 0..60 * 5 {
            npc.update(&physics, &mut rng, None, 1.0 / 60.0);
            assert!(!npc.route.asked);
        }
    }

    /// The goal past what is in the way: 1.6 m beyond its far side along
    /// the leg (0x822E2DF8), at most the node.
    #[test]
    fn the_goal_past_a_crate_is_beyond_its_far_side() {
        let o = m2_engine::path_search::Obstacle {
            point: Vec3::ZERO,
            id: 1,
            ground: false,
            ledge: false,
            pose: (Vec3::new(0.0, 0.0, 6.0), Quat::IDENTITY),
            min: Vec3::new(-2.0, 0.0, -0.5),
            max: Vec3::new(2.0, 1.5, 0.5),
        };
        let g = past_obstacle(&o, Vec3::ZERO, Vec3::new(0.0, 0.0, 12.0));
        assert!((g - Vec3::new(0.0, 0.0, 8.1)).length() < 1e-4, "{g}");
        let g = past_obstacle(&o, Vec3::ZERO, Vec3::new(0.0, 0.0, 7.0));
        assert_eq!(g, Vec3::new(0.0, 0.0, 7.0));
    }

    #[test]
    fn a_passer_by_nearly_run_over_steps_aside_then_waits_out_the_block() {
        let physics = ground();
        let mut rng = Rng::default();
        let dt = 1.0 / 60.0;
        let stroll = Brain::Wander {
            home: Vec3::ZERO,
            target: Vec3::ZERO,
            wait: 10.0,
        };
        let mut n = Npc::new(0, &rig(), Vec3::new(0.0, 1.0, 0.0), 0.0, stroll, None);
        for _ in 0..30 {
            n.update(&physics, &mut rng, None, dt);
        }
        // A car going +z, passing on their -x side.
        n.panic_from(Vec3::new(-2.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 12.0));
        assert!(n.flees());
        let x0 = n.character.position.x;
        for _ in 0..60 * 2 {
            n.update(&physics, &mut rng, None, dt);
        }
        let x2 = n.character.position.x;
        assert!(x2 - x0 > 3.0, "aside, away from the car: {x0} -> {x2}");
        // Past the 2 s run aside, nothing may start until the 8 s block
        // ends: they stand.
        for _ in 0..30 {
            n.update(&physics, &mut rng, None, dt);
        }
        let at = n.character.position;
        for _ in 0..60 * 4 {
            n.update(&physics, &mut rng, None, dt);
        }
        assert!(n.character.position.distance(at) < 0.3);
        assert!(n.flees());
    }

    #[test]
    fn a_soldier_at_ease_settles_too_but_not_with_a_foe() {
        let brain = Brain::Post { facing: 0.0 };
        let mut npc = Npc::new(0, &rig(), Vec3::new(0.0, 1.0, 0.0), 0.0, brain, Some(1));
        npc.soldier = true;
        npc.rig.standing = [Some(3), None];
        let dt = 1.0 / 60.0;
        for _ in 0..181 {
            npc.stand_step(Gait::Idle, dt);
        }
        assert_eq!(npc.stand_step(Gait::Idle, dt), (Some(3), true));
        // A foe: back to the rifle ready, the waits started again.
        npc.foe_at = Some(Vec3::ZERO);
        assert_eq!(npc.stand_step(Gait::Idle, dt), (None, false));
        npc.foe_at = None;
        assert_eq!(npc.stand_step(Gait::Idle, dt), (None, true));
    }

    #[test]
    fn standing_calm_they_settle_into_their_second_idle_after_three_seconds() {
        let brain = Brain::Post { facing: 0.0 };
        let mut npc = Npc::new(0, &rig(), Vec3::new(0.0, 1.0, 0.0), 0.0, brain, Some(1));
        // A civilian's loose movement node has no standing mode, and runs
        // where others sprint.
        npc.civ_label = Some(true);
        assert!(npc.loose());
        npc.motion.paces = [1.2, 2.5, 5.0, 8.0];
        assert_eq!(crate::scene::loco_gait(npc.gait_paces(), 7.5), Gait::Sprint);
        npc.civ_label = Some(false);
        assert_eq!(
            crate::scene::loco_gait(npc.gait_paces(), 7.5),
            Gait::FullSprint
        );
        npc.civ_label = Some(false);
        // Their second idle is clip 3; no fidget of their own.
        npc.rig.standing = [Some(3), None];
        let dt = 1.0 / 60.0;
        let mut ticks = 0;
        while npc.stand_still(true, dt).is_none() {
            ticks += 1;
            assert!(ticks < 60 * 4);
        }
        // The 360's 3 s (0x8206F948).
        assert!((179..=181).contains(&ticks), "{ticks}");
        assert_eq!(npc.stand_still(true, dt), Some(3));
        // Moving off, the waits start again.
        assert_eq!(npc.stand_still(false, dt), None);
        assert_eq!(npc.stand_still(true, dt), None);
    }

    #[test]
    fn patrols_walk_there_and_back() {
        let physics = ground();
        let route = vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 10.0)];
        let brain = Brain::Patrol {
            route,
            next: 0,
            step: 1,
            wait: 0.0,
        };
        let mut npc = Npc::new(0, &rig(), Vec3::new(0.0, 1.0, 0.0), 0.0, brain, Some(1));
        let mut rng = Rng::default();
        let dt = 1.0 / 60.0;
        let mut furthest: f32 = 0.0;
        for _ in 0..60 * 12 {
            npc.update(&physics, &mut rng, None, dt);
            furthest = furthest.max(npc.character.position.z);
        }
        assert!(npc.landed);
        assert!(furthest > 9.0, "{furthest}");
        // Back at the start (or pausing near it) by now: 10 m at the
        // program's default walk (1.2 m/s, the paces the people take,
        // m2_engine::on_foot::pace) each way plus a pause.
        let mut nearest: f32 = f32::INFINITY;
        for _ in 0..60 * 14 {
            npc.update(&physics, &mut rng, None, dt);
            nearest = nearest.min(npc.character.position.z);
        }
        assert!(nearest < 1.0, "{nearest}");
    }

    #[test]
    fn soldiers_come_and_go_with_the_player() {
        let mut physics = ground();
        let mut people = People::default();
        people.kinds.push(kind("vz_hum_soldier", false));
        let spawns = [
            spawn(1, "VZ Soldier 01", 10.0),
            spawn(2, "VZ Soldier 02", 1000.0),
            spawn(3, "VZ Hind 01", 20.0),
        ];
        people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        assert_eq!(
            people.npcs.iter().map(|n| n.spawn).collect::<Vec<_>>(),
            [Some(1)]
        );
        people.update(
            &mut physics,
            &spawns,
            Vec3::new(1000.0, 0.0, 0.0),
            None,
            1.0 / 60.0,
        );
        assert_eq!(
            people.npcs.iter().map(|n| n.spawn).collect::<Vec<_>>(),
            [Some(2)]
        );
        // The dead stay dead through a save and load.
        people.npcs[0].alive = false;
        let killed = people.all_killed();
        assert_eq!(killed, [2]);
        people.reset(killed);
        people.update(
            &mut physics,
            &spawns,
            Vec3::new(1000.0, 0.0, 0.0),
            None,
            1.0 / 60.0,
        );
        // Nobody the layers don't place.
        assert!(people.npcs.is_empty());
    }

    #[test]
    fn spawners_send_out_whom_their_list_names() {
        let mut physics = ground();
        let mut people = People::default();
        let spawner = SpawnPoint {
            template: Some("PathSpawner_GurHQ_Peds".into()),
            list: vec![
                ("Guerilla Soldier".into(), 0x6a11, 1.0),
                ("Guerilla Officer".into(), 0x6a12, 1.0),
                // Another template in the same model is a kind of its own.
                ("GR Defender (rifle)".into(), 0x6a11, 1.0),
            ],
            ..spawn(9, "PathSpawner_GurHQ_Peds", 10.0)
        };
        let spawns = [spawner];
        people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        // Every model on the list is asked for at once.
        assert_eq!(
            people.wanted,
            [
                (0x6a11, "Guerilla Soldier".to_owned()),
                (0x6a12, "Guerilla Officer".to_owned()),
                (0x6a11, "GR Defender (rifle)".to_owned())
            ]
        );
        for role in [
            "Guerilla Soldier",
            "Guerilla Officer",
            "GR Defender (rifle)",
        ] {
            people.add_kind(kind(role, true));
        }
        people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        let sent: Vec<&Npc> = people.npcs.iter().filter(|n| n.spawn == Some(9)).collect();
        assert_eq!(sent.len(), 1);
        // Not a Venezuelan: doesn't fight, nor is he a story character.
        assert!(!sent[0].soldier && !sent[0].held);
        // What he leaves on dying goes by whom the list made him.
        let who = sent[0].template.clone().unwrap();
        assert!(spawns[0].list.iter().any(|l| l.0 == who), "{who}");
    }

    // One the scripts made has no spawn of the layers' to tell what he
    // leaves on dying: his own template does.
    #[test]
    fn a_soldier_the_scripts_made_dies_as_his_template() {
        let mut people = People::default();
        people.add_kind(kind("VZ Heavy", true));
        assert!(people.bring_scripted(7, "VZ Heavy", Some(1), Vec3::ZERO));
        people.npcs[0].hurt(1000.0, Vec3::ZERO);
        let died = people.take_deaths();
        let who = Some("VZ Heavy".to_owned());
        assert_eq!(died, [(Vec3::ZERO, Some(7), who, true)]);
    }

    #[test]
    fn standing_unaimed_he_turns_round_on_his_feet_past_five_degrees() {
        let brain = Brain::Post { facing: 0.0 };
        let mut npc = Npc::new(0, &rig(), Vec3::new(0.0, 1.0, 0.0), 0.0, brain, Some(1));
        let dt = 1.0 / 60.0;
        let shuffles = [Some((4, 1.0)), Some((5, 0.73))];
        assert_eq!(npc.step_feet(true, false, 0.0, shuffles, dt), None);
        // His body turns 4 degrees: the feet stay.
        npc.facing = 4f32.to_radians();
        assert_eq!(npc.step_feet(true, false, npc.facing, shuffles, dt), None);
        assert_eq!(npc.feet(), 0.0);
        // 40 degrees to his left: he turns round to the left, not aimed,
        // and stops once his feet come past his body.
        // (Turned already: the body still now, so the clip's own rate.)
        let body = 40f32.to_radians();
        npc.facing = body;
        npc.last_heads = (body, body);
        let (c, fresh, _) = npc.step_feet(true, false, body, shuffles, dt).unwrap();
        assert_eq!((c, fresh), (4, true));
        assert!(!npc.shuffle.unwrap().hold);
        let mut ticks = 1;
        while npc.step_feet(true, false, body, shuffles, dt).is_some() {
            ticks += 1;
        }
        // 110 degrees a second over 40 degrees: about 22 ticks, not the
        // clip's 60.
        assert!((20..=24).contains(&ticks), "{ticks}");
        let past = (npc.feet() - body).to_degrees();
        assert!((0.0..2.0).contains(&past), "{past}");
    }

    #[test]
    fn standing_aimed_his_feet_stay_then_shuffle_round() {
        let brain = Brain::Post { facing: 0.0 };
        let mut npc = Npc::new(0, &rig(), Vec3::new(0.0, 1.0, 0.0), 0.0, brain, Some(1));
        let dt = 1.0 / 60.0;
        // Left 110 degrees in 1 s, right 90 in 0.73 s.
        let shuffles = [Some((4, 1.0)), Some((5, 0.73))];
        // Standing still aimed, the feet start with the body; his body
        // turns 30 degrees left onto her: the feet stay.
        assert_eq!(npc.step_feet(true, true, 0.0, shuffles, dt), None);
        let body = 30f32.to_radians();
        npc.facing = body;
        assert_eq!(npc.step_feet(true, true, body, shuffles, dt), None);
        assert_eq!(npc.feet(), 0.0);
        // She steps 70 degrees past his body to the left: he shuffles left
        // at once.
        let toward = 100f32.to_radians();
        let (c, fresh, play) = npc.step_feet(true, true, toward, shuffles, dt).unwrap();
        assert_eq!((c, fresh), (4, true));
        assert!((play - 1.0).abs() < 1e-4);
        // His body turns onto her as quickly.
        npc.facing = toward;
        let mut ticks = 1;
        while npc.step_feet(true, true, toward, shuffles, dt).is_some() {
            ticks += 1;
        }
        // The clip's second, turning the feet its 110 degrees.
        assert!((59..=61).contains(&ticks), "{ticks}");
        assert!(
            (npc.feet().to_degrees() - 110.0).abs() < 2.5,
            "{}",
            npc.feet().to_degrees()
        );
        // 10 degrees past his body now: they stay.
        assert_eq!(npc.step_feet(true, true, toward, shuffles, dt), None);
        // Moving off, the feet go with the body again.
        assert_eq!(npc.step_feet(false, true, toward, shuffles, dt), None);
        assert_eq!(npc.feet(), npc.facing);
    }

    #[test]
    fn only_those_aboard_man_her_guns_till_they_get_out() {
        let mut physics = ground();
        let mut people = People::default();
        people.man_guns(7);
        assert_eq!(people.gunners(), 0);
        people.aboard.insert(7);
        people.man_guns(7);
        assert_eq!(people.gunners(), 1);
        assert!(people.board(&mut physics, 7, false, Vec3::ZERO));
        assert_eq!(people.gunners(), 0);
    }

    #[test]
    fn those_at_her_guns_aim_as_they_did_on_foot() {
        let mut physics = ground();
        let mut people = People::default();
        let post = Brain::Post { facing: 0.0 };
        let mut ally = Npc::new(0, &rig(), Vec3::ZERO, 0.0, post, Some(7));
        (ally.ai.accuracy, ally.ai.honorable) = (0.9, 0.75);
        people.npcs.push(ally);
        assert!(people.board(&mut physics, 7, true, Vec3::ZERO));
        people.man_guns(7);
        assert_eq!(people.gunner_aims(), [(0.9, 0.75)]);
    }

    // The 360 has a mind judge a disguised player by the player's vehicle,
    // not by its own feeling (0x822CED18), and drops the target that forbids
    // (0x822E0D68): so nobody of that faction fights her, provoked or not.
    #[test]
    fn her_disguise_stands_down_its_faction_provoked_or_not() {
        let mut people = People::default();
        people.set_hostile(["Vza", "Oil"].into_iter().collect());
        assert!(people.fights_for("Oil") && people.fights_for("Vza"));
        // In an OC vehicle she passes for OC: they let her be, the rest not.
        people.set_disguise(Some("Oil"));
        assert!(!people.fights_for("Oil") && people.fights_for("Vza"));
        people.pursuit.insert("Oil", 10.0);
        people.pursuit.insert("Vza", 10.0);
        assert!(!people.fights_for("Oil") && people.fights_for("Vza"));
        // The disguise gone, they are after her again.
        people.set_hostile(["Vza"].into_iter().collect());
        people.set_disguise(None);
        assert!(people.fights_for("Oil"));
    }

    // Each reason a soldier has to fight her gives way to her disguise as
    // his faction, and counts again after it.
    #[test]
    fn soldiers_with_a_grudge_stand_down_while_she_passes_for_theirs() {
        let mut physics = ground();
        let mut people = People::default();
        people.set_hostile(HashSet::new());
        let oc = |entity, x| SpawnPoint {
            template: Some("OC Soldier".into()),
            ai: Some(AiProfile::default()),
            model: Some(0x0d0b),
            ..spawn(entity, "OC Soldier 0x0011055e", x)
        };
        // 5 she hurts, 6 has a low attitude to her, 7 is the scripts'
        // target, 8 saw nothing; 9 is a target too, and comes later.
        let mut spawns = vec![oc(5, 10.0), oc(6, 12.0), oc(7, 14.0), oc(8, 16.0)];
        let tick = |people: &mut People, physics: &mut Physics, spawns: &[SpawnPoint]| {
            people.update(physics, spawns, Vec3::ZERO, None, 1.0 / 60.0);
        };
        people.mission_soldiers.extend([7, 9]);
        tick(&mut people, &mut physics, &spawns);
        people.add_kind(kind("OC Soldier", true));
        tick(&mut people, &mut physics, &spawns);
        let fights = |p: &People| -> Vec<(u32, bool)> {
            let mut all: Vec<_> = (p.npcs.iter())
                .filter_map(|n| Some((n.spawn?, n.soldier)))
                .collect();
            all.sort_unstable();
            all
        };
        assert_eq!(
            fights(&people),
            [(5, false), (6, false), (7, true), (8, false)]
        );
        for n in &mut people.npcs {
            match n.spawn {
                Some(5) => _ = n.hurt(1.0, Vec3::ZERO),
                Some(6) => n.her_attitude = Some(m2_engine::ai_target::Attitude(-100.0)),
                _ => {}
            }
        }
        tick(&mut people, &mut physics, &spawns);
        assert!(fights(&people).iter().all(|f| f.1));
        for n in &mut people.npcs {
            n.alert = true;
            n.rig.crouched = true;
            n.slot.offer(HER, 1.0);
            assert_eq!(n.slot.who, Some(HER));
        }
        people.set_disguise(Some("Oil"));
        // At once, and up from their crouch, with her no target to chase.
        assert!(
            (people.npcs.iter())
                .all(|n| !n.soldier && !n.alert && !n.rig.crouched && n.slot.who.is_none())
        );
        // And they stay so, the target who comes in now with them.
        spawns.push(oc(9, 18.0));
        for _ in 0..3 {
            tick(&mut people, &mut physics, &spawns);
            assert_eq!(fights(&people), [5, 6, 7, 8, 9].map(|e| (e, false)));
        }
        // So one the scripts bring in themselves.
        assert!(people.bring_scripted(10, "OC Soldier", Some(0x0d0b), Vec3::X * 20.0));
        assert!(!people.npcs.last().unwrap().soldier);
        people.mission_soldiers.insert(10);
        people.set_disguise(None);
        assert_eq!(fights(&people), [5, 6, 7, 8, 9, 10].map(|e| (e, true)));
    }

    // Asleep while she passed for his faction, awake after: he fights as
    // his faction does, not as he stood when he went to sleep.
    #[test]
    fn one_who_slept_through_her_disguise_wakes_a_foe() {
        let mut physics = ground();
        let mut people = People::default();
        people.set_hostile(["Oil"].into_iter().collect());
        let spawns = [SpawnPoint {
            template: Some("OC Soldier".into()),
            ai: Some(AiProfile::default()),
            model: Some(0x0d0b),
            ..spawn(5, "OC Soldier 0x0011055e", 10.0)
        }];
        let mut at = |people: &mut People, x: f32| {
            people.update(&mut physics, &spawns, Vec3::X * x, None, 1.0 / 60.0);
        };
        at(&mut people, 0.0);
        people.add_kind(kind("OC Soldier", true));
        at(&mut people, 0.0);
        assert!(people.npcs[0].soldier);
        people.set_disguise(Some("Oil"));
        at(&mut people, 5000.0);
        assert!(people.npcs.is_empty() && people.asleep.contains_key(&5));
        // Awake while she still passes for theirs: he lets her be.
        at(&mut people, 0.0);
        assert!(!people.npcs[0].soldier);
        at(&mut people, 5000.0);
        people.set_disguise(None);
        at(&mut people, 0.0);
        assert!(people.npcs[0].soldier);
    }

    // Put out of his seat while she passes for his faction, at odds with her
    // by the scripts or for what she did: he lets her be, and fights her once
    // the disguise is gone. One of a faction at peace with her never does.
    #[test]
    fn one_put_out_during_her_disguise_fights_her_after_it() {
        for (hostile, provoked) in [(false, true), (true, false), (false, false)] {
            let mut people = People::default();
            people.add_kind(kind("VZ Heavy", true));
            people.set_hostile(hostile.then_some("Vza").into_iter().collect());
            if provoked {
                people.pursuit.insert("Vza", 10.0);
            }
            people.set_disguise(Some("Vza"));
            assert!(people.put_out("VZ Heavy", Some(1), None, Vec3::X * 5.0, Vec3::ZERO));
            assert!(!people.npcs[0].soldier);
            people.pursue(1.0 / 60.0);
            assert!(!people.npcs[0].soldier);
            people.set_disguise(None);
            assert_eq!(people.npcs[0].soldier, hostile || provoked);
        }
    }

    // Asleep with no disguise about, he wakes fighting only if he did before or
    // is a mission's target by now, whatever his faction makes of her by then.
    // The next change of sides goes by who he is: a grudge of his own is gone.
    #[test]
    fn one_who_slept_with_no_disguise_wakes_as_he_was() {
        let mut physics = ground();
        let mut people = People::default();
        people.set_hostile(HashSet::new());
        let spawns = [SpawnPoint {
            template: Some("OC Soldier".into()),
            ai: Some(AiProfile::default()),
            model: Some(0x0d0b),
            ..spawn(5, "OC Soldier 0x0011055e", 10.0)
        }];
        let mut at = |people: &mut People, x: f32| {
            people.update(&mut physics, &spawns, Vec3::X * x, None, 1.0 / 60.0);
        };
        at(&mut people, 0.0);
        people.add_kind(kind("OC Soldier", true));
        at(&mut people, 0.0);
        assert!(!people.npcs[0].soldier);
        at(&mut people, 5000.0);
        people.set_hostile(["Oil"].into_iter().collect());
        at(&mut people, 0.0);
        assert!(!people.npcs[0].soldier);
        people.set_hostile(["Oil", "Vza"].into_iter().collect());
        assert!(people.npcs[0].soldier);
        people.set_hostile(HashSet::new());
        assert!(!people.npcs[0].soldier);
        // One who has it in for her alone: awake he fights on, till then.
        let grudge = m2_engine::ai_target::Attitude(-100.0);
        people.npcs[0].her_attitude = Some(grudge);
        people.refresh_sides();
        assert!(people.npcs[0].soldier);
        at(&mut people, 5000.0);
        at(&mut people, 0.0);
        assert!(people.npcs[0].soldier && people.npcs[0].her_attitude.is_none());
        people.set_hostile(["Vza"].into_iter().collect());
        assert!(!people.npcs[0].soldier);
        // A mission's target by the time he wakes: he fights.
        at(&mut people, 5000.0);
        people.mission_soldiers.insert(5);
        at(&mut people, 0.0);
        assert!(people.npcs[0].soldier);
    }

    // `Ai.AddInfraction(her, faction, amount)` (0x822F6FB8): only those of
    // the faction sensing her now note it; their attitude to her drops by
    // amount x 80 to no less than -100, and they fight her; it calms back
    // toward their faction's relation to the PMC at 0.3 a second.
    #[test]
    fn an_infraction_the_scripts_add_turns_those_sensing_her_on_her() {
        let mut physics = ground();
        let mut people = People::default();
        let oc = |entity, x| SpawnPoint {
            template: Some("OC Soldier".into()),
            ai: Some(AiProfile::default()),
            model: Some(0x0d0b),
            ..spawn(entity, "OC Soldier 0x0011055e", x)
        };
        let spawns = [oc(5, 10.0), oc(6, 12.0)];
        people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        people.add_kind(kind("OC Soldier", true));
        people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        let fights = |p: &People, e| {
            p.npcs
                .iter()
                .find(|n| n.spawn == Some(e))
                .map(|n| n.soldier)
        };
        assert_eq!(
            (fights(&people, 5), fights(&people, 6)),
            (Some(false), Some(false))
        );
        let record = m2_engine::ai_sense::SenseRecord {
            offset: Vec3::ZERO,
            distance: 10.0,
            flat_distance: 10.0,
            likelihood: 1.0,
            hearing: 0.0,
            sight: 1.0,
            perceived: true,
            since_update: 0.0,
            person: true,
            lifetime: 30.0,
        };
        if let Some(n) = people.npcs.iter_mut().find(|n| n.spawn == Some(5)) {
            n.senses.merge(HER, record);
        }
        // Another army's infraction: nobody.
        assert_eq!(people.add_infraction(Some("Chi"), 5.0), 0);
        // OC's (a munitions pickup's 5): only he who senses her.
        assert_eq!(people.add_infraction(Some("Oil"), 5.0), 1);
        let att = |p: &People| {
            p.npcs
                .iter()
                .find(|n| n.spawn == Some(5))
                .and_then(|n| n.her_attitude)
        };
        assert_eq!(att(&people).map(|a| a.0), Some(-100.0));
        assert_eq!(
            (fights(&people, 5), fights(&people, 6)),
            (Some(true), Some(false))
        );
        // Calmed back toward OC's relation to the PMC (none set: 0).
        people.calm(300.0);
        assert!(att(&people).is_some_and(|a| a.0 > -33.0));
        assert_eq!(fights(&people, 5), Some(false));
    }

    #[test]
    fn an_armys_soldiers_fight_her_when_their_faction_is_hostile_or_she_hurt_one() {
        assert_eq!(faction_of("Allied Soldier"), Some("All"));
        assert_eq!(faction_of("OC Soldier (Saunter)"), Some("Oil"));
        assert_eq!(faction_of("VZ Heavy (RPG)"), Some("Vza"));
        assert_eq!(faction_of("Carmona"), None);
        let mut physics = ground();
        let mut people = People::default();
        let post = SpawnPoint {
            template: Some("OC Soldier".into()),
            ai: Some(AiProfile::default()),
            model: Some(0x0d0b),
            ..spawn(5, "OC Soldier 0x0011055e", 10.0)
        };
        let spawns = [post];
        people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        // Not left out: his template's own model is asked for.
        assert_eq!(people.wanted, [(0x0d0b, "OC Soldier".to_owned())]);
        people.add_kind(kind("OC Soldier", true));
        people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        let him = |p: &People| {
            p.npcs
                .iter()
                .find(|n| n.spawn == Some(5))
                .map(|n| (n.soldier, n.held))
        };
        // He stands (not left out), armed but not fighting, nor the scripts'.
        assert_eq!(him(&people), Some((false, false)));
        // The scripts' attitudes make OC hostile: he fights; back: he doesn't.
        people.set_hostile(["Vza", "Oil"].into_iter().collect());
        assert_eq!(him(&people), Some((true, false)));
        people.set_hostile(["Vza"].into_iter().collect());
        assert_eq!(him(&people), Some((false, false)));
        // She hurts him: OC pursue her for the pursuit's time, then stop.
        if let Some(n) = people.npcs.iter_mut().find(|n| n.spawn == Some(5)) {
            n.hurt(1.0, Vec3::ZERO);
        }
        people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        assert!(people.pursuit.contains_key("Oil"));
        assert_eq!(him(&people), Some((true, false)));
        people.update(
            &mut physics,
            &spawns,
            Vec3::ZERO,
            None,
            PURSUIT_SECONDS + 1.0,
        );
        assert!(people.pursuit.is_empty());
        assert_eq!(him(&people), Some((false, false)));
        // The scripts lock OC on her (`Pg.LockPursuit`, its template in
        // lower case): they fight her however long, until it is cleared.
        let oc = faction_by_label("oc").unwrap();
        assert_eq!(faction_label(oc), "OC");
        people.scripted_pursuit(oc, None);
        people.update(&mut physics, &spawns, Vec3::ZERO, None, 1000.0);
        assert_eq!(him(&people), Some((true, false)));
        people.clear_scripted_pursuit();
        assert_eq!(him(&people), Some((false, false)));
        // A timed one runs out by itself.
        people.scripted_pursuit(oc, Some(120.0));
        assert_eq!(him(&people), Some((true, false)));
        people.update(&mut physics, &spawns, Vec3::ZERO, None, 121.0);
        assert_eq!(him(&people), Some((false, false)));
    }

    // The 360's live spawner (`m2_engine::spawner_look`): its first one
    // comes at its first look; with him killed, the next comes at the
    // first look past `SecondsPerCycle` (10.1 to 13.1 s, the look wait
    // being 0.1 + random x 3 s), even with her standing on top of it (the
    // port's invented 20 m rule is gone).
    #[test]
    fn a_spawner_sends_another_at_its_first_look_after_the_cycle() {
        let mut physics = ground();
        let mut people = People::default();
        people.add_kind(kind("VZ Soldier", true));
        let rules = m2_engine::spawner_look::Rules {
            looks: m2_engine::population::Looks {
                state: 1,
                ..Default::default()
            },
            kind: 0,
            cycle: 10.0,
            radius: 0.0,
            leash: None,
            list: 0,
            attached: false,
        };
        let spawner = SpawnPoint {
            list: vec![("VZ Soldier".into(), 0x45cc, 1.0)],
            cycle: Some(10.0),
            rules: Some(rules),
            ..spawn(9, "PopulationSpawner", 40.0)
        };
        let spawns = [spawner];
        let dt = 1.0 / 60.0;
        people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        let first = people.npcs.iter().position(|n| n.spawn == Some(9));
        let first = first.expect("sent one");
        assert!(people.npcs[first].hurt(1000.0, Vec3::ZERO));
        // Not before the cycle is out; she stands on top of it.
        let on_top = Vec3::new(40.0, 0.0, 1.0);
        for _ in 0..(9.9 / dt) as usize {
            people.update(&mut physics, &spawns, on_top, None, dt);
        }
        assert_eq!(people.npcs.iter().filter(|n| n.alive).count(), 0);
        for _ in 0..(3.4 / dt) as usize {
            people.update(&mut physics, &spawns, on_top, None, dt);
        }
        let alive: Vec<&Npc> = people.npcs.iter().filter(|n| n.alive).collect();
        assert_eq!(alive.len(), 1);
        assert_eq!(alive[0].spawn, Some(9));
        // The fallen one lies where he fell, the spawner's no more.
        assert!(people.npcs.iter().any(|n| !n.alive && n.spawn.is_none()));
    }

    // A guard tower's spawner (a seat spawner, field 36 its top's
    // hardpoint) sends its sentry from the hardpoint, facing as it does;
    // a destroyer's crew (state 3) waits for the ship to be hurt; one whose
    // owner has no such hardpoint never starts.
    #[test]
    fn a_seat_spawner_s_one_sits_and_a_rise_in_one_slides_up_then_both_get_out() {
        let mut physics = ground();
        let mut people = People::default();
        people.add_kind(kind("VZ Soldier", true));
        let rules = |rise_in, kind| m2_engine::spawner_look::Rules {
            looks: m2_engine::population::Looks {
                state: 1,
                hardpoint: 0xebbf_5043,
                rise_in,
                ..Default::default()
            },
            kind,
            cycle: 10.0,
            radius: 0.0,
            leash: None,
            list: 0,
            attached: true,
        };
        let spawner = |e, rise_in, kind| SpawnPoint {
            list: vec![("VZ Soldier".into(), 0x45cc, 1.0)],
            cycle: Some(10.0),
            rules: Some(rules(rise_in, kind)),
            ..spawn(e, "PopulationSpawner", 40.0)
        };
        // 9 a tower's seat, 10 a rise-in hatch (`SpawnerType` 0), 11 a
        // rise-in of another type (not seated).
        let spawns = [
            spawner(9, false, 2),
            spawner(10, true, 0),
            spawner(11, true, 2),
        ];
        let top = Vec3::new(40.0, 8.0, 2.0);
        for e in [9, 10, 11] {
            people
                .hardpoints
                .insert((e, 0xebbf_5043), Some((top, Quat::IDENTITY)));
        }
        let dt = 1.0 / 60.0;
        let one = |p: &People, e| {
            p.npcs
                .iter()
                .find(|n| n.spawn == Some(e))
                .map(|n| (n.character.position, n.seat))
        };
        let mut first = None;
        for _ in 0..(3.0 / dt) as usize {
            people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
            if first.is_none()
                && let Some(n) = one(&people, 10)
            {
                first = Some(n.0);
            }
        }
        let hatch = m2_engine::spawner_look::place((top, Quat::IDENTITY), true).0;
        // The hatch's one came in back and below its seat ...
        let first = first.expect("the hatch sent its one");
        assert!(
            first.y < hatch.y - 0.15 && first.z < hatch.z - 0.6,
            "{first}"
        );
        // ... and is in it once the slide is done, held there, high up.
        let (risen, seat) = one(&people, 10).unwrap();
        assert!(seat.is_some());
        assert!(risen.distance(hatch) < 1e-3, "{risen}");
        let (sat, seat) = one(&people, 9).unwrap();
        assert!(seat.is_some_and(|s| s.progress == 1.0));
        assert!(sat.distance(top) < 1e-3, "{sat}");
        // Another type's rise-in isn't seated: they drop to the ground.
        let (stood, seat) = one(&people, 11).unwrap();
        assert!(seat.is_none() && stood.y < 1.0, "{stood}");
        // She goes far off: the spawners stop and ask their ones out.
        let far = Vec3::new(40.0 + 400.0, 0.0, 0.0);
        people.update(&mut physics, &spawns, far, None, dt);
        for e in [9, 10] {
            assert!(one(&people, e).is_none_or(|(_, s)| s.is_none()), "{e}");
        }
    }

    // A gun whose own spawner seats a soldier at it (`Emplaced MG DB`
    // 0xd0686 in the play of 2026-12-24): not offered to her while he
    // lives, hers once he is dead; and nobody is sent into her lap.
    #[test]
    fn a_gun_a_spawner_seats_a_soldier_at_is_his_until_he_dies() {
        use crate::placed::{MAN_REACH, Placed};
        let mut physics = ground();
        let mut people = People::default();
        people.add_kind(kind("VZ Soldier", true));
        let mut s = sends(9, 40.0, 0);
        if let Some(r) = &mut s.rules {
            r.attached = true;
            r.looks.free_standing = false;
            r.looks.hardpoint = 0x3a7f_35d1;
        }
        // The spawner's record on the gun, entity 7.
        people.spawner_slots.insert(
            9,
            SpawnerSlot {
                owner: 7,
                group: 0,
                state: 1,
                chance_not_active: 0,
                kind: 0,
                name: 0,
                template: false,
            },
        );
        let at = Vec3::new(40.0, 0.0, 0.0);
        let seat = Some((at - Vec3::Z * 0.85, Quat::IDENTITY));
        people.hardpoints.insert((7, 0x3a7f_35d1), seat);
        let mut props = crate::props::Props::default();
        props.show_loose_for_test(&mut physics, 7, at);
        let mut placed = Placed::default();
        placed.stand_gun_for_test(7);
        let spawns = [s];
        let dt = 1.0 / 30.0;
        let mut run = |people: &mut People, placed: &mut Placed, seconds: f32| {
            for _ in 0..(seconds / dt) as usize {
                people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
                placed.keep_taken(&[], people);
            }
            placed
                .emplacement_for(&props, at, at, MAN_REACH, MAN_REACH, |_| true)
                .is_some()
        };
        assert!(!run(&mut people, &mut placed, 5.0), "he is at it");
        assert_eq!(people.npcs[0].at_gun, Some(7));
        assert!(people.npcs[0].hurt(1000.0, Vec3::ZERO));
        assert!(run(&mut people, &mut placed, 0.05), "free: he is dead");
        assert_eq!(people.npcs[0].at_gun, None);
        // She takes it: well past the cycle nobody comes.
        people.her_gun = Some(7);
        run(&mut people, &mut placed, 10.0);
        assert!(people.npcs.iter().all(|n| !n.alive));
        // She is off it: the next one comes, and it is his.
        people.her_gun = None;
        assert!(!run(&mut people, &mut placed, 10.0));
        // Asked out of the seat, he leaves it free.
        people.stop_spawner(9);
        placed.keep_taken(&[], &mut people);
        assert!(placed.taken.is_empty());
    }

    #[test]
    fn an_attached_spawner_sends_from_its_owner_s_hardpoint() {
        let mut physics = ground();
        let mut people = People::default();
        people.add_kind(kind("VZ Soldier", true));
        let rules = |state| m2_engine::spawner_look::Rules {
            looks: m2_engine::population::Looks {
                state,
                hardpoint: 0xebbf_5043,
                ..Default::default()
            },
            kind: 2,
            cycle: 10.0,
            radius: 0.0,
            leash: None,
            list: 0,
            attached: true,
        };
        let spawner = |e, state| SpawnPoint {
            list: vec![("VZ Soldier".into(), 0x45cc, 1.0)],
            cycle: Some(10.0),
            rules: Some(rules(state)),
            ..spawn(e, "PopulationSpawner", 40.0)
        };
        let spawns = [spawner(9, 1), spawner(10, 3), spawner(11, 1)];
        let turn = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let top = Vec3::new(40.0, 8.0, 2.0);
        people
            .hardpoints
            .insert((9, 0xebbf_5043), Some((top, turn)));
        people
            .hardpoints
            .insert((10, 0xebbf_5043), Some((top, turn)));
        people.hardpoints.insert((11, 0xebbf_5043), None);
        people.owners.insert(10, Some((1000.0, 1000.0)));
        assert_eq!(people.owners_wanted(&spawns, Vec3::ZERO).len(), 3);
        let dt = 1.0 / 60.0;
        for _ in 0..10 {
            people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        }
        let sentry = people
            .npcs
            .iter()
            .find(|n| n.spawn == Some(9))
            .expect("sent");
        // Its owner's script hears of it.
        assert_eq!(people.spawned_by, [9]);
        assert!(
            sentry
                .character
                .position
                .with_y(0.0)
                .distance(top.with_y(0.0))
                < 0.5
        );
        assert!(
            people
                .npcs
                .iter()
                .all(|n| n.spawn != Some(10) && n.spawn != Some(11))
        );
        // The ship is hit: its crew comes at its next look.
        people.owners.insert(10, Some((1000.0, 800.0)));
        for _ in 0..(3.5 / dt) as usize {
            people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        }
        assert!(people.npcs.iter().any(|n| n.spawn == Some(10)));
        assert!(people.npcs.iter().all(|n| n.spawn != Some(11)));
    }

    // A tower's crew waits for the tower's model: with its hardpoint not
    // known yet, no one comes (not at the tower's foot); once it is, they
    // come on its top and stand there unhurt.
    #[test]
    fn an_attached_spawner_waits_for_its_owner_s_hardpoint() {
        let mut physics = ground();
        let deck = Vec3::new(40.0, 15.0, 0.0);
        physics.add_static(
            StaticKey::Cell(7),
            &CollisionShape::mesh(
                &[
                    deck + Vec3::new(-3.0, 0.0, -3.0),
                    deck + Vec3::new(3.0, 0.0, -3.0),
                    deck + Vec3::new(3.0, 0.0, 3.0),
                    deck + Vec3::new(-3.0, 0.0, 3.0),
                ],
                &[[0, 1, 2], [0, 2, 3]],
            )
            .unwrap(),
            Vec3::ZERO,
            Quat::IDENTITY,
        );
        physics.step(1.0 / 60.0);
        let mut people = People::default();
        people.add_kind(kind("VZ Soldier", true));
        let spawner = SpawnPoint {
            list: vec![("VZ Soldier".into(), 0x45cc, 1.0)],
            cycle: Some(10.0),
            rules: Some(m2_engine::spawner_look::Rules {
                looks: m2_engine::population::Looks {
                    state: 1,
                    hardpoint: 0xebbf_5043,
                    ..Default::default()
                },
                kind: 2,
                cycle: 10.0,
                radius: 0.0,
                leash: None,
                list: 0,
                attached: true,
            }),
            ..spawn(9, "PopulationSpawner", 40.0)
        };
        let spawns = [spawner];
        let dt = 1.0 / 60.0;
        for _ in 0..120 {
            people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        }
        assert!(people.npcs.iter().all(|n| n.spawn != Some(9)));
        people
            .hardpoints
            .insert((9, 0xebbf_5043), Some((deck, Quat::IDENTITY)));
        for _ in 0..120 {
            people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        }
        let crew = people
            .npcs
            .iter()
            .find(|n| n.spawn == Some(9))
            .expect("sent once its hardpoint is known");
        assert!(crew.alive);
        assert!(
            (crew.character.position.y - deck.y).abs() < 1.5,
            "{}",
            crew.character.position
        );
    }

    // The pool: at most 64 path-group spawners live at once; and a
    // spawner used up starts afresh once its owner has streamed out and in
    // again (`Spawner_StopOwner`, then a new start from the record).
    #[test]
    fn the_spawner_pool_caps_its_lists_and_restarts_on_streaming() {
        let mut physics = ground();
        let mut people = People::default();
        people.add_kind(kind("VZ Soldier", true));
        let rules = m2_engine::spawner_look::Rules {
            looks: m2_engine::population::Looks {
                state: 1,
                ..Default::default()
            },
            kind: 2,
            cycle: 1.0,
            radius: 0.0,
            leash: None,
            list: 0,
            attached: false,
        };
        let path: Vec<SpawnPoint> = (0..70)
            .map(|i| SpawnPoint {
                list: vec![("VZ Soldier".into(), 0x45cc, 1.0)],
                rules: Some(rules),
                path_count: 1,
                ..spawn(100 + i, "PathSpawner", 40.0 + i as f32)
            })
            .collect();
        people.refill(&path, Vec3::ZERO, 1.0 / 60.0);
        assert_eq!(people.live_kind.len(), SPAWNER_CAPS[3]);
        // One that sends once, then is used up.
        let mut people = People::default();
        people.add_kind(kind("VZ Soldier", true));
        let free = m2_engine::spawner_look::Rules {
            looks: m2_engine::population::Looks {
                free_standing: true,
                ..rules.looks
            },
            ..rules
        };
        let spawns = [SpawnPoint {
            list: vec![("VZ Soldier".into(), 0x45cc, 1.0)],
            rules: Some(free),
            ..spawn(9, "PopulationSpawner", 40.0)
        }];
        let dt = 1.0 / 60.0;
        people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        let sent = |p: &People| {
            p.npcs
                .iter()
                .filter(|n| n.alive && n.spawn == Some(9))
                .count()
        };
        assert_eq!(sent(&people), 1);
        let him = people.npcs.iter().position(|n| n.spawn == Some(9));
        assert!(people.npcs[him.expect("sent")].hurt(1000.0, Vec3::ZERO));
        // `SpawnerType` 2 waits for ever on the one it sent, fallen or not.
        for _ in 0..(5.0 / dt) as usize {
            people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        }
        assert_eq!(sent(&people), 0);
        // She goes far off (he and the spawner stream out), and back.
        let away = Vec3::new(2000.0, 0.0, 0.0);
        people.update(&mut physics, &spawns, away, None, dt);
        assert!(!people.live_kind.contains_key(&9));
        people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        assert_eq!(sent(&people), 1);
    }

    /// A spawner of `rules`' sends, for the tests below: one VZ soldier
    /// from its list, `x` metres off.
    fn sends(entity: u32, x: f32, kind: u32) -> SpawnPoint {
        SpawnPoint {
            list: vec![("VZ Soldier".into(), 0x45cc, 1.0)],
            rules: Some(m2_engine::spawner_look::Rules {
                looks: m2_engine::population::Looks {
                    state: 1,
                    free_standing: true,
                    ..Default::default()
                },
                kind,
                cycle: 1.0,
                radius: 0.0,
                leash: None,
                list: 0,
                attached: false,
            }),
            ..spawn(entity, "PopulationSpawner", x)
        }
    }

    // A spawner that sends once (`SpawnerType` 2) keeps the one it sent
    // while their model loads: on the 360 they are made at that look.
    // Until 2026-12-25 its next look freed it and nobody ever came.
    #[test]
    fn a_once_spawner_sends_its_one_though_their_model_loads_late() {
        let mut physics = ground();
        let mut people = People::default();
        let spawns = [sends(9, 40.0, 2)];
        let dt = 1.0 / 30.0;
        for _ in 0..(10.0 / dt) as usize {
            people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        }
        assert!(people.npcs.is_empty(), "no model yet");
        people.add_kind(kind("VZ Soldier", true));
        for _ in 0..(5.0 / dt) as usize {
            people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        }
        assert_eq!(people.npcs.len(), 1);
    }

    // Nor is one lost whose spawner sends before she is near enough for
    // the one sent to wake (its owner's `Distance` the longer).
    #[test]
    fn a_once_spawner_s_one_waits_for_her_to_come_nearer() {
        let mut physics = ground();
        let mut people = People::default();
        people.add_kind(kind("VZ Soldier", true));
        let mut s = sends(9, 200.0, 2);
        s.owner_distance = 250.0;
        let spawns = [s];
        let dt = 1.0 / 30.0;
        for _ in 0..(10.0 / dt) as usize {
            people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        }
        assert!(people.npcs.is_empty(), "she is past 1.2 x 120 m");
        let nearer = Vec3::new(100.0, 0.0, 0.0);
        for _ in 0..(5.0 / dt) as usize {
            people.update(&mut physics, &spawns, nearer, None, dt);
        }
        assert_eq!(people.npcs.len(), 1);
    }

    // Spawners of a layer that isn't in take no place in the pool (100
    // free-standing) and are not used up before it comes in.
    #[test]
    fn a_layer_not_in_has_no_live_spawners() {
        let mut physics = ground();
        let mut people = People::default();
        people.add_kind(kind("VZ Soldier", true));
        let (here, later) = (0x11, 0x22);
        let mut spawns: Vec<SpawnPoint> = (0..150)
            .map(|i| SpawnPoint {
                layer: Some(later),
                ..sends(1000 + i, 30.0, 2)
            })
            .collect();
        spawns.push(SpawnPoint {
            layer: Some(here),
            ..sends(9, 40.0, 2)
        });
        people.state_layers = Some([here].into_iter().collect());
        let dt = 1.0 / 30.0;
        for _ in 0..(10.0 / dt) as usize {
            people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        }
        let about = |p: &People, e: u32| p.npcs.iter().any(|n| n.spawn == Some(e));
        assert!(about(&people, 9), "starved by a layer that isn't in");
        assert_eq!(people.npcs.len(), 1);
        people.state_layers = Some([here, later].into_iter().collect());
        for _ in 0..(1.0 / dt) as usize {
            people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        }
        assert!(about(&people, 1000), "used up before its layer came in");
    }

    // A path group makes its `PathCount` people at once, each that share
    // of the path on from the last (0x822413A0), then is used up.
    #[test]
    fn a_path_group_makes_all_its_people_along_its_path() {
        let mut physics = ground();
        let mut people = People::default();
        people.add_kind(kind("VZ Soldier", true));
        let mut s = sends(9, 0.0, 0);
        s.path_count = 4;
        s.route = vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(40.0, 0.0, 0.0)];
        if let Some(r) = &mut s.rules {
            r.looks.free_standing = false;
        }
        let spawns = [s];
        let dt = 1.0 / 30.0;
        people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        assert_eq!(people.npcs.len(), 4);
        let mut x: Vec<f32> = people.npcs.iter().map(|n| n.character.position.x).collect();
        x.sort_by(f32::total_cmp);
        assert!(x.windows(2).all(|w| w[1] - w[0] > 5.0), "{x:?}");
        for i in 0..4 {
            assert!(people.npcs[i].hurt(1000.0, Vec3::ZERO));
        }
        for _ in 0..(10.0 / dt) as usize {
            people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        }
        assert_eq!(people.npcs.iter().filter(|n| n.alive).count(), 0, "used up");
        // Afresh once its owner has slept and woken.
        let alive = |p: &People| p.npcs.iter().filter(|n| n.alive).count();
        people.update(&mut physics, &spawns, Vec3::X * 2000.0, None, dt);
        people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        assert_eq!(alive(&people), 4);
        // Alive as she goes and comes back: those four, no second group.
        people.update(&mut physics, &spawns, Vec3::X * 2000.0, None, dt);
        assert_eq!(alive(&people), 0);
        for _ in 0..(5.0 / dt) as usize {
            people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        }
        assert_eq!(alive(&people), 4);
    }

    // One sent while she was still far, whose owner (a guard tower) is
    // destroyed before she comes near, doesn't come: the owner's health is
    // looked at before anything else (`SpawnerA_Update` 0x82240918,
    // `SpawnerD_Update` 0x822418A8). Nor does one whose model loads late.
    #[test]
    fn nobody_comes_out_on_a_destroyed_owner() {
        let dt = 1.0 / 30.0;
        for loaded in [true, false] {
            let mut physics = ground();
            let mut people = People::default();
            if loaded {
                people.add_kind(kind("VZ Soldier", true));
            }
            let mut s = sends(9, 200.0, 2);
            s.owner_distance = 250.0;
            if let Some(r) = &mut s.rules {
                r.attached = true;
                r.looks.free_standing = false;
                r.looks.hardpoint = 0xebbf_5043;
            }
            let top = Vec3::new(200.0, 8.0, 0.0);
            let place = Some((top, Quat::IDENTITY));
            people.hardpoints.insert((9, 0xebbf_5043), place);
            let spawns = [s];
            let far = Vec3::new(if loaded { 0.0 } else { 100.0 }, 0.0, 0.0);
            for _ in 0..(10.0 / dt) as usize {
                people.owners.insert(9, Some((1000.0, 1000.0)));
                people.update(&mut physics, &spawns, far, None, dt);
            }
            assert!(people.npcs.is_empty());
            assert!(people.ready.contains(&9), "sent, still to come");
            if !loaded {
                people.add_kind(kind("VZ Soldier", true));
            }
            for _ in 0..(5.0 / dt) as usize {
                people.owners.insert(9, Some((1000.0, 0.0)));
                people.update(&mut physics, &spawns, Vec3::X * 100.0, None, dt);
            }
            assert!(people.npcs.is_empty(), "on a destroyed tower");
            assert_eq!(people.spawner_pool(), [0; 4], "still live");
        }
    }

    /// A path group of four from a list of four, by the owner's deck (pick
    /// mode 2: each entry once before any comes again).
    fn deck_group() -> SpawnPoint {
        let mut s = sends(9, 0.0, 0);
        s.path_count = 4;
        s.route = vec![Vec3::ZERO, Vec3::new(40.0, 0.0, 0.0)];
        s.list = ["VZ A", "VZ B", "VZ C", "VZ D"]
            .map(|t| (t.into(), 0x45cc, 1.0))
            .to_vec();
        if let Some(r) = &mut s.rules {
            r.looks.free_standing = false;
            r.looks.pick = 2;
        }
        s
    }

    // All of a path group are picked by its record's mode, from the one
    // deck (0x82243CA0), and one whose model loads late is still the one
    // drawn. Nor are they said to be the scripts'.
    #[test]
    fn a_path_group_s_people_are_all_picked_by_its_mode() {
        let mut physics = ground();
        let mut people = People::default();
        for t in ["VZ A", "VZ B", "VZ C"] {
            people.add_kind(kind(t, true));
        }
        let spawns = [deck_group()];
        let dt = 1.0 / 30.0;
        for _ in 0..(5.0 / dt) as usize {
            people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        }
        assert!(people.npcs.len() < 4, "one waits for their model");
        assert!(people.scripted_undrawn.is_empty(), "not the scripts'");
        people.add_kind(kind("VZ D", true));
        for _ in 0..(5.0 / dt) as usize {
            people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        }
        let mut out: Vec<&str> = (people.npcs.iter())
            .map(|n| people.kinds[n.kind].role.as_str())
            .collect();
        out.sort_unstable();
        assert_eq!(out, ["VZ A", "VZ B", "VZ C", "VZ D"]);
        assert!(people.picks.is_empty());
    }

    // One of a path group who can't be drawn is let go: they don't keep
    // the spawner live once the rest are dead.
    #[test]
    fn a_path_group_goes_on_without_one_who_can_t_be_drawn() {
        let mut physics = ground();
        let mut people = People::default();
        for t in ["VZ A", "VZ B", "VZ C"] {
            people.add_kind(kind(t, true));
        }
        let mut s = deck_group();
        s.list[3].0 = "Nobody".into();
        people.refuse(0x45cc, "Nobody".into());
        let spawns = [s];
        let dt = 1.0 / 30.0;
        for _ in 0..(10.0 / dt) as usize {
            people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        }
        assert_eq!(people.npcs.len(), 3);
        assert_eq!(people.spawner_pool().iter().sum::<usize>(), 1);
        for n in &mut people.npcs {
            assert!(n.hurt(1000.0, Vec3::ZERO));
        }
        for _ in 0..(10.0 / dt) as usize {
            people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        }
        assert_eq!(people.spawner_pool(), [0; 4], "used up");
    }

    // `SpawnerType` 2 sends once (0x82241F10): with its one killed, no
    // other comes.
    #[test]
    fn a_once_spawner_sends_one_only() {
        let mut physics = ground();
        let mut people = People::default();
        people.add_kind(kind("VZ Soldier", true));
        let rules = m2_engine::spawner_look::Rules {
            looks: m2_engine::population::Looks {
                state: 1,
                ..Default::default()
            },
            kind: 2,
            cycle: 1.0,
            radius: 0.0,
            leash: None,
            list: 0,
            attached: false,
        };
        let spawns = [SpawnPoint {
            list: vec![("VZ Soldier".into(), 0x45cc, 1.0)],
            cycle: Some(1.0),
            rules: Some(rules),
            ..spawn(9, "PopulationSpawner", 40.0)
        }];
        let dt = 1.0 / 60.0;
        people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        let first = people.npcs.iter().position(|n| n.spawn == Some(9));
        assert!(people.npcs[first.expect("sent one")].hurt(1000.0, Vec3::ZERO));
        for _ in 0..(20.0 / dt) as usize {
            people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        }
        assert_eq!(people.npcs.iter().filter(|n| n.alive).count(), 0);
    }
    #[test]
    fn a_spawner_starts_by_its_own_state_and_chance_or_the_scripts() {
        use m2_game::spawner_tweak::{GroupTweak, SpawnerRecord};
        let slot = |state, chance| SpawnerSlot {
            owner: 9,
            group: 3,
            state,
            chance_not_active: chance,
            kind: 0,
            name: 0,
            template: false,
        };
        // Untouched by the scripts: its own state, then its own chance.
        assert!(spawner_starts(&slot(1, 0), None, 0.0));
        assert!(!spawner_starts(&slot(0, 0), None, 0.99));
        assert!(!spawner_starts(&slot(1, 40), None, 0.39));
        assert!(spawner_starts(&slot(1, 40), None, 0.40));
        let with = |tweak: GroupTweak, group: Option<usize>| {
            let mut r = SpawnerRecord::default();
            r.merge(group, &tweak);
            r
        };
        let on = GroupTweak {
            state: Some(1),
            ..GroupTweak::default()
        };
        let off = GroupTweak {
            state: Some(0),
            ..GroupTweak::default()
        };
        // Turned on by the scripts, though off in the data; its own chance
        // no longer counts.
        assert!(spawner_starts(
            &slot(0, 100),
            Some(&with(on.clone(), None)),
            0.0
        ));
        // Turned off, its group alone or all of them.
        assert!(!spawner_starts(
            &slot(1, 0),
            Some(&with(off.clone(), Some(3))),
            0.99
        ));
        // Another group's being off is not its business.
        assert!(spawner_starts(&slot(1, 0), Some(&with(off, Some(1))), 0.0));
        // The state left alone: its own stands.
        let cycle_only = GroupTweak {
            seconds_per_cycle: Some(5.0),
            ..GroupTweak::default()
        };
        assert!(!spawner_starts(
            &slot(0, 0),
            Some(&with(cycle_only, None)),
            0.99
        ));
        // The scripts' chance for the group.
        let chancy = GroupTweak {
            chance_not_active: Some(50),
            ..on
        };
        let r = with(chancy, None);
        assert!(!spawner_starts(&slot(1, 0), Some(&r), 0.49));
        assert!(spawner_starts(&slot(1, 0), Some(&r), 0.5));
        // A group outside 0 to 7 never takes a change.
        let stray = SpawnerSlot {
            group: 8,
            ..slot(1, 0)
        };
        assert!(spawner_starts(
            &stray,
            Some(&with(
                GroupTweak {
                    state: Some(0),
                    ..GroupTweak::default()
                },
                None
            )),
            0.0
        ));
    }

    #[test]
    fn a_spawner_the_scripts_turn_off_sends_nobody_until_it_is_on_again() {
        use m2_game::spawner_tweak::{GroupTweak, SpawnerRecord};
        let mut physics = ground();
        let mut people = People::default();
        people.add_kind(kind("VZ Soldier", true));
        // A tower (entity 9) with two rooftop spawners: its own, and its
        // second record's.
        let extra = m2_engine::population::EXTRA_SPAWNERS;
        let point = |entity| SpawnPoint {
            list: vec![("VZ Soldier".into(), 0x45cc, 1.0)],
            cycle: Some(10.0),
            ..spawn(entity, "vzoutpost_bld_guardtower", 40.0)
        };
        let spawns = [point(9), point(extra)];
        for entity in [9, extra] {
            people.spawner_slots.insert(
                entity,
                SpawnerSlot {
                    owner: 9,
                    group: 3,
                    state: 1,
                    chance_not_active: 0,
                    kind: 0,
                    name: 0,
                    template: false,
                },
            );
        }
        let state = |s| {
            let mut r = SpawnerRecord::default();
            r.merge(
                Some(3),
                &GroupTweak {
                    state: Some(s),
                    ..GroupTweak::default()
                },
            );
            r
        };
        let dt = 1.0 / 60.0;
        people.tweak_spawners(9, state(0));
        people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        assert!(people.npcs.is_empty());
        // On again: both of the tower's spawners send their one.
        people.tweak_spawners(9, state(1));
        people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        let mut out: Vec<u32> = people.npcs.iter().filter_map(|n| n.spawn).collect();
        out.sort_unstable();
        assert_eq!(out, [9, extra]);
    }

    #[test]
    fn an_anchored_soldier_goes_no_further_than_the_radius() {
        let mut physics = ground();
        let mut people = People::default();
        people.add_kind(kind("VZ Soldier", true));
        let spawns = [SpawnPoint {
            list: vec![("VZ Soldier".into(), 0x45cc, 1.0)],
            cycle: Some(10.0),
            ..spawn(9, "spawner", 40.0)
        }];
        let dt = 1.0 / 60.0;
        people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        let home = people.npcs[0].character.position;
        // Not in play and no place given: nothing to anchor to.
        assert!(!people.anchor(77, None, 5.0));
        // Anchored where he stands, within 5 m.
        assert!(people.anchor(9, None, 5.0));
        let n = &mut people.npcs[0];
        assert_eq!(n.anchor.map(|a| a.radius), Some(5.0));
        // Told to walk off for 20 s, he is still within the radius.
        for _ in 0..(20.0 / dt) as usize {
            n.move_dry(&physics, Vec3::new(3.0, 0.0, 0.0), dt);
        }
        let gone = (n.character.position - home).with_y(0.0).length();
        assert!(gone <= 5.0 + 0.05, "{gone} m from his anchor");
        assert!(gone > 4.0, "he may go as far as the radius: {gone} m");
        // Radius 0, as OilCon001 anchors its executive: he holds the spot.
        assert!(people.anchor(9, Some(home), 0.0));
        let n = &mut people.npcs[0];
        n.character.position = home;
        for _ in 0..(5.0 / dt) as usize {
            n.move_dry(&physics, Vec3::new(3.0, 0.0, 0.0), dt);
        }
        assert!((n.character.position - home).with_y(0.0).length() < 0.3);
    }

    // A `SpawnerType` 3 spawner (0x82243320, 0x822405A8) feeds its
    // owner's squad: each one it sends is handed to the squad at its next
    // look, anchored within 50 m of the squad's place (not the spawner's)
    // and going there; with the squad full it sends no more.
    #[test]
    fn a_squad_spawner_hands_whom_it_sends_to_its_squad() {
        let mut physics = ground();
        let mut people = People::default();
        people.add_kind(kind("VZ Soldier", true));
        let rules = m2_engine::spawner_look::Rules {
            looks: m2_engine::population::Looks {
                state: 1,
                ..Default::default()
            },
            kind: 3,
            cycle: 0.0,
            radius: 0.0,
            leash: None,
            list: 0,
            attached: false,
        };
        let spawns = [SpawnPoint {
            list: vec![("VZ Soldier".into(), 0x45cc, 1.0)],
            rules: Some(rules),
            ..spawn(9, "SquadSpawner", 40.0)
        }];
        let home = Vec3::new(60.0, 0.0, 10.0);
        people.squads.insert(
            77,
            m2_engine::population::Squad {
                size: 2,
                at: home,
                owners: vec![9],
            },
        );
        let dt = 1.0 / 60.0;
        for _ in 0..(20.0 / dt) as usize {
            people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        }
        let members: Vec<&Npc> = people.npcs.iter().filter(|n| n.squad == Some(77)).collect();
        assert_eq!(members.len(), 2);
        for m in &members {
            assert_eq!(m.spawn, None);
            let a = m.anchor.expect("anchored at the squad");
            assert_eq!((a.at, a.radius), (home, SPAWNER_RADIUS));
        }
        // Full: the one out stays the spawner's, no third member.
        assert!(people.npcs.len() <= 3, "{}", people.npcs.len());
    }

    // A placed soldier whose layer (or template) gives an `Anchor` is held
    // within its `AnchorDist` of where he stands (0x822D7310); the
    // scripts' `Ai.Anchor` comes first.
    #[test]
    fn a_layer_anchor_holds_a_placed_soldier_about_his_place() {
        let mut physics = ground();
        let mut people = People::default();
        people.add_kind(kind("VZ Soldier", true));
        let point = |entity, x| SpawnPoint {
            list: vec![("VZ Soldier".into(), 0x45cc, 1.0)],
            cycle: Some(10.0),
            ..spawn(entity, "spawner", x)
        };
        let spawns = [point(11, 20.0), point(12, 30.0), point(13, 40.0)];
        people.layer_anchors.insert(11, 0.0);
        people.layer_anchors.insert(13, 5.0);
        assert!(people.anchor(13, Some(Vec3::new(1.0, 0.0, 2.0)), 8.0));
        people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        let anchor_of = |e| {
            people
                .npcs
                .iter()
                .find(|n| n.spawn == Some(e))
                .unwrap()
                .anchor
        };
        let a = anchor_of(11).expect("anchored by its layer");
        assert_eq!((a.at, a.radius), (spawns[0].position, 0.0));
        assert_eq!(anchor_of(12), None);
        let s = anchor_of(13).expect("the scripts' anchor");
        assert_eq!(s.radius, 8.0);
    }

    #[test]
    fn as_many_pass_by_as_the_zone_asks() {
        let mut physics = ground();
        let mut people = People::default();
        people.add_kind(kind("Civ Casual (male)", true));
        let walker = |i: u32, x: f32| SpawnPoint {
            list: vec![("Civ Casual (male)".into(), 0x6e44, 1.0)],
            ..spawn(m2_engine::world::WALKER_BASE + i, "walker", x)
        };
        let spawns = [walker(0, 5.0), walker(1, 10.0), walker(2, 15.0)];
        let dt = 1.0 / 60.0;
        people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        assert!(people.npcs.is_empty(), "a zone of none");
        people.walker_cap = 2;
        people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        let out: Vec<Option<u32>> = people.npcs.iter().map(|n| n.spawn).collect();
        // The nearest two.
        let base = m2_engine::world::WALKER_BASE;
        assert_eq!(out, [Some(base), Some(base + 1)]);
        assert!(people.npcs.iter().all(|n| !n.soldier));
    }

    // Passers-by come in where they are kept (100 m), stay within 50 m or in
    // view, and go unseen past 50 m, two a pass (0x82263318, 0x82263590).
    #[test]
    fn passers_by_go_unseen_past_50_m_two_a_pass() {
        let mut physics = ground();
        let mut people = People::default();
        people.add_kind(kind("Civ Casual (male)", true));
        let walker = |i: u32, x: f32| SpawnPoint {
            list: vec![("Civ Casual (male)".into(), 0x6e44, 1.0)],
            ..spawn(m2_engine::world::WALKER_BASE + i, "walker", x)
        };
        let spawns = [walker(0, 5.0), walker(1, 10.0), walker(2, 15.0)];
        let dt = 1.0 / 60.0;
        people.walker_cap = 3;
        // 105 m and more off: none would be kept, nobody comes.
        people.update(&mut physics, &spawns, Vec3::new(-100.0, 0.0, 0.0), None, dt);
        assert!(people.npcs.is_empty());
        people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        assert_eq!(people.npcs.len(), 3);
        // She walks off 60 to 70 m: seen (no view: all is seen), they stay.
        let off = Vec3::new(75.0, 0.0, 0.0);
        people.update(&mut physics, &spawns, off, None, dt);
        assert_eq!(people.npcs.len(), 3);
        // Looking away from them: two go this pass, the last the next,
        // and none comes back unseen.
        let eye = off + Vec3::Y * 2.0;
        let away = m2_math::glam::Mat4::perspective_rh(1.0, 1.0, 0.1, 1000.0)
            * m2_math::glam::Mat4::look_at_rh(eye, eye + Vec3::X, Vec3::Y);
        people.view = Some(m2_engine::Frustum::from_view_proj(away));
        people.update(&mut physics, &spawns, off, None, dt);
        assert_eq!(people.npcs.len(), 1);
        people.update(&mut physics, &spawns, off, None, dt);
        people.update(&mut physics, &spawns, off, None, dt);
        assert!(people.npcs.is_empty());
    }

    // A passer-by the placer puts out comes in, counts as out while
    // coming, and once taken never comes back on that spot: the 360's
    // placer makes each afresh (0x8226A438).
    #[test]
    fn placed_passers_by_come_in_and_are_let_go_once_taken() {
        let mut physics = ground();
        let mut people = People::default();
        people.add_kind(kind("Civ Casual (male)", true));
        let base = m2_engine::world::WALKER_BASE;
        people.place_walker(SpawnPoint {
            list: vec![("Civ Casual (male)".into(), 0x6e44, 1.0)],
            ..spawn(base, "walker", 40.0)
        });
        assert_eq!(people.walkers_out(), 1, "coming counts as out");
        people.walker_cap = 2;
        let dt = 1.0 / 60.0;
        people.update(&mut physics, &[], Vec3::ZERO, None, dt);
        assert_eq!(
            people
                .npcs
                .iter()
                .filter_map(|n| n.spawn)
                .collect::<Vec<_>>(),
            [base]
        );
        assert_eq!(people.walkers_out(), 1);
        // She goes 150 m off: taken, and the spot is let go.
        let off = Vec3::new(190.0, 0.0, 0.0);
        people.update(&mut physics, &[], off, None, dt);
        assert!(people.npcs.is_empty());
        people.update(&mut physics, &[], Vec3::ZERO, None, dt);
        assert!(people.npcs.is_empty(), "not back on the old spot");
        assert_eq!(people.walkers_out(), 0);
    }

    // A retry load takes every passer-by, those about and those still to
    // come in, and leaves the layers' people (`World_RemoveTransients`
    // 0x82211670 removes what the placer marked, 0x8226C3C4).
    #[test]
    fn a_retry_load_takes_the_passers_by_and_leaves_the_layers_people() {
        let mut physics = ground();
        let mut people = People::default();
        people.add_kind(kind("Civ Casual (male)", true));
        let base = m2_engine::world::WALKER_BASE;
        let walker = |e: u32, x: f32| SpawnPoint {
            list: vec![("Civ Casual (male)".into(), 0x6e44, 1.0)],
            ..spawn(e, "walker", x)
        };
        people.place_walker(walker(base, 10.0));
        people.walker_cap = 1;
        let laid = SpawnPoint {
            list: vec![("Civ Casual (male)".into(), 0x6e44, 1.0)],
            ..spawn(0x1234, "layer", 12.0)
        };
        let dt = 1.0 / 60.0;
        people.update(
            &mut physics,
            std::slice::from_ref(&laid),
            Vec3::ZERO,
            None,
            dt,
        );
        // One more put out, still to come in.
        people.place_walker(walker(base + 1, 14.0));
        assert_eq!(people.walkers_out(), 2);
        assert_eq!(people.npcs.len(), 2, "the passer-by and the layer's");
        assert_eq!(people.remove_walkers(&mut physics), 2);
        assert_eq!(people.walkers_out(), 0);
        assert_eq!(
            people
                .npcs
                .iter()
                .filter_map(|n| n.spawn)
                .collect::<Vec<_>>(),
            [0x1234]
        );
    }

    #[test]
    fn everyone_stands_in_their_templates_own_model() {
        let mut physics = ground();
        let mut people = People::default();
        // The catalogue's, for soldiers with no model of their own.
        people.kinds.push(kind("vz_hum_soldier", false));
        let own = |entity, template: &str, model| SpawnPoint {
            template: Some(template.into()),
            model: Some(model),
            ..spawn(entity, &format!("{template}_VzaCon001"), 10.0)
        };
        let spawns = [own(7, "Carmona", 0xbf83), own(8, "VZ Soldier", 0x45cc)];
        people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        // Nobody yet: each template's model is asked for, once.
        assert!(people.npcs.is_empty());
        assert_eq!(
            people.wanted,
            [
                (0xbf83, "Carmona".to_owned()),
                (0x45cc, "VZ Soldier".to_owned())
            ]
        );
        people.wanted.clear();
        people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        assert!(people.wanted.is_empty());
        let gun = HandGun {
            template: 0x8000_0123,
            model: Some(0x99),
            rate_of_fire: 600.0,
            clip: 30,
            reserve_clips: 7,
            damage: 9.0,
            damage_key: None,
            hint: None,
            pellets: 1,
            aim_ai: 15f32.to_radians(),
            speed: 0.0,
            fall: 0.0,
            round_model: None,
        };
        people.add_kind(kind("Carmona", true));
        people.add_kind(PersonKind {
            gun: Some(gun),
            ..kind("VZ Soldier", true)
        });
        people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        let by = |e| people.npcs.iter().find(|n| n.spawn == Some(e)).unwrap();
        let (him, guard) = (by(7), by(8));
        assert_eq!(people.kinds[him.kind].role, "Carmona");
        assert!(!him.soldier, "he doesn't fight");
        assert!(him.held, "the scripts' to place");
        // The guard in his template's model, not the catalogue's, with his
        // template's gun, firing at its rate.
        assert_eq!(people.kinds[guard.kind].role, "VZ Soldier");
        assert!(guard.soldier && !guard.held);
        assert_eq!(guard.gun, Some(gun));
        assert!((guard.burst_gap() - 0.1).abs() < 1e-6);
    }

    /// The HQ briefing's starter: made at the origin, put at her hardpoint
    /// kilometres away while her model is still loading. Before, the move
    /// was lost (and her many-worded name left her out), so nobody stood.
    #[test]
    fn a_person_the_scripts_make_and_move_stands_where_they_put_them() {
        let mut physics = ground();
        let mut people = People::default();
        let guid = m2_game::api::FIRST_SPAWNED + 0x274;
        let boss = SpawnPoint {
            template: Some("OC Boss (phone)".into()),
            model: Some(0x0c0c),
            ..spawn(guid, "OC Boss (phone)", 0.0)
        };
        people.scripted_spawn(boss, None);
        let at = Vec3::new(40.0, 0.0, -38.0);
        let focus = at + Vec3::X;
        people.update(&mut physics, &[], focus, None, 1.0 / 60.0);
        assert!(people.npcs.is_empty());
        assert!(people.move_scripted(guid, at));
        people.turn_scripted(guid, 1.5);
        people.update(&mut physics, &[], focus, None, 1.0 / 60.0);
        assert_eq!(people.wanted, [(0x0c0c, "OC Boss (phone)".to_owned())]);
        people.add_kind(kind("OC Boss (phone)", true));
        people.update(&mut physics, &[], focus, None, 1.0 / 60.0);
        let [him] = &people.npcs[..] else {
            panic!("{} stand", people.npcs.len());
        };
        assert_eq!(him.spawn, Some(guid));
        assert!(him.character.position.distance(at) < 0.5);
        assert!((him.facing - 1.5).abs() < 1e-5);
        assert!(!him.soldier);
        // Moved in play; and nobody else's to move here.
        let to = at + Vec3::Z * 2.0;
        assert!(people.move_scripted(guid, to));
        assert_eq!(people.npcs[0].character.position, to);
        assert!(!people.move_scripted(7, to));
    }

    /// One of the scripts' own, in play, on the test's ground.
    fn scripted_in_play(guid: u32) -> (Physics, People) {
        let mut physics = ground();
        let mut people = People::default();
        people.kinds.push(kind("vz_hum_soldier", false));
        people.scripted_spawn(spawn(guid, "VZ Soldier 01", 0.0), None);
        for _ in 0..30 {
            people.update(&mut physics, &[], Vec3::ZERO, None, 1.0 / 60.0);
        }
        assert_eq!(people.npcs.len(), 1);
        (physics, people)
    }

    /// `Object.SetPosition` or a hardpoint teleport of someone following
    /// her: they are at the new place and follow on from there. Before,
    /// they were left at a post where they were put.
    #[test]
    fn a_follower_the_scripts_move_still_follows() {
        let flat = |p: Vec3| p.with_y(0.0).length();
        let to = Vec3::new(30.0, 0.0, 5.0);
        // One the scripts made, and one a layer places (a VIP released).
        for guid in [m2_game::api::FIRST_SPAWNED + 5, 7] {
            let made = guid >= m2_game::api::FIRST_SPAWNED;
            let mut physics = ground();
            let mut people = People::default();
            people.kinds.push(kind("vz_hum_soldier", false));
            let who = spawn(guid, "VZ Soldier 01", 0.0);
            let layers = if made {
                people.scripted_spawn(who, None);
                vec![]
            } else {
                vec![who]
            };
            people.follow(guid, Some(3.0), None);
            for _ in 0..30 {
                people.update(&mut physics, &layers, Vec3::ZERO, None, 1.0 / 60.0);
            }
            assert_eq!(people.npcs[0].brain, Brain::Follow { near: 3.0 });
            if made {
                assert!(people.move_scripted(guid, to));
            } else {
                people.put(guid, to);
            }
            assert_eq!(people.npcs[0].character.position, to);
            assert_eq!(people.put_at(guid), Some(to), "the new place is kept");
            assert_eq!(people.npcs[0].brain, Brain::Follow { near: 3.0 });
            for _ in 0..60 * 15 {
                people.update(&mut physics, &layers, Vec3::ZERO, None, 1.0 / 60.0);
            }
            let left = flat(people.npcs[0].character.position);
            assert!(left < 4.0, "{guid:#x} came after her: {left} m off");
        }
    }

    /// One on a route goes on along it from where they are put, on foot
    /// and not through what is in the way, though they were stuck before.
    #[test]
    fn a_runner_the_scripts_move_goes_on_along_their_route() {
        let guid = m2_game::api::FIRST_SPAWNED + 5;
        let (mut physics, mut people) = scripted_in_play(guid);
        let end = Vec3::new(0.0, 0.0, 40.0);
        people.walk(guid, vec![Vec3::new(0.0, 0.0, 20.0), end]);
        people.update(&mut physics, &[], Vec3::ZERO, None, 1.0 / 60.0);
        people.npcs[0].route_stall = 10.0;
        people.npcs[0].through = true;
        assert!(people.move_scripted(guid, Vec3::new(25.0, 0.0, 10.0)));
        assert!(matches!(people.npcs[0].brain, Brain::Route { .. }));
        for _ in 0..60 {
            people.update(&mut physics, &[], Vec3::ZERO, None, 1.0 / 60.0);
            assert!(!people.npcs[0].through);
        }
        for _ in 0..60 * 20 {
            people.update(&mut physics, &[], Vec3::ZERO, None, 1.0 / 60.0);
        }
        let left = (people.npcs[0].character.position - end).with_y(0.0);
        assert!(left.length() < 2.0, "{left} short of the end");
    }

    /// One standing at a post stands at the new place: they don't walk
    /// back to the old spot, as one pushed off it would.
    #[test]
    fn one_at_a_post_stays_where_the_scripts_move_them() {
        let guid = m2_game::api::FIRST_SPAWNED + 5;
        let (mut physics, mut people) = scripted_in_play(guid);
        assert!(people.npcs[0].post_at.is_some());
        let to = Vec3::new(12.0, 0.0, 5.0);
        assert!(people.move_scripted(guid, to));
        for _ in 0..60 * 5 {
            people.update(&mut physics, &[], Vec3::ZERO, None, 1.0 / 60.0);
        }
        let n = &people.npcs[0];
        assert!(matches!(n.brain, Brain::Post { .. }));
        let off = (n.character.position - to).with_y(0.0).length();
        assert!(off < 0.1, "{off} m from where they were put");
    }

    /// An arsenal with the AK47 loaded (what used to stand in), and the
    /// models of [`rifle`] and of launcher model 0x99.
    fn arsenal() -> crate::combat::Arsenal {
        let model = || crate::combat::WeaponModel {
            model: empty_model(),
            muzzle: Vec3::Z,
            eject: None,
            grip: Mat4::IDENTITY,
            grip_hand: None,
            grip_front: None,
            carry: None,
            hang: crate::combat::HANG_DOWN,
            round: Vec::new(),
        };
        let mut arsenal = crate::combat::Arsenal {
            rifle: Some(model()),
            rpg: Some(model()),
            ..Default::default()
        };
        arsenal.by_model.insert(0x98, model());
        arsenal.by_model.insert(0x99, model());
        arsenal
    }

    /// Whom a passers-by's list of `first` (never picked) and `sent` sends
    /// out, with `carried` as the data's weapons.
    fn sent_by_a_list(first: &str, sent: PersonKind, carried: HashMap<String, Carried>) -> People {
        let mut physics = ground();
        let name = sent.role.clone();
        let mut people = People {
            carried,
            ..Default::default()
        };
        people.add_kind(kind(first, true));
        people.add_kind(sent);
        let walker = SpawnPoint {
            list: vec![(first.into(), 1, 0.0), (name, 2, 1.0)],
            ..spawn(5, "walker of LineRegion", 10.0)
        };
        for _ in 0..3 {
            people.update(
                &mut physics,
                std::slice::from_ref(&walker),
                Vec3::ZERO,
                None,
                1.0 / 60.0,
            );
        }
        assert_eq!(people.npcs.len(), 1);
        people
    }

    // Play test of 2026-12-24: civilians stood holding an AK47. Their list
    // began with an army's soldier, whose side they took, and the AK47
    // stood in for the gun they don't have.
    #[test]
    fn a_civilian_from_a_list_with_soldiers_is_empty_handed() {
        let civ = kind("Civ Casual (male)", true);
        let people = sent_by_a_list("OC Soldier", civ, HashMap::new());
        let him = &people.npcs[0];
        assert_eq!(people.kinds[him.kind].role, "Civ Casual (male)");
        assert_eq!((him.faction, him.soldier), (None, false));
        assert!(!him.armed());
        assert!(arsenal().in_persons_hand(him).is_none());
    }

    // The other way round, the soldier keeps his side and his own gun.
    #[test]
    fn a_soldier_from_a_list_with_civilians_holds_his_own_gun() {
        let soldier = PersonKind {
            gun: Some(rifle()),
            ..kind("OC Soldier", true)
        };
        let people = sent_by_a_list("Civ Casual (male)", soldier, HashMap::new());
        let him = &people.npcs[0];
        assert_eq!((him.faction, him.gun), (Some("Oil"), Some(rifle())));
        let arsenal = arsenal();
        let held = arsenal.in_persons_hand(him).expect("armed");
        assert!(std::ptr::eq(held, &arsenal.by_model[&0x98]));
    }

    // An executive is the army's but is handed nothing: nothing is drawn,
    // even when he fights. One handed only a launcher holds that, and a gun
    // whose model isn't in is not drawn as another.
    #[test]
    fn only_the_weapon_the_data_hands_them_is_drawn() {
        let arsenal = arsenal();
        let post = Brain::Post { facing: 0.0 };
        let mut n = Npc::new(0, &rig(), Vec3::ZERO, 0.0, post, Some(1));
        n.faction = Some("Oil");
        for soldier in [false, true] {
            n.soldier = soldier;
            assert!(arsenal.in_persons_hand(&n).is_none());
        }
        n.launcher = Some(NpcLauncher {
            model: Some(0x99),
            ..soldier_launcher()
        });
        let held = arsenal.in_persons_hand(&n).expect("his launcher");
        assert!(std::ptr::eq(held, &arsenal.by_model[&0x99]));
        n.gun = Some(HandGun {
            model: Some(0x1234),
            ..rifle()
        });
        assert!(arsenal.in_persons_hand(&n).is_none());
        n.gun = Some(rifle());
        assert!(arsenal.in_persons_hand(&n).is_some());
        n.alive = false;
        assert!(arsenal.in_persons_hand(&n).is_none());
    }

    // With her 20 m in front of them for ten seconds, an armed soldier
    // fires; one the data hands nothing never does, nor holds a rifle.
    #[test]
    fn someone_empty_handed_never_fires() {
        let physics = ground();
        let dt = 1.0 / 60.0;
        let shots = |gun: Option<HandGun>| {
            let mut rng = Rng::default();
            let post = Brain::Post { facing: 0.0 };
            let mut n = Npc::new(0, &rig(), Vec3::Y, 0.0, post, Some(1));
            n.soldier = true;
            n.gun = gun;
            n.update(&physics, &mut rng, None, dt);
            n.alert = true;
            let mut shots = 0;
            for _ in 0..600 {
                let her = n.character.position + Vec3::Z * 20.0;
                n.update(&physics, &mut rng, Some(her), dt);
                shots += u32::from(std::mem::take(&mut n.fires));
                assert!(!n.launches);
                assert!(gun.is_some() || !n.rig.two_handed);
            }
            shots
        };
        assert!(shots(Some(rifle())) > 0);
        assert_eq!(shots(None), 0);
    }

    // Facing her 25 m off for a minute, five ways the dice fall, an armed
    // soldier throws grenades, crouches and lies down. One the data hands
    // nothing does none of it, nor takes the cover spot he is offered or
    // asks for one, near or beyond a rifle's reach: those poses are a
    // rifle's.
    #[test]
    fn someone_empty_handed_throws_nothing_and_stays_standing() {
        let physics = ground();
        let dt = 1.0 / 60.0;
        let minute = |gun: Option<HandGun>, seed: u64, spot: bool, away: f32| {
            let mut rng = Rng(seed);
            let post = Brain::Post { facing: 0.0 };
            let mut n = Npc::new(0, &rig(), Vec3::Y, 0.0, post, Some(1));
            n.soldier = true;
            n.gun = gun;
            assert!(n.ai.grenades, "as with no `Ai` record read");
            n.update(&physics, &mut rng, None, dt);
            n.alert = true;
            // Throws, and ticks low, at a cover spot, and asking for one.
            let mut did = [0u32; 4];
            for _ in 0..60 * 60 {
                let at = n.character.position;
                if spot {
                    n.cover_spot = Some(at);
                    n.cover_kind = m2_engine::ai_mover::POPUP;
                }
                n.update(&physics, &mut rng, Some(at + Vec3::Z * away), dt);
                did[0] += u32::from(n.throws.take().is_some());
                if let Some(m) = n.mover {
                    did[1] += u32::from(
                        m.stance != MoverStance::Stand
                            || matches!(m.state(), MoverState::Crouch | MoverState::Lie),
                    );
                    did[2] += u32::from(matches!(
                        m.state(),
                        MoverState::ToSpot | MoverState::AtSpot | MoverState::Popup
                    ));
                }
                did[3] += u32::from(n.cover_ask.is_some());
                if gun.is_none() {
                    assert!(!n.rig.crouched && !n.rig.prone && !n.rig.two_handed);
                }
            }
            did
        };
        let mut armed = [0u32; 4];
        for seed in 1..=5u64 {
            let seed = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
            for (spot, away) in [(false, 25.0), (true, 25.0), (false, 75.0)] {
                assert_eq!(minute(None, seed, spot, away), [0; 4], "{spot} {away}");
                let did = minute(Some(rifle()), seed, spot, away);
                for (sum, k) in armed.iter_mut().zip(did) {
                    *sum += k;
                }
            }
        }
        assert!(armed.iter().all(|&k| k > 0), "{armed:?}");
    }

    // A soldier whose own model won't do stands in the catalogue's, still
    // with what his own template hands him.
    #[test]
    fn a_picked_soldier_in_the_catalogues_model_keeps_his_weapon() {
        let mut physics = ground();
        let rocket = soldier_launcher();
        for (gun, launcher) in [(Some(rifle()), None), (None, Some(rocket))] {
            let mut people = People::default();
            people.kinds.push(kind("vz_hum_soldier", false));
            people
                .carried
                .insert("vz soldier".into(), Carried { gun, launcher });
            people.refuse(0x45cc, "VZ Soldier".into());
            let sender = SpawnPoint {
                list: vec![("VZ Soldier".into(), 0x45cc, 1.0)],
                ..spawn(5, "spawner", 10.0)
            };
            people.update(&mut physics, &[sender], Vec3::ZERO, None, 1.0 / 60.0);
            let [him] = &people.npcs[..] else {
                panic!("{} stand", people.npcs.len());
            };
            assert_eq!(him.faction, Some("Vza"));
            assert_eq!((him.gun, him.launcher), (gun, launcher));
        }
    }

    #[test]
    fn a_model_that_wont_do_leaves_soldiers_their_names_role() {
        let mut physics = ground();
        let mut people = People::default();
        people.kinds.push(kind("vz_hum_soldier", false));
        let spawns = [
            SpawnPoint {
                template: Some("VZ Soldier".into()),
                model: Some(0x45cc),
                gun: Some(rifle()),
                ..spawn(1, "vza_beachguard_1", 10.0)
            },
            SpawnPoint {
                template: Some("Carmona".into()),
                model: Some(0xbf83),
                ..spawn(2, "Carmona_VzaCon001", 12.0)
            },
        ];
        people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        assert!(people.npcs.is_empty(), "their models are loading");
        people.refuse(0x45cc, "VZ Soldier".into());
        people.refuse(0xbf83, "Carmona".into());
        people.wanted.clear();
        people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        let stood: Vec<(Option<u32>, &str)> = people
            .npcs
            .iter()
            .map(|n| (n.spawn, people.kinds[n.kind].role.as_str()))
            .collect();
        assert_eq!(stood, [(Some(1), "vz_hum_soldier")]);
        // In the catalogue's model, still with his template's gun.
        assert!(people.npcs[0].soldier);
        assert_eq!(people.npcs[0].gun, Some(rifle()));
        assert!(people.wanted.is_empty(), "not asked for again");
    }

    #[test]
    fn names_ask_for_roles_mooks_are_plain_soldiers() {
        assert_eq!(role_for("VZ Soldier 03"), Some("vz_hum_soldier"));
        assert_eq!(role_for("VZ Mook 03"), Some("vz_hum_soldier"));
        assert_eq!(role_for("VZ Heavy MG"), Some("vz_hum_soldierelite"));
        assert_eq!(role_for("VZ Deathsquad 01"), Some("vz_hum_deathsquad"));
        assert_eq!(role_for("VZ Hind 01"), None);
        assert_eq!(role_for("Carmona"), None);
    }

    #[test]
    fn a_layers_people_stand_while_it_is_in() {
        let mut physics = ground();
        let mut people = People::default();
        people.kinds.push(kind("vz_hum_soldier", false));
        // A renamed guard: its template says who it is.
        let guard = SpawnPoint {
            template: Some("VZ Soldier".into()),
            layer: Some(0xc0),
            ..spawn(5, "vza_villageguard_2", 10.0)
        };
        // A garrison of a static sub-layer the game may not load.
        let garrison = SpawnPoint {
            layer: Some(0x51),
            static_layer: true,
            ..spawn(6, "VZ Soldier 04", 20.0)
        };
        let spawns = [guard, garrison];
        let tick = |people: &mut People, physics: &mut Physics| {
            people.update(physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
            people
                .npcs
                .iter()
                .filter_map(|n| n.spawn)
                .collect::<Vec<_>>()
        };
        people.state_layers = Some(HashSet::new());
        assert!(tick(&mut people, &mut physics).is_empty());
        people.state_layers = Some(HashSet::from([0xc0]));
        assert_eq!(tick(&mut people, &mut physics), [5]);
        people.state_layers = Some(HashSet::from([0xc0, 0x51]));
        assert_eq!(tick(&mut people, &mut physics), [5, 6]);
        people.state_layers = Some(HashSet::new());
        assert!(tick(&mut people, &mut physics).is_empty());
        // Not knowing which layers are in, they stand.
        people.state_layers = None;
        assert_eq!(tick(&mut people, &mut physics), [5, 6]);
    }

    #[test]
    fn story_characters_never_run() {
        let post = Brain::Post { facing: 0.0 };
        let mut him = Npc::new(0, &rig(), Vec3::new(0.3, 0.0, 12.0), 0.0, post, Some(7));
        him.soldier = false;
        him.held = true;
        him.landed = true;
        him.panic(Vec3::new(-5.0, 0.0, 12.0));
        assert!(him.flee.is_none(), "not from gunfire");
        // Nor from a car coming at him, 12 m ahead of it.
        let mut people = People::default();
        people.npcs.push(him);
        let bounds = (Vec3::new(-1.0, 0.0, -2.0), Vec3::new(1.0, 1.5, 2.0));
        people.traffic(
            &[(Mat4::IDENTITY, Vec3::new(0.0, 0.0, 10.0), bounds, 1000.0)],
            None,
        );
        assert!(people.npcs[0].alive && people.npcs[0].flee.is_none());
        assert!(people.take_shouts().is_empty(), "nor shouts");
    }

    #[test]
    fn other_armies_and_passers_by_in_their_own_models_dont_stand() {
        let mut physics = ground();
        let mut people = People::default();
        let own = |entity, template: &str, model| SpawnPoint {
            template: Some(template.into()),
            model: Some(model),
            ..spawn(entity, &format!("{template} 01"), 10.0)
        };
        let spawns = [
            own(1, "Allied Soldier", 0x11),
            own(2, "GR Defender", 0x12),
            own(3, "VZ Tank Crew", 0x13),
        ];
        people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        // Only the Venezuelan's model is asked for: a crewman fights.
        assert_eq!(people.wanted, [(0x13, "VZ Tank Crew".to_owned())]);
        people.wanted.clear();
        people.add_kind(kind("VZ Tank Crew", true));
        people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        let stood: Vec<(Option<u32>, bool, bool)> = people
            .npcs
            .iter()
            .map(|n| (n.spawn, n.soldier, n.held))
            .collect();
        assert_eq!(stood, [(Some(3), true, false)]);
        // A mission's target stands whatever army he is.
        people.mission_soldiers.insert(1);
        people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        assert_eq!(people.wanted, [(0x11, "Allied Soldier".to_owned())]);
    }

    #[test]
    fn a_story_character_made_a_target_fights() {
        let mut physics = ground();
        let mut people = People::default();
        people.kinds.push(kind("Carmona", true));
        let spawns = [SpawnPoint {
            template: Some("Carmona".into()),
            model: Some(0xbf83),
            ..spawn(7, "Carmona_VzaCon001", 10.0)
        }];
        people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        assert!(people.npcs[0].held && !people.npcs[0].soldier);
        people.mission_soldiers.insert(7);
        people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        assert_eq!(people.npcs.len(), 1);
        assert!(people.npcs[0].soldier && !people.npcs[0].held);
    }

    // One the scripts bring into play on foot fights her as their side
    // does, or as a mission's target; one of no army does not (before,
    // everyone did).
    #[test]
    fn a_person_the_scripts_bring_in_fights_her_only_as_their_side_does() {
        let mut people = People::default();
        people.set_hostile(["Vza"].into_iter().collect());
        for who in ["Carmona", "VZ Soldier", "Allied Soldier"] {
            people.add_kind(kind(who, true));
        }
        people.mission_soldiers.insert(4);
        for (guid, who, fights, steady) in [
            (1, "Carmona", false, true),
            (2, "VZ Soldier", true, false),
            (3, "Allied Soldier", false, false),
            (4, "Carmona", true, false),
        ] {
            assert!(people.bring_scripted(guid, who, Some(1), Vec3::ZERO));
            let n = people.npcs.last().unwrap();
            assert_eq!((n.soldier, n.steady), (fights, steady), "{guid} {who}");
            assert!(!n.held, "{guid} {who}");
        }
        // While she passes for an army, none of it does, a target neither.
        people.set_disguise(Some("Vza"));
        people.mission_soldiers.insert(5);
        assert!(people.bring_scripted(5, "VZ Soldier", Some(1), Vec3::ZERO));
        let n = people.npcs.last().unwrap();
        assert!(!n.soldier && !n.steady);
        people.set_disguise(None);
        assert!(people.npcs.last().unwrap().soldier);
    }

    // One of no army brought in so neither runs nor counts as a civilian,
    // as before, but a drop hurts them and they sense: they are not held.
    #[test]
    fn a_person_of_no_army_the_scripts_bring_in_stands_firm_but_falls_hurt() {
        let mut physics = ground();
        let mut people = People::default();
        people.add_kind(kind("Carmona", true));
        assert!(people.bring_scripted(1, "Carmona", Some(1), Vec3::Y * 12.0));
        let n = &mut people.npcs[0];
        n.panic(Vec3::X);
        assert!(!n.flees() && !n.can_panic() && !n.is_civilian());
        n.civilian_casualty(n.civ_meter + 1.0, Vec3::X, How::Shot);
        assert!(n.fake_dead.is_none(), "not knocked down as a civilian");
        n.civ_label = Some(true);
        assert!(n.is_civilian(), "their labels say so");
        n.civ_label = None;
        let hp = n.hp;
        for _ in 0..240 {
            people.update(&mut physics, &[], Vec3::ZERO, None, 1.0 / 60.0);
        }
        let n = &people.npcs[0];
        assert!(n.hp < hp, "{} of {hp}", n.hp);
    }

    // The stand-in shout names its speaker and set in the log: a soldier
    // of no army with a Venezuelan voice is told from a real one.
    #[test]
    fn a_stand_in_shout_names_who_gives_it() {
        let mut people = People::default();
        people.add_kind(kind("Carmona", true));
        people.mission_soldiers.insert(9);
        assert!(people.bring_scripted(9, "Carmona", Some(1), Vec3::ZERO));
        people.npcs[0].alert = true;
        let shouts = people.take_shouts();
        assert!(matches!(shouts[..], [(0, Shout::Alert, _)]));
        assert_eq!(people.speaker(0), "Carmona (9), side none");
    }

    #[test]
    fn story_characters_stand_where_the_scripts_put_them() {
        let mut physics = ground();
        let carmona = || {
            let mut people = People::default();
            people.kinds.push(kind("Carmona", true));
            people
        };
        let spawns = [SpawnPoint {
            template: Some("Carmona".into()),
            model: Some(0xbf83),
            route: vec![Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 20.0)],
            ..spawn(7, "Carmona_VzaCon001", 10.0)
        }];
        let to = Vec3::new(30.0, 0.0, 5.0);
        let flat = |p: Vec3| Vec2::new(p.x, p.z);
        let mut people = carmona();
        people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        people.put(7, to);
        for _ in 0..120 {
            people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        }
        let him = &people.npcs[0];
        assert!(flat(him.character.position).distance(flat(to)) < 0.1);
        assert!(matches!(him.brain, Brain::Post { .. }), "he stays put");
        // Put before he stands: he comes there, not to his layer's place.
        let mut people = carmona();
        people.put(7, to);
        people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        let him = &people.npcs[0];
        assert!(flat(him.character.position).distance(flat(to)) < 0.1);
        assert!(matches!(him.brain, Brain::Post { .. }));
    }

    /// A rifle as a template's `EquipmentLink`s hand it.
    // A rifleman holds his fire at her in an APC or a tank (his gun rated
    // 0 against them), not on foot or in a helicopter; an AT rocket man
    // fires at all of them.
    #[test]
    fn a_rifle_is_worth_nothing_against_a_vehicle_and_little_against_armour() {
        let mut n = Npc::new(
            0,
            &rig(),
            Vec3::ZERO,
            0.0,
            Brain::Post { facing: 0.0 },
            Some(1),
        );
        n.gun = Some(rifle());
        let tank = m2_engine::ai_target::Hint {
            armour: 4,
            ..VEHICLE_HINT
        };
        n.target_hint = tank;
        assert_eq!(
            n.weapon_worths(50.0)[0],
            0.0,
            "a rifle's hint is for people"
        );
        // Her in a tank, rated as a person in its armour: her gun rated 0
        // against it still worth something.
        n.target_hint = m2_engine::ai_target::Hint {
            armour: 4,
            ..m2_engine::ai_target::HUMAN
        };
        assert!(
            n.weapon_worths(50.0)[0] > 0.0,
            "a rating of 0 weighs, not forbids"
        );
    }

    // A rifleman with an RPG (any kind) takes it up against a tank every
    // time; against a soldier, either.
    #[test]
    fn soldiers_take_up_the_launcher_by_its_worth() {
        let mut n = Npc::new(
            0,
            &rig(),
            Vec3::ZERO,
            0.0,
            Brain::Post { facing: 0.0 },
            Some(1),
        );
        n.gun = Some(rifle());
        n.launcher = Some(soldier_launcher());
        let mut rng = Rng::default();
        let mut picks = |n: &mut Npc, to| {
            n.target_hint = to;
            let mut seen = [0; 2];
            for _ in 0..200 {
                n.weapon = None;
                n.choose_weapon(50.0, &mut rng, 0.1);
                seen[n.weapon.expect("one is worth something")] += 1;
            }
            seen
        };
        let tank = m2_engine::ai_target::Hint {
            armour: 4,
            ..VEHICLE_HINT
        };
        assert_eq!(picks(&mut n, tank), [0, 200]);
        let [gun, launcher] = picks(&mut n, m2_engine::ai_target::HUMAN);
        assert!(gun > 0 && launcher > 0, "{gun} and {launcher}");
        // With the rifle alone, a tank leaves him nothing to fire.
        n.launcher = None;
        n.target_hint = tank;
        n.weapon = None;
        n.choose_weapon(50.0, &mut rng, 0.1);
        assert_eq!(n.weapon, None);
    }

    /// An RPG as a soldier carries it: unguided.
    pub(crate) fn soldier_launcher() -> NpcLauncher {
        NpcLauncher {
            model: None,
            template: 7,
            seeker: None,
            hint: FireHint {
                kinds: [1, 1],
                against: [1, 1, 1, 1],
                ..STAND_IN
            },
            rate_of_fire: 30.0,
            ammo: m2_engine::weapons::Ammo {
                template: 8,
                velocity: 25.0,
                max_velocity: 0.0,
                human_boost: 2.0,
                gravity: 0.0,
                damage: 100.0,
                damage_min: 0.0,
                falloff: (0.0, 0.0),
                dropoff: 1.0,
                hero: 1.0,
                key: None,
                blast: None,
                timer: None,
                timer_blast: None,
                homing: None,
                model: None,
                sticky: false,
                noise: None,
            },
            feel: Default::default(),
        }
    }

    // `--homing-check`'s launcher: one a person carries first, if it
    // locks; a TOW (kind 3) or an unguided one does not.
    #[test]
    fn the_check_takes_a_carried_locking_launcher_first() {
        let rocket = soldier_launcher();
        let seeker = |kind| m2_engine::weapons::Seeker {
            kind,
            min_signature: 0.5,
            cone: 12.0,
            range: 400.0,
            lock_time: 1.0,
        };
        let tow = NpcLauncher {
            model: None,
            template: 1,
            seeker: Some(seeker(3)),
            ..rocket
        };
        let at = NpcLauncher {
            model: None,
            template: 2,
            seeker: Some(seeker(1)),
            ..rocket
        };
        let none = std::iter::empty::<(&u32, &m2_engine::weapons::WeaponSpec)>;
        assert_eq!(locking_launcher([rocket, tow], none()), None);
        assert_eq!(locking_launcher([rocket, tow, at], none()), Some(at));
    }

    /// [`rifle`] at the "Assault Rifle"'s rate and `WeaponHint`.
    fn assault_rifle() -> HandGun {
        HandGun {
            rate_of_fire: 450.0,
            hint: Some(STAND_IN),
            ..rifle()
        }
    }

    fn rifle() -> HandGun {
        HandGun {
            template: 0x8000_0456,
            model: Some(0x98),
            rate_of_fire: 487.0,
            clip: 30,
            reserve_clips: 7,
            damage: 8.0,
            damage_key: None,
            hint: None,
            pellets: 1,
            aim_ai: 15f32.to_radians(),
            speed: 0.0,
            fall: 0.0,
            round_model: None,
        }
    }

    /// A kind of `role`: in a template's own model (`named`), or the
    /// catalogue's.
    pub(crate) fn kind(role: &str, named: bool) -> PersonKind {
        PersonKind {
            role: role.into(),
            named,
            gun: None,
            model: empty_model(),
            rig: rig(),
            swim: None,
            motion: None,
            ai: false,
        }
    }

    /// A spawn named `name` at (x, 0, 0), of no template, model or layer.
    pub(crate) fn spawn(entity: u32, name: &str, x: f32) -> SpawnPoint {
        SpawnPoint {
            entity,
            name: name.into(),
            template: None,
            position: Vec3::new(x, 0.0, 0.0),
            rotation: Quat::IDENTITY,
            route: Vec::new(),
            layer: None,
            static_layer: false,
            model: None,
            list: Vec::new(),
            ai: None,
            gun: None,
            launcher: None,
            cycle: None,
            path_count: 0,
            rules: None,
            distance: 120.0,
            owner_distance: 120.0,
        }
    }

    // `HumanTakeCover` (0x822B3A70) fails once its mover has been stuck
    // over 6 s: a soldier held where he stands (a wall in his way) gives
    // the spot up after 6 s and asks again only after the 5 s wait. Before,
    // he pressed on at it for ever.
    #[test]
    fn a_soldier_stuck_on_his_way_to_cover_gives_it_up_after_6_s() {
        let physics = ground();
        let mut rng = Rng::default();
        let post = Brain::Post { facing: 0.0 };
        let mut n = Npc::new(0, &rig(), Vec3::new(0.0, 1.0, 0.0), 0.0, post, Some(1));
        n.alert = true;
        n.cover_spot = Some(Vec3::new(0.0, 1.0, 10.0));
        let threat = Vec3::new(150.0, 1.2, 0.0);
        let mut held_for = 0.0;
        for _ in 0..100 {
            n.fight(&physics, threat, &mut rng, 0.1);
            // Held where he is: no progress.
            n.character.position = Vec3::new(0.0, 1.0, 0.0);
            if n.cover_spot.is_none() {
                break;
            }
            held_for += 0.1;
        }
        eprintln!("measure: stuck on the way to cover, gives up after {held_for:.1} s");
        assert!(n.cover_spot.is_none(), "given up");
        assert!((6.0..6.5).contains(&held_for), "{held_for}");
    }

    // A person reaches 1.1 x `FireRange` (flat), not under `MinFireRange`;
    // 80 m with a gun that has no hint (0x822C95D8).
    #[test]
    fn a_person_fires_out_to_eleven_tenths_of_his_range() {
        // The assault rifle: `FireRange` 70, `MinFireRange` 1.
        assert!(reaches(Some(&STAND_IN), 76.0));
        assert!(!reaches(Some(&STAND_IN), 78.0));
        assert!(!reaches(Some(&STAND_IN), 77.0), "at 77 m: too far");
        assert!(!reaches(Some(&STAND_IN), 1.0), "at MinFireRange: too near");
        assert!(reaches(Some(&STAND_IN), 1.5));
        assert!(reaches(None, 79.0) && !reaches(None, 80.0));
    }

    // The assault rifle's cycle at 35.5 m: bursts of
    // 0.8 s, then 5.25 s pauses, the same each time; out of her view the
    // pause doubles (0x822F0098). Before: 9 s +-25% from 15 m on.
    #[test]
    fn a_soldier_pauses_by_distance_and_twice_as_long_unseen() {
        let physics = ground();
        let dt = 1.0 / 60.0;
        let starts = |seen: bool| {
            let mut rng = Rng::default();
            let post = Brain::Post { facing: 0.0 };
            let at = Vec3::new(0.0, 1.0, 0.0);
            let mut soldier = Npc::new(0, &rig(), at, 0.0, post, Some(1));
            soldier.gun = Some(assault_rifle());
            soldier.update(&physics, &mut rng, None, dt);
            soldier.alert = true;
            soldier.in_view = seen;
            let mut starts = Vec::new();
            let mut last = f32::NEG_INFINITY;
            for n in 0..60 * 30 {
                let here = soldier.character.position;
                let threat = here + Vec3::new(35.5, 0.0, 0.0);
                soldier.update(&physics, &mut rng, Some(threat), dt);
                if std::mem::take(&mut soldier.fires) {
                    let t = n as f32 * dt;
                    if t - last > 0.5 {
                        starts.push(t);
                    }
                    last = t;
                }
            }
            starts
        };
        let gaps = |s: &[f32]| s.windows(2).map(|w| w[1] - w[0]).collect::<Vec<_>>();
        let seen = gaps(&starts(true));
        assert!(seen.len() >= 3, "{seen:?}");
        assert!(seen.iter().all(|g| (g - 6.05).abs() < 0.1), "{seen:?}");
        let unseen = gaps(&starts(false));
        assert!(!unseen.is_empty(), "{unseen:?}");
        assert!(unseen.iter().all(|g| (g - 11.3).abs() < 0.1), "{unseen:?}");
    }

    // 0x822E8DF8's mask 0xA008651A has layer 19, the leaves': a hedge
    // between him and her stops his sight (before, he saw through it). Its
    // mask has no layer 21: a person between stops nothing.
    #[test]
    fn a_soldier_does_not_see_through_leaves() {
        let mut physics = ground();
        let post = Brain::Post { facing: 0.0 };
        let n = Npc::new(0, &rig(), Vec3::new(0.0, 0.0, 0.0), 0.0, post, Some(1));
        let her = Vec3::new(0.0, 1.5, 20.0);
        assert!(n.sees(&physics, her, false), "nothing between");
        let wall = [
            Vec3::new(-3.0, 0.0, 10.0),
            Vec3::new(3.0, 0.0, 10.0),
            Vec3::new(3.0, 4.0, 10.0),
            Vec3::new(-3.0, 4.0, 10.0),
        ];
        let far = [
            Vec3::new(100.0, 0.0, 100.0),
            Vec3::new(101.0, 0.0, 100.0),
            Vec3::new(101.0, 1.0, 100.0),
        ];
        let shape = CollisionShape::mesh(&far, &[[0, 1, 2]])
            .unwrap()
            .with_leaves(&CollisionShape::mesh(&wall, &[[0, 1, 2], [0, 2, 3]]).unwrap());
        physics.add_static(StaticKey::Cell(9), &shape, Vec3::ZERO, Quat::IDENTITY);
        physics.step(1.0 / 60.0);
        assert!(!n.sees(&physics, her, false), "the hedge stops it");
    }

    // The 2026-12-16 playtest: soldiers walked into her and stood inside
    // her and each other. A person's proxy is on layer 21, which meets
    // itself (0x82176830): three within reach of her stop at her and at each
    // other, as she does running at one, and they strike her from there.
    #[test]
    fn soldiers_closing_in_stop_at_her_and_each_other_and_strike() {
        let mut physics = ground();
        let dt = 1.0 / 60.0;
        let mut rng = Rng::default();
        let mut people = People::default();
        for (i, x) in [-0.5f32, 0.0, 0.5].into_iter().enumerate() {
            let post = Brain::Post { facing: 0.0 };
            let at = Vec3::new(x * 3.0, 1.0, -1.3);
            let mut n = Npc::new(0, &rig(), at, 0.0, post, Some(i as u32 + 1));
            n.update(&physics, &mut rng, None, dt);
            n.alert = true;
            people.npcs.push(n);
        }
        let mut her = Character::new(Vec3::ZERO);
        physics.move_character(&mut her, Vec3::ZERO, None, dt);
        let (mut blows, mut nearest) = (0, f32::INFINITY);
        for _ in 0..60 * 20 {
            people.make_solid(&mut physics, Some(&mut her));
            // She runs at the middle one.
            let run = people.npcs[1].character.position - her.position;
            let run = run.with_y(0.0).normalize_or_zero() * 5.0;
            physics.move_character(&mut her, run, None, dt);
            let chest = her.position + Vec3::Y * CHEST;
            for n in &mut people.npcs {
                n.update(&physics, &mut rng, Some(chest), dt);
                blows += u32::from(std::mem::take(&mut n.melee));
            }
            let mut at: Vec<Vec3> = people.npcs.iter().map(|n| n.character.position).collect();
            at.push(her.position);
            for (i, a) in at.iter().enumerate() {
                for b in &at[i + 1..] {
                    nearest = nearest.min((*a - *b).with_y(0.0).length());
                }
            }
        }
        assert!(nearest > 0.6, "never inside each other: {nearest}");
        assert!(blows >= 3, "they strike her: {blows}");
    }

    #[test]
    fn alert_soldiers_turn_and_fire_civilians_run() {
        let physics = ground();
        let mut rng = Rng::default();
        let dt = 1.0 / 60.0;
        let post = Brain::Post { facing: 0.0 };
        let mut soldier = Npc::new(0, &rig(), Vec3::new(0.0, 1.0, 0.0), 0.0, post, Some(1));
        soldier.gun = Some(assault_rifle());
        soldier.update(&physics, &mut rng, None, dt);
        soldier.alert = true;
        // The player off to +x: he turns that way and fires.
        let threat = Some(Vec3::new(30.0, 1.2, 0.0));
        let mut shots = 0;
        for _ in 0..60 * 5 {
            soldier.update(&physics, &mut rng, threat, dt);
            shots += usize::from(std::mem::take(&mut soldier.fires));
        }
        assert!((soldier.facing - std::f32::consts::FRAC_PI_2).abs() < 0.05);
        // In bursts of three to five.
        assert!((6..=30).contains(&shots), "{shots}");
        // Out of range: he stands down.
        soldier.update(&physics, &mut rng, Some(Vec3::new(500.0, 0.0, 0.0)), dt);
        assert!(!soldier.alert);

        let stroll = Brain::Wander {
            home: Vec3::ZERO,
            target: Vec3::ZERO,
            wait: 10.0,
        };
        let mut civilian = Npc::new(0, &rig(), Vec3::new(0.0, 1.0, 0.0), 0.0, stroll, None);
        civilian.update(&physics, &mut rng, None, dt);
        civilian.panic(Vec3::new(-5.0, 0.0, 0.0));
        for _ in 0..60 * 2 {
            civilian.update(&physics, &mut rng, None, dt);
        }
        assert!(
            civilian.character.position.x > 7.0,
            "{}",
            civilian.character.position
        );
        // Hurt to death.
        assert!(!civilian.hurt(60.0, Vec3::ZERO));
        assert!(civilian.alive);
        assert!(civilian.hurt(60.0, Vec3::ZERO));
        assert!(!civilian.alive);
        assert!(!civilian.hurt(60.0, Vec3::ZERO), "only dies once");
    }

    #[test]
    fn he_hears_her_behind_him_within_her_audibility() {
        let post = Brain::Post { facing: 0.0 };
        let mut n = Npc::new(0, &rig(), Vec3::Y, 0.0, post, Some(1));
        let behind = Vec3::new(0.0, 1.0, -30.0);
        assert!(!n.hears(behind), "on foot she makes no sound");
        n.her_audibility = 40.0;
        assert!(n.hears(behind), "her car, 40 m");
        assert!(!n.hears(Vec3::new(0.0, 1.0, -45.0)));
        n.alert = true;
        assert!(n.hears(Vec3::new(0.0, 1.0, -55.0)), "half as far again");
        // On to another: by his heat (0x822E89B0, the mind's +0x804).
        n.foe_at = Some(Vec3::Z);
        assert!(!n.hears(Vec3::new(0.0, 1.0, -55.0)), "no heat yet");
        n.heat.tick(true);
        assert!(n.hears(Vec3::new(0.0, 1.0, -55.0)), "hot");
        assert!(!n.hears(Vec3::new(0.0, 1.0, -65.0)));
    }

    #[test]
    fn he_sees_her_as_far_as_her_visibility_and_further_once_on_to_her() {
        let physics = ground();
        let post = Brain::Post { facing: 0.0 };
        let mut n = Npc::new(0, &rig(), Vec3::Y, 0.0, post, Some(1));
        let at = |z: f32| Vec3::new(0.0, 1.6, z);
        assert!(n.sees(&physics, at(85.0), false), "90 m on foot");
        assert!(!n.sees(&physics, at(95.0), false));
        n.alert = true;
        assert!(n.sees(&physics, at(130.0), false), "half as far again");
        assert!(!n.sees(&physics, at(140.0), false));
        n.alert = false;
        n.her_visibility = 300.0;
        assert!(n.sees(&physics, at(290.0), false), "her vehicle's");
    }

    #[test]
    fn armies_at_war_go_for_each_other_and_others_dont() {
        let physics = ground();
        let mut people = People::default();
        // The AI's budget runs on the wall clock: on a loaded machine one
        // slow mind would make the rest wait for a later update.
        people.budget.budget = f32::INFINITY;
        let fighters = [
            (Vec3::new(0.0, 0.0, 0.0), "Vza"),
            (Vec3::new(0.0, 0.0, 15.0), "All"),
            (Vec3::new(0.0, 0.0, -15.0), "Chi"),
        ];
        for (k, (at, side)) in fighters.into_iter().enumerate() {
            let post = Brain::Post { facing: 0.0 };
            let mut n = Npc::new(k, &rig(), at + Vec3::Y, 0.0, post, Some(1));
            n.facing = if at.z > 0.0 {
                std::f32::consts::PI
            } else {
                0.0
            };
            n.faction = Some(side);
            n.gun = Some(rifle());
            n.landed = true;
            n.soldier = false;
            n.character.position = at;
            people.npcs.push(n);
        }
        let dt = 0.25;
        people.war(&physics, None, dt);
        assert!(
            people.npcs.iter().all(|n| n.foe_at.is_none()),
            "no relations, no war"
        );
        let relations = [
            (("Vza", "All"), -80.0),
            (("All", "Vza"), -80.0),
            (("Vza", "Chi"), 50.0),
        ];
        people.set_relations(relations.into_iter().collect());
        people.war(&physics, None, dt);
        let foe = |p: &People, i: usize| p.npcs[i].foe_at;
        assert!(
            foe(&people, 0).is_some_and(|f| f.z > 0.0),
            "the Allies, not China"
        );
        assert!(
            foe(&people, 1).is_some_and(|f| f.z.abs() < 2.0),
            "the Venezuelan"
        );
        assert_eq!(foe(&people, 2), None, "China is at peace with both");
        assert!(people.npcs[1].alert && !people.npcs[1].soldier);
        // One who falls drops out of the slot of who went for him.
        let by = people.npcs[0].shooter;
        assert!(people.npcs[1].shot_by_army(1e4, Vec3::ZERO, by));
        assert!(!people.npcs[1].killed_by_her && !people.npcs[1].hurt_by_her);
        people.war(&physics, None, dt);
        assert_eq!(foe(&people, 0), None);
    }

    #[test]
    fn an_army_hears_its_enemy_fire_out_of_sight() {
        let physics = ground();
        let mut people = People::default();
        for (k, (z, side)) in [(0.0, "Vza"), (110.0, "All")].into_iter().enumerate() {
            let post = Brain::Post { facing: 0.0 };
            let mut n = Npc::new(k, &rig(), Vec3::new(0.0, 1.0, z), 0.0, post, Some(1));
            n.faction = Some(side);
            n.gun = Some(rifle());
            n.landed = true;
            n.soldier = false;
            people.npcs.push(n);
        }
        people.set_relations(
            [(("Vza", "All"), -80.0), (("All", "Vza"), -80.0)]
                .into_iter()
                .collect(),
        );
        people.war(&physics, None, 0.25);
        assert_eq!(people.npcs[0].foe_at, None, "110 m is past his sight");
        people.heard_shot(1, Vec3::new(0.0, 1.6, 110.0), 120.0);
        people.war(&physics, None, 0.25);
        assert!(people.npcs[0].foe_at.is_some(), "he heard the shot");
    }

    // A soldier who sees her keeps a record of her (her distance from his
    // eyes, seen, fresh) that feeds her disguise meter within her range;
    // once he falls, his mind is reported dropped.
    #[test]
    fn a_soldier_keeps_a_record_of_her_and_is_dropped_when_he_falls() {
        let physics = ground();
        let mut people = People::default();
        let post = Brain::Post { facing: 0.0 };
        let mut n = Npc::new(0, &rig(), Vec3::Y, 0.0, post, Some(1));
        n.faction = Some("Vza");
        n.gun = Some(rifle());
        n.soldier = true;
        n.landed = true;
        n.character.position = Vec3::ZERO;
        people.npcs.push(n);
        people.set_relations([(("Vza", "All"), -80.0)].into_iter().collect());
        let her = Vec3::new(0.0, 1.6, 30.0);
        people.war(&physics, Some(her), 0.25);
        let (rec, gate) = people.her_record(0).expect("a record of her");
        assert!((rec.distance - 30.0).abs() < 1e-3, "{}", rec.distance);
        assert!(rec.sight > 0.0 && rec.person);
        assert!(m2_engine::ai_sense::feeds_disguise(&rec, &gate, 40.0));
        assert!(!m2_engine::ai_sense::feeds_disguise(&rec, &gate, 20.0));
        assert!(people.take_dropped_minds().is_empty());
        people.npcs[0].alive = false;
        people.war(&physics, Some(her), 0.25);
        assert_eq!(people.take_dropped_minds(), vec![people.npcs[0].shooter]);
    }

    /// One armed man of `side` (a civilian: none) at the origin, facing +z,
    /// at war with nobody of hers, while others are at war.
    fn lone(side: Option<&'static str>) -> People {
        let mut people = People::default();
        // Not on the wall clock: on a loaded machine his turn could wait.
        people.budget.budget = f32::INFINITY;
        let post = Brain::Post { facing: 0.0 };
        let mut n = Npc::new(0, &rig(), Vec3::Y, 0.0, post, Some(1));
        n.faction = side;
        n.gun = side.map(|_| rifle());
        n.soldier = false;
        n.landed = true;
        n.character.position = Vec3::ZERO;
        people.npcs.push(n);
        people.set_relations([(("Vza", "All"), -80.0)].into_iter().collect());
        people
    }

    /// Those who watch her, the radius 30 m, after she sat still at `her`
    /// for `seconds`.
    fn watchers_of(
        people: &mut People,
        physics: &Physics,
        her: Vec3,
        seconds: f32,
    ) -> Vec<crate::disguise::Watching> {
        for _ in 0..(seconds / 0.05).round() as usize {
            people.war(physics, Some(her), 0.05);
        }
        people.watchers(30.0)
    }

    // 0x822DF988, 0x82445EC8: a soldier who does not fight her, fooled by
    // her disguise or of an army at peace with her, watches her all the
    // same, and has her for no target. Not past 30 m, not behind him.
    #[test]
    fn a_soldier_who_does_not_fight_her_watches_her_and_lets_her_be() {
        let physics = ground();
        for side in ["Vza", "Oil"] {
            let mut people = lone(Some(side));
            people.set_hostile(["Vza"].into_iter().collect());
            people.set_disguise(Some("Vza"));
            assert!(!people.npcs[0].soldier);
            let her = Vec3::new(0.0, 1.5, 20.0);
            let seen = watchers_of(&mut people, &physics, her, 2.0);
            assert_eq!(seen.len(), 1, "{side}");
            assert!((seen[0].distance - 20.0).abs() < 0.1, "{seen:?}");
            let n = &people.npcs[0];
            assert!(n.slot.who.is_none() && !n.alert, "{side} lets her be");
            assert!(n.foe_at.is_none());
            assert_eq!(people.sighting_calls, 0, "{side} calls nobody");
            for her in [Vec3::new(0.0, 1.5, 31.0), Vec3::new(0.0, 1.5, -20.0)] {
                let mut people = lone(Some(side));
                let seen = watchers_of(&mut people, &physics, her, 2.0);
                assert!(seen.is_empty(), "{side} at {her}: {seen:?}");
            }
        }
    }

    // 0x822DF988 asks nothing about what he is doing: one on alert, she in
    // his slot, goes on watching her.
    #[test]
    fn a_soldier_on_to_her_goes_on_watching_her() {
        let physics = ground();
        let mut people = lone(Some("Vza"));
        people.npcs[0].soldier = true;
        people.npcs[0].alert = true;
        let her = Vec3::new(0.0, 1.5, 20.0);
        for _ in 0..5 {
            let seen = watchers_of(&mut people, &physics, her, 2.0);
            assert_eq!(people.npcs[0].slot.who, Some(HER));
            assert_eq!(seen.len(), 1);
        }
    }

    // 0x822F4178 and 0x822F1198: a player is looked at on every think,
    // however slow, so one who sits still stays watched (by her speed he
    // would look again after 8 s, and his record counts for 0.5 s).
    #[test]
    fn one_who_sits_still_stays_watched() {
        let physics = ground();
        // The second has no gun: another path ([`People::look_about`]).
        for gun in [Some(rifle()), None] {
            let mut people = lone(Some("Vza"));
            people.npcs[0].gun = gun;
            let her = Vec3::new(0.0, 1.5, 20.0);
            for _ in 0..200 {
                let seen = watchers_of(&mut people, &physics, her, 0.05);
                assert_eq!(seen.len(), 1, "gun {}", gun.is_some());
            }
        }
    }

    // 0x822DF988 passes over a `Civ` mind.
    #[test]
    fn a_civilian_who_sees_her_does_not_watch_her() {
        let physics = ground();
        let mut people = lone(None);
        let her = Vec3::new(0.0, 1.5, 15.0);
        let seen = watchers_of(&mut people, &physics, her, 1.0);
        assert!(
            people.npcs[0]
                .senses
                .get(HER)
                .is_some_and(|r| r.sight > 0.0)
        );
        assert!(seen.is_empty(), "{seen:?}");
    }

    // 0x822FAEC8: a sight line that first meets its own subject is clear.
    // Sat inside a hull, she is seen through it, by an armed man, by one
    // without a gun and by one on to her; another's vehicle in between
    // still hides her.
    #[test]
    fn her_own_vehicle_does_not_hide_her() {
        let mut physics = ground();
        let spec = tank(m2_engine::tuning::VehicleTuning::default());
        let hers = physics.add_vehicle(&spec, Vec3::new(0.0, 0.1, 20.0), 0.0);
        physics.step(1.0 / 60.0);
        let her = physics
            .vehicle_transform(hers)
            .unwrap()
            .transform_point3(Vec3::Y);
        for (gun, fights) in [(true, false), (false, false), (true, true)] {
            let mut people = lone(Some("Vza"));
            people.npcs[0].gun = gun.then(rifle);
            people.npcs[0].soldier = fights;
            assert!(watchers_of(&mut people, &physics, her, 1.0).is_empty());
            people.her_body = Some(hers);
            let seen = watchers_of(&mut people, &physics, her, 1.0);
            assert_eq!(seen.len(), 1, "gun {gun}, fights {fights}");
            assert!(people.npcs[0].sees_foe(&physics, her, true));
        }
        physics.add_vehicle(&spec, Vec3::new(0.0, 0.1, 10.0), 0.0);
        physics.step(1.0 / 60.0);
        let mut people = lone(Some("Vza"));
        people.her_body = Some(hers);
        assert!(watchers_of(&mut people, &physics, her, 1.0).is_empty());
    }

    // 0x822DF988, 0x822D2988, 0x822D2920: each who watches her remarks on
    // it with her as the target: disguised, her vehicle the third object,
    // at priority 1; her disguise just worn off, none, at 2; both heard
    // within 50 m. A civilian has nothing to say.
    #[test]
    fn those_who_watch_her_ask_who_she_is() {
        use m2_assets::chatter::{ChatterSet, NO_KEY};
        use m2_engine::ai_sense::SeenOutcome::{SeenThroughDisguise, SeenUndisguised};
        use m2_engine::chatter_lines::TargetWord;
        let physics = ground();
        let mut people = chatty_squad(&[0.0, 5.0, 10.0]);
        people.budget.budget = f32::INFINITY;
        let (merc, car) = (TargetWord::Merc.hash(), TargetWord::Car.hash());
        let table = people.chatter.get_mut("Vza").unwrap();
        let line = table.sets[0].lines[0];
        let set = |event, third, id| ChatterSet {
            keys: [event, merc, NO_KEY, third, NO_KEY, NO_KEY],
            lines: vec![m2_assets::chatter::ChatterLine { id, ..line }],
        };
        let new = [
            set(0x4e1a_2d0d, car, 0x888),
            set(0x4e1a_2d0d, NO_KEY, 0x999),
            set(0x2e16_accd, car, 0xaaa),
            set(0x2e16_accd, NO_KEY, 0xbbb),
        ];
        table.sets.extend(new);
        for n in &mut people.npcs {
            n.soldier = false;
        }
        people.npcs[2].faction = None;
        let her = Vec3::new(5.0, 1.5, 20.0);
        let seen = watchers_of(&mut people, &physics, her, 1.0);
        assert_eq!(seen.iter().map(|w| w.person).collect::<Vec<_>>(), [0, 1]);
        people.take_posts();
        let vehicle = crate::game::vehicle_words("car", 1500.0);
        // As the mission runs it, from the gauge full and with no more than
        // her sitting there: asked until it has worn off, then the other
        // line for 5 s, then none.
        use crate::disguise::{Disguise, Tick};
        let tick = || Tick {
            enabled: true,
            vehicle: Some(0),
            faction: Some("Vza"),
            scale: Some(Default::default()),
            ..Tick::default()
        };
        let mut d = Disguise::default();
        for _ in 0..110 {
            d.update(tick(), 0.1);
        }
        let mut heard: Vec<(u32, u32)> = Vec::new();
        for _ in 0..500 {
            people.set_disguise(d.holds());
            people.war(&physics, Some(her), 0.1);
            people.take_posts();
            let mut t = tick();
            d.watch(&mut people, &mut t, &vehicle);
            d.update(t, 0.1);
            for p in people.take_posts().iter().filter(|p| p.tag.speaker == 0) {
                match heard.last_mut().filter(|h| h.0 == p.tag.event) {
                    Some(h) => h.1 += 1,
                    None => heard.push((p.tag.event, 1)),
                }
            }
        }
        let [(ask, asked), (worn, told)] = heard[..] else {
            panic!("{heard:x?}");
        };
        assert_eq!((ask, worn), (0x4e1a_2d0d, 0x2e16_accd));
        // 40 s and 5 s, at ten a second.
        assert!(asked.abs_diff(400) <= 2, "{asked}");
        assert!(told.abs_diff(50) <= 2, "{told}");
        people.remark_watched(&seen, SeenThroughDisguise, &vehicle);
        let posts = people.take_posts();
        assert!(posts.iter().all(|p| (p.priority, p.radius) == (1, 50.0)));
        assert!(posts.iter().all(|p| p.tag.who == Some(HER)));
        let lines = |posts: &[LinePost]| -> Vec<(usize, u32, Vec<u32>)> {
            (posts.iter())
                .map(|p| {
                    let ids = p.sets.iter().map(|s| s.lines[0].id).collect();
                    (p.tag.speaker, p.tag.event, ids)
                })
                .collect()
        };
        let asks = vec![0x888, 0x999];
        assert_eq!(
            lines(&posts),
            [(0, 0x4e1a_2d0d, asks.clone()), (1, 0x4e1a_2d0d, asks)]
        );
        people.remark_watched(&seen, SeenUndisguised, &vehicle);
        let posts = people.take_posts();
        assert!(posts.iter().all(|p| (p.priority, p.radius) == (2, 50.0)));
        assert_eq!(
            lines(&posts),
            [(0, 0x2e16_accd, vec![0xbbb]), (1, 0x2e16_accd, vec![0xbbb])]
        );
    }

    // 0x822D8890 / 0x822DE528: a soldier with her in sight calls her out;
    // one who hears it, facing away, counts her as in sight for 0.9 s, and
    // the caller's next call waits for his timer.
    #[test]
    fn a_soldier_who_sees_her_calls_her_out_to_one_facing_away() {
        let physics = ground();
        let mut people = People::default();
        for (k, (x, facing)) in [(0.0, 0.0), (10.0, std::f32::consts::PI)]
            .into_iter()
            .enumerate()
        {
            let post = Brain::Post { facing };
            let mut n = Npc::new(k, &rig(), Vec3::new(x, 1.0, 0.0), facing, post, Some(1));
            n.faction = Some("Vza");
            n.gun = Some(rifle());
            n.soldier = true;
            n.landed = true;
            n.facing = facing;
            n.character.position = Vec3::new(x, 0.0, 0.0);
            people.npcs.push(n);
        }
        people.set_relations([(("Vza", "All"), -80.0)].into_iter().collect());
        let her = Vec3::new(0.0, 1.6, 30.0);
        people.war(&physics, Some(her), 0.25);
        assert_eq!(people.sighting_calls, 1);
        assert!(
            people.npcs[1].senses.told(HER),
            "the one facing away was told"
        );
        people.war(&physics, Some(her), 0.25);
        assert_eq!(people.sighting_calls, 1, "one call a timer's period");
        for _ in 0..4 {
            people.war(&physics, Some(her), 0.25);
        }
        assert!(!people.npcs[1].senses.told(HER), "0.9 s on, it has run out");
    }

    // 0x822DE528: a signal reaches the minds near enough to sense it, not
    // the caller and not those hostile to him (by the hearer's attitude).
    #[test]
    fn a_signal_is_sensed_by_near_friends_not_enemies_or_the_far() {
        let mut people = People::default();
        for (k, (x, side)) in [(0.0, "Vza"), (10.0, "Vza"), (-10.0, "All"), (80.0, "Vza")]
            .into_iter()
            .enumerate()
        {
            let post = Brain::Post { facing: 0.0 };
            let mut n = Npc::new(k, &rig(), Vec3::new(x, 1.0, 0.0), 0.0, post, Some(1));
            n.faction = Some(side);
            n.gun = Some(rifle());
            n.soldier = true;
            n.landed = true;
            n.character.position = Vec3::new(x, 0.0, 0.0);
            people.npcs.push(n);
        }
        let war = [(("Vza", "All"), -80.0), (("All", "Vza"), -80.0)];
        people.set_relations(war.into_iter().collect());
        let at = Vec3::new(0.0, 1.5, 0.0);
        assert_eq!(people.hearers(0, at, SIGHTING_CALL_SCALE), [1]);
    }

    /// A squad of `Vza` soldiers at `xs` along x, with a chatter table of
    /// one line for each of the callout (0x111), its answer (0x222), `Spot`
    /// of a hostile `Merc` (0x333) and its answer about a `Merc` (0x444).
    fn chatty_squad(xs: &[f32]) -> People {
        use m2_assets::chatter::{ChatterLine, ChatterSet, ChatterTable, NO_KEY};
        use m2_engine::chatter_lines::TargetWord;
        let mut people = People::default();
        for (k, &x) in xs.iter().enumerate() {
            let post = Brain::Post { facing: 0.0 };
            let mut n = Npc::new(k, &rig(), Vec3::new(x, 1.0, 0.0), 0.0, post, Some(1));
            n.faction = Some("Vza");
            n.gun = Some(rifle());
            n.soldier = true;
            n.landed = true;
            n.character.position = Vec3::new(x, 0.0, 0.0);
            people.npcs.push(n);
        }
        let line = |id| ChatterLine {
            id,
            weight: 1.0,
            missions: [0; 3],
            flags: 0x19,
            second: 100.0,
        };
        let merc = TargetWord::Merc.hash();
        let me = TargetWord::Myself.hash();
        let tank = TargetWord::Tank.hash();
        let jen = TargetWord::Jen.hash();
        let hostile = m2_assets::name_hash("Hostile");
        let set = |keys: [u32; 6], id| ChatterSet {
            keys,
            lines: vec![line(id)],
        };
        let n = NO_KEY;
        let sets = vec![
            set([0xbf0c_1f5d, n, n, n, n, n], 0x111),
            set([0xdc70_60f2, n, n, n, n, n], 0x222),
            set([0x7962_caf5, merc, n, n, hostile, n], 0x333),
            set([0x5bb1_2a5a, merc, n, n, n, n], 0x444),
            set([0xf443_4ade, me, n, n, n, n], 0x555),
            set([0x8ae3_d3bd, tank, n, n, hostile, n], 0x666),
            set([0xac89_2801, me, jen, n, n, n], 0x777),
        ];
        people
            .chatter
            .insert("Vza", ChatterTable { version: 3, sets });
        people.her_now = Some(Vec3::new(5.0, 0.0, 0.0));
        people.her_word = Some(jen);
        people
    }

    /// The posts since the last call: who, the event, and the one line
    /// each set of it has.
    fn posted(people: &mut People) -> Vec<(usize, u32, Vec<u32>)> {
        people
            .take_posts()
            .into_iter()
            .map(|p| {
                let lines = p.sets.iter().map(|s| s.lines[0].id).collect();
                (p.tag.speaker, p.tag.event, lines)
            })
            .collect()
    }

    // 0x822C53F8 / 0x82253A58 / 0x822DAA18 / 0x822DE528: a closing-in
    // callout is posted with mode 2 at priority 1; once its hold ends, a
    // squadmate in earshot answers (mode 0), one far off does not; the
    // next within timer 9's period draws none.
    #[test]
    fn a_closing_in_callout_is_answered_once_its_hold_ends() {
        let mut people = chatty_squad(&[0.0, 10.0, 80.0]);
        people.npcs[0].closing_in_said = true;
        people.answer_callouts();
        let posts = people.take_posts();
        assert_eq!(posts.len(), 1);
        assert_eq!((posts[0].tag.mode, posts[0].priority), (2, 1));
        assert_eq!(posts[0].sets[0].lines[0].id, 0x111);
        assert!(posted(&mut people).is_empty(), "no answer before it plays");
        people.line_ended(posts[0].tag);
        assert_eq!(posted(&mut people), [(1, 0xdc70_60f2, vec![0x222])]);
        people.line_ended(posts[0].tag);
        assert!(posted(&mut people).is_empty(), "timer 9 holds the answer");
        assert_eq!(people.answers_said, 1);
    }

    // 0x822D2B20 / 0x822DAA18 / 0x822DE528: a soldier on to her who first
    // sees her 20 m off posts `Spot` of a hostile Merc; once it has
    // played, a squadmate answers about her. Out of her hearing (25 m)
    // or not on to her, nothing is posted.
    #[test]
    fn a_first_sighting_of_her_is_spotted_aloud_and_answered() {
        let mut people = chatty_squad(&[0.0, 10.0]);
        people.npcs[0].alert = true;
        people.remark_sightings(&[(0, HER, 20.0)]);
        let posts = people.take_posts();
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].tag.event, 0x7962_caf5);
        assert_eq!(posts[0].radius, 25.0);
        people.line_ended(posts[0].tag);
        assert_eq!(posted(&mut people), [(1, 0x5bb1_2a5a, vec![0x444])]);
        let mut far = chatty_squad(&[0.0, 10.0]);
        far.npcs[0].alert = true;
        far.her_now = Some(Vec3::new(60.0, 0.0, 0.0));
        far.remark_sightings(&[(0, HER, 60.0)]);
        assert!(posted(&mut far).is_empty());
        let mut calm = chatty_squad(&[0.0, 10.0]);
        calm.remark_sightings(&[(0, HER, 20.0)]);
        assert!(posted(&mut calm).is_empty());
    }

    /// Steps the one soldier of `people` for `seconds`, she at `her`, as
    /// play does: his mind, then himself.
    fn watched(people: &mut People, physics: &Physics, her: Vec3, seconds: f32) {
        let dt = 0.05;
        let mut rng = Rng::default();
        for _ in 0..(seconds / dt).round() as usize {
            people.war(physics, Some(her), dt);
            people.npcs[0].update(physics, &mut rng, Some(her), dt);
        }
    }

    /// Far out of anyone's sight and hearing.
    const AWAY: Vec3 = Vec3::new(5000.0, 0.0, 0.0);

    // 0x822DD7C8 / 0x822D5370 / 0x822DDF50: a soldier counts for the
    // combat music while his percept of her is strong, 14.85 s from when
    // he last saw or heard her, whatever he does meanwhile: at his post,
    // on a run the scripts sent him on, on his way to an alarm.
    #[test]
    fn a_soldier_counts_for_the_music_until_his_percept_of_her_fades() {
        let physics = ground();
        for doing in ["post", "route", "alarm"] {
            let mut people = chatty_squad(&[0.0]);
            people.budget.budget = f32::INFINITY;
            let n = &mut people.npcs[0];
            n.ai.hearing = 10.0;
            n.her_audibility = 1.0;
            n.alert = true;
            let far = Vec3::new(0.0, 0.0, 190.0);
            match doing {
                "route" => {
                    n.brain = Brain::Route {
                        route: vec![far],
                        next: 0,
                    }
                }
                "alarm" => {
                    n.alarm = Some(AlarmRun {
                        tower: 1,
                        to: far,
                        score: 1.0,
                    })
                }
                _ => {}
            }
            // On to her as the scripts have him, but he never sensed her.
            watched(&mut people, &physics, AWAY, 1.0);
            assert_eq!(people.aware_of_her(), 0, "{doing}: never sensed her");
            // Behind him, a metre off: heard.
            people.npcs[0].alert = true;
            let beside = people.npcs[0].character.position - Vec3::Z;
            watched(&mut people, &physics, beside, 0.05);
            assert_eq!(people.aware_of_her(), 1, "{doing}: hears her");
            watched(&mut people, &physics, AWAY, 14.5);
            assert_eq!(people.aware_of_her(), 1, "{doing}: 14.5 s on");
            watched(&mut people, &physics, AWAY, 0.5);
            assert_eq!(people.aware_of_her(), 0, "{doing}: 15 s on");
        }
    }

    // Every mind senses whatever its goal (0x822DB5A8): one on a scripted
    // run who sees her counts, deaf to her, and still runs.
    #[test]
    fn a_soldier_on_a_scripted_run_who_sees_her_counts() {
        let physics = ground();
        let mut people = chatty_squad(&[0.0]);
        // Armies at war, as in play: his mind's own looks leave her out
        // while he is alert.
        people.relations.insert(("Vza", "Gur"), -100.0);
        let n = &mut people.npcs[0];
        n.alert = true;
        n.ai.hearing = 0.0;
        n.ai.vision = 60.0;
        n.her_visibility = 1.0;
        n.brain = Brain::Route {
            route: vec![Vec3::new(0.0, 0.0, 190.0)],
            next: 0,
        };
        // He faces +z; she is ahead of him, then behind.
        watched(&mut people, &physics, Vec3::new(0.0, 1.0, 30.0), 0.5);
        assert_eq!(people.aware_of_her(), 1);
        assert!(matches!(people.npcs[0].brain, Brain::Route { .. }));
        watched(&mut people, &physics, Vec3::new(0.0, 1.0, -40.0), 15.0);
        assert_eq!(people.aware_of_her(), 0);
    }

    // A mind senses before its goals are looked at (0x822D9C10 ->
    // 0x822DB5A8): one in a fight with another army's man, she in clear
    // view beyond his hearing, goes on counting; as far as his `Vision`
    // and half as far again, for he is hot (0x822E89B0, the mind's +0x804),
    // but no further, for she is not the one in his slot.
    #[test]
    fn a_soldier_on_to_another_army_who_sees_her_goes_on_counting() {
        let physics = ground();
        let mut people = chatty_squad(&[0.0, 0.5]);
        people.budget.budget = f32::INFINITY;
        people.relations.insert(("Vza", "Gur"), -100.0);
        people.relations.insert(("Gur", "Vza"), -100.0);
        let foe = &mut people.npcs[1];
        foe.faction = Some("Gur");
        foe.soldier = false;
        foe.shooter = 2;
        foe.character.position = Vec3::new(0.0, 0.0, 10.0);
        let n = &mut people.npcs[0];
        n.shooter = 1;
        n.alert = true;
        n.ai.hearing = 0.0;
        n.ai.vision = 60.0;
        n.her_visibility = 1.0;
        // Past his 60 m, within 90.
        let her = Vec3::new(0.0, 1.0, 80.0);
        for k in 0..40 {
            watched(&mut people, &physics, her, 0.5);
            let n = &people.npcs[0];
            assert!(n.foe_at.is_some() && n.alert, "on to the other, {k}");
            assert_eq!(people.aware_of_her(), 1, "{k}");
        }
        watched(&mut people, &physics, Vec3::new(0.0, 1.0, 100.0), 15.0);
        assert!(people.npcs[0].foe_at.is_some());
        assert_eq!(people.aware_of_her(), 0);
    }

    // The percept fades whether its mind is hostile or not (0x822DDF50):
    // one who saw her before his side stood down does not count when it
    // fights her again a minute on, and still does a moment on.
    #[test]
    fn a_soldier_s_percept_of_her_fades_while_his_side_stands_down() {
        let physics = ground();
        for (stands_down, counts) in [(2.0, 1), (60.0, 0)] {
            let mut people = chatty_squad(&[0.0]);
            people.budget.budget = f32::INFINITY;
            people.npcs[0].faction = Some("Chi");
            people.npcs[0].soldier = false;
            people.scripted_pursuit("Chi", None);
            people.npcs[0].senses_her_for_test();
            watched(&mut people, &physics, AWAY, 1.0);
            assert_eq!(people.aware_of_her(), 1);
            people.clear_scripted_pursuit();
            assert!(!people.npcs[0].soldier, "stood down");
            assert_eq!(people.aware_of_her(), 0);
            watched(&mut people, &physics, AWAY, stands_down);
            people.scripted_pursuit("Chi", None);
            assert!(people.npcs[0].soldier, "fights her again");
            assert_eq!(people.aware_of_her(), counts, "{stands_down} s on");
        }
    }

    // 0x822F2AE0 / 0x822D2B20: one a vehicle knocks aside says `Damage`
    // about himself (priority 2); 0x822A39E8 / 0x822F2EC8: the driver she
    // throws out says `Hijack` about himself, she the second object.
    #[test]
    fn the_struck_and_the_hijacked_say_so_about_themselves() {
        let mut people = chatty_squad(&[0.0]);
        people.remark_struck(&[(0, 3)]);
        let posts = people.take_posts();
        assert_eq!(posts.len(), 1);
        assert_eq!((posts[0].tag.event, posts[0].priority), (0xf443_4ade, 2));
        people.say_hijacked(0);
        assert_eq!(posted(&mut people), [(0, 0xac89_2801, vec![0x777])]);
        people.her_word = None;
        people.say_hijacked(0);
        assert!(posted(&mut people).is_empty(), "the set needs her name");
    }

    // 0x822F2F90 / 0x822D2B20: her tank wrecked, a soldier on to her who
    // notices its death says `Destroy` of a hostile tank; a soldier's
    // death is posted once as an object event.
    #[test]
    fn a_noticed_wreck_is_remarked_on() {
        use m2_engine::chatter_lines::TargetWord;
        let mut people = chatty_squad(&[0.0, 3.0]);
        people.npcs[0].alert = true;
        let words = vec![TargetWord::Vehicle.hash(), TargetWord::Tank.hash()];
        people.vehicle_destroyed(Vec3::new(8.0, 0.0, 0.0), words, true, None);
        let e = *people.stimuli.events.last().unwrap();
        assert_eq!(e.kind, m2_engine::stimulus::EventKind::ObjectEvent);
        people.remark_deaths(&[(0, e, 8.0)]);
        assert_eq!(posted(&mut people), [(0, 0x8ae3_d3bd, vec![0x666])]);
        people.npcs[1].alive = false;
        people.post_deaths();
        people.post_deaths();
        assert_eq!(people.deaths.len(), 2);
    }

    #[test]
    fn made_peace_a_soldier_fights_on_until_he_calms_but_war_is_at_once() {
        let physics = ground();
        let mut people = People::default();
        for (k, (z, side)) in [(0.0, "Vza"), (20.0, "All")].into_iter().enumerate() {
            let post = Brain::Post { facing: 0.0 };
            let mut n = Npc::new(k, &rig(), Vec3::new(0.0, 1.0, z), 0.0, post, Some(1));
            n.facing = if z > 0.0 { std::f32::consts::PI } else { 0.0 };
            n.faction = Some(side);
            n.gun = Some(rifle());
            n.landed = true;
            n.soldier = false;
            n.character.position = Vec3::new(0.0, 0.0, z);
            people.npcs.push(n);
        }
        let set = |p: &mut People, r: f32| {
            p.set_relations(
                [(("Vza", "All"), r), (("All", "Vza"), r)]
                    .into_iter()
                    .collect(),
            );
        };
        set(&mut people, -60.0);
        let dt = 0.25;
        people.war(&physics, None, dt);
        assert!(people.npcs[0].foe_at.is_some(), "at war");
        // Peace: he still fights after a minute, has calmed by 95 s
        // (from -60 past -33 at 0.3 a second).
        set(&mut people, 10.0);
        let mut t = 0.0;
        while t < 60.0 {
            people.war(&physics, None, dt);
            t += dt;
        }
        assert!(people.npcs[0].foe_at.is_some(), "still angry at 60 s");
        while t < 95.0 {
            people.war(&physics, None, dt);
            t += dt;
        }
        assert_eq!(people.npcs[0].foe_at, None, "calmed by 95 s");
        // War again: at once.
        set(&mut people, -60.0);
        people.war(&physics, None, dt);
        assert!(people.npcs[0].foe_at.is_some(), "hostile at once");
    }

    // Two of the enemy in sight: an unarmed one at 15 m, a rifleman at
    // 25 m. Both within 30 m, so by distance alone they tie and the nearer
    // (looked at first) is taken; rated by threat, the rifleman is.
    #[test]
    fn a_soldier_goes_for_the_armed_foe_over_a_nearer_unarmed_one() {
        let physics = ground();
        let mut people = People::default();
        for (k, (z, side, armed)) in [
            (0.0, "Vza", true),
            (15.0, "All", false),
            (25.0, "All", true),
        ]
        .into_iter()
        .enumerate()
        {
            let post = Brain::Post { facing: 0.0 };
            let mut n = Npc::new(k, &rig(), Vec3::new(0.0, 1.0, z), 0.0, post, Some(1));
            n.facing = if z > 0.0 { std::f32::consts::PI } else { 0.0 };
            n.faction = Some(side);
            n.gun = armed.then(rifle);
            n.landed = true;
            n.soldier = false;
            n.character.position = Vec3::new(0.0, 0.0, z);
            people.npcs.push(n);
        }
        people.set_relations([(("Vza", "All"), -80.0)].into_iter().collect());
        people.war(&physics, None, 0.25);
        let foe = people.npcs[0].foe_at.expect("he goes for one");
        assert!(foe.z > 20.0, "the rifleman, not the unarmed one: {foe}");
    }

    // ChiCon001's prisoner, placed with a `Visibility` of 0: the guards 15 m
    // off leave him be, at war with his army or not.
    #[test]
    fn guards_never_go_for_a_prisoner_no_one_sees() {
        let physics = ground();
        for (visibility, gone_for) in [(90.0, true), (0.0, false)] {
            let mut people = People::default();
            for (k, (z, side)) in [(0.0, "All"), (15.0, "Chi")].into_iter().enumerate() {
                let post = Brain::Post { facing: 0.0 };
                let mut n = Npc::new(k, &rig(), Vec3::new(0.0, 1.0, z), 0.0, post, Some(1));
                n.faction = Some(side);
                n.gun = (k == 0).then(rifle);
                n.landed = true;
                n.soldier = false;
                n.character.position = Vec3::new(0.0, 0.0, z);
                people.npcs.push(n);
            }
            people.npcs[1].ai.visibility = visibility;
            people.set_relations([(("All", "Chi"), -80.0)].into_iter().collect());
            for _ in 0..40 {
                people.war(&physics, None, 0.25);
                assert!(gone_for || people.npcs[0].foe_at.is_none());
            }
            assert_eq!(people.npcs[0].foe_at.is_some(), gone_for, "{visibility}");
        }
    }

    /// OilCon002: the scripts set the Venezuelans at 0 to the hostage, who
    /// is of an army they fight. They leave that one be, and still go for
    /// the next of that army; set at -100, they go for them too.
    #[test]
    fn one_set_at_peace_by_the_scripts_is_left_be() {
        let physics = ground();
        let mut people = People::default();
        for (k, z) in [0.0, 15.0, 30.0].into_iter().enumerate() {
            let post = Brain::Post { facing: 0.0 };
            let mut n = Npc::new(k, &rig(), Vec3::new(0.0, 1.0, z), 0.0, post, Some(1));
            n.faction = Some(if k == 0 { "Vza" } else { "Oil" });
            n.gun = (k == 0).then(rifle);
            n.spawn = Some(100 + k as u32);
            n.landed = true;
            n.soldier = false;
            n.character.position = Vec3::new(if k == 2 { 3.0 } else { 0.0 }, 0.0, z);
            people.npcs.push(n);
        }
        people.set_relations([(("Vza", "Oil"), -80.0)].into_iter().collect());
        let set = |r: f32| HashMap::from([((Regards::Army("Vza"), Regards::One(101)), r)]);
        let settle = |p: &mut People| {
            for _ in 0..40 {
                p.war(&physics, None, 0.25);
            }
            p.npcs[0].slot.who
        };
        let (hostage, soldier) = (people.npcs[1].shooter, people.npcs[2].shooter);
        assert_eq!(settle(&mut people), Some(hostage), "the nearest");
        people.set_own_relations(set(0.0));
        assert!(!people.enemies(0, 1) && people.enemies(0, 2));
        assert_eq!(settle(&mut people), Some(soldier));
        let foes = people.foes_of("Vza", Vec3::ZERO);
        assert_eq!(foes.iter().map(|f| f.0).collect::<Vec<_>>(), [soldier]);
        people.set_own_relations(set(-100.0));
        assert!(people.enemies(0, 1));
    }

    // OilCon002's kidnappers: Oil is told to leave the van's driver be, so
    // the van he drives is let alone too, and the next one isn't.
    #[test]
    fn a_vehicle_is_judged_by_its_driver() {
        let physics = ground();
        let mut people = People::default();
        let post = Brain::Post { facing: 0.0 };
        let mut n = Npc::new(0, &rig(), Vec3::Y, 0.0, post, Some(1));
        n.faction = Some("Oil");
        n.gun = Some(rifle());
        n.landed = true;
        n.soldier = false;
        people.npcs.push(n);
        people.set_relations([(("Oil", "Vza"), -80.0)].into_iter().collect());
        let van = |driver: u32, z: f32| VehicleSubject {
            faction: "Vza",
            judged_by: Some(driver),
            at: Vec3::new(0.0, 1.0, z),
            visibility: 200.0,
            armour: 2,
            threat: m2_engine::ai_target::VEHICLE_THREAT,
            priority: false,
            vehicle: None,
            hint: VEHICLE_HINT,
            speed: 0.0,
            row: None,
        };
        people.vehicle_subjects = vec![van(7, 30.0), van(8, 60.0)];
        let settle = |p: &mut People| {
            for _ in 0..40 {
                p.war(&physics, None, 0.25);
            }
            p.npcs[0].slot.who
        };
        assert_eq!(settle(&mut people), Some(VEHICLES), "the nearest");
        let spared = (Regards::Army("Oil"), Regards::One(7));
        people.set_own_relations(HashMap::from([(spared, 0.0)]));
        assert_eq!(settle(&mut people), Some(VEHICLES + 1));
        let foes = people.foes_of("Oil", Vec3::ZERO);
        assert_eq!(foes.iter().map(|f| f.0).collect::<Vec<_>>(), [VEHICLES + 1]);
    }

    #[test]
    fn soldiers_see_an_armys_vehicle_from_as_far_as_its_visibility() {
        let physics = ground();
        let mut people = People::default();
        let post = Brain::Post { facing: 0.0 };
        let mut n = Npc::new(0, &rig(), Vec3::Y, 0.0, post, Some(1));
        n.faction = Some("Vza");
        n.gun = Some(rifle());
        n.landed = true;
        n.soldier = false;
        people.npcs.push(n);
        people.set_relations([(("Vza", "All"), -80.0)].into_iter().collect());
        let truck = |z: f32, visibility: f32| VehicleSubject {
            faction: "All",
            judged_by: None,
            at: Vec3::new(0.0, 1.0, z),
            visibility,
            armour: 2,
            threat: m2_engine::ai_target::VEHICLE_THREAT,
            priority: false,
            vehicle: None,
            hint: VEHICLE_HINT,
            speed: 0.0,
            row: None,
        };
        people.vehicle_subjects = vec![truck(150.0, 100.0)];
        people.war(&physics, None, 0.25);
        assert_eq!(people.npcs[0].foe_at, None, "out of its reach");
        // Standing still, it is looked at again 8 s on (its lane, 3).
        people.vehicle_subjects = vec![truck(150.0, 200.0)];
        for _ in 0..32 {
            people.war(&physics, None, 0.25);
        }
        assert_eq!(people.npcs[0].foe_at, None, "not looked at again yet");
        people.war(&physics, None, 0.25);
        assert!(people.npcs[0].foe_at.is_some());
        assert_eq!(people.npcs[0].foe_armour, Some(2));
    }

    // A rifleman of the enemy at 40 m and one of their trucks at 120 m:
    // by threat the rifleman is the one to go for, until the scripts make
    // the truck a priority target (worth 9.8: the most a score comes to).
    #[test]
    fn a_soldier_goes_for_a_priority_target_over_a_nearer_rifleman() {
        let physics = ground();
        let pick = |priority: bool| {
            let mut people = People::default();
            for (k, (z, side)) in [(0.0, "Vza"), (40.0, "All")].into_iter().enumerate() {
                let post = Brain::Post { facing: 0.0 };
                let mut n = Npc::new(k, &rig(), Vec3::new(0.0, 1.0, z), 0.0, post, Some(1));
                n.facing = if z > 0.0 { std::f32::consts::PI } else { 0.0 };
                n.faction = Some(side);
                n.gun = Some(rifle());
                n.landed = true;
                n.soldier = false;
                n.character.position = Vec3::new(0.0, 0.0, z);
                people.npcs.push(n);
            }
            people.set_relations([(("Vza", "All"), -80.0)].into_iter().collect());
            people.vehicle_subjects = vec![VehicleSubject {
                faction: "All",
                judged_by: None,
                at: Vec3::new(0.0, 1.0, 120.0),
                visibility: 300.0,
                armour: 2,
                threat: m2_engine::ai_target::VEHICLE_THREAT,
                priority,
                vehicle: None,
                hint: VEHICLE_HINT,
                speed: 0.0,
                row: None,
            }];
            people.war(&physics, None, 0.25);
            people.npcs[0].foe_at.expect("he goes for one").z
        };
        assert!(pick(false) < 60.0, "the rifleman by threat");
        assert!(pick(true) > 100.0, "the priority target");
    }

    // A soldier sees a tank nose-on: his sight line ends at its middle, and
    // the 360 leaves the subject's own body out of the line check
    // (0x822E8DF8 puts its object in the request), so its hull 3 m out
    // does not hide it.
    // 0x822DB5A8: every mind looks about, armed or not; a civilian with
    // no gun keeps a record of her in sight, with no war on.
    #[test]
    fn an_unarmed_civilian_perceives_her_too() {
        let physics = ground();
        let mut people = People::default();
        let post = Brain::Post { facing: 0.0 };
        let mut n = Npc::new(0, &rig(), Vec3::new(0.0, 1.0, 0.0), 0.0, post, None);
        n.landed = true;
        n.soldier = false;
        n.her_visibility = 100.0;
        people.npcs.push(n);
        assert!(people.relations.is_empty());
        for _ in 0..8 {
            people.war(&physics, Some(Vec3::new(0.0, 1.5, 15.0)), 0.25);
        }
        let r = people.npcs[0].senses.get(HER).expect("a record of her");
        assert!(r.sight > 0.0, "{r:?}");
    }

    // 0x8242E7A0 / 0x822E89B0: her horn is a world object every mind
    // within its 30 m (times their Hearing) keeps a record of.
    // stimuli.md's measurement: four soldiers 25 m around a crash or a
    // round's impact (north, east, south, west, all facing the same way):
    // how many notice it. Before the store, none could (no path made
    // event stimuli). Her, still or running 15 m behind one: whether he
    // hears her, by the default `StimulusModifier` on the schema's
    // `Audibility` of 40 (the hero's own is read from the data in game).
    /// What a soldier is doing, for ai-minds.md's measurement: his top
    /// goal and its priority, and his alert, target and flight.
    fn doing(n: &Npc) -> String {
        let goal = n.goals.top().map_or("-".to_owned(), |g| {
            format!("{} {:.2}", g.kind.name(), g.priority)
        });
        format!(
            "goal {goal}; alert {} target {} fleeing {}",
            n.alert,
            n.slot.who.map_or("-".to_owned(), |w| if w == HER {
                "her".into()
            } else {
                format!("{w:x}")
            }),
            n.flee.is_some()
        )
    }

    // ai-minds.md's measurement (checklist 10): a soldier's top goal each
    // second with a pistol shot at 10 m and at 30 m, a car driven at him
    // at 15 m/s, and her driving off from 20 m. Printed for the PR; the
    // asserts pin what the goal list must do.
    // The chase acted on: she drives off from 20 m with an empty jeep
    // 10 m from the soldier on to her. He takes `drive` (9.6), plans run,
    // stop, board, pursue, runs to its entrance and boards it; with the
    // jeep gone from the usable list his plan's abort test ends it.
    // His chase plan is built from his own state (0x822E97F0) toward the
    // controls, with run, stop and board forced (0x822EB0E0): even when
    // he is already stopped, he plans the stop (before: run and board,
    // from a hand-made state).
    #[test]
    fn a_soldier_plans_run_stop_board_from_his_own_state() {
        let post = Brain::Post { facing: 0.0 };
        let n = Npc::new(0, &rig(), Vec3::ZERO, 0.0, post, Some(1));
        let now = m2_engine::ai_plan::world_state(&n.plan_person());
        let goal = m2_engine::ai_plan::Request::Board.goal();
        let (steps, _) = m2_engine::ai_plan::plan_for(now, goal, &[]).unwrap();
        let names: Vec<_> = steps.iter().map(|t| t.name).collect();
        assert_eq!(names, ["HumanRun", "HumanStop", "HumanBoard"]);
        // As [`Npc::run_plan`] logs it (the game check's pass line).
        assert_eq!(names.join(" > "), "HumanRun > HumanStop > HumanBoard");
    }

    #[test]
    fn a_soldier_runs_to_a_vehicle_and_boards_it_to_chase_her() {
        let physics = ground();
        let mut people = People::default();
        let mut n = Npc::new(
            0,
            &rig(),
            Vec3::new(0.0, 1.0, 0.0),
            0.0,
            Brain::Post { facing: 0.0 },
            Some(1),
        );
        n.faction = Some("Vza");
        n.gun = Some(rifle());
        n.landed = true;
        n.spawn = Some(42);
        people.npcs.push(n);
        people.set_relations([(("Vza", "All"), -80.0)].into_iter().collect());
        people.her_arms = Some(Arms::Vehicle {
            threat: 1.0,
            priority: false,
        });
        people.her_driving = Some(VEHICLES + 9);
        let jeep = UsableVehicle {
            index: 3,
            at: Vec3::new(10.0, 1.0, 0.0),
            entrance: Vec3::new(8.0, 1.0, 0.0),
        };
        people.usable_vehicles = vec![jeep];
        let mut boarded_at = None;
        let mut first_goal = None;
        for t in 0..200 {
            let her = Vec3::new(0.0, 1.0, -20.0 - t as f32 * 0.1);
            people.npcs[0].alert = true;
            people.war(&physics, Some(her), 0.1);
            if first_goal.is_none() {
                first_goal = people.npcs[0].goals.top().map(|g| (g.kind, g.priority));
            }
            // His legs: toward where his brain wants him (the test moves
            // him as `update` would, at run speed).
            if let Some((_, to)) = people.npcs[0].board_to {
                let n = &mut people.npcs[0];
                let off = (to - n.character.position).with_y(0.0);
                let step = off.normalize_or_zero() * 5.0;
                n.character.velocity = if off.length() > 0.5 { step } else { Vec3::ZERO };
                n.character.position += n.character.velocity * 0.1;
            } else {
                people.npcs[0].character.velocity = Vec3::ZERO;
            }
            if !people.boarded.is_empty() {
                boarded_at = Some(t as f32 * 0.1);
                break;
            }
        }
        eprintln!(
            "measure: she drives off from 20 m, a jeep 10 m off: goal {:?}, boarded after {:?} s",
            first_goal, boarded_at
        );
        assert_eq!(
            first_goal.map(|g| g.0),
            Some(m2_engine::ai_goals::GoalKind::Drive)
        );
        assert_eq!(people.boarded, vec![(Some(42), 3, Some("Vza"))]);
        assert!(boarded_at.is_some_and(|s| s < 4.0), "{boarded_at:?}");
    }

    // A guard at ease facing north hears something to his east: his
    // danger sector there turns him to face it (a `face` goal, 0.4), which
    // ends once he faces it; an alert one is not turned.
    #[test]
    fn a_guard_at_ease_turns_to_face_what_happened() {
        use m2_engine::ai_goals::GoalKind;
        let at = Vec3::new(0.0, 1.0, 0.0);
        let mut n = Npc::new(0, &rig(), at, 0.0, Brain::Post { facing: 0.0 }, Some(1));
        n.danger
            .note(Vec3::new(20.0, 0.0, 0.0), m2_engine::danger::NOTE);
        n.look_at_danger(at, false, 0.1);
        let g = *n.goals.acting().unwrap();
        assert_eq!((g.kind, g.priority), (GoalKind::Face, 0.4));
        assert_eq!(g.position, Some(at + Vec3::new(1000.0, 0.0, 0.0)));
        let turn = n.scan_facing(at).unwrap();
        assert!((turn - std::f32::consts::FRAC_PI_2).abs() < 1e-4, "{turn}");
        n.facing = turn;
        n.look_at_danger(at, false, 0.1);
        assert!(n.goals.list.iter().all(|g| g.kind != GoalKind::Face));
        // Alert, he is not turned.
        let mut n = Npc::new(0, &rig(), at, 0.0, Brain::Post { facing: 0.0 }, Some(1));
        n.alert = true;
        n.danger
            .note(Vec3::new(20.0, 0.0, 0.0), m2_engine::danger::NOTE);
        n.look_at_danger(at, false, 0.1);
        assert!(n.goals.acting().is_none());
    }

    #[test]
    fn measure_soldiers_top_goals() {
        let physics = ground();
        let soldier = || {
            let mut people = People::default();
            let mut n = Npc::new(
                0,
                &rig(),
                Vec3::new(0.0, 1.0, 0.0),
                0.0,
                Brain::Post { facing: 0.0 },
                Some(1),
            );
            n.faction = Some("Vza");
            n.gun = Some(rifle());
            n.landed = true;
            people.npcs.push(n);
            people.set_relations([(("Vza", "All"), -80.0)].into_iter().collect());
            people
        };
        let mut tops = Vec::new();
        for d in [10.0f32, 30.0] {
            let mut people = soldier();
            people.stimuli.shot(Vec3::new(d, 1.6, 0.0), None, 99, None);
            for t in 0..30 {
                people.war(&physics, None, 0.1);
                people.stimuli.age(0.1);
                if t % 10 == 9 {
                    let line = doing(&people.npcs[0]);
                    eprintln!("measure: shot at {d} m, {} s: {line}", t / 10 + 1);
                    tops.push((d, line));
                }
            }
        }
        // A car at 15 m/s, from 45 m, straight at him.
        let mut people = soldier();
        let mut car_goals = Vec::new();
        for t in 0..30 {
            let at = Vec3::new(0.0, 1.0, 45.0 - 15.0 * 0.1 * t as f32);
            let car = (
                Mat4::from_translation(at),
                Vec3::new(0.0, 0.0, -15.0),
                (Vec3::new(-1.0, -0.5, -2.0), Vec3::new(1.0, 1.0, 2.0)),
                1500.0,
            );
            people.vehicles_near(&[car]);
            people.traffic(&[car], None);
            people.war(&physics, None, 0.1);
            if t % 10 == 9 || t == 25 {
                let line = doing(&people.npcs[0]);
                eprintln!(
                    "measure: car at 15 m/s, {:.1} s ({:.0} m off): {line}",
                    (t + 1) as f32 * 0.1,
                    at.z
                );
                car_goals.push(line);
            }
        }
        // Her driving off from 20 m at 10 m/s.
        let mut people = soldier();
        people.her_arms = Some(Arms::Vehicle {
            threat: 1.0,
            priority: false,
        });
        people.her_driving = Some(7);
        let mut chase = Vec::new();
        for t in 0..30 {
            let her = Vec3::new(0.0, 1.0, -20.0 - t as f32);
            people.npcs[0].alert = true;
            people.war(&physics, Some(her), 0.1);
            if t % 10 == 9 {
                let line = doing(&people.npcs[0]);
                eprintln!(
                    "measure: she drives off from 20 m, {} s: {line}",
                    t / 10 + 1
                );
                chase.push(line);
            }
        }
        assert!(tops[0].1.contains("aimedscan"), "{:?}", tops[0]);
        assert!(
            car_goals.iter().any(|l| l.contains("react")),
            "{car_goals:?}"
        );
        assert!(
            chase
                .iter()
                .any(|l| l.contains("enter") || l.contains("drive")),
            "{chase:?}"
        );
    }

    #[test]
    fn soldiers_notice_crashes_and_impacts_25_m_away() {
        use m2_engine::stimulus::EventKind;
        let physics = ground();
        let notices = |post: &dyn Fn(&mut People)| {
            let mut people = People::default();
            for (x, z) in [(0.0, 25.0), (25.0, 0.0), (0.0, -25.0), (-25.0, 0.0)] {
                let mut n = Npc::new(
                    0,
                    &rig(),
                    Vec3::new(x, 1.0, z),
                    0.0,
                    Brain::Post { facing: 0.0 },
                    Some(1),
                );
                n.faction = Some("Vza");
                n.gun = Some(rifle());
                n.landed = true;
                people.npcs.push(n);
            }
            people.set_relations([(("Vza", "All"), -80.0)].into_iter().collect());
            post(&mut people);
            for _ in 0..4 {
                people.war(&physics, None, 0.1);
                people.stimuli.age(0.1);
            }
            people.noticed.clone()
        };
        let none = notices(&|_| {});
        assert!(none.is_empty());
        let size = m2_engine::durability::crash_size(1_500.0, 0.0, 10.0);
        let crash = notices(&|p| {
            p.stimuli
                .crash(Vec3::Y, size, m2_engine::stimulus::CRASH_DIAGONAL, None);
        });
        let impact = notices(&|p| {
            p.stimuli.impact(Vec3::Y, None);
        });
        let crashes = crash.get(&EventKind::Crash).copied().unwrap_or(0);
        let impacts = impact.get(&EventKind::Impact).copied().unwrap_or(0);
        eprintln!(
            "measure: crash (size {size:.1}, heard from {:.0} m) at 25 m: {crashes} of 4 notice; impact at 25 m: {impacts} of 4",
            m2_engine::stimulus::crash_radii(size, m2_engine::stimulus::CRASH_DIAGONAL).0
        );
        assert_eq!(crashes, 4, "a car crash is heard from 50 m");
        assert_eq!(impacts, 4, "an impact is heard from 30 m");
        // Her, 15 m behind a soldier.
        let m = m2_engine::ai::StimulusModifier::default();
        let hears = |motion| {
            let mut n = Npc::new(
                0,
                &rig(),
                Vec3::ZERO,
                0.0,
                Brain::Post { facing: 0.0 },
                Some(1),
            );
            n.her_audibility = 40.0 * m.audibility(motion, false);
            n.hears(Vec3::new(0.0, 0.0, -15.0))
        };
        let (still, running) = (
            hears(m2_engine::ai::Motion::Still),
            hears(m2_engine::ai::Motion::Fast),
        );
        eprintln!("measure: her at 15 m behind: still heard {still}, running heard {running}");
        assert!(!still && running);
        // Hidden by her disguise, both radii are 0.
        assert_eq!(
            m2_engine::stimulus::hidden_radii(true, 60.0, 80.0),
            (0.0, 0.0)
        );
    }

    #[test]
    fn her_horn_is_heard_within_its_reach() {
        let physics = ground();
        let heard = |d: f32| {
            let mut people = People::default();
            let post = Brain::Post { facing: 0.0 };
            let mut n = Npc::new(0, &rig(), Vec3::new(0.0, 1.0, 0.0), 0.0, post, Some(1));
            n.faction = Some("Vza");
            n.gun = Some(rifle());
            n.landed = true;
            people.npcs.push(n);
            people.set_relations([(("Vza", "All"), -80.0)].into_iter().collect());
            // Behind him, so out of sight: heard or not.
            people.horn = Some(Vec3::new(0.0, 1.0, -d));
            for _ in 0..4 {
                people.war(&physics, None, 0.25);
            }
            people.npcs[0]
                .senses
                .get(HORN)
                .is_some_and(|r| r.hearing > 0.0)
        };
        assert!(heard(20.0), "within 30 m");
        assert!(!heard(45.0), "beyond 30 m and out of sight");
    }

    #[test]
    fn a_soldier_sees_a_tank_nose_on() {
        let mut physics = ground();
        let spec = tank(m2_engine::tuning::VehicleTuning::default());
        let id = physics.add_vehicle(&spec, Vec3::new(0.0, 0.1, 40.0), 0.0);
        physics.step(1.0 / 60.0);
        let at = physics
            .vehicle_transform(id)
            .unwrap()
            .transform_point3(Vec3::Y);
        let mut people = People::default();
        let post = Brain::Post { facing: 0.0 };
        let mut n = Npc::new(0, &rig(), Vec3::new(0.0, 1.0, 0.0), 0.0, post, Some(1));
        n.faction = Some("Vza");
        n.gun = Some(rifle());
        n.landed = true;
        n.soldier = false;
        people.npcs.push(n);
        people.set_relations([(("Vza", "All"), -80.0)].into_iter().collect());
        people.vehicle_subjects = vec![VehicleSubject {
            faction: "All",
            judged_by: None,
            at,
            visibility: 300.0,
            armour: 2,
            threat: m2_engine::ai_target::VEHICLE_THREAT,
            priority: false,
            vehicle: Some(id),
            hint: VEHICLE_HINT,
            speed: 0.0,
            row: None,
        }];
        people.war(&physics, None, 0.25);
        assert_eq!(
            people.npcs[0].slot.who,
            Some(VEHICLES),
            "he goes for the tank"
        );
    }

    // More foes nearer than the few he looks over must not hide a priority
    // target from him.
    #[test]
    fn a_priority_target_behind_many_nearer_foes_is_still_looked_over() {
        let physics = ground();
        let mut people = People::default();
        // Not on the wall clock: on a loaded machine his turn could wait.
        people.budget.budget = f32::INFINITY;
        for (k, z) in [0.0, 30.0, 34.0, 38.0, 42.0, 46.0, 50.0]
            .into_iter()
            .enumerate()
        {
            let post = Brain::Post { facing: 0.0 };
            let mut n = Npc::new(k, &rig(), Vec3::new(0.0, 1.0, z), 0.0, post, Some(1));
            n.facing = if z > 0.0 { std::f32::consts::PI } else { 0.0 };
            n.faction = Some(if z > 0.0 { "All" } else { "Vza" });
            n.gun = Some(rifle());
            n.landed = true;
            n.soldier = false;
            n.character.position = Vec3::new(0.0, 0.0, z);
            people.npcs.push(n);
        }
        assert!(
            people.npcs.len() - 1 > FOE_LOOKS,
            "more foes than he looks over"
        );
        people.set_relations([(("Vza", "All"), -80.0)].into_iter().collect());
        people.vehicle_subjects = vec![VehicleSubject {
            faction: "All",
            judged_by: None,
            at: Vec3::new(0.0, 1.0, 120.0),
            visibility: 300.0,
            armour: 2,
            threat: m2_engine::ai_target::VEHICLE_THREAT,
            priority: true,
            vehicle: None,
            hint: VEHICLE_HINT,
            speed: 0.0,
            row: None,
        }];
        people.war(&physics, None, 0.25);
        let z = people.npcs[0].foe_at.expect("he goes for one").z;
        assert!(z > 100.0, "the priority target, not a rifleman at {z} m");
    }

    #[test]
    fn soldiers_see_her_in_front_and_chase_where_she_was() {
        let physics = ground();
        let mut rng = Rng::default();
        let dt = 1.0 / 60.0;
        let post = || Brain::Post { facing: 0.0 };
        let mut soldier = Npc::new(0, &rig(), Vec3::new(0.0, 1.0, 0.0), 0.0, post(), Some(1));
        soldier.update(&physics, &mut rng, None, dt);
        // Behind him (he faces +z, 180 degrees of view): unseen.
        for _ in 0..60 {
            soldier.update(&physics, &mut rng, Some(Vec3::new(0.0, 1.2, -20.0)), dt);
        }
        assert!(!soldier.alert, "out of his view");
        // In front, 40 m off: seen at his next look, and he turns on her.
        for _ in 0..15 {
            soldier.update(&physics, &mut rng, Some(Vec3::new(5.0, 1.2, 40.0)), dt);
        }
        assert!(soldier.alert, "seen in front");
        // A pacifist never does.
        let mut calm = Npc::new(0, &rig(), Vec3::new(0.0, 1.0, 0.0), 0.0, post(), Some(2));
        calm.ai.flags.pacifist = true;
        calm.update(&physics, &mut rng, None, dt);
        for _ in 0..30 {
            calm.update(&physics, &mut rng, Some(Vec3::new(0.0, 1.2, 10.0)), dt);
        }
        assert!(!calm.alert);
        // Gone past his sight: the combat mover holds him 2 s without a
        // shot (0x822C53F8), then he runs (at his PursueSpeed) to where he
        // last saw her, and doesn't fire.
        let far = Some(Vec3::new(0.0, 1.2, 90.0));
        soldier.fires = false;
        let mut shots = 0;
        let held = soldier.character.position;
        for _ in 0..115 {
            soldier.update(&physics, &mut rng, far, dt);
            shots += usize::from(std::mem::take(&mut soldier.fires));
        }
        assert_eq!(
            soldier.mover.map(|m| m.state()),
            Some(MoverState::Stand),
            "fighting standing"
        );
        assert!(
            (soldier.character.position - held).with_y(0.0).length() < 0.2,
            "held before closing in"
        );
        for _ in 0..10 {
            soldier.update(&physics, &mut rng, far, dt);
        }
        let start = soldier.character.position;
        for _ in 0..60 {
            soldier.update(&physics, &mut rng, far, dt);
            shots += usize::from(std::mem::take(&mut soldier.fires));
        }
        let gone = soldier.character.position.z - start.z;
        // At the pace his PursueSpeed picks from his template's (the
        // program's default run, 5 m/s), built up at 7.5 m/s²: 3.3 m in
        // the second.
        let m = soldier.motion;
        let ask = soldier.ai.pursue_speed;
        let (_, pace) = m2_engine::on_foot::pace(&m, ask, false, 1.0, false);
        let ramp = pace / m2_engine::on_foot::MOVE_ACCEL;
        let expect = pace * ramp * 0.5 + pace * (1.0 - ramp).max(0.0);
        assert!((gone - expect).abs() < expect * 0.25, "{gone} vs {expect}");
        assert_eq!(shots, 0, "out of firing range");
    }

    #[test]
    fn a_soldier_throws_a_grenade_only_with_a_shot() {
        // The combat mover's gate (0x822C6B78): he has a shot, her 10 to
        // 40 m off, his wait and the shared pause out; then 15 to 25 s off.
        let physics = ground();
        let mut rng = Rng::default();
        let dt = 1.0 / 60.0;
        let at = Vec3::new(0.0, 1.2, 15.0);
        let her = Some(at);
        let soldier = |id, no_grenades: bool, rng: &mut Rng| {
            let post = Brain::Post { facing: 0.0 };
            let mut n = Npc::new(0, &rig(), Vec3::new(0.0, 1.0, 0.0), 0.0, post, Some(id));
            n.ai.pursue_speed = 0.0;
            n.ai.combat_speed = 0.0;
            n.gun = Some(rifle());
            n.ai.flags.no_grenades = no_grenades;
            n.update(&physics, rng, None, dt);
            n
        };
        let throws = |n: &mut Npc, world: &Physics, at: Option<Vec3>, rng: &mut Rng| {
            let mut thrown = Vec::new();
            for _ in 0..60 * 8 {
                n.update(world, rng, at, dt);
                thrown.extend(n.throws.take());
            }
            thrown
        };
        let mut n = soldier(1, false, &mut rng);
        let thrown = throws(&mut n, &physics, her, &mut rng);
        assert_eq!(thrown.len(), 1, "one, then he waits 15 to 25 s");
        assert!(thrown[0].distance(at) < 0.1);
        // NoGrenades: none.
        let mut held = soldier(2, true, &mut rng);
        assert!(throws(&mut held, &physics, her, &mut rng).is_empty());
        // Beyond 40 m: none.
        let mut far = soldier(3, false, &mut rng);
        let off = Some(Vec3::new(0.0, 1.2, 45.0));
        assert!(throws(&mut far, &physics, off, &mut rng).is_empty());
        // Hidden behind a wall after he saw her: no shot, none.
        let mut wall = ground();
        let shape = CollisionShape::mesh(
            &[
                Vec3::new(-5.0, 0.0, 12.0),
                Vec3::new(5.0, 0.0, 12.0),
                Vec3::new(5.0, 4.0, 12.0),
                Vec3::new(-5.0, 4.0, 12.0),
            ],
            &[[0, 1, 2], [0, 2, 3], [0, 2, 1], [0, 3, 2]],
        )
        .unwrap();
        wall.add_static(StaticKey::Cell(2), &shape, Vec3::ZERO, Quat::IDENTITY);
        wall.step(dt);
        let mut hid = soldier(4, false, &mut rng);
        for _ in 0..30 {
            hid.update(&physics, &mut rng, her, dt);
        }
        assert!(hid.alert);
        // Once out of his sight (half a second on), no throw.
        for _ in 0..30 {
            hid.update(&wall, &mut rng, her, dt);
            hid.throws = None;
        }
        assert!(throws(&mut hid, &wall, her, &mut rng).is_empty());
    }

    // One pause for all soldiers (0x83134260): the one whose throw starts
    // shuts the gate (0x822C6B78) for those whose turn comes after his in
    // the same frame, and for one who has just come in. ChiCon003's bot was
    // killed by four grenades thrown in one frame (night of 2026-12-28).
    #[test]
    fn a_squad_throws_its_grenades_one_at_a_time() {
        let mut physics = ground();
        let dt = 1.0 / 60.0;
        let her = Some(Vec3::new(0.0, 1.2, 15.0));
        let squad = || {
            let mut people = People::default();
            for k in 0..4 {
                let at = Vec3::new(k as f32 * 3.0 - 4.5, 1.0, 0.0);
                let post = Brain::Post { facing: 0.0 };
                let mut n = Npc::new(0, &rig(), at, 0.0, post, Some(k + 1));
                n.ai.pursue_speed = 0.0;
                n.ai.combat_speed = 0.0;
                n.gun = Some(rifle());
                n.soldier = true;
                n.alert = true;
                people.npcs.push(n);
            }
            people
        };
        // How many throw in each frame of `seconds`.
        let mut throws = |people: &mut People, seconds: usize| -> Vec<usize> {
            (0..60 * seconds)
                .map(|_| {
                    people.update(&mut physics, &[], Vec3::ZERO, her, dt);
                    let thrown = people.npcs.iter_mut().filter_map(|n| n.throws.take());
                    thrown.count()
                })
                .collect()
        };
        let mut people = squad();
        let each = throws(&mut people, 60);
        assert!(each.iter().sum::<usize>() >= 2, "they do throw");
        assert_eq!(each.iter().max(), Some(&1), "never two in one frame");
        // Four who come in while the pause runs wait for it as well.
        let mut fresh = squad();
        fresh.grenade_pause = 5.0;
        assert_eq!(throws(&mut fresh, 4).iter().sum::<usize>(), 0);
        assert!(throws(&mut fresh, 4).iter().sum::<usize>() >= 1);
    }

    #[test]
    fn the_side_steps_play_the_clips_the_tables_give_their_actions() {
        // `Upright` `SidestepLeft` / `SidestepRight`: the rig keeps their
        // clips by the action's hash (`Rig::for_character`).
        // A clip the rig doesn't have is no slot.
        let mut r = rig();
        let mut theirs = (*r.theirs).clone();
        theirs.insert(
            FightClips::action_key("Upright", "SidestepLeft"),
            0x1234_5678,
        );
        r.theirs = std::sync::Arc::new(theirs);
        assert_eq!(FightClips::find(&r).side_steps, [None, None]);
        assert_ne!(
            FightClips::action_key("Crouched", "Idle"),
            FightClips::action_key("Prone", "Idle")
        );
        // The Crouched locomotion node's handles, by their names' hashes.
        assert_eq!(
            FightClips::CROUCH_HANDLES[0],
            m2_assets::name_hash("Crouch_Idle")
        );
        assert_eq!(
            FightClips::CROUCH_HANDLES[1],
            m2_assets::name_hash("Crouch_Walk_Forward")
        );
        assert_eq!(FightClips::find(&rig()).crouch, [None; 3]);
        assert_eq!(
            m2_engine::ai_mover::Side::Left.action(),
            FightClips::SIDESTEP_LEFT
        );
        assert_eq!(
            m2_engine::ai_mover::Side::Right.action(),
            FightClips::SIDESTEP_RIGHT
        );
        assert_eq!(
            m2_assets::name_hash("SidestepLeft"),
            FightClips::SIDESTEP_LEFT
        );
        assert_eq!(
            m2_assets::name_hash("SidestepRight"),
            FightClips::SIDESTEP_RIGHT
        );
    }

    #[test]
    fn a_soldier_who_only_heard_her_investigates_then_calms_down() {
        // `HumanInvestigate` (0x822B49C8): turn, look about after 2 s,
        // walk to the noise 2 s later for at most 10 s, done.
        let mut wall = ground();
        let shape = CollisionShape::mesh(
            &[
                Vec3::new(-5.0, 0.0, -12.0),
                Vec3::new(5.0, 0.0, -12.0),
                Vec3::new(5.0, 4.0, -12.0),
                Vec3::new(-5.0, 4.0, -12.0),
            ],
            &[[0, 1, 2], [0, 2, 3], [0, 2, 1], [0, 3, 2]],
        )
        .unwrap();
        wall.add_static(StaticKey::Cell(2), &shape, Vec3::ZERO, Quat::IDENTITY);
        wall.step(1.0 / 60.0);
        let mut rng = Rng::default();
        let dt = 1.0 / 60.0;
        let post = Brain::Post { facing: 0.0 };
        let mut n = Npc::new(0, &rig(), Vec3::new(0.0, 1.0, 0.0), 0.0, post, Some(1));
        n.update(&wall, &mut rng, None, dt);
        n.alert = true;
        let her = Some(Vec3::new(0.0, 1.2, -30.0));
        let start = n.character.position;
        for _ in 0..60 * 3 {
            n.update(&wall, &mut rng, her, dt);
        }
        assert!(n.last_seen.is_none(), "behind the wall");
        assert!(n.investigate.is_some());
        assert!(
            (n.character.position - start).with_y(0.0).length() < 0.3,
            "turning, looking"
        );
        for _ in 0..60 * 3 {
            n.update(&wall, &mut rng, her, dt);
        }
        assert!(
            n.character.position.z < start.z - 0.5,
            "walking to the noise"
        );
        for _ in 0..60 * 10 {
            n.update(&wall, &mut rng, her, dt);
        }
        assert!(!n.alert, "done, calm again");
    }

    /// ChiCon001's VIP on a roof 55 m up, `half` metres from its edges, his
    /// army (`relation` to her PMC) in pursuit of her. A blast hurts him;
    /// she is in the street behind him, `seen_first` for a second before
    /// that on a roof across it.
    fn on_a_roof(half: f32, relation: f32, gun: Option<HandGun>, seen_first: bool) -> OnARoof {
        let mut physics = ground();
        let roof = 55.0;
        let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .map(|(x, z)| Vec3::new(x * half, roof, z * half));
        let shape = CollisionShape::mesh(&corners, &[[0, 1, 2], [0, 2, 3]]).unwrap();
        physics.add_static(StaticKey::Cell(2), &shape, Vec3::ZERO, Quat::IDENTITY);
        physics.step(1.0 / 60.0);
        let mut people = People::default();
        let post = Brain::Post { facing: 0.0 };
        let start = Vec3::new(0.0, roof, 0.0);
        let mut vip = Npc::new(0, &rig(), start, 0.0, post, Some(0xb52ee));
        vip.faction = Some("Chi");
        vip.gun = gun;
        vip.landed = true;
        people.npcs.push(vip);
        people.set_relations([(("Chi", PMC), relation)].into_iter().collect());
        people.scripted_pursuit("Chi", Some(PURSUIT_SECONDS));
        let mut on = OnARoof {
            physics,
            people,
            start,
            saw_her: false,
        };
        on.run(0.1, STREET);
        on.people.npcs[0].hurt_by_blast(1.0, Vec3::ZERO, None, STREET);
        if seen_first {
            on.run(1.0, Vec3::new(0.0, 56.2, -20.0));
        }
        on
    }

    /// Where she is below him, the roof between them.
    const STREET: Vec3 = Vec3::new(0.0, 1.2, -30.0);

    struct OnARoof {
        physics: Physics,
        people: People,
        start: Vec3,
        saw_her: bool,
    }

    impl OnARoof {
        fn run(&mut self, seconds: f32, her: Vec3) {
            for _ in 0..(seconds * 60.0) as usize {
                self.tick(her);
            }
        }

        fn tick(&mut self, her: Vec3) {
            let feet = her - Vec3::Y * 1.2;
            let physics = &mut self.physics;
            self.people
                .update(physics, &[], feet, Some(her), 1.0 / 60.0);
            self.saw_her |= self.people.npcs[0].last_seen.is_some();
        }

        /// How long until he is calm again, she in the street.
        fn calm_after(&mut self) -> f32 {
            let mut ticks = 0;
            while self.people.npcs[0].alert && ticks < 60 * 60 {
                self.tick(STREET);
                ticks += 1;
            }
            ticks as f32 / 60.0
        }

        /// How far he has gone from where he stood.
        fn gone(&self) -> f32 {
            self.people.npcs[0].character.position.distance(self.start)
        }
    }

    #[test]
    fn a_vip_on_a_roof_turns_to_her_but_does_not_walk_off_after_her() {
        for relation in [0.0, 50.0, -9.0] {
            for seen_first in [false, true] {
                let mut on = on_a_roof(2.0, relation, None, seen_first);
                on.run(10.0, STREET);
                let what = format!("relation {relation}, seen first {seen_first}");
                assert!(on.gone() < 0.5, "{what}: {}", on.gone());
                assert_eq!(on.saw_her, seen_first, "{what}");
                // In the fight as before, turned to her behind him.
                let n = &on.people.npcs[0];
                assert!(n.alive && n.soldier && n.alert, "{what}");
                assert!(n.facing.cos() < -0.9, "{what}: faces {}", n.facing);
                on.run(20.0, STREET);
                assert!(on.gone() < 0.5, "{what}: {}", on.gone());
            }
        }
    }

    // Kept from walking to her, he is alert as long as one who walks (the
    // roof is wide enough for that one not to fall).
    #[test]
    fn a_vip_kept_on_his_roof_calms_down_when_one_who_walks_does() {
        for seen_first in [false, true] {
            let [stays, walks] = [0.0, -10.0].map(|relation| {
                let mut on = on_a_roof(60.0, relation, None, seen_first);
                let calm = on.calm_after();
                (calm, on.gone())
            });
            assert!(stays.1 < 0.5 && walks.1 > 5.0, "{stays:?} {walks:?}");
            assert!((stays.0 - walks.0).abs() < 0.5, "{stays:?} {walks:?}");
        }
    }

    // With smarter soldiers on, he still runs for cover from a hit.
    #[test]
    fn a_vip_kept_on_his_roof_still_runs_for_cover_when_smarter() {
        let mut on = on_a_roof(60.0, 0.0, None, false);
        on.people.smarter.enabled = true;
        on.run(1.5, STREET);
        assert!(on.people.npcs[0].cover.is_some());
        assert!(on.gone() > 1.0, "{}", on.gone());
    }

    // Set against her, or armed, they go after her as before; and an
    // attitude that falls to -10 on the way counts from the next tick.
    #[test]
    fn those_set_against_her_or_armed_still_go_to_look_for_her() {
        for (relation, gun) in [(-10.0, None), (0.0, Some(rifle()))] {
            let mut on = on_a_roof(2.0, relation, gun, false);
            on.run(8.0, STREET);
            assert!(on.gone() > 1.0, "{}", on.gone());
        }
        let mut on = on_a_roof(2.0, 0.0, None, false);
        on.run(8.0, STREET);
        assert!(on.gone() < 0.5, "{}", on.gone());
        on.people.npcs[0].her_attitude = Some(m2_engine::ai_target::Attitude(-20.0));
        on.run(3.0, STREET);
        assert!(on.gone() > 1.0, "{}", on.gone());
        // A target of the scripts' too.
        let mut on = on_a_roof(2.0, 0.0, None, false);
        on.people.mission_soldiers.insert(0xb52ee);
        on.run(8.0, STREET);
        assert!(on.gone() > 1.0, "{}", on.gone());
    }

    /// The VIP once rescued: hurt while his army pursues her, he goes on
    /// following her, seen or not, to within the role's distance; and not
    /// off the roof's edge after her.
    #[test]
    fn one_following_her_follows_on_through_his_armys_pursuit() {
        for seen_first in [false, true] {
            let mut on = on_a_roof(60.0, 50.0, None, seen_first);
            on.people.follow(0xb52ee, Some(3.0), None);
            // Out of his sight below, and then in it across the roof.
            on.run(3.0, STREET);
            assert!(on.people.npcs[0].alert, "in the fight");
            assert!(on.gone() > 5.0, "seen {seen_first}: {}", on.gone());
            for her in [Vec3::new(25.0, 56.2, -20.0), Vec3::new(-15.0, 56.2, 10.0)] {
                on.run(15.0, her);
                let n = &on.people.npcs[0];
                let left = (n.character.position - her).with_y(0.0).length();
                assert!(n.alert && on.saw_her, "in the fight");
                assert!((1.5..4.0).contains(&left), "{left} m from her");
            }
        }
        let mut on = on_a_roof(6.0, 50.0, None, false);
        on.people.follow(0xb52ee, Some(3.0), None);
        on.run(20.0, STREET);
        let n = &on.people.npcs[0];
        assert!(n.alive && on.gone() > 3.0, "{}", on.gone());
        assert!((n.character.position.y - 55.0).abs() < 0.5, "on the roof");
    }

    #[test]
    fn smarter_soldiers_call_her_out_to_those_near() {
        let mut physics = ground();
        let dt = 1.0 / 60.0;
        let run = |smart: bool| {
            let mut people = People::default();
            people.smarter.enabled = smart;
            let mut add = |facing: f32, at: Vec3, id| {
                let post = Brain::Post { facing };
                let mut n = Npc::new(0, &rig(), at, facing, post, Some(id));
                n.landed = true;
                people.npcs.push(n);
            };
            // One facing her, one 20 m off facing away.
            add(0.0, Vec3::new(0.0, 0.0, 0.0), 1);
            add(std::f32::consts::PI, Vec3::new(20.0, 0.0, 0.0), 2);
            people
        };
        for smart in [false, true] {
            let mut people = run(smart);
            for _ in 0..20 {
                people.update(
                    &mut physics,
                    &[],
                    Vec3::ZERO,
                    Some(Vec3::new(0.0, 1.2, 30.0)),
                    dt,
                );
            }
            assert!(people.npcs[0].alert, "he sees her");
            assert_eq!(people.npcs[1].alert, smart, "told only when smarter");
        }
    }

    /// Every direction the 360's table can give has its clips here, and
    /// no other.
    #[test]
    fn the_death_clips_are_the_tables_fourteen_directions() {
        let mut table: Vec<u32> = m2_engine::death::DIRECTIONS
            .iter()
            .flatten()
            .flatten()
            .copied()
            .collect();
        table.sort_unstable();
        table.dedup();
        let mut ours: Vec<u32> = DEATH_CLIPS.iter().map(|d| d.0).collect();
        ours.sort_unstable();
        assert_eq!(ours, table);
        assert!(DEATH_CLIPS.iter().all(|d| !d.1.is_empty()));
    }

    /// Called over, they walk to the entrance, get on, sit their time
    /// out and are back on their feet at the entrance.
    #[test]
    fn called_over_they_walk_sit_the_duration_and_get_up() {
        let physics = ground();
        let mut rng = Rng::default();
        let mut n = Npc::new(
            0,
            &rig(),
            Vec3::ZERO,
            0.0,
            Brain::Wander {
                home: Vec3::ZERO,
                target: Vec3::ZERO,
                wait: 100.0,
            },
            None,
        );
        let step = |n: &mut Npc, seconds: f32, rng: &mut Rng| {
            for _ in 0..(seconds * 60.0) as usize {
                n.update(&physics, rng, None, 1.0 / 60.0);
            }
        };
        step(&mut n, 0.5, &mut rng);
        assert!(n.use_candidate(0));
        assert!(!n.use_candidate(m2_engine::social_use::CANDIDATES_MOST));
        let job = UseJob {
            object: 3,
            seat: 0xa759_c6cc,
            entrance: n.character.position + Vec3::new(2.0, 0.0, 0.0),
            reach: 0.6,
            seat_at: n.character.position + Vec3::new(2.0, 0.4, 0.5),
            seat_yaw: 1.0,
            duration: 2.0,
            enter: None,
            idle: 0,
            exit: None,
        };
        n.start_use(job);
        assert_eq!(n.using(), Some((3, 0xa759_c6cc)));
        assert!(!n.use_candidate(0) && !n.seated_at_use());
        // Walking: nearer the entrance, not yet seated.
        step(&mut n, 0.5, &mut rng);
        assert!(n.character.position.x > 0.2 && !n.seated_at_use());
        // There: seated at the seat, facing its way.
        let mut walked = 0.5;
        while !n.seated_at_use() && walked < 6.0 {
            step(&mut n, 0.1, &mut rng);
            walked += 0.1;
        }
        assert!(n.seated_at_use(), "not there after {walked:.1} s");
        assert_eq!(n.character.position, job.seat_at);
        assert_eq!(n.facing, 1.0);
        // The duration over (and a little): up, at the entrance, and not
        // a candidate again at once.
        step(&mut n, 2.5, &mut rng);
        assert_eq!(n.using(), None);
        assert!((n.character.position - job.entrance).with_y(0.0).length() < 0.5);
        assert!(!n.use_candidate(0));
    }

    /// Alarmed on the way, they give the thing up; alarmed seated, they
    /// get off.
    #[test]
    fn alarm_puts_them_off_a_thing() {
        let mut n = Npc::new(
            0,
            &rig(),
            Vec3::ZERO,
            0.0,
            Brain::Post { facing: 0.0 },
            None,
        );
        let job = UseJob {
            object: 1,
            seat: 2,
            entrance: Vec3::new(5.0, 0.0, 0.0),
            reach: USE_REACH,
            seat_at: Vec3::new(5.0, 0.4, 0.0),
            seat_yaw: 0.0,
            duration: 30.0,
            enter: None,
            idle: 0,
            exit: None,
        };
        n.start_use(job);
        n.alert = true;
        assert_eq!(n.walk_to_use(0.1), None);
        assert_eq!(n.using(), None);
        n.alert = false;
        n.using = Some((job, UsePhase::Sit));
        assert!(n.update_use(0.1));
        n.hit = true;
        assert!(!n.update_use(0.1));
        assert_eq!(n.using(), None);
        assert_eq!(n.character.position, job.entrance);
        // The thing gone from under them: on their feet at its entrance.
        n.using = Some((job, UsePhase::Sit));
        n.character.position = job.seat_at;
        n.drop_use();
        assert_eq!(n.using(), None);
        assert_eq!(n.character.position, job.entrance);
    }

    /// Everyone blinks from the start; a knockdown shows Angry for its
    /// two seconds; speaking flaps the mouth until the line is over.
    #[test]
    fn faces_blink_show_anger_and_flap_while_speaking() {
        use m2_engine::face_expression::{ANGRY, BLINK, FLAP};
        let physics = ground();
        let mut rng = Rng::default();
        let mut n = Npc::new(
            0,
            &rig(),
            Vec3::ZERO,
            0.0,
            Brain::Post { facing: 0.0 },
            None,
        );
        let other = Npc::new(
            0,
            &rig(),
            Vec3::ZERO,
            0.0,
            Brain::Post { facing: 0.0 },
            None,
        );
        assert_ne!(n.uid, other.uid);
        assert!(n.face.plays(BLINK) && !n.face.plays(ANGRY));
        let mut step = |n: &mut Npc, seconds: f32| {
            for _ in 0..(seconds * 60.0) as usize {
                n.update(&physics, &mut rng, None, 1.0 / 60.0);
            }
        };
        // Over ten seconds the eyes shut now and then.
        let mut shut = 0;
        for _ in 0..600 {
            step(&mut n, 1.0 / 60.0);
            shut += usize::from(n.face.weight(BLINK) > 0.5);
        }
        assert!((10..200).contains(&shut), "{shut} frames shut in 10 s");
        n.speak(true);
        step(&mut n, 1.0);
        assert!(n.face.plays(FLAP));
        n.speak(false);
        step(&mut n, 0.5);
        assert!(!n.face.plays(FLAP));
        assert_eq!(n.face.weight(FLAP), 0.0);
        n.knock_down();
        assert!(n.face.plays(ANGRY));
        step(&mut n, 0.5);
        assert!(n.face.weight(ANGRY) >= 0.5);
        step(&mut n, 2.0);
        assert!(!n.face.plays(ANGRY));
        // Dead, the face stays as it was.
        n.hurt(f32::INFINITY, Vec3::ZERO);
        let before = n.face.clone();
        step(&mut n, 1.0);
        assert_eq!(n.face, before);
    }

    /// A driven stagger's step takes them where its clip's root has gone
    /// since it began, wherever they are now, no faster than 30 m/s; the
    /// up of the root is left to their fall.
    #[test]
    fn a_driven_stagger_moves_them_by_its_clip_s_root() {
        let dt = 1.0 / 30.0;
        let start = Vec3::new(5.0, 0.0, 5.0);
        // 0.3 m back so far, 0.1 m of it still to go.
        let walk = driven_walk(
            start,
            Vec3::new(0.0, 0.2, -0.3),
            Vec3::new(5.0, 0.0, 4.8),
            dt,
        );
        assert!(
            (walk - Vec3::new(0.0, 0.0, -0.1 / (dt + 1e-4))).length() < 1e-3,
            "{walk}"
        );
        // One step of it there exactly.
        let moved = Vec3::new(5.0, 0.0, 4.8) + walk * dt;
        assert!((moved.z - 4.7).abs() < 1e-3, "{moved}");
        let far = driven_walk(start, Vec3::new(10.0, 0.0, 0.0), start, dt);
        assert!((far.length() - m2_engine::on_foot::DRIVEN_MOST).abs() < 1e-3);
    }

    /// Each of the three staggers has its four directions, once each.
    #[test]
    fn the_stagger_clips_are_the_tables_twelve_rows() {
        let mut rows: Vec<(u32, u32)> = STAGGER_CLIPS
            .iter()
            .map(|c| (c.0.action(), c.1.hash()))
            .collect();
        rows.sort_unstable();
        rows.dedup();
        assert_eq!(rows.len(), 12);
        for s in [Stagger::Short, Stagger::InPlace, Stagger::Long] {
            assert_eq!(STAGGER_CLIPS.iter().filter(|c| c.0 == s).count(), 4);
        }
    }

    /// A hit that leaves them alive staggers only with its clip on the
    /// rig: without it nothing plays and the stagger's timer is not
    /// started.
    #[test]
    fn a_hit_without_its_stagger_clip_changes_nothing() {
        let stand = || Brain::Wander {
            home: Vec3::ZERO,
            target: Vec3::ZERO,
            wait: 10.0,
        };
        let mut n = Npc::new(0, &rig(), Vec3::ZERO, 0.0, stand(), None);
        n.landed = true;
        n.last_hit = Some((Vec3::new(0.0, 1.2, 0.3), Vec3::NEG_Z));
        assert!(!n.hurt(1.0, Vec3::NEG_Z));
        assert!(n.alive);
        assert!(n.stagger.is_none() && n.since_stagger.is_none());
        assert!(n.last_hit.is_none());
        assert!(!n.update_stagger(&ground(), 0.1));
        // A blast's, too: hurt as by anything, and no stagger without
        // the clip.
        assert!(!n.hurt_by_blast(
            1.0,
            Vec3::X,
            Some(m2_engine::stagger::EXPLOSION),
            Vec3::NEG_X
        ));
        assert!(n.alive && n.stagger.is_none());
    }

    /// With the hit known but no clip for its direction on the rig, the
    /// plain death: limp at once, as with no hit known.
    #[test]
    fn a_death_without_its_clip_goes_limp_at_once() {
        let stand = || Brain::Wander {
            home: Vec3::ZERO,
            target: Vec3::ZERO,
            wait: 10.0,
        };
        let mut n = Npc::new(0, &rig(), Vec3::ZERO, 0.0, stand(), None);
        n.last_hit = Some((Vec3::new(0.0, 1.2, 0.3), Vec3::NEG_Z));
        assert!(n.hurt(f32::INFINITY, Vec3::NEG_Z));
        assert!(n.dying.is_none());
        assert_eq!(n.fling, Some(Vec3::NEG_Z));
        // The hit is used up by the blow it came with.
        assert!(n.last_hit.is_none());
        let mut m = Npc::new(0, &rig(), Vec3::ZERO, 0.0, stand(), None);
        assert!(m.hurt(f32::INFINITY, Vec3::X));
        assert_eq!(m.fling, Some(Vec3::X));
    }

    /// The scared look lasts the `ThreatReaction` action's length and
    /// goes as it ends, fleeing or not (0x8241FE38); of no known length
    /// it stays until they settle.
    #[test]
    fn a_threat_reaction_scares_them_for_its_length() {
        use m2_engine::face_expression::SCARED;
        let still = || Brain::Wander {
            home: Vec3::ZERO,
            target: Vec3::ZERO,
            wait: 10.0,
        };
        let mut n = Npc::new(0, &rig(), Vec3::ZERO, 0.0, still(), None);
        n.threat_reaction(Some(4.5));
        assert!(n.face.plays(SCARED));
        for _ in 0..60 * 4 {
            n.scared_step(1.0 / 60.0);
        }
        assert!(n.face.plays(SCARED) && n.scared.is_some(), "4 s in");
        for _ in 0..40 {
            n.scared_step(1.0 / 60.0);
        }
        assert!(n.scared.is_none(), "4.67 s in, the action is over");
        // Stopped: the expression now blends to 0, not held at 1.
        let mut seed = 3u64;
        for _ in 0..60 {
            n.face.step(1.0 / 60.0, || {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                (seed >> 40) as f32 / (1u64 << 24) as f32
            });
        }
        assert_eq!(n.face.weight(SCARED), 0.0);
        // Its length unknown: no timer, it waits for them to settle.
        let mut m = Npc::new(0, &rig(), Vec3::ZERO, 0.0, still(), None);
        m.threat_reaction(None);
        for _ in 0..60 * 30 {
            m.scared_step(1.0 / 60.0);
        }
        assert!(m.face.plays(SCARED) && m.scared.is_some_and(|s| s < 0.0));
    }

    #[test]
    fn her_deeds_against_things_count_by_their_value_and_hijacks_spare_friends() {
        use m2_engine::infractions::{DAMAGE, DESTROY, HIJACK, Kind, Victim};
        let mut people = People::default();
        for x in [5.0, 10.0] {
            let idle = Brain::Wander {
                home: Vec3::ZERO,
                target: Vec3::ZERO,
                wait: 10.0,
            };
            let mut n = Npc::new(0, &rig(), Vec3::new(x, 0.0, 0.0), 0.0, idle, None);
            n.faction = Some("Oil");
            people.npcs.push(n);
        }
        // The second likes her.
        people.npcs[1].her_attitude = Some(m2_engine::ai_target::Attitude(60.0));
        let deed = |event, amount, target| Infraction {
            faction: "Oil",
            event,
            amount,
            target,
            at: Vec3::ZERO,
            heard: 40.0,
            victim: None,
            witnesses: 0,
        };
        let empty = Victim::Unvalued { ridden: false };
        // An empty truck with no value: hitting it is nothing, wrecking
        // it a fifth.
        people.object_deed(deed(DAMAGE, 1.0, empty));
        people.object_deed(deed(DESTROY, 1.0, empty));
        // A building worth 1, and a hijack.
        people.object_deed(deed(DESTROY, 1.0, Victim::Valued(1.0)));
        people.object_deed(deed(HIJACK, 1.0, Victim::Unvalued { ridden: true }));
        people.witness();
        let [a, b] = &people.npcs[..] else {
            unreachable!()
        };
        assert_eq!(a.tally.get(Kind::DamageObject), (0, 0.0));
        let (n, amount) = a.tally.get(Kind::DestroyObject);
        assert_eq!(n, 2);
        assert!((amount - 1.2).abs() < 1e-5);
        assert_eq!(a.tally.get(Kind::Hijack), (1, 1.0));
        assert_eq!(b.tally.get(Kind::Hijack), (0, 0.0), "a friend lets it go");
        assert_eq!(b.tally.get(Kind::DestroyObject).0, 2);
        let told: Vec<_> = people
            .take_infractions()
            .iter()
            .map(|i| (i.kind(), i.witnesses))
            .collect();
        assert_eq!(
            told,
            [
                (Kind::DamageObject, 0),
                (Kind::DestroyObject, 2),
                (Kind::DestroyObject, 2),
                (Kind::Hijack, 1)
            ]
        );
    }

    #[test]
    fn her_deeds_are_tallied_by_the_victims_faction_within_hearing() {
        use m2_engine::infractions::Kind;
        let stroll = || Brain::Wander {
            home: Vec3::ZERO,
            target: Vec3::ZERO,
            wait: 10.0,
        };
        let mut people = People::default();
        // The victim in the car's path, and OC people 30, 45 and 60 m off,
        // and a Chinese one 5 m off.
        for (x, f) in [
            (0.3, "Oil"),
            (30.0, "Oil"),
            (45.0, "Oil"),
            (60.0, "Oil"),
            (5.0, "Chi"),
        ] {
            let at = if x < 1.0 {
                Vec3::new(x, 0.0, 1.5)
            } else {
                Vec3::new(x, 0.0, 0.0)
            };
            let mut n = Npc::new(0, &rig(), at, 0.0, stroll(), None);
            n.landed = true;
            n.faction = Some(f);
            people.npcs.push(n);
        }
        let bounds = (Vec3::new(-1.0, 0.0, -2.0), Vec3::new(1.0, 1.5, 2.0));
        let car = (Mat4::IDENTITY, Vec3::new(0.0, 0.0, 10.0), bounds, 1000.0);
        // Not her car: the hit is no deed of hers, nor the death after it,
        // and nobody is provoked.
        people.traffic(&[car], None);
        assert!(people.deeds.is_empty());
        assert!(!people.npcs[0].alive);
        people.pursue(0.1);
        assert!(people.take_infractions().is_empty());
        assert!(people.pursuit.is_empty());
        // Her car: the hit (event 0) is heard from 50 m, the death
        // (event 1) from 40 m.
        let mut n = Npc::new(0, &rig(), Vec3::new(0.3, 0.0, 1.5), 0.0, stroll(), None);
        n.landed = true;
        n.faction = Some("Oil");
        people.npcs[0] = n;
        people.her_car = Some(0);
        people.traffic(&[car], None);
        assert!(!people.npcs[0].alive);
        people.pursue(0.1);
        let tallies: Vec<_> = people.npcs.iter().map(|n| n.tally).collect();
        assert_eq!(tallies[1].get(Kind::DamagePerson), (1, 1.0));
        assert_eq!(tallies[1].get(Kind::DestroyPerson), (1, 1.0));
        assert_eq!(tallies[1].total(), 2.0);
        assert_eq!(tallies[2].total(), 1.0, "45 m: the hit only");
        assert_eq!(tallies[3].deeds(), 0, "60 m: neither");
        assert_eq!(tallies[4].deeds(), 0, "another faction");
        let inf = people.take_infractions();
        assert_eq!(
            inf.iter()
                .map(|i| (i.kind(), i.witnesses))
                .collect::<Vec<_>>(),
            [(Kind::DamagePerson, 2), (Kind::DestroyPerson, 1)]
        );
        // Her deeds are told once.
        people.pursue(0.1);
        assert!(people.take_infractions().is_empty());
    }

    #[test]
    fn cars_knock_people_flying_and_the_rest_dive_aside() {
        let stroll = || Brain::Wander {
            home: Vec3::ZERO,
            target: Vec3::ZERO,
            wait: 10.0,
        };
        let mut people = People {
            threat_seconds: Some(4.5),
            ..People::default()
        };
        for z in [1.5, 12.0, -6.0] {
            let mut n = Npc::new(0, &rig(), Vec3::new(0.3, 0.0, z), 0.0, stroll(), None);
            n.landed = true;
            people.npcs.push(n);
        }
        // A car at the origin doing 10 m/s along +z.
        let bounds = (Vec3::new(-1.0, 0.0, -2.0), Vec3::new(1.0, 1.5, 2.0));
        let car = (Mat4::IDENTITY, Vec3::new(0.0, 0.0, 10.0), bounds, 1000.0);
        people.traffic(&[car], None);
        let [hit, ahead, behind] = &people.npcs[..] else {
            unreachable!()
        };
        assert!(!hit.alive && hit.fling.is_some_and(|v| v.z > 10.0 && v.y > 2.0));
        assert!(ahead.alive && ahead.flee.is_some(), "dives aside");
        // The car hit a passer-by (no faction): it counts for the
        // disguise of whoever rides it (0x82445938).
        assert_eq!(people.vehicle_hits, [0]);
        assert!(behind.alive && behind.flee.is_none());
        // Getting out of its way, the one ahead looks scared; the one
        // behind does not.
        assert!(ahead.face.plays(m2_engine::face_expression::SCARED));
        assert_eq!(ahead.scared, Some(4.5), "for the reaction's length");
        assert!(!behind.face.plays(m2_engine::face_expression::SCARED));
        // Under 6 m/s of closing the 360's crash step lets a person be:
        // a car at 4 m/s touches them and does no harm.
        let mut people = People::default();
        let mut n = Npc::new(0, &rig(), Vec3::new(0.3, 0.0, 1.5), 0.0, stroll(), None);
        n.landed = true;
        people.npcs.push(n);
        people.traffic(
            &[(Mat4::IDENTITY, Vec3::new(0.0, 0.0, 4.0), bounds, 1000.0)],
            None,
        );
        assert!(people.npcs[0].alive && people.npcs[0].hp > 0.0);
        // Parked, nobody minds.
        let mut people = People::default();
        let mut n = Npc::new(0, &rig(), Vec3::new(0.3, 0.0, 1.5), 0.0, stroll(), None);
        n.landed = true;
        people.npcs.push(n);
        people.traffic(&[(Mat4::IDENTITY, Vec3::ZERO, bounds, 1000.0)], None);
        assert!(people.npcs[0].alive);
    }

    // Play test: soldiers run over passed through the jeep. A tank coming
    // at one under the 6 m/s that hurts pushes him along before it.
    #[test]
    fn a_slow_vehicle_pushes_people_and_does_not_pass_through_them() {
        const DT: f32 = 1.0 / 60.0;
        let mut physics = ground();
        let spec = tank(Default::default());
        let hull = spec.hull;
        let id = physics.add_vehicle(&spec, Vec3::new(0.0, 0.1, 0.0), 0.0);
        let mut people = People::default();
        let mut n = Npc::new(
            0,
            &rig(),
            Vec3::new(0.3, 0.05, 4.5),
            0.0,
            Brain::Post { facing: 0.0 },
            Some(1),
        );
        n.landed = true;
        people.npcs.push(n);
        let velocity = Vec3::Z * 4.0;
        for _ in 0..120 {
            physics.set_vehicle_velocity(id, velocity);
            physics.step(DT);
            let n = &mut people.npcs[0].character;
            physics.move_character(n, Vec3::ZERO, None, DT);
            let at = physics.vehicle_transform(id).unwrap();
            people.traffic(&[(at, velocity, hull, 1000.0)], None);
            people.shove(&physics, DT);
        }
        let nose = physics.vehicle_transform(id).unwrap().w_axis.z + hull.1.z;
        let n = &people.npcs[0];
        assert!(
            n.character.position.z > nose,
            "{} of {nose}",
            n.character.position
        );
        assert!(n.alive && n.down.is_none() && n.hp == n.most_hp);
        assert!(n.shoved.z > 3.0, "taken along at {}", n.shoved);
    }

    // One a hull takes along moves with it: when it speeds up past the
    // 6 m/s that hurts, he is not hit anew. One standing still is.
    #[test]
    fn one_taken_along_is_not_hit_by_the_car_that_takes_him() {
        let bounds = (Vec3::new(-1.0, 0.0, -2.0), Vec3::new(1.0, 1.5, 2.0));
        let velocity = Vec3::Z * 9.0;
        for (shoved, hurt) in [(velocity, false), (Vec3::ZERO, true)] {
            let post = Brain::Post { facing: 0.0 };
            let mut n = Npc::new(0, &rig(), Vec3::new(0.3, 0.0, 2.1), 0.0, post, None);
            n.landed = true;
            n.shoved = shoved;
            let mut people = People::default();
            people.npcs.push(n);
            people.traffic(&[(Mat4::IDENTITY, velocity, bounds, 2000.0)], None);
            assert_eq!(!people.npcs[0].alive, hurt, "taken along at {shoved}");
        }
    }

    // With the damage table, a car hurts by the 360's proxy contact
    // ([`m2_engine::run_over`]) times their row's `Car` cell: nothing
    // under 6 m/s of closing; at 8 m/s two tonnes knock a `Human` (3x)
    // and a `HumanArmor` (1x) down, and a contact while down hurts but
    // knocks no more; at 15 m/s a soldier dies and a heavy lives.
    #[test]
    fn a_car_hurts_people_by_the_damage_table() {
        let (human, armor, car_key) = (
            m2_assets::name_hash("Human"),
            m2_assets::name_hash("HumanArmor"),
            m2_assets::name_hash("Car"),
        );
        let mut data = vec![0u8; 0x48];
        let mut put = |v: u32| data.extend_from_slice(&v.to_le_bytes());
        put(2);
        put(1);
        put(human);
        put(armor);
        put(car_key);
        put(3.0f32.to_bits());
        put(1.0f32.to_bits());
        let table = m2_engine::tuning::DamageTable::parse(&data).expect("table");
        let stroll = || Brain::Wander {
            home: Vec3::ZERO,
            target: Vec3::ZERO,
            wait: 10.0,
        };
        let bounds = (Vec3::new(-1.0, 0.0, -2.0), Vec3::new(1.0, 1.5, 2.0));
        let person = |modifier: Option<u32>| {
            let mut n = Npc::new(0, &rig(), Vec3::new(0.3, 0.0, 1.5), 0.0, stroll(), None);
            n.landed = true;
            n.ai.modifier = modifier;
            n
        };
        // What the 360's proxy contact does at a car's speed `v` (2,000 kg)
        // to a person standing where they stand: the normal from the
        // hull's middle to theirs, level.
        let expect = |v: f32, cell: f32| {
            let normal = Vec3::new(0.3, 0.0, 1.5).normalize();
            let event = m2_engine::run_over::Touch {
                person_mass: PERSON_MASS,
                person_velocity: Vec3::ZERO,
                body_mass: 2000.0,
                body_velocity: Vec3::new(0.0, 0.0, v),
                normal,
            }
            .event()
            .unwrap();
            m2_engine::run_over::person_damage(&event, v, cell)
        };
        // Under 6 m/s of closing a car touches them and does nothing.
        let mut people = People::default();
        people.npcs.push(person(None));
        let slow = (Mat4::IDENTITY, Vec3::new(0.0, 0.0, 5.0), bounds, 2000.0);
        assert_eq!(people.traffic(&[slow], Some(&table)), 0);
        let n = &people.npcs[0];
        assert!(n.alive && n.hp == 100.0 && n.down.is_none());
        // At 8 m/s: a `Human` takes three times the hundredth of the
        // size, a `HumanArmor` once, and both are knocked down.
        let at_8 = (Mat4::IDENTITY, Vec3::new(0.0, 0.0, 8.0), bounds, 2000.0);
        let mut people = People::default();
        people.npcs.push(person(Some(human)));
        people.npcs.push(person(Some(armor)));
        assert_eq!(people.traffic(&[at_8], Some(&table)), 0);
        let (hurt, heavy) = (expect(8.0, 3.0), expect(8.0, 1.0));
        assert!((40.0..43.0).contains(&hurt), "{hurt}");
        assert!((people.npcs[0].hp - (100.0 - hurt)).abs() < 1e-3);
        assert!((people.npcs[1].hp - (100.0 - heavy)).abs() < 1e-3);
        assert!(
            people
                .npcs
                .iter()
                .all(|n| matches!(n.down, Some(Down::Falling(_))))
        );
        // Pushed out of its way: at least the car's speed along the normal.
        let normal = Vec3::new(0.3, 0.0, 1.5).normalize();
        let fling = people.npcs[0].fling.expect("limp body pushed");
        assert!(fling.dot(normal) >= 8.0 * normal.z - 1e-3, "{fling}");
        // Down already, the next contact hurts again but knocks no more.
        let knocked = people.npcs[1].knocked_for;
        let before = people.npcs[1].hp;
        people.traffic(&[at_8], Some(&table));
        assert!(people.npcs[1].hp < before);
        assert_eq!(people.npcs[1].knocked_for, knocked);
        assert!(fling.x > 0.0, "their limp body is shoved off its line");
        // At 15 m/s: a soldier dies, a heavy lives.
        let fast = (Mat4::IDENTITY, Vec3::new(0.0, 0.0, 15.0), bounds, 2000.0);
        let mut people = People::default();
        people.npcs.push(person(Some(human)));
        people.npcs.push(person(Some(armor)));
        for n in &mut people.npcs {
            n.soldier = true;
        }
        assert_eq!(people.traffic(&[fast], Some(&table)), 1);
        assert!(!people.npcs[0].alive);
        assert!((people.npcs[1].hp - (100.0 - expect(15.0, 1.0))).abs() < 1e-3);
    }

    // Running from a car into a wall, they run along it, not stand
    // against it; told to run again, they keep going their way.
    #[test]
    fn runners_turn_along_a_wall() {
        let mut physics = ground();
        let wall = [
            Vec3::new(1.2, -1.0, -50.0),
            Vec3::new(1.2, -1.0, 50.0),
            Vec3::new(1.2, 6.0, 50.0),
            Vec3::new(1.2, 6.0, -50.0),
        ];
        let shape = CollisionShape::mesh(&wall, &[[0, 1, 2], [0, 2, 3]]).unwrap();
        physics.add_static(StaticKey::Cell(2), &shape, Vec3::ZERO, Quat::IDENTITY);
        physics.step(1.0 / 60.0);
        let mut rng = Rng::default();
        let dt = 1.0 / 60.0;
        let stroll = Brain::Wander {
            home: Vec3::ZERO,
            target: Vec3::ZERO,
            wait: 10.0,
        };
        let mut n = Npc::new(0, &rig(), Vec3::new(0.0, 1.0, 0.0), 0.0, stroll, None);
        n.update(&physics, &mut rng, None, dt);
        for _ in 0..60 * 2 {
            // A car along the road at x = -3, level with them.
            let danger = Vec3::new(-3.0, 0.0, n.character.position.z);
            n.panic(danger);
            n.update(&physics, &mut rng, None, dt);
        }
        // Along it, at their run (5 m/s by default), less the moment their
        // speed takes to build and their way to swing round.
        let p = n.character.position;
        assert!(p.x < 1.0 && p.z.abs() > 4.5, "{p}");
    }

    /// The search manager gives each search 8 steps a millisecond of
    /// its 1.5 ms left, shared by the searches still to go, and 2 more.
    #[test]
    fn a_search_gets_its_share_of_the_time_left_and_two() {
        use std::time::Duration;
        // Fresh: 12 steps of 1.5 ms between two, and 2.
        assert_eq!(search_steps(Duration::ZERO, 2), 8);
        assert_eq!(search_steps(Duration::ZERO, 1), 14);
        // Half a millisecond gone, one left: 8 and 2.
        assert_eq!(search_steps(Duration::from_micros(500), 1), 10);
        // Spent: 2 each.
        assert_eq!(search_steps(Duration::from_millis(3), 4), 2);
    }

    /// Searches under way are stepped over ticks within that budget, going
    /// on next tick from where it stopped, and each search ends with its
    /// person's way.
    #[test]
    fn path_searches_share_the_manager_s_budget() {
        let mut physics = ground();
        let shape = CollisionShape::cuboid(Vec3::new(5.0, 2.5, 0.25));
        physics.add_static(
            StaticKey::Object(9),
            &shape,
            Vec3::new(0.0, 1.5, 6.0),
            Quat::IDENTITY,
        );
        physics.step(1.0 / 60.0);
        let mut people = People::default();
        for x in [-1.0, 1.0] {
            let post = Brain::Post { facing: 0.0 };
            let mut n = Npc::new(0, &rig(), Vec3::new(x, 0.0, 0.0), 0.0, post, Some(1));
            n.steer_to(Vec3::new(x, 0.0, 14.0), 3.0, 1.0 / 60.0);
            assert!(n.route.asked);
            people.npcs.push(n);
        }
        let mut ticks = 0;
        while people
            .npcs
            .iter()
            .any(|n| n.route.asked || n.route.pending.is_some())
        {
            people.serve_paths(&physics, &|_| Vec::new());
            ticks += 1;
            // At most 14 for the first, and 2 more for the second.
            assert!(people.path_stats.most_steps <= 16);
            assert!(ticks < 200, "the searches end");
        }
        assert!(ticks > 1, "spread over ticks");
        assert_eq!(people.path_stats.begun, 2);
        assert_eq!(people.path_stats.found, 2);
        assert!(people.npcs.iter().all(|n| n.route.way.is_some()));
    }

    // Hit by her from behind a wall, a soldier chasing her goes round it
    // along the way the path search finds, and comes to see her, not
    // stand against it.
    #[test]
    fn a_chase_goes_round_a_wall() {
        let mut physics = ground();
        // A wall 10 m wide, 5 m high, across the way 6 m on.
        let shape = CollisionShape::cuboid(Vec3::new(5.0, 2.5, 0.25));
        physics.add_static(
            StaticKey::Object(9),
            &shape,
            Vec3::new(0.0, 1.5, 6.0),
            Quat::IDENTITY,
        );
        let dt = 1.0 / 60.0;
        physics.step(dt);
        let mut rng = Rng::default();
        let post = Brain::Post { facing: 0.0 };
        let mut n = Npc::new(0, &rig(), Vec3::new(0.0, 1.0, 0.0), 0.0, post, Some(1));
        n.update(&physics, &mut rng, None, dt);
        let her = Vec3::new(0.0, 1.2, 14.0);
        assert!(!n.sees(&physics, her, true));
        n.hurt(1.0, Vec3::ZERO);
        let mut saw = false;
        for _ in 0..60 * 12 {
            n.update(&physics, &mut rng, Some(her), dt);
            // His way there, as `People` searches for it.
            if n.route.asked {
                People::find_way(&physics, &|_| Vec::new(), &mut n);
            }
            saw |= n.sees(&physics, her, true);
        }
        assert!(n.alert, "still fighting");
        assert!(saw, "came round: {}", n.character.position);
    }

    #[test]
    fn rng_stays_in_range() {
        let mut r = Rng::default();
        for _ in 0..1000 {
            let x = r.range(2.0, 6.0);
            assert!((2.0..6.0).contains(&x));
            let p = r.ring(15.0, 120.0);
            let d = p.length();
            assert!((14.99..120.01).contains(&d), "{d}");
        }
    }

    #[test]
    fn a_driver_put_out_stands_by_the_door_runs_and_goes_out_of_range() {
        let mut physics = ground();
        let mut people = People::default();
        people.add_kind(kind("Civ Driver", true));
        let door = Vec3::new(2.0, 1.0, 0.0);
        let her = Vec3::new(0.0, 1.0, 0.0);
        assert!(people.put_out("Civ Driver", Some(1), Some(vec![true]), door, her));
        // One whose kind isn't in can't be drawn.
        assert!(!people.put_out("VZ Nobody", None, None, door, her));
        assert_eq!(people.npcs.len(), 1);
        let n = &people.npcs[0];
        assert!(!n.soldier && n.put_out);
        assert_eq!(n.outfit, vec![true], "the looks they had seated");
        for _ in 0..120 {
            people.update(&mut physics, &[], her, None, 1.0 / 60.0);
        }
        let p = people.npcs[0].character.position;
        assert!(p.x > door.x + 1.0, "ran from her: {p}");
        // No spawn keeps them: out of range, they go.
        let far = her + Vec3::X * 400.0;
        people.update(&mut physics, &[], far, None, 1.0 / 60.0);
        assert!(people.npcs.is_empty());
    }

    // A foe put out of a vehicle she took fights her; he doesn't run.
    #[test]
    fn a_foe_put_out_stays_to_fight() {
        let mut people = People::default();
        people.add_kind(kind("VZ Heavy", true));
        people.set_hostile(["Vza"].into_iter().collect());
        let (door, her) = (Vec3::X * 2.0, Vec3::ZERO);
        assert!(people.put_out("VZ Heavy", Some(1), None, door, her));
        let n = &people.npcs[0];
        assert!(n.soldier && n.put_out && !n.flees());
        assert_eq!(n.faction, Some("Vza"));
        // At peace with her he runs, as before.
        people.set_hostile(Default::default());
        assert!(people.put_out("VZ Heavy", Some(1), None, door, her));
        assert!(!people.npcs[1].soldier && people.npcs[1].flees());
    }

    #[test]
    fn a_dead_gunners_body_lies_by_his_gun() {
        let mut people = People::default();
        people.add_kind(kind("VZ Soldier", true));
        let at = Vec3::new(2.0, 1.0, 0.0);
        assert!(people.fall_dead(
            "VZ Soldier",
            Some(1),
            Some(vec![true]),
            (at, 0.5),
            Default::default()
        ));
        let n = &people.npcs[0];
        assert!(!n.alive && !n.killed_by_her && n.spawn.is_none());
        assert_eq!(n.character.position, at);
        assert!(people.all_killed().is_empty());
    }

    // A foe put out of a seat is an armed soldier (`put_out`). A gunner
    // killed at his gun goes through it too, but only his body is left: no
    // soldier who died on foot, who leaves a pickup, and none of the living.
    #[test]
    fn a_foe_gunner_killed_at_his_gun_leaves_only_his_body() {
        let mut people = People::default();
        people.add_kind(kind("VZ Soldier", true));
        people.kinds[0].gun = Some(rifle());
        people.set_hostile(["Vza"].into_iter().collect());
        let at = Vec3::new(2.0, 1.0, 0.0);
        assert!(people.fall_dead(
            "VZ Soldier",
            Some(1),
            Some(vec![true]),
            (at, 0.5),
            Default::default()
        ));
        assert_eq!(people.npcs.len(), 1);
        let n = &people.npcs[0];
        assert!(!n.alive && !n.flees() && !n.alert);
        assert!(arsenal().in_persons_hand(n).is_none());
        assert!(people.take_deaths().is_empty());
    }

    /// A wall `half` metres either way along x, 3 m high, at z.
    fn wall(physics: &mut Physics, z: f32, half: f32) {
        let shape = CollisionShape::cuboid(Vec3::new(half, 1.5, 0.2));
        physics.add_static(
            StaticKey::Cell(2),
            &shape,
            Vec3::new(0.0, 1.5, z),
            Quat::IDENTITY,
        );
        physics.step(1.0 / 60.0);
    }

    // A wall a step in front of her hides her: the line runs all the way
    // to her (it used to stop 2.5 m short and see past it).
    #[test]
    fn a_wall_just_before_her_hides_her() {
        let mut physics = ground();
        wall(&mut physics, 28.5, 5.0);
        let post = Brain::Post { facing: 0.0 };
        let mut n = Npc::new(0, &rig(), Vec3::new(0.0, 1.0, 0.0), 0.0, post, Some(1));
        n.her_visibility = 300.0;
        n.character.position = Vec3::ZERO;
        assert!(!n.sees(&physics, Vec3::new(0.0, 1.6, 30.0), false));
        assert!(
            n.sees(&physics, Vec3::new(0.0, 1.6, 27.0), false),
            "this side of it"
        );
    }

    // 0x822E8DF8's mask has no layer 6: a chain-link fence between a
    // calm soldier and her does not hide her, and he turns on her. Before,
    // he stood there and ignored her (a playtest:
    // their oil base has it along two sides). A wall still hides her.
    #[test]
    fn a_calm_soldier_notices_her_through_a_chain_fence() {
        let alert_past = |path: m2_engine::physics::PathSolid| {
            let mut physics = ground();
            let mut shape = CollisionShape::cuboid(Vec3::new(5.0, 2.0, 0.1));
            shape.path = path;
            let at = Vec3::new(0.0, 2.0, 8.0);
            physics.add_static(StaticKey::Object(3), &shape, at, Quat::IDENTITY);
            physics.step(1.0 / 60.0);
            let post = Brain::Post { facing: 0.0 };
            let mut n = Npc::new(0, &rig(), Vec3::ZERO, 0.0, post, Some(1));
            n.character.position = Vec3::ZERO;
            (n.landed, n.soldier, n.her_audibility) = (true, true, 0.0);
            let her = Vec3::new(0.0, crate::combat::TARGET_HEIGHT, 15.0);
            let mut rng = Rng::default();
            for _ in 0..30 {
                n.update(&physics, &mut rng, Some(her), 1.0 / 60.0);
            }
            n.alert
        };
        use m2_engine::physics::PathSolid;
        assert!(alert_past(PathSolid::Nothing), "a chain fence");
        assert!(!alert_past(PathSolid::All), "a wall");
    }

    // 0x822E89B0: a subject under 2 m off is seen whatever way he faces;
    // from there on only within his view.
    #[test]
    fn a_soldier_sees_her_close_behind_him() {
        let physics = ground();
        let post = Brain::Post { facing: 0.0 };
        let mut n = Npc::new(0, &rig(), Vec3::ZERO, 0.0, post, Some(1));
        n.character.position = Vec3::ZERO;
        let behind = |m: f32| Vec3::new(0.0, SEEN_FROM, -m);
        assert!(n.sees(&physics, behind(1.9), false));
        assert!(!n.sees(&physics, behind(2.1), false));
        // Not through a wall.
        let mut physics = ground();
        wall(&mut physics, -1.0, 5.0);
        assert!(!n.sees(&physics, behind(1.9), false));
    }

    // The log says why a calm soldier near her has not noticed her: after
    // 3 s, then every 15 s, and not once he has.
    #[test]
    fn the_log_says_why_a_soldier_near_her_has_not_noticed() {
        let mut physics = ground();
        let post = Brain::Post { facing: 0.0 };
        let mut n = Npc::new(0, &rig(), Vec3::ZERO, 0.0, post, Some(1));
        n.character.position = Vec3::ZERO;
        (n.landed, n.soldier) = (true, true);
        let her = |z: f32| Vec3::new(0.0, crate::combat::TARGET_HEIGHT, z);
        let mut log = UnnoticedLog::default();
        let mut lines = Vec::new();
        for i in 0..190 {
            if let Some(l) = log.step(&physics, &n, true, her(-9.0), 0.1) {
                lines.push((i, l));
            }
        }
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[1].0 - lines[0].0 >= 149, "{lines:?}");
        assert!(lines[0].1.contains("180 degrees off"), "{lines:?}");
        wall(&mut physics, 5.0, 5.0);
        let why = n.why_unnoticed(&physics, her(9.0));
        assert!(why.contains("his sight stops at"), "{why}");
        assert!(n.why_unnoticed(&physics, her(95.0)).contains("reach"));
        let mut quiet = |n: &Npc, hostile, z| {
            (0..100).all(|_| log.step(&physics, n, hostile, her(z), 0.1).is_none())
        };
        assert!(quiet(&n, false, 9.0), "an army not hostile to her");
        assert!(quiet(&n, true, 40.0), "too far to matter");
        n.alert = true;
        assert!(quiet(&n, true, 9.0), "he is on to her");
    }

    // One who is down, staggers, swims or sits using something does not look
    // at all (`update` returns first), however plainly she stands before
    // him: the log says that, not that he should notice.
    #[test]
    fn the_log_names_what_keeps_a_soldier_from_looking() {
        let physics = ground();
        let her = Vec3::new(0.0, crate::combat::TARGET_HEIGHT, 9.0);
        let job = UseJob {
            object: 3,
            seat: 0,
            entrance: Vec3::ZERO,
            reach: 0.6,
            seat_at: Vec3::ZERO,
            seat_yaw: 0.0,
            duration: 60.0,
            enter: None,
            idle: 0,
            exit: None,
        };
        let why = |set: &dyn Fn(&mut Npc)| {
            let post = Brain::Post { facing: 0.0 };
            let mut n = Npc::new(0, &rig(), Vec3::ZERO, 0.0, post, Some(1));
            n.character.position = Vec3::ZERO;
            (n.landed, n.soldier) = (true, true);
            set(&mut n);
            n.why_unnoticed(&physics, her)
        };
        assert!(why(&|_| ()).contains("he should notice"));
        // Only on his way to the seat, he still looks.
        let walks = why(&|n| n.using = Some((job, UsePhase::Walk(0.0))));
        assert!(walks.contains("he should notice"), "{walks}");
        for (what, said) in [
            (why(&|n| n.down = Some(Down::Subdued)), "down"),
            (why(&|n| n.using = Some((job, UsePhase::Sit))), "seated"),
            (why(&|n| n.stagger = Some(0)), "staggers"),
            (why(&|n| n.climbing = 1.0), "climbs"),
        ] {
            assert!(what.contains(said), "{what}");
            assert!(what.contains("does not look about"), "{what}");
        }
    }

    // 0x822F3F70: a person is seen at their stance height (1.6 m), so a
    // 1.45 m wall that hides their chest from him does not hide them.
    #[test]
    fn a_person_is_seen_at_their_stance_height_over_a_low_wall() {
        let mut physics = ground();
        let shape = CollisionShape::cuboid(Vec3::new(5.0, 0.725, 0.2));
        physics.add_static(
            StaticKey::Cell(3),
            &shape,
            Vec3::new(0.0, 0.725, 8.0),
            Quat::IDENTITY,
        );
        physics.step(1.0 / 60.0);
        let post = Brain::Post { facing: 0.0 };
        let mut n = Npc::new(0, &rig(), Vec3::ZERO, 0.0, post, Some(1));
        n.character.position = Vec3::ZERO;
        let feet = Vec3::new(0.0, 0.0, 10.0);
        assert!(!n.sees_past(&physics, feet + Vec3::Y * CHEST, true, None));
        assert!(n.sees_past(&physics, feet + Vec3::Y * SEEN_FROM, true, None));
    }

    // 0x822E53C0: a path sent by the scripts goes into the mover's trail
    // point by point, one within √0.3 m of the last left out.
    #[test]
    fn a_route_the_scripts_send_keeps_its_points_spaced() {
        let mut people = People::default();
        let a = Vec3::new(0.0, 0.0, 10.0);
        people.walk(1, vec![a, a + Vec3::X * 0.2, Vec3::new(3.0, 0.0, 12.0)]);
        assert_eq!(people.routes[&1], [a, Vec3::new(3.0, 0.0, 12.0)]);
    }

    // Playtest 8: the villa's waves stuck outside, on walls their paths
    // go over. A runner the scripts sent gets to the route's end through
    // a wall, and doesn't turn to fight on the way (she in sight).
    #[test]
    fn a_runner_the_scripts_sent_gets_past_a_wall_to_the_end() {
        let mut physics = ground();
        wall(&mut physics, 5.0, 20.0);
        let route = vec![Vec3::new(0.0, 0.0, 10.0), Vec3::new(3.0, 0.0, 12.0)];
        let mut people = People::default();
        people.kinds.push(kind("vz_hum_soldier", false));
        people.walk(1, route.clone());
        let spawns = [spawn(1, "VZ Soldier 01", 0.0)];
        let her = Vec3::new(0.0, 1.3, -6.0);
        for _ in 0..60 * 15 {
            people.update(&mut physics, &spawns, Vec3::ZERO, Some(her), 1.0 / 60.0);
        }
        let n = &people.npcs[0];
        let end = route[1];
        assert!(
            (n.character.position - end).with_y(0.0).length() < 1.0,
            "{}",
            n.character.position
        );
        assert!(people.checks.arrived.contains(&1));
        assert!(people.checks.stuck.is_empty(), "{:?}", people.checks);
    }

    // `HumanTurn`: told to face something he turns to it within 0.05 rad
    // and keeps facing it once the order is over; `HumanUse`: the end of
    // his way goes with the vehicle's door, at his own pace.
    #[test]
    fn an_order_turns_someone_and_steers_his_way() {
        let mut physics = ground();
        let mut people = People::default();
        people.kinds.push(kind("vz_hum_soldier", false));
        let spawns = [spawn(1, "VZ Soldier 01", 0.0)];
        let mut go = |people: &mut People, steps: usize| {
            for _ in 0..steps {
                people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
            }
        };
        go(&mut people, 60);
        let at = people.place_of(1).unwrap();
        let side = at + Vec3::X * 10.0;
        assert!(people.off_heading(1, side).unwrap() > 1.0);
        people.heed(1, side);
        go(&mut people, 120);
        assert!(people.off_heading(1, side).unwrap() <= crate::orders::FACED);
        people.release(1);
        go(&mut people, 60);
        assert!(people.off_heading(1, side).unwrap() <= crate::orders::FACED);

        people.walk(1, vec![at + Vec3::Z * 10.0]);
        let door = at + Vec3::new(6.0, 0.0, 6.0);
        let pace = people.hurry(1, |_| false);
        assert!(people.hurry(1, |_| true) > pace, "sprints after a fast one");
        people.steer(1, door, pace);
        go(&mut people, 60 * 12);
        let end = people.place_of(1).unwrap();
        assert!((end - door).with_y(0.0).length() < 1.5, "{end} for {door}");
        assert_eq!(people.take_route_ends().len(), 1);
    }

    // `HumanRun` and `HumanUse` look for a way (0x822BF7A8): sent to a
    // place behind a wall, he goes round its end, not through it.
    #[test]
    fn one_sent_behind_a_wall_goes_round_it() {
        let mut physics = ground();
        physics.add_static(
            StaticKey::Object(9),
            &CollisionShape::cuboid(Vec3::new(5.0, 2.5, 0.25)),
            Vec3::new(0.0, 1.5, 6.0),
            Quat::IDENTITY,
        );
        physics.step(1.0 / 60.0);
        let mut people = People::default();
        people.kinds.push(kind("vz_hum_soldier", false));
        let spawns = [spawn(1, "VZ Soldier 01", 0.0)];
        for _ in 0..60 {
            people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        }
        let at = people.place_of(1).unwrap();
        let to = Vec3::new(at.x, 0.0, 12.0);
        people.walk(1, vec![to]);
        let mut crossed = None;
        let mut ended = false;
        for _ in 0..60 * 20 {
            people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
            let p = people.place_of(1).unwrap();
            if p.z > 6.0 {
                crossed.get_or_insert(p.x);
            }
            ended |= !people.take_route_ends().is_empty();
        }
        let x = crossed.expect("he gets past the wall");
        assert!(x.abs() > 5.0, "through the wall at x {x:.1}");
        assert!(ended);
        let end = people.place_of(1).unwrap();
        assert!((end - to).with_y(0.0).length() < 1.0, "{end}");
    }

    // `Ai.RemoveGoal` with `Handle` 0 (OilCon001's executive, PmcCon003's
    // pursuers): one running a route stops and stands; one not yet in
    // play doesn't run it when they come; a follower keeps following.
    #[test]
    fn cleared_goals_stop_a_route_but_not_following() {
        let mut physics = ground();
        let mut people = People::default();
        people.kinds.push(kind("vz_hum_soldier", false));
        let far = Vec3::new(0.0, 0.0, 40.0);
        people.walk(1, vec![far]);
        let spawns = [spawn(1, "VZ Soldier 01", 0.0)];
        for _ in 0..60 {
            people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        }
        assert!(matches!(people.npcs[0].brain, Brain::Route { .. }));
        assert!(people.clear_goals(1));
        assert!(matches!(people.npcs[0].brain, Brain::Post { .. }));
        let at = people.npcs[0].character.position;
        for _ in 0..60 * 3 {
            people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        }
        let n = &people.npcs[0];
        // Running, three seconds would carry them some 10 m on; they slow
        // to a stand within a stride or so.
        assert!(
            (n.character.position - at).with_y(0.0).length() < 2.0,
            "stands: {} from {at}",
            n.character.position
        );
        assert!(!people.checks.arrived.contains(&1));
        assert!(!people.clear_goals(1), "nothing left to clear");

        // Sent before they come, cleared before they come.
        people.walk(2, vec![far]);
        assert!(people.clear_goals(2));
        assert!(!people.routes.contains_key(&2));

        // Following her is a role, not a goal.
        people.follow(1, Some(3.0), None);
        assert!(!people.clear_goals(1));
        assert!(matches!(people.npcs[0].brain, Brain::Follow { .. }));

        // With the role's settings (0x822D12A8): within its MaxDistance
        // nothing more; she drives off: in after her; past it: given up.
        let role = FollowRole {
            target: 1,
            min_distance: 10.0,
            move_distance: 12.0,
            max_distance: 50.0,
            priority: 2.7,
            idle_priority: -0.9,
            hard: false,
        };
        people.follow(1, Some(12.0), Some(role));
        let me = people.npcs[0].character.position;
        let off = |d: f32| Some((me + Vec3::X * d, false));
        assert!(people.follow_steps(off(40.0)).is_empty());
        assert_eq!(
            people.follow_steps(Some((me + Vec3::X * 5.0, true))),
            [(1, FollowStep::GetIn)]
        );
        assert_eq!(
            people.follow_steps(off(60.0)),
            [(1, FollowStep::End(m2_game::follow_role::TARGET_TOO_FAR))]
        );
        assert!(
            people.follow_steps(off(60.0)).is_empty(),
            "the role is over"
        );
    }

    // `Object.SetUnkillable`: hurt, never below 1 health (0x822889F8),
    // whether set before they come or while in play; let go, they die.
    #[test]
    fn the_unkillable_are_hurt_but_do_not_die() {
        let mut physics = ground();
        let mut people = People::default();
        people.kinds.push(kind("vz_hum_soldier", false));
        people.set_unkillable(1, true);
        let spawns = [spawn(1, "VZ Soldier 01", 0.0)];
        people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        let n = &mut people.npcs[0];
        assert!(n.unkillable);
        let hp = n.hp;
        assert!(!n.hurt(hp - 10.0, Vec3::ZERO));
        assert!((n.hp - 10.0).abs() < 1e-4, "hurt: {}", n.hp);
        assert!(!n.hurt(1000.0, Vec3::ZERO));
        assert!(n.alive);
        assert!((n.hp - UNKILLABLE_FLOOR).abs() < 1e-4);
        people.set_unkillable(1, false);
        assert!(people.npcs[0].hurt(5.0, Vec3::ZERO), "dies once let go");
    }

    // `Ai.SetState` (0x822D7800 sets a bit of the mind's flag word): an
    // `AiBehavior` switch set before they come, or while in play, is
    // theirs over the template's; a state that isn't a switch here is
    // left alone.
    #[test]
    fn the_scripts_ai_states_set_their_switches() {
        let mut physics = ground();
        let mut people = People::default();
        people.kinds.push(kind("vz_hum_soldier", false));
        assert!(people.set_ai_state(1, "Pacifist", true));
        assert!(!people.set_ai_state(1, "Vip", true));
        let spawns = [spawn(1, "VZ Soldier 01", 0.0)];
        people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        assert!(people.npcs[0].ai.flags.pacifist);
        assert!(people.set_ai_state(1, "nogrenades", true));
        assert!(people.npcs[0].ai.flags.no_grenades);
        people.set_ai_state(1, "Pacifist", false);
        people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        assert!(!people.npcs[0].ai.flags.pacifist);
        assert!(people.npcs[0].ai.flags.no_grenades);
    }

    // `Ai.LivingWorld` (0x822B1BD0): one at a post pushed more than 1 m
    // off their spot walks back to it; taken out of the living world
    // (`MrxFollow`), they stay where they were put.
    #[test]
    fn in_the_living_world_one_pushed_off_their_post_walks_back() {
        let pushed = |living: bool| {
            let mut physics = ground();
            let mut people = People::default();
            people.kinds.push(kind("vz_hum_soldier", false));
            if !living {
                people.set_living_world(1, false);
            }
            let spawns = [spawn(1, "VZ Soldier 01", 0.0)];
            for _ in 0..30 {
                people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
            }
            let n = &mut people.npcs[0];
            n.brain = Brain::Post { facing: 0.0 };
            n.flee = None;
            people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
            let spot = people.npcs[0].character.position;
            people.npcs[0].character.position += Vec3::new(3.0, 0.0, 0.0);
            for _ in 0..60 * 8 {
                people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
            }
            (people.npcs[0].character.position - spot)
                .with_y(0.0)
                .length()
        };
        let back = pushed(true);
        // Back within the 1 m, and no nearer: 0x822B1BD0 stops at its own
        // 1 m test, with no closer arrival.
        assert!((0.6..=1.0).contains(&back), "walked back: {back}");
        let stays = pushed(false);
        assert!(stays > 2.5, "stays: {stays}");
    }

    // No head count (0x82409B38): every soldier within 1.2 x 120 m of her
    // stands, none beyond.
    #[test]
    fn every_soldier_within_reach_stands_however_many() {
        let mut physics = ground();
        let mut people = People::default();
        people.kinds.push(kind("vz_hum_soldier", false));
        let spawns: Vec<SpawnPoint> = (0..160u32)
            .map(|i| spawn(100 + i, "VZ Soldier", i as f32 + 0.5))
            .collect();
        people.update(&mut physics, &spawns, Vec3::ZERO, None, 1.0 / 60.0);
        assert_eq!(people.npcs.len(), 144);
    }

    // Asleep past 1.2 x 120 + 7 m, and back with the health and at the
    // place they had (`RuntimeHealth` is no hibernation manager's). A
    // `Distance` of the scripts' holds them longer.
    #[test]
    fn a_soldier_out_of_reach_wakes_where_and_as_hurt_as_they_were() {
        let mut physics = ground();
        let mut people = People::default();
        people.kinds.push(kind("vz_hum_soldier", false));
        let spawns = [spawn(7, "VZ Soldier", 10.0)];
        let dt = 1.0 / 60.0;
        people.update(&mut physics, &spawns, Vec3::ZERO, None, dt);
        people.npcs[0].hp = 40.0;
        people.npcs[0].character.position = Vec3::new(20.0, 0.0, 5.0);
        let went = people.npcs[0].character.position;
        people.update(&mut physics, &spawns, Vec3::X * 170.0, None, dt);
        assert_eq!(people.npcs.len(), 1, "150 m: in the margin");
        people.update(&mut physics, &spawns, Vec3::X * 175.0, None, dt);
        assert!(people.npcs.is_empty(), "155 m");
        people.update(&mut physics, &spawns, Vec3::X * 166.0, None, dt);
        assert!(people.npcs.is_empty(), "146 m: not yet awake");
        people.update(&mut physics, &spawns, Vec3::X * 160.0, None, dt);
        assert_eq!(people.npcs.len(), 1);
        let n = &people.npcs[0];
        assert_eq!(n.hp, 40.0);
        assert_eq!(people.woken, 1);
        let off = (n.character.position - went).with_y(0.0).length();
        assert!(off < 0.5, "{off}");
        people.set_distances.insert(7, 300.0);
        people.npcs.clear();
        people.active.clear();
        people.update(&mut physics, &spawns, Vec3::X * 360.0, None, dt);
        assert_eq!(people.npcs.len(), 1, "the scripts' 300 m");
    }

    // A paratrooper (gravity x 0.2) made 20 m up falls from there, slower
    // than a man would, and the landing takes the deadly fall's damage
    // (a soldier's limits: 4 m or more), which the scripts hear.
    #[test]
    fn a_dropped_man_falls_slowly_and_the_landing_hurts() {
        let physics = ground();
        let mut rng = Rng::default();
        let mut npc = Npc::new(
            0,
            &rig(),
            Vec3::new(0.0, 20.0, 0.0),
            0.0,
            Brain::Post { facing: 0.0 },
            Some(7),
        );
        npc.hp = 150.0;
        npc.most_hp = 150.0;
        npc.dropped = true;
        npc.character.gravity = m2_engine::on_foot::scaled_gravity(9.8, 0.2);
        // One second in: 1.96 m/s² takes about a metre, not five.
        for _ in 0..60 {
            npc.update(&physics, &mut rng, None, 1.0 / 60.0);
        }
        let y = npc.character.position.y;
        assert!(!npc.landed && (18.5..19.5).contains(&y), "{y}");
        for _ in 0..60 * 10 {
            npc.update(&physics, &mut rng, None, 1.0 / 60.0);
        }
        assert!(npc.landed && !npc.dropped);
        assert!(!npc.alive && npc.hp <= 0.0, "{}", npc.hp);
        // The fall's doing, not hers.
        assert!(!npc.killed_by_her && !npc.hurt_by_her);
        let mut people = People::default();
        people.npcs.push(npc);
        assert_eq!(people.take_health_changes(), [(7, 0.0)]);
        assert!(people.take_health_changes().is_empty());
    }

    // One dropped over the sea comes down in it unhurt, however far he
    // fell: in the water there is no landing to hurt him, so his chute is
    // never shed (why the paradrop check drops over dry ground).
    #[test]
    fn a_man_dropped_into_the_sea_lands_unhurt() {
        let mut physics = ground();
        physics.set_water(5.0);
        let mut rng = Rng::default();
        let mut npc = Npc::new(
            0,
            &rig(),
            Vec3::new(0.0, 60.0, 0.0),
            0.0,
            Brain::Post { facing: 0.0 },
            Some(8),
        );
        npc.dropped = true;
        npc.character.gravity = m2_engine::on_foot::scaled_gravity(9.8, 0.2);
        for _ in 0..60 * 12 {
            npc.update(&physics, &mut rng, None, 1.0 / 60.0);
        }
        assert!(npc.landed && !npc.dropped);
        assert!(npc.character.position.y < 5.0 + 0.5);
        assert!(npc.alive, "no landing hurt him: {}", npc.hp);
        let mut people = People::default();
        people.npcs.push(npc);
        assert!(people.take_health_changes().is_empty());
    }

    // The fall rule by distance, for one walking: under 2 m nothing,
    // under 3 m 10, under 4 m 50 (a soldier's limits).
    #[test]
    fn a_fall_costs_a_soldier_by_how_far_it_was() {
        let mut npc = Npc::new(
            0,
            &rig(),
            Vec3::ZERO,
            0.0,
            Brain::Post { facing: 0.0 },
            Some(1),
        );
        npc.hp = 100.0;
        assert!(!npc.land(1.9));
        assert_eq!(npc.hp, 100.0);
        assert!(!npc.land(2.5));
        assert_eq!(npc.hp, 90.0);
        assert!(!npc.land(3.5));
        assert_eq!(npc.hp, 40.0);
        assert!(npc.land(4.0));
        assert!(!npc.alive);
    }

    // Shot below his full health he is reported; one never hurt is not.
    // Flagged by gunfire, a civilian flees at their brain's choices with
    // a 60% chance, for 25 to 35 s, 50 m away first; their panic spreads
    // within 10 m once the forced block's 10 s are up, and others within
    // 30 m stop to watch. Seen without a break past their level's limit,
    // the flee ends (0x82301360, 0x823013D0, 0x82301428, 0x82301500).
    #[test]
    fn a_frightened_civilian_flees_and_others_watch() {
        let mut people = People::default();
        let stroll = Brain::Wander {
            home: Vec3::ZERO,
            target: Vec3::ZERO,
            wait: 100.0,
        };
        for x in [0.0, 6.0, 25.0, 60.0] {
            let mut n = Npc::new(0, &rig(), Vec3::new(x, 1.0, 0.0), 0.0, stroll.clone(), None);
            n.landed = true;
            n.last_hp = n.hp;
            people.npcs.push(n);
        }
        people.alert_civilians(Vec3::new(-5.0, 0.0, 0.0), 20.0, true);
        assert!(people.npcs[0].panic_flag.is_some() && people.npcs[1].panic_flag.is_some());
        assert!(people.npcs[2].panic_flag.is_none());
        // Spreading is unforced: ignored for 10 s after the shot.
        people.alert_civilians(Vec3::new(25.0, 0.0, 0.0), 10.0, false);
        assert!(people.npcs[2].panic_flag.is_none());
        let dt = 0.1;
        for _ in 0..40 {
            people.panic_step(Vec3::new(0.0, 0.0, -500.0), dt);
        }
        let run = people.npcs[0]
            .panic_run
            .expect("flees within 4 s at 60% a choice");
        let (target, left) = people.npcs[0].flee.unwrap();
        assert!((25.0..=35.0).contains(&(left + run.age)), "{left}");
        assert!((target - people.npcs[0].character.position).length() > 40.0);
        // The one 25 m off watches.
        assert!(people.npcs[2].watching.is_some());
        assert!(people.npcs[3].watching.is_none(), "60 m: too far");
        // Seen close up (level 3, in the camera's cone) for over 15 s
        // without a break, the flee ends.
        let eye = Vec3::new(0.0, 1.0, -5.0);
        people.panic_view = Some((eye, (people.npcs[0].character.position - eye).normalize()));
        for _ in 0..160 {
            people.panic_step(eye, dt);
        }
        assert_eq!(people.npcs[0].flee.map(|f| f.1), Some(0.0));
    }

    #[test]
    fn the_scripts_hear_health_only_as_it_changes() {
        let mut people = People::default();
        for e in [1, 2] {
            let mut n = Npc::new(
                0,
                &rig(),
                Vec3::ZERO,
                0.0,
                Brain::Post { facing: 0.0 },
                Some(e),
            );
            n.hp = 150.0;
            n.most_hp = 150.0;
            people.npcs.push(n);
        }
        assert!(people.take_health_changes().is_empty());
        people.npcs[1].hurt(30.0, Vec3::ZERO);
        assert_eq!(people.take_health_changes(), [(2, 120.0)]);
        assert!(people.take_health_changes().is_empty());
    }

    // A soldier delivery's rider, made 36 m up with the helicopter and
    // seated at once, rides out of play; set out at the exit on the
    // ground they come in there, stood; set out high they fall.
    #[test]
    fn a_rider_made_in_their_seat_comes_in_at_the_exit() {
        let mut people = People::default();
        let made = |entity| SpawnPoint {
            entity,
            name: "OC Soldier".into(),
            template: None,
            position: Vec3::new(0.0, 46.0, 0.0),
            rotation: Quat::IDENTITY,
            route: Vec::new(),
            layer: None,
            static_layer: false,
            model: None,
            list: Vec::new(),
            ai: None,
            gun: None,
            launcher: None,
            cycle: None,
            path_count: 0,
            rules: None,
            distance: 120.0,
            owner_distance: 120.0,
        };
        people.scripted_spawn(made(5), None);
        people.scripted_spawn(made(6), None);
        assert!(people.seat_made(5) && people.seat_made(6));
        assert_eq!(people.aboard.len(), 2);
        // They ride their helicopter, not her vehicle: not among those
        // riding with her, so not set out at her side (ChiCon051).
        assert!(people.aboard().is_empty());
        // Not one the scripts made: not seated so.
        assert!(!people.seat_made(7));
        // One already in play is not either (boarded as a follower is).
        people.scripted_spawn(made(8), None);
        people.active.insert(8);
        assert!(!people.seat_made(8));

        let exit = Vec3::new(3.0, 10.0, 1.0);
        assert!(people.set_out(5, exit, false));
        assert!(!people.aboard.contains(&5));
        assert_eq!(people.moved.get(&5), Some(&exit));
        assert!(!people.drops.contains_key(&5));
        assert!(people.set_out(6, exit + Vec3::Y * 5.0, true));
        assert_eq!(people.drops.get(&6), Some(&1.0));
        // Only once.
        assert!(!people.set_out(5, exit, false));

        // Killed aboard (their helicopter died): off the aboard list,
        // never set out and never in play.
        people.scripted_spawn(made(9), None);
        assert!(people.seat_made(9));
        people.script_kill(&mut Physics::new(), 9, false);
        assert!(!people.aboard.contains(&9));
        assert!(people.killed.contains(&9));
        assert!(!people.set_out(9, exit, false));

        // Killed aboard but set out at the exit first (0x822A1280 before
        // the kill): they come into play there, dead.
        people.scripted_spawn(made(11), None);
        assert!(people.seat_made(11));
        assert!(!people.killed_at_exit(11), "still aboard");
        assert!(people.set_out(11, exit, false));
        assert!(people.killed_at_exit(11));
        assert!(people.dead_in.contains(&11));
        assert!(!people.killed.contains(&11), "they come in, as a body");
    }

    // OilCon002's hostage, told into the kidnappers' van as he is made and
    // before he is in play; the nightly's officer, on foot by his
    // helicopter: each was set down at her side 15 s later.
    #[test]
    fn those_in_a_vehicle_not_hers_are_not_set_down_with_her() {
        let mut physics = ground();
        let mut people = People::default();
        people.npcs.push(Npc::new(
            0,
            &rig(),
            Vec3::ZERO,
            0.0,
            Brain::Post { facing: 0.0 },
            Some(4),
        ));
        people.active.insert(4);
        for g in [4, 5] {
            people.ride_elsewhere(&mut physics, g, Vec3::ZERO);
        }
        assert!(people.npcs.is_empty());
        assert!(people.aboard().is_empty());
        for g in [4, 5] {
            assert!(people.set_out(g, Vec3::X, false));
            assert_eq!(people.put_at(g), Some(Vec3::X));
        }
    }

    // `Object.Remove` of a person the scripts made (the paratrooper
    // shedding his chute): he goes from play and does not come again.
    #[test]
    fn a_person_the_scripts_remove_goes() {
        let mut people = People::default();
        people.scripted_spawn(
            SpawnPoint {
                entity: 9,
                name: "Allied Paratrooper".into(),
                template: None,
                position: Vec3::new(0.0, 100.0, 0.0),
                rotation: Quat::IDENTITY,
                route: Vec::new(),
                layer: None,
                static_layer: false,
                model: None,
                list: Vec::new(),
                ai: None,
                gun: None,
                launcher: None,
                cycle: None,
                path_count: 0,
                rules: None,
                distance: 120.0,
                owner_distance: 120.0,
            },
            Some(0.2),
        );
        assert_eq!(people.drops.get(&9), Some(&0.2));
        people.npcs.push(Npc::new(
            0,
            &rig(),
            Vec3::ZERO,
            0.0,
            Brain::Post { facing: 0.0 },
            Some(9),
        ));
        people.active.insert(9);
        people.scripted_gone(None, 9);
        assert!(people.npcs.is_empty() && people.scripted.is_empty());
        assert!(!people.active.contains(&9) && people.drops.is_empty());
    }

    // Playtest 8: soldiers stood under the sea. Placed over water whose
    // floor is the sea bed (a dock not in yet), they don't land; and a
    // patrol into the sea stops at its edge.
    #[test]
    fn nobody_lands_on_the_sea_bed_or_walks_out_into_the_sea() {
        let mut physics = ground();
        physics.set_water(2.0);
        let mut rng = Rng::default();
        let mut npc = Npc::new(
            0,
            &rig(),
            Vec3::new(0.0, 3.0, 0.0),
            0.0,
            Brain::Post { facing: 0.0 },
            Some(1),
        );
        for _ in 0..30 {
            npc.update(&physics, &mut rng, None, 1.0 / 60.0);
        }
        assert!(!npc.landed);
        // A shore: dry ground at 0 for z < 5, the sea bed 3 m down
        // beyond, the sea at -1.
        let mut physics = Physics::new();
        let floor = |p: &mut Physics, key: u32, z0: f32, z1: f32, y: f32| {
            let v = [
                Vec3::new(-50.0, y, z0),
                Vec3::new(50.0, y, z0),
                Vec3::new(50.0, y, z1),
                Vec3::new(-50.0, y, z1),
            ];
            let shape = CollisionShape::mesh(&v, &[[0, 2, 1], [0, 3, 2]]).unwrap();
            p.add_static(StaticKey::Cell(key), &shape, Vec3::ZERO, Quat::IDENTITY);
        };
        floor(&mut physics, 1, -50.0, 5.0, 0.0);
        floor(&mut physics, 2, 5.0, 50.0, -3.0);
        physics.step(1.0 / 60.0);
        physics.set_water(-1.0);
        let brain = Brain::Patrol {
            route: vec![Vec3::ZERO, Vec3::new(0.0, -3.0, 20.0)],
            next: 1,
            step: 1,
            wait: 0.0,
        };
        let mut npc = Npc::new(0, &rig(), Vec3::new(0.0, 0.5, 0.0), 0.0, brain, Some(2));
        for _ in 0..60 * 10 {
            npc.update(&physics, &mut rng, None, 1.0 / 60.0);
        }
        assert!(npc.landed);
        let p = npc.character.position;
        assert!(p.y >= -1.0 - WET && p.z < 6.0, "{p}");
    }

    #[test]
    fn people_drop_from_where_they_are_placed() {
        // As the 360 makes them (0x823FE2A0, 0x821831B0): where placed,
        // then down; a fall from up there hurts as any other.
        let physics = ground();
        let mut rng = Rng::default();
        let mut placed = |y: f32| {
            let mut npc = Npc::new(
                0,
                &rig(),
                Vec3::new(0.0, y, 0.0),
                0.0,
                Brain::Post { facing: 0.0 },
                Some(1),
            );
            npc.update(&physics, &mut rng, None, 1.0 / 60.0);
            assert!(npc.landed);
            let first = npc.character.position.y;
            for _ in 0..60 * 4 {
                npc.update(&physics, &mut rng, None, 1.0 / 60.0);
            }
            (first, npc)
        };
        // A step up: placed there, not snapped, down unhurt.
        let (first, npc) = placed(1.0);
        assert!(first > 0.9, "{first}");
        assert!(
            npc.character.position.y < 0.1,
            "{}",
            npc.character.position.y
        );
        assert_eq!(npc.hp, 100.0);
        // A storey and a half up (human limits 2, 3, 4 m): a heavy fall.
        let (_, npc) = placed(3.5);
        assert_eq!(npc.hp, 50.0);
        assert_eq!(npc.placed.map(|(above, _)| above), Some(3.5));
        // Into the ground: lifted onto it.
        let (first, npc) = placed(-0.5);
        assert!((0.0..0.1).contains(&first), "{first}");
        assert_eq!(npc.hp, 100.0);
    }

    // Placed with something over them within the 2 m the look for the
    // ground starts from: under a roof they can stand under they stay on
    // the floor; what leaves no room to stand is ground they were placed
    // into, and they are lifted onto it, as before.
    #[test]
    fn someone_placed_under_a_roof_stays_under_it() {
        let placed = |under: f32, y: f32| {
            let mut physics = ground();
            physics.add_static(
                StaticKey::Entity(5),
                &CollisionShape::cuboid(Vec3::new(2.0, 0.03, 2.0)),
                Vec3::Y * (under + 0.03),
                Quat::IDENTITY,
            );
            physics.step(1.0 / 60.0);
            let mut rng = Rng::default();
            let post = Brain::Post { facing: 0.0 };
            let mut npc = Npc::new(0, &rig(), Vec3::Y * y, 0.0, post, Some(1));
            for _ in 0..120 {
                npc.update(&physics, &mut rng, None, 1.0 / 60.0);
            }
            assert!(npc.landed && npc.hp == 100.0);
            npc.character.position.y
        };
        for y in [-0.3, 0.0, 0.02, 0.05, 0.4] {
            for under in [1.85, 1.9, 1.93, 2.5] {
                let at = placed(under, y);
                assert!((-0.01..0.1).contains(&at), "roof {under}, put at {y}: {at}");
            }
            let on = placed(0.8, y);
            assert!((0.8..1.0).contains(&on), "no room, put at {y}: {on}");
        }
    }

    // 0x82302D90: two strollers coming at each other within 2 m stop and
    // chat 10 s, then stroll on, not to chat again for at least 10 s.
    #[test]
    fn strollers_who_meet_stop_to_chat_then_walk_on() {
        let stroll = |x: f32, v: f32| {
            let mut n = Npc::new(
                0,
                &rig(),
                Vec3::new(x, 0.0, 0.0),
                0.0,
                Brain::Wander {
                    home: Vec3::ZERO,
                    target: Vec3::new(-x * 10.0, 0.0, 0.0),
                    wait: 0.0,
                },
                None,
            );
            n.soldier = false;
            n.faction = None;
            n.character.velocity = Vec3::new(v, 0.0, 0.0);
            n
        };
        let mut people = People {
            npcs: vec![stroll(-0.8, 1.0), stroll(0.8, -1.0), stroll(5.0, -1.0)],
            ..Default::default()
        };
        people.chat(0.1);
        assert!(people.npcs[0].chat.is_some() && people.npcs[1].chat.is_some());
        assert!(people.npcs[2].chat.is_none());
        let mut ticks = 0;
        while people.npcs[0].chat.is_some() {
            people.chat(0.1);
            ticks += 1;
            assert!(ticks < 200);
        }
        assert!((99..=101).contains(&ticks), "{ticks}");
        assert!(people.npcs[1].chat.is_none());
        assert!(people.npcs[0].chat_ready >= 10.0);
        people.chat(0.1);
        assert!(people.npcs[0].chat.is_none(), "not again at once");
    }

    // 0x82301990: a casualty spreads panic within 10 m; up again, the
    // casualty panics too.
    #[test]
    fn a_civilian_casualty_panics_those_near_and_runs_once_up() {
        let civ = |x: f32| {
            let mut n = Npc::new(
                0,
                &rig(),
                Vec3::new(x, 0.0, 0.0),
                0.0,
                Brain::Post { facing: 0.0 },
                Some(4),
            );
            n.hp = 1000.0;
            n.soldier = false;
            n.faction = None;
            n
        };
        let mut people = People {
            npcs: vec![civ(0.0), civ(8.0), civ(15.0)],
            ..Default::default()
        };
        people.npcs[0].hurt(120.0, Vec3::new(0.0, 0.0, 3.0));
        // Knocked down on the next update ([`People::casualties_down`]).
        people.casualties_down(&mut m2_game::script_math::EngineRng::default());
        assert!(people.npcs[0].down.is_some());
        people.spread_casualty_panic();
        assert!(people.npcs[1].flees(), "8 m off: panics");
        assert!(!people.npcs[2].flees(), "15 m off: calm");
        // Up again, they run from where the hit came from (behind them).
        let n = &mut people.npcs[0];
        assert!(!n.flees());
        for _ in 0..60 * 20 {
            n.update_down(1.0 / 60.0);
            if n.down.is_none() {
                break;
            }
        }
        assert!(n.down.is_none());
        assert!(n.flees());
        let (target, _) = n.flee.unwrap();
        assert!(target.z > 0.0, "{target}");
    }

    /// A civilian's casualty meter (0x822D9990): hits that take it under
    /// 1 of its 100 knock them down for about 5 s; a soldier has none.
    #[test]
    fn a_civilian_worn_down_is_knocked_down_and_a_soldier_is_not() {
        let mut n = Npc::new(
            0,
            &rig(),
            Vec3::ZERO,
            0.0,
            Brain::Post { facing: 0.0 },
            Some(4),
        );
        n.hp = 1000.0;
        n.soldier = false;
        n.faction = None;
        n.hurt(60.0, Vec3::ZERO);
        assert!(n.down.is_none() && n.casualty.is_none());
        n.hurt(39.5, Vec3::ZERO);
        // A casualty at once; knocked down on the next update, by the
        // engine's stream.
        assert!(n.casualty.is_some() && n.casualty_down && n.down.is_none());
        let mut people = People::default();
        people.npcs.push(n);
        let mut rng = m2_game::script_math::EngineRng::default();
        people.casualties_down(&mut rng);
        let n = &people.npcs[0];
        assert!(n.down.is_some() && !n.casualty_down, "{}", n.civ_meter);
        assert!(n.knocked_for.is_some_and(|s| (4.0..=6.0).contains(&s)));
        let mut s = Npc::new(
            0,
            &rig(),
            Vec3::ZERO,
            0.0,
            Brain::Post { facing: 0.0 },
            Some(5),
        );
        s.hp = 1000.0;
        s.soldier = true;
        s.hurt(200.0, Vec3::ZERO);
        assert!(s.down.is_none() && !s.casualty_down);
    }

    /// A standing civilian at `x` with `hp` health, spawn `x`.
    fn civ_at(x: f32, hp: f32) -> Npc {
        let post = Brain::Post { facing: 0.0 };
        let at = Vec3::new(x, 0.0, 0.0);
        let mut n = Npc::new(0, &rig(), at, 0.0, post, Some(x as u32 + 1));
        n.landed = true;
        n.soldier = false;
        n.faction = None;
        n.hp = hp;
        n.last_hp = hp;
        n
    }

    // #1641: the 360 runs the casualty meter before it takes the health
    // (0x82289A24, then 0x82289CE0), so a civilian killed is a casualty
    // and those within 10 m panic (0x82301990). The dead are not knocked
    // down and count once.
    #[test]
    fn a_civilian_killed_is_one_casualty_and_those_near_panic() {
        let mut people = People {
            npcs: vec![civ_at(0.0, 100.0), civ_at(6.0, 100.0), civ_at(25.0, 100.0)],
            ..Default::default()
        };
        people.npcs[0].shot_by_army(0.0, Vec3::ZERO, 9);
        people.npcs[0].hurt(30.0, Vec3::ZERO);
        assert_eq!(people.npcs[0].civ_meter, 70.0);
        assert!(people.take_casualties().is_empty(), "only hurt");
        people.npcs[0].how = How::Shot;
        assert!(people.npcs[0].hurt(80.0, Vec3::new(0.0, 0.0, 3.0)));
        let got = people.take_casualties();
        assert_eq!(got.len(), 1);
        let c = &got[0];
        assert!(c.by_her && c.killed && c.how == How::Shot);
        assert_eq!((c.spawn, c.fled), (Some(1), 1));
        assert!(people.npcs[1].flees() && !people.npcs[2].flees());
        people.casualties_down(&mut m2_game::script_math::EngineRng::default());
        assert!(people.npcs[0].down.is_none());
        people.npcs[0].hurt(50.0, Vec3::ZERO);
        assert!(people.take_casualties().is_empty(), "hit again dead");
    }

    // The attacker is the hit's (0x822F1FB0), not whoever hurt them
    // before: a soldier's kill of one she grazed is not hers. Nor is a
    // scripts' kill a casualty at all: it makes no damage event.
    #[test]
    fn a_casualty_is_to_the_account_of_the_hit_that_made_it() {
        let mut people = People {
            npcs: vec![civ_at(0.0, 100.0), civ_at(30.0, 100.0), civ_at(60.0, 100.0)],
            ..Default::default()
        };
        people.npcs[0].hurt(10.0, Vec3::ZERO);
        assert!(people.npcs[0].shot_by_army(500.0, Vec3::ZERO, 9));
        people.npcs[1].how = How::Blast;
        assert!(people.npcs[1].hurt_by_nobody(500.0));
        people.script_kill(&mut ground(), 61, false);
        assert!(!people.npcs[2].alive);
        let got: Vec<_> = people.take_casualties();
        let got: Vec<_> = got.iter().map(|c| (c.spawn, c.by_her)).collect();
        assert_eq!(got, [(Some(1), false), (Some(31), false)]);
        // Her kill stays hers when something else strikes the body in the
        // same frame.
        let mut n = civ_at(0.0, 100.0);
        n.hurt(200.0, Vec3::ZERO);
        let was = n.account();
        n.hurt(5.0, Vec3::ZERO);
        n.casualty_not_hers(was);
        assert!(n.casualty.is_some_and(|c| c.by_her));
        // Worn down by a soldier and killed in the same frame: whose the
        // killing hit is.
        for hers in [true, false] {
            let mut n = civ_at(0.0, 150.0);
            n.shot_by_army(120.0, Vec3::ZERO, 9);
            if hers {
                n.how = How::Blow;
                assert!(n.hurt(100.0, Vec3::ZERO));
            } else {
                assert!(n.shot_by_army(100.0, Vec3::ZERO, 9));
            }
            let c = n.casualty.expect("a casualty");
            assert_eq!((c.by_her, c.killed), (hers, true));
            assert_eq!(c.how, if hers { How::Blow } else { How::Shot });
        }
        // Worn down by her and killed by a soldier: hers still.
        let mut n = civ_at(0.0, 150.0);
        n.hurt(120.0, Vec3::ZERO);
        assert!(n.shot_by_army(100.0, Vec3::ZERO, 9));
        assert!(n.casualty.is_some_and(|c| c.by_her && c.killed));
    }

    // Worn down and told once; the death after it is not told again. One
    // a soldier wore down and she then killed is hers. One down whose
    // meter stands still (0x822D9990's limp test) is told as they die.
    #[test]
    fn a_civilian_costs_her_once_however_they_die() {
        let mut people = People {
            npcs: vec![civ_at(0.0, 150.0), civ_at(30.0, 150.0), civ_at(60.0, 100.0)],
            ..Default::default()
        };
        people.npcs[0].hurt(120.0, Vec3::ZERO);
        people.npcs[1].shot_by_army(120.0, Vec3::ZERO, 9);
        people.npcs[2].hurt(40.0, Vec3::ZERO);
        people.npcs[2].knock_down_for(5.0, Vec3::ZERO);
        let got = people.take_casualties();
        let got: Vec<_> = got.iter().map(|c| (c.spawn, c.by_her, c.killed)).collect();
        assert_eq!(got, [(Some(1), true, false), (Some(31), false, false)]);
        for n in &mut people.npcs {
            assert!(n.hurt(500.0, Vec3::ZERO));
        }
        let got = people.take_casualties();
        let got: Vec<_> = got.iter().map(|c| (c.spawn, c.by_her, c.killed)).collect();
        assert_eq!(got, [(Some(31), true, true), (Some(61), true, true)]);
    }

    // Each way of being struck, by the game's own path for it: her car
    // (knocked down, then killed), another's car, a blast.
    #[test]
    fn a_run_over_and_a_blast_make_casualties_too() {
        let bounds = (Vec3::new(-1.0, 0.0, -2.0), Vec3::new(1.0, 1.5, 2.0));
        let car = (Mat4::IDENTITY, Vec3::new(0.0, 0.0, 10.0), bounds, 1000.0);
        for hers in [true, false] {
            let mut people = People {
                npcs: vec![civ_at(0.0, 100.0), civ_at(8.0, 100.0)],
                ..Default::default()
            };
            people.npcs[0].character.position = Vec3::new(0.3, 0.0, 1.5);
            people.her_car = hers.then_some(0);
            people.traffic(&[car], None);
            assert!(!people.npcs[0].alive);
            let got = people.take_casualties();
            assert_eq!(got.len(), 1);
            assert_eq!((got[0].how, got[0].by_her), (How::RunOver, hers));
            assert!(people.npcs[1].flees());
        }
        let mut n = civ_at(0.0, 100.0);
        n.hurt_by_blast(200.0, Vec3::ZERO, None, Vec3::X);
        let c = n.casualty.expect("a casualty");
        assert_eq!((c.how, c.by_her, c.killed), (How::Blast, true, true));
    }

    // The scripts' placed characters are no civilians without a label to
    // say so; nor is a soldier.
    #[test]
    fn the_scripts_people_and_soldiers_are_no_casualties() {
        let mut held = civ_at(0.0, 100.0);
        held.held = true;
        let mut soldier = civ_at(5.0, 100.0);
        soldier.soldier = true;
        let mut labelled = civ_at(10.0, 100.0);
        labelled.held = true;
        labelled.civ_label = Some(true);
        for (n, made) in [(held, false), (soldier, false), (labelled, true)] {
            let mut people = People {
                npcs: vec![n],
                ..Default::default()
            };
            assert!(people.npcs[0].hurt(150.0, Vec3::ZERO));
            assert_eq!(!people.take_casualties().is_empty(), made);
        }
    }

    // civilians.md: everyone within 20 m of an impact says `Impact` and of
    // a shot 0x937AB3BB (0x823052A0, 0x82305438), from their own
    // template's table; one hurt says `Damage` of themselves, one killed
    // `Destroy`; all within 50 m of her.
    #[test]
    fn civilians_cry_out_from_their_own_tables() {
        use m2_assets::chatter::{ChatterLine, ChatterSet, ChatterTable, NO_KEY};
        use m2_engine::chatter_lines::{DAMAGE, DESTROY, TargetWord};
        let me = TargetWord::Myself.hash();
        let n = NO_KEY;
        let set = |event, target, id| ChatterSet {
            keys: [event, target, n, n, n, n],
            lines: vec![ChatterLine {
                id,
                weight: 1.0,
                missions: [0; 3],
                flags: 0x19,
                second: 100.0,
            }],
        };
        let mut people = People {
            npcs: vec![civ_at(0.0, 100.0), civ_at(10.0, 100.0), civ_at(30.0, 100.0)],
            kind_chatter: vec![Some(ChatterTable {
                version: 3,
                sets: vec![
                    set(SHOT_CHATTER, n, 1),
                    set(IMPACT_CHATTER, n, 2),
                    set(DAMAGE, me, 3),
                    set(DESTROY, me, 4),
                ],
            })],
            her_now: Some(Vec3::ZERO),
            ..Default::default()
        };
        people.fright(Vec3::ZERO, SHOT_CHATTER);
        assert_eq!(
            posted(&mut people),
            [(0, SHOT_CHATTER, vec![1]), (1, SHOT_CHATTER, vec![1])]
        );
        // An impact by the far one, however far the shooter.
        people.fright(Vec3::new(35.0, 40.0, 0.0), IMPACT_CHATTER);
        assert_eq!(posted(&mut people), [(2, IMPACT_CHATTER, vec![2])]);
        assert!(people.npcs[2].panic_flag.is_some());
        people.npcs[0].hurt(20.0, Vec3::ZERO);
        people.npcs[1].hurt(200.0, Vec3::ZERO);
        let c = people.take_casualties();
        assert_eq!(
            posted(&mut people),
            [(0, DAMAGE, vec![3]), (1, DESTROY, vec![4])]
        );
        assert!(c.len() == 1 && c[0].cried);
        // Struck by a car: one line, the contact's.
        people.npcs[0].hurt(1.0, Vec3::ZERO);
        people.remark_struck(&[(0, 0)]);
        people.take_casualties();
        assert_eq!(posted(&mut people), [(0, DAMAGE, vec![3])]);
        people.her_now = Some(Vec3::new(0.0, 0.0, 60.0));
        people.fright(Vec3::ZERO, SHOT_CHATTER);
        assert!(posted(&mut people).is_empty(), "out of her hearing");
    }

    // Playtest 2026-12-29, 24: only `VZ Soldier` names a chatter table
    // itself; the other armies' people speak by their looks (0x8222D618).
    #[test]
    fn a_soldier_speaks_from_the_table_his_looks_give() {
        use m2_assets::chatter::{ChatterLine, ChatterSet, ChatterTable, NO_KEY};
        use m2_engine::chatter_lines::VoicesByLook;
        let table = |id| ChatterTable {
            version: 3,
            sets: vec![ChatterSet {
                keys: [SHOT_CHATTER, NO_KEY, NO_KEY, NO_KEY, NO_KEY, NO_KEY],
                lines: vec![ChatterLine {
                    id,
                    weight: 1.0,
                    missions: [0; 3],
                    flags: 0x19,
                    second: 100.0,
                }],
            }],
        };
        let mut oc = kind("OC Soldier", true);
        // Two heads, nodes 1 and 2, of a mixer with one profile.
        oc.model.looks = Some(m2_engine::Looks::by_hand(&[0x41, 0x2a], 0xfd7f).into());
        let model = oc.model.hash;
        let mut people = People {
            voices: VoicesByLook::from_rows([
                [model, 0xfd7f, 0x41, 0x905e],
                [model, 0xfd7f, 0x2a, 0xfdbb],
            ]),
            mixer_profiles: [("oc soldier".to_owned(), 0xfd7f)].into(),
            her_now: Some(Vec3::ZERO),
            ..Default::default()
        };
        people.add_kind(oc);
        let mut templates = m2_engine::Templates {
            voices: people.voices.clone(),
            ..Default::default()
        };
        templates.chatter_tables = [(0x905e, table(1)), (0xfdbb, table(2))].into();
        people.set_chatter(&templates);
        for (hidden, line) in [([true, false], 2), ([false, true], 1)] {
            people.npcs.clear();
            assert!(people.put_out(
                "OC Soldier",
                Some(1),
                Some(hidden.into()),
                Vec3::X,
                Vec3::ZERO
            ));
            people.npcs[0].faction = Some("Oil");
            let facts = m2_engine::chatter_lines::Facts::default();
            assert!(
                people.post(0, SHOT_CHATTER, &facts, None, 25.0, 0),
                "{line}"
            );
            assert_eq!(posted(&mut people), [(0, SHOT_CHATTER, vec![line])]);
        }
    }

    // Inferred: held in the seat, one who panicked never ran (PR 1654).
    #[test]
    fn a_seated_civilian_who_panics_gets_up_and_runs() {
        let physics = ground();
        let seat = m2_engine::spawner_look::Seat {
            at: Vec3::new(0.0, 1.0, 0.0),
            turn: Quat::IDENTITY,
            progress: 1.0,
        };
        let mut n = civ_at(0.0, 100.0);
        n.character.position.y = 1.0;
        n.seat = Some(seat);
        let mut rng = Rng::default();
        for _ in 0..30 {
            n.update(&physics, &mut rng, None, 1.0 / 30.0);
        }
        assert!(n.seat.is_some(), "calm: still seated");
        let sat = n.character.position;
        n.start_panic_run(Vec3::new(-5.0, 1.0, 0.0), 30.0);
        for _ in 0..30 {
            n.update(&physics, &mut rng, None, 1.0 / 30.0);
        }
        assert!(n.seat.is_none());
        let moved = (n.character.position - sat).with_y(0.0);
        assert!(moved.length() > 1.0 && moved.x > 0.0, "{moved}");
    }

    /// A path spawner's person starts on its route's curve: at the ends
    /// for 0 and 1, and on a straight route on its line.
    #[test]
    fn a_route_point_is_on_the_routes_curve() {
        let route = [
            Vec3::ZERO,
            Vec3::new(10.0, 0.0, 0.0),
            Vec3::new(30.0, 0.0, 0.0),
        ];
        assert_eq!(route_point(&route, 0.0), (Vec3::ZERO, 0));
        let (p, i) = route_point(&route, 1.0);
        assert!((p - route[2]).length() < 1e-4 && i == 1, "{p} {i}");
        let (p, _) = route_point(&route, 0.5);
        assert!(
            p.y.abs() < 1e-5 && p.z.abs() < 1e-5 && p.x > 0.0 && p.x < 30.0,
            "{p}"
        );
    }

    /// Knocked down for 0.5 s with no limp body (so settled at once):
    /// the fall (0.30 s), the time down, the get-up (0.93 s) to `Upright`
    /// `Idle`, measured by stepping as the game does.
    #[test]
    fn a_knockdown_takes_the_fall_the_time_down_and_the_getup() {
        let mut n = Npc::new(
            0,
            &rig(),
            Vec3::ZERO,
            0.0,
            Brain::Post { facing: 0.0 },
            None,
        );
        n.knock_down_for(0.5, Vec3::ZERO);
        let dt = 1.0 / 60.0;
        let mut t = 0.0;
        while n.down.is_some() && t < 30.0 {
            n.update_down(dt);
            t += dt;
        }
        eprintln!("down to idle: {t:.2} s");
        let want = down_to_idle(FALL_SECONDS, 0.5, 0.0, GETUP_SECONDS);
        assert!((t - want).abs() < 2.5 * dt, "{t} against {want}");
    }

    /// The three Xenia ditches (getupa, b, c): the limp body let her up
    /// 1.03, 1.76 and 2.36 s after `KnockedDown`, and she was in
    /// `Upright` `Idle` 2.30, 3.05 and 3.64 s after going limp (average
    /// 3.00). The chain gives each within a frame or two (the game's
    /// state changes land on its 30 Hz think).
    #[test]
    fn the_xenia_knockdowns_take_as_long() {
        let runs = [(1.03, 2.30), (1.76, 3.05), (2.36, 3.64)];
        let mut sum = 0.0;
        for (lain, seen) in runs {
            // Her time down (0.4 to 0.6 s) is over by then: the body decides.
            let t = down_to_idle(FALL_SECONDS, 0.6, FALL_SECONDS + lain, GETUP_SECONDS);
            assert!((t - seen).abs() < 0.1, "{t} against {seen}");
            sum += t;
        }
        let mean = sum / 3.0;
        assert!((mean - 3.00).abs() < 0.08, "{mean}");
    }

    /// A light or heavy fall plays its impact clip for the armed, not the
    /// unarmed, the limp, or after a deadly fall (0x82205F20).
    #[test]
    fn a_fall_plays_its_impact_clip_only_for_the_armed_and_upright() {
        use m2_engine::on_foot::FallImpact::{Heavy, Light};
        let clips = FightClips {
            fall_light: Some(7),
            fall_heavy: Some(8),
            ..FightClips::default()
        };
        assert_eq!(fall_clip(Some(Light), &clips, true, false), Some(7));
        assert_eq!(fall_clip(Some(Heavy), &clips, true, false), Some(8));
        assert_eq!(fall_clip(Some(Light), &clips, false, false), None);
        assert_eq!(fall_clip(Some(Heavy), &clips, true, true), None);
        assert_eq!(fall_clip(None, &clips, true, false), None);
    }

    // Rules-check: a beach guard 13 m over the sea, no ground found under
    // him, read an infinite depth and was put into the water under the
    // beach. Swimming starts only with the water half his height over
    // his feet (0x82171330).
    // The stroke is picked by the swimming paces as a gait is by the
    // upright ones (the Swim node's own thresholds, 0x827F9920): with the
    // program's paces (1, 2, 3, 5) still to 0.1 m/s, the walk below 1.5,
    // the jog below 2.5, then the run, and the sprint (the same stroke)
    // from 4.
    #[test]
    fn the_stroke_is_picked_by_the_swimming_paces() {
        let paces = crate::player::SWIM_SPEEDS;
        let picks: Vec<usize> = [0.0, 0.1, 0.2, 1.49, 1.5, 2.49, 2.5, 3.99, 4.0, 6.0]
            .iter()
            .map(|&v| swim_stroke(paces, v))
            .collect();
        assert_eq!(picks, [0, 0, 1, 1, 2, 2, 3, 3, 3, 3]);
        // Her old upright paces would have picked the jog at 2 m/s, not
        // her swimming walk-to-jog line: the swim's are its own.
        assert_eq!(swim_stroke([1.2, 2.5, 5.0, -1.0], 1.6), 1);
        assert_eq!(swim_stroke(paces, 1.6), 2);
    }

    #[test]
    fn no_ground_under_him_high_over_the_sea_is_not_swimming() {
        let mut physics = Physics::new();
        physics.step(1.0 / 60.0);
        physics.set_water(-35.4);
        let mut rng = Rng::default();
        let mut npc = Npc::new(
            0,
            &rig(),
            Vec3::new(0.0, -21.8, 0.0),
            0.0,
            Brain::Post { facing: 0.0 },
            Some(1),
        );
        npc.landed = true;
        npc.update(&physics, &mut rng, None, 1.0 / 60.0);
        assert!(!npc.swimming());
        assert!(
            npc.character.position.y > -30.0,
            "{}",
            npc.character.position
        );
    }

    // Soldiers walked the sea bed instead of swimming. Out of their depth
    // they float at the surface, fire nothing, make for the shore and
    // stand up where the 360's swim state lets them out (0x821715F8: the
    // ground holds the swim ball more than its radius over the water);
    // one put out of a boat over deep water swims too.
    // With nowhere their task sends them (a post not yet stood at), a
    // swimmer holds where they are, floating: the 360 has no shore search.
    #[test]
    fn a_swimmer_with_nowhere_to_go_holds_where_they_are() {
        let mut physics = ground();
        physics.set_water(5.0);
        let mut rng = Rng::default();
        let dt = 1.0 / 60.0;
        let mut npc = Npc::new(
            0,
            &rig(),
            Vec3::new(0.0, 1.0, 0.0),
            0.0,
            Brain::Post { facing: 0.0 },
            Some(1),
        );
        npc.landed = true;
        for _ in 0..60 * 5 {
            npc.update(&physics, &mut rng, None, dt);
        }
        assert!(npc.swimming());
        assert_eq!(npc.swim.and_then(|s| s.goal), None);
        let p = npc.character.position;
        assert!(Vec2::new(p.x, p.z).length() < 0.05, "{p}");
        // Sent to a point 10 m off, he swims for it and stops there.
        npc.post_at = Some(Vec3::new(0.0, 0.0, 10.0));
        for _ in 0..60 * 15 {
            npc.update(&physics, &mut rng, None, dt);
        }
        let p = npc.character.position;
        assert!((p.z - 10.0).abs() < 0.5 && p.x.abs() < 0.1, "{p}");
    }

    // Moved over deep water, or falling into it from a height, they hung in
    // the air over it: the hold that stops a walk at the water's edge took
    // them back each step. They fall in, and one the game runs dies there.
    #[test]
    fn one_in_the_air_over_deep_water_falls_in() {
        let mut physics = ground();
        physics.set_water(4.0);
        let mut rng = Rng::default();
        for over in [0.1, 2.0, 20.0] {
            for ai_run in [true, false] {
                let mut npc = Npc::new(
                    0,
                    &rig(),
                    Vec3::new(0.0, 4.0 + over, 0.0),
                    0.0,
                    Brain::Post { facing: 0.0 },
                    Some(1),
                );
                npc.landed = true;
                npc.ai_run = ai_run;
                for _ in 0..60 * 5 {
                    npc.update(&physics, &mut rng, None, 1.0 / 60.0);
                }
                assert_eq!(npc.swimming() && npc.alive, !ai_run, "{over} {ai_run}");
                assert_eq!(npc.alive, !ai_run, "{over} {ai_run}");
            }
        }
    }

    // The 360's rule (0x8217C4A8; seen in Xenia at OilCon020's dock): one
    // the game runs dies as they start to swim, at full health, and it is
    // nobody's kill; one without an `Ai` record in the same water swims
    // on. In water they can stand in, neither is hurt.
    #[test]
    fn one_the_game_runs_dies_out_of_their_depth_and_one_it_does_not_swims() {
        let mut physics = ground();
        let mut rng = Rng::default();
        let mut run = |physics: &Physics, ai_run: bool| {
            let mut npc = Npc::new(
                0,
                &rig(),
                Vec3::new(0.0, 0.1, 0.0),
                0.0,
                Brain::Post { facing: 0.0 },
                Some(1),
            );
            npc.landed = true;
            npc.ai_run = ai_run;
            for _ in 0..60 * 2 {
                npc.update(physics, &mut rng, None, 1.0 / 60.0);
            }
            npc
        };
        physics.set_water(5.0);
        let his = run(&physics, true);
        assert!(!his.alive && his.hp <= 0.0 && his.died);
        assert!(!his.killed_by_her && !his.hurt_by_her);
        let other = run(&physics, false);
        assert!(other.alive && other.swimming() && other.hp == other.most_hp);
        physics.set_water(0.4);
        for ai_run in [true, false] {
            let wades = run(&physics, ai_run);
            assert!(wades.alive && !wades.swimming(), "{ai_run}");
        }
        // Kept from dying by the scripts, the kill leaves them the floor.
        physics.set_water(5.0);
        let mut npc = run(&physics, false);
        (npc.ai_run, npc.unkillable) = (true, true);
        npc.update(&physics, &mut rng, None, 1.0 / 60.0);
        assert!(npc.alive && npc.hp == UNKILLABLE_FLOOR);
    }

    #[test]
    fn out_of_their_depth_they_swim_to_the_shore_and_stand_up() {
        // Dry ground at 0 for z < 5, a shelf 0.8 m under the sea to z 10,
        // the sea bed 2 m under beyond; the sea at -1.
        let mut physics = Physics::new();
        let floor = |p: &mut Physics, key: u32, z0: f32, z1: f32, y: f32| {
            let v = [
                Vec3::new(-50.0, y, z0),
                Vec3::new(50.0, y, z0),
                Vec3::new(50.0, y, z1),
                Vec3::new(-50.0, y, z1),
            ];
            let shape = CollisionShape::mesh(&v, &[[0, 2, 1], [0, 3, 2]]).unwrap();
            p.add_static(StaticKey::Cell(key), &shape, Vec3::ZERO, Quat::IDENTITY);
        };
        // A beach: dry at 0 for z < 5, sloping down to the sea bed 3 m
        // under at z 20 (a swimmer stands once its slope lifts the swim
        // shape out), the sea bed beyond.
        floor(&mut physics, 1, -50.0, 5.0, 0.0);
        let ramp = [
            Vec3::new(-50.0, 0.0, 5.0),
            Vec3::new(50.0, 0.0, 5.0),
            Vec3::new(50.0, -3.0, 20.0),
            Vec3::new(-50.0, -3.0, 20.0),
        ];
        let shape = CollisionShape::mesh(&ramp, &[[0, 2, 1], [0, 3, 2]]).unwrap();
        physics.add_static(StaticKey::Cell(2), &shape, Vec3::ZERO, Quat::IDENTITY);
        floor(&mut physics, 3, 20.0, 60.0, -3.0);
        physics.step(1.0 / 60.0);
        physics.set_water(-1.0);
        let mut rng = Rng::default();
        let dt = 1.0 / 60.0;
        let mut npc = Npc::new(
            0,
            &rig(),
            // Out of their depth: the sea half their height over their feet.
            Vec3::new(0.0, -2.0, 25.0),
            0.0,
            Brain::Post { facing: 0.0 },
            Some(1),
        );
        npc.landed = true;
        npc.alert = true;
        // His post is ashore: his task sends him back to it across the
        // water (nothing looks for a shore, 0x822E4120).
        npc.post_at = Some(Vec3::new(0.0, 0.0, 2.0));
        // They rise to the surface at the gap to it a second (the 360's
        // half-way step each 1/60 s): within 2 cm in 4 s.
        for _ in 0..240 {
            npc.update(&physics, &mut rng, Some(Vec3::new(0.0, 0.0, 0.0)), dt);
            assert!(!npc.fires);
        }
        assert!(npc.swimming());
        let p = npc.character.position;
        assert!((p.y - -1.0).abs() < 0.05, "{p}");
        assert!(p.z < 25.0, "makes for the shore: {p}");
        let drawn = npc.model_matrix().w_axis.y;
        assert!((drawn - p.y).abs() < 1e-4);
        for _ in 0..60 * 15 {
            npc.update(&physics, &mut rng, None, dt);
        }
        assert!(!npc.swimming());
        let p = npc.character.position;
        assert!(p.z < 20.0 && p.y > -1.0, "{p}");

        // Put out of a boat 20 m out: into the water, swimming.
        let mut npc = Npc::new(
            0,
            &rig(),
            Vec3::new(0.0, 0.5, 30.0),
            0.0,
            Brain::Post { facing: 0.0 },
            None,
        );
        npc.put_out = true;
        for _ in 0..3 {
            npc.update(&physics, &mut rng, None, dt);
        }
        assert!(npc.landed && npc.swimming());
    }

    // Playtest 8: soldiers turning on the spot. Facing a new way each tick
    // while standing still counts as spinning; one turn to face her
    // doesn't.
    #[test]
    fn turning_round_and_round_on_the_spot_counts_as_spinning() {
        let mut checks = Checks::default();
        let mut npc = Npc::new(
            0,
            &rig(),
            Vec3::ZERO,
            0.0,
            Brain::Post { facing: 0.0 },
            Some(7),
        );
        npc.landed = true;
        // Half a turn, once.
        let before = npc.facing;
        npc.facing = std::f32::consts::PI;
        checks.count(&mut npc, before, None, 1.0 / 60.0);
        for _ in 0..60 * 3 {
            let f = npc.facing;
            checks.count(&mut npc, f, None, 1.0 / 60.0);
        }
        assert!(checks.spinners.is_empty());
        // Round and round, 6 radians a second for 3 s.
        for _ in 0..60 * 3 {
            let f = npc.facing;
            npc.facing += 0.1;
            checks.count(&mut npc, f, None, 1.0 / 60.0);
        }
        assert!(checks.spinners.contains(&7));
        assert!(checks.spinning > 1.0, "{}", checks.spinning);
    }

    #[test]
    fn a_bashed_target_falls_lies_and_gets_up_unless_subdued_and_carried() {
        let physics = ground();
        let mut rng = Rng::default();
        let mut n = Npc::new(
            0,
            &rig(),
            Vec3::ZERO,
            0.0,
            Brain::Post { facing: 0.0 },
            Some(5),
        );
        let step = |n: &mut Npc, seconds: f32, rng: &mut Rng| {
            for _ in 0..(seconds * 60.0) as usize {
                n.update(&physics, rng, None, 1.0 / 60.0);
            }
        };
        step(&mut n, 0.5, &mut rng);
        assert_eq!(n.human_state(), "Upright.Idle");
        // Knocked down: limp at once (the fall, lying), then up again.
        n.knock_down();
        assert_eq!(n.human_state(), "Upright.KnockDown");
        assert_eq!(n.fling, Some(Vec3::ZERO), "a limp body is asked for");
        assert!(!n.rise);
        // Their time down over, a limp body still tumbling keeps them
        // down; lain still half a second, or limp 19 s, they get up.
        let mut m = Npc::new(
            0,
            &rig(),
            Vec3::ZERO,
            0.0,
            Brain::Post { facing: 0.0 },
            None,
        );
        m.down = Some(Down::Knocked(0.0));
        m.ragdoll = Some(ground().add_ragdoll(&[None], &[Mat4::IDENTITY], Vec3::ZERO));
        m.update_down(0.1);
        assert_eq!(m.down, Some(Down::Knocked(0.0)));
        m.limp = LimpTimers {
            limp: LIMP_LONGEST + 0.1,
            ..LimpTimers::default()
        };
        m.update_down(0.1);
        assert!(matches!(m.down, Some(Down::GettingUp(_))) && m.rise);
        m.down = Some(Down::Knocked(0.0));
        m.limp = LimpTimers {
            still: LIMP_STILL + 0.1,
            limp: 1.0,
            ..LimpTimers::default()
        };
        m.update_down(0.1);
        assert!(matches!(m.down, Some(Down::GettingUp(_))));
        step(&mut n, FALL_SECONDS + 0.1, &mut rng);
        assert_eq!(n.human_state(), "KnockedDown.Idle");
        step(&mut n, KNOCKED_SECONDS + 0.1, &mut rng);
        assert_eq!(n.human_state(), "KnockedDown.Getup");
        step(&mut n, GETUP_SECONDS + 0.1, &mut rng);
        assert_eq!(n.human_state(), "Upright.Idle");
        // Standing, he can't be subdued, nor while he falls (the 360
        // takes only `KnockedDown` `Idle`); lying, he can, for good, for
        // as long as her `SubdueAttacker` clip lasts.
        assert!(!n.subdue(None));
        n.knock_down();
        assert!(!n.subdue(None));
        step(&mut n, FALL_SECONDS + 0.1, &mut rng);
        assert!(n.subdue(Some(2.5)));
        assert_eq!(n.human_state(), "KnockedDown.SubdueDefender");
        step(&mut n, 2.4, &mut rng);
        assert_eq!(n.human_state(), "KnockedDown.SubdueDefender");
        step(&mut n, 0.2, &mut rng);
        assert_eq!(n.human_state(), "Subdued.Idle");
        step(&mut n, KNOCKED_SECONDS + 1.0, &mut rng);
        assert_eq!(n.human_state(), "Subdued.Idle");
        // Carried, and put down again. They play `Carried` `Idle` with
        // her standing, `Walk` walking, and `Jog` from her jog up.
        {
            use m2_engine::blend::LocoGait;
            assert_eq!(FightClips::CARRIED[carried_slot(LocoGait::Still)], "Idle");
            assert_eq!(FightClips::CARRIED[carried_slot(LocoGait::Walk)], "Walk");
            assert_eq!(FightClips::CARRIED[carried_slot(LocoGait::Jog)], "Jog");
            assert_eq!(FightClips::CARRIED[carried_slot(LocoGait::Run)], "Jog");
        }
        assert!(n.carry(true));
        assert_eq!(n.human_state(), "Carried.Idle");
        assert!(n.carry(false));
        assert_eq!(n.human_state(), "Subdued.Idle");
    }

    // Playtest 8 (his clip at 16:57): a soldier stood in the villa
    // garden's pool, water the game's heights give but the sea isn't.
    // Nobody lands in it nor walks into it.
    #[test]
    fn nobody_stands_in_a_pool_the_water_heights_give() {
        let mut physics = ground();
        // A pool 1.5 m deep over the ground's middle (x, z -16..16).
        let pool = m2_assets::water::WaterHeights {
            columns: 2,
            rows: 2,
            cell: 32.0,
            origin: [-16.0, -16.0],
            heights: vec![1.5; 4],
            wet: Vec::new(),
        };
        physics.set_inland(Arc::new(pool));
        let mut rng = Rng::default();
        let mut npc = Npc::new(
            0,
            &rig(),
            Vec3::new(0.0, 1.0, 0.0),
            0.0,
            Brain::Post { facing: 0.0 },
            Some(1),
        );
        for _ in 0..30 {
            npc.update(&physics, &mut rng, None, 1.0 / 60.0);
        }
        assert!(!npc.landed);
        // One beside it, sent across it, stops at its edge.
        let brain = Brain::Patrol {
            route: vec![Vec3::new(30.0, 0.0, 0.0), Vec3::ZERO],
            next: 1,
            step: 1,
            wait: 0.0,
        };
        let mut npc = Npc::new(0, &rig(), Vec3::new(30.0, 1.0, 0.0), 0.0, brain, Some(2));
        for _ in 0..60 * 15 {
            npc.update(&physics, &mut rng, None, 1.0 / 60.0);
        }
        assert!(npc.landed);
        assert!(
            npc.character.position.x > 15.0,
            "{}",
            npc.character.position
        );
    }

    // Playtest 8 (his clip at 14:00): soldiers stood flipping about as she
    // drove round them, the aim turning their whole drawn body onto her
    // behind them. With her behind him a soldier holds the rifle ready and
    // turns; he aims once she is before him.
    #[test]
    fn a_soldier_aims_only_at_her_before_him() {
        let physics = ground();
        let mut rng = Rng::default();
        let mut npc = Npc::new(
            0,
            &rig(),
            Vec3::new(0.0, 1.0, 0.0),
            0.0,
            Brain::Post { facing: 0.0 },
            Some(3),
        );
        npc.soldier = true;
        npc.gun = Some(assault_rifle());
        npc.update(&physics, &mut rng, None, 1.0 / 60.0);
        assert!(npc.landed);
        npc.alert = true;
        // Behind him (he faces +z).
        let behind = Vec3::new(0.0, 1.3, -20.0);
        npc.update(&physics, &mut rng, Some(behind), 1.0 / 60.0);
        assert!(npc.rig.aim.is_none());
        // Turned round to her (half a turn at his rate takes about 0.5 s).
        for _ in 0..60 {
            npc.update(&physics, &mut rng, Some(behind), 1.0 / 60.0);
        }
        assert!(npc.rig.aim.is_some());
    }
}
