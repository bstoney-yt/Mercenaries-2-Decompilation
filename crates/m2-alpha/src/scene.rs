//! What is drawn: the streamed island, or (with `--model`) a ground grid
//! with models from the install standing on it.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::BufReader;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use m2_engine::anim::load_clips;
use m2_engine::memory::{Held, Seen, vec};
use m2_engine::model::MODEL_TEXTURE_WIDTH;
use m2_engine::spawn_fade::{SpawnFades, Standing};
use m2_engine::vehicle::{DRIVABLE, catalogue};
use m2_engine::vehicle_damage::PartDamage;
use m2_engine::{
    Animator, AssetSource, BoundClip, Catalogue, CatalogueEntry, CpuModel, Frustum, Gait, GpuModel,
    Install, Locomotion, MaterialCache, PersonModel, Pose, Skeleton, VehicleId, VehicleSpec, World,
    WorldSettings,
};
use m2_math::glam::{Mat4, Quat, Vec3};
use m2_render::{
    BlendMode, BufferUsage, DrawCall, DrawQueue, Geometry, IndexBufferDesc, IndexBufferHandle,
    IndexFormat, Layer, MaterialDesc, MaterialId, Primitive, RenderBackend, TextureDesc,
    TextureFormat, Topology, VertexBufferDesc, VertexBufferHandle, VertexFormat, VertexLayout,
    VertexSemantic, View, generate_mips,
};

use crate::cache;
use crate::combat::{self, Arsenal, Effect, Weapon};
use crate::flights::{FlightModel, Flights};
use crate::held;
use crate::hero::{self, Hero};
use crate::npc::{self, People, PersonKind};
use crate::player::Player;
use crate::props::Props;
use crate::vehicle_lines::{Line, pulled, reach};

/// Jennifer Mui, the playable mercenary whose model the README's export
/// examples use.
pub const DEFAULT_MODEL: u32 = 0x15d8_9832;

/// Where the island opens: the first town, as in the viewer's examples.
pub const DEFAULT_SPAWN: (f32, f32) = (450.0, -1950.0);
/// Where free roam starts without `--spawn`: where the scripts put the
/// player once the first contract is done (VzaCon001's flow binding
/// teleports her to the next contract's start, by the PMC's offices).
pub const FREE_ROAM_START: &str = "PmcCon001_Start1";
/// Where a mission starts without `--spawn`: the first contract's own
/// spawn point, which its scripts name as they start (`SetSpawnLocations
/// VzaCon001_Start1`), by the speed boat they seat her in. From the town
/// she stayed the boat's 4 km off, hibernating (beyond 155 m), and the
/// scripts never seated her.
pub const MISSION_START: &str = "VzaCon001_Start1";

/// Half the ground's width in metres.
const GROUND_HALF: f32 = 1000.0;
/// Metres per repeat of the grid texture.
const GRID_TILE: f32 = 4.0;

#[derive(Debug)]
pub struct Placed {
    pub model: GpuModel,
    pub world: Mat4,
    /// Skinned models play the game's locomotion clips in place.
    pub rig: Option<Rig>,
    /// Holding a moment of a clip (`--clip HASH@SECONDS`): not advanced.
    pub held: bool,
}

/// A rig's aim sweep clips ([`m2_engine::aim_sweep`]), each set low, mid
/// and high.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sweeps {
    /// Standing and moving.
    pub aim: [[usize; 3]; 2],
    /// The firing sweeps, standing and moving, where the rig has them.
    pub fire: Option<[[usize; 3]; 2]>,
}

/// [`Rig::seat_blend`]: a gunner's seat idle pose ([`m2_engine::seat_aim`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeatBlend {
    /// The three aim clips (of [`Rig::clips`]) and their weights.
    pub aims: [usize; 3],
    pub weights: [f32; 3],
    /// Where each aim clip is held, a fraction of its length.
    pub at: f32,
    /// The legs' step clip: clip, seconds in, its share of the
    /// `LowerBody` partition's bones.
    pub step: Option<(usize, f32, f32)>,
    /// The additive layers (fidget, firing): clip, seconds in, weight;
    /// each laid on as its motion from its first frame.
    pub layers: [Option<(usize, f32, f32)>; 2],
}

/// A skinned model's skeleton, the clips that fit it, and what it plays.
/// Clones share the skeleton and clips, each with its own animator.
/// A rig's aim as it comes on and goes off ([`Rig::step_aim`]).
#[derive(Clone, Debug, Default)]
pub(crate) struct Aiming {
    /// Whether it was aiming at the last step (none yet).
    was: Option<bool>,
    /// The share of the moving aim sweeps, the standing ones having the
    /// rest (set as it starts to aim).
    moving: Option<f32>,
    /// The sweeps it aimed by: another stance's, or another weapon's,
    /// fade in too.
    sweeps: Option<Sweeps>,
    /// The animator's fades already answered ([`Animator::holds`]).
    holds: u32,
    /// The fade from the pose on screen.
    fade: m2_engine::screen_fade::ScreenFade,
}

#[derive(Clone, Debug)]
pub struct Rig {
    pub skeleton: Arc<Skeleton>,
    pub clips: Arc<Vec<BoundClip>>,
    pub locomotion: Option<Locomotion>,
    pub animator: Animator,
    pub gait: Gait,
    /// The upper body's nodes, for clips laid over the legs.
    pub upper: Option<Arc<[bool]>>,
    /// How a clip laid over the legs mixes with them bone by bone: the
    /// 360's `UpperBody` over `LowerBody` partitions
    /// ([`m2_engine::partition`]), or a hard switch at [`Self::upper`]
    /// for a skeleton without their bones.
    pub layers: Option<Arc<m2_engine::partition::Layering>>,
    /// The pose holds a rifle in both hands (aiming, or at the ready).
    pub two_handed: bool,
    /// Where an aimed rifle should point, model space: the pose is turned
    /// so the barrel (rear hand to front) lies along it.
    pub aim: Option<Vec3>,
    /// (rear, front) hands of the aim pose, found once.
    pub(crate) hands: std::sync::OnceLock<Option<(usize, usize)>>,
    /// The rifle's aim sweeps ([`m2_engine::aim_sweep`]), found once.
    pub(crate) sweeps: std::sync::OnceLock<Option<Sweeps>>,
    /// The crouched stance's aim sweeps, found once (a soldier's,
    /// [`Rig::crouched`]).
    pub(crate) crouched_sweeps: std::sync::OnceLock<Option<Sweeps>>,
    /// A soldier fighting crouched (his combat mover's stance): his aim
    /// movement and sweeps are the crouched stance's where he has them.
    pub crouched: bool,
    /// A soldier fighting lying (his combat mover's state 11): his body
    /// plays the `Prone` stance's `Idle` clip whole, without sweeps.
    pub prone: bool,
    /// The sweeps pose the upper body alone, standing too: a hero's, who
    /// aims in crouched ([`Rig::set_sweeps`]). The bones are the 360's
    /// ([`m2_engine::aim_sweep::part`]), the crouched gait's motion laid
    /// over the aim.
    pub sweep_upper: bool,
    /// The weight of the firing sweeps, kicked by each shot
    /// ([`Rig::fired`]).
    pub kick: m2_engine::aim_sweep::Kick,
    /// Aiming upright with the aim movement on the legs
    /// ([`Rig::hold_rifle`]): the body split as a hero's crouched aim.
    pub aim_legs: bool,
    /// Which way the legs walk aiming ([`m2_engine::on_foot::AimLegs`]),
    /// set by whoever moves the rig (a soldier); forward when not.
    pub aim_walk: m2_engine::on_foot::AimLegs,
    /// The FaceFX animation of the line being said, posing the face bones
    /// over whatever the clips do ([`m2_engine::lip_sync`]).
    pub lip: Option<m2_engine::lip_sync::LipSync>,
    /// A shuffle round playing on the legs ([`Rig::shuffle_legs`]):
    /// the aim reference keeps time with it, as the 360 times the
    /// shuffles' references alone (0x82809D60, nodes +0x5D4 and +0x624),
    /// so the shuffle lays no motion over the aimed upper body.
    pub shuffling: bool,
    /// The locomotion node's clock, seconds (the 360's +0x1588): runs the
    /// noise of the crouched gait's weight over the aim
    /// ([`m2_engine::aim_sweep::layer_weight`]).
    pub aim_clock: f32,
    /// The aim coming on and going off ([`Rig::step_aim`]).
    pub(crate) aiming: Aiming,
    /// The clips' events met and not yet taken: (clip, event).
    pub cues: Vec<(usize, usize)>,
    /// The names of the clips' events met and not yet read by the weapon
    /// and melee handlers (the 360's event queue 0x83209A20, at most
    /// [`EVENTS_QUEUED`]; its readers match by name).
    pub posted: Vec<String>,
    /// A weapon switch's events met and not yet taken: `stowweaponright`
    /// or `stowweaponleft` (the weapon put away, 0x8228E250), and
    /// `equipweaponright` or `equipweaponleft` (the next one taken up,
    /// `Inventory_ResetPrimary`).
    pub stowed: bool,
    pub equipped: bool,
    /// The clip played once reached its end and not yet taken: the
    /// driver's `Complete` (0xB6741F78, 0x82420A00).
    pub completed: bool,
    /// A hero's: the name hashes of the clips of the hero's own group.
    pub own: Arc<HashSet<u32>>,
    /// A hero's: the name hashes of the clips only in the other heroes'
    /// own groups, which this hero never plays.
    pub foreign: Arc<HashSet<u32>>,
    /// A person's: the on-foot table's clip for them of each generic
    /// clip the alpha names ([`Rig::for_character`]), by name hash.
    pub theirs: Arc<HashMap<u32, u32>>,
    /// A person's: their standing mode's second idle and fidget (the
    /// upright node's entries 12 and 13, [`crate::held::SETTLED_HANDLE`]
    /// and [`crate::held::FIDGET_HANDLE`]) as the on-foot table gives
    /// them ([`Rig::for_character`]).
    pub standing: [Option<usize>; 2],
    /// A hero's: the clip the hero aims with ([`Rig::set_aim_clip`]),
    /// which the weapons' grip and the aim's hands are read from. `None`:
    /// the aim clip by name.
    pub aim_clip: Option<usize>,
    /// Whether an aim is turned along [`Rig::aim`] by the rifle's barrel
    /// (rear hand to front): not with a pistol up, held in one hand
    /// (round 13: turned so, the one-handed aim bent her double).
    pub barrel: bool,
    /// A clip the scripts hold this character in by name
    /// (`Human.PlayRawAnimation`: a briefing's): posed from it over
    /// whatever else the character would play ([`crate::raw`]).
    pub scripted: Option<crate::raw::Scripted>,
    /// A gunner's seat idle ([`m2_engine::seat_aim`]): three of
    /// [`Rig::clips`], their weights, the fraction of its length each is
    /// held at, and a step clip on the legs (clip, seconds in, its share
    /// of the `LowerBody` partition's bones). Posed from them over the
    /// animator's clip.
    pub seat_blend: Option<SeatBlend>,
    /// Her pose on the grapple line ([`m2_engine::grapple_aim`]): three
    /// clips held and mixed by the line's way, a difference clip laid on
    /// ([`crate::grapple::Grappler::tick`] sets it each frame on the line).
    pub grapple_blend: Option<SeatBlend>,
    /// The on-foot table's rate limits of each clip that has them
    /// ([`m2_assets::animation_table::clip_time_scales`]), for
    /// [`Rig::play_rate`]. Empty when the table could not be read.
    pub time_scales: Arc<HashMap<u32, (f32, f32)>>,
}

/// Most clip events a rig keeps for the taking (older ones are dropped:
/// nobody took them).
const CUES_KEPT: usize = 16;
/// The event queue's size (0x83209A20): more are dropped until it is
/// read.
const EVENTS_QUEUED: usize = 256;

/// For `hero`: the name hashes of the clips in blocks everyone shares or
/// in the hero's own group, and of those in the own group.
fn hero_clips(source: &AssetSource<BufReader<File>>, hero: Hero) -> (HashSet<u32>, HashSet<u32>) {
    let index = source.archive().index();
    let group = hero.clip_group();
    let mut allowed = HashSet::new();
    let mut own = HashSet::new();
    for a in index
        .assets()
        .iter()
        .filter(|a| index.type_hash(a) == m2_assets::animation::ANIMATION_TYPE)
    {
        let path = index.blocks()[usize::from(a.block)]
            .path
            .to_ascii_lowercase();
        if hero::block_for(&path, hero) {
            allowed.insert(a.name_hash);
        }
        if path.contains(&group) {
            own.insert(a.name_hash);
        }
    }
    (allowed, own)
}

/// The class (`PrimaryEquipmentClass`) a person of template `role` asks
/// the on-foot table for: their gun's `Equipment` carry class, a rifle's
/// where it names none or for a catalogue role (whose rig is every VZ
/// soldier's); with no weapon at all, the table's unarmed class, as the 360's
/// query fills in (828011C0). Which of several weapons is the primary
/// one is inferred: the gun the alpha hands them
/// ([`m2_engine::world::Templates::rifle_of`]).
fn carried_class(db: &m2_engine::world::Templates, role: &str, named: bool) -> u32 {
    use m2_assets::animation_table::{RIFLE, UNARMED};
    if !named {
        return RIFLE;
    }
    match db.own_rifle(role) {
        Some((_, gun)) => db
            .arms
            .weapons
            .get(&gun.template)
            .and_then(|w| w.class)
            .unwrap_or(RIFLE),
        None => UNARMED,
    }
}

/// The gaits' keys in the on-foot animation table: the clip of each gait
/// Jennifer's rig plays (chosen by speed from every clip, PC logs of
/// 2026-10-08: "model 15d89832 ... locomotion"), whose first row gives
/// the gait's animation handle ([`m2_assets::animation_table::character_clip`]):
/// idle `5aac9b8d`, walk `695f945a`, run `b99ad3b3` (the run's, as the
/// rifle run's), sprint `f71c4238` (PC, 2026-10-09). The handles are
/// the names' hashes ([`m2_assets::name_hash`]) of the 360's locomotion
/// node's gaits: `Upright_Walk_Forward` `695f945a`, `Upright_Jog_Forward`
/// `b99ad3b3`, `Upright_Run_Forward` `f71c4238` and
/// `Upright_Sprint_Forward` `5cc77d41` ([`m2_engine::blend`]), whose
/// clip for Jennifer with a rifle is `50abfbf3` (the table's row 1286,
/// PC 2026-11-06): the 360's sprint, [`Gait::FullSprint`].
const GAIT_KEYS: [(Gait, u32); 5] = [
    (Gait::Idle, 0x01ca_8a69),
    (Gait::Walk, 0x067a_b57f),
    (Gait::Run, 0x1091_2665),
    (Gait::Sprint, 0x076a_6136),
    (Gait::FullSprint, 0x50ab_fbf3),
];

/// The gait the 360's locomotion node plays moving `moved` m/s with the
/// `Upright` paces `paces` ([`m2_engine::blend::gait`]), as the alpha's
/// gaits: its jog plays the alpha's run clip (`Upright_Jog_Forward`), its
/// run the alpha's sprint (`Upright_Run_Forward`), and its sprint
/// [`Gait::FullSprint`] (`Upright_Sprint_Forward`).
///
/// She stands at the 360's [`STILL`](m2_engine::blend::STILL), 0.1 m/s
/// of her controller's velocity, the walk its walls leave her
/// ([`m2_engine::Physics::move_character`]), as the node reads its
/// proxy's (0x828071A8 through 0x82175C10).
pub fn loco_gait(paces: [f32; 4], moved: f32) -> Gait {
    use m2_engine::blend::LocoGait;
    match m2_engine::blend::gait(paces, moved) {
        LocoGait::Still => Gait::Idle,
        LocoGait::Walk => Gait::Walk,
        LocoGait::Jog => Gait::Run,
        LocoGait::Run => Gait::Sprint,
        LocoGait::Sprint => Gait::FullSprint,
    }
}

/// The rate a character's clip plays at, moving `moved` m/s at `gait`,
/// whose clip travels `clip_speed` m/s; `playing` is the clip playing
/// now (its hash) and its on-foot row's rate limits, if it has any.
///
/// - Moving (not [`Gait::Idle`]): the clip's stride to the speed,
///   `moved / clip_speed`. From the 360 code: the locomotion update
///   (82808468 forward, 82809468 backward) advances the gait clip by
///   `dt * speed / clip speed`, where the clip's speed (its node's +0x5c,
///   8280F650) already carries the clip's table rate (+0x34, set through
///   +0x50 by 82801A30), so that rate cancels and a moving gait follows
///   the ground speed alone, with no clamp. Known runtime limitation: at
///   speeds far from a clip's own, the feet may slide or the legs stall
///   (against a wall the ratio is near 0); not yet assessed in play.
/// - Standing: the table rate of the clip playing
///   ([`m2_assets::animation_table::clip_rate`] for `id`). From the 360
///   code: the standing locomotion (82809D60, state 0) advances its clips
///   by the plain `dt`, and a clip node plays at its rate (8280F398).
///   1.0 for a clip without limits (the idle `01ca8a69`'s row has -1).
pub fn gait_rate(
    gait: Gait,
    clip_speed: Option<f32>,
    moved: f32,
    playing: Option<(u32, Option<(f32, f32)>)>,
    id: u32,
) -> f32 {
    match clip_speed {
        Some(clip) if gait != Gait::Idle && clip > 0.1 => moved / clip,
        _ if gait != Gait::Idle => 1.0,
        _ => match playing {
            Some((hash, Some((min, max)))) => {
                m2_assets::animation_table::clip_rate(min, max, id, hash)
            }
            _ => 1.0,
        },
    }
}

/// The on-foot table's rate limits by clip
/// ([`m2_assets::animation_table::clip_time_scales`]), logged: "clip
/// rates: <n> clips with limits". Empty if the table can't be read.
fn time_scales(source: &mut AssetSource<BufReader<File>>) -> HashMap<u32, (f32, f32)> {
    use m2_assets::animation_table::{self as table, AnimationTable};
    let read = source
        .asset(table::CHARACTER_ANIMATIONS, table::ANIMATION_TABLE_TYPE)
        .map_err(anyhow::Error::from)
        .and_then(|a| Ok(AnimationTable::parse(&a)?));
    match read {
        Ok(t) => {
            let s = table::clip_time_scales(&t);
            eprintln!("clip rates: {} clips with limits", s.len());
            s
        }
        Err(e) => {
            eprintln!("clip rates: no on-foot table: {e:#}");
            HashMap::new()
        }
    }
}

/// What the on-foot table settled for a hero ([`table_clips`]).
#[derive(Debug, Default)]
struct TableClips {
    /// The clips it gave, which the own group's leave be.
    settled: HashSet<usize>,
    /// By slot name ([`npc::FightClips::slots`]): the row each clip it
    /// gave came from, for the log.
    from: HashMap<&'static str, String>,
}

/// Puts aim pose `aimed` into `pose`: standing (`over` `None`), whole;
/// over moving legs (`over` the rig's layering and waist mask), as the
/// stance table's layered row: the 360's `UpperBody` action over the
/// `LowerBody` locomotion, each bone by its partition weights
/// ([`m2_engine::partition::Layering`]), a bone in neither at its
/// reference pose. A skeleton without those bones keeps the hard split at
/// the waist (`upper`, invented).
fn lay_aim(
    pose: &mut Pose,
    aimed: Pose,
    over: Option<(Option<&m2_engine::partition::Layering>, Option<&[bool]>)>,
    skeleton: &Skeleton,
) {
    match over {
        Some((Some(layers), _)) => *pose = layers.blend(pose, &aimed, &skeleton.rest_pose()),
        Some((None, Some(mask))) => {
            for ((local, mine), on) in pose.0.iter_mut().zip(aimed.0).zip(mask.iter()) {
                if *on {
                    *local = mine;
                }
            }
        }
        _ => *pose = aimed,
    }
}

/// The clips the on-foot animation table (`e00b080c`) gives `hero`, a
/// hero holding a rifle (`set`: the template's `HumanAnimationSet`
/// gender and character name): for each slot of `clips` and each gait
/// of `rig`, its key's handle ([`npc::FightClips::TABLE_KEYS`],
/// [`GAIT_KEYS`]), then the hero's own row for the handle with a rifle,
/// else anyone's with a rifle, else anyone's
/// ([`animation_table::character_clip`]), of the clips on `rig` and not
/// another hero's. Those replace the slots and gaits; the rest keep
/// what they were picked by (by name, by speed, or the own group's
/// after this). Jennifer's are the table's too, as everyone's. Every
/// gait is logged here, each slot by
/// [`log_hero_clips`]: "hero clips: <hero>: <slot> <hash> from row ..."
/// or "... from fallback ...".
///
/// [`animation_table::character_clip`]: m2_assets::animation_table::character_clip
fn table_clips(
    source: &mut AssetSource<BufReader<File>>,
    set: Option<(u32, u32)>,
    hero: Hero,
    rig: &mut Rig,
    clips: &mut npc::FightClips,
) -> TableClips {
    use m2_assets::animation_table::{self as table, AnimationTable, Precedence};
    let read = source
        .asset(table::CHARACTER_ANIMATIONS, table::ANIMATION_TABLE_TYPE)
        .map_err(anyhow::Error::from)
        .and_then(|a| Ok(AnimationTable::parse(&a)?));
    let t = match read {
        Ok(t) => t,
        Err(e) => {
            eprintln!(
                "hero clips: {hero}: no on-foot table {:08x}: {e:#}",
                table::CHARACTER_ANIMATIONS
            );
            return TableClips::default();
        }
    };
    let columns: Vec<String> = t
        .columns
        .iter()
        .map(|c| format!("{} {:?}", c.name, c.kind))
        .collect();
    let listed = t.column(table::ANIMATION).map_or(0, |list| {
        (1..t.rows())
            .filter(|&r| !t.list(r, list).is_empty())
            .count()
    });
    eprintln!(
        "hero clips: the on-foot table {:08x}: {} rows ({listed} listing clips), columns {}",
        table::CHARACTER_ANIMATIONS,
        t.rows(),
        columns.join(", ")
    );
    // The template's, else the values the heroes' templates hold
    // (`Hero`, the character's name; inferred from Mattias's).
    let (gender, name) = set.unwrap_or_else(|| {
        eprintln!(
            "hero clips: {hero}: no HumanAnimationSet for the template: gender Hero, character {}",
            hero.name()
        );
        (
            m2_assets::name_hash("Hero"),
            m2_assets::name_hash(hero.name()),
        )
    });
    let index = |hash: u32| {
        rig.clips
            .iter()
            .position(|c| c.hash == hash && !rig.foreign.contains(&hash))
    };
    // The slots whose action the 360 code names go forward, by the
    // action's handle ([`held::slot_handles`]); the rest by their key clip.
    let forward = source
        .asset(table::ACTIONS, table::ANIMATION_TABLE_TYPE)
        .ok()
        .and_then(|a| AnimationTable::parse(&a).ok())
        .map(|a| held::slot_handles(&a))
        .unwrap_or_default();
    let resolve = |key: u32| {
        held::slot_clip(&t, &forward, key, (gender, name), table::RIFLE, |c| {
            index(c).is_some()
        })
    };
    let whose = match hero {
        Hero::Jennifer => "her",
        _ => "his",
    };
    let row = |p: &table::CharacterClip| {
        format!(
            "row {} (handle {:08x}, {})",
            p.row,
            p.handle,
            match p.by {
                Precedence::Own => format!("{whose} own rifle row"),
                Precedence::Equipment => "anyone's rifle row".to_owned(),
                Precedence::OwnAny => format!("{whose} own row"),
                Precedence::Handle => "anyone's row".to_owned(),
            }
        )
    };
    // Jennifer's too: her slot picks by name and footage were not the
    // 360's where the table gives her a row of her own (ready, take-off,
    // the landings, the throw, the bashes: each her row's only clip;
    // examples/gaitcoverage.rs), and the 360's ranking (82410A18,
    // 82411638) takes that row.
    let theirs = |key: u32| resolve(key).map(|p| p.clip);
    let mut picked = *clips;
    let settled = picked.by_table(rig, &theirs);
    let mut from = HashMap::new();
    for (&(slot, key), (_, now)) in npc::FightClips::TABLE_KEYS.iter().zip(picked.slots()) {
        match (resolve(key), now) {
            (Some(p), Some(i)) if settled.contains(&i) && rig.clips[i].hash == p.clip => {
                from.insert(slot, row(&p));
            }
            (Some(p), _) => eprintln!(
                "hero clips: {hero}: {slot}: the table's {} gives {:08x}, which lacks the slot's event",
                row(&p),
                p.clip
            ),
            (None, _) => eprintln!(
                "hero clips: {hero}: {slot}: the table gives nothing for {key:08x} (no row, or none on the rig)"
            ),
        }
    }
    *clips = picked;
    // The gaits: worked out first, then put in (the rig is read till then).
    let shown = |h: Option<u32>| h.map_or("none".to_owned(), |h| format!("{h:08x}"));
    let mut gaits = Vec::new();
    for (gait, key) in GAIT_KEYS {
        let g = format!("{gait:?}").to_lowercase();
        let was = rig.gait_clip(gait).map(|i| rig.clips[i].hash);
        match resolve(key).and_then(|p| Some((p, index(p.clip)?))) {
            // Hers too: her footage-matched idle, walk and run were other
            // characters' rows' clips (Mattias's unarmed idle and rifle
            // jog, another set's unarmed walk), where the 360's ranking
            // (82410A18, 82411638) gives her her own rifle rows
            // (examples/gaitcoverage.rs).
            Some((p, i)) => {
                if was != Some(p.clip) {
                    eprintln!(
                        "hero clips: {hero}: {g}: the table's {:08x} replaces {}",
                        p.clip,
                        shown(was)
                    );
                }
                eprintln!("hero clips: {hero}: {g} {:08x} from {}", p.clip, row(&p));
                gaits.push((gait, i));
            }
            None => eprintln!(
                "hero clips: {hero}: {g} {} from fallback (by speed; the table gives nothing for {key:08x})",
                shown(was)
            ),
        }
    }
    if let Some(l) = rig.locomotion.as_mut() {
        l.clips.extend(gaits);
    }
    let gait = rig.gait;
    rig.set_gait(gait);
    TableClips { settled, from }
}

/// The clips `hero` plays for each class of weapon held, a switch and a
/// pickup ([`held::resolve`]), from the on-foot and the stance and
/// action tables; the rifle's are `clips` and the rig's gaits as already
/// picked. Logged: "hero moves: <hero>: <class>: ..." a class, and
/// "hero moves: <hero>: pickup <hash>".
fn hero_moves(
    source: &mut AssetSource<BufReader<File>>,
    set: Option<(u32, u32)>,
    hero: Hero,
    rig: &Rig,
    clips: npc::FightClips,
) -> held::Moves {
    use m2_assets::animation_table::{self as table, AnimationTable};
    let mut read = |hash: u32| {
        source
            .asset(hash, table::ANIMATION_TABLE_TYPE)
            .map_err(anyhow::Error::from)
            .and_then(|a| Ok(AnimationTable::parse(&a)?))
    };
    let (t, actions) = match (read(table::CHARACTER_ANIMATIONS), read(table::ACTIONS)) {
        (Ok(t), Ok(a)) => (t, a),
        (Err(e), _) | (_, Err(e)) => {
            eprintln!("hero moves: {hero}: no animation tables: {e:#}");
            return held::Moves::default();
        }
    };
    let who = set.unwrap_or((
        m2_assets::name_hash("Hero"),
        m2_assets::name_hash(hero.name()),
    ));
    let gaits: Vec<(Gait, usize)> = rig.locomotion.as_ref().map_or_else(Vec::new, |l| {
        let mut g: Vec<_> = l.clips.iter().map(|(&g, &i)| (g, i)).collect();
        g.sort_by_key(|(g, _)| format!("{g:?}"));
        g
    });
    let mut moves = held::resolve(&t, &actions, who, rig, clips, &gaits, &GAIT_KEYS);
    eprintln!(
        "hero moves: {hero}: grapple sets {}",
        moves
            .grapple
            .map(|s| s.map_or("none".to_owned(), |c| format!("{c:?}")))
            .join(" ")
    );
    {
        use m2_assets::human_states::{HUMAN_STATES, HUMAN_STATES_TYPE, HumanStates};
        match source
            .asset(HUMAN_STATES, HUMAN_STATES_TYPE)
            .map_err(anyhow::Error::from)
            .and_then(|a| Ok(HumanStates::parse(&a)?))
        {
            Ok(s) => {
                eprintln!(
                    "hero moves: {hero}: the state table: {} stances",
                    s.stances.len()
                );
                moves.states = Some(Arc::new(s));
            }
            Err(e) => eprintln!("hero moves: {hero}: no state table: {e:#}"),
        }
    }
    let h =
        |i: Option<usize>| i.map_or("none".to_owned(), |i| format!("{:08x}", rig.clips[i].hash));
    for (held, (name, _)) in moves.held.iter().zip(held::classes()) {
        let gaits: Vec<String> = held
            .gaits
            .iter()
            .map(|(g, i)| format!("{} {}", format!("{g:?}").to_lowercase(), h(Some(*i))))
            .collect();
        let moves_of = |map: &HashMap<(held::Side, bool), usize>| {
            let mut v: Vec<String> = map
                .iter()
                .map(|(&(side, run), &i)| {
                    let s = if side == held::Side::Right {
                        "right"
                    } else {
                        "left"
                    };
                    let r = if run { "run" } else { "idle" };
                    format!("{s} {r} {}", h(Some(i)))
                })
                .collect();
            v.sort();
            v.join(", ")
        };
        eprintln!(
            "hero moves: {hero}: {name}: aim {}, sweeps {}, ready {}, run {}, gaits {}; stow {}; take up {}",
            h(held.clips.aim),
            held.sweeps.map_or("none".to_owned(), |s| s
                .aim
                .iter()
                .chain(s.fire.iter().flatten())
                .flatten()
                .map(|&i| h(Some(i)))
                .collect::<Vec<_>>()
                .join(" ")),
            h(held.clips.ready),
            h(held.clips.run_low),
            gaits.join(", "),
            moves_of(&held.stow),
            moves_of(&held.equip)
        );
    }
    eprintln!(
        "hero moves: {hero}: pickup {}, run stop {}",
        h(moves.pickup),
        moves
            .held
            .iter()
            .map(|m| h(m.run_stop))
            .collect::<Vec<_>>()
            .join(" ")
    );
    if let Some(r) = moves.of(table::RIFLE) {
        let crouch: Vec<String> = r
            .crouch
            .iter()
            .map(|(g, back, i)| {
                let way = if *back { " back" } else { "" };
                format!("{}{way} {}", format!("{g:?}").to_lowercase(), h(Some(*i)))
            })
            .collect();
        eprintln!(
            "hero moves: {hero}: crouched {}; shuffle left {}, right {}",
            crouch.join(", "),
            h(r.shuffle[0]),
            h(r.shuffle[1])
        );
    }
    moves
}

/// One line for each of `hero`'s fight clips, once the table's and the
/// own group's are in: "hero clips: <hero>: <slot> <hash> from row <n>
/// (handle <h>, <whose row>)" where the on-foot table gave it, else
/// "... from fallback (<how it was picked>)".
fn log_hero_clips(hero: Hero, rig: &Rig, clips: &npc::FightClips, table: &TableClips) {
    for (slot, i) in clips.slots() {
        let Some(i) = i else {
            eprintln!("hero clips: {hero}: {slot} none");
            continue;
        };
        let c = rig.clips[i].hash;
        match table.from.get(slot) {
            Some(row) if table.settled.contains(&i) => {
                eprintln!("hero clips: {hero}: {slot} {c:08x} from {row}");
            }
            _ => eprintln!(
                "hero clips: {hero}: {slot} {c:08x} from fallback ({})",
                if rig.own.contains(&c) {
                    "the own group's"
                } else {
                    "by name"
                }
            ),
        }
    }
}

/// How a rifle is held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Carry {
    /// Low in the right hand, muzzle down and forward.
    Low,
    /// Standing at the ready (soldiers at their posts).
    Ready,
    /// Shouldered and aimed.
    Aim,
}

/// A rig's standing clips ([`Rig::standing`], indices into its clips)
/// in a rig rebound to another skeleton ([`Rig::for_skeleton`]), whose
/// clips are the ones that bound, renumbered (`moved`: old index to new):
/// each one kept by its new index, one that didn't bind dropped. The old
/// rig's indices mean nothing in the new set (a 39-clip person rig was
/// given index 831 of the people's full set and panicked).
fn rebound_standing(
    standing: [Option<usize>; 2],
    moved: &std::collections::HashMap<usize, usize>,
) -> [Option<usize>; 2] {
    standing.map(|s| s.and_then(|i| moved.get(&i).copied()))
}

impl Rig {
    /// Reads model `hash`'s skeleton and every clip that fits it. For a
    /// `hero` other than Jennifer, the gaits come from the clips everyone shares and the
    /// hero's own group (not the other heroes'), [`Rig::own`] holds
    /// the own group's clips and [`Rig::foreign`] the other heroes';
    /// every clip stays loaded, for the clips picked by name.
    pub fn load(
        source: &mut AssetSource<BufReader<File>>,
        hash: u32,
        gait: Gait,
        hero: Option<Hero>,
    ) -> anyhow::Result<Self> {
        let started = std::time::Instant::now();
        let skeleton = Skeleton::from_nodes(&source.model(hash)?.parse()?.nodes);
        let clips = load_clips(source, &skeleton, &[""])?;
        let mut rig = match hero {
            // Jennifer's gaits and clips were matched against her footage
            // from every clip (rounds 55-153): they stay as they were.
            Some(hero) if hero != Hero::Jennifer => {
                let (allowed, own) = hero_clips(source, hero);
                let mut rig = Rig::new(skeleton, Vec::new(), gait);
                rig.locomotion =
                    Locomotion::choose_where(&clips, |i| allowed.contains(&clips[i].hash));
                rig.foreign = Arc::new(
                    clips
                        .iter()
                        .map(|c| c.hash)
                        .filter(|h| !allowed.contains(h))
                        .collect(),
                );
                rig.clips = Arc::new(clips);
                rig.own = Arc::new(own);
                rig.set_gait(gait);
                rig
            }
            _ => Rig::new(skeleton, clips, gait),
        };
        rig.time_scales = Arc::new(time_scales(source));
        eprintln!(
            "model {hash:08x}: {} bones, {} clips fit ({:.1} s), locomotion {}",
            rig.skeleton.len(),
            rig.clips.len(),
            started.elapsed().as_secs_f32(),
            match &rig.locomotion {
                Some(l) => {
                    let mut c: Vec<_> = l
                        .clips
                        .iter()
                        .map(|(g, &i)| (*g, format!("{:08x}", rig.clips[i].hash)))
                        .collect();
                    c.sort();
                    format!("{c:?}")
                }
                None => "not found".into(),
            }
        );
        Ok(rig)
    }

    /// The clip `gait` plays, if there is one.
    pub fn gait_clip(&self, gait: Gait) -> Option<usize> {
        self.locomotion.as_ref()?.clips.get(&gait).copied()
    }

    /// Root speed (m/s) of the clip `gait` plays, if there is one.
    pub fn gait_speed(&self, gait: Gait) -> Option<f32> {
        let &i = self.locomotion.as_ref()?.clips.get(&gait)?;
        Some(self.clips[i].info.speed)
    }

    /// The rate the clip playing now plays at, at `gait` moving `moved`
    /// m/s, for the character numbered `id` ([`gait_rate`]).
    pub fn play_rate(&self, gait: Gait, moved: f32, id: u32) -> f32 {
        let playing = self
            .animator
            .current()
            .map(|(i, _)| self.clips[i].hash)
            .map(|h| (h, self.time_scales.get(&h).copied()));
        gait_rate(gait, self.gait_speed(gait), moved, playing, id)
    }

    /// This rig's clips on another model's `skeleton`: shared when it has
    /// the same bones, otherwise the clips people play (locomotion, aim,
    /// fall) bound again by bone name. `None` if they don't fit.
    pub fn for_skeleton(&self, skeleton: Skeleton) -> Option<Self> {
        if skeleton.name_hashes == self.skeleton.name_hashes
            && skeleton.parents == self.skeleton.parents
        {
            return Some(Self {
                skeleton: Arc::new(skeleton),
                animator: Animator::default(),
                cues: Vec::new(),
                posted: Vec::new(),
                stowed: false,
                equipped: false,
                completed: false,
                ..self.clone()
            });
        }
        let locomotion = self.locomotion.as_ref()?;
        let fight = npc::FightClips::find(self);
        use m2_engine::aim_sweep::{
            RIFLE_MOVING, RIFLE_MOVING_FIRE, RIFLE_STANDING, RIFLE_STANDING_FIRE,
        };
        let sweeps = RIFLE_STANDING
            .iter()
            .chain(&RIFLE_MOVING)
            .chain(&RIFLE_STANDING_FIRE)
            .chain(&RIFLE_MOVING_FIRE)
            .filter_map(|&h| {
                let h = self.their_clip(h);
                self.clips.iter().position(|c| c.hash == h)
            });
        let mut wanted: Vec<usize> = locomotion
            .clips
            .values()
            .copied()
            .chain(fight.all())
            .chain(sweeps)
            // Their standing mode's second idle and fidget go along.
            .chain(self.standing.into_iter().flatten())
            .collect();
        wanted.sort_unstable();
        wanted.dedup();
        let mut clips = Vec::new();
        let mut moved = std::collections::HashMap::new();
        for i in wanted {
            if let Some(b) = self.clips[i].rebind(&skeleton) {
                moved.insert(i, clips.len());
                clips.push(b);
            }
        }
        let gaits: std::collections::HashMap<Gait, usize> = locomotion
            .clips
            .iter()
            .filter_map(|(g, i)| Some((*g, *moved.get(i)?)))
            .collect();
        if gaits.len() < locomotion.clips.len() {
            return None;
        }
        Some(Self {
            upper: crate::combat::upper_body(&skeleton),
            layers: crate::combat::layers(&skeleton),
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
            skeleton: Arc::new(skeleton),
            clips: Arc::new(clips),
            locomotion: Some(Locomotion {
                clips: gaits,
                forward: locomotion.forward,
            }),
            animator: Animator::default(),
            own: Default::default(),
            foreign: Default::default(),
            theirs: self.theirs.clone(),
            standing: rebound_standing(self.standing, &moved),
            aim_clip: None,
            barrel: self.barrel,
            scripted: None,
            seat_blend: None,
            grapple_blend: None,
            gait: Gait::Idle,
            cues: Vec::new(),
            posted: Vec::new(),
            stowed: false,
            equipped: false,
            completed: false,
            time_scales: self.time_scales.clone(),
        })
    }

    /// The clip this character plays where the alpha names generic clip
    /// `hash` ([`for_character`](Self::for_character)).
    pub fn their_clip(&self, hash: u32) -> u32 {
        self.theirs.get(&hash).copied().unwrap_or(hash)
    }

    /// This (the people's) rig for a character of `HumanAnimationSet`
    /// `who` holding a `class` weapon: every clip the alpha names, its
    /// gaits, aim movement, shuffles, sweeps and fight clips, as the
    /// on-foot table gives them the character
    /// ([`m2_assets::animation_table::character_clip`]), where the rig
    /// has that clip. The 360 picks them so for each character
    /// (locomotion nodes 0x8280BA00 and 0x8280CCB0).
    pub fn for_character(
        &self,
        on_foot: &m2_assets::animation_table::AnimationTable,
        actions: Option<&m2_assets::animation_table::AnimationTable>,
        who: (u32, u32),
        class: u32,
    ) -> Self {
        use m2_assets::animation_table::character_clip;
        let pistol = class == m2_assets::name_hash("pistol");
        use m2_engine::aim_sweep::{
            RIFLE_MOVING, RIFLE_MOVING_FIRE, RIFLE_STANDING, RIFLE_STANDING_FIRE,
        };
        let index = |hash: u32| self.clips.iter().position(|c| c.hash == hash);
        let pick = |key: u32| character_clip(on_foot, key, who, class, |c| index(c).is_some());
        let mut theirs = HashMap::new();
        let keys = npc::FightClips::TABLE_KEYS
            .iter()
            .map(|k| k.1)
            .chain(npc::FightClips::AIM_GAITS)
            .chain(npc::FightClips::AIM_SHUFFLES)
            .chain(RIFLE_STANDING)
            .chain(RIFLE_MOVING)
            .chain(RIFLE_STANDING_FIRE)
            .chain(RIFLE_MOVING_FIRE);
        for key in keys {
            if let Some(p) = pick(key).filter(|p| p.clip != key) {
                theirs.insert(key, p.clip);
            }
        }
        // The actions the people play by name ([`npc::FightClips::ACTION_KEYS`]):
        // the stance and action table's handle, the on-foot table's clip
        // for them; kept by the action's hash.
        // The `Crouched` locomotion's handles, kept by the handle
        // ([`npc::FightClips::CROUCH_HANDLES`]).
        for h in npc::FightClips::CROUCH_HANDLES {
            if let Some(p) = m2_assets::animation_table::handle_clip(on_foot, h, who, class, |c| {
                index(c).is_some()
            }) {
                theirs.insert(h, p.clip);
            }
        }
        if let Some(actions) = actions {
            use m2_assets::animation_table::{action_handle, handle_clip};
            for (stance, action) in npc::FightClips::ACTION_KEYS {
                if let Some(p) = action_handle(actions, stance, action)
                    .and_then(|h| handle_clip(on_foot, h, who, class, |c| index(c).is_some()))
                {
                    theirs.insert(npc::FightClips::action_key(stance, action), p.clip);
                }
            }
        }
        let mut rig = self.clone();
        if let Some(locomotion) = &mut rig.locomotion {
            for (gait, key) in GAIT_KEYS {
                if let Some(i) = pick(key).and_then(|p| index(p.clip)) {
                    locomotion.clips.insert(gait, i);
                }
            }
        }
        rig.theirs = Arc::new(theirs);
        // Their standing mode's second idle and fidget, by handle (as
        // hers, [`crate::held::Moves`]).
        rig.standing = [
            crate::held::SETTLED_HANDLE,
            m2_assets::name_hash(crate::held::FIDGET_HANDLE),
        ]
        .map(|h| {
            m2_assets::animation_table::handle_clip(on_foot, h, who, class, |c| index(c).is_some())
                .filter(|p| p.clip != m2_assets::animation_table::NO_ANIMATION)
                .and_then(|p| index(p.clip))
        });
        // As hers: no hand on the barrel of a pistol.
        rig.barrel = !pistol;
        rig.sweeps = Default::default();
        rig
    }

    /// Its idle clip in words, and how far it turns on the spot; and the
    /// one picked when a turning clip could be (for checking, playtest 8).
    pub fn idle_line(&self) -> String {
        let turn = |i: usize| {
            let c = &self.clips[i];
            format!("{:08x} (turns {:.0} deg)", c.hash, c.info.turn.to_degrees())
        };
        let Some(now) = self
            .locomotion
            .as_ref()
            .and_then(|l| l.clips.get(&Gait::Idle))
        else {
            return "no idle clip".to_owned();
        };
        let any = Locomotion::choose_turning(&self.clips, |_| true, f32::INFINITY)
            .and_then(|l| l.clips.get(&Gait::Idle).copied());
        let held: Vec<String> = [crate::npc::FightClips::READY, crate::npc::FightClips::AIM]
            .iter()
            .filter_map(|&h| self.clips.iter().position(|c| c.hash == h))
            .map(turn)
            .collect();
        let side_on = self
            .clips
            .iter()
            .position(|c| c.hash == crate::npc::FightClips::AIM)
            .and_then(|i| self.aim_offset(i));
        format!(
            "idle {}; with turning clips allowed, {}; rifle ready and aimed {}; aiming turns the body {} deg with her ahead",
            turn(*now),
            any.map_or("none".to_owned(), turn),
            held.join(", "),
            side_on.map_or("?".to_owned(), |d| format!("{d:.0}"))
        )
    }

    fn new(skeleton: Skeleton, clips: Vec<BoundClip>, gait: Gait) -> Self {
        let locomotion = Locomotion::choose(&clips);
        let mut rig = Self {
            upper: crate::combat::upper_body(&skeleton),
            layers: crate::combat::layers(&skeleton),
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
            skeleton: Arc::new(skeleton),
            clips: Arc::new(clips),
            locomotion,
            animator: Animator::default(),
            gait,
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
        };
        rig.set_gait(gait);
        rig
    }

    /// The same clips with the gaits picked from all of them and no own
    /// group: what the people's rigs are made from, whoever the hero is.
    pub fn shared(&self) -> Self {
        let mut rig = Self {
            locomotion: Locomotion::choose(&self.clips),
            own: Default::default(),
            foreign: Default::default(),
            theirs: Default::default(),
            standing: [None; 2],
            aim_clip: None,
            barrel: true,
            scripted: None,
            seat_blend: None,
            grapple_blend: None,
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
            animator: Animator::default(),
            cues: Vec::new(),
            posted: Vec::new(),
            stowed: false,
            equipped: false,
            completed: false,
            ..self.clone()
        };
        rig.set_gait(Gait::Idle);
        eprintln!("people's rig: {}", rig.idle_line());
        rig
    }

    /// Plays on `dt` seconds, keeping the clips' events met for the
    /// taking ([`CUES_KEPT`] at most).
    /// The line's face animation on `dt` seconds, ended past its last
    /// key ([`m2_engine::lip_sync::LipSync::step`]).
    pub fn step_lip(&mut self, dt: f32) {
        if let Some(lip) = &mut self.lip
            && !lip.step(dt)
        {
            self.lip = None;
        }
    }

    /// Plays on by `dt` seconds ([`advance_at`](Self::advance_at)).
    pub fn advance(&mut self, dt: f32) {
        self.advance_at(dt, 1.0);
    }

    /// Plays on by `dt` seconds, the clips at `rate` times their speed
    /// and the blends by the clock ([`Animator::advance_at`]).
    pub fn advance_at(&mut self, dt: f32, rate: f32) {
        let play = dt * rate;
        self.completed |= self.animator.completes_within(play, &self.clips);
        let met = self.cues.len();
        self.animator
            .events_ahead_at(dt, rate, &self.clips, &mut self.cues);
        for &(c, e) in &self.cues[met..] {
            if self.posted.len() < EVENTS_QUEUED
                && let Some(ev) = self.clips.get(c).and_then(|c| c.clip.events.get(e))
            {
                let name = ev.name.to_ascii_lowercase();
                self.stowed |= name.starts_with("stowweapon");
                self.equipped |= name.starts_with("equipweapon");
                self.posted.push(ev.name.clone());
            }
        }
        let over = self.cues.len().saturating_sub(CUES_KEPT);
        self.cues.drain(..over);
        self.animator.advance_at(dt, rate);
        self.kick.step(dt);
        self.aim_clock += dt;
        self.step_aim(dt);
    }

    /// Where the aim points, while the pose takes it.
    fn aims(&self) -> Option<Vec3> {
        self.aim.filter(|_| self.two_handed && self.barrel)
    }

    /// The aim sweeps for moving play, not the standing ones.
    fn aims_moving(&self) -> bool {
        if self.aim_legs {
            self.gait != Gait::Idle
        } else {
            self.animator.upper().is_some()
        }
    }

    /// Fades the aim in and out with `dt` seconds of play, after the
    /// animator's own step.
    ///
    /// From the 360 code: the aim's inputs fade in and out over 0.2 s
    /// (0x8280B6E8, 0x8280AE60), the moving and the standing sweeps
    /// between each other over 0.3 s (0x82808018, 0x82809188 and
    /// 0x82809B98), and an action or a new stance fades in over the pose
    /// on screen with the aim in it ([`m2_engine::screen_fade`]). Another
    /// stance's sweeps come in over the stances' 0.2 s.
    fn step_aim(&mut self, dt: f32) {
        use m2_engine::blend;
        let aiming = self.aims().is_some();
        let moving = f32::from(u8::from(self.aims_moving()));
        let sweeps = self.sweep_clips();
        let a = &mut self.aiming;
        let other = std::mem::replace(&mut a.sweeps, sweeps) != sweeps;
        let began = std::mem::replace(&mut a.holds, self.animator.holds()) != self.animator.holds();
        let turned = a
            .was
            .replace(aiming)
            .is_some_and(|was| was != aiming || (was && other));
        // What the animator fades by itself, it is left to.
        let begin = (turned || (began && (aiming || a.fade.fading()))).then(|| {
            if began {
                self.animator.fade_time()
            } else {
                blend::LAYER
            }
        });
        a.fade.step(dt, begin);
        a.moving = aiming.then(|| match a.moving {
            Some(m) => {
                let step = dt / blend::GAIT;
                m + (moving - m).clamp(-step, step)
            }
            None => moving,
        });
    }

    /// The animator's pose, less the snapshots a fade from the pose on
    /// screen has in it already.
    fn clips_pose(&self) -> Pose {
        if self.aiming.fade.fading() {
            self.animator.live_pose(&self.skeleton, &self.clips)
        } else {
            self.animator.pose(&self.skeleton, &self.clips)
        }
    }

    /// [`Self::clips_pose`] of the gait alone ([`Animator::gait_pose`]).
    fn gait_pose(&self, from_start: bool) -> Pose {
        if self.aiming.fade.fading() {
            self.animator
                .live_gait_pose(&self.skeleton, &self.clips, from_start)
        } else {
            self.animator
                .gait_pose(&self.skeleton, &self.clips, from_start)
        }
    }

    /// A shot fired from the gun she holds: the firing sweeps kicked in
    /// ([`m2_engine::aim_sweep::Kick`]).
    pub fn fired(&mut self) {
        self.kick.fire();
    }

    pub fn set_gait(&mut self, gait: Gait) {
        self.gait = gait;
        if let Some(&clip) = self.locomotion.as_ref().and_then(|l| l.clips.get(&gait)) {
            self.play_gait(clip);
        }
    }

    /// Plays `clip` as a gait of the locomotion node: blended over the
    /// 360's 0.3 s and kept in step with the gait before it
    /// ([`Animator::play_gait`]); standing ([`Gait::Idle`]), on its own
    /// clock ([`Animator::play_standing`]).
    pub fn play_gait(&mut self, clip: usize) {
        if self.gait == Gait::Idle {
            return self.animator.play_standing(clip);
        }
        let length = self.clips[clip].info.duration;
        self.animator.play_gait(clip, length);
    }

    /// Standing aimed upright, a shuffle round on the legs: clip `clip`
    /// played once (from its start when `fresh`), the aim sweep over the
    /// upper body as standing ([`hold_rifle`](Self::hold_rifle)), the
    /// 360's standing locomotion's states 1 and 2 (0x82809D60). Without
    /// the sweeps, the rifle aimed by the whole-body aim clip as before.
    pub fn shuffle_legs(&mut self, clip: usize, fresh: bool, clips: &npc::FightClips) {
        if self.sweep_upper || self.sweep_clips().is_none() {
            self.hold_rifle(Gait::Idle, clips, Carry::Aim);
            return;
        }
        self.shuffling = true;
        self.aim_legs = true;
        self.gait = Gait::Idle;
        self.two_handed = true;
        self.animator.set_upper(None);
        if fresh || self.animator.current().is_none_or(|(c, _)| c != clip) {
            self.animator.play_turn(clip);
        }
    }

    /// Moves at `gait` holding a rifle as `carry` says. Aiming, it is
    /// shouldered: by the whole body standing, by the upper body over the
    /// legs' gait when moving. Otherwise each gait's own clip holds it,
    /// played whole: the on-foot table's clip of the gait for what she
    /// holds (`Upright_Walk_Forward`... rows of her equipment class),
    /// which has it in both hands, with nothing laid over the upper body.
    ///
    /// From the 360 code: not aiming (the human state's aim bits,
    /// `+0x3C >> 14`, 0), the locomotion node's step (0x828071A8) fades in
    /// its gait mix alone (weight +0x11A0, 0x8280B770, as its init
    /// 0x82804AE8 starts it); its hand IK ([`m2_engine::hand_ik`]) is
    /// wired in only aiming (bits 2, 0x8280AE60) and its other upper input
    /// only at bits 1 (0x8280B530). There is no arm of the standing clip
    /// over the gait: the alpha's own carry (the standing right arm over
    /// the walk and the run, from before the gaits were the table's rifle
    /// clips) left the rifle in the standing hand and the front hand where
    /// the gait clip holds it, off the rifle (playtest 11-13, Chris).
    ///
    /// Standing at the ready used to loop the "ready" clip (178a5642), but
    /// that clip is an aim sweep: the on-foot table gives it under handle
    /// `efd70f0a`, entry 18 of the 360 locomotion node's handle list
    /// (0x82B4DA98), one of the four inputs of its `AimNodes_SweepMid`
    /// blend (0x82802B10), and its rifle turns through about 244 degrees
    /// in its one second. Looped, soldiers stood swinging their rifle from
    /// side to side and round again (Brendan's playtest). The 360's
    /// standing locomotion plays the idle clip.
    pub fn hold_rifle(&mut self, gait: Gait, clips: &npc::FightClips, carry: Carry) {
        self.shuffling = false;
        // The 360's sprint with no clip of its own is the sprint (its
        // two-handed one too).
        let gait = match gait {
            Gait::FullSprint if self.gait_clip(gait) == self.gait_clip(Gait::Sprint) => {
                Gait::Sprint
            }
            g => g,
        };
        // Aiming upright (not a hero, who aims in crouched), the 360's
        // locomotion node plays its aim movement on the legs and the aim
        // sweeps over the upper body ([`Rig::sweep`]): the legs' gait is
        // the upright aim gait, where the rig has it and the sweeps.
        // Crouched, the crouched stance's locomotion node plays its own
        // aim movement (`Crouch_Aim_*`, [`npc::FightClips::CROUCH_GAITS`]).
        let back = self.aim_walk == m2_engine::on_foot::AimLegs::Backward;
        let index = npc::FightClips::aim_gait_index(gait, back);
        let crouched = self.crouched && self.crouched_sweeps().is_some();
        let aim_gait = aim_legs_clip(clips, index, crouched)
            .filter(|_| carry == Carry::Aim && !self.sweep_upper && self.sweep_clips().is_some());
        self.aim_legs = aim_gait.is_some();
        if let Some(clip) = aim_gait {
            self.gait = gait;
            self.play_gait(clip);
            self.two_handed = true;
            self.animator.set_upper(None);
            return;
        }
        // Not aiming and going backwards, the node's backward state still
        // plays its backward gaits (0x82809468: the list's entries 5, 3
        // and 1, the `Upright_Aim_*Backward` handles; from the 360 code),
        // over the whole body, its aim sweeps faded out.
        if let Some(clip) = backward_clip(clips, gait, back, carry) {
            self.gait = gait;
            self.play_gait(clip);
            self.two_handed = true;
            self.aim = None;
            self.animator.set_upper(None);
            return;
        }
        let (whole, upper) = rifle_clips(gait, carry, clips, self.gait_clip(Gait::FullSprint));
        match whole {
            Some(clip) => {
                self.gait = gait;
                self.play_gait(clip);
            }
            None => self.set_gait(gait),
        }
        let upper = upper.zip(self.layers.clone());
        self.two_handed = whole.is_some() || upper.is_some();
        if carry != Carry::Aim {
            self.aim = None;
        }
        self.animator.set_upper(upper);
    }

    /// The seat idle's blend ([`Rig::seat_blend`]): each clip held at
    /// the same fraction of its length, the three mixed by weight, the
    /// legs taken to the step clip, then the additive layers laid on.
    pub fn seat_blend_pose(&self) -> Option<Pose> {
        self.blend_pose(self.seat_blend?)
    }

    /// The pose of a [`SeatBlend`]: the weighted held clips, the legs'
    /// step, then the additive layers.
    pub fn blend_pose(&self, blend: SeatBlend) -> Option<Pose> {
        let SeatBlend {
            aims: clips,
            weights,
            at,
            step,
            layers,
        } = blend;
        let mut pose: Option<Pose> = None;
        let mut total = 0.0;
        for (&c, &w) in clips.iter().zip(&weights) {
            if w <= 0.0 {
                continue;
            }
            let clip = self.clips.get(c)?;
            let mut p = clip.sample(&self.skeleton, at * clip.info.duration);
            p.strip_root_motion(self.skeleton.root(), clip.info.pin);
            total += w;
            match &mut pose {
                None => pose = Some(p),
                Some(q) => q.blend(&p, w / total),
            }
        }
        let mut pose = pose?;
        if let Some((c, t, w)) = step.filter(|s| s.2 > 0.0) {
            let clip = self.clips.get(c)?;
            let mut legs = clip.sample(&self.skeleton, t.min(clip.info.duration));
            legs.strip_root_motion(self.skeleton.root(), clip.info.pin);
            let lower =
                m2_engine::partition::weights(&self.skeleton, m2_engine::partition::LOWER_BODY)
                    .unwrap_or_default();
            for ((a, b), k) in pose.0.iter_mut().zip(&legs.0).zip(&lower) {
                *a = a.lerp(b, k * w);
            }
        }
        for (c, t, w) in layers.into_iter().flatten().filter(|l| l.2 > 0.0) {
            let clip = self.clips.get(c)?;
            let mut moved = clip.sample(&self.skeleton, t.min(clip.info.duration));
            let mut from = clip.sample(&self.skeleton, 0.0);
            moved.strip_root_motion(self.skeleton.root(), clip.info.pin);
            from.strip_root_motion(self.skeleton.root(), clip.info.pin);
            for ((a, m), r) in pose.0.iter_mut().zip(&moved.0).zip(&from.0) {
                *a = a.layered(m, r, w);
            }
        }
        Some(pose)
    }

    /// The pose turned to aim along [`Rig::aim`], when aiming.
    pub fn aimed_pose(&self) -> Option<Pose> {
        let want = self.aims()?;
        let mut pose = self.clips_pose();
        if !self.sweep(&mut pose, want) {
            self.point(&mut pose, want);
        }
        Some(pose)
    }

    /// A hero's own aim sweeps for what she holds
    /// ([`crate::held::Held::sweeps`]); `None`: she aims by turning the
    /// aim clip.
    pub fn set_sweeps(&mut self, sweeps: Option<Sweeps>) {
        self.sweeps = std::sync::OnceLock::from(sweeps);
        self.sweep_upper = true;
    }

    /// The rifle's sweep clips, standing and moving, if this rig has them:
    /// the people's by the generic rifle rows, a hero's as
    /// [`set_sweeps`](Self::set_sweeps) gave them.
    pub fn sweep_clips(&self) -> Option<Sweeps> {
        if self.sweep_upper || !self.own.is_empty() {
            return self.sweeps.get().copied().flatten();
        }
        if self.crouched
            && let Some(sweeps) = self.crouched_sweeps()
        {
            return Some(sweeps);
        }
        *self.sweeps.get_or_init(|| {
            use m2_engine::aim_sweep::{
                RIFLE_MOVING, RIFLE_MOVING_FIRE, RIFLE_STANDING, RIFLE_STANDING_FIRE,
            };
            let find = |hs: [u32; 3]| -> Option<[usize; 3]> {
                let mut out = [0; 3];
                for (o, h) in out.iter_mut().zip(hs) {
                    let h = self.their_clip(h);
                    *o = self.clips.iter().position(|c| c.hash == h)?;
                }
                Some(out)
            };
            Some(Sweeps {
                aim: [find(RIFLE_STANDING)?, find(RIFLE_MOVING)?],
                fire: find(RIFLE_STANDING_FIRE)
                    .zip(find(RIFLE_MOVING_FIRE))
                    .map(|(s, m)| [s, m]),
            })
        })
    }

    /// The crouched stance's sweep clips, standing and moving, if this rig
    /// has them: the clips of the generic rifle rows under the crouched
    /// node's sweep handles ([`npc::FightClips::CROUCHED_SWEEPS`]).
    fn crouched_sweeps(&self) -> Option<Sweeps> {
        if self.sweep_upper || !self.own.is_empty() {
            return None;
        }
        *self.crouched_sweeps.get_or_init(|| {
            let [s, m, sf, mf] = npc::FightClips::CROUCHED_SWEEPS;
            let find = |hs: [u32; 3]| -> Option<[usize; 3]> {
                let mut out = [0; 3];
                for (o, h) in out.iter_mut().zip(hs) {
                    let h = self.their_clip(h);
                    *o = self.clips.iter().position(|c| c.hash == h)?;
                }
                Some(out)
            };
            Some(Sweeps {
                aim: [find(s)?, find(m)?],
                fire: find(sf).zip(find(mf)).map(|(s, m)| [s, m]),
            })
        })
    }

    /// Poses the aim along `want` (model space) as the 360 does
    /// ([`m2_engine::aim_sweep`]): the sweeps held at the point for the
    /// aim's yaw from the body, low, mid and high shared by its pitch;
    /// over the whole body standing, over the upper body on the move.
    /// False without the sweep clips.
    fn sweep(&self, pose: &mut Pose, want: Vec3) -> bool {
        use m2_engine::aim_sweep;
        let Some(sets) = self.sweep_clips() else {
            return false;
        };
        let w = want.normalize_or_zero();
        if w == Vec3::ZERO {
            return false;
        }
        let forward = self
            .locomotion
            .as_ref()
            .map_or(m2_math::glam::Vec2::Y, |l| l.forward);
        let mut yaw = w.x.atan2(w.z) - forward.x.atan2(forward.y);
        yaw = (yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
        let pitch = w.y.clamp(-1.0, 1.0).asin();
        // A hero aims in crouched (`Crouched` stance), standing too: the
        // 360's bone tables split her body below.
        let hero = self.sweep_upper || self.aim_legs;
        let moving = self.aims_moving();
        // How much of the moving sweeps, the standing ones the rest.
        let share = self
            .aiming
            .moving
            .unwrap_or_else(|| f32::from(u8::from(moving)));
        // Each group's firing clip, by the shots' kick.
        let fire = sets
            .fire
            .zip(Some(aim_sweep::fire_share(self.kick.weight())))
            .filter(|&(_, share)| share > 0.0);
        let at = aim_sweep::phase(yaw);
        let root = self.skeleton.root();
        let sample = |i: usize| {
            let c = &self.clips[i];
            let mut p = c.sample(&self.skeleton, at * c.info.duration);
            p.strip_root_motion(root, c.info.pin);
            p
        };
        let side = |m: usize, g: usize| {
            let mut p = sample(sets.aim[m][g]);
            if let Some((f, share)) = fire {
                p.blend(&sample(f[m][g]), share);
            }
            p
        };
        let group = |g: usize| {
            if share <= 0.0 {
                return side(0, g);
            }
            if share >= 1.0 {
                return side(1, g);
            }
            let mut p = side(0, g);
            p.blend(&side(1, g), share);
            p
        };
        let [low, mid, high] = aim_sweep::weights(pitch);
        let mut aimed = group(1);
        if low > 0.0 {
            aimed.blend(&group(0), low / (low + mid));
        } else if high > 0.0 {
            aimed.blend(&group(2), high / (high + mid));
        }
        if hero {
            // The 360's mix (`MoveAim`): the legs keep the crouched gait,
            // the upper body takes the aim with the gait's motion from its
            // start laid over it, and the rest (the face, the hips'
            // helpers) the reference pose. The root stays the gait's, as
            // it carries her place.
            let gait = self.gait_pose(false);
            let start = self.gait_pose(!self.shuffling);
            let w = aim_sweep::layer_weight(self.aim_clock, false);
            let rest = self.skeleton.rest_pose();
            let parts = self
                .skeleton
                .name_hashes
                .iter()
                .map(|&h| aim_sweep::part(h));
            for (i, (local, part)) in pose.0.iter_mut().zip(parts).enumerate() {
                *local = match part {
                    aim_sweep::Part::Legs => gait.0[i],
                    aim_sweep::Part::Aim => aimed.0[i].layered(&gait.0[i], &start.0[i], w),
                    aim_sweep::Part::Rest if i != root => rest.0[i],
                    aim_sweep::Part::Rest => *local,
                };
            }
            // Then the 360's `PostIK` (0x82810058, flag 4): the left hand
            // back where the sweep holds it from the right, as the gait's
            // motion moved the arms apart; not with a pistol up
            // ([`m2_engine::hand_ik`]).
            if self.barrel {
                m2_engine::hand_ik::left_to_right(&self.skeleton, pose, &aimed);
            }
            return true;
        }
        lay_aim(
            pose,
            aimed,
            moving.then_some((self.layers.as_deref(), self.upper.as_deref())),
            &self.skeleton,
        );
        true
    }

    /// Aims with clip `clip` (the hero's own pick, which for Mattias and
    /// Chris can be the on-foot table's rather than the aim clip by name):
    /// the aim's hands are found again from it.
    pub fn set_aim_clip(&mut self, clip: Option<usize>) {
        self.aim_clip = clip;
        self.hands = Default::default();
    }

    /// The (rear, front) hands of the aim pose
    /// ([`aim_hands`](crate::combat::aim_hands)).
    pub fn aim_hands(&self) -> Option<(usize, usize)> {
        *self.hands.get_or_init(|| crate::combat::aim_hands(self))
    }

    /// The hand that carries the rifle low: her right (the aim pose holds
    /// it in whichever hand is rear, [`Rig::aim_hands`]).
    pub fn rifle_hand(&self) -> Option<usize> {
        crate::combat::hands(&self.skeleton).map(|(right, _)| right)
    }

    /// Aims along `dir` (world space) for a body turned to `facing`, or
    /// stops aiming (`None`).
    pub fn aim_along(&mut self, facing: f32, dir: Option<Vec3>) {
        let forward = self
            .locomotion
            .as_ref()
            .map_or(m2_math::glam::Vec2::Y, |l| l.forward);
        let turn = Quat::from_rotation_y(facing - forward.x.atan2(forward.y));
        self.aim = dir.map(|d| turn.inverse() * d);
    }

    /// How far the rifle in an aiming pose points off `want` (model
    /// space): (yaw, pitch) radians to turn it by, the barrel taken as the
    /// line from the rear hand to the front.
    pub fn aim_error(&self, pose: &Pose, want: Vec3) -> Option<(f32, f32)> {
        let (rh, lh) = self.aim_hands()?;
        let nodes = self.skeleton.model_matrices(pose);
        let barrel = (nodes[lh].w_axis - nodes[rh].w_axis).truncate();
        let (b, w) = (barrel.normalize_or_zero(), want.normalize_or_zero());
        if b == Vec3::ZERO || w == Vec3::ZERO {
            return None;
        }
        let yaw = |v: Vec3| v.x.atan2(v.z);
        let mut turn = (yaw(w) - yaw(b)).rem_euclid(std::f32::consts::TAU);
        if turn > std::f32::consts::PI {
            turn -= std::f32::consts::TAU;
        }
        Some((
            turn,
            w.y.clamp(-1.0, 1.0).asin() - b.y.clamp(-1.0, 1.0).asin(),
        ))
    }

    /// How far the aim clip `clip`'s rifle points off the way the body
    /// faces, degrees (the clip stands side-on): what the aim turns the
    /// body by with her straight ahead.
    pub fn aim_offset(&self, clip: usize) -> Option<f32> {
        let forward = self
            .locomotion
            .as_ref()
            .map_or(m2_math::glam::Vec2::Y, |l| l.forward);
        let pose = self.clips[clip].sample(&self.skeleton, 0.0);
        let ahead = Vec3::new(forward.x, 0.0, forward.y);
        self.aim_error(&pose, ahead)
            .map(|(yaw, _)| yaw.to_degrees())
    }

    /// Turns an aiming pose so the rifle points along `want` (model
    /// space): standing, the whole body turns to it (the aim clip stands
    /// side-on to the target); over moving legs, the upper body twists at
    /// the waist (within reason). The barrel's rise or drop is made up at
    /// the waist either way.
    fn point(&self, pose: &mut Pose, want: Vec3) {
        let Some((yaw, _)) = self.aim_error(pose, want) else {
            return;
        };
        let root = self.skeleton.root();
        let waist = self.upper.as_ref().and_then(|mask| {
            (0..mask.len()).find(|&n| mask[n] && self.skeleton.parents[n].is_none_or(|p| !mask[p]))
        });
        let turn_at = |pose: &mut Pose, node: usize, by: Quat| {
            // The node's turn in model space, made local to its parent.
            let nodes = self.skeleton.model_matrices(pose);
            let parent = self.skeleton.parents[node].map_or(Quat::IDENTITY, |p| {
                nodes[p].to_scale_rotation_translation().1
            });
            let local = &mut pose.0[node];
            local.rotation = (parent.inverse() * by * parent * local.rotation).normalize();
        };
        if self.animator.upper().is_none() {
            let local = &mut pose.0[root];
            let by = Quat::from_rotation_y(yaw);
            local.rotation = (by * local.rotation).normalize();
            local.translation = by * local.translation;
        } else if let Some(w) = waist {
            turn_at(
                pose,
                w,
                Quat::from_rotation_y(yaw.clamp(-MAX_TWIST, MAX_TWIST)),
            );
        }
        let Some(((_, pitch), w)) = self.aim_error(pose, want).zip(waist) else {
            return;
        };
        let level = want.with_y(0.0).normalize_or(Vec3::Z);
        let axis = level.cross(Vec3::Y);
        let pitch = pitch.clamp(-MAX_BEND, MAX_BEND);
        turn_at(pose, w, Quat::from_axis_angle(axis, pitch));
    }

    /// The next gait, slowest after fastest.
    pub fn cycle_gait(&mut self) {
        self.set_gait(match self.gait {
            Gait::Idle => Gait::Walk,
            Gait::Walk => Gait::Run,
            Gait::Run => Gait::Sprint,
            Gait::Sprint => Gait::FullSprint,
            Gait::FullSprint => Gait::Idle,
        });
    }

    /// Posed node matrices and skinning matrices, model space.
    pub fn posed(&self) -> (Vec<Mat4>, Vec<Mat4>) {
        let pose = match &self.scripted {
            Some(held) => held.pose(&self.skeleton),
            None => self
                .seat_blend_pose()
                .or_else(|| self.blend_pose(self.grapple_blend?))
                .unwrap_or_else(|| {
                    let live = self.aimed_pose().unwrap_or_else(|| self.clips_pose());
                    self.aiming.fade.draw(live)
                }),
        };
        let mut pose = pose;
        if let Some(lip) = &self.lip {
            m2_engine::lip_sync::apply(&mut pose.0, &self.skeleton.name_hashes, &lip.poses());
        }
        let nodes = self.skeleton.model_matrices(&pose);
        let skin = nodes
            .iter()
            .zip(&self.skeleton.inverse_bind)
            .map(|(m, ib)| *m * *ib)
            .collect();
        (nodes, skin)
    }
}

/// A sound one of the clips' events asks for (`fol_grenade_sidethrow`):
/// its name and category (`sound`, `sound_surface`, `sound_weapon`),
/// where, and whether it is the player's own.
#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    pub name: String,
    pub category: String,
    pub at: Vec3,
    pub hers: bool,
    /// The person's sound set (their template's `SoundEffect`), the
    /// wildcard for none.
    pub set: u32,
    /// The `Sounds` table parameter the category gives it
    /// ([`cue_param`]).
    pub param: u32,
    /// How much of the person is under water, 0 to 1, for a surface sound
    /// ([`m2_engine::audio::PARAM_WATER`]); 0 for the others.
    pub water: f32,
}

/// The `Sounds` table parameter a clip's sound event of `category` asks
/// with: for `sound_surface`, what the ground under the person is made of
/// (`ground`, a surface word); for `sound_weapon`, the sound set of the
/// weapon in their hands (`weapon`); for `sound`, any.
///
/// From the 360 code (`SoundEvt_OnItemMessage` 0x8235DBA0): the surface
/// one is the material of the person's body, else of the ground a probe
/// finds (0x8235E600); the weapon one is the primary weapon's
/// `SoundEffect` set; a missing set is the wildcard. Inferred: the
/// port's surface word of the triangle under them stands for the
/// material (the table's footstep parameters hash as those words:
/// `TERRAIN_DIRT`, `ASPHALT`, ...). The value the 360 sends with it is how
/// much of the person is under water ([`Cue::water`]).
pub fn cue_param(category: &str, ground: u32, weapon: Option<u32>) -> u32 {
    use m2_assets::animation_table::ANY;
    match category.to_ascii_lowercase().as_str() {
        "sound_surface" => ground,
        "sound_weapon" => weapon.filter(|&s| s != 0).unwrap_or(ANY),
        _ => ANY,
    }
}

#[cfg(test)]
mod cue_tests {
    use super::cue_param;
    use m2_assets::animation_table::ANY;

    #[test]
    fn a_clip_sound_asks_by_its_ground_its_weapon_or_nothing() {
        let dirt = m2_assets::name_hash("TERRAIN_DIRT");
        assert_eq!(cue_param("sound_surface", dirt, Some(7)), dirt);
        assert_eq!(cue_param("sound_weapon", dirt, Some(7)), 7);
        assert_eq!(cue_param("sound_weapon", dirt, None), ANY);
        assert_eq!(cue_param("sound", dirt, Some(7)), ANY);
        assert_eq!(cue_param("Sound_Surface", 0, None), 0);
    }
}

/// The most an aiming upper body twists at the waist from the legs,
/// radians.
const MAX_TWIST: f32 = 1.3;
/// And bends up or down.
const MAX_BEND: f32 = 0.9;

/// A person's face is kept on the GPU this many frames after they were
/// last drawn.
const FACE_KEPT: u64 = 600;

/// Who or what a dark patch ([`m2_engine::blob_shadow`]) lies under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PatchUnder {
    Her,
    /// Anyone else.
    Person,
    /// The vehicle at this place in [`Scene::vehicles`].
    Vehicle(usize),
    /// A delivery's aircraft or what it carries.
    Flight,
}

#[derive(Debug)]
pub struct Scene {
    /// Photo mode hides her body ([`crate::photo`]); nothing else reads it.
    pub hide_player: bool,
    /// The opacity each vehicle and its riders were last drawn with, while
    /// a check asks ([`crate::spawn_fade_check`]).
    pub drawn_opacity: Option<crate::spawn_fade_check::Drawn>,
    /// The vehicles coming up since they were spawned.
    pub spawn_fades: SpawnFades,
    /// How many times [`Self::update`] has brought the streaming up to
    /// date (once a frame), for the scripts' `WaitForStreaming`.
    pub updates: u32,
    /// People's faces on the GPU, by the person's own number, with the
    /// frame each was last drawn in: freed once they have not been drawn
    /// for a while ([`FACE_KEPT`]).
    faces: HashMap<u64, (m2_engine::MorphedFace, u64)>,
    /// Where what moves was last frame: the motion blur leaves out what
    /// changed place.
    places: m2_render::Places,
    /// The frame being drawn shows the step the last one showed: the
    /// window drew again before the next tick was due.
    pub repeated_frame: bool,
    /// Her face on the GPU ([`crate::player::Player::face`]).
    hero_face: m2_engine::MorphedFace,
    /// Frames drawn.
    frame: u64,
    /// The grid, drawn when there is no island.
    ground: (VertexBufferHandle, IndexBufferHandle, MaterialId),
    /// The vehicles (the mission scripts' objects, the island's entities)
    /// that are ruins of one ([`crate::mission::is_ruin`]): they stand
    /// wrecked when they load.
    pub ruins: std::collections::HashSet<u32>,
    /// The crews the mission scripts' layers seat in their vehicles, by
    /// guid ([`m2_game::mission::Mission::crew_of`]): an entity's own
    /// riders where its template has none.
    pub mission_crews: std::collections::HashMap<u32, Vec<(String, String)>>,
    /// Whom the scripts seated in a vehicle not theirs in play yet, by its
    /// guid: (seat, rider template, or `None` where one got out again). They
    /// join its crew as it comes in ([`seat_boarded`]).
    pub boarded: std::collections::HashMap<u32, Vec<Boarded>>,
    /// The entities whose vehicle the mission scripts have (made, or took
    /// over from the layers): one vehicle per entity, so the layers don't
    /// build these again ([`scripts_find`]).
    pub script_owned: std::collections::HashSet<u32>,
    /// The layers' vehicles still loading that the scripts asked for: each
    /// is theirs as it loads ([`ParkedVehicle::take_for_scripts`]).
    pub adopt_on_load: std::collections::HashSet<u32>,
    /// How many [`Loaded::WorldVehicle`]s have arrived for each entity,
    /// so whoever asked for one knows when it came
    /// ([`crate::traffic::Traffic::spawn`]).
    pub world_loads: std::collections::HashMap<u32, u32>,
    /// The layers' props with a crew aboard, as the scripts last had them
    /// ([`m2_game::mission::Mission::crews_aboard`]): each prop's guid and
    /// its riders' (seat, guid, template). The PMC HQ's interior
    /// (`HqInterior`, model 39af17dc) carries Fiona so, and the recruits'
    /// interior pieces their recruits; [`crate::hijack`] seats them.
    pub prop_crews: Vec<m2_game::mission::CrewAboard>,
    /// Where those riders sit in the world now, and facing: (rider guid,
    /// place, yaw), for the mission to tell the scripts (a starter's
    /// `Talk` is offered by where she is).
    pub prop_rider_spots: Vec<(u32, Vec3, f32)>,
    /// Gunners killed on their emplaced guns, for the scripts to hear of:
    /// his guid, and whether she did it.
    pub gunners_killed: Vec<(u32, bool)>,
    pub world: Option<World>,
    pub models: Vec<Placed>,
    pub materials: MaterialCache,
    pub source: Option<AssetSource<BufReader<File>>>,
    /// Where the camera should start: (eye, target).
    pub focus: (Vec3, Vec3),
    /// The player on the island.
    pub player: Option<Player>,
    /// Who the player is.
    pub hero: Hero,
    /// The model the scripts dressed the hero in (`Player.SetOutfit`:
    /// the wardrobe's pick, `pmc_hum_jen_v3`), by name hash, worn in
    /// place of the hero template's; dropped when another hero is played.
    pub outfit: Option<u32>,
    /// What the people's rigs are made from, whoever the hero is:
    /// Jennifer's skeleton and every clip that fits it, with the gaits
    /// everyone's clips give ([`Rig::shared`]). Made once: switching hero
    /// leaves the people be.
    people_rig: Option<Rig>,
    /// The on-foot table the people's clips are picked from, and the
    /// stance and action table that gives their actions' handles.
    on_foot: Option<m2_assets::animation_table::AnimationTable>,
    stance_actions: Option<m2_assets::animation_table::AnimationTable>,
    /// Online co-op: the other player's hero ([`Scene::load_puppet`]).
    pub puppet: Option<crate::puppet::Puppet>,
    /// Drivable vehicles near the spawn.
    pub vehicles: Vec<ParkedVehicle>,
    /// Whether up to [`PARKED`] of the catalogue's vehicles are parked by
    /// her as she starts: not the game's, so not with a mission (the
    /// plain launch's included), where only those the layers and scripts
    /// place stand.
    pub park: bool,
    /// The people the layers place.
    pub people: People,
    /// The vehicles' riders, drawn in their seats
    /// ([`crate::hijack::Rider`]).
    pub riders: Vec<crate::hijack::Rider>,
    /// Those killed in a vehicle's seat, while their death plays there.
    pub dying_riders: Vec<crate::hijack::DyingRider>,
    /// A vehicle's or emplaced gun's crew killed since
    /// [`crate::game::Game`] last saw to what they leave: where their gun
    /// lies, their template, and whether they died in the seat (not once
    /// out of a destroyed vehicle).
    pub seat_deaths: Vec<(Vec3, String, bool)>,
    pub arsenal: Arsenal,
    /// Fuel tanks and barrels that blow up when hit.
    pub explosives: Vec<crate::combat::Explosive>,
    /// What the loaded state layers place (a mission's gates).
    pub props: Props,
    /// Names what is drawn below its finest level beside her (#1754).
    coarse_log: m2_engine::coarse_log::CoarseLog,
    /// Names foliage drawn large close to the camera (#1554).
    close_foliage_log: m2_engine::close_foliage::CloseLog,
    /// Names what is drawn as a line from one vehicle to another (#1648).
    line_log: crate::vehicle_lines::LineLog,
    /// Whose the dark patches of the last frame drawn are, for
    /// `--dark-patch-check`.
    pub dark_patches: Vec<PatchUnder>,
    /// One left out of the frame, for `--dark-patch-check` to see what it
    /// darkens; nothing else sets it.
    pub without_patch: Option<PatchUnder>,
    /// The mission scripts' deliveries by helicopter.
    pub flights: Flights,
    /// Air strikes' aircraft and ordnance in flight.
    pub strikes: crate::strikes::Strikes,
    /// Mesh and materials for shots, flashes, fire and smoke.
    effects: Effects,
    /// The game's own particle effects, once the island is loaded; the
    /// spheres stand in for fire and smoke without them.
    pub particles: Option<crate::particles::ParticleDraw>,
    /// The decals' draw ([`crate::decal_draw`]).
    pub decal_draw: Option<crate::decal_draw::DecalDraw>,
    /// Draw no fire or smoke at all (`--no-fx`, to measure what they cover).
    pub hide_fx: bool,
    vehicle_loads: Option<Receiver<Loaded>>,
    /// The archive's vehicle, person and weapon models, once found.
    pub catalogue: Option<Catalogue>,
    pub install: Option<Install>,
    /// Vehicles loaded on request ([`Scene::load_vehicle`]).
    requests: crate::requests::Requests<Loaded>,
    /// Sleeping vehicles whose model is being read again
    /// ([`Scene::hibernate_vehicles`]), by index.
    vehicle_wakes: HashMap<usize, Instant>,
    /// Vehicles whose model came back since [`take_woken`](Self::take_woken):
    /// index and seconds from asking to drawing.
    woken: Vec<(usize, f32)>,
    /// Per vehicle, its model and its template's `HibernationControl`
    /// `Distance` ([`m2_engine::TemplateDb::hibernation_for`]), read once.
    vehicle_sleep: Vec<(u32, f32)>,
    /// Per vehicle, its model's quality band and level
    /// ([`Scene::hibernate_vehicles`]).
    vehicle_level: Vec<VehicleLevel>,
    /// Every slot given to another vehicle so far, in order
    /// ([`reused_since`](Self::reused_since)).
    reused: Vec<usize>,
    /// The slot a hijack plays on: given to no other vehicle meanwhile.
    pub hijacked_slot: Option<usize>,
    /// `M2_KEEP_VEHICLE_MODELS` set: no vehicle's model is ever let go
    /// (the old behaviour, for measuring against).
    keep_vehicle_models: bool,
    /// Chunks wrecks have thrown, flying or lying ([`Chunk`]).
    pub chunks: Vec<Chunk>,
    /// The chunks' models by hash, `None` while one loads.
    chunk_models: HashMap<u32, Option<GpuModel>>,
    /// The scripts' markers drawn as models, set each tick by the mission
    /// ([`crate::marker_models`]).
    pub marker_models: Vec<crate::marker_models::MarkerModel>,
    /// Their models by hash, with their nodes' name hashes (`None` while
    /// loading or when one could not be read).
    marker_meshes: HashMap<u32, Option<MarkerMesh>>,
    /// What the log has said the markers are drawn with.
    marker_log: crate::marker_models::DrawnLog,
    /// What each vehicle (by model and label) shows over its exhausts
    /// while it has a driver: (node, the effect), read once.
    hazes: HashMap<(u32, String), Vec<(usize, m2_engine::vehicle_parts::ModelEmitter)>>,
    /// The particle effects each vehicle (by model and label) gives off
    /// from its exhausts while it has a driver: (node, effect template's
    /// name hash), read once.
    pub smokes: HashMap<(u32, String), Vec<(usize, u32)>>,
    /// The effects each vehicle (by model and label) shows as it moves
    /// through water, with where each sits on it
    /// ([`m2_engine::water_effects`]), read once.
    pub splashes: HashMap<(u32, String), Vec<(Mat4, m2_engine::water_effects::WaterEffect)>>,
    /// Each vehicle model's engine sound set, read once.
    pub engine_sets: HashMap<u32, u32>,
    /// When the scene began: the clock those run by.
    began: std::time::Instant,
    /// Time spent streaming since this was last cleared: the island's
    /// streamer, vehicles and people, and the state layers' props.
    pub streamed: [Duration; 3],
}

/// What the scripts find for their object `g` (an entity of the layers
/// too, for the vehicles a state layer parks): one vehicle per entity, as
/// the 360's layer loader makes each entity once (0x823E6AB8 ->
/// 0x82408C30), and the scripts' handle on it is that same object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptsFind {
    /// The layers' vehicle, in [`Scene::vehicles`] at this index: theirs.
    Layers(usize),
    /// The layers have asked for it and it is still loading: theirs as it
    /// loads ([`Scene::adopt_on_load`]).
    LayersLoading,
    /// None: the scripts load their own.
    Nothing,
}

/// [`ScriptsFind`] for the scripts' object `g`, among `vehicles`, where
/// `layers_asked` says whether the layers have asked for an entity's
/// vehicle (placed or still loading).
pub fn scripts_find(
    vehicles: &[ParkedVehicle],
    layers_asked: impl Fn(u32) -> bool,
    g: u32,
) -> ScriptsFind {
    match vehicles
        .iter()
        .position(|v| v.spot.is_some_and(|(e, _, _)| e == g))
    {
        Some(i) => ScriptsFind::Layers(i),
        None if layers_asked(g) => ScriptsFind::LayersLoading,
        None => ScriptsFind::Nothing,
    }
}

/// Whether the layers may build entity `entity`'s vehicle: not one the
/// scripts have ([`Scene::script_owned`]).
pub fn layers_may_build(script_owned: &std::collections::HashSet<u32>, entity: u32) -> bool {
    !script_owned.contains(&entity)
}

/// A vehicle's turrets' motion between steps, kept beside it
/// ([`crate::combat::Combat::turret_motion`], by its index) rather than in
/// [`ParkedVehicle`], so a vehicle made anywhere needs none of it.
#[derive(Clone, Debug, Default)]
pub struct TurretMotion {
    /// Each aimer's pitch rate, and its main gun's, radians a second: the
    /// 360's pitch spring's state ([`m2_engine::vehicle::pitch_spring`]).
    pub aim_rates: Vec<f32>,
    pub gun_rate: f32,
    /// The yaw its main turret wants (the 360's turret +0xC) while it is
    /// asked another, the long way round ([`m2_engine::turret_way`]).
    pub yaw_wanted: Option<f32>,
    /// Which of its turrets ([`m2_engine::VehicleSpec::aimers`]) were let
    /// go and are turning back to centre
    /// ([`m2_engine::vehicle::Aimer::centre`]).
    pub centring: Vec<bool>,
}

/// A vehicle to drive: what it is, its model, and its body once placed.
#[derive(Debug)]
pub struct ParkedVehicle {
    pub spec: VehicleSpec,
    pub model: GpuModel,
    pub id: Option<VehicleId>,
    /// Blown up: can't be driven.
    pub wrecked: bool,
    /// The mission scripts' object it is, if theirs; placed where they
    /// say rather than parked.
    pub guid: Option<u32>,
    /// Where the island's layers park it (position, yaw), if the game's
    /// own: the entity and its spot.
    pub spot: Option<(u32, Vec3, f32)>,
    /// Who rides in it, as its template's `Rider` records say: each
    /// seat's name (`seat_driver`) and its rider's template name
    /// (`Guerilla Soldier`). Drawn in their seats near her
    /// ([`crate::hijack::Rider`]).
    pub crew: Vec<(String, String)>,
    /// How far its turret is turned from straight ahead, radians
    /// (anticlockwise from above).
    pub turret: f32,
    /// While a hijack plays on it: the nodes its hijack clip moves (the
    /// hatch thrown open) and those under them, model space, over its
    /// posed nodes ([`crate::hijack::Hijacks::place`]).
    pub hijack_nodes: Vec<(usize, Mat4)>,
    /// Its doors swung open ([`m2_engine::vehicle_door`]): node name hash,
    /// axis and angle, radians.
    pub door_turns: Vec<(u32, Vec3, f32)>,
    /// How far its gun is raised, radians (down is negative).
    pub gun: f32,
    /// How far each of its [`aimers`](m2_engine::VehicleSpec::aimers) is
    /// turned and tilted (yaw, pitch), radians; one not yet aimed is
    /// straight ahead.
    pub aims: Vec<(f32, f32)>,
    /// How far it has rolled, metres (backwards less), for turning a
    /// tracked vehicle's road wheels; a helicopter's: how far its rotors
    /// have turned, radians.
    pub rolled: f32,
    /// Its fake wheels ([`m2_engine::fake_wheel`]), bound on its first
    /// step (`None` until then; empty for a vehicle without any).
    pub fake_wheels: Option<Vec<m2_engine::fake_wheel::FakeWheel>>,
    /// Shells its cannon has fired.
    pub fired: u32,
    /// Rounds its machine gun has fired.
    pub mg_fired: u32,
    /// Rounds her own fire has taken from each of its other mounted
    /// guns' clips ([`Self::take_round`]): weapon template, the nodes it
    /// fires from, its twin number ([`Self::coupled`]), rounds.
    pub mount_fired: Vec<(u32, Vec<Option<usize>>, usize, u32)>,
    /// Damage it has taken, of its [`most_health`](Self::most_health).
    pub damage: f32,
    /// Damage taken since its AI driver last read it, as a share of its
    /// health (0x822FA988's hit record; the alpha keeps no source).
    pub hit: f32,
    /// Its parts as they stand: dented, broken, thrown off
    /// ([`m2_engine::vehicle_damage`]), if its model and template say.
    pub parts: Option<PartDamage>,
    /// The parts it has thrown off, falling and lying where they fell.
    pub loose: Vec<LoosePart>,
    /// Whether its wreck has thrown its chunks ([`Chunk`]); a vehicle
    /// loaded wrecked never does.
    pub debris_thrown: bool,
    /// Taken away for good ([`leave`](Self::leave)): an empty slot, never
    /// put up again, for the next vehicle that loads.
    pub gone: bool,
}

impl ParkedVehicle {
    /// The object it is: the layers' or traffic's entity, else the
    /// scripts' guid.
    pub fn object(&self) -> Option<u32> {
        self.spot.map(|(e, _, _)| e).or(self.guid)
    }

    /// Its model `cpu` made again as it wakes in slot `fades.1`: sent by
    /// traffic or a spawner it comes up again (0x823FCB98 runs each time a
    /// model is made). Whether it took the model.
    fn wake(
        &mut self,
        backend: &mut dyn RenderBackend,
        materials: &mut MaterialCache,
        cpu: &CpuModel,
        fades: (&mut SpawnFades, usize),
    ) -> Result<bool, m2_render::BackendError> {
        let woke = self.model.reload(backend, materials, cpu)?;
        if woke {
            fades.0.model_up(fades.1, self.object());
        }
        Ok(woke)
    }

    /// Takes it away for good: its layer went, the scripts removed it, or
    /// the traffic or the pursuit that sent it let it go. Its slot stays
    /// (the scene's vehicles are kept by index), but nothing finds, places
    /// or reports it again; its model's buffers go at the next look
    /// ([`Scene::hibernate_vehicles`]) and the next vehicle that loads
    /// takes the slot. Returns its body, to take out of the physics.
    pub fn leave(&mut self) -> Option<VehicleId> {
        self.guid = None;
        self.spot = None;
        self.gone = true;
        self.crew.clear();
        self.loose.clear();
        self.id.take()
    }

    /// Makes the layers' vehicle the scripts' object `g`, as the scripts'
    /// own would be ([`Loaded::MissionVehicle`]): their guid on it, their
    /// crew in it where the scripts' layers seat one, and a ruin's wreck if
    /// it hasn't come down yet. Where it stands, its body and everything
    /// else stay.
    pub fn take_for_scripts(&mut self, g: u32, crew: Option<&Vec<(String, String)>>, ruin: bool) {
        self.guid = Some(g);
        if let Some(own) = crew.filter(|c| !c.is_empty()) {
            self.crew = own.clone();
        }
        if ruin && self.id.is_none() {
            self.wrecked = true;
            self.debris_thrown = true;
        }
    }
}

/// A seat of a vehicle not in play yet, and who the scripts have in it now
/// ([`Scene::boarded`]).
pub type Boarded = (String, Option<String>);

/// Seats those the scripts put in a vehicle before it came into play, each
/// in place of whoever has that seat; the rest of its crew stays. A seat
/// somebody left again is empty. From the
/// 360 code: a vehicle's riders are made with it (0x82408C30), and
/// `Vehicle.Enter` (0x82347558) moves one person into one seat, putting out,
/// of the others, only the one who sits there (0x822A03F8).
pub fn seat_boarded(crew: &mut Vec<(String, String)>, boarded: Option<Vec<Boarded>>) {
    let hash = |seat: &str| crate::hijack::seat_hash(seat);
    for (seat, who) in boarded.into_iter().flatten() {
        crew.retain(|c| hash(&c.0) != hash(&seat));
        crew.extend(who.map(|who| (seat, who)));
    }
}

/// A part a vehicle threw off (a door, the hood): drawn from the
/// vehicle's model, its own node's pieces alone, where it flew.
#[derive(Clone, Debug, PartialEq)]
pub struct LoosePart {
    /// The vehicle's place when the part came off.
    pub from: Mat4,
    /// The part's middle then, world space.
    pub centre: Vec3,
    /// How far it has moved from there, and how fast it goes.
    pub offset: Vec3,
    pub velocity: Vec3,
    /// What it turns about, and how far it has turned (radians).
    pub axis: Vec3,
    pub angle: f32,
    /// How fast it turns, radians a second.
    pub spin: f32,
    /// The height it comes to rest at (its middle).
    pub ground: f32,
    /// Per node of the vehicle's model, whether it isn't the part's.
    pub hidden: Vec<bool>,
    pub age: f32,
}

/// How a thrown-off part flies: out from the vehicle's middle and up,
/// m/s, turning so many radians a second, and how long it lies before
/// it is gone, seconds. Invented: the game throws it as a loose object
/// of its own (`CreateObject`), with physics this alpha doesn't have.
const LOOSE_OUT: f32 = 2.5;
const LOOSE_UP: f32 = 3.5;
const LOOSE_SPIN: f32 = 5.0;
const LOOSE_LASTS: f32 = 120.0;
/// Thrown-off parts kept a vehicle at most.
const LOOSE_MOST: usize = 12;

impl LoosePart {
    /// Its place now.
    pub fn world(&self) -> Mat4 {
        Mat4::from_translation(self.centre + self.offset)
            * Mat4::from_axis_angle(self.axis, self.angle)
            * Mat4::from_translation(-self.centre)
            * self.from
    }

    /// Flies `dt` on: falls until its middle is down on the ground, then
    /// lies there.
    pub fn step(&mut self, dt: f32) {
        self.age += dt;
        if self.velocity == Vec3::ZERO {
            return;
        }
        self.velocity.y -= m2_engine::physics::WORLD_GRAVITY * dt;
        self.offset += self.velocity * dt;
        self.angle += self.spin * dt;
        if self.centre.y + self.offset.y <= self.ground {
            self.offset.y = self.ground - self.centre.y;
            self.velocity = Vec3::ZERO;
        }
    }
}

/// A chunk a wreck threw (its template's `DebrisEffect`: `Chunk_aa`'s
/// model), flying, then lying where it fell until its time is up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chunk {
    /// Its template's model.
    pub model: u32,
    pub at: Vec3,
    pub velocity: Vec3,
    /// How it turns as it flies: about `axis`, `spin` radians a second.
    pub axis: Vec3,
    pub angle: f32,
    pub spin: f32,
    pub age: f32,
    /// How long it lasts, seconds (between its record's `MinChunkTime`
    /// and `MaxChunkTime`).
    pub lasts: f32,
}

/// The chunks kept at most, all wrecks' together, the oldest going first
/// (invented: a bound on what is drawn, not the game's).
const CHUNKS_MOST: usize = 64;
/// How steeply chunks leave, radians above level, least and most
/// (invented: the records give a speed, not a direction).
const CHUNK_RISE: (f32, f32) = (0.5, 1.1);

impl Chunk {
    /// Its place now.
    pub fn place(&self) -> Mat4 {
        Mat4::from_translation(self.at) * Mat4::from_axis_angle(self.axis, self.angle)
    }

    /// Flies `dt` on, falling; `ground` gives how far below a point the
    /// ground is within a reach, if it is: there it stops and lies.
    pub fn step(&mut self, dt: f32, ground: impl Fn(Vec3, f32) -> Option<f32>) {
        self.age += dt;
        if self.velocity == Vec3::ZERO {
            return;
        }
        self.velocity.y -= m2_engine::physics::WORLD_GRAVITY * dt;
        let step = self.velocity * dt;
        if step.y < 0.0
            && let Some(d) = ground(self.at, -step.y)
        {
            self.at += step.with_y(-d);
            self.velocity = Vec3::ZERO;
            return;
        }
        self.at += step;
        self.angle += self.spin * dt;
    }
}

/// The chunks a wreck standing at `body` (its box `bounds`, model space)
/// throws, as its template's `DebrisEffect` records say: per record
/// between `iMinChunks` and `iMaxChunks` of its chunk, from the
/// vehicle's middle, leaving at between `MinChunkVel` and `MaxChunkVel`
/// m/s and lasting between `MinChunkTime` and `MaxChunkTime` seconds.
/// Which way each goes ([`CHUNK_RISE`], any heading) and how it turns
/// ([`LOOSE_SPIN`]) are invented; `seed` picks within the ranges.
/// Records whose chunk has no model throw nothing (a fuel can, which is
/// a pickup).
pub fn throw_chunks(
    debris: &[m2_engine::vehicle_damage::Debris],
    body: Mat4,
    bounds: (Vec3, Vec3),
    seed: u32,
) -> Vec<Chunk> {
    // Near seeds spread apart before xorshift32 takes over.
    let mut state = (seed ^ 0x2545_f491).wrapping_mul(0x9e37_79b9) | 1;
    let mut random = move || {
        // xorshift32, in [0, 1).
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        (state >> 8) as f32 / (1u32 << 24) as f32
    };
    for _ in 0..4 {
        random();
    }
    let between = |r: f32, (lo, hi): (f32, f32)| lo + (hi - lo) * r;
    let middle = body.transform_point3((bounds.0 + bounds.1) * 0.5);
    let mut out = Vec::new();
    for d in debris {
        let Some(model) = d.model else { continue };
        let (lo, hi) = d.count;
        let n = lo + ((hi - lo + 1) as f32 * random()) as u32;
        for _ in 0..n.min(hi) {
            let heading = random() * std::f32::consts::TAU;
            let rise = between(random(), CHUNK_RISE);
            let way = Vec3::new(
                heading.cos() * rise.cos(),
                rise.sin(),
                heading.sin() * rise.cos(),
            );
            let axis = Vec3::new(random() - 0.5, 0.5, random() - 0.5).normalize();
            out.push(Chunk {
                model,
                at: middle,
                velocity: way * between(random(), d.speed),
                axis,
                angle: 0.0,
                spin: LOOSE_SPIN,
                age: 0.0,
                lasts: between(random(), d.lasts),
            });
        }
    }
    out
}

/// Where the pickups a wreck standing at `body` (its box `bounds`, model
/// space) leaves on dying lie: per `DebrisEffect` record that fires on
/// death ([`ON_DEATH`](m2_engine::vehicle_damage::ON_DEATH)) and names a
/// pickup (`is_pickup`; every vehicle's `fueltank` names `Fuel Pickup
/// (Small)`), `Min + rand(Max - Min)` of its template, each at a point on
/// the box's lower half. From the 360 code (82208208, 82208130): a face
/// of the box at random, the other two axes anywhere across it, its
/// height turned down if above the middle, and turned to the side facing
/// the camera when more than 100 degrees from it. Here `viewer` (the
/// player) stands for the camera (inferred). The record's speeds give
/// the can an impulse of 0.10 to 0.15 m/s (82209848); it is laid on the
/// ground where it starts instead (invented: too slow to carry it).
pub fn death_pickups(
    debris: &[m2_engine::vehicle_damage::Debris],
    body: Mat4,
    bounds: (Vec3, Vec3),
    viewer: Option<Vec3>,
    seed: u32,
    is_pickup: impl Fn(u32) -> bool,
) -> Vec<(u32, Vec3)> {
    let mut state = (seed ^ 0x6c8e_9cf5).wrapping_mul(0x9e37_79b9) | 1;
    let mut random = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        (state >> 8) as f32 / (1u32 << 24) as f32
    };
    let middle = (bounds.0 + bounds.1) * 0.5;
    let half = (bounds.1 - bounds.0) * 0.5;
    // The viewer's heading from the box's middle, in its own space.
    let toward = viewer.map(|v| body.inverse().transform_point3(v) - middle);
    let mut out = Vec::new();
    for d in debris {
        if d.when != m2_engine::vehicle_damage::ON_DEATH || !is_pickup(d.template) {
            continue;
        }
        let (lo, hi) = d.count;
        let n = lo + ((hi - lo) as f32 * random()) as u32;
        for _ in 0..n {
            let face = ((random() * 6.0) as usize).min(5);
            let mut at = Vec3::new(
                (random() * 2.0 - 1.0) * half.x,
                (random() * 2.0 - 1.0) * half.y,
                (random() * 2.0 - 1.0) * half.z,
            );
            let axis = face % 3;
            at[axis] = if face < 3 { half[axis] } else { -half[axis] };
            if at.y > 0.0 {
                at.y = -at.y;
            }
            if let Some(t) = toward {
                let yaw = |v: Vec3| v.x.atan2(v.z);
                let turn = (yaw(at) - yaw(t) + std::f32::consts::PI)
                    .rem_euclid(std::f32::consts::TAU)
                    - std::f32::consts::PI;
                if turn.abs() > 100f32.to_radians() {
                    at.x = -at.x;
                    at.z = -at.z;
                }
            }
            out.push((d.template, body.transform_point3(middle + at)));
        }
    }
    out
}

impl ParkedVehicle {
    /// The army it is of, by its crew; an empty one is nobody's. Not a
    /// helicopter: those crewed here sit waiting for the scripts (extraction
    /// and transport lists), and what fights in the air is the pilots' own.
    pub fn army(&self) -> Option<&'static str> {
        if self.spec.is_helicopter() {
            return None;
        }
        self.crew
            .iter()
            .find_map(|(a, b)| crate::npc::faction_of(a).or_else(|| crate::npc::faction_of(b)))
    }

    /// Whether its exhausts are going: it has a driver (`driven`: her) and
    /// is no wreck (from the 360 code, 0x822772B0).
    /// Whether its engine runs for others to hear: a driver in its crew,
    /// or `ai_driven` (traffic, or after a foe) while not wrecked
    /// ([`crate::game::Game::engine_running`]).
    pub fn engine_on(&self, ai_driven: bool) -> bool {
        self.exhausting(false) || (ai_driven && !self.wrecked)
    }

    pub fn exhausting(&self, driven: bool) -> bool {
        !self.wrecked
            && (driven
                || self
                    .crew
                    .iter()
                    .any(|(seat, _)| seat.to_ascii_lowercase().contains("driver")))
    }

    /// The damage it takes before it is wrecked: its template's health.
    /// A template with no `Health` (3 of 779 with vehicle physics, all
    /// props: survey `runover`) is never wrecked: in the 360 damage is
    /// taken by the `Health` component, and it has none. Inferred.
    /// Its health as its health record holds it, (current, most), in its
    /// own units (`GuiHealthUpdate` in its seat). A vehicle without a
    /// `Health` (most infinite) gives its share as (0..=100, 100).
    pub fn health_record(&self) -> [f32; 2] {
        let most = self.most_health();
        if !most.is_finite() {
            return [self.health(), 100.0];
        }
        if self.wrecked {
            return [0.0, most];
        }
        [(most - self.damage).clamp(0.0, most), most]
    }

    pub fn most_health(&self) -> f32 {
        self.spec
            .tuning
            .health
            .map_or(f32::INFINITY, |h| h.max(1.0))
    }

    /// Its health of 100, as the HUD's health box shows it: none once
    /// wrecked.
    pub fn health(&self) -> f32 {
        if self.wrecked {
            return 0.0;
        }
        (100.0 * (1.0 - self.damage / self.most_health())).clamp(0.0, 100.0)
    }

    /// A round of `damage` struck it at `at` (world), its place `body`:
    /// the part there takes it.
    pub fn hit_parts(&mut self, body: Mat4, at: Vec3, damage: f32) {
        let (Some(dm), Some(parts)) = (self.spec.damage.as_deref(), self.parts.as_mut()) else {
            return;
        };
        if !self.wrecked {
            parts.hit(dm, body.inverse().transform_point3(at), damage);
        }
    }

    /// A blast at `at` (world), its place `body`, reaching `reach` metres:
    /// its parts in reach take `damage_at` their distance from its heart.
    pub fn blast_parts(
        &mut self,
        body: Mat4,
        at: Vec3,
        reach: f32,
        damage_at: impl Fn(f32) -> f32,
    ) {
        let (Some(dm), Some(parts)) = (self.spec.damage.as_deref(), self.parts.as_mut()) else {
            return;
        };
        if !self.wrecked {
            parts.blast(dm, body.inverse().transform_point3(at), reach, damage_at);
        }
    }

    /// The `ModifierKey` of its own of the part a hit at `at` (world),
    /// its place `body`, strikes (a weak point's), if that part has one.
    pub fn struck_key(&self, body: Mat4, at: Vec3) -> Option<u32> {
        let (dm, parts) = (self.spec.damage.as_deref()?, self.parts.as_ref()?);
        let k = dm.part_at(
            body.inverse().transform_point3(at),
            m2_engine::vehicle_damage::HIT_SLACK,
        )?;
        parts.key(k)
    }

    /// Its body's state as its health stands: damaged (burning, the hood
    /// on fire) at its `TickDamage` health, destroyed once wrecked.
    pub fn follow_health(&mut self) {
        let burns = self
            .spec
            .tuning
            .burns_below
            .is_some_and(|b| self.damage > 0.0 && self.most_health() - self.damage <= b);
        let (Some(dm), Some(parts)) = (self.spec.damage.as_deref(), self.parts.as_mut()) else {
            return;
        };
        if burns || self.wrecked {
            parts.body_damaged(dm);
        }
        if self.wrecked {
            parts.body_destroyed(dm);
        }
    }

    /// Which of the nodes its lamps hang on are broken
    /// ([`m2_engine::vehicle_lamps::broken`]).
    fn broken_lamps(&self) -> Vec<u16> {
        let (Some(dm), Some(p)) = (self.spec.damage.as_deref(), self.parts.as_ref()) else {
            return Vec::new();
        };
        if p.untouched() {
            return Vec::new();
        }
        (self.model.lamps_on())
            .filter(|&n| m2_engine::vehicle_lamps::broken(dm, p, n))
            .collect()
    }

    /// Throws off the parts its state machine let go since last asked,
    /// from where it stands (`body`).
    pub fn throw_loose(&mut self, body: Mat4) {
        let (Some(dm), Some(parts)) = (self.spec.damage.as_deref(), self.parts.as_mut()) else {
            return;
        };
        let (lo, hi) = self.spec.bounds;
        let middle = body.transform_point3((lo + hi) * 0.5);
        let ground = body.transform_point3(Vec3::new(0.0, lo.y, 0.0)).y + 0.15;
        for d in parts.take_detached() {
            let centre = body.transform_point3(d.centre);
            let out = (centre - middle).with_y(0.0).normalize_or(Vec3::X);
            // A turn of its own, by which part it is.
            let k = d.part as f32;
            let axis = Vec3::new(k.sin(), 0.5, k.cos()).normalize();
            let mut hidden = vec![true; dm.nodes.len()];
            for (i, h) in hidden.iter_mut().enumerate() {
                let mut at = Some(i as u16);
                for _ in 0..=dm.nodes.len() {
                    match at {
                        Some(n) if n == d.node => {
                            *h = false;
                            break;
                        }
                        Some(n) => at = dm.nodes[usize::from(n)].parent,
                        None => break,
                    }
                }
            }
            if self.loose.len() >= LOOSE_MOST {
                self.loose.remove(0);
            }
            self.loose.push(LoosePart {
                from: body,
                centre,
                offset: Vec3::ZERO,
                velocity: out * LOOSE_OUT + Vec3::Y * LOOSE_UP,
                axis,
                angle: 0.0,
                spin: LOOSE_SPIN,
                ground,
                hidden,
                age: 0.0,
            });
        }
    }

    /// Its thrown-off parts fly `dt` on; those that have lain long enough
    /// are gone.
    pub fn step_loose(&mut self, dt: f32) {
        for l in &mut self.loose {
            l.step(dt);
        }
        self.loose.retain(|l| l.age < LOOSE_LASTS);
    }

    /// The shells left in its cannon, which carries as many as its
    /// template's `iClipSize` (the AMX-30's 40, which the HUD counts down
    /// from in the videos); `None` for a gun that doesn't run out.
    pub fn rounds(&self) -> Option<u32> {
        let gun = self.spec.tuning.gun.filter(|_| self.spec.cannon())?;
        Some(gun.rounds.saturating_sub(self.fired))
    }

    /// The machine gun a tank mounts beside its cannon (as
    /// [`m2_engine::weapons::machine_gun`] finds it: the AMX-30's "Mounted
    /// Heavy MG (Tank) (VZ)"), and the rounds left in it, of its template's
    /// `iClipSize` (300, no reserve), as the gun box counts them down;
    /// `None` without a cannon or such a gun.
    pub fn machine_gun(&self) -> Option<(&m2_engine::weapons::WeaponSpec, u32)> {
        if !self.spec.cannon() {
            return None;
        }
        match m2_engine::weapons::machine_gun(&self.spec.armed) {
            m2_engine::weapons::MachineGun::Mounted(w) if w.clip > 0 => {
                Some((w, w.clip.saturating_sub(self.mg_fired)))
            }
            _ => None,
        }
    }

    /// Whether mounted weapon `m`, number `twin` of those like it, is the
    /// very gun [`Self::machine_gun`] counts: the same template at the same
    /// nodes. One of its template elsewhere, or the next of a linked pair,
    /// is a weapon object of its own on the 360, made with a clip of its own
    /// (0x823F8D90).
    fn is_machine_gun(&self, m: &m2_engine::weapons::Mounted, twin: usize) -> bool {
        let round = m2_engine::weapons::Flight::Round;
        let mut mounts = self.spec.armed.iter();
        twin == 0
            && self.machine_gun().is_some()
            && mounts
                .find(|o| o.weapon.flight() == round)
                .is_some_and(|o| o.weapon.template == m.weapon.template && o.nodes == m.nodes)
    }

    /// The rounds left in mounted weapon `m`, number `twin` of those like it
    /// ([`Self::coupled`]; 0 for one coupled to none like it): of the clips of every
    /// hardpoint it fires from ([`m2_engine::weapons::AiClip::size`]), as
    /// each is a weapon object of its own on the 360 and the HUD adds them
    /// up (0x8234D030). `None` for one without a clip
    /// ([`m2_engine::weapons::counts_rounds`]). The gun the driver's switch
    /// fires beside a tank's cannon is one weapon with one clip whichever
    /// seat fires it (on the 360 it is one linked object), so it shares
    /// [`Self::machine_gun`]'s count ([`Self::is_machine_gun`]).
    pub fn rounds_of(&self, m: &m2_engine::weapons::Mounted, twin: usize) -> Option<u32> {
        let w = &m.weapon;
        if !m2_engine::weapons::counts_rounds(w) {
            return None;
        }
        if let Some((_, left)) = self.machine_gun()
            && self.is_machine_gun(m, twin)
        {
            return Some(left);
        }
        let fired = (self.mount_fired.iter())
            .find(|(t, nodes, k, _)| *t == w.template && *nodes == m.nodes && *k == twin)
            .map_or(0, |(.., n)| *n);
        Some(m2_engine::weapons::AiClip::size(m).saturating_sub(fired))
    }

    /// Takes one round from mounted weapon `m` (number `twin` of those like
    /// it: [`Self::rounds_of`]) for a shot of hers: false
    /// when it has none left (it doesn't fire). A weapon whose rounds
    /// aren't counted always fires.
    ///
    /// From the 360 code: `Gun_ShotLoop` (0x82283A10) fires only while
    /// the clip holds a round and takes one a shot, for vehicle guns and
    /// launchers as for hers.
    pub fn take_round(&mut self, m: &m2_engine::weapons::Mounted, twin: usize) -> bool {
        match self.rounds_of(m, twin) {
            None => return true,
            Some(0) => return false,
            Some(_) => {}
        }
        let template = m.weapon.template;
        if self.is_machine_gun(m, twin) {
            self.mg_fired += 1;
        } else if let Some((.., n)) = (self.mount_fired.iter_mut())
            .find(|(t, nodes, k, _)| *t == template && *nodes == m.nodes && *k == twin)
        {
            *n += 1;
        } else {
            self.mount_fired.push((template, m.nodes.clone(), twin, 1));
        }
        true
    }

    /// Reloads mounted weapon `m` (number `twin` of those like it), every
    /// hardpoint of it: only for a user
    /// whose ammunition is endless.
    ///
    /// From the 360 code: a mounted weapon starts with a full clip and no
    /// spare one (0x823F8D90), so a pull on an empty one reloads it, at
    /// once and with those coupled to it (0x822853F8), only if its
    /// `MaxAmmoReserve` is -1 or its user is in the endless set 0x83657F28
    /// (0x8227F600). From samples: no vehicle's weapon has the -1.
    pub fn reload_mount(&mut self, m: &m2_engine::weapons::Mounted, twin: usize) {
        let template = m.weapon.template;
        if self.is_machine_gun(m, twin) {
            self.mg_fired = 0;
        }
        (self.mount_fired)
            .retain(|(t, nodes, k, _)| *t != template || *nodes != m.nodes || *k != twin);
    }

    /// An ammunition pickup's rearm: every gun of the vehicle full again,
    /// the cannon, its machine gun and the other mounts.
    pub fn rearm(&mut self) {
        (self.fired, self.mg_fired) = (0, 0);
        self.mount_fired.clear();
    }

    /// The gun of armed seat `seat` that the weapon switch at `switch`
    /// picks: that one if the seat has it, else its first, so the switch
    /// leaves a seat with one gun on it. A tank's driver always has both
    /// (the cannon and its machine gun).
    pub fn switched_gun(&self, seat: usize, switch: usize) -> usize {
        let has = |name: u32| {
            let mut mounts = self.spec.armed.iter();
            mounts.any(|m| m.seat == name && m.priority == switch)
        };
        let name = crate::combat::armed_seats(self).get(seat).copied();
        if (seat == 0 && self.spec.cannon()) || name.is_some_and(has) {
            switch
        } else {
            0
        }
    }

    /// Whether whoever rides armed seat `seat` ([`crate::combat::armed_seats`]'
    /// index) has a weapon to fire: the seat's own, or a tank driver's
    /// cannon. Not the driver of a jeep whose gun is its gunner's. A
    /// vehicle whose templates link no weapon but which has a main gun
    /// leaves that to its driver (the port's stand-in).
    ///
    /// From the 360 code: in a seat only the weapon the seat names counts,
    /// for the HUD and the trigger alike (`Inventory_GetVehicleWeapon`
    /// 0x8228EAE8, 0x8242E7A0). From the 360's templates: a gun jeep's
    /// driver's seat names none, its gunner's does.
    pub fn seat_fires(&self, seat: usize) -> bool {
        if seat == 0 && (self.spec.cannon() || self.spec.armed.is_empty()) {
            return self.spec.has_gun();
        }
        let name = crate::combat::armed_seats(self).get(seat).copied();
        name.is_some_and(|name| self.spec.armed.iter().any(|m| m.seat == name))
    }

    /// The weapon of hers in armed seat `seat` ([`crate::combat::armed_seats`]'
    /// index) that the HUD counts, the one the switch at `switch` picks
    /// ([`Self::switched_gun`]); with its rounds left and clip size. `None` for a tank
    /// driver (the cannon and machine gun keep their own counters), a
    /// seat without such a weapon, or one whose rounds aren't counted.
    ///
    /// From the 360 code: in a vehicle, the HUD's ammunition event
    /// (`EvGuiAmmo_Test` 0x8234D030) counts the weapon her seat fires
    /// (`Inventory_GetVehicleWeapon` 0x8228EAE8), in any seat.
    pub fn seat_rounds(
        &self,
        seat: usize,
        switch: usize,
    ) -> Option<(&m2_engine::weapons::WeaponSpec, u32)> {
        if seat == 0 && self.spec.cannon() {
            return None;
        }
        let m = self.seat_mount(seat, switch)?;
        Some((&m.weapon, self.coupled_rounds(m)?))
    }

    /// The weapons of seat `seat` (its name) and `priority`, all fired at a
    /// pull ([`m2_engine::weapons::mounted`]), each with its twin number:
    /// how many before it are the same weapon at the same nodes. Two whose
    /// hardpoints the model lacks are told apart only by that, and each has
    /// a clip of its own.
    pub fn coupled(
        &self,
        seat: u32,
        priority: usize,
    ) -> Vec<(&m2_engine::weapons::Mounted, usize)> {
        let mut out: Vec<(&m2_engine::weapons::Mounted, usize)> = Vec::new();
        for m in &self.spec.armed {
            if m.seat == seat && m.priority == priority {
                let like = |o: &m2_engine::weapons::Mounted| {
                    o.weapon.template == m.weapon.template && o.nodes == m.nodes
                };
                let twin = out.iter().filter(|(o, _)| like(o)).count();
                out.push((m, twin));
            }
        }
        out
    }

    /// The rounds left in mounted weapon `m` and those coupled to fire
    /// together with it, added up as the HUD does (0x8234D030); `None` for
    /// one whose rounds aren't counted ([`Self::rounds_of`]).
    pub fn coupled_rounds(&self, m: &m2_engine::weapons::Mounted) -> Option<u32> {
        (self.coupled(m.seat, m.priority).into_iter())
            .map(|(o, twin)| self.rounds_of(o, twin))
            .sum()
    }

    /// The weapon armed seat `seat` fires with the switch at `switch`,
    /// counted or not ([`Self::seat_rounds`]): what the HUD's gun box
    /// shows aboard, as the 360's takes the seat's weapon for the drawn
    /// one (0x8234F338, `Inventory_GetVehicleWeapon` 0x8228EAE8). `None`
    /// for a tank driver, and a seat that fires nothing.
    pub fn seat_mount(&self, seat: usize, switch: usize) -> Option<&m2_engine::weapons::Mounted> {
        if seat == 0 && self.spec.cannon() {
            return None;
        }
        let &name = crate::combat::armed_seats(self).get(seat)?;
        let priority = self.switched_gun(seat, switch);
        let mut mounts = self.spec.armed.iter();
        mounts.find(|m| m.seat == name && m.priority == priority)
    }
}

/// Kinds that don't drive on wheels (or aren't vehicles to sit in).
pub const NOT_DRIVABLE: [&str; 13] = [
    "boat",
    "plane",
    "airstrike",
    "vtol",
    "towed",
    "trailer",
    "outboardmotor",
    "winch",
    "transport",
    "motorcycle",
    "helicopter",
    "jetski",
    "gunboat",
];

/// Vehicles parked by the spawn: one of each drivable kind first.
const PARKED: usize = 8;

/// The state layers' models load for props within this much further
/// than the island's props placed by name are drawn, metres (a prop's own
/// reach goes by its size, which is known once it has loaded).
const PROP_MARGIN: f32 = 100.0;

/// How long a frame may spend reading textures again at another quality
/// level ([`MaterialCache::relevel_textures`]); at least one is read.
/// **Invented**: the 360's reads run on its streaming thread.
const TEXTURE_RELEVEL_BUDGET: std::time::Duration = std::time::Duration::from_millis(3);
/// Decoded blocks the texture-reading thread keeps.
const TEXTURE_READER_CACHE: usize = 64 << 20;

/// Sleeping vehicles' models read again at once at most
/// ([`Scene::hibernate_vehicles`]). Invented: the 360 wakes objects under a
/// per-frame time budget (0x82BD21A4) instead.
const VEHICLE_WAKES: usize = 4;

/// A vehicle's model's quality band and the level it was read at
/// ([`Scene::hibernate_vehicles`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct VehicleLevel {
    /// The model these are for (traffic may put another in its place).
    hash: u32,
    quality: m2_engine::population::QualityDistances,
    /// Its quality band, 0 (asleep) to 4.
    band: u8,
    /// The level its model was read at: 0, the whole model, for one read
    /// before its band was known.
    level: u8,
}

/// A vehicle's next quality band and the level its model should be read
/// at (`None` asleep), from the 360's grid job
/// ([`m2_engine::population::quality_band`]): `awake` as
/// [`m2_engine::population::hibernation_awake`] decides it, `flat` and `d`
/// its flat and 3D distances to the player, `distance` its template's
/// `HibernationControl` `Distance` and `bound` its model's bounding radius.
/// An awake vehicle is in band 1 at least.
fn vehicle_band(
    old: u8,
    awake: bool,
    flat: f32,
    d: f32,
    distance: f32,
    bound: f32,
    q: m2_engine::population::QualityDistances,
) -> (u8, Option<u8>) {
    use m2_engine::population::{HIBERNATION_WAKE, quality_band, quality_level};
    if !awake {
        return (0, None);
    }
    let band = quality_band(old.max(1), flat, d, distance * HIBERNATION_WAKE, bound, q).max(1);
    (band, quality_level(band))
}

/// The catalogue's person models loaded up front: those of the roles
/// soldiers' names ask for, for soldiers whose template has no model of
/// its own (the rest stand in their template's).
const ARMY: [&str; 3] = ["vz_hum_soldier", "vz_hum_soldierelite", "vz_hum_deathsquad"];

/// A marker's model on the GPU, with each node's name hash and place in
/// the model at rest.
type MarkerMesh = (GpuModel, Vec<(u32, Mat4)>);

/// A model the loading thread has decoded.
pub enum Loaded {
    Vehicle(VehicleSpec, CpuModel),
    /// A vehicle asked for by the mission scripts' object `guid`.
    MissionVehicle(u32, VehicleSpec, CpuModel),
    /// One of the game's own parked vehicles: its layer entity, where it
    /// stands (position, yaw), its spec and model.
    WorldVehicle(u32, Vec3, f32, Vec<(String, String)>, VehicleSpec, CpuModel),
    Catalogue(Catalogue),
    /// A person's model: a role's, or a template's own (true).
    Person(PersonModel, CpuModel, Skeleton, bool),
    /// A template's own person model that could not be read: model and
    /// template.
    NoPerson(u32, String),
    /// A hand weapon: name, model, muzzle and the node spent cases fly
    /// from (model space).
    Weapon(
        &'static str,
        CpuModel,
        Vec3,
        Option<crate::combat::Case>,
        Vec<bool>,
    ),
    /// Any other hand weapon's model the templates name: its name's hash,
    /// model, muzzle, case node.
    HandModel(u32, CpuModel, Vec3, Option<crate::combat::Case>, Vec<bool>),
    /// A model for the helicopters' deliveries (a helicopter's, a supply
    /// crate's): its hash, each node's place at rest, its rotors, and (a
    /// helicopter's) what to fly it by.
    Flight(
        u32,
        CpuModel,
        Vec<Mat4>,
        Vec<m2_assets::vehicle::Rotor>,
        Option<VehicleSpec>,
    ),
    /// A wreck's chunk's model ([`Chunk`]): its hash and model.
    Chunk(u32, CpuModel),
    /// A sleeping vehicle's model read again as it wakes
    /// ([`Scene::hibernate_vehicles`]): its index and model.
    VehicleModel(usize, CpuModel, u8),
    /// A marker's model ([`crate::marker_models`]): its hash, model, and
    /// per node its name hash and its place in the model at rest.
    Marker(u32, CpuModel, Vec<(u32, Mat4)>),
}

/// Finds the island's vehicle and person models and decodes the soldiers'
/// role models ([`ARMY`]) and, when `park`, up to [`PARKED`] vehicles, on
/// a thread (the search reads the whole archive).
fn load_cast(install: Install, hand: Vec<u32>, park: bool) -> Receiver<Loaded> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let started = std::time::Instant::now();
        let result = (|| -> anyhow::Result<()> {
            let mut source = install.open_world()?;
            // The search reads the whole archive, so its result is kept.
            let stamp = cache::stamp(&install.world_archive());
            let path = cache::default_path();
            let found = match stamp.and_then(|s| cache::read(&path, s)) {
                Some(found) => found,
                None => {
                    let found = catalogue(&mut source)?;
                    if let Some(s) = stamp
                        && let Err(e) = cache::write(&path, s, &found)
                    {
                        eprintln!("could not keep the catalogue in {}: {e}", path.display());
                    }
                    found
                }
            };
            if tx.send(Loaded::Catalogue(found.clone())).is_err() {
                return Ok(());
            }
            let people: Vec<&PersonModel> = found
                .people
                .iter()
                .filter(|p| ARMY.contains(&p.role.as_str()))
                .collect();
            eprintln!(
                "people: {} roles; loading {}",
                found.people.len(),
                people
                    .iter()
                    .map(|p| p.role.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            for p in people {
                let data = source.model(p.model)?;
                let mut cpu = CpuModel::from_data(&data, 0)?;
                cpu.decode_textures(&mut source, MODEL_TEXTURE_WIDTH);
                let skeleton = Skeleton::from_nodes(&data.parse()?.nodes);
                if tx
                    .send(Loaded::Person(p.clone(), cpu, skeleton, false))
                    .is_err()
                {
                    return Ok(());
                }
            }
            let mut weapons = Vec::new();
            for &(name, hash) in &found.weapons {
                let data = source.model(hash)?;
                let model = data.parse()?;
                let muzzle = m2_assets::vehicle::marker(&model, combat::MUZZLE)
                    .map_or(Vec3::new(0.0, 0.0, model.info.bounds.max[2]), Vec3::from);
                let eject = combat::eject_node(&model);
                let round = combat::round_nodes(&model);
                let (lo, hi) = (model.info.bounds.min, model.info.bounds.max);
                weapons.push(format!(
                    "{name} {hash:08x} ({:.2} x {:.2} x {:.2} m)",
                    hi[0] - lo[0],
                    hi[1] - lo[1],
                    hi[2] - lo[2]
                ));
                let mut cpu = CpuModel::build(hash, &model, 0);
                cpu.decode_textures(&mut source, MODEL_TEXTURE_WIDTH);
                if tx
                    .send(Loaded::Weapon(name, cpu, muzzle, eject, round))
                    .is_err()
                {
                    return Ok(());
                }
            }
            eprintln!("weapons: {}", weapons.join(", "));
            // Every other gun and explosive the templates name, where the
            // archive has its model.
            let mut more = 0;
            for hash in hand {
                if found.weapons.iter().any(|&(_, h)| h == hash) {
                    continue;
                }
                let Ok(data) = source.model(hash) else {
                    continue;
                };
                let Ok(model) = data.parse() else { continue };
                let muzzle = m2_assets::vehicle::marker(&model, combat::MUZZLE)
                    .map_or(Vec3::new(0.0, 0.0, model.info.bounds.max[2]), Vec3::from);
                let eject = combat::eject_node(&model);
                let round = combat::round_nodes(&model);
                let cpu = CpuModel::build(hash, &model, 0);
                if tx
                    .send(Loaded::HandModel(hash, cpu, muzzle, eject, round))
                    .is_err()
                {
                    return Ok(());
                }
                more += 1;
            }
            eprintln!("hand weapons from the templates: {more} more models");
            let all = &found.vehicles;
            let drivable: Vec<&CatalogueEntry> = all
                .iter()
                .filter(|e| {
                    DRIVABLE.contains(&e.kind.as_str())
                        // `global_veh_<model>`: civilian cars and trucks,
                        // named by model rather than kind.
                        || (e.label.starts_with("global_") && !NOT_DRIVABLE.contains(&e.kind.as_str()))
                })
                .collect();
            eprintln!(
                "vehicles: {} models by texture name, {} drivable kinds ({:.1} s)",
                all.len(),
                drivable.len(),
                started.elapsed().as_secs_f32()
            );
            if !park {
                eprintln!(
                    "vehicles: none of the catalogue's parked (a mission: only those the layers and scripts place)"
                );
                return Ok(());
            }
            let rank = |e: &CatalogueEntry| {
                DRIVABLE
                    .iter()
                    .position(|k| *k == e.kind)
                    .unwrap_or(DRIVABLE.len())
            };
            let mut order = drivable.clone();
            order.sort_by_key(|e| rank(e));
            // One of each kind, then the rest, one model per name.
            let mut kinds = std::collections::HashSet::new();
            let firsts: Vec<&CatalogueEntry> = order
                .iter()
                .copied()
                .filter(|e| kinds.insert(e.kind.clone()))
                .collect();
            let mut labels = std::collections::HashSet::new();
            let mut sent = 0;
            for e in firsts.into_iter().chain(order) {
                if sent >= PARKED || !labels.insert(e.label.clone()) {
                    continue;
                }
                let data = source.model(e.model)?;
                let model = data.parse()?;
                let Some(spec) =
                    VehicleSpec::from_model(e, &model).map(|s| s.with_chassis(&model, &data.base))
                else {
                    labels.remove(&e.label);
                    continue;
                };
                eprintln!(
                    "vehicle {:08x}: {} ({}, {} wheels)",
                    e.model,
                    e.label,
                    e.kind,
                    spec.wheels.len()
                );
                let mut cpu = CpuModel::build(e.model, &model, 0);
                cpu.decode_textures(&mut source, MODEL_TEXTURE_WIDTH);
                if tx.send(Loaded::Vehicle(spec, cpu)).is_err() {
                    return Ok(());
                }
                sent += 1;
            }
            Ok(())
        })();
        if let Err(e) = result {
            eprintln!("vehicles and people: {e:#}");
        }
    });
    rx
}

impl Scene {
    /// Who the scripts' vehicle `guid`, a `label`, comes into play with:
    /// its layer's crew or its template's, and those the scripts seated in
    /// it since ([`Scene::boarded`]).
    pub(crate) fn mission_crew(&mut self, guid: u32, label: &str) -> Vec<(String, String)> {
        let mut crew = match self.mission_crews.get(&guid) {
            Some(own) if !own.is_empty() => {
                eprintln!("mission vehicle {guid:#x}: its own crew {own:?}");
                own.clone()
            }
            _ => self
                .world
                .as_ref()
                .map(|w| w.index.template_db.crew(label))
                .unwrap_or_default(),
        };
        seat_boarded(&mut crew, self.boarded.remove(&guid));
        crew
    }

    /// What the scene holds in memory by owner, for the memory log
    /// ([`crate::mem_log`]).
    pub fn memory(&self) -> Vec<(&'static str, Vec<Held>)> {
        let mut seen = Seen::default();
        let mut out = Vec::new();
        if let Some(w) = &self.world {
            out.push(("physics", w.physics.memory(&mut seen)));
            out.push(("the island", w.memory(&mut seen)));
        }
        out.push(("props", self.props.memory(&mut seen)));
        let (blocks, unpacked) = m2_assets::animation::unpacked_held();
        let mut clips = |name: &str, rigs: &mut dyn Iterator<Item = &Rig>| {
            let mut held = Held::new(name, 0, 0);
            for rig in rigs {
                if !seen.first(&rig.clips) {
                    continue;
                }
                held.count += rig.clips.len();
                let bytes: usize = rig.clips.iter().map(|c| c.clip.heap_bytes()).sum();
                // Clips bound to another skeleton share their keys.
                let keys = rig.clips.iter().map(|c| c.clip.keys());
                let keys = keys.filter(|k| seen.first(k)).map(|k| k.heap_bytes());
                let bytes = bytes + keys.sum::<usize>();
                // Beside the clip, a track and a rotation for each node.
                let nodes = size_of::<Option<usize>>() + size_of::<Quat>();
                let bound = rig.clips.len() * rig.skeleton.len() * nodes;
                held.bytes += (bytes + bound) as u64 + vec(&*rig.clips);
            }
            held
        };
        let people = &self.people;
        let kinds = people.kinds.iter().map(|k| &k.rig);
        let hero = self.player.as_ref().and_then(|p| p.model.as_ref());
        let partner = self.puppet.as_ref().and_then(|p| p.body.as_ref());
        let clips = vec![
            // First: Jennifer's own rig shares its clips with it.
            clips("the people's whole set", &mut self.people_rig.iter()),
            clips("the hero's own set", &mut hero.iter().map(|b| &b.1)),
            clips(
                "the co-op partner's own set",
                &mut partner.iter().map(|b| &b.1),
            ),
            clips(
                "other models'",
                &mut self.models.iter().filter_map(|m| m.rig.as_ref()),
            ),
            clips(
                "each kind of person's",
                &mut kinds.chain(people.npcs.iter().map(|n| &n.rig)),
            ),
            clips(
                "riders'",
                &mut self
                    .riders
                    .iter()
                    .chain(self.dying_riders.iter().map(|d| &d.rider))
                    .map(|r| &r.rig),
            ),
            Held::new("blocks unpacked for play", blocks, unpacked as u64),
        ];
        out.push(("animation clips", clips));
        let mut awake = Held::new("models awake", 0, 0);
        let mut asleep = Held::new("models asleep", 0, 0);
        let mut specs = Held::new("specs", self.vehicles.len(), 0);
        let mut states = Held::new("states", self.vehicles.len(), 0);
        for v in &self.vehicles {
            let model = if v.model.is_unloaded() {
                &mut asleep
            } else {
                &mut awake
            };
            model.count += 1;
            model.bytes += v.model.memory(&mut seen);
            specs.bytes += v.spec.memory(&mut seen);
            // The rest of it: its two parts above are counted there.
            states.bytes += (size_of::<ParkedVehicle>()
                - size_of::<GpuModel>()
                - size_of::<VehicleSpec>()) as u64
                + vec(&v.crew)
                + vec(&v.hijack_nodes)
                + vec(&v.door_turns)
                + vec(&v.aims)
                + v.fake_wheels.as_ref().map_or(0, vec)
                + vec(&v.mount_fired)
                + v.mount_fired.iter().map(|(_, n, ..)| vec(n)).sum::<u64>()
                + vec(&v.loose)
                + v.loose.iter().map(|l| vec(&l.hidden)).sum::<u64>();
        }
        out.push(("vehicles", vec![awake, asleep, specs, states]));
        let kinds = people.kinds.iter().map(|k| k.model.memory(&mut seen));
        let kinds = Held::new("kinds of person", people.kinds.len(), kinds.sum());
        // A person's own record alone: what it points at is not added up.
        let npcs = Held::new("people's records", people.npcs.len(), vec(&people.npcs));
        let mut models = |name: &str, models: &mut dyn Iterator<Item = &GpuModel>| {
            let mut held = Held::new(name, 0, 0);
            for m in models {
                held.count += 1;
                held.bytes += m.memory(&mut seen);
            }
            held
        };
        let one = vec![
            kinds,
            npcs,
            models("the hero's model", &mut hero.iter().map(|b| &b.0)),
            models(
                "the co-op partner's model",
                &mut partner.iter().map(|b| &b.0),
            ),
            models("other models", &mut self.models.iter().map(|p| &p.model)),
        ];
        // What is only ever added to until the game is left: a model read
        // once stays, wherever she goes.
        let chunks = models("wrecks' chunks and hazes", &mut self.moving_gpu_models());
        let up = || self.marker_meshes.values().flatten();
        let mut markers = models("markers", &mut up().map(|m| &m.0));
        markers.bytes += up().map(|m| vec(&m.1)).sum::<u64>();
        let kept = vec![
            self.arsenal.memory(&mut seen),
            self.flights.memory(&mut seen),
            chunks,
            markers,
        ];
        out.push(("people and other models", one));
        out.push(("models kept once read", kept));
        out.push(("materials", vec![self.materials.memory()]));
        if let Some(p) = &self.particles {
            out.push(("effects", p.memory()));
        }
        out
    }

    /// The models of what moves (people, vehicles, pickups, wrecks) on
    /// the GPU.
    pub fn moving_gpu_models(&self) -> impl Iterator<Item = &GpuModel> {
        self.chunk_models.values().flatten()
    }

    pub fn new(backend: &mut dyn RenderBackend) -> anyhow::Result<Self> {
        let mut materials = MaterialCache::new();
        crate::stack::here();
        let ground = ground(backend, &mut materials)?;
        let effects = Effects::new(backend, &mut materials)?;
        Ok(Self {
            hide_player: false,
            updates: 0,
            ruins: Default::default(),
            faces: HashMap::new(),
            places: Default::default(),
            repeated_frame: false,
            hero_face: Default::default(),
            frame: 0,
            mission_crews: Default::default(),
            boarded: Default::default(),
            script_owned: Default::default(),
            adopt_on_load: Default::default(),
            world_loads: Default::default(),
            prop_crews: Vec::new(),
            prop_rider_spots: Vec::new(),
            gunners_killed: Vec::new(),
            ground,
            world: None,
            models: Vec::new(),
            materials,
            source: None,
            focus: (Vec3::new(0.0, 2.0, 6.0), Vec3::new(0.0, 1.0, 0.0)),
            player: None,
            hero: Hero::default(),
            outfit: None,
            people_rig: None,
            on_foot: None,
            stance_actions: None,
            puppet: None,
            vehicles: Vec::new(),
            park: true,
            people: People::default(),
            riders: Vec::new(),
            dying_riders: Vec::new(),
            seat_deaths: Vec::new(),
            arsenal: Arsenal::default(),
            explosives: Vec::new(),
            props: Props::default(),
            coarse_log: Default::default(),
            close_foliage_log: Default::default(),
            line_log: Default::default(),
            dark_patches: Vec::new(),
            without_patch: None,
            flights: Flights::default(),
            strikes: crate::strikes::Strikes::default(),
            effects,
            particles: None,
            decal_draw: None,
            hide_fx: false,
            vehicle_loads: None,
            catalogue: None,
            install: None,
            requests: crate::requests::Requests::default(),
            vehicle_wakes: HashMap::new(),
            drawn_opacity: None,
            spawn_fades: SpawnFades::default(),
            woken: Vec::new(),
            vehicle_sleep: Vec::new(),
            vehicle_level: Vec::new(),
            reused: Vec::new(),
            hijacked_slot: None,
            keep_vehicle_models: std::env::var_os("M2_KEEP_VEHICLE_MODELS").is_some(),
            chunks: Vec::new(),
            chunk_models: HashMap::new(),
            marker_models: Vec::new(),
            marker_meshes: HashMap::new(),
            marker_log: Default::default(),
            hazes: HashMap::new(),
            smokes: HashMap::new(),
            splashes: HashMap::new(),
            engine_sets: HashMap::new(),
            began: std::time::Instant::now(),
            streamed: [Duration::ZERO; 3],
        })
    }

    /// Opens the install's world archive.
    pub fn open(&mut self, install: &Install) -> anyhow::Result<()> {
        let source = install
            .open_world()
            .with_context(|| format!("opening {}", install.world_archive().display()))?;
        self.source = Some(source.named("the game's own"));
        // Textures read again as models' levels change are read on a
        // thread with its own archive: up to 9 ms each on this one.
        let mut levels = install.open_world()?.named("texture levels");
        levels.set_cache_budget(TEXTURE_READER_CACHE);
        self.materials.read_on_thread(levels)?;
        Ok(())
    }

    /// Loads models `hashes` and stands them in a row on the ground, 3 m
    /// apart, facing the camera (models face `+z`).
    pub fn load_models(
        &mut self,
        backend: &mut dyn RenderBackend,
        show: &crate::Showcase,
    ) -> anyhow::Result<()> {
        let source = self.source.as_mut().context("no install open")?;
        let mut x = 0.0;
        let mut widest = 2.0f32;
        let mut rigs: HashMap<u32, Rig> = HashMap::new();
        for (i, &hash) in show.models.iter().enumerate() {
            let mut held = false;
            let gpu = GpuModel::load(backend, source, &mut self.materials, hash, 0)?;
            let rig = if gpu.is_skinned() {
                let mut rig = match rigs.get(&hash) {
                    Some(r) => r.clone(),
                    None => {
                        let r = Rig::load(source, hash, show.gait, None)?;
                        rigs.insert(hash, r.clone());
                        r
                    }
                };
                if let Some(&(clip, at)) = show.clips.get(i) {
                    match (rig.clips.iter().position(|c| c.hash == clip), at) {
                        (Some(k), Some(t)) => {
                            let length = rig.clips[k].info.duration;
                            eprintln!(
                                "model {i}: clip {clip:08x} held {t:.2} s in (of {length:.2})"
                            );
                            rig.animator.play_once(k);
                            rig.animator.seek(t);
                            held = true;
                        }
                        (Some(k), None) => {
                            eprintln!("model {i}: clip {clip:08x}");
                            rig.animator.play(k);
                        }
                        (None, _) => eprintln!("model {i}: no clip {clip:08x} fits"),
                    }
                }
                Some(rig)
            } else {
                None
            };
            let (lo, hi) = gpu.bounds;
            eprintln!(
                "model {hash:08x}: {} draws, {:.1} x {:.1} x {:.1} m{}",
                gpu.draw_count(),
                hi.x - lo.x,
                hi.y - lo.y,
                hi.z - lo.z,
                if gpu.skipped_groups > 0 {
                    format!(
                        ", {} groups in unsupported vertex formats",
                        gpu.skipped_groups
                    )
                } else {
                    String::new()
                }
            );
            let size = hi - lo;
            widest = widest.max(size.x.max(size.z)).max(size.y);
            // Stand it on the ground, centred on x.
            let offset = Vec3::new(x - (lo.x + hi.x) * 0.5, -lo.y, -(lo.z + hi.z) * 0.5);
            let centre = Vec3::new(x, 0.0, 0.0);
            self.models.push(Placed {
                model: gpu,
                world: Mat4::from_translation(centre)
                    * Mat4::from_rotation_y(show.turn.to_radians())
                    * Mat4::from_translation(offset - centre),
                rig,
                held,
            });
            x += size.x.max(1.0) + 3.0;
        }
        let centre = Vec3::new((x - 3.0).max(0.0) * 0.5, widest * 0.5, 0.0);
        self.focus = (
            // Models face +z, so the camera stands on that side.
            centre + Vec3::new(0.0, widest * 0.3, widest * 1.6 + x * 0.5),
            centre,
        );
        Ok(())
    }

    /// Indexes the island and starts streaming it, with the camera placed
    /// above `spawn`, or else at the start point named `start_name`
    /// ([`MISSION_START`], [`FREE_ROAM_START`]).
    pub fn open_world(
        &mut self,
        backend: &mut dyn RenderBackend,
        install: &Install,
        settings: WorldSettings,
        spawn: Option<(f32, f32)>,
        start_name: &str,
    ) -> anyhow::Result<()> {
        crate::stack::here();
        let started = std::time::Instant::now();
        let mut world = World::open(install, backend, &mut self.materials, settings)
            .context("indexing the island")?;
        // Boats float on the sea.
        world.physics.set_water(world.settings.sea_level);
        eprintln!(
            "island: {} cells, {} tiles, {} placed objects ({} by name), {} template placements (indexed in {:.1} s)",
            world.index.cells.len(),
            world.index.tiles.len(),
            world.index.objects.len(),
            world.index.objects.iter().filter(|o| o.named).count(),
            world.index.templates.len(),
            started.elapsed().as_secs_f32()
        );
        self.explosives = crate::combat::explosives(&world.index);
        eprintln!("explosives: {}", self.explosives.len());
        // Without a place asked for, the start point named (where the first
        // contract starts her, or where it leaves her), facing its way.
        let start = spawn
            .is_none()
            .then(|| world.index.start(start_name))
            .flatten();
        let ((x, z), facing) = match (spawn, start) {
            (Some(at), _) => (at, 0.0),
            (None, Some(s)) => {
                let f = s.rotation * Vec3::Z;
                eprintln!(
                    "start: {} at {:.1}, {:.1}, {:.1}",
                    s.name, s.position.x, s.position.y, s.position.z
                );
                ((s.position.x, s.position.z), f.x.atan2(f.z))
            }
            (None, None) => {
                eprintln!("start: no {start_name} in the layers; the first town instead");
                (DEFAULT_SPAWN, 0.0)
            }
        };
        let y = world.index.rough_height(x, z) + 40.0;
        self.focus = (Vec3::new(x, y, z), Vec3::new(x, y - 20.0, z + 60.0));
        self.props.physics_props = world.index.template_db.prop_physics.clone();
        self.props.trees = world.index.template_db.trees.clone();
        self.props.fourth_pool = world.index.template_db.fourth_pool.clone();
        let db = &world.index.template_db;
        self.props.hibernation = db.hibernation.clone();
        self.props.hibernation_deletes = db.hibernation_deletes.clone();
        let mut ids: Vec<(&u32, &String)> = db.names.iter().collect();
        ids.sort();
        self.props.template_ids = HashMap::new();
        for (&id, name) in ids.into_iter().rev() {
            self.props
                .template_ids
                .insert(m2_assets::name_hash(name), id);
        }
        self.props.gravity_scales = world.index.template_db.gravity_scales.clone();
        self.props.wind_records = world.index.template_db.wind.clone();
        self.props.switch_parts = world.index.template_db.alarm_parts.clone();
        self.props.switch_spins = world.index.template_db.alarm_spins.clone();
        self.props.fake_masses = world.index.template_db.fake_masses.clone();
        self.props.quality = world.index.template_db.quality.clone();
        self.props.create_keys = world.index.template_db.create_keys.clone();
        self.props.template_hashes = world.index.template_db.name_hashes.clone();
        self.props.debris_masses = world.index.template_db.debris_masses.clone();
        self.props.debris_fudges = world.index.template_db.debris_fudges.clone();
        self.props.crushers = world.index.template_db.crushers.clone();
        self.props.whole_models = std::env::var_os("M2_WHOLE_PROP_MODELS").is_some();
        self.people.mixer_profiles = world.index.template_db.mixer_profiles.clone();
        self.people.voices = world.index.template_db.voices.clone();
        self.people.carried = npc::carried(&world.index.template_db);
        self.world = Some(world);

        // The hero, to walk the island as.
        self.open(install)?;
        if let (Some(source), Some(world)) = (self.source.as_mut(), self.world.as_ref()) {
            match crate::particles::ParticleDraw::load(
                backend,
                &mut self.materials,
                source,
                &world.index.template_db,
            ) {
                Ok(p) => self.particles = Some(p),
                Err(e) => eprintln!("particles: {e:#}; fire and smoke drawn as spheres"),
            }
            let textures: Vec<u32> = world
                .index
                .template_db
                .decal_table
                .as_ref()
                .map(|t| t.records.iter().map(|r| r.textures[0]).collect())
                .unwrap_or_default();
            match crate::decal_draw::DecalDraw::load(
                backend,
                &mut self.materials,
                source,
                &textures,
            ) {
                Ok(d) => self.decal_draw = Some(d),
                Err(e) => eprintln!("decals: {e:#}; none drawn"),
            }
        }
        self.player = Some(Player::new(x, z, facing, None));
        self.load_hero(backend, self.hero);
        let hand = self
            .world
            .as_ref()
            .map(|w| {
                // And the vehicles' mounted weapons' own models, drawn at
                // their hardpoints ([`m2_engine::weapons::mount_models`]).
                let arms = &w.index.template_db.arms;
                let mut m = arms.hand_models();
                m.extend(arms.mounted_models());
                // And every weapon a person is handed: no other is drawn
                // for one whose model is missing.
                m.extend(self.people.carried.values().flat_map(|c| {
                    [
                        c.gun.and_then(|g| g.model),
                        c.launcher.and_then(|l| l.model),
                    ]
                    .into_iter()
                    .flatten()
                }));
                m.sort_unstable();
                m.dedup();
                m
            })
            .unwrap_or_default();
        self.vehicle_loads = Some(load_cast(install.clone(), hand, self.park));
        self.install = Some(install.clone());
        Ok(())
    }

    /// The hero's own rifle: the gun their template's `EquipmentLink`s
    /// hand them.
    pub fn hero_rifle(&self) -> Option<crate::combat::Rifle> {
        let db = &self.world.as_ref()?.index.template_db;
        let (name, gun) = db.own_rifle(self.hero.template())?;
        Some(match db.arms.weapons.get(&gun.template) {
            Some(spec) => crate::combat::Rifle::from_spec(spec),
            None => crate::combat::Rifle::of(name, &gun),
        })
    }

    /// Every gun, thrown weapon and vehicle armament the templates give.
    pub fn arms(&self) -> Option<&m2_engine::weapons::Arms> {
        Some(&self.world.as_ref()?.index.template_db.arms)
    }

    /// The game's damage table, if found.
    pub fn damage_table(&self) -> Option<m2_engine::tuning::DamageTable> {
        self.world.as_ref()?.index.template_db.damage.clone()
    }

    /// The game's particle table ([`m2_engine::tuning::KeyTable`]).
    pub fn particle_table(&self) -> Option<m2_engine::tuning::KeyTable> {
        self.world
            .as_ref()?
            .index
            .template_db
            .particle_table
            .clone()
    }

    /// The thrown weapons the hero's template's `EquipmentLink`s hand
    /// them (free roam), each with how many they carry.
    pub fn hero_explosives(&self) -> Vec<(String, u32)> {
        let Some(w) = &self.world else {
            return Vec::new();
        };
        let db = &w.index.template_db;
        db.ids(self.hero.template())
            .iter()
            .filter_map(|id| db.equipment.get(id))
            .flatten()
            .filter_map(|t| db.arms.throwables.get(t))
            .map(|t| (t.name.clone(), t.max))
            .collect()
    }

    /// What blasts and rounds do to the hero, by the game's damage table's
    /// `Hero` row (all three heroes' `ModifierKey`).
    pub fn hero_damage(&self) -> crate::combat::HeroDamage {
        let db = self.world.as_ref().map(|w| &w.index.template_db);
        let scale = |key: &str| db.and_then(|db| db.damage_scale("Hero", key));
        let known = crate::combat::HeroDamage::default();
        crate::combat::HeroDamage {
            explosion: scale("Explosion").unwrap_or(known.explosion),
            explosion_large: scale("ExplosionLarge").unwrap_or(known.explosion_large),
            bullet_large: scale("BulletLarge").unwrap_or(known.bullet_large),
        }
    }

    /// The hero's `TossGetupSeconds`, from their template.
    pub fn hero_toss_getup(&self) -> Option<f32> {
        self.world
            .as_ref()?
            .index
            .template_db
            .toss_getup_seconds(self.hero.template())
    }

    /// The hero's `Health` when whole, from their template.
    pub fn hero_health(&self) -> Option<f32> {
        self.world
            .as_ref()?
            .index
            .template_db
            .health(self.hero.template())
            .filter(|&h| h > 0.0)
    }

    /// Makes `hero` the player: the body and clips their template and
    /// clip group give, in place of whoever was played (where they stand
    /// and what they hold stay). Without a model the player walks unseen.
    pub fn load_hero(&mut self, backend: &mut dyn RenderBackend, hero: Hero) {
        if self.hero != hero {
            self.outfit = None;
        }
        self.hero = hero;
        let Some(source) = self.source.as_mut() else {
            return;
        };
        let template = self
            .world
            .as_ref()
            .and_then(|w| w.index.template_db.get(hero.template()))
            .and_then(|t| t.model);
        // The wardrobe's model, if the scripts dressed the hero in one
        // (its clips are the hero's own, by the hero's clip group).
        let template = self.outfit.or(template);
        let hash = template.unwrap_or(DEFAULT_MODEL);
        eprintln!(
            "hero: {hero}, model {hash:08x}{}",
            if template.is_some() {
                ""
            } else {
                " (no template: Jennifer's)"
            }
        );
        let mut model = match GpuModel::load(backend, source, &mut self.materials, hash, 0)
            .map_err(anyhow::Error::from)
            .and_then(|gpu| Ok((gpu, Rig::load(source, hash, Gait::Idle, Some(hero))?)))
        {
            Ok(m) => Some(m),
            Err(e) => {
                eprintln!("player model: {e:#}");
                None
            }
        };
        if self.people_rig.is_none() {
            // Jennifer's own rig is loaded as no hero's is (every clip
            // that fits her): hers will do when she is the hero. Taken
            // before the hero's clips are picked, so nothing done to her
            // rig for her reaches the people's.
            self.people_rig = match &model {
                Some((_, rig)) if hero == Hero::Jennifer && hash == DEFAULT_MODEL => {
                    Some(rig.shared())
                }
                _ => match Rig::load(source, DEFAULT_MODEL, Gait::Idle, None) {
                    Ok(rig) => Some(rig.shared()),
                    Err(e) => {
                        eprintln!("people's rig: {e:#}; the hero's instead");
                        model.as_ref().map(|(_, rig)| rig.shared())
                    }
                },
            };
        }
        if self.on_foot.is_none() {
            use m2_assets::animation_table::{self as table, AnimationTable};
            self.on_foot = source
                .asset(table::CHARACTER_ANIMATIONS, table::ANIMATION_TABLE_TYPE)
                .ok()
                .and_then(|a| AnimationTable::parse(&a).ok());
            self.stance_actions = source
                .asset(table::ACTIONS, table::ANIMATION_TABLE_TYPE)
                .ok()
                .and_then(|a| AnimationTable::parse(&a).ok());
        }
        // How long people's `ThreatReaction` lasts (their scared look):
        // its clip on the people's rig, by both tables.
        if self.people.threat_seconds.is_none()
            && let (Some(t), Some(rig)) = (&self.on_foot, &self.people_rig)
        {
            use m2_assets::animation_table::{self as table, AnimationTable};
            let actions = source
                .asset(table::ACTIONS, table::ANIMATION_TABLE_TYPE)
                .ok()
                .and_then(|a| AnimationTable::parse(&a).ok());
            self.people.threat_seconds = actions.and_then(|actions| {
                npc::threat_reaction_seconds(t, &actions, |c| {
                    rig.clips
                        .iter()
                        .find(|b| b.hash == c)
                        .map(|b| b.info.duration)
                })
            });
            eprintln!(
                "people: ThreatReaction lasts {}",
                self.people
                    .threat_seconds
                    .map_or("? (not found: scared until they settle)".to_owned(), |s| {
                        format!("{s:.2} s")
                    })
            );
        }
        // The clips by name, then as the on-foot table gives them the
        // hero, then the hero's own group's for those it doesn't.
        let set = self
            .world
            .as_ref()
            .and_then(|w| w.index.template_db.animation_set(hero.template()));
        let mut clips = model
            .as_ref()
            .map(|(_, rig)| npc::FightClips::find(rig))
            .unwrap_or_default();
        let from_table = match &mut model {
            Some((_, rig)) => table_clips(source, set, hero, rig, &mut clips),
            None => TableClips::default(),
        };
        let settled = &from_table.settled;
        let clips = match &model {
            Some((_, rig)) => {
                let clips = clips.own_group(rig, settled);
                log_hero_clips(hero, rig, &clips, &from_table);
                clips
            }
            None => clips,
        };
        if let Some((_, rig)) = &model {
            let h = |i: Option<usize>| {
                i.map_or("none".to_owned(), |i| {
                    let c = &rig.clips[i];
                    let own = if rig.own.contains(&c.hash) {
                        " own"
                    } else {
                        ""
                    };
                    let table = if settled.contains(&i) { " table" } else { "" };
                    format!("{:08x}{own}{table}", c.hash)
                })
            };
            eprintln!(
                "hero: {hero} clips: aim {}, ready {}, run {}, jump {}, take-off {}/{}, land {}/{}, throw {}, bash {}/{}, die {}",
                h(clips.aim),
                h(clips.ready),
                h(clips.run_low),
                h(clips.jump),
                h(clips.takeoff),
                h(clips.takeoff_still),
                h(clips.land),
                h(clips.land_still),
                h(clips.throw.map(|t| t.0)),
                h(clips.bash.map(|t| t.0)),
                h(clips.bash_low.map(|t| t.0)),
                h(clips.die),
            );
        }
        if let Some((_, rig)) = &model {
            let named = |c: Option<(usize, f32)>| {
                c.map_or("none".to_owned(), |(i, at)| {
                    let clip = &rig.clips[i];
                    format!(
                        "{:08x} ({:.2} s, the blow at {at:.2} s)",
                        clip.hash, clip.info.duration
                    )
                })
            };
            eprintln!(
                "player bash clips: high {}, low {}",
                named(clips.bash),
                named(clips.bash_low)
            );
            // Every clip with a blow, by how near its start is to the
            // rifle held ready (for `--bash-clip`).
            for (event, list) in npc::FightClips::by_posture(rig) {
                let shown: Vec<String> = list
                    .iter()
                    .map(|&(i, at, off)| {
                        let c = &rig.clips[i];
                        format!(
                            "{:08x} ({:.2} s, {at:.2}, off {off:.2})",
                            c.hash, c.info.duration
                        )
                    })
                    .collect();
                eprintln!("player {event} clips: {}", shown.join(", "));
            }
        }
        let templates = self.world.as_ref().map(|w| &w.index.template_db);
        let speeds = templates
            .and_then(|t| {
                Some((
                    t.speeds(hero.template())?,
                    t.speeds(Hero::Jennifer.template())?,
                ))
            })
            .map_or(crate::player::SPEEDS, |(theirs, hers)| {
                Player::hero_speeds(theirs, hers)
            });
        eprintln!(
            "hero: {hero} walks {:.2}, runs {:.2}, sprints {:.2} m/s",
            speeds[0], speeds[1], speeds[2]
        );
        // Swimming, her template's own `SwimWalkSpeed`, `SwimJogSpeed` and
        // `SwimRunSpeed` (the same three as her `Upright` speeds on foot).
        let swim = templates.and_then(|t| t.swim_speeds(hero.template()));
        eprintln!("hero: {hero} swims {swim:?} m/s (walk, jog, run, sprint)");
        let swim = swim.unwrap_or(crate::player::SWIM_SPEEDS);
        // Her jump, gravity and turn, her template's own.
        let motion = templates
            .and_then(|t| t.human_motion(hero.template()))
            .unwrap_or(crate::player::JENNIFER);
        eprintln!(
            "hero: {hero} jumps {:.2} m under {:.1} m/s² ({:.2} m/s up), turns {:.0} deg/s",
            motion.jump_height,
            motion.gravity,
            motion.jump_speed(),
            motion.max_rotation
        );
        // Carrying someone, her template's carry paces.
        let carry_paces = templates
            .and_then(|t| t.carry_paces(hero.template()))
            .unwrap_or(crate::player::CARRY_PACES);
        let swim_speeds = swim;
        let swim_full = m2_engine::on_foot::swim::swim_full(swim[2], swim[3]);
        // The weapons already loaded were held by the last body's
        // skeleton.
        if let Some((_, rig)) = &mut model {
            rig.set_aim_clip(clips.aim);
            self.arsenal.rehold(rig);
        }
        let moves = match &model {
            Some((_, rig)) => hero_moves(source, set, hero, rig, clips),
            None => held::Moves::default(),
        };
        if let Some(player) = &mut self.player {
            player.set_motion(motion);
            player.set_body(model, clips, moves);
            player.speeds = speeds;
            player.swim_speeds = swim_speeds;
            player.swim_full = swim_full;
            player.carry_paces = carry_paces;
        }
    }

    /// Online co-op: loads the other player's hero, as [`Scene::load_hero`]
    /// loads the player's body and on-foot clips (not the weapons, the
    /// moves or the speeds: the other game moves it). Replaces any other.
    pub fn load_puppet(&mut self, backend: &mut dyn RenderBackend, hero: Hero, name: String) {
        let Some(source) = self.source.as_mut() else {
            return;
        };
        let hash = self
            .world
            .as_ref()
            .and_then(|w| w.index.template_db.get(hero.template()))
            .and_then(|t| t.model)
            .unwrap_or(DEFAULT_MODEL);
        let model = GpuModel::load(backend, source, &mut self.materials, hash, 0)
            .map_err(anyhow::Error::from)
            .and_then(|gpu| Ok((gpu, Rig::load(source, hash, Gait::Idle, Some(hero))?)));
        let (body, clips) = match model {
            Ok((gpu, mut rig)) => {
                let set = self
                    .world
                    .as_ref()
                    .and_then(|w| w.index.template_db.animation_set(hero.template()));
                let mut clips = npc::FightClips::find(&rig);
                let from_table = table_clips(source, set, hero, &mut rig, &mut clips);
                let clips = clips.own_group(&rig, &from_table.settled);
                rig.set_aim_clip(clips.aim);
                (Some((gpu, rig)), clips)
            }
            Err(e) => {
                eprintln!("coop: the other hero's model: {e:#}");
                (None, npc::FightClips::default())
            }
        };
        eprintln!("coop: {name} plays {hero}, model {hash:08x}");
        self.puppet = Some(crate::puppet::Puppet::new(hero, name, body, clips));
    }

    /// Loads a vehicle for the mission scripts' object `guid` on a thread:
    /// the first of `models` that makes a drivable vehicle. It joins
    /// [`Scene::vehicles`] unplaced, with its guid.
    pub fn load_vehicle(&self, guid: u32, models: Vec<CatalogueEntry>) {
        let asked = std::time::Instant::now();
        self.load_vehicle_as(
            models,
            format!("mission vehicle {guid:#x}"),
            move |spec, cpu| {
                eprintln!(
                    "mission vehicle {guid:#x}: its model read {:.1} s after it was asked for",
                    asked.elapsed().as_secs_f32(),
                );
                Loaded::MissionVehicle(guid, spec, cpu)
            },
        );
    }

    /// Loads the first of `models` that drives, to be parked near the
    /// player as the vehicles she starts with are.
    pub fn load_parked(&self, models: Vec<CatalogueEntry>) {
        self.load_vehicle_as(models, "parked vehicle".into(), Loaded::Vehicle);
    }

    /// Loads one of the game's own parked vehicles, layer entity `entity`
    /// standing at `at` facing `yaw`, from the first of `models` that
    /// drives.
    pub fn load_world_vehicle(
        &self,
        entity: u32,
        at: Vec3,
        yaw: f32,
        crew: Vec<(String, String)>,
        models: Vec<CatalogueEntry>,
    ) {
        self.load_vehicle_as(models, format!("vehicle {entity:#x}"), move |spec, cpu| {
            Loaded::WorldVehicle(entity, at, yaw, crew, spec, cpu)
        });
    }

    /// Loads model `hash` for the helicopters' deliveries on a thread
    /// ([`Flights::loaded`] takes it).
    fn load_flight_model(&self, hash: u32) {
        let Some(install) = self.install.clone() else {
            return;
        };
        let tx = self.requests.ask();
        std::thread::spawn(move || {
            let result = (|| -> anyhow::Result<()> {
                if m2_engine::osprey::is_osprey(hash) {
                    let (cpu, rest, rotors) = m2_engine::osprey::flight();
                    tx.send(Loaded::Flight(hash, cpu, rest, rotors, None));
                    return Ok(());
                }
                let mut source = install.open_world()?;
                let data = source.model(hash)?;
                let model = data.parse()?;
                let rest = (0..model.nodes.len())
                    .map(|n| model.node_to_model(n as u16).unwrap_or(Mat4::IDENTITY))
                    .collect();
                let rotors = m2_assets::vehicle::rotors(&model);
                // A helicopter's, to be flown by its AI pilot
                // ([`Flights::step`]).
                let entry = CatalogueEntry {
                    model: hash,
                    kind: m2_engine::vehicle::HELICOPTER.to_owned(),
                    label: String::new(),
                };
                let spec = VehicleSpec::from_model(&entry, &model)
                    .map(|s| s.with_chassis(&model, &data.base))
                    .filter(|s| s.is_helicopter());
                let cpu = CpuModel::build(hash, &model, 0);
                tx.send(Loaded::Flight(hash, cpu, rest, rotors, spec));
                Ok(())
            })();
            if let Err(e) = result {
                eprintln!("delivery model {hash:08x}: {e:#}");
            }
        });
    }

    /// Loads a wreck's chunk's model `hash` on a thread.
    fn load_chunk_model(&self, hash: u32) {
        let Some(install) = self.install.clone() else {
            return;
        };
        let tx = self.requests.ask();
        std::thread::spawn(move || {
            let result = (|| -> anyhow::Result<()> {
                let mut source = install.open_world()?;
                let data = source.model(hash)?;
                let mut cpu = CpuModel::from_data(&data, 0)?;
                cpu.decode_textures(&mut source, MODEL_TEXTURE_WIDTH);
                tx.send(Loaded::Chunk(hash, cpu));
                Ok(())
            })();
            if let Err(e) = result {
                eprintln!("chunk model {hash:08x}: {e:#}");
            }
        });
    }

    /// Loads a marker's model ([`crate::marker_models`]) on a thread, with
    /// its nodes' name hashes.
    fn load_marker_model(&self, hash: u32) {
        let Some(install) = self.install.clone() else {
            return;
        };
        let tx = self.requests.ask();
        std::thread::spawn(move || {
            let result = (|| -> anyhow::Result<()> {
                let mut source = install.open_world()?;
                let data = source.model(hash)?;
                let model = data.parse()?;
                let nodes = (0..model.nodes.len())
                    .map(|n| {
                        let rest = model.node_to_model(n as u16).unwrap_or(Mat4::IDENTITY);
                        (model.nodes[n].name_hash, rest)
                    })
                    .collect();
                let mut cpu = CpuModel::from_data(&data, 0)?;
                cpu.decode_textures(&mut source, MODEL_TEXTURE_WIDTH);
                tx.send(Loaded::Marker(hash, cpu, nodes));
                Ok(())
            })();
            if let Err(e) = result {
                eprintln!("marker model {hash:08x}: {e:#}");
            }
        });
    }

    /// Loads a template's own person model (`Carmona`'s, a `VZ Soldier`'s)
    /// on a thread; it joins the people's kinds as `template`.
    fn load_character(&self, model: u32, template: String) {
        let Some(install) = self.install.clone() else {
            return;
        };
        let tx = self.requests.ask();
        std::thread::spawn(move || {
            let result = (|| -> anyhow::Result<()> {
                let mut source = install.open_world()?;
                let data = source.model(model)?;
                let mut cpu = CpuModel::from_data(&data, 0)?;
                cpu.decode_textures(&mut source, MODEL_TEXTURE_WIDTH);
                let skeleton = Skeleton::from_nodes(&data.parse()?.nodes);
                let person = PersonModel {
                    model,
                    role: template.clone(),
                    soldier: false,
                };
                tx.send(Loaded::Person(person, cpu, skeleton, true));
                Ok(())
            })();
            if let Err(e) = result {
                eprintln!("{template} ({model:08x}): {e:#}");
                tx.send(Loaded::NoPerson(model, template));
            }
        });
    }

    /// Decodes the first of `models` that drives on a thread and sends it
    /// as `make` wraps it; `what` names it in errors.
    fn load_vehicle_as(
        &self,
        models: Vec<CatalogueEntry>,
        what: String,
        make: impl FnOnce(VehicleSpec, CpuModel) -> Loaded + Send + 'static,
    ) {
        let Some(install) = self.install.clone() else {
            return;
        };
        let tx = self.requests.ask();
        std::thread::spawn(move || {
            let result = (|| -> anyhow::Result<()> {
                let mut source = install.open_world()?;
                for e in &models {
                    // The cut Osprey has no model to read: it is built.
                    if m2_engine::osprey::is_osprey(e.model) {
                        let (spec, cpu) = m2_engine::osprey::vehicle(e);
                        tx.send(make(spec, cpu));
                        return Ok(());
                    }
                    let data = source.model(e.model)?;
                    let model = data.parse()?;
                    if let Some(spec) = VehicleSpec::from_model(e, &model)
                        .map(|s| s.with_chassis(&model, &data.base))
                    {
                        let mut cpu = CpuModel::build(e.model, &model, 0);
                        cpu.decode_textures(&mut source, MODEL_TEXTURE_WIDTH);
                        tx.send(make(spec, cpu));
                        return Ok(());
                    }
                }
                anyhow::bail!("no drivable model")
            })();
            if let Err(e) = result {
                eprintln!("{what}: {e:#}");
            }
        });
    }

    /// Reads vehicle `index`'s model `hash` again on a thread, for
    /// [`hibernate_vehicles`](Self::hibernate_vehicles).
    fn load_vehicle_model(&self, index: usize, hash: u32, level: u8) {
        let Some(install) = self.install.clone() else {
            return;
        };
        let tx = self.requests.ask();
        std::thread::spawn(move || {
            let result = (|| -> anyhow::Result<()> {
                let mut source = install.open_world()?;
                let data = source.model_at(hash, level)?;
                let model = data.parse()?;
                let mut cpu = CpuModel::build(hash, &model, 0);
                cpu.decode_textures_at(&mut source, MODEL_TEXTURE_WIDTH, level);
                tx.send(Loaded::VehicleModel(index, cpu, level));
                Ok(())
            })();
            if let Err(e) = result {
                eprintln!("vehicle {index} model {hash:08x} on waking: {e:#}");
            }
        });
    }

    /// Lets go of the models of vehicles that sleep and reads them again
    /// as they wake, as the 360 does for every object
    /// ([`m2_engine::GpuModel::unload`]): a vehicle sleeps once `viewer`
    /// is past 1.2 x its template's `HibernationControl` `Distance` plus
    /// 7 m, flat, and wakes inside 1.2 x it
    /// ([`m2_engine::population::hibernation_awake`]). Its entry, body,
    /// state and indices stay; only its buffers and its holds on its
    /// materials go, so its textures are freed once no awake vehicle (or
    /// anything else) uses them. Vehicles hanging under a helicopter follow
    /// the helicopter. Invented: at most [`VEHICLE_WAKES`] models read at
    /// once, nearest first (the 360 wakes under a time budget).
    /// The script objects whose models are being read: vehicles waking
    /// ([`Self::hibernate_vehicles`]). Their wakes wait for them
    /// (`Hib_CanWake` 0x8225A368: a component that names a model is not
    /// ready until the resource manager holds it), as
    /// [`m2_game::api::ScriptWorld::unready`]. One whose model the scene
    /// has not asked for (the scripts' own `Distance` can be longer than
    /// the template's the scene wakes by) is not held back.
    pub fn unready_guids(&self) -> std::collections::HashSet<u32> {
        self.vehicle_wakes
            .keys()
            .filter_map(|&i| self.vehicles.get(i)?.guid)
            .collect()
    }

    fn hibernate_vehicles(
        &mut self,
        backend: &mut dyn RenderBackend,
        viewer: Vec3,
    ) -> anyhow::Result<()> {
        if self.keep_vehicle_models {
            return Ok(());
        }
        // One gone for good holds nothing: without a place it was passed
        // over below, and kept its buffers.
        for v in self.vehicles.iter_mut().filter(|v| v.gone) {
            if !v.model.is_unloaded() {
                v.model.unload(backend, &mut self.materials)?;
            }
        }
        let Some(world) = &self.world else {
            return Ok(());
        };
        let hung: HashSet<u32> = self.flights.hung_vehicles().collect();
        let db = &world.index.template_db;
        self.vehicle_sleep.resize(self.vehicles.len(), (0, 0.0));
        self.vehicle_level
            .resize(self.vehicles.len(), VehicleLevel::default());
        let (mut sleep, mut wake, mut relevel) = (Vec::new(), Vec::new(), Vec::new());
        for (i, v) in self.vehicles.iter().enumerate() {
            if v.gone {
                continue;
            }
            if m2_engine::osprey::is_osprey(v.spec.model)
                || v.guid.is_some_and(|g| hung.contains(&g))
            {
                continue;
            }
            let at = match v.id {
                Some(id) => world
                    .physics
                    .vehicle_transform(id)
                    .map(|m| m.w_axis.truncate()),
                None => v.spot.map(|(_, at, _)| at),
            };
            let Some(at) = at else { continue };
            let known = &mut self.vehicle_sleep[i];
            if known.0 != v.model.hash || known.1 <= 0.0 {
                *known = (
                    v.model.hash,
                    db.hibernation_for(&v.spec.label, v.spec.model),
                );
            }
            let flat = (at - viewer).with_y(0.0).length();
            let pending = self.vehicle_wakes.contains_key(&i);
            let now = !v.model.is_unloaded() || pending;
            let next = m2_engine::population::hibernation_awake(now, flat, known.1);
            let lv = &mut self.vehicle_level[i];
            if lv.hash != v.model.hash {
                *lv = VehicleLevel {
                    hash: v.model.hash,
                    quality: db.quality_for(&v.spec.label, v.spec.model),
                    ..VehicleLevel::default()
                };
            }
            let (lo, hi) = v.model.bounds;
            let bound = (hi - lo).length() * 0.5;
            let (band, level) = vehicle_band(
                lv.band,
                next,
                flat,
                (at - viewer).length(),
                known.1,
                bound,
                lv.quality,
            );
            lv.band = band;
            if now && !next && !v.model.is_unloaded() {
                sleep.push(i);
            } else if let (Some(level), false) = (level, pending) {
                if v.model.is_unloaded() {
                    wake.push((flat, i, level));
                } else if level != lv.level {
                    relevel.push((flat, i, level));
                }
            }
        }
        for i in sleep {
            self.vehicles[i]
                .model
                .unload(backend, &mut self.materials)?;
        }
        // Wakes first, then changes of level, nearest first in each.
        wake.sort_by(|a, b| a.0.total_cmp(&b.0));
        relevel.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, i, level) in wake.into_iter().chain(relevel) {
            if self.vehicle_wakes.len() >= VEHICLE_WAKES {
                break;
            }
            self.vehicle_wakes.insert(i, Instant::now());
            self.load_vehicle_model(i, self.vehicles[i].model.hash, level);
        }
        Ok(())
    }

    /// Puts `vehicle` in slot `i`, or in the first empty one, or adds it.
    /// What the scene knew of the slot's last vehicle goes with it.
    fn put_vehicle(
        &mut self,
        backend: &mut dyn RenderBackend,
        slot: Option<usize>,
        vehicle: ParkedVehicle,
    ) -> anyhow::Result<()> {
        let hers = self.player.as_ref().and_then(|p| p.driving);
        let kept = [hers, self.hijacked_slot];
        let empty = || {
            (0..self.vehicles.len()).find(|&i| self.vehicles[i].gone && !kept.contains(&Some(i)))
        };
        let object = vehicle.object();
        let Some(i) = slot.or_else(empty) else {
            self.spawn_fades.model_up(self.vehicles.len(), object);
            self.vehicles.push(vehicle);
            return Ok(());
        };
        self.spawn_fades.model_up(i, object);
        // The one it replaces gives back its buffers and its holds on
        // materials: dropped, they stayed for good.
        let old = std::mem::replace(&mut self.vehicles[i], vehicle);
        self.vehicle_wakes.remove(&i);
        if let Some(s) = self.vehicle_sleep.get_mut(i) {
            *s = (0, 0.0);
        }
        if let Some(l) = self.vehicle_level.get_mut(i) {
            *l = VehicleLevel::default();
        }
        self.reused.push(i);
        old.model.release(backend, &mut self.materials)?;
        Ok(())
    }

    #[cfg(test)]
    pub fn fill_slot_for_test(&mut self, v: ParkedVehicle) {
        let backend = &mut m2_render::NullBackend::new();
        self.put_vehicle(backend, None, v).unwrap();
    }

    /// The slots that hold another vehicle than when the caller last asked
    /// (`seen`: how far it has read, its own to keep). Whatever keeps
    /// something of a vehicle by its index over ticks asks here first and
    /// forgets those: the old one's is not the new one's.
    pub fn reused_since(&self, seen: &mut usize) -> Vec<usize> {
        let new = self.reused.get(*seen..).unwrap_or(&self.reused).to_vec();
        *seen = self.reused.len();
        new
    }

    /// The vehicles whose model came back since last asked: index and
    /// seconds from asking to drawing (for the run's checks).
    pub fn take_woken(&mut self) -> Vec<(usize, f32)> {
        std::mem::take(&mut self.woken)
    }

    /// Streams around `eye`.
    pub fn update(&mut self, backend: &mut dyn RenderBackend, eye: Vec3) -> anyhow::Result<()> {
        self.updates = self.updates.wrapping_add(1);
        let mut lap = Instant::now();
        let mut split = |i: usize, streamed: &mut [Duration; 3]| {
            streamed[i] += lap.elapsed();
            lap = Instant::now();
        };
        if let Some(world) = &mut self.world {
            world.update(backend, &mut self.materials, eye)?;
        }
        // The 360's viewers are the players themselves (0x8227A8C0), not
        // the camera: a picture taken from elsewhere wakes nothing.
        let viewer = self.player.as_ref().map_or(eye, |p| p.character.position);
        self.hibernate_vehicles(backend, viewer)?;
        split(0, &mut self.streamed);
        // At most one model a tick from each, as each uploads a model: a
        // tick, not a frame, so that they are in after the same game time
        // at 10 frames a second as at 60 ([`crate::requests`]).
        for _ in 0..self.requests.due() {
            if let Some(rx) = &self.vehicle_loads {
                match rx.try_recv() {
                    Ok(loaded) => self.take(backend, loaded)?,
                    Err(TryRecvError::Disconnected) => self.vehicle_loads = None,
                    Err(TryRecvError::Empty) => {}
                }
            }
            if let Some(loaded) = self.requests.take() {
                self.take(backend, loaded)?;
            }
        }
        for (model, template) in std::mem::take(&mut self.people.wanted) {
            self.load_character(model, template);
        }
        self.strikes.want_models(&mut self.flights);
        for hash in self.flights.take_wanted() {
            self.load_flight_model(hash);
        }
        split(1, &mut self.streamed);
        if let (Some(world), Some(source)) = (&mut self.world, &mut self.source) {
            // As far as most are drawn, and a little more.
            let reach = world.settings.prop_distance + PROP_MARGIN;
            self.props.update(
                backend,
                &mut self.materials,
                source,
                &mut world.physics,
                eye,
                reach,
            )?;
            // Textures whose models' levels changed: read again at the
            // finest level still held.
            self.materials
                .relevel_textures(backend, source, TEXTURE_RELEVEL_BUDGET)?;
            // What is still below its finest beside her (#1754), and the
            // signs drawn without a layer (#1647).
            if self.coarse_log.due(Instant::now()) {
                let mut found = world.coarse_near(&self.materials, viewer);
                found.extend(self.props.coarse_near(
                    &self.materials,
                    &world.index.template_db.names,
                    &world.physics,
                    viewer,
                ));
                for line in self.coarse_log.lines(found) {
                    eprintln!("{line}");
                }
            }
        }
        split(2, &mut self.streamed);
        Ok(())
    }

    /// Puts up what the state layers place for `entities` (see
    /// [`Props::show`]).
    pub fn show_props(&mut self, entities: impl IntoIterator<Item = u32>) -> usize {
        match (&self.install, &self.world) {
            (Some(install), Some(world)) => self.props.show(install, &world.index, entities),
            _ => 0,
        }
    }

    /// Uploads a model the loading threads decoded and puts it to use.
    fn take(&mut self, backend: &mut dyn RenderBackend, loaded: Loaded) -> anyhow::Result<()> {
        let Some(source) = &mut self.source else {
            return Ok(());
        };
        let cpu = match &loaded {
            Loaded::Catalogue(c) => {
                self.catalogue = Some(c.clone());
                return Ok(());
            }
            Loaded::NoPerson(model, template) => {
                self.people.refuse(*model, template.clone());
                return Ok(());
            }
            Loaded::VehicleModel(i, cpu, level) => {
                let asked = self.vehicle_wakes.remove(i);
                // Still the same model (traffic may have put another in
                // its place meanwhile): a sleeping one wakes with it, an
                // awake one swaps to the new level.
                if let Some(v) = self.vehicles.get_mut(*i)
                    && v.model.hash == cpu.hash
                {
                    self.materials
                        .load_model_textures_at(backend, source, cpu, *level)?;
                    let took = if v.model.is_unloaded() {
                        let fades = (&mut self.spawn_fades, *i);
                        let woke = v.wake(backend, &mut self.materials, cpu, fades)?;
                        if woke {
                            let took = asked.map_or(0.0, |t| t.elapsed().as_secs_f32());
                            self.woken.push((*i, took));
                        }
                        woke
                    } else {
                        v.model.swap(backend, &mut self.materials, cpu)?
                    };
                    if took {
                        // Its textures at its level too (the 360's model
                        // parts follow their model, 0x8256E970).
                        v.model.hold_texture_level(&mut self.materials, *level);
                    }
                    if let (true, Some(l)) = (took, self.vehicle_level.get_mut(*i)) {
                        l.level = *level;
                    }
                }
                return Ok(());
            }
            Loaded::Vehicle(_, cpu)
            | Loaded::MissionVehicle(_, _, cpu)
            | Loaded::WorldVehicle(_, _, _, _, _, cpu)
            | Loaded::Person(_, cpu, _, _)
            | Loaded::Weapon(_, cpu, ..)
            | Loaded::HandModel(_, cpu, ..)
            | Loaded::Flight(_, cpu, _, _, _)
            | Loaded::Chunk(_, cpu)
            | Loaded::Marker(_, cpu, _) => cpu,
        };
        // A vehicle's textures are held at a level (whole, level 0, until
        // its band is known), so they follow its model's level later.
        let vehicle = matches!(
            loaded,
            Loaded::Vehicle(..) | Loaded::MissionVehicle(..) | Loaded::WorldVehicle(..)
        );
        let textures = if vehicle {
            self.materials
                .load_model_textures_at(backend, source, cpu, 0)
        } else {
            self.materials.load_model_textures(backend, source, cpu)
        };
        let uploaded = textures
            .map_err(anyhow::Error::from)
            .and_then(|()| Ok(GpuModel::upload(backend, &mut self.materials, cpu)?));
        let model = match uploaded {
            Ok(mut model) => {
                if vehicle {
                    model.hold_texture_level(&mut self.materials, 0);
                }
                model
            }
            Err(e) => {
                // A template's own person model that won't go up: its
                // spawns stand as their name's role, or not at all,
                // rather than wait for it.
                if let Loaded::Person(p, _, _, true) = &loaded {
                    eprintln!("person {} ({:08x}): {e:#}; left out", p.role, p.model);
                    self.people.refuse(p.model, p.role.clone());
                }
                return Err(e);
            }
        };
        // What its template says of its handling and its gun: its own
        // (the mission's `AMX30 (Full)`), else its model's.
        let tune = |spec: VehicleSpec| {
            let Some(db) = self.world.as_ref().map(|w| &w.index.template_db) else {
                return spec.tuned(None);
            };
            let t = db.tuning_for(&spec.label, spec.model);
            let driver = db.driver_points_for(&spec.label, spec.model);
            let markers = (spec.seat, spec.door);
            let has = |h: u32| spec.node_names.contains(&h);
            let found = driver.map(|p| (has(p.seat), p.door.map(has)));
            let seating = db.vehicle_seats_for(&spec.label, spec.model);
            let wheels = db.car_wheels_for(&spec.label, spec.model);
            let spec = spec
                .with_driver_points(driver)
                .with_seating(seating)
                .with_car_wheels(wheels);
            eprintln!(
                "driver: {}: seat {:?} door {:?} (seat data {driver:x?}, nodes found {found:?}; fixed markers {:?} {:?})",
                spec.label, spec.seat, spec.door, markers.0, markers.1,
            );
            let mut spec = db.arm(spec.tuned(t));
            // The Osprey drops the bombing run's bombs from its bay.
            if m2_engine::osprey::is_osprey(spec.model) {
                let blast = m2_engine::standin::bomb_blast(db);
                spec.bomb_bay = Some(m2_engine::osprey::bomb_bay(blast));
            }
            spec
        };
        match loaded {
            Loaded::Catalogue(_) | Loaded::NoPerson(..) | Loaded::VehicleModel(..) => {}
            Loaded::Vehicle(spec, _) => self.vehicles.push(ParkedVehicle {
                spec: tune(spec),
                model,
                id: None,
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
            }),
            Loaded::MissionVehicle(guid, spec, _) => {
                eprintln!("mission vehicle {guid:#x}: {}", spec.label);
                let label = spec.label.clone();
                let spec = tune(spec);
                let crew = self.mission_crew(guid, &label);
                let vehicle = ParkedVehicle {
                    spec,
                    model,
                    id: None,
                    wrecked: self.ruins.contains(&guid),
                    guid: Some(guid),
                    spot: None,
                    crew,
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
                    debris_thrown: self.ruins.contains(&guid),
                    gone: false,
                };
                self.put_vehicle(backend, None, vehicle)?;
            }
            Loaded::WorldVehicle(entity, at, yaw, crew, spec, _) => {
                // Road traffic taken away comes again under its entity
                // with a new model: in its old place, not a second one.
                let old = self
                    .vehicles
                    .iter()
                    .position(|v| v.id.is_none() && v.spot.is_some_and(|(e, _, _)| e == entity));
                let vehicle = ParkedVehicle {
                    spec: tune(spec),
                    model,
                    id: None,
                    wrecked: self.ruins.contains(&entity),
                    guid: None,
                    spot: Some((entity, at, yaw)),
                    crew,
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
                    debris_thrown: self.ruins.contains(&entity),
                    gone: false,
                };
                let mut vehicle = vehicle;
                *self.world_loads.entry(entity).or_default() += 1;
                // The scripts asked for it while it loaded: theirs now, not
                // a second one.
                if self.adopt_on_load.remove(&entity) {
                    vehicle.take_for_scripts(
                        entity,
                        self.mission_crews.get(&entity),
                        self.ruins.contains(&entity),
                    );
                    seat_boarded(&mut vehicle.crew, self.boarded.remove(&entity));
                    eprintln!(
                        "island vehicle {entity:#x}: {} is the scripts' own (asked for as it loaded)",
                        vehicle.spec.label
                    );
                }
                self.put_vehicle(backend, old, vehicle)?;
            }
            Loaded::Marker(hash, cpu, nodes) => {
                eprintln!("marker model {hash:08x} up ({} nodes)", nodes.len());
                if hash == crate::marker_models::DISC_MODEL
                    && !nodes.iter().any(|n| n.0 == crate::marker_models::DISC_TOP)
                {
                    eprintln!("marker model {hash:08x}: no top node, as high as it is wide");
                }
                let descs = model.material_descs(&self.materials);
                self.marker_log.model_up(hash, &cpu, &descs);
                self.marker_meshes.insert(hash, Some((model, nodes)));
            }
            Loaded::Chunk(hash, _) => {
                let (lying, near) = (
                    self.chunks
                        .iter()
                        .filter(|c| c.velocity == Vec3::ZERO)
                        .count(),
                    self.chunks.iter().filter(|c| c.model == hash).count(),
                );
                eprintln!(
                    "chunk model {hash:08x} up: {near} of {} chunks its, {lying} lying",
                    self.chunks.len()
                );
                self.chunk_models.insert(hash, Some(model));
            }
            Loaded::Flight(hash, _, rest, rotors, spec) => {
                self.flights.loaded(
                    hash,
                    FlightModel {
                        gpu: model,
                        rest,
                        rotors,
                    },
                    spec.map(tune),
                );
            }
            Loaded::Weapon(name, _, muzzle, eject, round) => {
                let rig = self
                    .player
                    .as_ref()
                    .and_then(|pl| pl.model.as_ref())
                    .map(|(_, rig)| rig);
                self.arsenal.add(name, model, (muzzle, eject), rig);
                self.arsenal.set_round(Some(name), None, round);
            }
            Loaded::HandModel(hash, _, muzzle, eject, round) => {
                let rig = self
                    .player
                    .as_ref()
                    .and_then(|pl| pl.model.as_ref())
                    .map(|(_, rig)| rig);
                self.arsenal.add_model(hash, model, (muzzle, eject), rig);
                self.arsenal.set_round(None, Some(hash), round);
            }
            Loaded::Person(p, _, skeleton, named) => {
                // The people's clips fit every human skeleton.
                let db = self.world.as_ref().map(|w| &w.index.template_db);
                // Their rows of the on-foot table, by their template's
                // `HumanAnimationSet`, and what they hold.
                let who = db
                    .and_then(|db| db.animation_set(&p.role))
                    .unwrap_or_default();
                let held = db.map_or(m2_assets::animation_table::RIFLE, |db| {
                    carried_class(db, &p.role, named)
                });
                let template = self.people_rig.as_ref().and_then(|rig| {
                    let Some(table) = &self.on_foot else {
                        return rig.for_skeleton(skeleton);
                    };
                    let theirs = rig.for_character(table, self.stance_actions.as_ref(), who, held);
                    let gait = |g| {
                        theirs
                            .gait_clip(g)
                            .map_or(0, |i: usize| theirs.clips[i].hash)
                    };
                    eprintln!(
                        "person {}: set {:08x} {:08x}, holds {held:08x}: idle {:08x} walk {:08x} run {:08x}, {} clips by the table",
                        p.role,
                        who.0,
                        who.1,
                        gait(Gait::Idle),
                        gait(Gait::Walk),
                        gait(Gait::Run),
                        theirs.theirs.len(),
                    );
                    theirs.for_skeleton(skeleton)
                });
                // A template's own gun (`EquipmentLink`); a role's none.
                let gun = db
                    .filter(|_| named)
                    .and_then(|db| db.own_rifle(&p.role))
                    .map(|(name, gun)| (name.to_owned(), gun));
                // Their template's own swimming paces.
                let swim = db.filter(|_| named).and_then(|db| db.swim_speeds(&p.role));
                match template {
                    Some(rig) => {
                        eprintln!(
                            "person {} ({:08x}): {} bones, {} clips, swims {swim:?} m/s, gun {}",
                            p.role,
                            p.model,
                            rig.skeleton.len(),
                            rig.clips.len(),
                            gun.as_ref()
                                .map_or("none of its own".to_owned(), |(name, g)| {
                                    format!(
                                        "{name} (model {:08x}, {:.0} a minute, {} a round)",
                                        g.model.unwrap_or(0),
                                        g.rate_of_fire,
                                        g.damage
                                    )
                                })
                        );
                        // Their template's paces and turn (the role's, a
                        // template too where it is one).
                        let motion = db.and_then(|db| db.human_motion(&p.role));
                        let ai = db.is_some_and(|db| db.ai_run(&p.role));
                        self.people.add_kind(PersonKind {
                            role: p.role,
                            named,
                            gun: gun.map(|(_, g)| g),
                            model,
                            rig,
                            swim,
                            motion,
                            ai,
                        });
                    }
                    None => {
                        eprintln!(
                            "person {}: the clips don't fit its skeleton; left out",
                            p.role
                        );
                        if named {
                            self.people.refuse(p.model, p.role);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Vehicles and people are still being found and decoded.
    pub fn vehicles_loading(&self) -> bool {
        self.vehicle_loads.is_some()
    }

    /// How many models asked for in play are still being read, or read and
    /// not taken in yet: the scripts' vehicles, traffic, people, chunks.
    pub fn models_coming(&self) -> usize {
        self.requests.waiting()
    }

    /// A tick has passed, for how many models the next frame takes in.
    pub fn count_tick(&mut self) {
        self.requests.tick();
    }

    /// One model more on its way, as a loading thread holds it.
    #[cfg(test)]
    pub(crate) fn ask_for_test(&self) -> crate::requests::Reply<Loaded> {
        self.requests.ask()
    }

    /// Advances animation by `dt` seconds.
    pub fn tick(&mut self, dt: f32) {
        for p in self.models.iter_mut().filter(|p| !p.held) {
            if let Some(rig) = &mut p.rig {
                rig.animator.advance(dt);
            }
        }
        self.tick_spawn_fades(dt);
        self.tick_vehicle_parts(dt);
    }

    /// Vehicles sent by traffic and the spawners come up
    /// ([`m2_engine::spawn_fade`]).
    fn tick_spawn_fades(&mut self, dt: f32) {
        let hers = self.player.as_ref().and_then(|p| p.driving);
        let vehicles = &self.vehicles;
        self.spawn_fades.step(dt, |i| match vehicles.get(i) {
            Some(v) if v.gone || v.model.is_unloaded() => Standing::Gone,
            Some(_) if hers == Some(i) => Standing::Hers,
            Some(v) if v.id.is_none() => Standing::Waiting,
            Some(_) => Standing::Placed,
            None => Standing::Gone,
        });
    }

    /// Vehicles' parts: those just placed get their parts' health from
    /// their template; parts let go are thrown off; thrown-off parts fly.
    fn tick_vehicle_parts(&mut self, dt: f32) {
        let Some(world) = self.world.as_ref() else {
            return;
        };
        let db = &world.index.template_db;
        let mut thrown = Vec::new();
        let mut left = Vec::new();
        for (i, v) in self.vehicles.iter_mut().enumerate() {
            if v.parts.is_none()
                && let Some(dm) = v.spec.damage.as_deref()
            {
                let healths = db
                    .part_healths_for(&v.spec.label, v.spec.model)
                    .cloned()
                    .unwrap_or_default();
                let parts = PartDamage::new(dm, &healths);
                eprintln!(
                    "vehicle parts: {} {} parts, {} with health",
                    v.spec.label,
                    dm.states.machines.len(),
                    parts.with_health()
                );
                v.parts = Some(parts);
                // A wreck as it was loaded stands as its wreck, cold.
                if v.wrecked
                    && let Some(p) = v.parts.as_mut()
                {
                    p.start_destroyed(dm);
                }
            }
            if let Some(body) = v.id.and_then(|id| world.physics.vehicle_transform(id)) {
                v.follow_health();
                v.throw_loose(body);
                if v.wrecked && !v.debris_thrown {
                    v.debris_thrown = true;
                    let debris = db
                        .part_healths_for(&v.spec.label, v.spec.model)
                        .map(|h| h.debris.as_slice())
                        .unwrap_or_default();
                    let seed = v.spec.model ^ (i as u32 + 1).wrapping_mul(0x9e37_79b9);
                    let chunks = throw_chunks(debris, body, v.spec.bounds, seed);
                    eprintln!(
                        "wreck debris: {} throws {} chunks ({} records)",
                        v.spec.label,
                        chunks.len(),
                        debris.len()
                    );
                    thrown.extend(chunks);
                    // What it leaves to be taken: its fuel can.
                    let viewer = self.player.as_ref().map(|p| p.character.position);
                    for (k, (template, at)) in
                        death_pickups(debris, body, v.spec.bounds, viewer, seed, |t| {
                            db.leavings.pickups.contains_key(&t)
                        })
                        .into_iter()
                        .enumerate()
                    {
                        let from = v.guid.unwrap_or(0x4000_0000 | i as u32);
                        left.push((from.wrapping_add(k as u32), template, at));
                    }
                }
            }
            v.step_loose(dt);
        }
        let physics = &world.physics;
        let ground = |at: Vec3, reach: f32| physics.cast_ray(at, Vec3::NEG_Y, reach + 0.05);
        for c in &mut self.chunks {
            c.step(dt, |at, reach| ground(at, reach).map(|(d, _)| d));
        }
        self.chunks.retain(|c| c.age < c.lasts);
        self.chunks.extend(thrown);
        for (from, template, at) in left {
            let Some(what) = crate::mission::pickup(db, template) else {
                continue;
            };
            // Laid on what is under it.
            let at = ground(at, 10.0).map_or(at, |(d, _)| at - Vec3::Y * d);
            eprintln!(
                "wreck pickup: {} ({template:#x}) at {at:.1}: cash {}, fuel {}",
                db.by_id(template).map_or("?", |t| t.0),
                what.cash,
                what.fuel
            );
            self.flights.leave(crate::flights::Pickup {
                from,
                what,
                at: at + Vec3::Y * 0.1,
                yaw: 0.0,
            });
        }
        if self.chunks.len() > CHUNKS_MOST {
            let over = self.chunks.len() - CHUNKS_MOST;
            self.chunks.drain(..over);
        }
        // The effect models over the vehicles' exhausts
        // (`m2_engine::vehicle_parts`).
        if let Some(world) = &self.world {
            let db = &world.index.template_db;
            for v in &self.vehicles {
                self.engine_sets
                    .entry(v.spec.model)
                    .or_insert_with(|| db.engine_set_for_model(v.spec.model).unwrap_or(0));
                self.smokes
                    .entry((v.spec.model, v.spec.label.clone()))
                    .or_insert_with(|| {
                        db.exhausts_for(&v.spec.label, v.spec.model)
                            .iter()
                            .filter(|e| !db.effect_models.contains_key(&e.effect))
                            .filter_map(|e| {
                                let node = v.spec.node_names.iter().position(|&n| n == e.node)?;
                                Some((node, e.effect))
                            })
                            .collect()
                    });
                self.splashes
                    .entry((v.spec.model, v.spec.label.clone()))
                    .or_insert_with(|| {
                        db.water_effects_for(&v.spec.label, v.spec.model)
                            .iter()
                            .filter_map(|e| {
                                let place = e.place(&v.spec.node_names, &v.spec.rest)?;
                                Some((place, *e))
                            })
                            .collect()
                    });
                self.hazes
                    .entry((v.spec.model, v.spec.label.clone()))
                    .or_insert_with(|| {
                        db.exhausts_for(&v.spec.label, v.spec.model)
                            .iter()
                            .filter_map(|e| {
                                let node = v.spec.node_names.iter().position(|&n| n == e.node)?;
                                Some((node, db.effect_models.get(&e.effect)?.clone()))
                            })
                            .collect()
                    });
            }
        }
        let wanted: Vec<u32> = self
            .chunks
            .iter()
            .map(|c| c.model)
            .chain(self.hazes.values().flatten().map(|h| h.1.model))
            .filter(|m| !self.chunk_models.contains_key(m))
            .collect();
        for m in wanted {
            if let std::collections::hash_map::Entry::Vacant(e) = self.chunk_models.entry(m) {
                e.insert(None);
                self.load_chunk_model(m);
            }
        }
        let markers: Vec<u32> = self
            .marker_models
            .iter()
            .map(|m| m.model)
            .filter(|m| !self.marker_meshes.contains_key(m))
            .collect();
        for m in markers {
            if let std::collections::hash_map::Entry::Vacant(e) = self.marker_meshes.entry(m) {
                e.insert(None);
                self.load_marker_model(m);
            }
        }
    }

    /// The sound events the clips have met since last asked: the
    /// player's, and those of the living within `reach` of `listener`;
    /// the others' are dropped.
    ///
    /// `weapon` is the sound set of the weapon in her hands
    /// ([`cue_param`]); `gun_set` gives a soldier's gun's, by its
    /// template (one handed none, the stand-in rifle's: none known).
    pub fn take_cues(
        &mut self,
        listener: Vec3,
        reach: f32,
        weapon: Option<u32>,
        gun_set: impl Fn(u32) -> Option<u32>,
    ) -> Vec<Cue> {
        use m2_assets::animation_table::ANY;
        let world = self.world.as_ref();
        // A template's sound set, the wildcard for none.
        let set_of = |template: &str| {
            world
                .and_then(|w| {
                    let db = &w.index.template_db;
                    db.spawn_sounds.get(&db.id(template)?)
                })
                .map(|s| s.set)
                .filter(|&s| s != 0)
                .unwrap_or(ANY)
        };
        // What the ground under `feet` is made of (0 for none known).
        let ground = |feet: Vec3| {
            world
                .and_then(|w| {
                    w.physics
                        .cast_ray_surface(feet + Vec3::Y * 0.5, Vec3::NEG_Y, 2.0)
                })
                .map_or(0, |(.., surface)| surface)
        };
        // How much of someone `tall` standing at `feet` is under water.
        let water = |feet: Vec3, tall: f32| {
            world
                .and_then(|w| w.physics.water_at(feet.x, feet.z))
                .map_or(0.0, |level| {
                    m2_engine::durability::submerged_share(feet.y, feet.y + tall, level)
                })
        };
        let mut out = Vec::new();
        let mut take = |rig: &mut Rig,
                        body: &m2_engine::physics::Character,
                        hers: bool,
                        heard: bool,
                        set: u32,
                        weapon: Option<u32>| {
            let feet = body.position;
            let at = feet + Vec3::Y;
            for (c, e) in rig.cues.drain(..) {
                let Some(ev) = rig.clips.get(c).and_then(|c| c.clip.events.get(e)) else {
                    continue;
                };
                if heard && ev.category.to_ascii_lowercase().starts_with("sound") {
                    let surface = ev.category.eq_ignore_ascii_case("sound_surface");
                    out.push(Cue {
                        name: ev.name.clone(),
                        category: ev.category.clone(),
                        at,
                        hers,
                        set,
                        param: cue_param(
                            &ev.category,
                            if surface { ground(feet) } else { 0 },
                            weapon,
                        ),
                        water: if surface {
                            water(feet, body.height)
                        } else {
                            0.0
                        },
                    });
                }
            }
        };
        let hero = self.hero.template();
        if let Some(p) = &mut self.player
            && let Some((_, rig)) = &mut p.model
        {
            take(rig, &p.character, true, true, set_of(hero), weapon);
        }
        for n in &mut self.people.npcs {
            let feet = n.character.position;
            let heard = n.alive && (feet + Vec3::Y).distance(listener) <= reach;
            let set = self
                .people
                .kinds
                .get(n.kind)
                .map_or(ANY, |k| set_of(&k.role));
            let gun = n.gun.as_ref().and_then(|g| gun_set(g.template));
            take(&mut n.rig, &n.character, false, heard, set, gun);
        }
        out
    }

    /// Steps every rig to its next gait.
    pub fn cycle_gaits(&mut self) {
        for rig in self.models.iter_mut().filter_map(|p| p.rig.as_mut()) {
            rig.cycle_gait();
            eprintln!("gait: {:?}", rig.gait);
        }
    }

    /// Queues the frame's draws; call inside the backend's frame, as skinned
    /// models set their palettes on it.
    pub fn draw(
        &mut self,
        backend: &mut dyn RenderBackend,
        queue: &mut DrawQueue,
        view: &View,
        fight: &combat::Combat,
    ) -> anyhow::Result<()> {
        let eye = view.eye();
        // What is drawn long and thin this frame, for the log (#1648).
        let mut lines: Vec<Line> = Vec::new();
        // The dark patches under what is drawn ([`m2_engine::blob_shadow`]):
        // its model, its bounds, its place, and whose it is.
        let mut blobs: Vec<(u32, (Vec3, Vec3), Mat4, PatchUnder)> = Vec::new();
        queue.with_places(std::mem::take(&mut self.places), self.repeated_frame);
        // Faces of people not drawn for a while are let go.
        self.frame += 1;
        if self.frame.is_multiple_of(FACE_KEPT) {
            let frame = self.frame;
            let mut stale = Vec::new();
            self.faces.retain(|_, f| {
                let keep = frame - f.1 < FACE_KEPT;
                if !keep {
                    stale.push(std::mem::take(&mut f.0));
                }
                keep
            });
            for mut f in stale {
                f.destroy(backend)?;
            }
        }
        if let Some(world) = &mut self.world {
            let frustum = Frustum::from_view_proj(view.projection * view.view);
            // Who is in view steps every frame, the rest every third
            // ([`npc::OffScreen`]).
            self.people.view = Some(frustum);
            world.draw(backend, queue, eye, &frustum)?;
            self.props.draw(
                backend,
                queue,
                &world.physics,
                eye,
                &frustum,
                world.settings.object_distance,
            )?;
            // The emplaced guns' weapons on their mounts.
            for (e, k, model, at) in self.props.linked_weapons(
                &world.physics,
                &world.index.template_db.arms,
                eye,
                &frustum,
                world.settings.object_distance,
            ) {
                if let Some(w) = self.arsenal.by_model.get(&model) {
                    queue.place("prop weapon", u64::from(e) << 32 | k as u64, &[at]);
                    w.model.draw(queue, at);
                }
            }
            queue.moved(false);
            // Leaves over the view (#1554).
            let now = Instant::now();
            if self.close_foliage_log.due(now) {
                let mut found = world.close_foliage(&self.materials, eye, &frustum);
                found.extend(self.props.close_foliage(&world.physics, eye, &frustum));
                for line in self.close_foliage_log.lines(found, now) {
                    eprintln!("{line}");
                }
            }
        } else {
            self.draw_ground(queue);
        }
        if let Some(world) = &self.world {
            let driven = self.player.as_ref().and_then(|p| p.driving);
            for (i, v) in self.vehicles.iter_mut().enumerate() {
                // A wreck shows its wrecked body, turret and wheels; else
                // its parts as they stand, once any has been hurt.
                v.model.wrecked = v.wrecked;
                // What it has thrown off, and one hanging, are whole.
                v.model.tint[3] = 1.0;
                v.model.parts_hidden = match (&v.parts, v.spec.damage.as_deref()) {
                    (Some(p), Some(dm)) if !p.untouched() => Some(p.hidden(dm)),
                    _ => None,
                };
                let broken = v.broken_lamps();
                if broken != v.model.broken_lamps {
                    let names: Vec<u32> = (broken.iter())
                        .filter(|n| !v.model.broken_lamps.contains(n))
                        .filter_map(|&n| v.spec.node_names.get(usize::from(n)).copied())
                        .collect();
                    if !names.is_empty() {
                        eprintln!(
                            "lamps: {} of vehicle {i} broken, dark from now on: {names:08x?}",
                            v.spec.label
                        );
                    }
                    v.model.broken_lamps = broken;
                }
                queue.moved(true);
                for l in &v.loose {
                    v.model.draw_hiding(queue, l.world(), &l.hidden);
                }
                // Tracks run as far as the road wheels roll.
                v.model.tracks = v.spec.tracked;
                v.model.track_travel = v.rolled;
                let Some(id) = v.id else { continue };
                let Some(at) = world.physics.vehicle_transform(id) else {
                    continue;
                };
                queue.place("vehicle", i as u64, &[at]);
                // Its lamps, from its driver's inputs
                // ([`m2_engine::vehicle_lamps`]; headlights wait for a
                // night).
                let lamps = world.physics.vehicle_lamps(id);
                if lamps != v.model.lamps && driven == Some(i) {
                    eprintln!(
                        "lamps: {}: brake {}, reversing {}",
                        v.spec.label,
                        if lamps.brake { "lit" } else { "off" },
                        if lamps.reverse { "lit" } else { "off" }
                    );
                }
                v.model.lamps = lamps;
                let mut nodes = v.spec.posed_nodes_aimed(
                    &crate::bars::wheels_drawn(&v.spec, &world.physics, id),
                    v.rolled,
                    v.turret,
                    v.gun,
                    &v.aims,
                );
                // Its drawn wheels lift with its springs only when they
                // are the same wheels (a trailer's springs are at its legs
                // and one axle, `VehicleSpec::spring_wheels`); its fake
                // wheels hang to the ground on their own rays
                // (`BoneCtrlFakeWheel`, [`m2_engine::fake_wheel`]).
                if v.spec.spring_wheels.is_none() {
                    v.spec
                        .lift_wheels(&mut nodes, &world.physics.vehicle_wheel_lift(id));
                }
                if let Some(fake) = v.fake_wheels.as_deref().filter(|f| !f.is_empty()) {
                    m2_engine::fake_wheel::pose(&v.spec, fake, &mut nodes);
                }
                v.spec.spin_rotors(&mut nodes, v.rolled);
                if let Some(speed) = world.physics.rotor_speed(id) {
                    v.spec.show_rotors(&mut nodes, speed);
                }
                if !v.spec.tilts.is_empty() {
                    let speed = world.physics.vehicle_rolling(id);
                    v.spec
                        .tilt_parts(&mut nodes, m2_engine::osprey::tilt_at(speed));
                }
                v.spec.swing_doors(&mut nodes, &v.door_turns);
                for &(i, m) in &v.hijack_nodes {
                    if let Some(n) = nodes.get_mut(i) {
                        *n = m;
                    }
                }
                // Coming up, it is seen through; its shadow and the
                // weapons on it are whole from the start.
                v.model.tint[3] = self.spawn_fades.vehicle(i);
                if let Some(drawn) = &mut self.drawn_opacity
                    && !v.model.is_unloaded()
                {
                    drawn.insert(i, (v.model.tint[3], None));
                }
                let within = (Vec3::ZERO, reach(&v.spec.rest, v.spec.bounds));
                lines.extend(pulled("vehicle part", i as u64, at, &nodes, within));
                v.model.draw_posed(backend, queue, at, &nodes, &[])?;
                blobs.push((v.model.hash, v.model.bounds, at, PatchUnder::Vehicle(i)));
                // Its mounted weapons' own models at their hardpoints, on
                // its posed nodes, so they turn with its turret and rings
                // ([`m2_engine::weapons::mount_models`]). The link's own
                // position is not applied, and a wreck shows none (both
                // invented, docs/fidelity/GAPS.md).
                if !v.wrecked {
                    for (node, model) in m2_engine::weapons::mount_models(&v.spec.armed) {
                        if let (Some(w), Some(n)) =
                            (self.arsenal.by_model.get(&model), nodes.get(node))
                        {
                            w.model.draw(queue, at * *n);
                        }
                    }
                }
                // Over its exhausts while it has a driver (from the 360
                // code, 0x822772B0 and 0x822766F0).
                if v.exhausting(driven == Some(i)) {
                    let key = (v.spec.model, v.spec.label.clone());
                    let parts = self.hazes.get(&key).map_or(&[][..], Vec::as_slice);
                    for (node, emitter) in parts {
                        if let (Some(Some(m)), Some(n)) =
                            (self.chunk_models.get(&emitter.model), nodes.get(*node))
                        {
                            let from = (at * *n).w_axis.truncate();
                            // The flat card faces the eye (0x821DCCE0).
                            let face = Mat4::from_quat(Quat::from_mat4(&view.view.inverse()));
                            let salt = (i + *node) as u32;
                            let now = self.began.elapsed().as_secs_f32();
                            for (size, turn) in emitter.alive(now, salt) {
                                m.draw(
                                    queue,
                                    Mat4::from_translation(from)
                                        * face
                                        * Mat4::from_rotation_z(turn)
                                        * Mat4::from_scale(Vec3::splat(size)),
                                );
                            }
                        }
                    }
                }
            }
        }
        queue.moved(true);
        for c in &self.chunks {
            if let Some(Some(m)) = self.chunk_models.get(&c.model) {
                m.draw(queue, c.place());
            }
        }
        let hanging = self.flights.draw(queue, &self.vehicles);
        queue.moved(true);
        self.strikes.draw(queue, &self.flights);
        blobs.extend(
            hanging
                .drawn
                .into_iter()
                .map(|(m, b, at)| (m, b, at, PatchUnder::Flight)),
        );
        for (hook, load, guid) in hanging.cables {
            self.effects.cable(queue, hook, load);
            lines.push(Line {
                kind: "winch cable",
                what: guid.into(),
                from: hook,
                to: load,
            });
        }
        for (i, at) in hanging.hung {
            let v = &self.vehicles[i];
            let nodes = v
                .spec
                .posed_nodes_aimed(&[], v.rolled, v.turret, v.gun, &v.aims);
            queue.place("hung", i as u64, &[at]);
            v.model.draw_posed(backend, queue, at, &nodes, &[])?;
            blobs.push((v.model.hash, v.model.bounds, at, PatchUnder::Vehicle(i)));
        }
        if let Some(player) = &self.player
            && !self.hide_player
            && player.landed
            && (player.driving.is_none() || player.seated)
            && player.binoculars.is_none()
            && player.scope.is_none()
            && let Some((model, rig)) = &player.model
        {
            // Down on foot she lies as her limp body fell.
            let limp = player
                .ragdoll
                .zip(self.world.as_ref())
                .and_then(|(doll, world)| world.physics.ragdoll_nodes(doll));
            let fallen = limp.is_some();
            let (nodes, skin, body) = match limp {
                Some(nodes) => {
                    let skin: Vec<Mat4> = nodes
                        .iter()
                        .zip(&rig.skeleton.inverse_bind)
                        .map(|(m, ib)| *m * *ib)
                        .collect();
                    (nodes, skin, Mat4::IDENTITY)
                }
                None => {
                    let (nodes, skin) = rig.posed();
                    (nodes, skin, player.model_matrix())
                }
            };
            if fallen {
                queue.place("hero", 0, &nodes);
            } else {
                queue.place("hero", 0, &[body]);
            }
            // Her face: her own copy of the head's vertices, once an
            // expression has moved it.
            let face = if model.has_blend_shapes()
                && model.blend_face(backend, &mut self.hero_face, player.face.weights())?
            {
                Some(&self.hero_face)
            } else {
                None
            };
            model.draw_posed_face(backend, queue, body, &nodes, &skin, None, face)?;
            // Riding or limp she has no dark patch, as nobody aboard or
            // limp does (0x8229B478).
            if player.driving.is_none() && !player.seated && !fallen {
                blobs.push((model.hash, model.bounds, body, PatchUnder::Her));
            }
            // Throwing, the grenade is in her hand until it goes; calling
            // a support strike, the designator is. Her rifle is her own or
            // the carbine ([`crate::combat::Rifle`]).
            // An explosive her clip put in her hand sits on its attach
            // point ([`crate::combat::HeldItem`]) and her weapon stays in
            // her hands: from the 360 code, the weapons a person shows
            // follow the action's flag +0x20 (`Inventory_SyncHeldState`
            // 0x82280EF0), which the grab, hold and throw rows leave
            // clear. A throw puts the item in her hand as it begins when
            // no grab did (#1558), so the grenade is drawn on its own
            // attach point, never in her weapon's place; a throw with
            // nothing in hand (the designator's) shows no weapon.
            let held = fight.held_item();
            let weapon = match (player.throwing, fight.weapon) {
                _ if fight.designator => self.arsenal.designator.as_ref(),
                (Some(_), _) if held.is_none() => None,
                (_, Weapon::Rifle) => self.arsenal.of_gun(&fight.rifle),
                (_, Weapon::Rpg) => self.arsenal.of_gun(&fight.launcher),
                (_, Weapon::GrenadeLauncher) => self.arsenal.of_gun(&fight.launcher),
            };
            if !player.down
                && !player.seated
                && !player.weapons_away()
                && let Some(w) = weapon
                && let Some(at) = self.arsenal.in_hand(
                    w,
                    body,
                    &nodes,
                    (self.arsenal.hand, self.arsenal.attach),
                    rig.two_handed && !fight.designator,
                )
            {
                // The RPG's rocket shows only while one is loaded.
                let loaded = fight.weapon != Weapon::Rpg || fight.launcher.clip > 0;
                w.draw(queue, at, loaded);
            }
            if !player.down
                && let Some(item) = held
                && let Some(node) = if item.left {
                    crate::combat::left_attach(&rig.skeleton)
                } else {
                    crate::combat::right_attach(&rig.skeleton)
                }
                && let Some(at) = nodes.get(node)
            {
                let model = match item.what {
                    crate::combat::Flying::Charge(Some(m)) => self.arsenal.by_model.get(&m),
                    _ => None,
                }
                .or(self.arsenal.grenade.as_ref());
                if let Some(w) = model {
                    w.model.draw(queue, body * *at);
                }
            }
            // Setting the C4 off, the detonator is in her left hand
            // ([`crate::combat::Combat::detonator_model`]).
            if !player.down
                && player.detonating.is_some()
                && let Some(m) = fight.detonator_model()
                && let Some(w) = self.arsenal.by_model.get(&m)
                && let Some(node) = crate::combat::left_attach(&rig.skeleton)
                && let Some(at) = nodes.get(node)
            {
                w.model.draw(queue, body * *at);
            }
            // What she carries but doesn't hold hangs on her back (not
            // seated: it would go through the seat's back, and the one
            // she holds isn't drawn there either).
            let holding =
                !fight.designator && (player.throwing.is_none() || held.is_some()) && !player.down;
            let slung = if player.seated || player.weapons_away() {
                [None; 2]
            } else {
                fight.slung(holding)
            };
            for (slot, slung) in slung.into_iter().enumerate() {
                let model = match slung {
                    Some(Weapon::Rifle) => self.arsenal.of_gun(&fight.rifle),
                    Some(Weapon::Rpg) => self.arsenal.of_gun(&fight.launcher),
                    Some(Weapon::GrenadeLauncher) => self.arsenal.of_gun(&fight.launcher),
                    None => None,
                };
                if let Some(w) = model
                    && let Some(at) = self.arsenal.on_back(w, body, &nodes, slot)
                {
                    let loaded = slung != Some(Weapon::Rpg) || fight.launcher.clip > 0;
                    w.draw(queue, at, loaded);
                }
            }
        }
        if let Some(p) = &self.puppet
            && p.shown
            && let Some((model, rig)) = &p.body
        {
            let (nodes, skin) = rig.posed();
            queue.place("puppet", 0, &[p.model_matrix()]);
            model.draw_posed(backend, queue, p.model_matrix(), &nodes, &skin)?;
            blobs.push((
                model.hash,
                model.bounds,
                p.model_matrix(),
                PatchUnder::Person,
            ));
            p.drawn.set(p.drawn.get() + 1);
        }
        for n in &self.people.npcs {
            if !n.landed || n.character.position.distance(eye) > npc::DRAW_DISTANCE {
                continue;
            }
            let model = &self.people.kinds[n.kind].model;
            // Each in their own look, the dead too.
            let outfit = Some(&n.outfit[..]).filter(|o| !o.is_empty());
            // The dead lie as their limp bodies fell.
            if let Some(doll) = n.ragdoll
                && let Some(world) = &self.world
                && let Some(nodes) = world.physics.ragdoll_nodes(doll)
            {
                let skin: Vec<Mat4> = nodes
                    .iter()
                    .zip(&n.rig.skeleton.inverse_bind)
                    .map(|(m, ib)| *m * *ib)
                    .collect();
                let first = nodes.first().map_or(Vec3::ZERO, |m| m.w_axis.truncate());
                lines.extend(pulled(
                    "limp person",
                    n.uid,
                    Mat4::IDENTITY,
                    &nodes,
                    (first, 0.0),
                ));
                queue.place("person", n.uid, &nodes);
                // Limp, they have no dark patch (0x82427828, 0x8229B478).
                model.draw_posed_as(backend, queue, Mat4::IDENTITY, &nodes, &skin, outfit)?;
                continue;
            }
            let (nodes, skin) = n.rig.posed();
            let body = n.model_matrix();
            lines.extend(pulled("person", n.uid, body, &nodes, (Vec3::ZERO, 0.0)));
            queue.place("person", n.uid, &[body]);
            // Their face: their own copy of the head's vertices, once an
            // expression has moved it ([`m2_engine::face_expression`]).
            let mut face = None;
            if model.has_blend_shapes() {
                let slot = self.faces.entry(n.uid).or_default();
                slot.1 = self.frame;
                if model.blend_face(backend, &mut slot.0, n.face.weights())? {
                    face = Some(&slot.0);
                }
            }
            model.draw_posed_face(backend, queue, body, &nodes, &skin, outfit, face)?;
            if !n.rides() {
                blobs.push((model.hash, model.bounds, body, PatchUnder::Person));
            }
            // Only what their template hands them.
            if let Some(w) = self.arsenal.in_persons_hand(n)
                && let Some(at) =
                    self.arsenal
                        .in_hand(w, body, &nodes, (n.hand, n.attach), n.rig.two_handed)
            {
                w.model.draw(queue, at);
            }
        }
        if let Some(world) = &self.world {
            let mut boxes = Vec::with_capacity(blobs.len());
            self.dark_patches.clear();
            for (model, bounds, at, under) in blobs {
                let person = matches!(under, PatchUnder::Her | PatchUnder::Person);
                if self.without_patch != Some(under)
                    && let Some(b) = world.blob_box(model, bounds, at, person)
                {
                    boxes.push(b);
                    self.dark_patches.push(under);
                }
            }
            backend.draw_blobs(&boxes)?;
        }
        // Those riding have no dark patch either (0x8229B478).
        let riders = self.riders.iter();
        let riders = riders.chain(self.dying_riders.iter().map(|d| &d.rider));
        for (i, r) in riders.enumerate() {
            let Some(k) = self.people.kinds.get_mut(r.kind) else {
                continue;
            };
            if r.frame.transform_point3(Vec3::ZERO).distance(eye) > npc::DRAW_DISTANCE {
                continue;
            }
            let outfit = Some(&r.outfit[..]).filter(|o| !o.is_empty());
            let (nodes, skin) = r.rig.posed();
            lines.extend(pulled(
                "rider",
                i as u64,
                r.frame,
                &nodes,
                (Vec3::ZERO, 0.0),
            ));
            queue.place("rider", i as u64, &[r.frame]);
            // They come up with the vehicle they ride.
            if r.prop.is_none() {
                k.model.tint[3] = self.spawn_fades.riders(r.vehicle);
            }
            if let Some(drawn) = &mut self.drawn_opacity
                && r.prop.is_none()
                && let Some(d) = drawn.get_mut(&r.vehicle)
            {
                d.1 = Some(k.model.tint[3]);
            }
            k.model
                .draw_posed_as(backend, queue, r.frame, &nodes, &skin, outfit)?;
            k.model.tint[3] = 1.0;
        }
        queue.moved(true);
        for (what, at, velocity) in fight.projectiles() {
            let model = self.arsenal.flying(what);
            if let combat::Flying::Shot(m) = what {
                // Its model's streak along its flight. Its material is a
                // beam's, lit by day too, as a marker's ring is.
                if let Some(w) = self.arsenal.by_model.get_mut(&m) {
                    w.model.beams_lit = true;
                    let turn = Quat::from_rotation_arc(Vec3::Z, velocity.normalize_or(Vec3::Z));
                    let (lo, hi) = w.model.bounds;
                    lines.push(Line {
                        kind: "round model",
                        what: m.into(),
                        from: at + turn * (Vec3::Z * lo.z),
                        to: at + turn * (Vec3::Z * hi.z),
                    });
                    w.model
                        .draw(queue, Mat4::from_rotation_translation(turn, at));
                }
                continue;
            }
            if let Some(w) = model {
                // A rocket's nose (its muzzle marker) along its flight, and
                // a launched round's; a thrown grenade tumbles as it was.
                let turn = Quat::from_rotation_arc(
                    w.muzzle.normalize_or(Vec3::Z),
                    velocity.normalize_or(Vec3::Z),
                );
                let spin = if matches!(what, combat::Flying::Grenade | combat::Flying::Charge(_)) {
                    Quat::IDENTITY
                } else {
                    turn
                };
                w.model
                    .draw(queue, Mat4::from_rotation_translation(spin, at));
            }
        }
        queue.moved(false);
        for &(effect, left, life) in &fight.effects {
            // The game's own effects draw fire and smoke when they loaded.
            let standing_in = matches!(
                effect,
                combat::Effect::Fire { .. } | combat::Effect::Smoke { .. }
            );
            if standing_in && (self.particles.is_some() || self.hide_fx) {
                continue;
            }
            if let combat::Effect::Flash { at, dir, size } = effect {
                lines.push(Line {
                    kind: "muzzle flash",
                    what: 0,
                    from: at,
                    to: at + dir * size,
                });
            }
            self.effects.draw(queue, effect, 1.0 - left / life);
        }
        let hide = self.hide_fx;
        if let Some(p) = self.particles.as_mut().filter(|_| !hide) {
            p.draw(backend, queue, view)?;
        }
        if let Some(d) = self.decal_draw.as_mut() {
            d.draw(backend, queue, &fight.decals)?;
        }
        for m in &self.marker_models {
            let Some(Some((model, nodes))) = self.marker_meshes.get_mut(&m.model) else {
                continue;
            };
            if let Some(line) = self.marker_log.drawn(m) {
                eprintln!("{line}");
            }
            let Some(fade) = m.fade(&view.view) else {
                continue;
            };
            model.tint = m.tint();
            model.tint[3] *= fade;
            if let Some(width) = m.width {
                let half = Vec3::X * (width * 0.5);
                lines.push(Line {
                    kind: "tripwire marker",
                    what: m.model.into(),
                    from: m.world().transform_point3(-half),
                    to: m.world().transform_point3(half),
                });
            }
            // A ring's material is a beam's: lit by day too.
            model.beams_lit = true;
            // Seen through as on the game's frame (#1757).
            model.display_blend = true;
            if !m.moves_nodes() {
                // In its bind pose: nothing of it moves.
                model.draw(queue, m.world());
                continue;
            }
            // Each node moved in model space (a tripwire's ends, a disc's
            // top): its place and its skinning both shift by the move.
            let hashes: Vec<u32> = nodes.iter().map(|n| n.0).collect();
            let moves = m.node_moves(&hashes);
            let skin: Vec<Mat4> = moves.iter().map(|&d| Mat4::from_translation(d)).collect();
            let posed: Vec<Mat4> = nodes
                .iter()
                .zip(&skin)
                .map(|(n, moved)| *moved * n.1)
                .collect();
            model.draw_posed(backend, queue, m.world(), &posed, &skin)?;
        }
        for p in &self.models {
            match &p.rig {
                Some(rig) => {
                    let (nodes, skin) = rig.posed();
                    p.model.draw_posed(backend, queue, p.world, &nodes, &skin)?;
                }
                None => p.model.draw(queue, p.world),
            }
        }
        self.log_lines(&lines, eye);
        self.places = queue.take_places();
        Ok(())
    }

    /// Logs those of `lines` that go from one vehicle to another
    /// ([`crate::vehicle_lines`]).
    fn log_lines(&mut self, lines: &[Line], eye: Vec3) {
        if lines.is_empty() {
            return;
        }
        let physics = self.world.as_ref().map(|w| &w.physics);
        let parked = self.vehicles.iter().filter_map(|v| {
            let at = physics?.vehicle_transform(v.id?)?;
            Some((v.spec.label.clone(), at.w_axis.truncate()))
        });
        let flying = (self.flights.sounding().into_iter())
            .map(|(guid, at, _)| (format!("helicopter {guid:#x}"), at));
        let vehicles: Vec<(String, Vec3)> = parked.chain(flying).collect();
        let now = Instant::now();
        for line in lines {
            if let Some(said) = self.line_log.note(line, &vehicles, eye, now) {
                eprintln!("{said}");
            }
        }
    }

    fn draw_ground(&self, queue: &mut DrawQueue) {
        let (vb, ib, material) = self.ground;
        queue.push(Primitive {
            call: DrawCall {
                material,
                topology: Topology::TriangleList,
                vertex_buffer: vb,
                geometry: Geometry::Indexed {
                    buffer: ib,
                    first: 0,
                    count: 6,
                    base_vertex: 0,
                },
                world: Mat4::IDENTITY,
                skin: None,
                instances: None,
                uv_offset: [0.0; 2],
                tint: [1.0; 4],
                beams_lit: false,
                moved: false,
                surface: m2_render::SurfaceOverride::NONE,
            },
            layer: Layer::WORLD,
            translucent: false,
            sort_origin: Vec3::ZERO,
            user: 0,
        });
    }
}

/// A 2 km square at height 0 with a grid texture.
/// A unit sphere: an octahedron split three times, 512 faces.
fn sphere() -> (Vec<Vec3>, Vec<[u16; 3]>) {
    let mut points = vec![Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z];
    let mut faces: Vec<[u16; 3]> = vec![
        [0, 2, 4],
        [2, 1, 4],
        [1, 3, 4],
        [3, 0, 4],
        [2, 0, 5],
        [1, 2, 5],
        [3, 1, 5],
        [0, 3, 5],
    ];
    for _ in 0..3 {
        let mut middle = std::collections::HashMap::new();
        let mut mid = |a: u16, b: u16, points: &mut Vec<Vec3>| -> u16 {
            *middle.entry((a.min(b), a.max(b))).or_insert_with(|| {
                points.push((points[usize::from(a)] + points[usize::from(b)]).normalize());
                (points.len() - 1) as u16
            })
        };
        faces = faces
            .iter()
            .flat_map(|&[a, b, c]| {
                let (ab, bc, ca) = (
                    mid(a, b, &mut points),
                    mid(b, c, &mut points),
                    mid(c, a, &mut points),
                );
                [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]]
            })
            .collect();
    }
    (points, faces)
}

/// A small sphere and the materials shots, flashes,
/// fire and smoke are drawn with, stretched and scaled per effect.
#[derive(Debug)]
struct Effects {
    mesh: (VertexBufferHandle, IndexBufferHandle),
    /// Indices in the mesh.
    count: u32,
    /// Muzzle flash, fire, smoke, black smoke.
    flash: MaterialId,
    fire: MaterialId,
    smoke: MaterialId,
    soot: MaterialId,
    /// A helicopter's winch cable.
    cable: MaterialId,
}

impl Effects {
    fn new(backend: &mut dyn RenderBackend, materials: &mut MaterialCache) -> anyhow::Result<Self> {
        use VertexFormat::*;
        use VertexSemantic::*;
        let layout = VertexLayout::packed(&[(Position, Float3), (Normal, Float3)])?;
        let (points, faces) = sphere();
        let vertices: Vec<u8> = points
            .iter()
            .flat_map(|p| [p.x, p.y, p.z, p.x, p.y, p.z])
            .flat_map(f32::to_le_bytes)
            .collect();
        let vb = backend.create_vertex_buffer(
            &VertexBufferDesc {
                layout,
                vertex_count: points.len() as u32,
                usage: BufferUsage::Static,
            },
            Some(&vertices),
        )?;
        let indices: Vec<u8> = faces
            .iter()
            .flatten()
            .flat_map(|i| i.to_le_bytes())
            .collect();
        let ib = backend.create_index_buffer(
            &IndexBufferDesc {
                format: IndexFormat::U16,
                index_count: faces.len() as u32 * 3,
                usage: BufferUsage::Static,
            },
            Some(&indices),
        )?;
        let mut define = |color: [f32; 4], lit: bool, blend: BlendMode| {
            materials.define(
                backend,
                &MaterialDesc {
                    color,
                    lit,
                    blend,
                    double_sided: true,
                    // Fire and smoke fade out towards their outline.
                    soft_edge: blend == BlendMode::Translucent,
                    ..MaterialDesc::default()
                },
            )
        };
        Ok(Self {
            mesh: (vb, ib),
            count: faces.len() as u32 * 3,
            flash: define([1.0, 0.6, 0.18, 0.8], false, BlendMode::Translucent)?,
            fire: define([1.0, 0.5, 0.1, 0.85], false, BlendMode::Translucent)?,
            smoke: define([0.35, 0.35, 0.35, 0.4], true, BlendMode::Translucent)?,
            soot: define([0.05, 0.05, 0.05, 0.6], true, BlendMode::Translucent)?,
            cable: define([0.06, 0.06, 0.06, 1.0], true, BlendMode::Opaque)?,
        })
    }

    /// Queues a winch cable from `from` to `to`.
    fn cable(&self, queue: &mut DrawQueue, from: Vec3, to: Vec3) {
        let along = to - from;
        let len = along.length();
        if len < 0.01 {
            return;
        }
        let turn = Quat::from_rotation_arc(Vec3::Z, along / len);
        let world = Mat4::from_scale_rotation_translation(
            Vec3::new(0.03, 0.03, len * 0.5),
            turn,
            (from + to) * 0.5,
        );
        self.push(queue, world, self.cable, false);
    }

    /// Queues `effect`, `age` of the way (0 to 1) through its life.
    fn draw(&self, queue: &mut DrawQueue, effect: Effect, age: f32) {
        if let Effect::Flash { at, dir, size } = effect {
            // A narrow plume out along the barrel and a small glow at the
            // muzzle, both soft-edged, shrinking as they go.
            let dir = dir.normalize_or(Vec3::Z);
            let turn = Quat::from_rotation_arc(Vec3::Z, dir);
            let fade = 1.0 - 0.5 * age;
            let reach = size * fade;
            let plume = Mat4::from_scale_rotation_translation(
                Vec3::new(reach * 0.16, reach * 0.16, reach * 0.5),
                turn,
                at + dir * (reach * 0.5),
            );
            let glow = Mat4::from_scale_rotation_translation(
                Vec3::splat(reach * 0.14),
                turn,
                at + dir * (reach * 0.08),
            );
            self.push(queue, plume, self.flash, true);
            self.push(queue, glow, self.flash, true);
            return;
        }
        let (world, material, translucent) = match effect {
            Effect::Flash { .. } => return,
            Effect::Fire { at, size } => (
                Mat4::from_scale_rotation_translation(
                    Vec3::splat(size * (0.4 + age)),
                    Quat::IDENTITY,
                    at,
                ),
                self.fire,
                true,
            ),
            Effect::Smoke { at, size } => (
                Mat4::from_scale_rotation_translation(
                    Vec3::splat(size * (0.5 + age)),
                    Quat::IDENTITY,
                    at + Vec3::Y * (age * size * 1.5),
                ),
                self.smoke,
                true,
            ),
        };
        // Smoke as nested shells, fainter outwards, for a softer edge.
        let shells: &[f32] = if material == self.smoke || material == self.soot {
            &[0.55, 0.8, 1.0]
        } else {
            &[1.0]
        };
        for &shell in shells {
            self.push(
                queue,
                world * Mat4::from_scale(Vec3::splat(shell)),
                material,
                translucent,
            );
        }
    }

    /// Queues the sphere at `world` in `material`.
    fn push(&self, queue: &mut DrawQueue, world: Mat4, material: MaterialId, translucent: bool) {
        let (vb, ib) = self.mesh;
        queue.push(Primitive {
            call: DrawCall {
                material,
                topology: Topology::TriangleList,
                vertex_buffer: vb,
                geometry: Geometry::Indexed {
                    buffer: ib,
                    first: 0,
                    count: self.count,
                    base_vertex: 0,
                },
                world,
                skin: None,
                instances: None,
                uv_offset: [0.0; 2],
                tint: [1.0; 4],
                beams_lit: false,
                moved: false,
                surface: m2_render::SurfaceOverride::NONE,
            },
            layer: Layer::WORLD,
            translucent,
            sort_origin: world.transform_point3(Vec3::ZERO),
            user: 0,
        });
    }
}

fn ground(
    backend: &mut dyn RenderBackend,
    materials: &mut MaterialCache,
) -> anyhow::Result<(VertexBufferHandle, IndexBufferHandle, MaterialId)> {
    use VertexFormat::*;
    use VertexSemantic::*;
    let layout =
        VertexLayout::packed(&[(Position, Float3), (Normal, Float3), (TexCoord(0), Float2)])?;
    let (h, t) = (GROUND_HALF, GROUND_HALF / GRID_TILE);
    let corners = [
        (-h, h, 0.0, 0.0),
        (h, h, t, 0.0),
        (h, -h, t, t),
        (-h, -h, 0.0, t),
    ];
    let vertices: Vec<u8> = corners
        .iter()
        .flat_map(|&(x, z, u, v)| [x, 0.0, z, 0.0, 1.0, 0.0, u, v])
        .flat_map(f32::to_le_bytes)
        .collect();
    let vb = backend.create_vertex_buffer(
        &VertexBufferDesc {
            layout,
            vertex_count: 4,
            usage: BufferUsage::Static,
        },
        Some(&vertices),
    )?;
    // Clockwise seen from above.
    let indices: Vec<u8> = [0u16, 1, 2, 0, 2, 3]
        .iter()
        .flat_map(|i| i.to_le_bytes())
        .collect();
    let ib = backend.create_index_buffer(
        &IndexBufferDesc {
            format: IndexFormat::U16,
            index_count: 6,
            usage: BufferUsage::Static,
        },
        Some(&indices),
    )?;
    const SIZE: u32 = 128;
    let texels: Vec<u8> = (0..SIZE * SIZE)
        .flat_map(|i| {
            let (x, y) = (i % SIZE, i / SIZE);
            let line = x < 2 || y < 2;
            if line {
                [90, 96, 90, 255]
            } else {
                [150, 160, 140, 255]
            }
        })
        .collect();
    let mips = generate_mips(SIZE, SIZE, &texels);
    let mips: Vec<&[u8]> = mips.iter().map(Vec::as_slice).collect();
    let texture = backend.create_texture(
        &TextureDesc {
            width: SIZE,
            height: SIZE,
            format: TextureFormat::Rgba8Srgb,
        },
        &mips,
    )?;
    let material = materials.define(
        backend,
        &MaterialDesc {
            texture: Some(texture),
            ..MaterialDesc::default()
        },
    )?;
    Ok((vb, ib, material))
}

/// The clips a rifle is held by at `gait` and `carry`: one played whole
/// (held in both hands), and one over the upper body (the aim's arms).
/// Neither: the gait's own clip played whole, which holds it in both
/// hands, nothing over it ([`Rig::hold_rifle`]). `full_sprint` is the 360's sprint's
/// clip, where the rig has its own (`gait` comes as [`Gait::Sprint`]
/// where it has not).
/// Unaimed and walking backwards (`back`), the upright node's backward
/// gait for `gait`, if the rig has it.
fn backward_clip(clips: &npc::FightClips, gait: Gait, back: bool, carry: Carry) -> Option<usize> {
    if carry == Carry::Aim || !back || gait == Gait::Idle {
        return None;
    }
    clips.aim_gaits[npc::FightClips::aim_gait_index(gait, true)]
}

/// A soldier's aim movement clip for aim gait `index`
/// ([`npc::FightClips::aim_gait_index`]): crouched (with the crouched
/// sweeps), the crouched stance's where he has it, else the upright one.
fn aim_legs_clip(clips: &npc::FightClips, index: usize, crouched: bool) -> Option<usize> {
    clips.crouch_gaits[index]
        .filter(|_| crouched)
        .or(clips.aim_gaits[index])
}

fn rifle_clips(
    gait: Gait,
    carry: Carry,
    clips: &npc::FightClips,
    full_sprint: Option<usize>,
) -> (Option<usize>, Option<usize>) {
    match (gait, carry) {
        (Gait::Idle, Carry::Aim) => (clips.aim, None),
        (_, Carry::Aim) => (None, clips.aim),
        (Gait::Run, _) => (clips.run_low, None),
        // The 360's sprint with a clip of its own (the on-foot table's
        // `Upright_Sprint_Forward` for what she holds) is made with the
        // rifle in both hands: played whole, held in both, not with the
        // standing arm laid over it, which left her front hand under the
        // rifle (playtest 11-12, Chris).
        (Gait::FullSprint, _) => (full_sprint, None),
        _ => (None, None),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    /// The scene draws an emplaced gun's weapon on its mount with nobody at
    /// it, as it draws a vehicle's (PmcCon031, playtest of 2026-12-24).
    #[test]
    fn an_emplaced_guns_weapon_is_drawn_on_its_mount() {
        use m2_engine::weapons::{Armament, Mount};
        use m2_math::glam::{Mat4, Vec3};
        use m2_render::{DrawQueue, RenderBackend};
        const GUN: u32 = 0x8000_0010;
        const MODEL: u32 = 0xbb03;
        let mut index = m2_engine::world::WorldIndex::default();
        let mut weapon = crate::combat::tests::gun(7, 100, false);
        weapon.model = Some(MODEL);
        index.template_db.arms.weapons.insert(7, weapon);
        let mount = Mount {
            link: 1,
            weapon: 7,
            hardpoint: 3,
        };
        let arm = Armament {
            mounts: vec![mount],
            ..Armament::default()
        };
        index.template_db.arms.armaments.insert(GUN, arm);
        let mut world = m2_engine::World::by_hand(index).unwrap();
        let mut backend = m2_render::RecordingBackend::new();
        let mut scene = super::Scene::new(&mut backend).unwrap();
        let (at, up) = (Vec3::new(0.0, 50.0, 0.0), Mat4::from_translation(Vec3::Y));
        scene
            .props
            .show_mount_for_test(&mut world.physics, 1, at, GUN, (3, up));
        scene.world = Some(world);
        let mut cpu = m2_engine::osprey::model();
        cpu.pieces.truncate(1);
        cpu.pieces[0].node = None;
        let mut materials = m2_engine::MaterialCache::new();
        let gpu = m2_engine::GpuModel::upload(&mut backend, &mut materials, &cpu).unwrap();
        scene
            .arsenal
            .add_model(MODEL, gpu, (Vec3::ZERO, None), None);
        let eye = at + Vec3::new(0.0, 1.0, 10.0);
        let view = m2_render::View {
            view: Mat4::look_at_rh(eye, at + Vec3::Y, Vec3::Y),
            projection: Mat4::perspective_rh(1.0, 1.0, 0.1, 1000.0),
            near: 0.1,
            far: 1000.0,
            ..m2_render::View::default()
        };
        let mut drawn = |scene: &mut super::Scene| {
            let mut queue = DrawQueue::new();
            backend.take_commands();
            backend.begin_frame(&view).unwrap();
            let fight = crate::combat::Combat::default();
            scene.draw(&mut backend, &mut queue, &view, &fight).unwrap();
            queue.flush(&view, &mut backend).unwrap();
            backend.end_frame().unwrap();
            let want = Mat4::from_translation(at) * up;
            backend
                .draws()
                .filter(|d| d.world.abs_diff_eq(want, 1e-4))
                .count()
        };
        assert!(drawn(&mut scene) > 0, "its weapon on its mount");
        scene.arsenal.by_model.clear();
        assert_eq!(drawn(&mut scene), 0, "that was the weapon's model");
    }

    /// A vehicle of `Distance` 250 (wakes within 300 m) and default
    /// quality distances, 4 m across: asleep it asks for nothing; awake far
    /// off, level 3; nearer, levels 2, 1 and 0; going away it keeps the
    /// finer level 7 m past each edge (0x8285B030).
    #[test]
    fn a_vehicle_asks_for_its_bands_level() {
        let q = m2_engine::population::QualityDistances::default();
        let at = |old, d| super::vehicle_band(old, true, d, d, 250.0, 2.0, q);
        assert_eq!(
            super::vehicle_band(2, false, 400.0, 400.0, 250.0, 2.0, q),
            (0, None)
        );
        assert_eq!(at(0, 290.0), (1, Some(3)));
        assert_eq!(at(1, 150.0), (2, Some(2)));
        assert_eq!(at(2, 50.0), (3, Some(1)));
        assert_eq!(at(3, 10.0), (4, Some(0)));
        assert_eq!(at(4, 28.0), (4, Some(0)));
        assert_eq!(at(4, 30.0), (3, Some(1)));
        // Inside the wake margin (300 to 307 m) and awake: band 1, level 3.
        assert_eq!(at(3, 304.0), (1, Some(3)));
    }

    // A rig rebound to another skeleton keeps its standing clips by their
    // new places in its smaller set, and drops one that didn't bind: never
    // the old set's index (#1271's crash: clip 831 of 39).
    #[test]
    fn a_rebound_rig_renumbers_its_standing_clips() {
        let moved: std::collections::HashMap<usize, usize> =
            [(4, 0), (831, 12), (900, 38)].into_iter().collect();
        assert_eq!(
            super::rebound_standing([Some(831), Some(5)], &moved),
            [Some(12), None]
        );
        assert_eq!(
            super::rebound_standing([None, Some(900)], &moved),
            [None, Some(38)]
        );
        assert_eq!(super::rebound_standing([None, None], &moved), [None, None]);
    }

    /// A vehicle the traffic drives runs its engine though its template
    /// lists no crew (the pirates' `Mark (PR)`); one left standing without
    /// a driver, or wrecked, does not.
    #[test]
    fn a_driven_vehicle_without_a_crew_runs_its_engine() {
        let mut v = parked(Some(1), None);
        v.crew.clear();
        assert!(!v.engine_on(false));
        assert!(v.engine_on(true));
        v.wrecked = true;
        assert!(!v.engine_on(true));
        let crewed = parked(Some(1), None);
        assert!(crewed.engine_on(false));
    }

    /// The message that hurts [`car_in_parts`]' parts.
    pub(crate) const HURT: u32 = 0x11;

    /// Gives `v` two parts: a rear quarter (node 1; its panel 2 holds the
    /// lamp 3), which [`HURT`] dents, and a door (its bone 4, as the 360's
    /// models have it; its panel 5), which it takes off. Node `n` is named
    /// `100 + n`.
    pub(crate) fn car_in_parts(v: &mut super::ParkedVehicle) {
        use m2_assets::model::{Node, PartMachine, PartStates, STATE_INTACT, StateActs};
        use m2_engine::vehicle_damage::{DamageModel, PartDamage};
        let parents = [None, Some(0), Some(1), Some(2), Some(0), Some(4)];
        let nodes: Vec<Node> = (100..)
            .zip(parents)
            .map(|(name_hash, parent)| Node {
                name_hash,
                parent,
                ..Default::default()
            })
            .collect();
        let part = |node: u16, hurt: Vec<(u16, bool)>| PartMachine {
            node: Some(node),
            states: vec![(STATE_INTACT, vec![(node + 1, true)]), (0x22, hurt)],
            starts: [None; 2],
            acts: vec![
                StateActs {
                    on: vec![(HURT, 0x22)],
                    ..StateActs::default()
                },
                StateActs::default(),
            ],
        };
        let model = DamageModel {
            states: PartStates {
                switchable: vec![2, 5],
                machines: vec![part(1, vec![(2, true)]), part(4, Vec::new())],
                ..PartStates::default()
            },
            rest: vec![m2_math::glam::Mat4::IDENTITY; nodes.len()],
            nodes,
            boxes: vec![None; 2],
        };
        v.spec.node_names = (100..106).collect();
        v.spec.node_parents = parents.to_vec();
        v.parts = Some(PartDamage::new(&model, &Default::default()));
        v.spec.damage = Some(std::sync::Arc::new(model));
    }

    /// Drawn, a car whose rear quarter is dented has that quarter's lamp
    /// told broken to its model, which keeps it dark however it brakes.
    #[test]
    fn a_dented_cars_lamp_is_broken_as_it_is_drawn() {
        let mut backend = m2_render::NullBackend::new();
        let mut scene = super::Scene::new(&mut backend).unwrap();
        scene.world = Some(m2_engine::World::by_hand(Default::default()).unwrap());
        let mut cpu = m2_engine::osprey::model();
        cpu.lamp_nodes = [vec![3], Vec::new(), Vec::new()];
        let mut car = parked(None, None);
        car_in_parts(&mut car);
        let mut materials = m2_engine::MaterialCache::new();
        car.model = m2_engine::GpuModel::upload(&mut backend, &mut materials, &cpu).unwrap();
        scene.vehicles.push(car);
        let mut broken = |scene: &mut super::Scene| {
            let (mut queue, view) = (m2_render::DrawQueue::new(), m2_render::View::default());
            let fight = crate::combat::Combat::default();
            scene.draw(&mut backend, &mut queue, &view, &fight).unwrap();
            scene.vehicles[0].model.broken_lamps.clone()
        };
        assert!(broken(&mut scene).is_empty(), "whole");
        let v = &mut scene.vehicles[0];
        let model = v.spec.damage.clone().unwrap();
        v.parts.as_mut().unwrap().send(&model, 0, HURT);
        assert_eq!(broken(&mut scene), [3]);
    }

    pub(crate) fn parked(spot: Option<u32>, guid: Option<u32>) -> super::ParkedVehicle {
        super::ParkedVehicle {
            spec: crate::npc::tests::tank(m2_engine::tuning::VehicleTuning::default()),
            model: crate::npc::tests::empty_model(),
            id: None,
            wrecked: false,
            guid,
            spot: spot.map(|e| (e, m2_math::glam::Vec3::ZERO, 0.0)),
            crew: vec![("Driver".to_owned(), "Soldier".to_owned())],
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

    // One vehicle per entity, whichever comes first (q766: B, C and E's
    // cars each loaded twice, the layers' and the scripts', and shoved
    // apart). The 360's layer loader makes each entity once (0x823E6AB8 ->
    // 0x82408C30); the scripts' object is that one.
    #[test]
    fn the_scripts_and_the_layers_share_one_vehicle_per_entity() {
        use super::{ScriptsFind, layers_may_build, scripts_find};
        let van = 0x12_b8fc;
        // The layers' first, placed (or loaded): the scripts take it over.
        let vehicles = vec![parked(Some(0x99), None), parked(Some(van), None)];
        assert_eq!(
            scripts_find(&vehicles, |_| true, van),
            ScriptsFind::Layers(1)
        );
        // The layers' asked for and still loading: theirs as it loads.
        let loading = vec![parked(Some(0x99), None)];
        assert_eq!(
            scripts_find(&loading, |e| e == van, van),
            ScriptsFind::LayersLoading
        );
        // Not the layers' at all: the scripts load their own ...
        assert_eq!(scripts_find(&loading, |_| false, van), ScriptsFind::Nothing);
        // ... and the layers don't build it after them.
        let owned: std::collections::HashSet<u32> = [van].into();
        assert!(!layers_may_build(&owned, van));
        assert!(layers_may_build(&owned, 0x99));
    }

    // Taken over, the layers' vehicle is the scripts' as their own would
    // be: their guid, their crew where they seat one, a ruin's wreck before
    // it is placed; where it stands stays.
    #[test]
    fn a_taken_over_vehicle_carries_what_the_scripts_set() {
        let van = 0x12_b8fc;
        let mut v = parked(Some(van), None);
        let crew = vec![("Gunner".to_owned(), "Mercenary".to_owned())];
        v.take_for_scripts(van, Some(&crew), false);
        assert_eq!(v.guid, Some(van));
        assert_eq!(v.crew, crew);
        assert_eq!(v.spot.map(|s| s.0), Some(van));
        assert!(!v.wrecked);
        // No crew of the scripts': its own stays.
        let mut w = parked(Some(van), None);
        w.take_for_scripts(van, Some(&Vec::new()), true);
        assert_eq!(w.crew.len(), 1);
        assert!(w.wrecked && w.debris_thrown);
    }

    /// The 360's sprint with its own clip plays it whole, the rifle in
    /// both hands; the walk and the alpha's sprint (the 360's run) play
    /// their own gait clips with nothing over them, the jog its low
    /// two-handed run, and aiming the aim's arms.
    /// Unaimed, going backwards plays the backward gait; forwards, standing
    /// or aiming, not.
    #[test]
    fn unaimed_backwards_plays_the_backward_gait() {
        let clips = npc::FightClips {
            aim_gaits: [
                Some(1),
                Some(2),
                Some(3),
                Some(4),
                Some(5),
                Some(6),
                Some(7),
            ],
            ..Default::default()
        };
        assert_eq!(
            backward_clip(&clips, Gait::Walk, true, Carry::Ready),
            Some(5)
        );
        assert_eq!(backward_clip(&clips, Gait::Run, true, Carry::Low), Some(6));
        assert_eq!(backward_clip(&clips, Gait::Walk, false, Carry::Ready), None);
        assert_eq!(backward_clip(&clips, Gait::Idle, true, Carry::Ready), None);
        assert_eq!(backward_clip(&clips, Gait::Walk, true, Carry::Aim), None);
    }

    /// Fighting crouched a soldier's legs play the crouched stance's aim
    /// movement; standing, or without the crouched clip, the upright one.
    #[test]
    fn a_crouched_soldier_aims_with_the_crouched_gaits() {
        let clips = npc::FightClips {
            aim_gaits: [Some(1), Some(2), Some(3), Some(4), None, None, None],
            crouch_gaits: [Some(11), Some(12), None, None, None, None, None],
            ..Default::default()
        };
        assert_eq!(aim_legs_clip(&clips, 0, true), Some(11));
        assert_eq!(aim_legs_clip(&clips, 1, true), Some(12));
        assert_eq!(aim_legs_clip(&clips, 2, true), Some(3));
        assert_eq!(aim_legs_clip(&clips, 0, false), Some(1));
        // The clip hashes are their handles' generic rifle rows: seven
        // distinct clips, none of them an upright one.
        let mut all = npc::FightClips::CROUCH_GAITS.to_vec();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), 7);
        assert!(all.iter().all(|h| !npc::FightClips::AIM_GAITS.contains(h)));
    }

    #[test]
    fn the_sprint_holds_the_rifle_in_both_hands() {
        let clips = npc::FightClips {
            aim: Some(1),
            run_low: Some(2),
            ..Default::default()
        };
        let own = Some(7);
        assert_eq!(
            rifle_clips(Gait::FullSprint, Carry::Low, &clips, own),
            (own, None)
        );
        assert_eq!(
            rifle_clips(Gait::FullSprint, Carry::Aim, &clips, own),
            (None, Some(1))
        );
        assert_eq!(
            rifle_clips(Gait::Run, Carry::Low, &clips, own),
            (Some(2), None)
        );
        assert_eq!(
            rifle_clips(Gait::Walk, Carry::Low, &clips, own),
            (None, None)
        );
        assert_eq!(
            rifle_clips(Gait::Sprint, Carry::Low, &clips, own),
            (None, None)
        );
        assert_eq!(
            rifle_clips(Gait::Idle, Carry::Aim, &clips, own),
            (Some(1), None)
        );
    }

    use super::*;

    #[test]
    fn an_aim_over_moving_legs_is_laid_by_the_partitions_weights() {
        use m2_engine::anim::Local;
        let at = |x: f32| Local {
            translation: Vec3::new(x, 0.0, 0.0),
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        };
        let skeleton = Skeleton {
            name_hashes: vec![1, 2, 3],
            parents: vec![None, Some(0), Some(1)],
            rest: vec![at(9.0), at(9.0), at(9.0)],
            inverse_bind: vec![Mat4::IDENTITY; 3],
        };
        let legs = Pose(vec![at(0.0), at(0.0), at(0.0)]);
        let aimed = Pose(vec![at(2.0), at(2.0), at(2.0)]);
        // Bone 0 the legs' alone, bone 1 in both, bone 2 in neither.
        let layers = m2_engine::partition::Layering {
            action: vec![0.0, 1.0, 0.0].into(),
            locomotion: vec![1.0, 1.0, 0.0].into(),
        };
        let mask: Vec<bool> = vec![false, true, true];
        let mut pose = legs.clone();
        lay_aim(
            &mut pose,
            aimed.clone(),
            Some((Some(&layers), Some(&mask))),
            &skeleton,
        );
        let x: Vec<f32> = pose.0.iter().map(|l| l.translation.x).collect();
        assert_eq!(x, [0.0, 1.0, 9.0]);
        // No partitions on the skeleton: the hard split at the waist.
        let mut pose = legs.clone();
        lay_aim(
            &mut pose,
            aimed.clone(),
            Some((None, Some(&mask))),
            &skeleton,
        );
        let x: Vec<f32> = pose.0.iter().map(|l| l.translation.x).collect();
        assert_eq!(x, [0.0, 2.0, 2.0]);
        // Standing: the aim whole.
        let mut pose = legs;
        lay_aim(&mut pose, aimed, None, &skeleton);
        assert!(pose.0.iter().all(|l| l.translation.x == 2.0));
    }
    use m2_render::NullBackend;

    #[test]
    fn a_thrown_off_part_flies_out_and_lies_where_it_lands() {
        let mut l = LoosePart {
            from: Mat4::IDENTITY,
            centre: Vec3::new(1.0, 1.0, 0.0),
            offset: Vec3::ZERO,
            velocity: Vec3::new(LOOSE_OUT, LOOSE_UP, 0.0),
            axis: Vec3::Y,
            angle: 0.0,
            spin: LOOSE_SPIN,
            ground: 0.2,
            hidden: Vec::new(),
            age: 0.0,
        };
        // Up first, then down.
        l.step(0.1);
        assert!(l.offset.y > 0.0 && l.offset.x > 0.0);
        for _ in 0..100 {
            l.step(0.1);
        }
        // At rest with its middle on the ground, out from where it was.
        assert_eq!(l.velocity, Vec3::ZERO);
        assert!((l.centre.y + l.offset.y - 0.2).abs() < 1e-5);
        let resting = l.offset;
        l.step(0.1);
        assert_eq!(l.offset, resting);
        // Its pieces go with it: its middle is where it flew to.
        let at = l.world().transform_point3(l.centre);
        assert!(at.distance(l.centre + l.offset) < 1e-4);
    }

    /// Taking aim, walking aimed, standing again and letting go: her arm
    /// goes on from where it was drawn each time, at the 360's fades.
    #[test]
    fn the_aim_fades_in_and_out_and_between_standing_and_moving() {
        use m2_assets::{Transform, animation::Clip};
        // The root and a bone of the aim's (her spine).
        let local = m2_engine::anim::Local {
            translation: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        };
        let spine = m2_engine::aim_sweep::UPPER_BODY[0];
        let skeleton = m2_engine::Skeleton {
            name_hashes: vec![10, spine],
            parents: vec![None, Some(0)],
            rest: vec![local; 2],
            inverse_bind: vec![Mat4::IDENTITY; 2],
        };
        // Held still with the spine turned: loose, aimed, aimed walking.
        let clip = |(i, by): (usize, &f32)| {
            let mut t = Transform::default();
            (t.rotation.x, t.rotation.w) = (by * 0.5).sin_cos();
            let c = Clip::from_frames(1.0, vec![spine], &[vec![t], vec![t]]);
            BoundClip::bind(i as u32, c, &skeleton).expect("binds")
        };
        let clips: Vec<BoundClip> = [0.0, 1.2, -0.6].iter().enumerate().map(clip).collect();
        let mut rig = crate::npc::tests::rig();
        rig.skeleton = Arc::new(skeleton);
        rig.clips = Arc::new(clips);
        rig.set_sweeps(Some(Sweeps {
            aim: [[1; 3], [2; 3]],
            fire: None,
        }));
        rig.animator.play(0);
        let dt = 1.0 / 60.0;
        let step = |rig: &mut Rig| {
            rig.advance(dt);
            let (nodes, _) = rig.posed();
            let q = nodes[1].to_scale_rotation_translation().1;
            2.0 * q.x.atan2(q.w)
        };
        let mut last = step(&mut rig);
        assert_eq!(last, 0.0);
        let walk = Some((
            0,
            Arc::new(m2_engine::partition::Layering::from_mask(&[false, true])),
        ));
        // (aiming, walking, for how many steps, where the spine ends)
        for (aims, walks, steps, end) in [
            (true, false, 13, 1.2),
            (true, true, 19, -0.6),
            (true, false, 19, 1.2),
            (false, false, 13, 0.0),
            // Let go half way in.
            (true, false, 6, 0.6),
            (false, false, 13, 0.0),
        ] {
            (rig.aim, rig.two_handed) = (aims.then_some(Vec3::Z), aims);
            rig.animator.set_upper(walk.clone().filter(|_| walks));
            for _ in 0..steps {
                let now = step(&mut rig);
                assert!((now - last).abs() < 0.125, "{last} to {now}");
                last = now;
            }
            assert!((last - end).abs() < 0.02, "{last}, not {end}");
        }
        // Someone first posed aiming is aimed at once.
        let mut new = crate::npc::tests::rig();
        (new.skeleton, new.clips) = (rig.skeleton.clone(), rig.clips.clone());
        new.set_sweeps(rig.sweep_clips());
        new.animator.play(0);
        (new.aim, new.two_handed) = (Some(Vec3::Z), true);
        assert!((step(&mut new) - 1.2).abs() < 1e-3);
    }

    #[test]
    fn a_heros_aim_clip_finds_the_hands_again_and_stays_the_heros() {
        let mut rig = crate::npc::tests::rig();
        let _ = rig.hands.set(Some((1, 2)));
        rig.set_aim_clip(Some(0));
        assert_eq!(rig.aim_clip, Some(0));
        assert!(rig.hands.get().is_none(), "the old aim's hands are kept");
        // The people's rigs aim with the clip by name, not the hero's.
        let _ = rig.hands.set(Some((1, 2)));
        let people = rig.shared();
        assert_eq!(people.aim_clip, None);
        assert!(people.hands.get().is_none());
    }

    #[test]
    fn ground_draws_through_the_null_backend() {
        let mut backend = NullBackend::new();
        let mut scene = Scene::new(&mut backend).unwrap();
        let mut queue = DrawQueue::new();
        let view = m2_render::View::default();
        backend.begin_frame(&view).unwrap();
        scene
            .draw(
                &mut backend,
                &mut queue,
                &view,
                &crate::combat::Combat::default(),
            )
            .unwrap();
        queue.assign_keys(&view);
        queue.sort().unwrap();
        assert_eq!(queue.submit(&mut backend).unwrap().draws, 1);
        backend.end_frame().unwrap();
        assert_eq!(backend.live_buffers().texture, 1);
    }

    /// The Valiant's `Chunk_ae` record (2 to 4, 15 to 30 m/s, 5 to 20 s)
    /// and its fuel can, which has no model.
    fn valiant_debris() -> Vec<m2_engine::vehicle_damage::Debris> {
        use m2_engine::vehicle_damage::Debris;
        vec![
            Debris {
                template: 0x8000_6396,
                model: Some(0x5d2e_359b),
                hardpoint: None,
                count: (2, 4),
                speed: (15.0, 30.0),
                lasts: (5.0, 20.0),
                when: 3,
            },
            Debris {
                template: 0x8000_8608,
                model: None,
                hardpoint: None,
                count: (1, 1),
                speed: (0.1, 0.15),
                lasts: (0.0, 0.2),
                when: 3,
            },
        ]
    }

    #[test]
    fn a_wreck_throws_its_records_chunks_within_their_ranges() {
        let bounds = (Vec3::new(-1.0, 0.0, -2.5), Vec3::new(1.0, 1.5, 2.5));
        let body = Mat4::from_translation(Vec3::new(10.0, 2.0, 0.0));
        let mut counts = HashSet::new();
        for seed in 0..64 {
            let chunks = throw_chunks(&valiant_debris(), body, bounds, seed);
            assert!((2..=4).contains(&chunks.len()), "{}", chunks.len());
            counts.insert(chunks.len());
            for c in &chunks {
                assert_eq!(c.model, 0x5d2e_359b);
                assert_eq!(c.at, Vec3::new(10.0, 2.75, 0.0));
                let speed = c.velocity.length();
                assert!((15.0..=30.0).contains(&speed), "{speed}");
                assert!(c.velocity.y > 0.0);
                assert!((5.0..=20.0).contains(&c.lasts));
            }
        }
        // Every count the record allows comes up.
        assert_eq!(counts.len(), 3);
        // The same seed throws the same.
        assert_eq!(
            throw_chunks(&valiant_debris(), body, bounds, 7),
            throw_chunks(&valiant_debris(), body, bounds, 7)
        );
    }

    #[test]
    fn a_wreck_leaves_its_fuel_can_low_on_the_side_facing_her() {
        // The beta threw no fuel can at all: `throw_chunks` still skips it
        // (no chunk model); what dies leaves it as a pickup instead.
        let fuel = 0x8000_8608;
        let bounds = (Vec3::new(-1.0, 0.0, -2.5), Vec3::new(1.0, 1.5, 2.5));
        let body =
            Mat4::from_rotation_translation(Quat::from_rotation_y(0.7), Vec3::new(10.0, 2.0, 0.0));
        let viewer = Vec3::new(30.0, 2.0, 5.0);
        let local_viewer = body.inverse().transform_point3(viewer) - Vec3::new(0.0, 0.75, 0.0);
        for seed in 0..64 {
            assert!(
                throw_chunks(&valiant_debris(), body, bounds, seed)
                    .iter()
                    .all(|c| c.model != 0)
            );
            let left = death_pickups(&valiant_debris(), body, bounds, Some(viewer), seed, |t| {
                t == fuel
            });
            let [(template, at)] = left[..] else {
                panic!("one can, not {left:?}");
            };
            assert_eq!(template, fuel);
            let local = body.inverse().transform_point3(at) - Vec3::new(0.0, 0.75, 0.0);
            // On the box, its lower half.
            let on = (local.x.abs() - 1.0).abs() < 1e-4
                || (local.y.abs() - 0.75).abs() < 1e-4
                || (local.z.abs() - 2.5).abs() < 1e-4;
            assert!(on && local.y <= 0.0, "{local}");
            assert!(local.x.abs() <= 1.0 + 1e-4 && local.z.abs() <= 2.5 + 1e-4);
            // Within 100 degrees of her heading.
            let yaw = |v: Vec3| v.x.atan2(v.z);
            let turn = (yaw(local) - yaw(local_viewer) + std::f32::consts::PI)
                .rem_euclid(std::f32::consts::TAU)
                - std::f32::consts::PI;
            assert!(turn.abs() <= 100f32.to_radians() + 1e-4, "{turn}");
        }
    }

    #[test]
    fn only_death_records_naming_a_pickup_leave_one_min_plus_rand_of_the_rest() {
        use m2_engine::vehicle_damage::Debris;
        let record = |template, count, when| Debris {
            template,
            model: None,
            hardpoint: None,
            count,
            speed: (0.1, 0.15),
            lasts: (0.0, 0.2),
            when,
        };
        let bounds = (Vec3::splat(-1.0), Vec3::splat(1.0));
        let is_pickup = |t| t == 1;
        // A part's record (`Type` 0 to 2) and a chunk that isn't a pickup
        // leave nothing.
        for when in 0..3 {
            assert!(
                death_pickups(
                    &[record(1, (1, 1), when)],
                    Mat4::IDENTITY,
                    bounds,
                    None,
                    3,
                    is_pickup
                )
                .is_empty()
            );
        }
        assert!(
            death_pickups(
                &[record(2, (1, 1), 3)],
                Mat4::IDENTITY,
                bounds,
                None,
                3,
                is_pickup
            )
            .is_empty()
        );
        // 2 to 4: 2 or 3, never the most (the 360's `Min + rand(Max - Min)`).
        let counts: HashSet<usize> = (0..64)
            .map(|seed| {
                death_pickups(
                    &[record(1, (2, 4), 3)],
                    Mat4::IDENTITY,
                    bounds,
                    None,
                    seed,
                    is_pickup,
                )
                .len()
            })
            .collect();
        assert_eq!(counts, HashSet::from([2, 3]));
    }

    #[test]
    fn a_chunk_falls_to_the_ground_and_lies_there() {
        let mut c = Chunk {
            model: 1,
            at: Vec3::new(0.0, 5.0, 0.0),
            velocity: Vec3::new(4.0, 6.0, 0.0),
            axis: Vec3::Y,
            angle: 0.0,
            spin: 5.0,
            age: 0.0,
            lasts: 10.0,
        };
        // Flat ground at y 0.
        let ground = |at: Vec3, reach: f32| (at.y <= reach).then_some(at.y);
        for _ in 0..300 {
            c.step(1.0 / 60.0, ground);
        }
        assert_eq!(c.velocity, Vec3::ZERO);
        assert!(c.at.y.abs() < 1e-4, "{}", c.at.y);
        assert!(c.at.x > 4.0);
        let lying = c;
        c.step(1.0, ground);
        assert_eq!(c.at, lying.at);
        assert!((c.age - 6.0).abs() < 1e-3);
    }
    /// The game's dark patches (0x821C4A08): one under each vehicle, its
    /// own record's and as large as its record says of its bounds, and one
    /// under each person on foot; none under who rides, sits in a seat
    /// their spawner gave them (a hull's, a gun's) or lies limp
    /// (0x8229B478).
    #[test]
    fn a_dark_patch_lies_under_who_stands_and_every_vehicle_but_no_rider() {
        use m2_engine::blob_shadow::BlobShadow;
        use m2_render::{Command, RecordingBackend, TextureDesc, TextureFormat};
        let mut backend = RecordingBackend::new();
        let desc = TextureDesc {
            width: 1,
            height: 1,
            format: TextureFormat::Rgba8Unorm,
        };
        let maps = [1, 2].map(|_| backend.create_texture(&desc, &[&[0; 4]]).unwrap());
        let blob = |texture, relative| BlobShadow {
            texture,
            translation: Vec3::ZERO,
            scale: Vec3::new(1.5, 1.0, 1.25),
            relative,
            darkness: 0.85,
        };
        let mut index = m2_engine::WorldIndex::default();
        index.template_db.blob_shadows.insert(77, blob(0xb0, true));
        index.template_db.person_blob = Some(blob(0xa0, false));
        let mut world = m2_engine::World::by_hand(index).unwrap();
        world.blob_textures.insert(0xa0, maps[0]);
        world.blob_textures.insert(0xb0, maps[1]);
        let mut scene = Scene::new(&mut backend).unwrap();
        // A tank of the model with a record and one of a model without.
        for (hash, x) in [(77, 20.0), (78, 40.0)] {
            let spec = crate::npc::tests::tank(Default::default());
            let id = world
                .physics
                .add_vehicle(&spec, Vec3::new(x, 0.0, 0.0), 0.0);
            let mut v = crate::traffic::tests::parked(spec, id, hash);
            v.model.hash = hash;
            v.model.bounds = (Vec3::new(-2.0, 0.0, -4.0), Vec3::new(2.0, 3.0, 4.0));
            scene.vehicles.push(v);
        }
        let tank = world
            .physics
            .vehicle_transform(scene.vehicles[0].id.unwrap())
            .unwrap();
        // Someone on foot, someone in a gunner's seat, someone limp, someone
        // aboard and someone dying in their seat.
        let mut people = People::default();
        people
            .kinds
            .push(crate::npc::tests::kind("vz_hum_soldier", false));
        let stands = Vec3::new(3.0, 0.0, 0.0);
        let post = crate::npc::Brain::Post { facing: 0.0 };
        let mut n = crate::npc::Npc::new(0, &crate::npc::tests::rig(), stands, 0.0, post, Some(1));
        n.landed = true;
        let body = n.model_matrix();
        people.npcs.push(n);
        let other = |x: f32| {
            let at = Vec3::new(x, 0.0, 6.0);
            let post = crate::npc::Brain::Post { facing: 0.0 };
            let mut n = crate::npc::Npc::new(0, &crate::npc::tests::rig(), at, 0.0, post, Some(1));
            n.landed = true;
            n
        };
        let mut gunner = other(3.0);
        gunner.seat = Some(m2_engine::spawner_look::Seat {
            at: gunner.character.position,
            turn: m2_math::glam::Quat::IDENTITY,
            progress: 1.0,
        });
        let mut limp = other(-3.0);
        let lies = [limp.model_matrix()];
        limp.ragdoll = Some(world.physics.add_ragdoll(&[None], &lies, Vec3::ZERO));
        people.npcs.extend([gunner, limp]);
        scene.world = Some(world);
        scene.people = people;
        let aboard = |x: f32| crate::hijack::Rider {
            vehicle: 0,
            seat: 0,
            kind: 0,
            rig: crate::npc::tests::rig(),
            outfit: Vec::new(),
            frame: Mat4::from_translation(Vec3::new(x, 0.0, 0.0)),
            body: m2_engine::weapons::SeatedBody::READ,
            prop: None,
            guid: None,
            seat_idle: None,
        };
        scene.riders.push(aboard(-5.0));
        (scene.dying_riders).push(crate::hijack::DyingRider::of(aboard(-7.0)));
        let view = View::perspective(Vec3::Y * 2.0, Vec3::Z, 1.0, 1.0, 0.1, 100.0);
        backend.begin_frame(&view).unwrap();
        let mut queue = DrawQueue::new();
        let fight = combat::Combat::default();
        scene.draw(&mut backend, &mut queue, &view, &fight).unwrap();
        let boxes: Vec<_> = backend
            .commands()
            .iter()
            .filter_map(|c| match c {
                Command::DrawBlobs(b) => Some(b.clone()),
                _ => None,
            })
            .flatten()
            .collect();
        assert_eq!(boxes.len(), 2, "{boxes:?}");
        assert_eq!((boxes[0].texture, boxes[0].darkness), (maps[1], 0.85));
        // 1.5 of 4 m wide, 1 m high, 1.25 of 8 m long, about its foot.
        let half = boxes[0].to_world.transform_point3(Vec3::splat(0.5));
        let want = tank.transform_point3(Vec3::new(3.0, 0.5, 5.0));
        assert!(half.abs_diff_eq(want, 1e-3), "{half} for {want}");
        assert_eq!(boxes[1].texture, maps[0]);
        let under = boxes[1].to_world.w_axis.truncate();
        assert!(under.abs_diff_eq(body.w_axis.truncate(), 1e-3), "{under}");
        use super::PatchUnder::{Person, Vehicle};
        assert_eq!(scene.dark_patches, [Vehicle(0), Person]);
        // One can be left out, for the check to compare the picture.
        backend.end_frame().unwrap();
        scene.without_patch = Some(Vehicle(0));
        backend.begin_frame(&view).unwrap();
        let mut queue = DrawQueue::new();
        scene.draw(&mut backend, &mut queue, &view, &fight).unwrap();
        assert_eq!(scene.dark_patches, [Person]);
    }

    #[test]
    fn the_360s_sprint_is_a_gait_of_its_own() {
        // Jennifer's paces: 2, 5, 7 and 12 m/s.
        let jen = [2.0, 5.0, 7.0, 12.0];
        assert_eq!(loco_gait(jen, 4.0), Gait::Run);
        assert_eq!(loco_gait(jen, 8.0), Gait::Sprint);
        assert_eq!(loco_gait(jen, 12.0), Gait::FullSprint);
        // No sprint past the run (people's): the run goes on.
        assert_eq!(loco_gait([1.2, 2.5, 5.0, -1.0], 9.0), Gait::Sprint);
    }

    /// She stands at the 360's 0.1 m/s (its squared speed against 0.01,
    /// 0x828071A8) and walks above it, where the alpha stood her below 0.3.
    #[test]
    fn she_stands_at_a_tenth_of_a_metre_a_second() {
        let jen = [2.0, 5.0, 7.0, 12.0];
        assert_eq!(loco_gait(jen, 0.0), Gait::Idle);
        assert_eq!(loco_gait(jen, 0.02), Gait::Idle);
        assert_eq!(loco_gait(jen, 0.1), Gait::Idle);
        assert_eq!(loco_gait(jen, 0.11), Gait::Walk);
        assert_eq!(loco_gait(jen, 0.2), Gait::Walk);
    }

    // Vehicles grew all run in the night of 2026-12-27, most asleep: the
    // memory log has their bytes, awake or asleep.
    #[test]
    fn the_memory_log_has_each_vehicles_bytes() {
        let mut backend = m2_render::NullBackend::new();
        let mut scene = Scene::new(&mut backend).unwrap();
        let held = |scene: &Scene, name: &str| {
            let owners = scene.memory();
            let (_, held) = owners.into_iter().find(|o| o.0 == "vehicles").unwrap();
            let h = held.into_iter().find(|h| h.name == name).unwrap();
            (h.count, h.bytes)
        };
        let made = || {
            let mut v = crate::combat::tests::gunship(1.0);
            v.model = crate::npc::tests::model_hiding([vec![false; 1000], vec![true; 1000]]);
            v
        };
        assert_eq!(held(&scene, "models awake"), (0, 0));
        scene.vehicles.push(made());
        let one = ["models awake", "specs", "states"].map(|n| held(&scene, n));
        assert!(one.iter().all(|h| h.0 == 1 && h.1 > 0), "{one:?}");
        // Its two lists of nodes at least.
        assert!(one[0].1 > 2000);
        scene.vehicles.push(made());
        let two = ["models awake", "specs", "states"].map(|n| held(&scene, n));
        for (one, two) in one.iter().zip(two) {
            assert_eq!(two.0, 2);
            assert!(two.1 > one.1, "{one:?} {two:?}");
        }
        // Asleep it keeps all but its buffers, and is counted so.
        let mut materials = MaterialCache::new();
        let model = &mut scene.vehicles[1].model;
        model.unload(&mut backend, &mut materials).unwrap();
        let (n, asleep) = held(&scene, "models asleep");
        assert!(n == 1 && asleep > 2000, "{asleep}");
        assert_eq!(held(&scene, "models awake").0, 1);
    }

    /// The night of 2026-12-27: each Retry of PmcCon001 left some 35 empty
    /// slots, their models never let go. One gone for good gives its
    /// model's buffers back, and the next vehicle takes its slot, but not
    /// the slot she sits in.
    #[test]
    fn a_vehicle_gone_for_good_leaves_its_slot_to_the_next() {
        let mut backend = m2_render::NullBackend::new();
        let mut scene = Scene::new(&mut backend).unwrap();
        let made = |guid| {
            let mut v = parked(None, Some(guid));
            v.model = model_of_2000();
            v
        };
        for g in [1, 2, 3] {
            scene.put_vehicle(&mut backend, None, made(g)).unwrap();
        }
        let mut seen = 0;
        assert_eq!(scene.vehicles.len(), 3);
        assert!(scene.reused_since(&mut seen).is_empty());
        scene.vehicles[0].leave();
        scene.vehicles[1].leave();
        scene.hibernate_vehicles(&mut backend, Vec3::ZERO).unwrap();
        let asleep: Vec<bool> = (scene.vehicles.iter())
            .map(|v| v.model.is_unloaded())
            .collect();
        assert_eq!(asleep, [true, true, false]);
        let mut her = Player::new(0.0, 0.0, 0.0, None);
        her.driving = Some(0);
        scene.player = Some(her);
        for g in [4, 5] {
            scene.put_vehicle(&mut backend, None, made(g)).unwrap();
        }
        let guids: Vec<_> = scene.vehicles.iter().map(|v| v.guid).collect();
        assert_eq!(guids, [None, Some(4), Some(3), Some(5)]);
        assert!(!scene.vehicles[1].gone);
        assert_eq!(scene.reused_since(&mut seen), [1]);
        assert!(scene.reused_since(&mut seen).is_empty());
        assert_eq!(scene.reused_since(&mut 0), [1], "each reader its own");
    }

    /// A flat model of one piece whose place is the model's.
    fn one_piece(backend: &mut dyn m2_render::RenderBackend) -> GpuModel {
        let mut cpu = m2_engine::osprey::model();
        cpu.pieces.truncate(1);
        cpu.pieces[0].node = None;
        GpuModel::upload(backend, &mut MaterialCache::new(), &cpu).unwrap()
    }

    /// Playtest item 16: a vehicle traffic sends comes up over 0.75 s from
    /// when it stands in the world, its riders by the square past half
    /// (0x82261F28), and again each time its model is made; a layer's
    /// vehicle beside it, and its riders, are whole from the start, and so
    /// is one she boards.
    #[test]
    fn a_vehicle_sent_comes_up_with_its_riders_and_a_layers_stands_whole() {
        const SENT: u32 = 0xf200_0001;
        const LAYERS: u32 = 0x55;
        let mut backend = m2_render::RecordingBackend::new();
        let mut scene = Scene::new(&mut backend).unwrap();
        scene.world = Some(m2_engine::World::by_hand(Default::default()).unwrap());
        scene.spawn_fades.ask(SENT);
        for (i, entity) in [SENT, LAYERS].into_iter().enumerate() {
            let mut v = parked(Some(entity), None);
            v.model = one_piece(&mut backend);
            scene.put_vehicle(&mut backend, None, v).unwrap();
            let at = Mat4::from_translation(Vec3::new(i as f32 * 8.0, 9.0, 0.0));
            scene.riders.push(crate::hijack::Rider {
                vehicle: i,
                prop: None,
                guid: None,
                seat: 0,
                kind: 0,
                rig: crate::npc::tests::rig(),
                outfit: Vec::new(),
                frame: at,
                body: m2_engine::weapons::SeatedBody::READ,
                seat_idle: None,
            });
        }
        let mut kind = crate::npc::tests::kind("Driver", true);
        kind.model = one_piece(&mut backend);
        scene.people.kinds = vec![kind];
        let view = m2_render::View::perspective(
            Vec3::new(4.0, 5.0, 30.0),
            Vec3::NEG_Z,
            1.0,
            1.0,
            0.1,
            1000.0,
        );
        // The opacity each vehicle and its rider were drawn with.
        let mut shown = |scene: &mut Scene| {
            let world = scene.world.as_ref().unwrap();
            let places: Vec<Mat4> = (scene.vehicles.iter())
                .map(|v| v.id.and_then(|id| world.physics.vehicle_transform(id)))
                .map(|m| m.unwrap_or(Mat4::from_translation(Vec3::MAX)))
                .collect();
            let riders: Vec<Mat4> = scene.riders.iter().map(|r| r.frame).collect();
            let mut queue = m2_render::DrawQueue::new();
            backend.take_commands();
            backend.begin_frame(&view).unwrap();
            let fight = crate::combat::Combat::default();
            scene.draw(&mut backend, &mut queue, &view, &fight).unwrap();
            queue.flush(&view, &mut backend).unwrap();
            backend.end_frame().unwrap();
            let of = |at: &Mat4| {
                let mut draws = backend.draws();
                let drawn = draws.find(|d| d.world.abs_diff_eq(*at, 1e-4));
                drawn.expect("drawn, or at least casting").tint[3]
            };
            [0, 1].map(|i| (of(&places[i]), of(&riders[i])))
        };
        // Until it has its place its time does not run.
        scene.tick(1.0);
        let place = |scene: &mut Scene, i: usize| {
            let v = &mut scene.vehicles[i];
            let at = Vec3::new(i as f32 * 8.0, 0.0, 0.0);
            let physics = &mut scene.world.as_mut().unwrap().physics;
            v.id = Some(physics.add_vehicle(&v.spec, at, 0.0));
        };
        place(&mut scene, 0);
        place(&mut scene, 1);
        let whole = (1.0, 1.0);
        assert_eq!(shown(&mut scene), [(0.0, 0.0), whole]);
        scene.tick(0.375);
        assert_eq!(shown(&mut scene), [(0.5, 0.0), whole]);
        scene.tick(0.1875);
        assert_eq!(shown(&mut scene), [(0.75, 0.5625), whole]);
        scene.tick(0.1875);
        assert_eq!(shown(&mut scene), [whole, whole]);
        // Its model let go as it sleeps and made again as it wakes.
        let mut cpu = m2_engine::osprey::model();
        cpu.pieces.truncate(1);
        cpu.pieces[0].node = None;
        let mut cache = MaterialCache::new();
        scene.vehicles[0]
            .model
            .unload(&mut backend, &mut cache)
            .unwrap();
        scene.tick(0.1);
        let fades = (&mut scene.spawn_fades, 0);
        let woke = scene.vehicles[0].wake(&mut backend, &mut cache, &cpu, fades);
        assert!(woke.unwrap());
        assert_eq!(scene.spawn_fades.vehicle(0), 0.0, "again as it wakes");
        // Hers, it is whole at once.
        let mut her = Player::new(0.0, 0.0, 0.0, None);
        her.driving = Some(0);
        scene.player = Some(her);
        scene.tick(0.01);
        assert_eq!(scene.spawn_fades.vehicle(0), 1.0);
    }

    /// What the memory log says of `owner`'s `name`: how many, and bytes.
    fn logged(scene: &Scene, owner: &str, name: &str) -> (usize, u64) {
        let (_, held) = (scene.memory().into_iter())
            .find(|o| o.0 == owner)
            .unwrap_or_else(|| panic!("no {owner}"));
        let h = held.into_iter().find(|h| h.name == name);
        let h = h.unwrap_or_else(|| panic!("no {name} of {owner}"));
        (h.count, h.bytes)
    }

    /// A model of at least 2000 bytes: its two lists of nodes.
    fn model_of_2000() -> GpuModel {
        crate::npc::tests::model_hiding([vec![false; 1000], vec![true; 1000]])
    }

    /// A rig of `clips` clips, each of 100 frames of one node.
    fn rig_of(clips: u32) -> Rig {
        use m2_assets::animation::{Clip, Transform};
        let mut rig = crate::npc::tests::rig();
        let skeleton = Skeleton {
            name_hashes: vec![1],
            parents: vec![None],
            rest: vec![m2_engine::anim::Local {
                translation: Vec3::ZERO,
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
            }],
            inverse_bind: vec![Mat4::IDENTITY],
        };
        let bound = (0..clips).map(|hash| {
            let clip = Clip::from_frames(1.0, vec![1], &vec![vec![Transform::IDENTITY]; 100]);
            BoundClip::bind(hash, clip, &skeleton).unwrap()
        });
        rig.clips = Arc::new(bound.collect());
        rig.skeleton = Arc::new(skeleton);
        rig
    }

    const FRAMES_OF_A_CLIP: u64 = 100 * size_of::<m2_assets::animation::Transform>() as u64;

    #[test]
    fn the_memory_log_has_the_heros_body_and_clips() {
        let mut backend = m2_render::NullBackend::new();
        let mut scene = Scene::new(&mut backend).unwrap();
        let model = |s: &Scene| logged(s, "people and other models", "the hero's model");
        let clips = |s: &Scene| logged(s, "animation clips", "the hero's own set");
        assert_eq!((model(&scene), clips(&scene)), ((0, 0), (0, 0)));
        let rig = rig_of(3);
        let body = Some((model_of_2000(), rig.clone()));
        scene.player = Some(Player::new(0.0, 0.0, 0.0, body));
        assert!(model(&scene).0 == 1 && model(&scene).1 > 2000);
        let (n, bytes) = clips(&scene);
        assert!(n == 3 && bytes > 3 * FRAMES_OF_A_CLIP, "{bytes}");
        // Jennifer's are the people's too: counted once, as theirs.
        scene.people_rig = Some(rig.shared());
        assert_eq!(clips(&scene), (0, 0));
        let theirs = logged(&scene, "animation clips", "the people's whole set");
        assert_eq!(theirs, (n, bytes));
    }

    #[test]
    fn the_memory_log_has_the_partners_body_and_clips() {
        let mut backend = m2_render::NullBackend::new();
        let mut scene = Scene::new(&mut backend).unwrap();
        let model = |s: &Scene| logged(s, "people and other models", "the co-op partner's model");
        let clips = |s: &Scene| logged(s, "animation clips", "the co-op partner's own set");
        assert_eq!((model(&scene), clips(&scene)), ((0, 0), (0, 0)));
        let body = Some((model_of_2000(), rig_of(2)));
        scene.puppet = Some(crate::puppet::Puppet::new(
            Hero::Mattias,
            "partner".to_owned(),
            body,
            npc::FightClips::default(),
        ));
        assert!(model(&scene).0 == 1 && model(&scene).1 > 2000);
        let (n, bytes) = clips(&scene);
        assert!(n == 2 && bytes > 2 * FRAMES_OF_A_CLIP, "{bytes}");
    }

    // Read once and only added to: each has its own line.
    #[test]
    fn the_memory_log_has_the_models_kept_once_read() {
        let mut backend = m2_render::NullBackend::new();
        let mut scene = Scene::new(&mut backend).unwrap();
        let held = |s: &Scene, name: &str| logged(s, "models kept once read", name);
        let names = [
            "hand weapons",
            "deliveries and air strikes",
            "wrecks' chunks and hazes",
            "markers",
        ];
        // One still loading holds nothing yet.
        scene.chunk_models.insert(9, None);
        scene.marker_meshes.insert(9, None);
        scene.flights.want(9);
        assert_eq!(names.map(|n| held(&scene, n)), [(0, 0); 4]);
        let points = || (Vec3::Z, None);
        scene.arsenal.add("rpg", model_of_2000(), points(), None);
        scene.arsenal.add_model(1, model_of_2000(), points(), None);
        let (n, two) = held(&scene, names[0]);
        assert!(n == 2 && two > 4000, "{two}");
        let flown = |rest| crate::flights::FlightModel {
            gpu: model_of_2000(),
            rest: vec![Mat4::IDENTITY; rest],
            rotors: Vec::new(),
        };
        scene.flights.loaded(1, flown(100), None);
        let (n, one) = held(&scene, names[1]);
        assert!(n == 1 && one > 2000 + 100 * 64, "{one}");
        let spec = crate::combat::tests::gunship(1.0).spec;
        scene.flights.loaded(2, flown(100), Some(spec));
        let (n, two) = held(&scene, names[1]);
        assert!(n == 2 && two > 2 * one, "{one} {two}");
        scene.chunk_models.insert(1, Some(model_of_2000()));
        let (n, bytes) = held(&scene, names[2]);
        assert!(n == 1 && bytes > 2000, "{bytes}");
        let nodes = vec![(1, Mat4::IDENTITY); 100];
        scene
            .marker_meshes
            .insert(1, Some((model_of_2000(), nodes)));
        let (n, bytes) = held(&scene, names[3]);
        assert!(n == 1 && bytes > 2000 + 100 * 64, "{bytes}");
    }

    #[test]
    fn a_moving_gait_follows_the_ground_speed() {
        // 3 m/s on a 2.5 m/s clip: 1.2, whatever the clip's table rate.
        let limits = Some((0x1234, Some((1.0, 1.5))));
        assert!((gait_rate(Gait::Run, Some(2.5), 3.0, limits, 9) - 1.2).abs() < 1e-6);
        assert!((gait_rate(Gait::Run, Some(2.5), 3.0, None, 9) - 1.2).abs() < 1e-6);
        // No clamp, as in the original: rates past the old 0.6 to 1.4 pass
        // through; no clip speed: 1.0.
        assert_eq!(gait_rate(Gait::Walk, Some(1.0), 9.0, None, 0), 9.0);
        assert_eq!(gait_rate(Gait::Walk, Some(2.0), 0.5, None, 0), 0.25);
        assert_eq!(gait_rate(Gait::Walk, Some(1.0), 0.0, None, 0), 0.0);
        assert_eq!(gait_rate(Gait::Walk, None, 3.0, limits, 0), 1.0);
    }

    #[test]
    fn standing_plays_the_clips_table_rate() {
        use m2_assets::animation_table::clip_rate;
        // No limits (-1 rows are not in the map) or no clip: 1.0.
        assert_eq!(
            gait_rate(Gait::Idle, Some(0.0), 0.0, Some((0x1234, None)), 3),
            1.0
        );
        assert_eq!(gait_rate(Gait::Idle, Some(0.0), 0.0, None, 3), 1.0);
        // With limits: the character's own rate, not the speed.
        for id in 0..8 {
            let r = gait_rate(
                Gait::Idle,
                Some(0.0),
                2.0,
                Some((0x1230, Some((1.0, 1.5)))),
                id,
            );
            assert_eq!(r, clip_rate(1.0, 1.5, id, 0x1230));
        }
        assert_eq!(
            gait_rate(Gait::Idle, None, 0.0, Some((0x1235, Some((1.0, 1.5)))), 0),
            1.0
        );
    }
}
