//! The island's layout: where its terrain cells, low-resolution tiles and
//! placed models are, and their terrain decoded into upload-ready meshes.
//!
//! [`WorldIndex::build`] reads only the entity layers (finding them through
//! the archive's asset table, so the rest of the 2.5 GB archive is not
//! decoded) and records the `TerrainObject`, `LowResTerrainObject` and
//! `ModelName` placements, and the people the layers place (soldiers at
//! their posts and on their patrol routes). Terrain is read later, cell by cell, by
//! [`terrain_cell`] and [`low_res_tile`].
//!
//! # Provenance
//!
//! Format-from-samples, as `m2-assets`; this module only combines what the
//! parsers there decode, following the glTF exporter's world export.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek};

use m2_assets::layer::{LAYER_TYPE, Placement, TEMPLATE_DB_TYPE};
use m2_assets::lua::SCRIPT_TYPE;
use m2_assets::model::MODEL_TYPE;
use m2_assets::model::Material;
use m2_assets::path::PATH_TYPE;
use m2_assets::terrain::{CELL_SIZE, TerrainGroup, TerrainMaterial, colour_map_uv};
use m2_assets::tree::{CardVertex, TREE_TYPE, TreeTable};
use m2_assets::vertex::DeclUsage;
use m2_assets::{BlockContents, Layer, LowResTile, Path, TerrainCell, name_hash};
use m2_math::glam::{Quat, Vec3};
use m2_render::{
    BufferUsage, IndexBufferDesc, IndexFormat, VertexBufferDesc, VertexFormat, VertexLayout,
    VertexSemantic,
};

use crate::ai::AiProfile;
use crate::assets::{AssetError, AssetSource};
use crate::atmosphere::{Atmosphere, AtmosphereRegion};
use crate::motion::PropMotion;
use crate::physics::CollisionShape;
use crate::pickup::Leavings;
use crate::technique::Technique;
use crate::tuning::{DAMAGE_TABLE, DAMAGE_TABLE_TYPE, DamageTable, HandGun, VehicleTuning};

/// Side of the island in metres (20 cells of 400 m).
pub const ISLAND: f32 = 8000.0;

/// Skirt depth under low-resolution tiles. Full-detail cells hang none:
/// with every skirt left out no crack showed between their patches or
/// cells, on steep ground or at coasts, while their skirts stood as
/// smeared walls under banks (sea2) where the seabed drops away.
const TILE_SKIRT: f32 = 30.0;

/// Whether to hang skirts at all (`M2_SKIRTS=0` leaves them out, to see
/// what they cover).
fn skirts_wanted() -> bool {
    static WANTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *WANTED.get_or_init(|| std::env::var("M2_SKIRTS").map_or(true, |v| v != "0"))
}

/// With `M2_TERRAIN_NEAR=x,z,r`, prints every triangle of every level of
/// detail whose middle lies within `r` metres of world (x, z): its level,
/// range, material, corners, the y of its face normal (Direct3D winding)
/// and of its vertices' normals.
fn log_near(group: &TerrainGroup<'_>, origin: Vec3) {
    static NEAR: std::sync::OnceLock<Option<(f32, f32, f32)>> = std::sync::OnceLock::new();
    let near = NEAR.get_or_init(|| {
        let v = std::env::var("M2_TERRAIN_NEAR").ok()?;
        let n: Vec<f32> = v.split(',').filter_map(|p| p.trim().parse().ok()).collect();
        (n.len() == 3).then(|| (n[0], n[1], n[2]))
    });
    let Some((x, z, r)) = *near else {
        return;
    };
    let positions = group.positions();
    let normals = group
        .decl
        .find(DeclUsage::Normal, 0)
        .and_then(|e| group.vertices.read(e))
        .unwrap_or_default();
    let mut levels: Vec<(String, &m2_assets::terrain::TerrainRange)> = Vec::new();
    for lod in 0..3 {
        for (i, range) in group.lod_ranges(lod).iter().enumerate() {
            levels.push((
                format!("lod {lod} range {i} material {}", range.material),
                range,
            ));
        }
    }
    for (i, range) in group.full_ranges.iter().enumerate() {
        levels.push((format!("full range {i}"), range));
    }
    for (what, range) in levels {
        for t in group.triangles(range) {
            let Some(c) = t
                .iter()
                .map(|&i| {
                    positions
                        .get(usize::from(i))
                        .map(|p| Vec3::from(*p) + origin)
                })
                .collect::<Option<Vec<Vec3>>>()
            else {
                continue;
            };
            let mid = (c[0] + c[1] + c[2]) / 3.0;
            if (mid.x - x).hypot(mid.z - z) > r {
                continue;
            }
            let face = (c[1] - c[0]).cross(c[2] - c[0]).normalize_or_zero();
            let ny: Vec<String> = t
                .iter()
                .map(|&i| {
                    normals
                        .get(usize::from(i))
                        .map_or("-".into(), |n| format!("{:.2}", n[1]))
                })
                .collect();
            eprintln!(
                "near: {what}: [{:.1} {:.1} {:.1}] [{:.1} {:.1} {:.1}] [{:.1} {:.1} {:.1}] face y {:.2}, normals y {}",
                c[0].x,
                c[0].y,
                c[0].z,
                c[1].x,
                c[1].y,
                c[1].z,
                c[2].x,
                c[2].y,
                c[2].z,
                face.y,
                ny.join("/")
            );
        }
    }
}

/// One placed model.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObjectPlacement {
    /// The layer entity placing it.
    pub entity: u32,
    pub model: u32,
    pub position: Vec3,
    pub rotation: Quat,
    /// Placed by its entity's name (`global_env_rocksbeach01 0x00123abc`
    /// is the model `global_env_rocksbeach01`) rather than a `ModelName`:
    /// the island's rocks, plants, fences and sandbags, kept within
    /// [`WorldSettings::prop_distance`](crate::WorldSettings::prop_distance).
    pub named: bool,
    /// Drawn within this many metres, whatever its size: a tree, within
    /// its species' fade distance from the tree table.
    pub fade: Option<f32>,
    /// The template its entity is an instance of (its `Transform`'s
    /// parent), 0 for none.
    pub template: u32,
}

/// Entity ids of the trees: [`TREE_ENTITIES`] | species << 16 | tree. The
/// layers' entity ids stay below `0x2000_0000` (the highest is `0x10001f5b`),
/// so these never meet them.
pub const TREE_ENTITIES: u32 = 0xf000_0000;

/// The species of a tree's entity id, `None` for anything else.
pub fn tree_species(entity: u32) -> Option<usize> {
    (entity & TREE_ENTITIES == TREE_ENTITIES).then_some((entity >> 16 & 0xfff) as usize)
}

/// What stands for a species' tree beyond its fade distance, from the tree
/// table: upright parts turned to face the eye (the trunk and crown, cut
/// from one picture of the tree), and a cap over the crown, seen from
/// above. The parts stand upright and turn about the vertical to face the
/// eye (recovered code: the vertex shader `PgBillboardTreeVP` in
/// `shaders.bin`). Inferred, not decoded: that the cap turns with the tree.
#[derive(Clone, Debug)]
pub struct FarTree {
    pub fade: f32,
    /// Each part's rect (x0, y0, x1, y1, metres, the tree's base at 0) and
    /// its UV rect in the parts' material.
    pub parts: Vec<([f32; 4], [f32; 4])>,
    pub material: Material,
    /// The cap: vertices (tree space), triangle list, material.
    pub cap: Option<(Vec<CardVertex>, Vec<u16>, Material)>,
}

/// An entity of the static layers whose name is a vehicle template
/// (`M151 Softtop (VZ)`, `HMMWV (Softtop)`, `Small Fishing Boat`), or a
/// template the database doesn't know: the game's own parked vehicles.
#[derive(Clone, Debug, PartialEq)]
pub struct TemplatePlacement {
    pub entity: u32,
    /// The template (`M151 Softtop (VZ)`), without the entity's `0x…` id.
    pub name: String,
    pub position: Vec3,
    pub rotation: Quat,
    /// The template's model, from the template database's `ModelName`;
    /// `None` when the database doesn't give it one.
    pub model: Option<u32>,
    /// What drives it, from the database's physics components.
    pub kind: VehicleKind,
    /// The name hash of the layer holding it: `layers_static` is many
    /// layers in one block (`vz_mar_village`, ...), which the game loads
    /// by name.
    pub layer: u32,
}

/// What a vehicle template drives as, by which physics component the
/// template database gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VehicleKind {
    /// `_CarPhysicsV2`: cars, trucks, vans, bikes.
    Car,
    /// `_TankPhysics`: tanks and tracked APCs.
    Tank,
    /// `_BoatPhysics`.
    Boat,
    /// `_HelicopterPhysics`.
    Helicopter,
    /// No physics the database names: a template it doesn't define.
    Unknown,
}

/// What the template database says of one template.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TemplateInfo {
    /// Its `ModelName`, when that is a model the archive holds, or its
    /// stand-in ([`crate::standin`]).
    pub model: Option<u32>,
    /// Its physics component's kind, when it has one.
    pub vehicle: Option<VehicleKind>,
    /// The name hash of its engine's sound bank (`veh_jeep`), from its
    /// `SoundEffect`.
    pub engine: Option<u32>,
    /// A person (a soldier, a civilian): it has [`PERSON`] physics, or AI
    /// of a person's and no vehicle physics.
    pub person: bool,
    /// It has [`PERSON`] physics: a body that walks (not a spawner of
    /// people, which may have AI).
    pub human: bool,
}

/// The template a layer entity named `stem` (its name without the id), an
/// instance of template `parent`, is: the one its name names, else the one
/// it is an instance of. As both a state layer's vehicles and its props
/// resolve it.
fn entity_template<'a>(
    templates: &'a Templates,
    stem: &'a str,
    parent: u32,
) -> Option<(&'a str, &'a TemplateInfo)> {
    match templates.get(stem) {
        Some(t) => Some((stem, t)),
        None => templates.by_id(parent),
    }
}

/// The bit every template id has (the database's `UNIQ` ids).
const TEMPLATE_BIT: u32 = 0x8000_0000;

/// The physics component of people, as `_CarPhysicsV2` is of cars.
const PERSON: &str = "_HumanPhysics";
/// AI that only people carry (vehicles have `AiDriving`, `AiHelicopter`).
const PERSON_AI: [&str; 2] = ["AiBehavior", "Ai"];

/// The `SoundEffect` field naming a vehicle's engine sound bank, by name
/// hash (`veh_largegascrappy` for the HMMWVs and Valiants).
const ENGINE_BANK_FIELD: u32 = 0x14a6_7fa6;

/// `DestructionLink`'s field naming the entity linked (name unknown).
const LINK_TARGET: u32 = 0x5470_4554;

/// What an entity's `DestructionLink` naming `other` with direction `way`
/// says falls with what, as (destroyed, destroyed with it) pairs
/// ([`WorldIndex::add_links`]).
fn falls(entity: u32, other: u32, way: u32) -> Vec<(u32, u32)> {
    match way {
        1 => vec![(entity, other)],
        2 => vec![(other, entity)],
        3 => vec![(entity, other), (other, entity)],
        _ => Vec::new(),
    }
}

/// [`Templates::names`]' ids by lower-case name ([`Templates::ids`]),
/// each list lowest first; with the count of names it was built from.
#[derive(Default)]
pub struct NameIndex(std::sync::RwLock<Option<NamesByKey>>);

/// The count of names an index was built from, and their ids by
/// lower-case name ([`NameIndex`]).
type NamesByKey = (usize, HashMap<String, Vec<u32>>);

impl NameIndex {
    /// The ids named `key` (lower case) in `names`, lowest first; built
    /// afresh if `names` has a different count than it was built from.
    fn get(&self, names: &HashMap<u32, String>, key: &str) -> Vec<u32> {
        let read = self
            .0
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((count, index)) = read.as_ref()
            && *count == names.len()
        {
            return index.get(key).cloned().unwrap_or_default();
        }
        drop(read);
        let mut index: HashMap<String, Vec<u32>> = HashMap::new();
        for (&id, n) in names {
            index.entry(n.to_ascii_lowercase()).or_default().push(id);
        }
        for ids in index.values_mut() {
            ids.sort_unstable();
        }
        let out = index.get(key).cloned().unwrap_or_default();
        *self
            .0
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((names.len(), index));
        out
    }
}

/// A copy starts without an index (it builds its own at first use).
impl Clone for NameIndex {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl std::fmt::Debug for NameIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NameIndex")
    }
}

/// Whose weapons a vehicle has ([`Templates::arming`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Arming<'a> {
    /// Its own template's.
    Own(&'a crate::weapons::Armament),
    /// Its own template links none.
    OwnNone,
    /// Its label names no template: this variant of its model's.
    Variant(u32, &'a crate::weapons::Armament),
    /// Its label names no template, and no variant of its model is armed.
    VariantsNone,
    /// Its label names no template, and a variant of its model has neither
    /// weapon nor a seat to fire the others' from.
    VariantsDiffer,
    /// No vehicle template of its name or model was read.
    Unknown,
}

/// The template database: what it says of each template by name (lower
/// case), and the names by template id.
#[derive(Clone, Debug, Default)]
pub struct Templates {
    /// By name, lower case: of several so named, the lowest id's.
    pub by_name: HashMap<String, TemplateInfo>,
    /// By id, each its own (several templates may share a name).
    pub infos: HashMap<u32, TemplateInfo>,
    /// Each template's name as the database writes it, by its id (bit 31
    /// set): the id an entity's [`parent`](m2_assets::layer::Placement::parent)
    /// gives.
    pub names: HashMap<u32, String>,
    /// [`names`](Self::names) by lower-case name, for
    /// [`ids`](Self::ids): built at its first use, and again whenever
    /// `names` has grown or shrunk since.
    pub name_index: NameIndex,
    /// How the templates that say so handle and fight, by id.
    pub tuning: HashMap<u32, VehicleTuning>,
    /// The light templates (an explosion's flash, a fire's glow),
    /// by id ([`crate::lights`]).
    pub lights: HashMap<u32, crate::lights::LightSpec>,
    /// What each template sets off with it, and where ([`crate::lights::links`]).
    pub links: HashMap<u32, Vec<crate::lights::Link>>,
    /// Each template's `AiHintNode`s, the points an AI vehicle's path
    /// search goes by round it ([`crate::path_search::read_hints`]).
    pub ai_hints: HashMap<u32, Vec<crate::path_search::AiHint>>,
    /// The templates whose props move on their own, by id.
    pub motions: HashMap<u32, PropMotion>,
    /// What templates leave when destroyed, and what pickups give.
    pub leavings: Leavings,
    /// Spawners, the lists they spawn from, and patrols' haste.
    pub population: crate::population::Population,
    /// How the person templates fight and notice things, by id.
    pub ai: HashMap<u32, AiProfile>,
    /// How templates regard each other ([`crate::ai::relations`]).
    pub relations: Vec<(String, String, f32)>,
    /// Templates' `StimulusModifier`s, by lower-case name.
    pub stimulus_modifiers: HashMap<String, crate::ai::StimulusModifier>,
    /// Templates' `Stimulus` `Audibility`, by lower-case name.
    pub audibilities: HashMap<String, f32>,
    /// Templates' `FactionValue`, by lower-case name: what a deed against
    /// one of them counts ([`crate::infractions`]).
    pub faction_values: HashMap<String, f32>,
    /// Templates' chatter tables, by lower-case name
    /// ([`crate::chatter_lines::chatter_sets`]).
    pub chatter_of: HashMap<String, u32>,
    /// The chatter tables they and [`voices`](Self::voices) name, by asset
    /// hash.
    pub chatter_tables: HashMap<u32, m2_assets::chatter::ChatterTable>,
    /// Which of them a person speaks from by their looks.
    pub voices: crate::chatter_lines::VoicesByLook,
    /// How much those with `Health` take, by id.
    pub durability: HashMap<u32, crate::durability::Durability>,
    /// The fire templates (`Ignitor`), by id ([`crate::fire`]).
    pub fires: HashMap<u32, crate::fire::FireTemplate>,
    /// The templates with `Flammable`.
    pub flammable: HashSet<u32>,
    /// The blasts of those with `Explosive`, by id.
    pub explosions: HashMap<u32, crate::durability::Explosion>,
    /// The compiled script (`ObjectScript`) of every template that runs
    /// one, by id, as the archive holds it. Six of them set the light when
    /// their object comes into being (`m2_game::atmosphere_script`): blasts
    /// and the air strikes' effect templates (PC data, 2026-11-12).
    pub blast_scripts: HashMap<u32, Vec<u8>>,
    /// How the templates that can be hijacked are, by id.
    pub hijack: HashMap<u32, Vec<crate::hijack::HijackEntrance>>,
    /// The radio templates' playlist and reach, by id
    /// ([`crate::music_source`]).
    pub music_sources: HashMap<u32, (u32, f32)>,
    /// What each template with a `SoundEffect` plays as its objects come
    /// into being, by id ([`crate::spawn_sound`]).
    pub spawn_sounds: HashMap<u32, crate::spawn_sound::SpawnSound>,
    /// The engine sounds' gears of each engine's sound set, by set
    /// ([`crate::sound_gears`]).
    pub sound_gears: HashMap<u32, crate::sound_gears::SoundGearbox>,
    /// The road templates' `LaneDirection`
    /// ([`crate::population::lane_directions`]).
    pub lane_directions: HashMap<u32, u32>,
    /// The AI's class of each vehicle template's driver, by the
    /// vehicle's id ([`crate::vehicle_class`]).
    pub vehicle_classes: HashMap<u32, u8>,
    /// Each template's exhausts, by id ([`crate::vehicle_parts`]).
    pub exhausts: HashMap<u32, Vec<crate::vehicle_parts::Exhaust>>,
    /// Each alarm tower template's `VehiclePart`s, by id
    /// ([`crate::vehicle_parts::alarm_parts`]).
    pub alarm_parts: HashMap<u32, Vec<crate::vehicle_parts::Part>>,
    /// Each alarm tower template's bones that turn on their own, by id
    /// ([`crate::bone_spin::alarm_spins`]).
    pub alarm_spins: HashMap<u32, Vec<crate::bone_spin::SpinRecord>>,
    /// Each template's effects shown as it moves through water, by id
    /// ([`crate::water_effects`]).
    pub water_effects: HashMap<u32, Vec<crate::water_effects::WaterEffect>>,
    /// Each template's `Winch`, by id ([`crate::winch`]).
    pub winches: HashMap<u32, crate::winch::WinchParams>,
    /// Each template's `ConnectPoint`s, by id ([`crate::winch`]).
    pub connect_points: HashMap<u32, Vec<crate::winch::ConnectPoint>>,
    /// Each template's `_CarWheel`s, by id ([`crate::tuning::car_wheels`]).
    pub car_wheels: HashMap<u32, Vec<crate::tuning::CarWheel>>,
    /// Each template's `BoneCtrlFakeWheel`s, by id ([`crate::fake_wheel`]).
    pub fake_wheels: HashMap<u32, Vec<crate::fake_wheel::FakeWheelRecord>>,
    /// The emitter each `EffectModel` template draws as a model, by its
    /// name hash.
    pub effect_models: HashMap<u32, crate::vehicle_parts::ModelEmitter>,
    /// The names of the emitters each template draws as models, by id
    /// ([`crate::vehicle_parts::model_emitters`]).
    pub model_emitters: HashMap<u32, Vec<u32>>,
    /// How near a player wakes each template that says so, by id: its
    /// `HibernationControl` `Distance` ([`crate::population::hibernation`]).
    pub hibernation: HashMap<u32, f32>,
    /// The radius each template's AI is anchored within about where it
    /// is made, by id: its `Anchor` `AnchorDist`
    /// ([`crate::population::anchor_dists`]).
    pub anchors: HashMap<u32, f32>,
    /// Each template's `AnchorResetDist`, by id
    /// ([`crate::population::anchor_resets`]).
    pub anchor_resets: HashMap<u32, f32>,
    /// Each template's quality distances, by id, for those with a
    /// `HibernationControl` ([`crate::population::quality_distances`]).
    pub quality: HashMap<u32, crate::population::QualityDistances>,
    /// Each template's `TerrainFade`, by id, for those with one
    /// ([`terrain_fades`]).
    pub terrain_fades: HashMap<u32, TerrainFade>,
    /// Each template's `OSMParameter` names, by id: the `CreateObject`
    /// keys its objects resolve ([`crate::part_runner::create_keys`]).
    pub create_keys: HashMap<u32, Vec<(u32, u32)>>,
    /// Each template's `_DebrisPhysics` `Mass` (kg) where it gives one
    /// (above 0; -1 is none), by its name hash: what a part sent off as
    /// that template weighs (0x823FD540 -> 0x8218B728).
    pub debris_masses: HashMap<u32, f32>,
    /// [`explosion_fudges`](Self::explosion_fudges) by name hash: how
    /// hard a blast pushes a part sent off as that template.
    pub debris_fudges: HashMap<u32, f32>,
    /// Each template's `Crusher` `DamageModifier`
    /// ([`crate::crush::crusher_modifiers`]), by id and by name hash: what
    /// a loose piece going as that template does to what it lands on.
    pub crushers: (HashMap<u32, f32>, HashMap<u32, f32>),
    /// Every template's name hash: a `CreateObject` key an object has no
    /// `OSMParameter` for names a template by these.
    pub name_hashes: std::sync::Arc<std::collections::HashSet<u32>>,
    /// Each hero template's grappling hook, by id ([`crate::grapple`]).
    pub grapple: HashMap<u32, crate::grapple::Grapple>,
    /// Where each template's entrances are got in by (`DriverHatch`), by
    /// id ([`crate::hijack::entrance_points`]).
    pub entrance_points: HashMap<u32, Vec<u32>>,
    /// Where each vehicle template's driver sits and gets out, by id
    /// ([`crate::seats::read`]).
    pub driver_points: HashMap<u32, crate::seats::DriverPoints>,
    /// Each vehicle template's seats and entrances, by id
    /// ([`crate::seats::read_vehicles`]).
    pub vehicle_seats: HashMap<u32, std::sync::Arc<crate::seats::VehicleSeats>>,
    /// Each usable template's `SocialUse` record, by id
    /// ([`crate::social_use::read`]).
    pub social_use: HashMap<u32, crate::social_use::SocialUse>,
    /// Each template's `VehicleAnimationSet`, by id
    /// ([`crate::hijack::animation_sets`]).
    pub animation_sets: HashMap<u32, (u32, u32)>,
    /// How air strikes' ordnance flies and what its blasts do.
    pub ordnance: crate::ordnance::Ordnance,
    /// The effects each template shows, by id
    /// ([`crate::particles::template_effects`]).
    pub effects: HashMap<u32, Vec<u32>>,
    /// How long each of those runs, in the same order
    /// ([`crate::particles::template_runs`]).
    pub effect_runs: HashMap<u32, Vec<crate::particles::EffectRun>>,
    /// Each template's stand-ins by distance ([`crate::particles::LodBand`]).
    pub lod_bands: HashMap<u32, Vec<crate::particles::LodBand>>,
    /// How vehicles break each template's objects running into them.
    pub crashable: HashMap<u32, crate::durability::Crash>,
    /// The parts of a template's objects vehicles break one at a time
    /// (a hedge's sections, a gate's leaves), by id, each by its node's
    /// name hash ([`crate::durability::crash_parts`]).
    pub crash_parts: HashMap<u32, Vec<(u32, crate::durability::Crash)>>,
    /// The sound each template's objects make breaking (its `SoundKey`),
    /// by id ([`crate::durability::sound_keys`]).
    pub sound_keys: HashMap<u32, u32>,
    /// What each piece of a template's objects weighs once broken off,
    /// kg, by id ([`crate::durability::piece_masses`]).
    pub piece_masses: HashMap<u32, f32>,
    /// Templates a character's touch breaks, and those it never does
    /// ([`crate::touch_break`]), by id.
    pub touch_breakers: HashSet<u32>,
    pub uncrushable: HashSet<u32>,
    /// How hard blasts push each template's objects, of their push
    /// (`ExplosionFudge`), by id, where it says
    /// ([`crate::durability::explosion_fudges`]).
    pub explosion_fudges: HashMap<u32, f32>,
    /// The templates that stand already destroyed, by id: those whose
    /// `Health` is 0. All 201 such are ruins (`_marsh_bridgemid_ruined`,
    /// `AMX30_RUIN`), each with the model of its intact twin, whose
    /// `Health` is not 0 (round EC).
    pub ruined: HashSet<u32>,
    /// The templates labelled `tree` (a `Label` record whose name is
    /// 0x71246D6D), by id: what a landing spot's upper clearance check
    /// passes through ([`crate::heli_land`]).
    pub trees: HashSet<u32>,
    /// The templates labelled 0x4AD655B0, by id: what goes to the
    /// disposer's fourth pool ([`crate::disposer::FOURTH_POOL_LABEL`]).
    pub fourth_pool: HashSet<u32>,
    /// The templates whose objects hibernation deletes, by id, and whether
    /// placed ones are kept ([`crate::population::hibernation_deletes`]).
    pub hibernation_deletes: HashMap<u32, bool>,
    /// Each template's `Health`, by id, where it has one.
    pub health: HashMap<u32, f32>,
    /// Each person template's walk, run and sprint speeds, by id
    /// ([`crate::tuning::human_speeds`]).
    pub speeds: HashMap<u32, [f32; 3]>,
    /// Each person template's swimming speeds (walk, jog, run, sprint), by
    /// id ([`crate::tuning::human_swim_speeds`]).
    pub swim_speeds: HashMap<u32, [f32; 4]>,
    /// Each person template's carry paces (walk, jog), by id
    /// ([`crate::tuning::human_carry_paces`]).
    pub carry_paces: HashMap<u32, [f32; 2]>,
    /// Each person template's jump, gravity, turn and paces, by id
    /// ([`crate::tuning::human_motion`]).
    pub human_motion: HashMap<u32, crate::on_foot::HumanMotion>,
    /// Each person template's `TossGetupSeconds`
    /// ([`crate::tuning::toss_getup_seconds`]).
    pub toss_getup: HashMap<u32, f32>,
    /// Each template's cover hints, by id ([`crate::tuning::cover_hints`]).
    pub cover_hints: HashMap<u32, Vec<crate::ai_cover::Hint>>,
    /// Each person template's `HumanAnimationSet` gender and character
    /// name, by id ([`crate::tuning::human_animation_sets`]).
    pub human_sets: HashMap<u32, (u32, u32)>,
    /// Each person template's face rig (a `facefxactor` asset's name
    /// hash), by id ([`crate::tuning::face_actors`]).
    pub face_actors: HashMap<u32, u32>,
    /// Each item template's camera row's inputs, by id
    /// ([`crate::tuning::camera_modifiers`]).
    pub camera_modifiers: HashMap<u32, (u32, f32, usize)>,
    /// Each template's turret camera, by id
    /// ([`crate::tuning::turret_cameras`]).
    pub turret_cameras: HashMap<u32, crate::pad_camera::TurretLookTuning>,
    /// Hand-held guns that fire rounds, by id ([`crate::tuning::hand_guns`]).
    pub guns: HashMap<u32, HandGun>,
    /// What each template's `EquipmentLink`s hand it, by id.
    pub equipment: HashMap<u32, Vec<u32>>,
    /// The gun in each template's hands, by id
    /// ([`crate::tuning::primaries`]).
    pub primaries: HashMap<u32, u32>,
    /// Each template's `LocalizedName` key, by id: the string table's key
    /// for the name the game shows (the `Chopper`'s 1177c0fc reads
    /// "Chopper"; `M151 Softtop (VZ)`'s is `vehicle.m151softtopvz`; PC
    /// data, 2026-10-09).
    pub localized: HashMap<u32, u32>,
    /// Each template's `FactionMarker` texture (`MarkerTextureName`, a name
    /// hash), by id: the badge the binocular screen shows for it (the 360
    /// code, 0x82443160).
    pub faction_markers: HashMap<u32, u32>,
    /// Each template's `_PropPhysics`, by id: the props that move when
    /// hit ([`crate::durability::prop_physics`]).
    pub prop_physics: HashMap<u32, crate::durability::PropPhysics>,
    /// The templates whose objects have a physics body, by id
    /// ([`crate::durability::physical`]).
    pub physical: HashSet<u32>,
    /// The templates whose objects take no decals (a `DisableDecals`
    /// component; from the 360 code, `Decal_Project` 0x821E59A8 gives up
    /// on them, table 0x83655974).
    pub no_decals: HashSet<u32>,
    /// The collision preset of each template whose objects aren't
    /// buildings, by id ([`crate::durability::presets`]).
    pub presets: HashMap<u32, crate::collision_layers::Preset>,
    /// Each template's gravity scale where it gives one, by id
    /// ([`crate::durability::gravity_scales`]).
    pub gravity_scales: HashMap<u32, f32>,
    /// How fast each template that says so sends its objects off, by id
    /// ([`crate::initial_velocity`]).
    pub initial_velocities: HashMap<u32, crate::initial_velocity::InitialVelocity>,
    /// Each template's `BoneCtrlWind` bones and angles, by id
    /// ([`crate::wind_sway::templates`]).
    pub wind: HashMap<u32, Vec<(u32, f32)>>,
    /// What each projectile does where it lands, by id
    /// ([`crate::durability::projectiles`]).
    pub projectiles: HashMap<u32, crate::durability::Projectile>,
    /// The soft dark patch under each model that has one, by model
    /// ([`crate::blob_shadow`]).
    pub blob_shadows: HashMap<u32, crate::blob_shadow::BlobShadow>,
    /// The one under every person, for a hero dressed in a model no
    /// template names ([`crate::blob_shadow::person`]).
    pub person_blob: Option<crate::blob_shadow::BlobShadow>,
    /// Each template's `ModifierKey` for its whole, by id: the damage
    /// table's row that says what each kind of damage does to its objects
    /// (`PropFragile`, `Prop`, `Fence`, `Car`, ...;
    /// [`crate::durability::modifier_keys`]).
    pub modifiers: HashMap<u32, u32>,
    /// Each template's `Buoyancy` record, by id (20 of them; the rest go
    /// by [`crate::durability::Buoyancy::default`]).
    pub buoyancy: HashMap<u32, crate::durability::Buoyancy>,
    /// Each `_PropPhysics` template's fake mass ratios, by id
    /// ([`crate::durability::FakeMass`]).
    pub fake_masses: HashMap<u32, crate::durability::FakeMass>,
    /// The game's damage table, if found.
    pub damage: Option<DamageTable>,
    /// The `DamageKey` people's templates give (name hash; 0 for none):
    /// the damage table's column a prop a person bumps into takes
    /// ([`crate::durability::person_key`]).
    pub person_key: u32,
    /// Each template's `DamageKey` (name hash), by id, where it names one
    /// ([`crate::durability::damage_keys`]).
    pub damage_keys: HashMap<u32, u32>,
    /// The particle and sound tables ([`crate::tuning::KeyTable`]).
    pub particle_table: Option<crate::tuning::KeyTable>,
    /// The decal table and the surface-by-damage table of decal keys
    /// (kind 5) ([`crate::decals`]).
    pub decal_table: Option<crate::decals::DecalTable>,
    pub decal_keys: Option<crate::decals::DecalKeys>,
    pub sound_table: Option<crate::tuning::KeyTable>,
    /// Each template's `ParticleKey`, by id.
    pub particle_keys: HashMap<u32, u32>,
    /// Every gun, thrown weapon and vehicle armament ([`crate::weapons`]).
    pub arms: crate::weapons::Arms,
    /// Each template's parts' health and the part that burns, by id
    /// ([`crate::vehicle_damage::read`]).
    pub part_healths: HashMap<u32, crate::vehicle_damage::PartHealths>,
    /// Each template's `NodeHealth` records, by id: what an object's node
    /// table is built from ([`crate::node_health::read`]).
    pub node_health: HashMap<u32, Vec<crate::node_health::NodeRecord>>,
    /// The mixer profile each person template's `ModelMixerProfile`
    /// names (`VZ Soldier`, `VZ Officer`: which of its model's parts it
    /// may wear, [`m2_assets::mixer`]), by name, lower case, where it
    /// names one; of twins by name, the lowest id's that names one.
    pub mixer_profiles: HashMap<String, u32>,
}

impl Templates {
    /// Each fighting template's `Ai` `Accuracy` and `Honorable`, by its
    /// name, lower case (of twins by name, the lowest id's).
    pub fn fighter_aims(&self) -> HashMap<String, (f32, f32)> {
        let mut ids: Vec<u32> = self.ai.keys().copied().collect();
        ids.sort_unstable_by(|a, b| b.cmp(a));
        ids.into_iter()
            .filter_map(|id| {
                let ai = &self.ai[&id];
                let name = self.names.get(&id)?.to_ascii_lowercase();
                Some((name, (ai.accuracy, ai.honorable)))
            })
            .collect()
    }

    /// The template an entity or template name (`M151 Softtop (VZ)
    /// 0x0012abcd`, `AMX30`) names, whatever its case.
    pub fn get(&self, name: &str) -> Option<&TemplateInfo> {
        self.by_name.get(&member_stem(name).to_ascii_lowercase())
    }

    /// Whether template `id` is an emplaced gun: it has the
    /// `Emplacedweapon` label (from samples, PC data 2026-10-10).
    pub fn emplaced(&self, id: u32) -> bool {
        self.leavings
            .labels
            .get(&id)
            .is_some_and(|l| l.contains(&name_hash("Emplacedweapon")))
    }

    /// [`emplaced`](Self::emplaced) for a gun to be put up as a prop: one
    /// no vehicle physics drives and no person's body walks, whatever AI
    /// its template carries (a crewed one's may: inferred).
    fn emplaced_prop(&self, id: u32) -> bool {
        self.emplaced(id)
            && self
                .by_id(id)
                .is_some_and(|(_, t)| t.vehicle.is_none() && !t.human)
    }

    /// How an entity named `name` (its template's name and an id), an
    /// instance of template `parent`, moves on its own: its name's
    /// template's motion, else its parent's.
    pub fn motion(&self, name: &str, parent: u32) -> Option<&PropMotion> {
        let stem = member_stem(name);
        self.motions
            .iter()
            .find(|(id, _)| {
                self.names
                    .get(id)
                    .is_some_and(|n| n.eq_ignore_ascii_case(stem))
            })
            .map(|(_, m)| m)
            .or_else(|| self.motions.get(&parent))
    }

    /// The id of the template an entity or template name names, whatever
    /// its case: of several so named, the lowest, so that it is the same
    /// every run.
    pub fn id(&self, name: &str) -> Option<u32> {
        self.ids(name).first().copied()
    }

    /// The ids of every template an entity or template name names,
    /// lowest first.
    ///
    /// Looked up in [`name_index`](Self::name_index) (port engineering:
    /// a scan of the 6,130 names took 8.5 us, and the game asks it for
    /// every vehicle every tick). Each id it gives is checked against
    /// `names`, so one renamed since gives none.
    pub fn ids(&self, name: &str) -> Vec<u32> {
        let stem = member_stem(name);
        let key = stem.to_ascii_lowercase();
        let found = self.name_index.get(&self.names, &key);
        found
            .into_iter()
            .filter(|id| {
                self.names
                    .get(id)
                    .is_some_and(|n| n.eq_ignore_ascii_case(stem))
            })
            .collect()
    }

    /// Who rides in vehicle template `name` (`M151 (MG) (GR)
    /// (DriverGunner)`): each seat's name and its rider's template name,
    /// as the template's `Rider` records say; empty for an empty vehicle.
    pub fn crew(&self, name: &str) -> Vec<(String, String)> {
        let Some(riders) = self.ids(name).into_iter().find_map(|id| {
            self.population
                .riders
                .get(&id)
                .or_else(|| self.population.riders.get(&(id & !TEMPLATE_BIT)))
        }) else {
            return Vec::new();
        };
        riders
            .iter()
            .filter_map(|&(seat, person)| {
                let (who, _) = self
                    .by_id(person)
                    .or_else(|| self.by_id(person | TEMPLATE_BIT))?;
                Some((crate::population::seat_name(seat), who.to_owned()))
            })
            .collect()
    }

    /// A `PopulationList` template's entries by its name
    /// (`VehList_Mar_Big_Act1`): each one's template name and weight, in
    /// the database's order; empty for a name that is no list.
    pub fn list(&self, name: &str) -> Vec<(String, f32)> {
        self.ids(name)
            .into_iter()
            .map(|id| self.list_of(id))
            .find(|l| !l.is_empty())
            .unwrap_or_default()
    }

    /// A `PopulationList` template's entries by its id, as
    /// [`list`](Self::list).
    pub fn list_of(&self, id: u32) -> Vec<(String, f32)> {
        let lists = &self.population.lists;
        let Some(entries) = lists
            .get(&id)
            .or_else(|| lists.get(&(id & !TEMPLATE_BIT)))
            .or_else(|| lists.get(&(id | TEMPLATE_BIT)))
        else {
            return Vec::new();
        };
        entries
            .iter()
            .filter_map(|&(t, w)| {
                let (name, _) = self.by_id(t).or_else(|| self.by_id(t | TEMPLATE_BIT))?;
                Some((name.to_owned(), w))
            })
            .collect()
    }

    /// A person the scripts make from template `name` (`Pg.Spawn`, as
    /// GurCon002 makes Mendez) as entity `entity`, standing at `position`
    /// facing `yaw` (about +y from +z, as the scripts give it), as a layer
    /// would place one; `None` when the template isn't a person's.
    pub fn scripted_spawn(
        &self,
        entity: u32,
        name: &str,
        position: Vec3,
        yaw: f32,
    ) -> Option<SpawnPoint> {
        let id = *self.ids(name).first()?;
        let (template, info) = self.by_id(id)?;
        let model = info.model.filter(|_| info.human)?;
        Some(SpawnPoint {
            entity,
            name: name.to_owned(),
            template: Some(template.to_owned()),
            position,
            rotation: Quat::from_rotation_y(yaw),
            route: Vec::new(),
            layer: None,
            static_layer: false,
            model: Some(model),
            list: Vec::new(),
            ai: self.ai.get(&id).copied(),
            gun: self.rifle_of(id).map(|(_, g)| g),
            launcher: self.launcher_of(id),
            cycle: None,
            path_count: 0,
            rules: None,
            distance: self.distance_of(id),
            owner_distance: self.distance_of(id),
        })
    }

    /// A prop the scripts make (`Pg.Spawn` of a template with a model that
    /// neither drives nor walks: PirCon004's `_global_containertransplant`
    /// organ boxes, put on its truck): placed as `entity`, at `position`
    /// turned `yaw`.
    pub fn scripted_prop(
        &self,
        entity: u32,
        name: &str,
        position: Vec3,
        yaw: f32,
    ) -> Option<ObjectPlacement> {
        // By its whole name too: a prop's template names start with `_`,
        // which an entity's stem drops.
        let id = self.id(name).or_else(|| {
            (self.names.iter())
                .filter(|(_, n)| n.eq_ignore_ascii_case(name))
                .map(|(&id, _)| id)
                .min()
        })?;
        let (_, info) = self.by_id(id)?;
        let model = info
            .model
            .filter(|_| info.vehicle.is_none() && !info.human)
            .filter(|_| !info.person || self.emplaced(id))?;
        Some(ObjectPlacement {
            entity,
            model,
            position,
            rotation: Quat::from_rotation_y(yaw),
            named: false,
            fade: None,
            template: id,
        })
    }

    /// The template with id `id` (an entity's parent): its name, and what
    /// the database says of it.
    pub fn by_id(&self, id: u32) -> Option<(&str, &TemplateInfo)> {
        let name = self.names.get(&id)?;
        let info = match self.infos.get(&id) {
            Some(info) => info,
            None => self.by_name.get(&name.to_ascii_lowercase())?,
        };
        Some((name, info))
    }

    /// The templates a vehicle may be, by its own template `name` (the
    /// mission's `AMX30 (Full)`) and else by its `model`'s templates
    /// (variants that share it), these lower case and by name.
    pub fn names_for(&self, name: &str, model: u32) -> Vec<String> {
        let mut by_model: Vec<String> = self
            .by_name
            .iter()
            .filter(|(_, t)| t.model == Some(model))
            .map(|(n, _)| n.clone())
            .collect();
        by_model.sort();
        let own = self.ids(name);
        own.iter()
            .filter_map(|id| self.names.get(id).cloned())
            .chain(by_model)
            .collect()
    }

    /// The string table keys of the names the game shows for what
    /// [`names_for`](Self::names_for) `name` and `model` give, in that
    /// order: the `LocalizedName`s of those templates that have one.
    pub fn localized_keys(&self, name: &str, model: u32) -> Vec<u32> {
        let mut keys = Vec::new();
        for id in self.names_for(name, model).iter().flat_map(|n| self.ids(n)) {
            if let Some(&k) = self.localized.get(&id)
                && !keys.contains(&k)
            {
                keys.push(k);
            }
        }
        keys
    }

    /// Template `name`'s `Health`, whatever its case: of several so
    /// named, the first that gives one.
    pub fn health(&self, name: &str) -> Option<f32> {
        self.ids(name)
            .iter()
            .find_map(|id| self.health.get(id).copied())
    }

    /// Template `name`'s swimming speeds (walk, jog, run, sprint),
    /// whatever its case.
    pub fn swim_speeds(&self, name: &str) -> Option<[f32; 4]> {
        self.ids(name)
            .iter()
            .find_map(|id| self.swim_speeds.get(id).copied())
    }

    /// Template `name`'s `CarryWalkSpeed` and `CarryJogSpeed`, whatever
    /// its case.
    pub fn carry_paces(&self, name: &str) -> Option<[f32; 2]> {
        self.ids(name)
            .iter()
            .find_map(|id| self.carry_paces.get(id).copied())
    }

    /// Template `name`'s `TossGetupSeconds`, whatever its case.
    pub fn toss_getup_seconds(&self, name: &str) -> Option<f32> {
        self.ids(name)
            .iter()
            .find_map(|id| self.toss_getup.get(id).copied())
    }

    /// Template `name`'s jump, gravity, turn and paces, whatever its case.
    pub fn human_motion(&self, name: &str) -> Option<crate::on_foot::HumanMotion> {
        self.ids(name)
            .iter()
            .find_map(|id| self.human_motion.get(id).copied())
    }

    /// Whether template `name` (whatever its case) has an `Ai` record: a
    /// person the game runs ([`crate::on_foot::swim::drowns`]).
    pub fn ai_run(&self, name: &str) -> bool {
        self.ids(name).iter().any(|id| self.ai.contains_key(id))
    }

    /// Template `name`'s walk, run and sprint speeds, whatever its case.
    pub fn speeds(&self, name: &str) -> Option<[f32; 3]> {
        self.ids(name)
            .iter()
            .find_map(|id| self.speeds.get(id).copied())
    }

    /// Template `name`'s `HumanAnimationSet` gender and character name
    /// (name hashes), whatever its case.
    pub fn animation_set(&self, name: &str) -> Option<(u32, u32)> {
        self.ids(name)
            .iter()
            .find_map(|id| self.human_sets.get(id).copied())
    }

    /// Template `name`'s face rig (a `facefxactor` asset's name hash),
    /// whatever its case.
    /// Item template `name`'s camera row
    /// ([`crate::pad_camera::camera_row`]), whatever its case.
    pub fn camera_row(&self, name: &str) -> Option<usize> {
        self.ids(name).iter().find_map(|id| {
            let &(category, yaw, _) = self.camera_modifiers.get(id)?;
            Some(crate::pad_camera::camera_row(category, yaw))
        })
    }

    /// Item template `name`'s aim-assist set
    /// ([`crate::aim_assist::pick`]), whatever its case.
    pub fn aim_assist_set(&self, name: &str) -> Option<usize> {
        self.ids(name)
            .iter()
            .find_map(|id| Some(self.camera_modifiers.get(id)?.2))
    }

    pub fn face_actor(&self, name: &str) -> Option<u32> {
        self.ids(name)
            .iter()
            .find_map(|id| self.face_actors.get(id).copied())
    }

    /// The rifle template `name` (a hero: `Jen`) is handed by its
    /// `EquipmentLink`s: the first that is a gun firing rounds (Jen's
    /// `Bullpup Rifle`, Mattias's `Assault Rifle`, Chris's `Carbine`; the
    /// RPG fires rockets), with its template's name.
    pub fn own_rifle(&self, name: &str) -> Option<(&str, HandGun)> {
        self.ids(name).iter().find_map(|&id| self.rifle_of(id))
    }

    /// The rifle template id `id`'s `EquipmentLink`s hand it, as
    /// [`own_rifle`](Self::own_rifle) finds it by name. A template handed
    /// no gun that fires while the trigger is held gets the first that
    /// fires rounds one shot a pull (gap-list sweep: 64 of the 257 people
    /// with an `Accuracy` carry only a pistol, the shotgun or a sniper
    /// rifle, and were played with the stand-in Assault Rifle); the
    /// heroes' lists all start with their rifle, so theirs is unchanged.
    pub fn rifle_of(&self, id: u32) -> Option<(&str, HandGun)> {
        let list = self.equipment.get(&id)?;
        let gun = list
            .iter()
            .find_map(|t| self.guns.get(t).copied())
            .or_else(|| {
                list.iter()
                    .filter_map(|t| self.arms.weapons.get(t))
                    .find(|w| {
                        w.semi
                            && w.rate_of_fire > 0.0
                            && w.flight() == crate::weapons::Flight::Round
                    })
                    .map(HandGun::from_spec)
            })?;
        Some((self.names.get(&gun.template)?.as_str(), gun))
    }

    /// The first launcher template id `id`'s `EquipmentLink`s hand it
    /// ([`crate::weapons::NpcLauncher`]): 33 of the 257 people with an
    /// `Accuracy` carry one.
    pub fn launcher_of(&self, id: u32) -> Option<crate::weapons::NpcLauncher> {
        self.equipment
            .get(&id)?
            .iter()
            .filter_map(|t| self.arms.weapons.get(t))
            .find_map(crate::weapons::NpcLauncher::of)
    }

    /// The gun template `name` (`Carbine`), whatever its case.
    pub fn gun(&self, name: &str) -> Option<HandGun> {
        self.ids(name)
            .iter()
            .find_map(|id| self.guns.get(id).copied())
    }

    /// What damage of kind `damage` (`Explosion`) does to a target of
    /// kind `target` (`Hero`), of the damage, by the game's damage table.
    pub fn damage_scale(&self, target: &str, damage: &str) -> Option<f32> {
        self.damage
            .as_ref()?
            .scale(name_hash(target), name_hash(damage))
    }

    /// The `Winch` of template `name` (a vehicle's own), else of the
    /// lowest id of `model`'s templates that have one (its variants:
    /// drivers, factions).
    pub fn winch_for(&self, name: &str, model: u32) -> Option<crate::winch::WinchParams> {
        self.ids(name)
            .iter()
            .find_map(|id| self.winches.get(id).copied())
            .or_else(|| {
                self.infos
                    .iter()
                    .filter(|(id, t)| t.model == Some(model) && self.winches.contains_key(id))
                    .map(|(&id, _)| id)
                    .min()
                    .and_then(|id| self.winches.get(&id).copied())
            })
    }

    /// The `_CarWheel`s of template `name` (an object's own), else of the
    /// lowest id of `model`'s templates that have them.
    pub fn car_wheels_for(&self, name: &str, model: u32) -> &[crate::tuning::CarWheel] {
        self.ids(name)
            .iter()
            .find_map(|id| self.car_wheels.get(id))
            .or_else(|| {
                self.infos
                    .iter()
                    .filter(|(id, t)| t.model == Some(model) && self.car_wheels.contains_key(id))
                    .map(|(&id, _)| id)
                    .min()
                    .and_then(|id| self.car_wheels.get(&id))
            })
            .map_or(&[], Vec::as_slice)
    }

    /// The `BoneCtrlFakeWheel`s of template `name` (an object's own), else
    /// of the lowest id of `model`'s templates that have them.
    pub fn fake_wheels_for(&self, name: &str, model: u32) -> &[crate::fake_wheel::FakeWheelRecord] {
        self.ids(name)
            .iter()
            .find_map(|id| self.fake_wheels.get(id))
            .or_else(|| {
                self.infos
                    .iter()
                    .filter(|(id, t)| t.model == Some(model) && self.fake_wheels.contains_key(id))
                    .map(|(&id, _)| id)
                    .min()
                    .and_then(|id| self.fake_wheels.get(&id))
            })
            .map_or(&[], Vec::as_slice)
    }

    /// The `ConnectPoint`s of template `name` (an object's own), else of
    /// the lowest id of `model`'s templates that have them.
    pub fn connect_points_for(&self, name: &str, model: u32) -> &[crate::winch::ConnectPoint] {
        self.ids(name)
            .iter()
            .find_map(|id| self.connect_points.get(id))
            .or_else(|| {
                self.infos
                    .iter()
                    .filter(|(id, t)| {
                        t.model == Some(model) && self.connect_points.contains_key(id)
                    })
                    .map(|(&id, _)| id)
                    .min()
                    .and_then(|id| self.connect_points.get(&id))
            })
            .map_or(&[], Vec::as_slice)
    }

    /// The tuning of template `name` (a vehicle's own, `AMX30 (Full)`),
    /// else of a template of its `model`
    /// ([`tuning_for_model`](Self::tuning_for_model)).
    /// Template `name`'s `Buoyancy` record, else the 360's defaults
    /// ([`crate::durability::Buoyancy::default`]).
    pub fn buoyancy_for(&self, name: &str) -> crate::durability::Buoyancy {
        self.ids(name)
            .iter()
            .find_map(|id| self.buoyancy.get(id).copied())
            .unwrap_or_default()
    }

    pub fn tuning_for(&self, name: &str, model: u32) -> Option<VehicleTuning> {
        self.ids(name)
            .iter()
            .find_map(|id| self.tuning.get(id).copied())
            .or_else(|| self.tuning_for_model(model))
    }

    /// The `HibernationControl` `Distance` of template `id`, else
    /// [`crate::population::HIBERNATION_DEFAULT`].
    pub fn distance_of(&self, id: u32) -> f32 {
        self.hibernation
            .get(&id)
            .copied()
            .unwrap_or(crate::population::HIBERNATION_DEFAULT)
    }

    /// The `Distance` of whom a spawner's `list` sends: its first's (a
    /// list's people all have the same in the island's data).
    pub fn list_distance(&self, list: &[(String, u32, f32)]) -> Option<f32> {
        let (name, model, _) = list.first()?;
        Some(self.hibernation_for(name, *model))
    }

    /// The `HibernationControl` `Distance` of template `name` (a vehicle's
    /// own), else of the lowest id of `model`'s templates that have one,
    /// else [`crate::population::HIBERNATION_DEFAULT`]. The island's
    /// vehicle templates give 100 to 400 m, most 200 or 250.
    pub fn hibernation_for(&self, name: &str, model: u32) -> f32 {
        self.ids(name)
            .iter()
            .find_map(|id| self.hibernation.get(id).copied())
            .or_else(|| {
                self.infos
                    .iter()
                    .filter(|(id, t)| t.model == Some(model) && self.hibernation.contains_key(id))
                    .map(|(&id, _)| id)
                    .min()
                    .and_then(|id| self.hibernation.get(&id).copied())
            })
            .unwrap_or(crate::population::HIBERNATION_DEFAULT)
    }

    /// The quality distances of template `name` (a vehicle's own), else of
    /// the lowest id of `model`'s templates that have them, else the
    /// defaults, as [`Self::hibernation_for`] finds the `Distance`.
    pub fn quality_for(&self, name: &str, model: u32) -> crate::population::QualityDistances {
        self.ids(name)
            .iter()
            .find_map(|id| self.quality.get(id).copied())
            .or_else(|| {
                self.infos
                    .iter()
                    .filter(|(id, t)| t.model == Some(model) && self.quality.contains_key(id))
                    .map(|(&id, _)| id)
                    .min()
                    .and_then(|id| self.quality.get(&id).copied())
            })
            .unwrap_or_default()
    }
    /// The water effects of template `name` (a vehicle's own), else of the
    /// lowest id of `model`'s templates that have them.
    pub fn water_effects_for(
        &self,
        name: &str,
        model: u32,
    ) -> &[crate::water_effects::WaterEffect] {
        self.ids(name)
            .iter()
            .find_map(|id| self.water_effects.get(id))
            .or_else(|| {
                self.infos
                    .iter()
                    .filter(|(id, t)| t.model == Some(model) && self.water_effects.contains_key(id))
                    .map(|(&id, _)| id)
                    .min()
                    .and_then(|id| self.water_effects.get(&id))
            })
            .map_or(&[], Vec::as_slice)
    }

    /// The exhausts of template `name` (a vehicle's own), else of the
    /// lowest id of `model`'s templates that have them.
    pub fn exhausts_for(&self, name: &str, model: u32) -> &[crate::vehicle_parts::Exhaust] {
        self.ids(name)
            .iter()
            .find_map(|id| self.exhausts.get(id))
            .or_else(|| {
                self.infos
                    .iter()
                    .filter(|(id, t)| t.model == Some(model) && self.exhausts.contains_key(id))
                    .map(|(&id, _)| id)
                    .min()
                    .and_then(|id| self.exhausts.get(&id))
            })
            .map_or(&[], Vec::as_slice)
    }

    /// The driver's points of template `name` (a vehicle's own), else of
    /// the first by name of `model`'s templates that give them.
    pub fn driver_points_for(&self, name: &str, model: u32) -> Option<crate::seats::DriverPoints> {
        if let Some(&p) = self
            .ids(name)
            .iter()
            .find_map(|id| self.driver_points.get(id))
        {
            return Some(p);
        }
        let mut ids: Vec<(String, u32)> = self
            .names
            .iter()
            .filter(|(_, n)| self.get(n).is_some_and(|t| t.model == Some(model)))
            .map(|(&id, n)| (n.to_ascii_lowercase(), id))
            .collect();
        ids.sort();
        ids.iter()
            .find_map(|(_, id)| self.driver_points.get(id).copied())
    }

    /// The seats and entrances of template `name` (a vehicle's own), else
    /// of the first by name of `model`'s templates that give them (as
    /// [`Self::driver_points_for`]).
    pub fn vehicle_seats_for(
        &self,
        name: &str,
        model: u32,
    ) -> Option<std::sync::Arc<crate::seats::VehicleSeats>> {
        if let Some(s) = self
            .ids(name)
            .iter()
            .find_map(|id| self.vehicle_seats.get(id))
        {
            return Some(s.clone());
        }
        let mut ids: Vec<(String, u32)> = self
            .names
            .iter()
            .filter(|(_, n)| self.get(n).is_some_and(|t| t.model == Some(model)))
            .map(|(&id, n)| (n.to_ascii_lowercase(), id))
            .collect();
        ids.sort();
        ids.iter()
            .find_map(|(_, id)| self.vehicle_seats.get(id).cloned())
    }

    /// The labels (name hashes) of template `name` (a vehicle's own), else
    /// of the first by name of `model`'s templates that has any (as
    /// [`Self::vehicle_seats_for`]).
    pub fn vehicle_labels_for(&self, name: &str, model: u32) -> Vec<u32> {
        let labels = |id: &u32| self.leavings.labels.get(id).filter(|l| !l.is_empty());
        if let Some(l) = self.ids(name).iter().find_map(labels) {
            return l.clone();
        }
        let mut ids: Vec<(String, u32)> = self
            .names
            .iter()
            .filter(|(_, n)| self.get(n).is_some_and(|t| t.model == Some(model)))
            .map(|(&id, n)| (n.to_ascii_lowercase(), id))
            .collect();
        ids.sort();
        ids.iter()
            .find_map(|(_, id)| labels(id).cloned())
            .unwrap_or_default()
    }

    /// The parts' health of template `name` (a vehicle's own), else of
    /// the first by name of `model`'s templates that give them.
    pub fn part_healths_for(
        &self,
        name: &str,
        model: u32,
    ) -> Option<&crate::vehicle_damage::PartHealths> {
        if let Some(p) = self
            .ids(name)
            .iter()
            .find_map(|id| self.part_healths.get(id))
        {
            return Some(p);
        }
        let mut ids: Vec<(String, u32)> = self
            .names
            .iter()
            .filter(|(_, n)| self.get(n).is_some_and(|t| t.model == Some(model)))
            .map(|(&id, n)| (n.to_ascii_lowercase(), id))
            .collect();
        ids.sort();
        ids.iter().find_map(|(_, id)| self.part_healths.get(id))
    }

    /// The armament of the vehicle labelled `name`, on `model`
    /// ([`Self::arming`]).
    pub fn armament_for(&self, name: &str, model: u32) -> Option<&crate::weapons::Armament> {
        match self.arming(name, model) {
            Arming::Own(a) | Arming::Variant(_, a) => Some(a),
            Arming::OwnNone | Arming::VariantsNone | Arming::VariantsDiffer | Arming::Unknown => {
                None
            }
        }
    }

    /// Whose weapons the vehicle labelled `name`, on `model`, has.
    ///
    /// A `name` that names a template has that template's own weapons, or
    /// none: variants share a model (the soft-top M151 and the gun
    /// ones), so a gun is never taken from another of them. A `name` that
    /// names no template (a model's texture label) could be any of
    /// `model`'s variants: it is given the armament of the first by name
    /// whose driver fires something, else of the first armed. A variant
    /// with no weapon speaks against that only if it has no seat that
    /// armament is fired from (a jeep without the gunner's seat); one
    /// that has such a seat, as every variant has the driver's, does not
    /// take a tank's cannon from the whole model.
    /// The variants are the templates with seats, ruins aside (those
    /// without seats too, if none has any).
    ///
    /// Inferred: a template's weapons are its own `PhysicalLink`s (the
    /// 360 code links a spawned template's children by its records,
    /// 0x82408C30; no borrowing from a model's other templates has been
    /// traced). Invented: everything about a label with no template, which
    /// the original does not have.
    pub fn arming(&self, name: &str, model: u32) -> Arming<'_> {
        let own = self.ids(name);
        if !own.is_empty() {
            return own
                .iter()
                .find_map(|id| self.arms.armaments.get(id))
                .map_or(Arming::OwnNone, Arming::Own);
        }
        let variants = self.variants(model);
        if variants.is_empty() {
            return Arming::Unknown;
        }
        let armament = |id: &u32| self.arms.armaments.get(id);
        let armed = || variants.iter().filter_map(|id| Some((*id, armament(id)?)));
        let driver = name_hash("seat_driver");
        let Some((id, pick)) = armed()
            .find(|(_, a)| !a.of_seat(driver).is_empty())
            .or_else(|| armed().next())
        else {
            return Arming::VariantsNone;
        };
        let could_fire = |id: &u32| {
            let seats = self.vehicle_seats.get(id);
            pick.seats.iter().any(|(seat, links)| {
                !links.is_empty()
                    && (*seat == driver || seats.is_some_and(|s| s.seat(*seat).is_some()))
            })
        };
        if variants
            .iter()
            .all(|id| armament(id).is_some() || could_fire(id))
        {
            Arming::Variant(id, pick)
        } else {
            Arming::VariantsDiffer
        }
    }

    /// The templates a vehicle on `model` with no template of its own may
    /// be, by name: the model's vehicle templates with seats, ruins aside
    /// (those without seats too, if none has any).
    fn variants(&self, model: u32) -> Vec<u32> {
        let mut ids: Vec<(String, u32)> = self
            .names
            .iter()
            .filter(|(id, n)| {
                !self.ruined.contains(id)
                    && self
                        .get(n)
                        .is_some_and(|t| t.model == Some(model) && t.vehicle.is_some())
            })
            .map(|(&id, n)| (n.to_ascii_lowercase(), id))
            .collect();
        ids.sort();
        let seated = |id: &u32| self.vehicle_seats.contains_key(id);
        if ids.iter().any(|(_, id)| seated(id)) {
            ids.retain(|(_, id)| seated(id));
        }
        ids.into_iter().map(|(_, id)| id).collect()
    }

    /// `spec` with the weapons [`Self::arming`] gives it. One whose
    /// templates were read and give it none is marked
    /// [`unarmed`](crate::VehicleSpec::unarmed), so that no stand-in gun
    /// fires for it; one no template describes is not.
    ///
    /// An unarmed one also loses a main gun its label's own template did
    /// not give: [`Self::tuning_for`] takes the tuning of another template
    /// of the model when the label names none, or one with no tuning of
    /// its own, and that may be a gun variant's.
    pub fn arm(&self, spec: crate::VehicleSpec) -> crate::VehicleSpec {
        let arming = self.arming(&spec.label, spec.model);
        let arm = self.armament_for(&spec.label, spec.model);
        let mut spec = spec.armed_with(arm, &self.arms);
        spec.unarmed = arm.is_none() && !matches!(arming, Arming::Unknown);
        // The tuning `tuning_for` finds first, if it is the label's own.
        let own = (self.ids(&spec.label).iter()).find_map(|id| self.tuning.get(id));
        if spec.unarmed && own.is_none_or(|t| t.gun.is_none()) {
            spec.tuning.gun = None;
        }
        spec
    }

    /// One log line on `spec`'s guns: its template, whose armament it was
    /// given or why it was refused one, and what it can fire.
    pub fn arming_report(&self, spec: &crate::VehicleSpec) -> String {
        let name = |id: &u32| match self.names.get(id) {
            Some(n) => format!("{n} ({id:08x})"),
            None => format!("{id:08x}"),
        };
        let list = |ids: &[u32]| ids.iter().map(name).collect::<Vec<_>>().join(", ");
        let own = self.ids(&spec.label);
        let template = if own.is_empty() {
            "none of that name".to_owned()
        } else {
            list(&own)
        };
        let variants = || {
            let (armed, bare): (Vec<u32>, Vec<u32>) = self
                .variants(spec.model)
                .into_iter()
                .partition(|id| self.arms.armaments.contains_key(id));
            format!("armed: [{}], not: [{}]", list(&armed), list(&bare))
        };
        let verdict = match self.arming(&spec.label, spec.model) {
            Arming::Own(_) => "given its template's own".to_owned(),
            Arming::OwnNone => format!(
                "refused, its template links no weapon (its model's templates {})",
                variants()
            ),
            Arming::Variant(id, _) => {
                format!(
                    "given that of {} (its model's templates {})",
                    name(&id),
                    variants()
                )
            }
            Arming::VariantsNone | Arming::VariantsDiffer => {
                format!("refused (its model's templates {})", variants())
            }
            Arming::Unknown => {
                "no template of its model read, stand-in gun if it has a muzzle".into()
            }
        };
        let mounts: Vec<String> = spec
            .armed
            .iter()
            .map(|m| format!("{} (seat {:08x})", m.weapon.name, m.seat))
            .collect();
        let main = spec.tuning.gun.map_or("none".to_owned(), |g| {
            let weapon = self.arms.weapons.get(&g.weapon);
            weapon.map_or_else(|| format!("{:08x}", g.weapon), |w| w.name.clone())
        });
        format!(
            "armament: {} (model {:08x}): template {template}; {verdict}; mounts [{}], main gun {main}; gun and crosshair: {}",
            spec.label,
            spec.model,
            mounts.join(", "),
            if spec.has_gun() { "yes" } else { "no" }
        )
    }

    /// The tuning of a template of `model`: a model's templates are
    /// variants that share it (the AMX-30's with and without a driver,
    /// for the scripts or the player; an anti-aircraft tank on a tank's
    /// hull). The first by name with a main turret, else with a turret,
    /// else with any.
    pub fn tuning_for_model(&self, model: u32) -> Option<VehicleTuning> {
        let mut ids: Vec<(String, u32)> = self
            .names
            .iter()
            .filter(|(_, n)| self.get(n).is_some_and(|t| t.model == Some(model)))
            .map(|(&id, n)| (n.to_ascii_lowercase(), id))
            .collect();
        ids.sort();
        let tunings: Vec<VehicleTuning> = ids
            .iter()
            .filter_map(|(_, id)| self.tuning.get(id).copied())
            .collect();
        tunings
            .iter()
            .find(|t| t.turret.is_some_and(|t| t.main))
            .or_else(|| tunings.iter().find(|t| t.turret.is_some()))
            .or(tunings.first())
            .copied()
    }

    /// The engine sound bank most templates of `model` use (a model's
    /// templates are variants: drivers, guns, factions).
    pub fn engine_for_model(&self, model: u32) -> Option<u32> {
        let mut counts: HashMap<u32, usize> = HashMap::new();
        for t in self.by_name.values().filter(|t| t.model == Some(model)) {
            if let Some(bank) = t.engine {
                *counts.entry(bank).or_default() += 1;
            }
        }
        counts
            .into_iter()
            .max_by_key(|&(bank, n)| (n, std::cmp::Reverse(bank)))
            .map(|(bank, _)| bank)
    }

    /// The AI's class of the driver of a vehicle of `model`
    /// ([`crate::vehicle_class`]): that of most of the model's templates
    /// that have one, else [`crate::vehicle_class::OTHER`].
    pub fn vehicle_class_for_model(&self, model: u32) -> u8 {
        let mut counts: HashMap<u8, usize> = HashMap::new();
        for (id, t) in &self.infos {
            if t.model == Some(model)
                && let Some(&c) = self.vehicle_classes.get(id)
            {
                *counts.entry(c).or_default() += 1;
            }
        }
        counts
            .into_iter()
            .max_by_key(|&(class, n)| (n, std::cmp::Reverse(class)))
            .map_or(crate::vehicle_class::OTHER, |(class, _)| class)
    }

    /// The engine sounds' gears of a vehicle of `model`: those of its
    /// [`engine_set_for_model`](Self::engine_set_for_model), as the 360
    /// fetches them by the entity's sound set ([`crate::sound_gears`]).
    pub fn sound_gearbox_for_model(&self, model: u32) -> Option<&crate::sound_gears::SoundGearbox> {
        self.sound_gears.get(&self.engine_set_for_model(model)?)
    }

    /// The sound set most templates of `model` with an engine name in
    /// their `SoundEffect` ([`crate::spawn_sound::SpawnSound::engine`]):
    /// the set its engine's start and stop are heard from.
    pub fn engine_set_for_model(&self, model: u32) -> Option<u32> {
        let mut counts: HashMap<u32, usize> = HashMap::new();
        for (id, t) in &self.infos {
            if t.model != Some(model) {
                continue;
            }
            if let Some(s) = self.spawn_sounds.get(id).filter(|s| s.engine && s.set != 0) {
                *counts.entry(s.set).or_default() += 1;
            }
        }
        counts
            .into_iter()
            .max_by_key(|&(set, n)| (n, std::cmp::Reverse(set)))
            .map(|(set, _)| set)
    }
}

impl Templates {
    /// Reads the one template database asset, if the archive has it, and
    /// the outdoor atmosphere it holds.
    pub fn read<R: Read + Seek>(
        source: &mut AssetSource<R>,
        models: &HashSet<u32>,
    ) -> (Self, Option<Atmosphere>) {
        let index = source.archive().index();
        let Some(hash) = index
            .assets()
            .iter()
            .find(|a| index.type_hash(a) == TEMPLATE_DB_TYPE)
            .map(|a| a.name_hash)
        else {
            return Default::default();
        };
        let Ok(data) = source.asset(hash, TEMPLATE_DB_TYPE) else {
            return Default::default();
        };
        let Ok(db) = Layer::parse(&data) else {
            return Default::default();
        };
        let atmosphere = Atmosphere::read(&db, "Default");
        let spawn_sounds = crate::spawn_sound::read(&db);
        let sound_gears = source
            .asset(
                crate::sound_gears::SOUND_GEARS,
                m2_assets::animation_table::ANIMATION_TABLE_TYPE,
            )
            .ok()
            .and_then(|d| m2_assets::animation_table::AnimationTable::parse(&d).ok())
            .map(|t| {
                crate::sound_gears::SoundGearbox::read_all(
                    &t,
                    spawn_sounds.values().filter(|s| s.engine).map(|s| s.set),
                )
            })
            .unwrap_or_default();
        let damage = source
            .asset(name_hash(DAMAGE_TABLE), DAMAGE_TABLE_TYPE)
            .ok()
            .and_then(|d| DamageTable::parse(&d));
        let key_table = |source: &mut AssetSource<R>, name: &str| {
            source
                .asset(name_hash(name), DAMAGE_TABLE_TYPE)
                .ok()
                .and_then(|d| crate::tuning::KeyTable::parse(&d))
        };
        let particle_table = key_table(source, crate::tuning::PARTICLE_TABLE);
        let sound_table = key_table(source, crate::tuning::SOUND_TABLE);
        // The decal tables are found by type: the decal table is the only
        // asset of its type; the decal keys the key table of kind 5.
        let (decal_assets, key_assets): (Vec<u32>, Vec<u32>) = {
            let index = source.archive().index();
            let of = |t: u32| -> Vec<u32> {
                index
                    .assets()
                    .iter()
                    .filter(|a| index.type_hash(a) == t)
                    .map(|a| a.name_hash)
                    .collect()
            };
            (of(crate::decals::DECAL_TABLE_TYPE), of(DAMAGE_TABLE_TYPE))
        };
        let decal_table = decal_assets.iter().find_map(|&h| {
            source
                .asset(h, crate::decals::DECAL_TABLE_TYPE)
                .ok()
                .and_then(|d| crate::decals::DecalTable::parse(&d))
        });
        let decal_keys = key_assets.iter().find_map(|&h| {
            source
                .asset(h, DAMAGE_TABLE_TYPE)
                .ok()
                .and_then(|d| crate::decals::DecalKeys::parse(&d))
                .filter(|k| k.kind == 5)
        });
        let chatter_of = crate::chatter_lines::chatter_sets(&db);
        let voices = source
            .asset(
                crate::chatter_lines::VOICES_TABLE,
                m2_assets::animation_table::ANIMATION_TABLE_TYPE,
            )
            .ok()
            .and_then(|d| m2_assets::animation_table::AnimationTable::parse(&d).ok())
            .and_then(|t| crate::chatter_lines::VoicesByLook::from_table(&t))
            .unwrap_or_default();
        if voices.is_empty() {
            eprintln!("voice: no table of voices by looks; only a template's own is heard");
        }
        let chatter_tables: HashMap<u32, m2_assets::chatter::ChatterTable> = chatter_of
            .values()
            .copied()
            .chain(voices.tables())
            .collect::<HashSet<u32>>()
            .into_iter()
            .filter_map(|h| {
                let data = source
                    .asset(h, m2_assets::chatter::CHATTER_TABLE_TYPE)
                    .ok()?;
                Some((h, m2_assets::chatter::ChatterTable::parse(&data).ok()?))
            })
            .collect();
        let blobs = crate::blob_shadow::templates(&db);
        let model_of = db.hashes("ModelName");
        let engines = engine_banks(&db);
        let mut kinds: HashMap<u32, VehicleKind> = HashMap::new();
        for (component, kind) in [
            ("_CarPhysicsV2", VehicleKind::Car),
            ("_TankPhysics", VehicleKind::Tank),
            ("_BoatPhysics", VehicleKind::Boat),
            ("_HelicopterPhysics", VehicleKind::Helicopter),
        ] {
            let Some(c) = db.component(component) else {
                continue;
            };
            for (id, _) in c.records().unwrap_or_default() {
                kinds.insert(id, kind);
            }
        }
        let carrying = |component: &str| -> HashSet<u32> {
            db.component(component)
                .and_then(|c| c.records())
                .unwrap_or_default()
                .into_iter()
                .map(|(id, _)| id)
                .collect()
        };
        let humans = carrying(PERSON);
        let minds: HashSet<u32> = PERSON_AI.iter().flat_map(|c| carrying(c)).collect();
        let names = db.names();
        let infos: HashMap<u32, TemplateInfo> = names
            .keys()
            .map(|&id| {
                let vehicle = kinds.get(&id).copied();
                (
                    id,
                    TemplateInfo {
                        // Cut models come back as their stand-ins.
                        model: model_of
                            .get(&id)
                            .and_then(|&m| crate::standin::resolve(m, models)),
                        vehicle,
                        engine: engines.get(&id).copied(),
                        person: humans.contains(&id) || (minds.contains(&id) && vehicle.is_none()),
                        human: humans.contains(&id),
                    },
                )
            })
            .collect();
        // Of twins by name, the lowest id's (inserted last) stands, as in
        // `id`.
        let mut order: Vec<(u32, &str)> = names.iter().map(|(&id, &n)| (id, n)).collect();
        order.sort_unstable_by_key(|&(id, _)| std::cmp::Reverse(id));
        let profiles = db.hashes("ModelMixerProfile");
        let mut templates = Self {
            by_name: order
                .iter()
                .map(|&(id, name)| (name.to_ascii_lowercase(), infos[&id]))
                .collect(),
            mixer_profiles: order
                .iter()
                .filter_map(|&(id, name)| {
                    let p = profiles.get(&id).copied().filter(|&p| p != 0)?;
                    Some((name.to_ascii_lowercase(), p))
                })
                .collect(),
            infos,
            piece_masses: crate::durability::piece_masses(&db, &names),
            touch_breakers: crate::touch_break::touch_breakers(&db),
            uncrushable: crate::touch_break::uncrushable(&db),
            create_keys: crate::part_runner::create_keys(&db),
            debris_masses: {
                let t = crate::tuning::Table::new(&db, "_DebrisPhysics");
                let mass = m2_assets::name_hash("Mass");
                t.templates()
                    .filter_map(|id| {
                        let kg = t.float(t.of_template(id).first()?, mass)?;
                        let n = names.get(&id)?;
                        (kg > 0.0).then(|| (m2_assets::name_hash(n), kg))
                    })
                    .collect()
            },
            crushers: {
                let by_id = crate::crush::crusher_modifiers(&db);
                let by_name = by_id
                    .iter()
                    .filter_map(|(id, &m)| Some((m2_assets::name_hash(names.get(id)?), m)))
                    .collect();
                (by_id, by_name)
            },
            debris_fudges: crate::durability::explosion_fudges(&db)
                .into_iter()
                .filter_map(|(id, k)| Some((m2_assets::name_hash(names.get(&id)?), k)))
                .collect(),
            name_hashes: std::sync::Arc::new(
                names.values().map(|n| m2_assets::name_hash(n)).collect(),
            ),
            explosion_fudges: crate::durability::explosion_fudges(&db),
            names: names
                .into_iter()
                .map(|(id, name)| (id, name.to_owned()))
                .collect(),
            name_index: NameIndex::default(),
            tuning: crate::tuning::read(&db, damage.as_ref()),
            lights: crate::lights::read(&db),
            links: crate::lights::links(&db),
            ai_hints: crate::path_search::read_hints(&db),
            part_healths: crate::vehicle_damage::read(&db),
            node_health: crate::node_health::read(&db),
            leavings: crate::pickup::read(&db),
            ruined: ruined(&db),
            trees: labelled(&db, TREE_LABEL),
            fourth_pool: labelled(&db, crate::disposer::FOURTH_POOL_LABEL),
            motions: crate::motion::read_templates(&db),
            population: crate::population::Population::read(&db),
            ai: crate::ai::read(&db),
            relations: crate::ai::relations(&db),
            stimulus_modifiers: crate::ai::stimulus_modifiers(&db),
            audibilities: crate::ai::audibilities(&db),
            faction_values: crate::infractions::faction_values(&db),
            chatter_tables,
            voices,
            chatter_of,
            durability: crate::durability::read(&db),
            explosions: crate::durability::explosions(&db),
            fires: crate::fire::read(&db),
            flammable: crate::fire::flammable(&db),
            hijack: crate::hijack::read(&db),
            music_sources: crate::music_source::read(&db),
            spawn_sounds,
            sound_gears,
            lane_directions: crate::population::lane_directions(&db),
            vehicle_classes: crate::vehicle_class::read(&db),
            exhausts: crate::vehicle_parts::read(&db),
            alarm_parts: crate::vehicle_parts::alarm_parts(&db),
            alarm_spins: crate::bone_spin::alarm_spins(&db),
            water_effects: crate::water_effects::read(&db),
            winches: crate::winch::read(&db),
            connect_points: crate::winch::connect_points(&db),
            car_wheels: crate::tuning::car_wheels(&db),
            fake_wheels: crate::fake_wheel::read(&db),
            model_emitters: crate::vehicle_parts::model_emitters(&db),
            effect_models: crate::vehicle_parts::effect_models(&db)
                .into_iter()
                .filter_map(|(name, model, emitter, fx)| {
                    let data = source.asset(fx, m2_assets::effect::EFFECT_TYPE).ok()?;
                    let fx = m2_assets::effect::parse(&data).ok()?;
                    Some((
                        name,
                        crate::vehicle_parts::ModelEmitter::of(&fx, emitter, model)?,
                    ))
                })
                .collect(),
            hibernation: db
                .component("HibernationControl")
                .map(|c| crate::population::hibernation(c))
                .unwrap_or_default(),
            hibernation_deletes: db
                .component("HibernationControl")
                .map(|c| crate::population::hibernation_deletes(c))
                .unwrap_or_default(),
            anchors: db
                .component("Anchor")
                .map(crate::population::anchor_dists)
                .unwrap_or_default(),
            anchor_resets: db
                .component("Anchor")
                .map(crate::population::anchor_resets)
                .unwrap_or_default(),
            quality: db
                .component("HibernationControl")
                .map(|c| crate::population::quality_distances(c))
                .unwrap_or_default(),
            terrain_fades: db
                .component("TerrainFade")
                .map(terrain_fades)
                .unwrap_or_default(),
            grapple: crate::grapple::read(&db),
            entrance_points: crate::hijack::entrance_points(&db),
            driver_points: crate::seats::read(&db),
            vehicle_seats: crate::seats::read_vehicles(&db)
                .into_iter()
                .map(|(id, s)| (id, std::sync::Arc::new(s)))
                .collect(),
            social_use: crate::social_use::read(&db),
            animation_sets: crate::hijack::animation_sets(&db),
            ordnance: crate::ordnance::read(&db),
            effects: crate::particles::template_effects(&db),
            effect_runs: crate::particles::template_runs(&db),
            lod_bands: crate::particles::lod_bands(&db),
            crashable: crate::durability::crashable(&db),
            crash_parts: crate::durability::crash_parts(&db),
            sound_keys: crate::durability::sound_keys(&db),
            prop_physics: crate::durability::prop_physics(&db),
            physical: crate::durability::physical(&db),
            no_decals: db
                .component("DisableDecals")
                .and_then(|c| c.records())
                .unwrap_or_default()
                .into_iter()
                .map(|(id, _)| id)
                .collect(),
            presets: crate::durability::presets(&db),
            gravity_scales: crate::durability::gravity_scales(&db),
            initial_velocities: crate::initial_velocity::read(&db),
            wind: crate::wind_sway::templates(&db),
            projectiles: crate::durability::projectiles(&db),
            blob_shadows: crate::blob_shadow::by_model(&blobs, &model_of),
            person_blob: crate::blob_shadow::person(
                &blobs,
                crate::tuning::human_physics(&db).keys(),
            ),
            modifiers: crate::durability::modifier_keys(&db),
            buoyancy: crate::durability::buoyancy(&db),
            fake_masses: crate::durability::fake_masses(&db),
            person_key: crate::durability::person_key(&db),
            damage_keys: crate::durability::damage_keys(&db),
            health: crate::tuning::healths(&db),
            speeds: crate::tuning::human_speeds(&db),
            swim_speeds: crate::tuning::human_swim_speeds(&db),
            carry_paces: crate::tuning::human_carry_paces(&db),
            human_motion: crate::tuning::human_motion(&db),
            toss_getup: crate::tuning::toss_getup_seconds(&db),
            cover_hints: crate::tuning::cover_hints(&db),
            human_sets: crate::tuning::human_animation_sets(&db),
            face_actors: crate::tuning::face_actors(&db),
            camera_modifiers: crate::tuning::camera_modifiers(&db),
            turret_cameras: crate::tuning::turret_cameras(&db),
            guns: crate::tuning::hand_guns(&db),
            equipment: crate::tuning::equipment(&db),
            primaries: crate::tuning::primaries(&db),
            arms: crate::weapons::read(&db),
            localized: localized_names(&db),
            faction_markers: faction_markers(&db),
            damage,
            particle_table,
            decal_table,
            decal_keys,
            sound_table,
            particle_keys: crate::durability::particle_keys(&db),
            blast_scripts: HashMap::new(),
        };
        for (id, script) in db.hashes("ObjectScript") {
            if let Ok(chunk) = source.asset(script, SCRIPT_TYPE) {
                templates.blast_scripts.insert(id, chunk);
            }
        }
        crate::standin::add_supply_drops(&mut templates);
        crate::standin::arm_the_osprey(&mut templates);
        (templates, atmosphere)
    }
}

/// Each template's `FactionMarker` texture, by id, where it gives one.
fn faction_markers(db: &Layer<'_>) -> HashMap<u32, u32> {
    let t = crate::tuning::Table::new(db, "FactionMarker");
    let field = name_hash("MarkerTextureName");
    t.templates()
        .filter_map(|id| {
            let texture = t.word(t.of_template(id).first()?, field)?;
            (texture != 0).then_some((id, texture))
        })
        .collect()
}

/// Each template's `LocalizedName` key (its field `kEy`, a name hash),
/// by id, where it gives one.
fn localized_names(db: &Layer<'_>) -> HashMap<u32, u32> {
    let t = crate::tuning::Table::new(db, "LocalizedName");
    let field = name_hash("kEy");
    t.templates()
        .filter_map(|id| {
            let key = t.word(t.of_template(id).first()?, field)?;
            (key != 0).then_some((id, key))
        })
        .collect()
}

/// The templates whose `Health` is 0 (its first field, an f32).
/// `Label`'s field: the label's name hash.
const LABEL_FIELD: u32 = 0xfd08_4cce;

/// The label `tree` (`name_hash("tree")`), which the 360's landing-spot
/// search looks for (0x822CDB60 compares 0x71246D6D).
pub const TREE_LABEL: u32 = 0x7124_6d6d;

/// The templates with a `Label` record named `label`, by id.
fn labelled(db: &Layer<'_>, label: u32) -> HashSet<u32> {
    let Some(c) = db.component("Label") else {
        return HashSet::new();
    };
    let at = c
        .fields
        .iter()
        .find(|f| f.name_hash == LABEL_FIELD)
        .map_or(0, |f| usize::from(f.offset));
    c.records()
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, r)| r.get(at..at + 4) == Some(&label.to_le_bytes()[..]))
        .map(|(id, _)| id)
        .collect()
}

fn ruined(db: &Layer<'_>) -> HashSet<u32> {
    db.component("Health")
        .and_then(|c| c.records())
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, r)| r.get(..4) == Some(&[0; 4][..]))
        .map(|(id, _)| id)
        .collect()
}

/// Each template's engine sound bank: the `SoundEffect` field that names
/// one, where it isn't zero.
fn engine_banks(db: &Layer<'_>) -> HashMap<u32, u32> {
    let Some(c) = db.component("SoundEffect") else {
        return HashMap::new();
    };
    let Some(at) = c
        .fields
        .iter()
        .find(|f| f.name_hash == ENGINE_BANK_FIELD)
        .map(|f| usize::from(f.offset))
    else {
        return HashMap::new();
    };
    c.records()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(id, r)| {
            let b = r.get(at..at + 4)?;
            let bank = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            (bank != 0).then_some((id, bank))
        })
        .collect()
}

/// Components of people and vehicles, which a state layer's models
/// leave to the game.
const NOT_PROPS: [&str; 5] = ["Ai", "AiPatrol", "Rider", "_TankPhysics", "PopulationFlow"];

/// Of [`NOT_PROPS`], those a crewed emplaced gun may carry and still be a
/// thing that stands there. From the 360 code: the layer loader makes each
/// entity once with its template's physics (0x823E6AB8 -> 0x82408C30), its
/// other components on top; a crew or a mind takes no body from it.
const CREW: [&str; 3] = ["Ai", "AiPatrol", "Rider"];

/// The scripts keep what they don't need yet about 40 km under the island:
/// below this height it isn't placed.
const HIDDEN_BELOW: f32 = -1000.0;

/// Components whose entities are never a template placement: roads,
/// paths, regions, lights, sounds and such.
///
/// Not `PopulationSimpleSpawner`: a spawner may stand in a model of its
/// own, its template's (an outpost's guard tower and the defender made on
/// it, `_ocoutpost_guardtower`). From the 360 code: the layer loader makes
/// each entity once with its template's physics (0x823E6AB8 ->
/// 0x82408C30 -> the template's physics creator), its spawner one more
/// component of it. From samples: OilCon050's two tower posts
/// (`PointTraffic_OC_Soldiers` 0x13c335, 0x13c336) stand 7.3 m up on
/// two of `vz_state_oc_depot`'s 26 towers, none of which had a model here,
/// so the soldiers made there fell to their deaths over and over.
const NOT_TEMPLATES: [&str; 15] = [
    "Road",
    "RoadIntersection",
    "Path",
    "LineRegion",
    "PointLocation",
    "LightObject",
    "ScrubObject",
    "TerrainObject",
    "LowResTerrainObject",
    "PopulationDensity",
    "MusicRegion",
    "MusicSource",
    "SoundAmbience",
    "AtmosphereBase",
    "LandingZone",
];

/// Whether an entity named `stem` or its template `id` is an emplaced gun
/// going by its name (`Emplaced ZU23 (Driver)`): for the log only.
fn is_emplaced_name(templates: &Templates, stem: &str, id: u32) -> bool {
    let named = |n: &str| {
        n.get(..9)
            .is_some_and(|s| s.eq_ignore_ascii_case("emplaced "))
    };
    named(stem) || templates.by_id(id).is_some_and(|(n, _)| named(n))
}

/// Whether a state layer's entity with component `c` (one of
/// [`NOT_TEMPLATES`] or [`NOT_PROPS`]) is left out of its models for it:
/// all are but a junction that blows up (`destructible`: it has a
/// `DestructionLink`), a bridge's segment.
fn leaves_out(c: &str, destructible: bool) -> bool {
    !(c == "RoadIntersection" && destructible)
}

/// A place the game starts or puts the player: the static layers'
/// `<name>_Start<n>` entities, such as each headquarters'
/// `Starter_<hq>_Start1` and each contract's `<contract>_Start1`
/// (`PmcCon001_Start1`, where the scripts put the player after the first
/// contract).
#[derive(Clone, Debug, PartialEq)]
pub struct StartPoint {
    /// The entity's name without its id (`Starter_Pmc_Start1`).
    pub name: String,
    pub position: Vec3,
    pub rotation: Quat,
}

/// A spawner of vehicles a layer places: a `PointTraffic_*` roadblock
/// or a `PathSpawner_*`, which spawns from its list every so often while
/// the player is near; what it spawns drives its patrol path, if it has
/// one, or stands where it is.
#[derive(Clone, Debug, PartialEq)]
pub struct TrafficPoint {
    pub entity: u32,
    /// The entity's name without its id (`PointTraffic_MaracaiboVZ`).
    pub name: String,
    pub position: Vec3,
    pub rotation: Quat,
    /// The layer it is in, by name hash: a state layer, or one of the
    /// static sub-layers `layers_static` holds (`vz_mar_village`), which
    /// the game loads by name too. `None`: no layer known (it stands).
    pub layer: Option<u32>,
    /// Its layer is one of `layers_static`'s, not a mission's state layer.
    pub static_layer: bool,
    pub spawner: crate::population::Spawner,
    /// The `HibernationControl` `Distance` the spawner's own entity wakes
    /// by, metres: the 360 starts a spawner as its owner wakes and stops it
    /// as it sleeps (`Spawners_FrameStep` 0x82243BB0).
    pub owner_distance: f32,
    /// A vehicle the layer places on its own patrol, not a spawner's: it
    /// is in no spawner list.
    pub placed: bool,
    /// What it spawns: template names that drive, with their weights.
    pub vehicles: Vec<(String, f32)>,
    /// Its patrol path in the world (the path entity its `AiPatrol`
    /// names, else its own `Path`); empty: it stands.
    pub route: Vec<Vec3>,
    /// `AiPatrol`'s `Haste` (0.175 to 0.35 on the install).
    pub haste: Option<f32>,
}

impl TrafficPoint {
    /// How near the player must be for it to send, flat metres: within
    /// 1.2 x its owner's `Distance` (its owner is asleep beyond that), and
    /// within its `ActiveRadius` where its radius type asks that (1 to 4,
    /// [`crate::spawner_look::in_radius`]). Field 56 is no reach: it is
    /// the leash (`Spawner_OccupantGone` 0x82243320).
    pub fn reach(&self) -> f32 {
        let wake = self.owner_distance * crate::population::HIBERNATION_WAKE;
        match self.spawner.looks.radius_type {
            1..=4 => wake.min(self.spawner.active_radius),
            _ => wake,
        }
    }
}

/// The patrol order a layer gives a car or a tank it places: the entity's
/// own `AiPatrol` record, as a boat's (a [`TrafficPoint`] that is
/// `placed`). The vehicle itself is put out by the layers or the scripts;
/// this only says where it drives.
///
/// From the 360 code: a mind takes its patrol from the `AiPatrol` store
/// (0x83652584, `Goals_SetPatrol` 0x822D0AD0;
/// docs/fidelity/ai-vehicle-following.md). Inferred: a car's or a tank's
/// record is used as a boat's is; the read on a vehicle's own entity isn't
/// traced. From samples: PmcCon003's `PMC003_AMX_01`, an
/// `AMX30 Elite (Driver)`, carries one.
#[derive(Clone, Debug, PartialEq)]
pub struct VehiclePatrol {
    /// The path entity it names (0: none, its own `Path` then).
    pub path: u32,
    /// Its path in the world; empty when none was found.
    pub route: Vec<Vec3>,
    /// Its `Haste`.
    pub haste: f32,
}

/// A person a layer places: a soldier at a post or on a patrol route,
/// from the `PopulationSimpleSpawner`, `Ai` and `AiPatrol` components.
#[derive(Clone, Debug, PartialEq)]
pub struct SpawnPoint {
    pub entity: u32,
    /// The entity's name (`VZ Soldier 03`, `vza_beachguard_1`, ...).
    pub name: String,
    /// The name of the template it is an instance of (`VZ Soldier`), if
    /// the database has it: what a renamed entity's name no longer says.
    pub template: Option<String>,
    pub position: Vec3,
    pub rotation: Quat,
    /// The patrol route its `AiPatrol` names, world space; empty for a
    /// post.
    pub route: Vec<Vec3>,
    /// The layer placing it, by name hash: a state layer
    /// (`vz_state_vzacon001_cp02`) or one of the static sub-layers
    /// `layers_static` holds (`vz_mar_village`), which the start-up
    /// scripts load by name too. In the game it is there only while that
    /// layer is in. `None`: no layer known (it stands).
    pub layer: Option<u32>,
    /// Its layer is one of `layers_static`'s, not a mission's state layer.
    pub static_layer: bool,
    /// The model of its template, when that is a person's (`Carmona`'s).
    pub model: Option<u32>,
    /// For a spawner of people (`PathSpawner_GurHQ_Peds`): whom its list
    /// spawns, by template name, with each one's model and weight.
    pub list: Vec<(String, u32, f32)>,
    /// How its template fights, with what the entity carries of its
    /// own (`AiBehavior`, `Perception`, `Stimulus`) in its place; `None` when the template has no `Ai`.
    pub ai: Option<AiProfile>,
    /// The rifle its template's `EquipmentLink`s hand it
    /// ([`Templates::rifle_of`]); `None` when they hand it none.
    pub gun: Option<HandGun>,
    /// A launcher its `EquipmentLink`s hand it as well
    /// ([`Templates::launcher_of`]).
    pub launcher: Option<crate::weapons::NpcLauncher>,
    /// For a spawner: its `SecondsPerCycle`, how long after its last one
    /// fell it sends another.
    pub cycle: Option<f32>,
    /// For a spawner: its `PathCount`; over 0 with a route, it puts whom
    /// it spawns on the route, not at its own place
    /// ([`crate::population::Spawner::path_count`]).
    pub path_count: u8,
    /// For a spawner: how it looks to send the next
    /// ([crate::spawner_look]).
    pub rules: Option<crate::spawner_look::Rules>,
    /// The `HibernationControl` `Distance` of the person, metres: the
    /// entity's own, else its template's; a spawner's, that of whom its
    /// list sends ([`crate::population::hibernation_awake`]). From
    /// samples: 120 for 295 of the 297 human templates, 200 for the two
    /// paratroopers.
    pub distance: f32,
    /// The entity's own `Distance`: for a spawner, its owner's, by which
    /// it starts and stops (`Spawners_FrameStep` 0x82243BB0).
    pub owner_distance: f32,
}

/// Passers-by on the roads (`WorldIndex::walker_at`) have entities
/// from here up, which no layer uses.
pub const WALKER_BASE: u32 = 0xf100_0000;

/// Whether spawn entity `entity` is a passer-by on a road.
pub fn is_walker(entity: u32) -> bool {
    entity & 0xff00_0000 == WALKER_BASE
}

/// How much of the road a passer-by walks to and fro along, metres
/// (invented: the 360's people walk the walkway's own paths, not read).
const WALKER_STRETCH: f32 = 60.0;

/// Where everything on the island is.
#[derive(Clone, Debug, Default)]
pub struct WorldIndex {
    /// Terrain cell asset hash to cell centre.
    pub cells: HashMap<u32, Vec3>,
    /// Low-resolution tile asset hash to tile centre.
    pub tiles: HashMap<u32, Vec3>,
    /// Terrain cell asset hash to its object's `TerrainFade` (its
    /// template's, or the 360's defaults).
    pub cell_fades: HashMap<u32, TerrainFade>,
    /// Terrain cell asset hash to its object's quality distances (its
    /// template's `HibernationControl`, or the 360's defaults).
    pub cell_quality: HashMap<u32, crate::population::QualityDistances>,
    /// The radios ([`crate::music_source`]): placed with a record of their
    /// own, or as a template that has one (the HQ's `Dance Radio`).
    pub music_sources: Vec<crate::music_source::MusicSource>,
    /// Models placed by the static layers (the world as it always is,
    /// without mission states).
    pub objects: Vec<ObjectPlacement>,
    /// People the layers place, all layers.
    pub spawns: Vec<SpawnPoint>,
    /// Where each spawner's spawn entity stands with the scripts' changes
    /// to an object's attached spawners: its owner, group, state and
    /// chance ([`crate::population::SpawnerSlot`]), for the layers' own
    /// spawner records. An entity's second and later records have spawn
    /// entities of their own ([`crate::population::EXTRA_SPAWNERS`]).
    pub spawner_slots: HashMap<u32, crate::population::SpawnerSlot>,
    /// The squads the layers place, by entity ([`crate::population::Squad`]).
    pub squads: HashMap<u32, crate::population::Squad>,
    /// The radius each placed person is anchored within about their
    /// place, by entity: the entity's own `Anchor` record's `AnchorDist`,
    /// else its template's ([`crate::population::anchor_dists`]; from the
    /// 360 code, 0x822D7310 as the AI is set up). Only those that hold
    /// (0 or more).
    pub anchors: HashMap<u32, f32>,
    /// For each of [`anchors`](Self::anchors), its record's
    /// `AnchorResetDist` ([`crate::population::anchor_resets`]).
    pub anchor_resets: HashMap<u32, f32>,
    /// Every placed entity of the static layers by id: the buildings of
    /// the merged town batches are among them (see
    /// [`Model::tiny_members`](m2_assets::Model::tiny_members)).
    pub members: HashMap<u32, Member>,
    /// Entities of the static layers placed by a template name that is a
    /// vehicle, or that the template database doesn't define.
    pub templates: Vec<TemplatePlacement>,
    /// The template database, for names the scripts and mission layers
    /// use.
    pub template_db: Templates,
    /// Each tree species' far stand-in, by species (the tree table's
    /// order; `None` for a species not placed).
    pub far_trees: Vec<Option<FarTree>>,
    /// Each tree species' template, by species (the tree table's order).
    pub tree_templates: Vec<u32>,
    /// The outdoor light and air (ambient cube, sunlight, haze).
    pub atmosphere: Option<Atmosphere>,
    /// The regions whose light differs from it (`vz_atmosphere_regions`).
    pub atmosphere_regions: Vec<AtmosphereRegion>,
    /// Where the free-play score is the jungle's or the water's, and which
    /// ambience plays where (`vz_sfx_ambience`).
    pub sound_regions: Vec<crate::sound_regions::SoundRegion>,
    /// How the placed props that move on their own move, by entity (state
    /// layers' and static layers' alike).
    pub motions: HashMap<u32, PropMotion>,
    /// Models the state layers place (blocks of their own, which the
    /// mission scripts load and unload: `vz_state_vzacon001`), by entity:
    /// what stands while the layer is in, such as a mission's gates.
    /// Vehicles and people are left out (the alpha places those itself).
    pub state_objects: HashMap<u32, ObjectPlacement>,
    /// What became of each emplaced gun of the state layers that is not
    /// simply one of [`state_objects`](Self::state_objects), by entity, in
    /// words for the log: left out and why, a vehicle, or put up though it
    /// has a crew's components.
    pub emplaced_notes: HashMap<u32, String>,
    /// Vehicles the state layers place, by entity, with the template each
    /// is an instance of: what a renamed entity's name
    /// (`VzaCon001_StartingBoat`) no longer says.
    pub state_vehicles: HashMap<u32, TemplatePlacement>,
    /// Those of [`state_objects`](Self::state_objects) whose template
    /// stands destroyed ([`Templates::ruined`]): drawn as their wrecks.
    pub ruined: HashSet<u32>,
    /// What is destroyed with each entity (`DestructionLink`, every
    /// layer): a lamp with the dock it stands on, a gate's leaves with
    /// its arch ([`WorldIndex::add_links`]).
    pub falls_with: HashMap<u32, Vec<u32>>,
    /// With `M2_LOG_FOLIAGE=on` only: each named entity of the static
    /// layers, its name and how it was placed (`m` by `ModelName`, `p` by
    /// its name or template, `v` a vehicle or unknown template, `c` left
    /// out for a component, `a` named for an asset that isn't a model,
    /// `t` a test entity, `-` nothing).
    pub names: HashMap<u32, (String, char, u32)>,
    /// Where the static layers start the player, by name.
    pub starts: Vec<StartPoint>,
    /// Spawners of vehicles the layers place (`PointTraffic_*`,
    /// `PathSpawner_*`).
    pub traffic: Vec<TrafficPoint>,
    /// The patrol orders of the cars and tanks the layers place
    /// ([`VehiclePatrol`]), by entity.
    pub vehicle_patrols: HashMap<u32, VehiclePatrol>,
    /// The road network: every `Road` the layers place, with its path.
    pub roads: Vec<Road>,
    /// Where roads meet (`RoadIntersection`).
    pub junctions: Vec<Junction>,
    /// Links from a junction (or a point of its own) to up to two others
    /// (`IntersectionToIntersection`), which join the GPS road graph's
    /// pieces ([`crate::gps_route`]).
    pub junction_links: Vec<JunctionLink>,
    /// The areas' traffic and passers-by (`PopulationDensity`).
    pub zones: Vec<crate::population::DensityZone>,
    /// The lamps the layers place ([`crate::lights::read_placed`]).
    pub lamps: Vec<crate::lights::PlacedLight>,
}

/// A road a layer places: the line its path draws in the world (its
/// middle, as the trees cleared off it show), between two junctions'
/// ports.
///
/// Its kind is the name its record gives at 4: its template's name
/// without the leading underscore (`commercial_road10`, 57 kinds over
/// the 3,667 roads), whose `LaneData` says what strips it has
/// ([`RoadLanes`]). Its record's vectors at 16 and 28 are a box round it
/// in the entity's space: its path widened by the same distance each
/// side (read off the install, 2026-10-15: every one of the 184
/// `commercial_road10`s whose path runs along an axis is 13.00 m wider
/// each side, the `commercial_road20`s 22.00 m, the `commercial_road5`s
/// 9.00 m; a `road10` junction's ports are 13 m from its middle). So
/// that distance is taken as its half-width, the median over its kind
/// (a bent path's box spreads less or more).
///
/// [`RoadLanes`]: crate::population::RoadLanes
#[derive(Clone, Debug, PartialEq)]
pub struct Road {
    pub entity: u32,
    /// The layer placing it, by name hash (`vz_mar_roads`).
    pub layer: u32,
    pub points: Vec<Vec3>,
    /// Metres across: twice its kind's half-width, by the boxes; where
    /// the boxes say nothing, [`road_width`].
    pub width: f32,
    /// Its kind's name hash (the record's word at 4).
    pub kind: u32,
    /// Its kind's `LaneData`, if the kind has one.
    pub lanes: Option<crate::population::RoadLanes>,
    /// Whether its kind's template has no `LaneData` but is named a road
    /// (`_mar_commercial_road20Clean`): driven as one lane each way.
    pub named_road: bool,
    /// The junctions (`RoadIntersection` entities) at its path's first
    /// and last points: its record's words at 8 and 12 (0 for none). From
    /// the 360 code: the road flood (0x8223ECD0) goes on from a road to
    /// the junctions its record names there.
    pub ends: [u32; 2],
}

impl Road {
    /// Whether traffic drives it: it has a lane of traffic (none of the
    /// sidewalks, curbs, walls and driveways placed as roads do), or no
    /// `LaneData` but a road's name.
    pub fn drivable(&self) -> bool {
        match &self.lanes {
            Some(l) => !l.traffic().is_empty(),
            None => self.named_road,
        }
    }

    /// The one way its traffic goes ([`RoadLanes::one_way`]).
    ///
    /// [`RoadLanes::one_way`]: crate::population::RoadLanes::one_way
    pub fn one_way(&self) -> Option<bool> {
        self.lanes?.one_way()
    }

    /// The one way it may be entered at a junction
    /// ([`RoadLanes::entered`](crate::population::RoadLanes::entered)).
    pub fn entered(&self) -> Option<bool> {
        self.lanes?.entered()
    }

    /// The number of each lane of [`lane_offsets`](Self::lane_offsets)
    /// ([`RoadLanes::numbers`](crate::population::RoadLanes::numbers)); with
    /// no `LaneData`, that of a two-way road's only lane.
    pub fn lane_numbers(&self) -> Vec<usize> {
        match &self.lanes {
            Some(l) => l.numbers(),
            None if self.named_road => vec![1],
            None => Vec::new(),
        }
    }

    /// How far right of its line vehicles keep, metres, a lane each
    /// (inner first): its lanes of traffic's middles, else half of its
    /// right half. The lane of a one-way road lies on its line (0x8223E508
    /// lays a road's first strip half to each side of it).
    pub fn lane_offsets(&self) -> Vec<f32> {
        match &self.lanes {
            Some(_) if self.one_way().is_some() => vec![0.0],
            Some(l) => l.traffic(),
            None if self.named_road => vec![self.width / 4.0],
            None => Vec::new(),
        }
    }

    /// How far right of its line each lane of traffic runs, from and to,
    /// metres, inner first ([`lane_offsets`](Self::lane_offsets)'
    /// lanes); a road with no `LaneData` but a road's name, its right
    /// half.
    pub fn lane_strips(&self) -> Vec<(f32, f32)> {
        match &self.lanes {
            // The strip's own width, in metres (0x8223E508).
            Some(l) if self.one_way().is_some() => {
                let half = l.strips[0].1 / 2.0;
                vec![(-half, half)]
            }
            Some(l) => l.traffic_strips(),
            None if self.named_road => vec![(0.0, self.width / 2.0)],
            None => Vec::new(),
        }
    }

    /// How far each side of its line people walk, metres: its walkways'
    /// middles.
    pub fn walk_offsets(&self) -> Vec<f32> {
        self.lanes
            .map(|l| l.walkways(self.width / 2.0))
            .unwrap_or_default()
    }
}

/// Where roads meet: each road's entity and the port, in the world, where
/// its path ends.
#[derive(Clone, Debug, PartialEq)]
pub struct Junction {
    pub entity: u32,
    pub position: Vec3,
    pub ports: Vec<(u32, Vec3)>,
}

/// An `IntersectionToIntersection` record: the entity it is on, where
/// that is, and the two entities (0 for none) it links on to. From the 360
/// code: the GPS graph's build (0x8225F4B8) reads the record's two words
/// as those entities.
#[derive(Clone, Debug, PartialEq)]
pub struct JunctionLink {
    pub entity: u32,
    pub at: Vec3,
    pub to: [u32; 2],
}

/// A placed entity of the static layers, as a building of a merged batch.
#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub position: Vec3,
    pub rotation: Quat,
    /// Model hashes that may be its own model, likeliest first: its
    /// `ModelName`, if it has one, then the hash of its name's stem
    /// (`_commercial_bld_corner8x16a 26` is `commercial_bld_corner8x16a`).
    pub models: Vec<u32>,
}

/// The layer a block holds, from its path:
/// `blocks\VZ\vz_state_vzacon001_P000_Q3.block` is `vz_state_vzacon001`.
/// (`layers_static` is many layers in one block, keyed by name hash.)
pub fn layer_name(block_path: &str) -> String {
    let file = block_path.rsplit(['\\', '/']).next().unwrap_or(block_path);
    let stem = file.strip_suffix(".block").unwrap_or(file);
    // Drop a trailing `_P<digits>_Q<digits>` (the block's partition).
    let mut parts: Vec<&str> = stem.split('_').collect();
    let tagged = |p: &str, c: char| {
        p.len() > 1 && p.starts_with(c) && p[1..].bytes().all(|b| b.is_ascii_digit())
    };
    if parts.len() > 2 && tagged(parts[parts.len() - 1], 'Q') && tagged(parts[parts.len() - 2], 'P')
    {
        parts.truncate(parts.len() - 2);
    }
    parts.join("_").to_ascii_lowercase()
}

/// Whether a template's name (`_marsh_bridgemid_AIcollision`,
/// `_pmcoutpost_bridge_aicollision`) makes it a blocker for the AI's
/// driving alone. Inferred from the names (playtest 5: the first
/// contract's moat bridge and the PMC's held vehicles, a tank on the
/// bridge among them, where no wall stands): nothing in the way of her
/// or her vehicle.
pub fn ai_collision(name: &str) -> bool {
    name.to_ascii_lowercase().contains("aicollision")
}

/// An entity name without its leading `_` and its trailing ` 26` or
/// ` 0x001384eb`: the name of the model or template it is. A name with
/// no such id (`AMX30 (Full)`) is kept whole.
pub fn member_stem(name: &str) -> &str {
    let name = name.trim_start_matches('_');
    match name.rsplit_once(' ') {
        Some((stem, id)) if is_id(id) => stem,
        _ => name,
    }
}

/// `26` or `0x001384eb`.
fn is_id(token: &str) -> bool {
    let digits = |t: &str, radix| !t.is_empty() && t.chars().all(|c| c.is_digit(radix));
    token
        .strip_prefix("0x")
        .map_or(digits(token, 10), |hex| digits(hex, 16))
}

/// `Starter_Pmc_Start1`, `PmcCon001_Start2`: a name ending `_Start<n>`.
fn is_start(name: &str) -> bool {
    name.rsplit_once('_').is_some_and(|(_, last)| {
        last.len() > 5
            && last[..5].eq_ignore_ascii_case("start")
            && last[5..].bytes().all(|b| b.is_ascii_digit())
    })
}

/// A designer's test entity (`68valiant test`, `RIB36 Test`).
fn is_test(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(" test")
}

/// Which names the archive holds, for placing entities by name.
struct Assets {
    /// Name hashes of the models.
    models: HashSet<u32>,
    /// Name hashes of every asset of every type.
    any: HashSet<u32>,
    /// With `M2_LOG_FOLIAGE=on` only: each asset's type, by name hash.
    types: HashMap<u32, u32>,
    /// The template database.
    templates: Templates,
}

/// What [`WorldIndex::build`] gathers to find patrol routes: soldier to
/// path entity (`AiPatrol`'s third field), path entity to path asset
/// (`Path`'s field), and every entity's placement.
#[derive(Default)]
struct Routes {
    patrol_of: HashMap<u32, u32>,
    path_of: HashMap<u32, u32>,
    placed: HashMap<u32, (Vec3, Quat)>,
}

impl Routes {
    /// `entity`'s route in the world: the path entity its patrol names,
    /// else its own path (a path spawner's), in that entity's space;
    /// `points` reads a path asset's. `None` when there is neither.
    fn route(&self, entity: u32, points: &mut impl FnMut(u32) -> Vec<Vec3>) -> Option<Vec<Vec3>> {
        let owner = self.patrol_of.get(&entity).copied().unwrap_or(entity);
        let &(at, q) = self.placed.get(&owner)?;
        let &asset = self.path_of.get(&owner)?;
        Some(points(asset).iter().map(|&p| at + q * p).collect())
    }
}

fn rotation(q: [f32; 4]) -> Quat {
    let r = Quat::from_array(q);
    if r.is_finite() && r.length() > 0.5 {
        r.normalize()
    } else {
        Quat::IDENTITY
    }
}

impl WorldIndex {
    /// The template placed object `i` is an instance of: its entity's, or
    /// for a tree its species' ([`tree_templates`](Self::tree_templates));
    /// 0 for none.
    pub fn object_template(&self, i: usize) -> u32 {
        let Some(o) = self.objects.get(i) else {
            return 0;
        };
        match tree_species(o.entity) {
            Some(s) if o.template == 0 => self.tree_templates.get(s).copied().unwrap_or(0),
            _ => o.template,
        }
    }

    /// Whether the static collider `key` belongs to an object whose
    /// template is labelled `tree` ([`Templates::trees`]): a placed
    /// object (the island's trees by their species' template), or a
    /// state layer's.
    pub fn is_tree(&self, key: crate::physics::StaticKey) -> bool {
        use crate::physics::StaticKey;
        let template = match key {
            StaticKey::Object(i) => self.object_template(i),
            StaticKey::Entity(e) => self.state_objects.get(&e).map_or(0, |o| o.template),
            StaticKey::Cell(_) | StaticKey::Member(..) => 0,
        };
        template != 0 && self.template_db.trees.contains(&template)
    }

    /// Reads every entity layer in the archive.
    pub fn build<R: Read + Seek>(source: &mut AssetSource<R>) -> Result<Self, AssetError> {
        let index = source.archive().index();
        let layer_blocks: HashSet<usize> = index
            .assets()
            .iter()
            .filter(|a| index.type_hash(a) == LAYER_TYPE)
            .map(|a| usize::from(a.block))
            .collect();
        let mut blocks: Vec<(usize, bool)> = layer_blocks
            .into_iter()
            .map(|b| (b, index.blocks()[b].path.contains("layers_static")))
            .collect();
        blocks.sort_unstable();
        let mut assets = Assets {
            models: index
                .assets()
                .iter()
                .filter(|a| index.type_hash(a) == MODEL_TYPE)
                .map(|a| a.name_hash)
                .collect(),
            any: index.assets().iter().map(|a| a.name_hash).collect(),
            types: if std::env::var("M2_LOG_FOLIAGE").as_deref() == Ok("on") {
                index
                    .assets()
                    .iter()
                    .map(|a| (a.name_hash, index.type_hash(a)))
                    .collect()
            } else {
                HashMap::new()
            },
            templates: Templates::default(),
        };
        let (templates, atmosphere) = Templates::read(source, &assets.models);
        assets.templates = templates;

        let mut world = Self {
            atmosphere,
            ..Self::default()
        };
        let mut routes = Routes::default();
        // Each road's placement and path, for clearing trees off it and
        // for the traffic.
        let mut roads: Vec<PlacedRoad> = Vec::new();
        for (block, is_static) in blocks {
            let decoded = source.block(block)?;
            for (e, data) in BlockContents::parse(&decoded)?.iter() {
                if e.type_hash != LAYER_TYPE {
                    continue;
                }
                let Ok(layer) = Layer::parse(data) else {
                    continue;
                };
                world.add_layer(&layer, e.name_hash, is_static, &assets);
                if let Some(c) = layer.component("Road") {
                    let placements = layer.placements();
                    let directions = crate::population::lane_directions(&layer);
                    for (entity, rec) in c.records().unwrap_or_default() {
                        let word = |o: usize| {
                            rec.get(o..o + 4)
                                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                        };
                        let float =
                            |o: usize| word(o).map(f32::from_bits).filter(|f| f.is_finite());
                        let corner =
                            |o: usize| Some(Vec3::new(float(o)?, float(o + 4)?, float(o + 8)?));
                        let (Some(p), Some(path)) = (placements.get(&entity), word(0)) else {
                            continue;
                        };
                        roads.push(PlacedRoad {
                            entity,
                            layer: e.name_hash,
                            template: p.parent,
                            at: Vec3::from(p.position),
                            turn: rotation(p.rotation),
                            path,
                            kind: word(ROAD_KIND).unwrap_or(0),
                            bounds: corner(ROAD_BOX).zip(corner(ROAD_BOX + 12)),
                            ends: [word(8).unwrap_or(0), word(12).unwrap_or(0)],
                            direction: road_direction(
                                entity,
                                p.parent,
                                &directions,
                                &assets.templates.lane_directions,
                            ),
                        });
                    }
                }
                world.add_junctions(&layer);
                world.lamps.extend(crate::lights::read_placed(
                    &layer,
                    (!is_static).then_some(e.name_hash),
                    &assets.templates.lights,
                    &assets.templates.hibernation,
                ));
                world.zones.extend(crate::population::read_zones(
                    &layer,
                    e.name_hash,
                    is_static,
                    |h| {
                        let data = source.asset(h, m2_assets::region::REGION_TYPE).ok()?;
                        Some(m2_assets::Region::parse(&data).ok()?.corners)
                    },
                ));
                if layer.component("AtmosphereBase").is_some() {
                    world
                        .atmosphere_regions
                        .extend(crate::atmosphere::read_regions(&layer, |h| {
                            let data = source.asset(h, m2_assets::region::REGION_TYPE).ok()?;
                            Some(m2_assets::Region::parse(&data).ok()?.corners)
                        }));
                }
                if layer.component("MusicRegion").is_some()
                    || layer.component("SoundAmbience").is_some()
                {
                    world
                        .sound_regions
                        .extend(crate::sound_regions::read_regions(&layer, |h| {
                            let data = source.asset(h, m2_assets::region::REGION_TYPE).ok()?;
                            Some(m2_assets::Region::parse(&data).ok()?.corners)
                        }));
                }
                world.add_people(
                    &layer,
                    e.name_hash,
                    &mut routes,
                    is_static,
                    &assets.templates,
                );
                world.add_traffic(&layer, e.name_hash, is_static, &assets.templates);
                world.add_vehicle_patrols(&layer, &assets.templates);
            }
        }
        world.add_roads(source, &roads, &assets.templates);
        let mut lines = RoadLines::default();
        for road in &world.roads {
            for w in road.points.windows(2) {
                lines.add([w[0].x, w[0].z, w[1].x, w[1].z]);
            }
        }
        world.add_trees(source, &assets.templates, &lines);
        world.template_db = assets.templates;
        eprintln!(
            "roads: {} roads, {} junctions, {} traffic zones",
            world.roads.len(),
            world.junctions.len(),
            world.zones.len(),
        );
        let mut paths: HashMap<u32, Vec<Vec3>> = HashMap::new();
        let mut path_points = |asset: u32| -> Vec<Vec3> {
            paths
                .entry(asset)
                .or_insert_with(|| {
                    source
                        .asset(asset, PATH_TYPE)
                        .ok()
                        .and_then(|data| Path::parse(&data).ok())
                        .map(|p| p.points.into_iter().map(Vec3::from).collect())
                        .unwrap_or_default()
                })
                .clone()
        };
        for point in &mut world.traffic {
            if let Some(route) = routes.route(point.entity, &mut path_points) {
                point.route = route;
            }
        }
        for (&entity, patrol) in &mut world.vehicle_patrols {
            if let Some(route) = routes.route(entity, &mut path_points) {
                patrol.route = route;
            }
        }
        for spawn in &mut world.spawns {
            if let Some(route) = routes.route(spawn.entity, &mut path_points) {
                spawn.route = route;
            }
        }
        Ok(world)
    }

    /// The island's trees, which no layer places: the tree table
    /// ([`m2_assets::tree`]) gives each species' template and the decoded
    /// position and yaw of each of its trees. Each tree stands as its
    /// template's `ModelName`, drawn within its species' fade distance, and
    /// as its species' [`FarTree`] beyond. Inferred, not decoded: that the
    /// model stands upright at the position and at its own size (the
    /// species' scale range has no per-tree value to pick from).
    ///
    /// Each tree is an instance of its species' template, as what the
    /// layers place is of its entity's: its `Health`, `ModifierKey` and
    /// `PhysicsPropertyCrashable` say how it reacts when hit (survey
    /// `trees`, round 7: the small jungle canopies flatten under any
    /// vehicle, the palms and small trees break, the medium and tall
    /// jungle trees stand; rockets fell them).
    ///
    /// Trees within [`ROAD_CLEAR`] of a road are left out: the table puts
    /// some there (893 within 3 m island-wide, round DX), which the game's
    /// footage shows clear, with trees along the edges.
    fn add_trees<R: Read + Seek>(
        &mut self,
        source: &mut AssetSource<R>,
        templates: &Templates,
        roads: &RoadLines,
    ) {
        let index = source.archive().index();
        let Some(hash) = index
            .assets()
            .iter()
            .find(|a| index.type_hash(a) == TREE_TYPE)
            .map(|a| a.name_hash)
        else {
            return;
        };
        let table = match source.asset(hash, TREE_TYPE).map(|d| TreeTable::parse(&d)) {
            Ok(Ok(t)) => t,
            Ok(Err(e)) => return eprintln!("trees {hash:08x}: {e}"),
            Err(e) => return eprintln!("trees {hash:08x}: {e}"),
        };
        let first = self.objects.len();
        let highest = self
            .members
            .keys()
            .chain(self.objects.iter().map(|o| &o.entity))
            .max()
            .copied();
        let mut no_model: Vec<(u32, usize)> = Vec::new();
        let mut cleared = 0usize;
        self.tree_templates = table.species.iter().map(|s| s.template).collect();
        for (species, s) in table.species.iter().enumerate() {
            let model = templates.by_id(s.template).and_then(|(_, t)| t.model);
            let Some(model) = model.filter(|_| species < 1 << 12 && s.trees.len() <= 1 << 16)
            else {
                no_model.push((s.template, s.trees.len()));
                self.far_trees.push(None);
                continue;
            };
            // Indexed before clearing, so each tree keeps its entity id.
            let before = self.objects.len();
            self.objects.extend(
                s.trees
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| !roads.near(t.position[0], t.position[2], ROAD_CLEAR))
                    .map(|(i, t)| ObjectPlacement {
                        entity: TREE_ENTITIES | (species as u32) << 16 | i as u32,
                        model,
                        position: Vec3::from(t.position),
                        rotation: Quat::from_rotation_y(t.yaw()),
                        named: true,
                        fade: Some(s.fade),
                        template: s.template,
                    }),
            );
            cleared += s.trees.len() - (self.objects.len() - before);
            let parts = s.part_count.min(3) as usize;
            self.far_trees.push(Some(FarTree {
                fade: s.fade,
                parts: s.parts[..parts]
                    .iter()
                    .copied()
                    .zip(s.part_uvs[..parts].iter().copied())
                    .collect(),
                material: s.material.clone(),
                cap: s
                    .card_material
                    .clone()
                    .map(|m| (s.card_vertices.clone(), s.card_indices.clone(), m)),
            }));
        }
        eprintln!(
            "trees: {} of {} species placed, {} trees ({} cleared off roads; layer entity ids up to {:#x}); left out for want of a model (template, trees): {:08x?}",
            table.species.len() - no_model.len(),
            table.species.len(),
            self.objects.len() - first,
            cleared,
            highest.unwrap_or(0),
            no_model
        );
    }

    /// The motions of a layer's entities whose template moves on its own,
    /// with the angles their own `Door` records give.
    fn add_motions(
        &mut self,
        layer: &Layer<'_>,
        placements: &HashMap<u32, Placement>,
        templates: &Templates,
    ) {
        if templates.motions.is_empty() {
            return;
        }
        let names = layer.names();
        let hinges = crate::motion::hinges(layer);
        for (&entity, p) in placements {
            let name = names.get(&entity).copied().unwrap_or("");
            let Some(motion) = templates.motion(name, p.parent) else {
                continue;
            };
            let mut motion = motion.clone();
            if let Some(&(node, angle)) = hinges.get(&entity) {
                motion.hinges.retain(|&(n, _)| n != node);
                motion.hinges.push((node, angle));
            }
            self.motions.insert(entity, motion);
        }
    }

    /// The people a layer places: entities with AI or a spawner of their
    /// own, and in a state layer (a mission's), every instance of a person
    /// template (`vza_villageguard_2` carries no components at all).
    fn add_people(
        &mut self,
        layer: &Layer<'_>,
        layer_hash: u32,
        routes: &mut Routes,
        is_static: bool,
        templates: &Templates,
    ) {
        let placements = layer.placements();
        routes.placed.extend(
            placements
                .iter()
                .map(|(&e, p)| (e, (Vec3::from(p.position), rotation(p.rotation)))),
        );
        routes.path_of.extend(layer.hashes("Path"));
        if let Some(c) = layer.component("AiPatrol") {
            for (id, rec) in c.records().unwrap_or_default() {
                // A patrol naming no path (0: the guerrilla HQ's path
                // spawners) leaves its entity's own path to it.
                if let Some(b) = rec.get(8..12)
                    && let path = u32::from_le_bytes([b[0], b[1], b[2], b[3]])
                    && path != 0
                {
                    routes.patrol_of.insert(id, path);
                }
            }
        }
        let names = layer.names();
        self.squads.extend(crate::population::layer_squads(
            layer,
            &templates.population.squad_sizes,
        ));
        let mut seen: HashSet<u32> = HashSet::new();
        // Every spawner record the layer's entities carry: an entity's
        // first is the entity's own spawner, its later ones spawners with
        // spawn entities of their own (they were dropped before: a guard
        // tower's second sentry, a building's balcony and rooftop).
        let own_list = layer
            .component("PopulationSimpleSpawner")
            .map(crate::population::spawner_records)
            .unwrap_or_default();
        // An entity's own records, then its template's that none of its
        // own share a name with (`population::entity_spawners`): every
        // placed entity whose template carries spawner records.
        let mut own_by_entity: HashMap<u32, Vec<_>> = HashMap::new();
        for record in &own_list {
            own_by_entity
                .entry(record.1.owner)
                .or_default()
                .push(*record);
        }
        let mut owners: Vec<u32> = placements
            .iter()
            .filter(|(id, p)| {
                own_by_entity.contains_key(*id)
                    || templates.population.spawner_records.contains_key(&p.parent)
            })
            .map(|(&id, _)| id)
            .collect();
        owners.sort_unstable();
        let own_records: Vec<(crate::population::Spawner, crate::population::SpawnerSlot)> = owners
            .iter()
            .flat_map(|id| {
                let own = own_by_entity.get(id).map_or(&[][..], Vec::as_slice);
                let template = placements
                    .get(id)
                    .and_then(|p| templates.population.spawner_records.get(&p.parent))
                    .map_or(&[][..], Vec::as_slice);
                crate::population::entity_spawners(*id, own, template)
            })
            .collect();
        let record_entities = crate::population::spawn_entities(
            &own_records.iter().map(|(_, s)| s.owner).collect::<Vec<_>>(),
            self.spawner_slots
                .keys()
                .filter(|&&e| e >= crate::population::EXTRA_SPAWNERS)
                .count() as u32,
        );
        let own_spawners: HashMap<u32, crate::population::Spawner> = own_records
            .iter()
            .zip(&record_entities)
            .filter(|((_, slot), entity)| slot.owner == **entity && !slot.template)
            .map(|((spawner, slot), _)| (slot.owner, *spawner))
            .collect();
        let people_from = |spawner: &crate::population::Spawner| -> Vec<(String, u32, f32)> {
            let population = &templates.population;
            population
                .lists
                .get(&spawner.list)
                .or_else(|| population.lists.get(&(spawner.list | TEMPLATE_BIT)))
                .into_iter()
                .flatten()
                .filter_map(|&(t, w)| {
                    let (name, info) = templates
                        .by_id(t)
                        .or_else(|| templates.by_id(t | TEMPLATE_BIT))?;
                    let model = info.model.filter(|_| info.human)?;
                    Some((name.to_owned(), model, w))
                })
                .collect()
        };
        let people_of = |id: u32, p: &Placement| -> Vec<(String, u32, f32)> {
            let population = &templates.population;
            let Some(spawner) = own_spawners
                .get(&id)
                .or_else(|| population.spawners.get(&p.parent))
            else {
                return Vec::new();
            };
            population
                .lists
                .get(&spawner.list)
                .or_else(|| population.lists.get(&(spawner.list | TEMPLATE_BIT)))
                .into_iter()
                .flatten()
                .filter_map(|&(t, w)| {
                    let (name, info) = templates
                        .by_id(t)
                        .or_else(|| templates.by_id(t | TEMPLATE_BIT))?;
                    let model = info.model.filter(|_| info.human)?;
                    Some((name.to_owned(), model, w))
                })
                .collect()
        };
        let own_ai = crate::ai::Own::new(layer);
        let own_distance = layer
            .component("HibernationControl")
            .map(crate::population::hibernation)
            .unwrap_or_default();
        let spawn = |id: u32, p: &Placement| {
            let template = templates.by_id(p.parent);
            let list = people_of(id, p);
            let owner_distance = own_distance
                .get(&id)
                .copied()
                .unwrap_or_else(|| templates.distance_of(p.parent));
            let distance = templates.list_distance(&list).unwrap_or(owner_distance);
            let ai = templates.ai.get(&p.parent).map(|a| own_ai.profile(id, a));
            SpawnPoint {
                entity: id,
                name: names.get(&id).copied().unwrap_or("").to_owned(),
                template: template.map(|(t, _)| t.to_owned()),
                position: Vec3::from(p.position),
                rotation: rotation(p.rotation),
                route: Vec::new(),
                layer: Some(layer_hash),
                static_layer: is_static,
                model: template.and_then(|(_, t)| t.model.filter(|_| t.human)),
                list,
                ai,
                gun: templates.rifle_of(p.parent).map(|(_, g)| g),
                launcher: templates.launcher_of(p.parent),
                cycle: own_spawners
                    .get(&id)
                    .or_else(|| templates.population.spawners.get(&p.parent))
                    .map(|s| s.seconds_per_cycle),
                path_count: own_spawners
                    .get(&id)
                    .or_else(|| templates.population.spawners.get(&p.parent))
                    .map_or(0, |s| s.path_count),
                rules: own_spawners
                    .get(&id)
                    .or_else(|| templates.population.spawners.get(&p.parent))
                    .map(crate::population::Spawner::rules),
                distance,
                owner_distance,
            }
        };
        let own_anchors = layer
            .component("Anchor")
            .map(crate::population::anchor_dists)
            .unwrap_or_default();
        let own_resets = layer
            .component("Anchor")
            .map(crate::population::anchor_resets)
            .unwrap_or_default();
        for component in ["PopulationSimpleSpawner", "Ai", "AiPatrol"] {
            let Some(c) = layer.component(component) else {
                continue;
            };
            for (id, _) in c.records().unwrap_or_default() {
                let Some(p) = placements.get(&id) else {
                    continue;
                };
                // A vehicle on patrol (PmcCon003's `PMC003_AMX_01`, an
                // `AMX30 Elite (Driver)` with an `AiPatrol`) is a vehicle
                // of the layer's, not a person standing in for it.
                let vehicle = templates
                    .by_id(p.parent)
                    .is_some_and(|(_, t)| t.vehicle.is_some())
                    || templates.emplaced_prop(p.parent);
                if component != "PopulationSimpleSpawner" && vehicle {
                    continue;
                }
                if !seen.insert(id) {
                    continue;
                }
                // A person the layer places (not a spawner: whom it sends
                // are set up from its list).
                // Its own record, else its template's: the radius and its
                // reset distance from the same one.
                let record = match own_anchors.get(&id) {
                    Some(&r) => Some((r, own_resets.get(&id).copied())),
                    None => templates
                        .anchors
                        .get(&p.parent)
                        .map(|&r| (r, templates.anchor_resets.get(&p.parent).copied())),
                };
                if component != "PopulationSimpleSpawner"
                    && let Some((radius, reset)) = record.filter(|(r, _)| *r >= 0.0)
                {
                    self.anchors.insert(id, radius);
                    if let Some(reset) = reset {
                        self.anchor_resets.insert(id, reset);
                    }
                }
                self.spawns.push(spawn(id, p));
            }
        }
        // The layer's spawner records: where each stands with the
        // scripts' changes, and a spawn point for each record after an
        // entity's first.
        for ((spawner, slot), &entity) in own_records.iter().zip(&record_entities) {
            let Some(p) = placements.get(&slot.owner) else {
                continue;
            };
            self.spawner_slots.insert(entity, *slot);
            if entity != slot.owner {
                let list = people_from(spawner);
                if let Some(distance) = templates.list_distance(&list) {
                    self.spawns.push(SpawnPoint {
                        entity,
                        list,
                        cycle: Some(spawner.seconds_per_cycle),
                        path_count: spawner.path_count,
                        rules: Some(spawner.rules()),
                        distance,
                        ..spawn(slot.owner, p)
                    });
                }
            }
        }
        // Entities spawning people by their template's spawner alone (the
        // path spawners).
        let mut spawners: Vec<(u32, &Placement)> = placements
            .iter()
            .filter(|(id, p)| {
                !seen.contains(*id) && templates.population.spawners.contains_key(&p.parent)
            })
            .map(|(&id, p)| (id, p))
            .collect();
        spawners.sort_unstable_by_key(|&(id, _)| id);
        for (id, p) in spawners {
            let s = spawn(id, p);
            if !s.list.is_empty() {
                seen.insert(id);
                self.spawns.push(s);
            }
        }
        if is_static {
            return;
        }
        let mut people: Vec<(u32, &Placement)> = placements
            .iter()
            .filter(|(id, p)| {
                !seen.contains(*id)
                    && p.position[1] > HIDDEN_BELOW
                    && templates.by_id(p.parent).is_some_and(|(_, t)| t.person)
                    && !templates.emplaced_prop(p.parent)
            })
            .map(|(&id, p)| (id, p))
            .collect();
        people.sort_unstable_by_key(|&(id, _)| id);
        self.spawns
            .extend(people.into_iter().map(|(id, p)| spawn(id, p)));
    }

    /// The vehicle spawners a layer places: entities with a
    /// `PopulationSimpleSpawner` of their own or by their template, whose
    /// list holds vehicles that drive.
    fn add_traffic(
        &mut self,
        layer: &Layer<'_>,
        layer_hash: u32,
        is_static: bool,
        templates: &Templates,
    ) {
        let own = layer
            .component("PopulationSimpleSpawner")
            .map(crate::population::spawners)
            .unwrap_or_default();
        let own_haste = layer
            .component("AiPatrol")
            .map(crate::population::haste)
            .unwrap_or_default();
        let own_sleep = layer
            .component("HibernationControl")
            .map(crate::population::hibernation)
            .unwrap_or_default();
        let population = &templates.population;
        let names = layer.names();
        for &(entity, ref p) in &in_entity_order(&layer.placements()) {
            let Some(&spawner) = own
                .get(&entity)
                .or_else(|| population.spawners.get(&p.parent))
            else {
                continue;
            };
            // Ids as the database's own (bit 31 set), whichever way a
            // field stores them.
            let list = population
                .lists
                .get(&spawner.list)
                .or_else(|| population.lists.get(&(spawner.list | TEMPLATE_BIT)));
            let vehicles: Vec<(String, f32)> = list
                .into_iter()
                .flatten()
                .filter_map(|&(t, w)| {
                    let (name, info) = templates
                        .by_id(t)
                        .or_else(|| templates.by_id(t | TEMPLATE_BIT))?;
                    matches!(info.vehicle, Some(VehicleKind::Car | VehicleKind::Tank))
                        .then(|| (name.to_owned(), w))
                })
                .collect();
            if vehicles.is_empty() {
                continue;
            }
            self.traffic.push(TrafficPoint {
                entity,
                name: member_stem(names.get(&entity).copied().unwrap_or("")).to_owned(),
                position: Vec3::from(p.position),
                rotation: rotation(p.rotation),
                layer: Some(layer_hash),
                static_layer: is_static,
                spawner,
                owner_distance: own_sleep
                    .get(&entity)
                    .copied()
                    .unwrap_or_else(|| templates.distance_of(p.parent)),
                placed: false,
                vehicles,
                route: Vec::new(),
                haste: own_haste
                    .get(&entity)
                    .or_else(|| population.haste.get(&p.parent))
                    .copied(),
            });
        }
        // A boat placed on its own patrol (its own `AiPatrol`: the Allied
        // MarkVs off ChiJob009's beach, Huangfengs, cutters): it is out
        // while its layer is in and drives its path, once, not
        // respawned; while a player is within 1.2 x its `HibernationControl`
        // `Distance` (its own, else its template's, else 100 m), as the 360
        // code wakes objects ([`crate::population::hibernation`]).
        for &(entity, ref p) in &in_entity_order(&layer.placements()) {
            let Some(&haste) = own_haste.get(&entity) else {
                continue;
            };
            let stem = member_stem(names.get(&entity).copied().unwrap_or(""));
            let template = match templates.get(stem) {
                Some(t) => Some((stem, t)),
                None => templates.by_id(p.parent),
            };
            let Some((name, info)) = template else {
                continue;
            };
            if info.vehicle != Some(VehicleKind::Boat) || info.model.is_none() {
                continue;
            }
            let distance = own_sleep
                .get(&entity)
                .copied()
                .unwrap_or_else(|| templates.distance_of(p.parent));
            self.traffic.push(TrafficPoint {
                entity,
                name: stem.to_owned(),
                position: Vec3::from(p.position),
                rotation: rotation(p.rotation),
                layer: Some(layer_hash),
                static_layer: is_static,
                spawner: crate::population::Spawner {
                    list: 0,
                    seconds_per_cycle: f32::INFINITY,
                    active_radius: distance * crate::population::HIBERNATION_WAKE,
                    kind: 0,
                    far: None,
                    path_count: 0,
                    path_spacing: 0.0,
                    looks: Default::default(),
                },
                owner_distance: distance,
                placed: true,
                vehicles: vec![(name.to_owned(), 1.0)],
                route: Vec::new(),
                haste: Some(haste),
            });
        }
    }

    /// The cars and tanks a layer places with an `AiPatrol` of their own
    /// ([`VehiclePatrol`]); a boat's is a [`TrafficPoint`]
    /// ([`add_traffic`](Self::add_traffic)).
    fn add_vehicle_patrols(&mut self, layer: &Layer<'_>, templates: &Templates) {
        let Some(c) = layer.component("AiPatrol") else {
            return;
        };
        let haste = crate::population::haste(c);
        let placements = layer.placements();
        let names = layer.names();
        for (entity, r) in c.records().unwrap_or_default() {
            let Some(p) = placements.get(&entity) else {
                continue;
            };
            let stem = member_stem(names.get(&entity).copied().unwrap_or(""));
            let kind = entity_template(templates, stem, p.parent).and_then(|(_, t)| t.vehicle);
            if !matches!(kind, Some(VehicleKind::Car | VehicleKind::Tank)) {
                continue;
            }
            let at = crate::population::PATROL_PATH_AT;
            let path =
                (r.get(at..at + 4)).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            let haste = haste.get(&entity).copied();
            self.vehicle_patrols.insert(
                entity,
                VehiclePatrol {
                    path,
                    route: Vec::new(),
                    haste: haste.unwrap_or(crate::path_move::PATROL_HASTE),
                },
            );
        }
    }

    /// A layer's `DestructionLink`s: an entity's record names another
    /// (its first field) and a direction. Over the 2,431 records in the
    /// layers, the two ends of a lamp on a dock (`_Proutpost_lampA`,
    /// `_proutpost_dockB`), a sign on a bridge, a pipe on its support name
    /// each other, the dock's with direction 1 and the lamp's with 2; 3
    /// links pipes and their supports, and catwalks, both ways. Read as:
    /// 1, the one named is destroyed with this one; 2, this one is
    /// destroyed with the one named (it stands on it); 3, both. The villa
    /// gate's leaves (`pmc_middle_gate`) name its arch with 2. From
    /// samples; the record's float (0, 1 on 74, 0.2 on 3) is not read.
    fn add_links(&mut self, layer: &Layer<'_>) {
        let Some(c) = layer.component("DestructionLink") else {
            return;
        };
        let field = |h: u32| {
            c.fields
                .iter()
                .find(|f| f.name_hash == h)
                .map(|f| (usize::from(f.offset), f.bit_shift, f.bit_width))
        };
        let (Some(to), Some(way)) = (field(LINK_TARGET), field(name_hash("direction"))) else {
            return;
        };
        let word = |r: &[u8], (at, shift, width): (usize, u8, u8)| {
            let b = r.get(at..at + 4)?;
            let v = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            Some(if (1..32).contains(&width) {
                (v >> shift) & ((1 << width) - 1)
            } else {
                v
            })
        };
        for (entity, r) in c.records().unwrap_or_default() {
            let (Some(other), Some(way)) = (word(r, to), word(r, way)) else {
                continue;
            };
            if other == 0 || other == entity {
                continue;
            }
            for (from, to) in falls(entity, other, way) {
                let v = self.falls_with.entry(from).or_default();
                if !v.contains(&to) {
                    v.push(to);
                }
            }
        }
    }

    fn add_layer(&mut self, layer: &Layer<'_>, layer_hash: u32, is_static: bool, assets: &Assets) {
        let placements = layer.placements();
        self.add_motions(layer, &placements, &assets.templates);
        self.add_links(layer);
        let at = |entity| placements.get(&entity);
        for (entity, asset) in layer.hashes("TerrainObject") {
            if let Some(p) = at(entity) {
                self.cells.insert(asset, Vec3::from(p.position));
                let fade = assets.templates.terrain_fades.get(&p.parent);
                self.cell_fades
                    .insert(asset, fade.copied().unwrap_or_default());
                let quality = assets.templates.quality.get(&p.parent);
                self.cell_quality
                    .insert(asset, quality.copied().unwrap_or_default());
            }
        }
        for (entity, asset) in layer.hashes("LowResTerrainObject") {
            if let Some(p) = at(entity) {
                self.tiles.insert(asset, Vec3::from(p.position));
            }
        }
        // Radios: a record of the entity's own, else its template's.
        let own = crate::music_source::read(layer);
        for (&entity, p) in &placements {
            let source = own
                .get(&entity)
                .or_else(|| assets.templates.music_sources.get(&p.parent));
            if let Some(&(playlist, reach)) = source {
                self.music_sources.push(crate::music_source::MusicSource {
                    entity,
                    layer: layer_hash,
                    at: Vec3::from(p.position),
                    playlist,
                    reach,
                });
            }
        }
        if !is_static {
            self.add_state_objects(layer, assets);
            self.add_state_vehicles(layer, layer_hash, assets);
        } else {
            // In entity order: the objects' indices (and what keys on
            // them) are the same every run, not a hash map's order, whose
            // seed is per process (q764: the same placed object had a
            // different index each run).
            let models = layer.hashes("ModelName");
            let mut in_order: Vec<(u32, u32)> = models.iter().map(|(&e, &m)| (e, m)).collect();
            in_order.sort_unstable();
            for (entity, model) in &in_order {
                let entity = *entity;
                if let Some(p) = at(entity) {
                    self.objects.push(ObjectPlacement {
                        entity,
                        model: *model,
                        position: Vec3::from(p.position),
                        rotation: rotation(p.rotation),
                        named: false,
                        fade: None,
                        template: p.parent,
                    });
                }
            }
            let not_templates: HashSet<u32> = NOT_TEMPLATES
                .iter()
                .filter_map(|c| layer.component(c))
                .flat_map(|c| c.records().unwrap_or_default())
                .map(|(entity, _)| entity)
                .collect();
            let logging = std::env::var("M2_LOG_FOLIAGE").as_deref() == Ok("on");
            let mut named: Vec<(u32, &str)> = layer.names().into_iter().collect();
            named.sort_unstable_by_key(|&(e, _)| e);
            for (entity, name) in named {
                let Some(p) = at(entity) else { continue };
                let (position, rotation) = (Vec3::from(p.position), rotation(p.rotation));
                let mut candidates: Vec<u32> = models.get(&entity).copied().into_iter().collect();
                let stem = member_stem(name);
                if is_start(stem) {
                    self.starts.push(StartPoint {
                        name: stem.to_owned(),
                        position,
                        rotation,
                    });
                }
                let stem_hash = (!stem.is_empty()).then(|| name_hash(stem));
                candidates.extend(stem_hash);
                candidates.dedup();
                self.members.insert(
                    entity,
                    Member {
                        position,
                        rotation,
                        models: candidates,
                    },
                );
                if models.contains_key(&entity) || not_templates.contains(&entity) {
                    if logging {
                        let how = if models.contains_key(&entity) {
                            'm'
                        } else {
                            'c'
                        };
                        self.names.insert(entity, (name.to_owned(), how, 0));
                    }
                    continue;
                }
                let template = assets.templates.get(stem);
                if logging {
                    let how = match (stem_hash, template) {
                        (Some(h), _) if assets.models.contains(&h) => 'p',
                        (_, Some(t))
                            if matches!(t.vehicle, Some(VehicleKind::Car | VehicleKind::Tank)) =>
                        {
                            'v'
                        }
                        (_, Some(t)) if t.model.is_some() => 'p',
                        (Some(h), None) if assets.any.contains(&h) => 'a',
                        (Some(_), None) if is_test(stem) => 't',
                        (Some(_), None) => 'v',
                        _ => '-',
                    };
                    let kind = stem_hash.and_then(|h| assets.types.get(&h)).copied();
                    self.names
                        .insert(entity, (name.to_owned(), how, kind.unwrap_or(0)));
                }
                match (stem_hash, template) {
                    // Its name is a model.
                    (Some(h), _) if assets.models.contains(&h) => {
                        self.objects.push(ObjectPlacement {
                            entity,
                            model: h,
                            position,
                            rotation,
                            named: true,
                            fade: None,
                            template: p.parent,
                        })
                    }
                    // A vehicle template that drives, floats or flies: the
                    // alpha places it.
                    (
                        _,
                        Some(&TemplateInfo {
                            model,
                            vehicle:
                                Some(
                                    kind @ (VehicleKind::Car
                                    | VehicleKind::Tank
                                    | VehicleKind::Boat
                                    | VehicleKind::Helicopter),
                                ),
                            ..
                        }),
                    ) => self.templates.push(TemplatePlacement {
                        entity,
                        name: stem.to_owned(),
                        position,
                        rotation,
                        model,
                        kind,
                        layer: layer_hash,
                    }),
                    // A template with a model and no vehicle physics (a
                    // pickup, an emplacement, a prop): placed as it stands.
                    (
                        _,
                        Some(&TemplateInfo {
                            model: Some(model), ..
                        }),
                    ) => self.objects.push(ObjectPlacement {
                        entity,
                        model,
                        position,
                        rotation,
                        named: true,
                        fade: None,
                        template: p.parent,
                    }),
                    // A name no asset or template defines: the words may
                    // (not the designers' test entities).
                    (Some(h), None) if !assets.any.contains(&h) && !is_test(stem) => {
                        self.templates.push(TemplatePlacement {
                            entity,
                            name: stem.to_owned(),
                            position,
                            rotation,
                            model: None,
                            kind: VehicleKind::Unknown,
                            layer: layer_hash,
                        })
                    }
                    _ => {}
                }
            }
        }
    }

    /// A state layer's models: by `ModelName`, by a name that is a model,
    /// or by a template with a model and no physics (not a vehicle).
    /// People, vehicles and what the scripts keep far under the island
    /// are left out. An emplaced gun stands whatever crew or AI it has
    /// ([`CREW`]).
    fn add_state_objects(&mut self, layer: &Layer<'_>, assets: &Assets) {
        let placements = layer.placements();
        let models = layer.hashes("ModelName");
        let names = layer.names();
        // A road piece that blows up is a model too: ChiCon002's three
        // `_maracaibo_bridge_segmenta` (`RoadIntersection` and
        // `DestructionLink`, the only 3 of the state layers' 32 junctions
        // with a `DestructionLink`; from the install).
        let destructible: HashSet<u32> = layer
            .component("DestructionLink")
            .map(|c| c.records().unwrap_or_default())
            .unwrap_or_default()
            .into_iter()
            .map(|(entity, _)| entity)
            .collect();
        // What leaves each entity out, the crew's components last.
        let mut not_props: HashMap<u32, Vec<&str>> = HashMap::new();
        for c in NOT_TEMPLATES.iter().chain(&NOT_PROPS) {
            let records = layer.component(c).and_then(|r| r.records());
            for (entity, _) in records.unwrap_or_default() {
                if leaves_out(c, destructible.contains(&entity)) {
                    let why = not_props.entry(entity).or_default();
                    if !why.contains(c) {
                        why.push(c);
                    }
                }
            }
        }
        // In entity order (see `add_layer`).
        let mut placed: Vec<(&u32, &m2_assets::layer::Placement)> = placements.iter().collect();
        placed.sort_unstable_by_key(|&(e, _)| *e);
        for (&entity, p) in placed {
            let stem = names.get(&entity).map_or("", |n| member_stem(n));
            let own = not_props.get(&entity).map_or(&[][..], Vec::as_slice);
            // The template its name says, else its own, as the model's is
            // found below.
            let id = assets.templates.id(stem).unwrap_or(p.parent);
            let gun = assets.templates.emplaced_prop(id);
            // For the log, by name too: a gun without the label.
            let told =
                assets.templates.emplaced(id) || is_emplaced_name(&assets.templates, stem, id);
            let mut note = |what: String| {
                if told {
                    self.emplaced_notes
                        .insert(entity, format!("{stem:?}: {what}"));
                }
            };
            if p.position[1] < HIDDEN_BELOW {
                continue;
            }
            if own.iter().any(|c| !(gun && CREW.contains(c))) {
                note(format!(
                    "left out: it has {own:?}, emplaced gun's label {gun}"
                ));
                continue;
            }
            // One whose template drives is the state layer's vehicle
            // (`add_state_vehicles`), not also a prop: the 360's layer loader
            // makes each entity once, with its template's physics
            // (0x823E6AB8 -> 0x82408C30 -> the template's physics creator,
            // 0x823FDB60 for a car), so a vehicle gets its vehicle body and
            // no static of its model. q769: Fuel Trailer 0x94b0f, named by its
            // model (`_oc_veh_semi_fueltrailer`), stood as a prop's static
            // and a vehicle's body at once and touched itself.
            if let Some((_, t)) = entity_template(&assets.templates, stem, p.parent)
                && let Some(kind) = t.vehicle
            {
                note(format!("a vehicle ({kind:?}), model {:08x?}", t.model));
                continue;
            }
            // A prop's template: one with a model, that neither drives
            // nor walks.
            let prop = |t: &TemplateInfo| match t {
                &TemplateInfo {
                    model: Some(m),
                    vehicle: None,
                    person,
                    ..
                } => (!person || gun).then_some(m),
                _ => None,
            };
            let model = models.get(&entity).copied().or_else(|| {
                let h = (!stem.is_empty()).then(|| name_hash(stem));
                if let Some(h) = h.filter(|h| assets.models.contains(h)) {
                    return Some(h);
                }
                // The template its name says, else the one it is an
                // instance of (a renamed entity: `vza001_gate`).
                match assets.templates.get(stem) {
                    Some(t) => prop(t),
                    None => assets.templates.by_id(p.parent).and_then(|(_, t)| prop(t)),
                }
            });
            if model.is_none() {
                note(format!(
                    "left out: no model (template {id:08x}: {:?})",
                    assets.templates.by_id(id)
                ));
            } else if !own.is_empty() {
                note(format!("put up, with {own:?} of its own"));
            } else if assets.templates.by_id(id).is_some_and(|(_, t)| t.person) {
                note("put up, its template with AI".to_owned());
            }
            if let Some(model) = model {
                let ruined = &assets.templates.ruined;
                if ruined.contains(&p.parent)
                    || assets
                        .templates
                        .id(stem)
                        .is_some_and(|t| ruined.contains(&t))
                {
                    self.ruined.insert(entity);
                }
                self.state_objects.insert(
                    entity,
                    ObjectPlacement {
                        entity,
                        model,
                        position: Vec3::from(p.position),
                        rotation: rotation(p.rotation),
                        named: !models.contains_key(&entity),
                        fade: None,
                        template: p.parent,
                    },
                );
            }
        }
    }

    /// A state layer's vehicles: entities whose template, by their name or
    /// else by the one they are an instance of, has vehicle physics.
    fn add_state_vehicles(&mut self, layer: &Layer<'_>, layer_hash: u32, assets: &Assets) {
        let names = layer.names();
        for &(entity, ref p) in &in_entity_order(&layer.placements()) {
            let stem = names.get(&entity).map_or("", |n| member_stem(n));
            let template = entity_template(&assets.templates, stem, p.parent);
            let Some((
                name,
                &TemplateInfo {
                    model,
                    vehicle: Some(kind),
                    ..
                },
            )) = template
            else {
                continue;
            };
            self.state_vehicles.insert(
                entity,
                TemplatePlacement {
                    entity,
                    name: name.to_owned(),
                    position: Vec3::from(p.position),
                    rotation: rotation(p.rotation),
                    model,
                    kind,
                    layer: layer_hash,
                },
            );
        }
    }

    /// Cells whose square comes within `radius` of `(x, z)`, nearest first.
    /// The start point named `name` (any case).
    pub fn start(&self, name: &str) -> Option<&StartPoint> {
        self.starts
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(name))
    }

    pub fn cells_near(&self, x: f32, z: f32, radius: f32) -> Vec<(u32, Vec3)> {
        let mut out: Vec<(f32, u32, Vec3)> = self
            .cells
            .iter()
            .map(|(&h, &c)| (square_distance(c, x, z), h, c))
            .filter(|&(d, _, _)| d <= radius)
            .collect();
        out.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        out.into_iter().map(|(_, h, c)| (h, c)).collect()
    }

    /// A height to start at near `(x, z)`: the centre height of the nearest
    /// cell, or 0.
    pub fn rough_height(&self, x: f32, z: f32) -> f32 {
        self.cells
            .values()
            .min_by(|a, b| square_distance(**a, x, z).total_cmp(&square_distance(**b, x, z)))
            .map_or(0.0, |c| c.y)
    }
}

/// A layer's placements in entity order, not a hash map's (whose seed is
/// per process): what they are made into is made in the same order, with
/// the same indices, every run.
fn in_entity_order(
    placements: &HashMap<u32, m2_assets::layer::Placement>,
) -> Vec<(u32, m2_assets::layer::Placement)> {
    let mut out: Vec<(u32, m2_assets::layer::Placement)> =
        placements.iter().map(|(&e, p)| (e, *p)).collect();
    out.sort_unstable_by_key(|&(e, _)| e);
    out
}

/// Distance from `(x, z)` to the 400 m square centred on `centre`.
pub fn square_distance(centre: Vec3, x: f32, z: f32) -> f32 {
    let dx = ((centre.x - x).abs() - CELL_SIZE / 2.0).max(0.0);
    let dz = ((centre.z - z).abs() - CELL_SIZE / 2.0).max(0.0);
    (dx * dx + dz * dz).sqrt()
}

/// Bytes per [`TerrainMesh`] vertex.
pub const TERRAIN_STRIDE: usize = 52;
/// Bytes per vertex of [`simple_layout`].
pub const SIMPLE_STRIDE: usize = 32;

/// Position, normal and texture coordinate, as `f32`s: the sea and ground
/// scatter.
pub fn simple_layout() -> VertexLayout {
    VertexLayout::packed(&[
        (VertexSemantic::Position, VertexFormat::Float3),
        (VertexSemantic::Normal, VertexFormat::Float3),
        (VertexSemantic::TexCoord(0), VertexFormat::Float2),
    ])
    .expect("valid layout")
}

/// A terrain object's fade distances, metres from the camera: where the
/// cell's colour map takes over from its tiled layers, where its detail
/// grain fades out, and how far one repeat of the grain spans. From the
/// 360 code: `TerrainObject_Create` 0x82402200 reads them from the
/// object's `TerrainFade` record, or else takes 100, 150, 15, 20 and 2,
/// and `TerrainMeshRenderable_Init` 0x821F4F08 keeps each patch's starts,
/// 1 / (end − start) and 1 / tiling for the terrain shaders. All 400
/// cells' template has one of its own: -75, 300, 15, 20 and 2.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainFade {
    pub global_start: f32,
    pub global_end: f32,
    pub detail_start: f32,
    pub detail_end: f32,
    /// Metres per repeat of the detail grain.
    pub tiling: f32,
}

impl Default for TerrainFade {
    fn default() -> Self {
        Self {
            global_start: 100.0,
            global_end: 150.0,
            detail_start: 15.0,
            detail_end: 20.0,
            tiling: 2.0,
        }
    }
}

impl TerrainFade {
    /// What the renderer takes of it.
    pub fn ground(&self) -> m2_render::GroundFade {
        m2_render::GroundFade {
            global_start: self.global_start,
            global_end: self.global_end,
            detail_start: self.detail_start,
            detail_end: self.detail_end,
        }
    }
}

/// Each template's `TerrainFade` record, by id: its five distances by
/// field name, a missing field taking the default's.
pub fn terrain_fades(c: &m2_assets::layer::Component<'_>) -> HashMap<u32, TerrainFade> {
    let at = |name: &str| {
        let h = name_hash(name);
        c.fields
            .iter()
            .find(|f| f.name_hash == h)
            .map(|f| usize::from(f.offset))
    };
    let fields = [
        at("Global Fade Start Distance"),
        at("Global Fade End Distance"),
        at("Detail Fade Start Distance"),
        at("Detail Fade End Distance"),
        at("Detail Tiling Distance"),
    ];
    let d = TerrainFade::default();
    let or = [
        d.global_start,
        d.global_end,
        d.detail_start,
        d.detail_end,
        d.tiling,
    ];
    c.records()
        .unwrap_or_default()
        .into_iter()
        .map(|(id, r)| {
            let v: Vec<f32> = (fields.iter().zip(or))
                .map(|(f, or)| {
                    f.and_then(|a| r.get(a..a + 4))
                        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                        .filter(|x| x.is_finite())
                        .unwrap_or(or)
                })
                .collect();
            let fade = TerrainFade {
                global_start: v[0],
                global_end: v[1],
                detail_start: v[2],
                detail_end: v[3],
                tiling: v[4],
            };
            (id, fade)
        })
        .collect()
}

/// What one range of a terrain mesh is drawn with.
#[derive(Clone, Debug, PartialEq)]
pub enum TerrainSurface {
    /// Ground: the cell's colour map over the whole cell, the shared detail
    /// texture, and up to four tiled layers weighted by the vertex colour.
    Ground {
        colour_map: Option<u32>,
        detail_map: Option<u32>,
        /// Texture and its (u, v) rows over world-space (x, y, z, 1).
        layers: Vec<(u32, [[f32; 4]; 2])>,
    },
    /// Roads, pavements, markings and other pieces laid into the cell,
    /// shaded like models with their own texture coordinates.
    Surface(Material),
}

impl TerrainSurface {
    /// Textures to load, as (hash, holds data rather than colour, is the
    /// cell's colour map).
    pub fn textures(&self) -> Vec<(u32, bool, bool)> {
        match self {
            Self::Ground {
                colour_map,
                detail_map,
                layers,
            } => colour_map
                .map(|t| (t, false, true))
                .into_iter()
                // Signed grain around mid-grey: data, not colour.
                .chain(detail_map.map(|t| (t, true, false)))
                .chain(layers.iter().map(|&(t, _)| (t, false, false)))
                .collect(),
            Self::Surface(m) => crate::model::material_textures(m)
                .into_iter()
                .map(|(t, linear)| (t, linear, false))
                .collect(),
        }
    }
}

/// Terrain geometry in a cell's own space, ready to upload, as a triangle
/// list grouped by what each part is drawn with.
#[derive(Clone, Debug, Default)]
pub struct TerrainMesh {
    /// Where the mesh's origin sits in the world.
    pub origin: Vec3,
    /// Position, normal, texture coordinate, colour and tangent
    /// ([`TerrainMesh::layout`], [`TERRAIN_STRIDE`] bytes per vertex).
    pub vertices: Vec<u8>,
    pub indices: Vec<u32>,
    /// What each range is drawn with.
    pub surfaces: Vec<TerrainSurface>,
    /// What the ground of each of `surfaces` is made of: its material's
    /// surface word ([`crate::surface`]; 0 for none).
    pub made_of: Vec<u32>,
    /// (first index, index count, index into `surfaces`), one per surface
    /// used, back to back over `indices`.
    pub ranges: Vec<(u32, u32, usize)>,
    /// Lowest and highest vertex, relative to `origin`.
    pub bounds: (Vec3, Vec3),
    /// The ground surface (without skirts) for collision, relative to
    /// `origin`; built for full-detail cells only.
    pub collision: Option<CollisionShape>,
    /// Triangles turned round to face the way their vertices' normals do.
    pub flipped: usize,
    /// How its ground fades with distance: a cell's `TerrainFade`; `None`
    /// for low-resolution tiles, which the renderer fades by its own.
    pub fade: Option<TerrainFade>,
    /// The bounding sphere of each of a cell's patches (centre relative to
    /// `origin`, radius), which its quality level goes by
    /// ([`crate::population::quality_band`]); none for low-resolution tiles.
    pub patches: Vec<(Vec3, f32)>,
    /// The quality distances those go by.
    pub quality: crate::population::QualityDistances,
}

/// Where a vertex's texture coordinate comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum UvSource {
    /// The vertex's own (`TEXCOORD0`).
    Own,
    /// The cell's colour map over its whole square.
    CellMap,
    /// The island-wide map (low-resolution tiles), around `centre`.
    Island,
}

impl TerrainMesh {
    /// The textures its surfaces name: those to be kept whole, and those
    /// held at the cell's quality level, the specular and normal maps of a
    /// cell's roads and pavements (none for a tile). One used both ways is
    /// whole.
    pub fn textures_by_use(&self) -> (Vec<u32>, Vec<u32>) {
        let (mut whole, mut levelled) = (Vec::new(), Vec::new());
        for s in &self.surfaces {
            let road = matches!(s, TerrainSurface::Surface(_)) && !self.patches.is_empty();
            for (t, data, _) in s.textures() {
                if road && data {
                    levelled.push(t);
                } else {
                    whole.push(t);
                }
            }
        }
        levelled.retain(|t| !whole.contains(t));
        levelled.sort_unstable();
        levelled.dedup();
        (whole, levelled)
    }

    pub fn layout() -> VertexLayout {
        VertexLayout::packed(&[
            (VertexSemantic::Position, VertexFormat::Float3),
            (VertexSemantic::Normal, VertexFormat::Float3),
            (VertexSemantic::TexCoord(0), VertexFormat::Float2),
            (VertexSemantic::Color, VertexFormat::UNorm4x8),
            (VertexSemantic::Tangent, VertexFormat::Float4),
        ])
        .expect("valid layout")
    }

    pub fn vertex_count(&self) -> u32 {
        (self.vertices.len() / TERRAIN_STRIDE) as u32
    }

    /// Vertex positions, relative to `origin`.
    pub fn positions(&self) -> Vec<Vec3> {
        self.vertices
            .chunks_exact(TERRAIN_STRIDE)
            .map(|v| {
                let f = |i: usize| f32::from_le_bytes(v[i..i + 4].try_into().expect("4 bytes"));
                Vec3::new(f(0), f(4), f(8))
            })
            .collect()
    }

    /// Its collision from its cell's `PHY2` mesh shapes (each at its
    /// `shape_place`, in the cell's space), each triangle made of what its
    /// nearest drawn ground triangle is: the `PHY2` triangles carry no
    /// surface of their own (their flags word is 10 on all 3,983,915 of the
    /// 400 cells'). INVENTED: the nearest-ground material. `None` without
    /// a mesh shape.
    ///
    /// It slides as its `PHY2`'s first body says ([`BodyMaterial::of`]:
    /// friction from record +0x3C, 1.0 on the cells sampled, and no bounce).
    /// From the 360 code: a cell is a `TerrainObject` (store 0x83655EA4,
    /// named at 0x823C02C0), whose actor (0x82402200 makes a
    /// `PhysicsActorTerrainMesh`, class 0x820C9178) builds its physics
    /// (slot +0x120, 0x821948C0) from the model's `PHY2` through the part
    /// walk (0x8216C570, 0x8216BC08) and the body builder (0x8216A290),
    /// which sets that friction and restitution 0.
    ///
    /// [`BodyMaterial::of`]: crate::physics::BodyMaterial::of
    fn collision_of(&self, phy: &m2_assets::physics::Physics) -> Option<CollisionShape> {
        let mut vertices: Vec<Vec3> = Vec::new();
        let mut triangles: Vec<[u32; 3]> = Vec::new();
        for (k, shape) in phy.shapes.iter().enumerate() {
            if !matches!(shape.geometry, m2_assets::physics::Geometry::Mesh { .. }) {
                continue;
            }
            let (v, t) = shape.geometry.triangles(shape.radius);
            let (at, turn) = phy
                .shape_place(k)
                .map_or((Vec3::ZERO, Quat::IDENTITY), |(a, r)| {
                    (Vec3::from(a), Quat::from_array(r))
                });
            let base = vertices.len() as u32;
            vertices.extend(v.into_iter().map(|p| seamless(turn * Vec3::from(p) + at)));
            triangles.extend(
                t.into_iter()
                    .map(|t| [t[0] + base, t[1] + base, t[2] + base]),
            );
        }
        if triangles.is_empty() {
            return None;
        }
        let surfaces = self.nearest_ground_surfaces(&vertices, &triangles);
        let mut collision = CollisionShape::mesh_of(&vertices, &triangles, &surfaces)?;
        collision.material = phy.bodies.first().map(crate::physics::BodyMaterial::of);
        Some(collision)
    }

    /// For each of `triangles` (of `vertices`, in this mesh's space), the
    /// surface (`made_of`) of the drawn ground triangle whose centre is
    /// nearest its own, level (0 with no ground).
    fn nearest_ground_surfaces(&self, vertices: &[Vec3], triangles: &[[u32; 3]]) -> Vec<u32> {
        const BUCKET: f32 = 4.0;
        let ground = self.positions();
        let n = self.indices.len() / 3;
        let mut made = vec![0u32; n];
        for &(first, count, s) in &self.ranges {
            let m = self.made_of.get(s).copied().unwrap_or(0);
            let (a, b) = ((first / 3) as usize, ((first + count) / 3) as usize);
            if let Some(run) = made.get_mut(a..b.min(n)) {
                run.fill(m);
            }
        }
        let key = |p: Vec3| ((p.x / BUCKET).floor() as i32, (p.z / BUCKET).floor() as i32);
        let mut grid: HashMap<(i32, i32), Vec<(Vec3, u32)>> = HashMap::new();
        for (k, t) in self.indices.chunks_exact(3).enumerate() {
            let c = t
                .iter()
                .filter_map(|&i| ground.get(i as usize))
                .sum::<Vec3>()
                / 3.0;
            grid.entry(key(c)).or_default().push((c, made[k]));
        }
        triangles
            .iter()
            .map(|t| {
                let c = t.iter().map(|&i| vertices[i as usize]).sum::<Vec3>() / 3.0;
                let (kx, kz) = key(c);
                let mut best: Option<(f32, u32)> = None;
                for r in 0i32..4 {
                    for dx in -r..=r {
                        for dz in -r..=r {
                            if dx.abs().max(dz.abs()) != r {
                                continue;
                            }
                            for &(g, m) in grid.get(&(kx + dx, kz + dz)).into_iter().flatten() {
                                let d = (g - c).with_y(0.0).length_squared();
                                if best.is_none_or(|b| d < b.0) {
                                    best = Some((d, m));
                                }
                            }
                        }
                    }
                    if best.is_some() {
                        break;
                    }
                }
                best.map_or(0, |b| b.1)
            })
            .collect()
    }

    fn build_collision(&mut self) {
        let triangles: Vec<[u32; 3]> = self
            .indices
            .chunks_exact(3)
            .map(|t| [t[0], t[1], t[2]])
            .collect();
        let mut surfaces = vec![0; triangles.len()];
        for &(first, count, s) in &self.ranges {
            let made_of = self.made_of.get(s).copied().unwrap_or(0);
            let (a, b) = ((first / 3) as usize, ((first + count) / 3) as usize);
            if let Some(run) = surfaces.get_mut(a..b.min(triangles.len())) {
                run.fill(made_of);
            }
        }
        self.collision = CollisionShape::mesh_of(&self.positions(), &triangles, &surfaces);
    }

    pub fn vertex_desc(&self) -> VertexBufferDesc {
        VertexBufferDesc {
            layout: Self::layout(),
            vertex_count: self.vertex_count(),
            usage: BufferUsage::Static,
        }
    }

    pub fn index_desc(&self) -> IndexBufferDesc {
        IndexBufferDesc {
            format: IndexFormat::U32,
            index_count: self.indices.len() as u32,
            usage: BufferUsage::Static,
        }
    }

    pub fn index_bytes(&self) -> Vec<u8> {
        self.indices.iter().flat_map(|i| i.to_le_bytes()).collect()
    }

    /// Appends `group`'s vertices, offset by `offset` from the mesh origin,
    /// with texture coordinates from `uv`; returns the first one's index.
    fn add_vertices(
        &mut self,
        group: &TerrainGroup<'_>,
        offset: Vec3,
        uv: impl Fn(Vec3, [f32; 2]) -> [f32; 2],
    ) -> u32 {
        let positions = group.positions();
        let read = |usage| {
            group
                .decl
                .find(usage, 0)
                .and_then(|e| group.vertices.read(e))
                .unwrap_or_default()
        };
        let normals = read(DeclUsage::Normal);
        let own_uvs = read(DeclUsage::TexCoord);
        let colours = read(DeclUsage::Color);
        let tangents = read(DeclUsage::Tangent);
        let first = self.vertex_count();
        for (i, p) in positions.iter().enumerate() {
            let pos = Vec3::from(*p) + offset;
            let n = normals
                .get(i)
                .and_then(|n| Vec3::new(n[0], n[1], n[2]).try_normalize())
                .unwrap_or(Vec3::Y);
            self.bounds.0 = self.bounds.0.min(pos);
            self.bounds.1 = self.bounds.1.max(pos);
            let t = uv(pos, own_uvs.get(i).map_or([0.0; 2], |t| [t[0], t[1]]));
            for f in [pos.x, pos.y, pos.z, n.x, n.y, n.z, t[0], t[1]] {
                self.vertices.extend(f.to_le_bytes());
            }
            let c = colours.get(i).copied().unwrap_or([1.0, 0.0, 0.0, 0.0]);
            self.vertices
                .extend(c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8));
            let tangent = tangents.get(i).copied().unwrap_or([0.0; 4]);
            for f in tangent {
                self.vertices.extend(f.to_le_bytes());
            }
        }
        first
    }

    /// Adds the finest level of detail of `group`, each triangle with the
    /// surface its material range names (`surface(material index)`), into
    /// `buckets` (per surface, its triangles); the first full range draws
    /// it all with `fallback` when the group has no material ranges. The
    /// coarser levels lie over the same ground and are left out.
    #[allow(clippy::too_many_arguments)]
    fn add_group(
        &mut self,
        group: &TerrainGroup<'_>,
        offset: Vec3,
        centre: Vec3,
        surface: impl Fn(u32) -> Option<(usize, UvSource)>,
        fallback: (usize, UvSource),
        buckets: &mut HashMap<usize, Vec<u32>>,
        seen: &mut HashSet<(usize, [u32; 3])>,
    ) {
        log_near(group, offset + centre);
        let count = group.positions().len();
        let ranges: Vec<_> = if group.material_ranges.is_empty() {
            group
                .full_ranges
                .iter()
                .take(1)
                .map(|r| (r, fallback))
                .collect()
        } else {
            group
                .lod_ranges(0)
                .iter()
                .map(|r| (r, surface(r.material).unwrap_or(fallback)))
                .collect()
        };
        let mut firsts: HashMap<UvSource, u32> = HashMap::new();
        for (r, (surface, source)) in ranges {
            let first = *firsts.entry(source).or_insert_with(|| {
                self.add_vertices(group, offset, |pos, own| match source {
                    UvSource::Own => own,
                    UvSource::CellMap => colour_map_uv(pos.x, pos.z),
                    UvSource::Island => {
                        let w = pos + centre;
                        [(ISLAND / 2.0 - w.x) / ISLAND, (ISLAND / 2.0 - w.z) / ISLAND]
                    }
                })
            });
            let out = buckets.entry(surface).or_default();
            for tri in group.triangles(r) {
                if tri.iter().any(|&i| usize::from(i) >= count) {
                    continue;
                }
                let tri = tri.map(|i| first + u32::from(i));
                let mut key = tri;
                key.sort_unstable();
                if seen.insert((surface, key)) {
                    out.extend(tri);
                }
            }
        }
    }

    /// Lays `buckets` out as `indices` and `ranges`, by surface, each
    /// triangle wound to face the way its vertices' normals do.
    fn finish(&mut self, mut buckets: HashMap<usize, Vec<u32>>) {
        self.orient(&mut buckets);
        let mut order: Vec<_> = buckets.into_iter().filter(|b| !b.1.is_empty()).collect();
        order.sort_unstable_by_key(|b| b.0);
        for (surface, tris) in order {
            let first = self.indices.len() as u32;
            self.indices.extend(&tris);
            self.ranges.push((first, tris.len() as u32, surface));
        }
    }

    /// Turns round the triangles wound against the rest: most of a mesh's
    /// triangles face (by their winding) the way their vertices' normals
    /// point, but some of the strips' triangles come out the other way
    /// round, and culled as back faces they left holes in the ground (the
    /// bank under sea2's lip) that collision, being two-sided, didn't have.
    /// A triangle whose face is nearly edge-on to its normals is left be.
    fn orient(&mut self, buckets: &mut HashMap<usize, Vec<u32>>) {
        let vertex = |v: u32, at: usize| {
            let o = v as usize * TERRAIN_STRIDE + at;
            let f = |i: usize| {
                f32::from_le_bytes(self.vertices[o + i..o + i + 4].try_into().expect("4 bytes"))
            };
            Vec3::new(f(0), f(4), f(8))
        };
        // Cosine between a triangle's face and its mean vertex normal.
        let facing = |t: &[u32]| {
            let [a, b, c] = [t[0], t[1], t[2]].map(|v| vertex(v, 0));
            let face = (b - a).cross(c - a).normalize_or_zero();
            let normal =
                (vertex(t[0], 12) + vertex(t[1], 12) + vertex(t[2], 12)).normalize_or_zero();
            face.dot(normal)
        };
        let mut keys: Vec<usize> = buckets.keys().copied().collect();
        keys.sort_unstable();
        let way: f32 = keys
            .iter()
            .flat_map(|k| buckets[k].chunks_exact(3))
            .map(|t| facing(t).signum())
            .sum::<f32>()
            .signum();
        let mut flips = Vec::new();
        for &k in &keys {
            for (i, t) in buckets[&k].chunks_exact(3).enumerate() {
                if facing(t) * way < -0.2 {
                    flips.push((k, i));
                }
            }
        }
        self.flipped += flips.len();
        for (k, i) in flips {
            buckets
                .get_mut(&k)
                .expect("bucket")
                .swap(i * 3 + 1, i * 3 + 2);
        }
    }

    /// Hangs a strip `depth` metres deep below every open edge (an edge of
    /// one triangle only), so cracks where a low-resolution tile meets
    /// another detail level show ground instead of sky. Drawn both ways
    /// round, as the crack may be seen from either side. Only ground ranges
    /// get skirts; they join the first ground range.
    fn add_skirts(&mut self, depth: f32) {
        if !skirts_wanted() {
            return;
        }
        let ground: Vec<usize> = self
            .ranges
            .iter()
            .enumerate()
            .filter(|(_, r)| matches!(self.surfaces[r.2], TerrainSurface::Ground { .. }))
            .map(|(i, _)| i)
            .collect();
        let Some(&host) = ground.first() else {
            return;
        };
        let mut edges: HashMap<(u32, u32), u32> = HashMap::new();
        for &g in &ground {
            let (first, count, _) = self.ranges[g];
            for t in self.indices[first as usize..(first + count) as usize].chunks_exact(3) {
                for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    *edges.entry((a.min(b), a.max(b))).or_default() += 1;
                }
            }
        }
        let mut open: Vec<(u32, u32)> = edges
            .into_iter()
            .filter(|&(_, n)| n == 1)
            .map(|(e, _)| e)
            .collect();
        open.sort_unstable();
        let mut lowered: HashMap<u32, u32> = HashMap::new();
        let mut lower = |mesh: &mut Self, v: u32| {
            *lowered.entry(v).or_insert_with(|| {
                let at = v as usize * TERRAIN_STRIDE;
                let mut vertex = mesh.vertices[at..at + TERRAIN_STRIDE].to_vec();
                let y = f32::from_le_bytes(vertex[4..8].try_into().expect("4 bytes")) - depth;
                vertex[4..8].copy_from_slice(&y.to_le_bytes());
                mesh.bounds.0.y = mesh.bounds.0.y.min(y);
                mesh.vertices.extend(vertex);
                mesh.vertex_count() - 1
            })
        };
        let mut skirt = Vec::new();
        for (a, b) in open {
            let (la, lb) = (lower(self, a), lower(self, b));
            skirt.extend([a, b, lb, a, lb, la, a, lb, b, a, la, lb]);
        }
        // Insert after the host range and shift the ranges behind it.
        let (first, count, _) = self.ranges[host];
        let at = (first + count) as usize;
        let added = skirt.len() as u32;
        self.indices.splice(at..at, skirt);
        self.ranges[host].1 += added;
        for r in self.ranges.iter_mut().skip(host + 1) {
            r.0 += added;
        }
    }

    fn empty(origin: Vec3) -> Self {
        Self {
            origin,
            bounds: (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
            ..Self::default()
        }
    }
}

/// The surface a cell material draws with: ground for the terrain
/// shaders (or an unknown technique), a model-style surface otherwise.
fn cell_surface(m: &TerrainMaterial) -> TerrainSurface {
    let terrain = Technique::from_hash(m.material.technique).map_or(Some(0), |t| t.terrain_layers);
    match terrain {
        Some(layers) => {
            let slot = |i: usize| m.material.textures.get(i).copied().filter(|&t| t != 0);
            TerrainSurface::Ground {
                colour_map: slot(0),
                detail_map: slot(1),
                layers: (0..usize::from(layers).min(4))
                    .filter_map(|l| {
                        let rows = &m.uv[l];
                        slot(2 + l * 2).map(|t| {
                            (
                                t,
                                [
                                    [rows[0], rows[1], rows[2], rows[3]],
                                    [rows[4], rows[5], rows[6], rows[7]],
                                ],
                            )
                        })
                    })
                    .collect(),
            }
        }
        None => TerrainSurface::Surface(m.material.clone()),
    }
}

/// A terrain cell's half width, metres (cells are 400 m square).
const CELL_HALF: f32 = 200.0;

/// `p` (in a cell's space) with an edge coordinate put exactly on the
/// cell's edge: a cell's PHY2 vertices are quantised to its bounds of
/// +-199.99998 m, which leaves a 0.04 mm seam between neighbouring cells
/// that a ray straight down on the boundary falls through (#801: a drive
/// check spawned on x = 2800 never landed; a dinghy on z = -400 was
/// pushed along the seam). Invented: the 360's handling of the seam isn't
/// read.
fn seamless(p: Vec3) -> Vec3 {
    let snap = |v: f32| {
        if (v.abs() - CELL_HALF).abs() < 1e-3 {
            CELL_HALF.copysign(v)
        } else {
            v
        }
    };
    Vec3::new(snap(p.x), p.y, snap(p.z))
}

/// Reads and decodes terrain cell `hash` centred at `centre`.
pub fn terrain_cell<R: Read + Seek>(
    source: &mut AssetSource<R>,
    hash: u32,
    centre: Vec3,
) -> Result<TerrainMesh, AssetError> {
    let data = source.asset(hash, m2_assets::terrain::TERRAIN_TYPE)?;
    let cell = TerrainCell::parse(&data).map_err(|e| AssetError::Terrain {
        hash,
        message: e.to_string(),
    })?;
    let mut mesh = TerrainMesh::empty(centre);
    mesh.surfaces = cell.materials.iter().map(cell_surface).collect();
    mesh.made_of = cell.materials.iter().map(|m| m.material.surface).collect();
    // Groups drawn without a material range use the cell's plain ground.
    let fallback = mesh.surfaces.len();
    mesh.surfaces.push(TerrainSurface::Ground {
        colour_map: cell.colour_map(),
        detail_map: cell
            .materials
            .first()
            .and_then(|m| m.material.textures.get(1).copied())
            .filter(|&t| t != 0),
        layers: Vec::new(),
    });
    let sources: Vec<UvSource> = mesh
        .surfaces
        .iter()
        .map(|s| match s {
            TerrainSurface::Ground { .. } => UvSource::CellMap,
            TerrainSurface::Surface(_) => UvSource::Own,
        })
        .collect();
    // Materials that draw alike share one range (cells repeat them).
    let same: Vec<usize> = (0..mesh.surfaces.len())
        .map(|i| {
            (0..i)
                .find(|&j| mesh.surfaces[j] == mesh.surfaces[i])
                .unwrap_or(i)
        })
        .collect();
    let mut buckets = HashMap::new();
    let mut seen = HashSet::new();
    for patch in &cell.patches {
        let offset = Vec3::from(patch.offset);
        let sphere = patch.sphere;
        mesh.patches
            .push((offset + Vec3::from(sphere.center), sphere.radius));
        for g in &patch.groups {
            mesh.add_group(
                g,
                offset,
                centre,
                |m| sources.get(m as usize).map(|&s| (same[m as usize], s)),
                (fallback, UvSource::CellMap),
                &mut buckets,
                &mut seen,
            );
        }
    }
    mesh.finish(buckets);
    mesh.build_collision();
    // Its collision is its own `PHY2`'s, where it has one (all 400 cells
    // do): the 360 stands vehicles on that mesh, not the drawn ground
    // (Xenia sub2: the El Grande's four wheel contacts at OilCon020 are on
    // cell B57346DA's PHY2 to 1-8 mm, and 0.11-0.15 m above its GEOM).
    if let Some(phy) = m2_assets::Ucfx::parse(&data)
        .ok()
        .and_then(|u| u.top_level(*b"PHY2").map(<[u8]>::to_vec))
        .and_then(|d| m2_assets::physics::Physics::parse(&d).ok())
        && let Some(collision) = mesh.collision_of(&phy)
    {
        mesh.collision = Some(collision);
    }
    Ok(mesh)
}

/// Reads and decodes low-resolution tile `hash` centred at `centre`,
/// textured with the island-wide map.
pub fn low_res_tile<R: Read + Seek>(
    source: &mut AssetSource<R>,
    hash: u32,
    centre: Vec3,
) -> Result<TerrainMesh, AssetError> {
    let data = source.asset(hash, m2_assets::terrain::LOW_RES_TYPE)?;
    let tile = LowResTile::parse(&data).map_err(|e| AssetError::Terrain {
        hash,
        message: e.to_string(),
    })?;
    let map = tile
        .materials
        .first()
        .and_then(|m| m.textures.first().copied())
        .filter(|&t| t != 0);
    let mut mesh = TerrainMesh::empty(centre);
    mesh.surfaces.push(TerrainSurface::Ground {
        colour_map: map,
        detail_map: None,
        layers: Vec::new(),
    });
    let mut buckets = HashMap::new();
    // The island map follows the cell maps' axes at island scale.
    mesh.add_group(
        &tile.group,
        Vec3::ZERO,
        centre,
        |_| Some((0, UvSource::Island)),
        (0, UvSource::Island),
        &mut buckets,
        &mut HashSet::new(),
    );
    mesh.finish(buckets);
    mesh.add_skirts(TILE_SKIRT);
    Ok(mesh)
}

#[cfg(test)]
mod tests {
    // The field names `TerrainFade_Parse` reads hash to the template
    // database's fields, in the order its records keep them.
    #[test]
    fn terrain_fade_names_hash_to_the_fields() {
        let names = [
            "Global Fade Start Distance",
            "Global Fade End Distance",
            "Detail Fade Start Distance",
            "Detail Fade End Distance",
            "Detail Tiling Distance",
        ];
        let hashes = [
            0x72c0_cddb,
            0x9af6_77fa,
            0xa7fd_b291,
            0x9aa4_8c6c,
            0xfef8_ed74,
        ];
        for (name, hash) in names.into_iter().zip(hashes) {
            assert_eq!(m2_assets::name_hash(name), hash, "{name}");
        }
    }

    fn fade_component<'a>(
        data: &'a [u8],
        fields: &[(&str, u16)],
    ) -> m2_assets::layer::Component<'a> {
        m2_assets::layer::Component {
            name: "TerrainFade",
            hash: 0,
            version: 1,
            count: 1,
            flags: 0,
            record_size: 20,
            fields: fields
                .iter()
                .map(|&(name, offset)| m2_assets::layer::Field {
                    ty: 7,
                    name_hash: m2_assets::name_hash(name),
                    unk_0x08: 0,
                    offset,
                    bit_shift: 0,
                    bit_width: 0,
                })
                .collect(),
            data,
            grouped: false,
        }
    }

    // The cells' template: its colour map takes over from -75 m to 300 m,
    // its grain fades from 15 to 20 m and repeats every 2 m.
    #[test]
    fn a_terrain_fade_record_is_read_by_its_fields_names() {
        let data: Vec<u8> = [0x8000_6911u32]
            .into_iter()
            .chain([-75.0f32, 300.0, 15.0, 20.0, 2.0].map(f32::to_bits))
            .flat_map(u32::to_le_bytes)
            .collect();
        let all = [
            ("Global Fade Start Distance", 0),
            ("Global Fade End Distance", 4),
            ("Detail Fade Start Distance", 8),
            ("Detail Fade End Distance", 12),
            ("Detail Tiling Distance", 16),
        ];
        let fades = super::terrain_fades(&fade_component(&data, &all));
        let fade = super::TerrainFade {
            global_start: -75.0,
            global_end: 300.0,
            detail_start: 15.0,
            detail_end: 20.0,
            tiling: 2.0,
        };
        assert_eq!(fades.get(&0x8000_6911), Some(&fade));
        // A field the schema lacks takes the 360's default.
        let fades = super::terrain_fades(&fade_component(&data, &all[..4]));
        assert_eq!(fades[&0x8000_6911].tiling, 2.0);
        let fades = super::terrain_fades(&fade_component(&data, &all[1..]));
        assert_eq!(fades[&0x8000_6911].global_start, 100.0);
    }

    // `TerrainObject_Create` 0x82402200's defaults, for an object without
    // a record.
    #[test]
    fn a_terrain_object_without_a_fade_record_takes_the_360s_defaults() {
        let d = super::TerrainFade::default();
        assert_eq!(
            [
                d.global_start,
                d.global_end,
                d.detail_start,
                d.detail_end,
                d.tiling
            ],
            [100.0, 150.0, 15.0, 20.0, 2.0]
        );
        let g = d.ground();
        assert_eq!((g.detail_start, g.detail_end), (15.0, 20.0));
    }

    // `ids` by its index gives what the scan of `names` gave: every id of
    // that name in any case, lowest first, through a member's own id
    // suffix; it sees names added since, and none renamed away.
    #[test]
    fn template_ids_by_name_index_match_the_names() {
        let mut db = super::Templates::default();
        db.names.insert(0x8000_0009, "UH1 Transport".to_owned());
        db.names.insert(0x8000_0003, "uh1 transport".to_owned());
        db.names.insert(0x8000_0005, "Ka29b".to_owned());
        assert_eq!(db.ids("UH1 TRANSPORT"), vec![0x8000_0003, 0x8000_0009]);
        assert_eq!(db.id("_Ka29b 0x001384eb"), Some(0x8000_0005));
        assert!(db.ids("Mi26").is_empty());
        db.names.insert(0x8000_0001, "Mi26".to_owned());
        assert_eq!(db.id("mi26"), Some(0x8000_0001), "a name added since");
        db.names.insert(0x8000_0005, "Ka29b (old)".to_owned());
        assert!(db.ids("Ka29b").is_empty(), "renamed away");
        assert_eq!(db.clone().id("uh1 Transport"), Some(0x8000_0003));
    }

    // An entity named by its model (q769's `_oc_veh_semi_fueltrailer
    // 0x00094b0f`), an instance of a vehicle template, resolves to that
    // template, so the props pass it by; one named by a template resolves to
    // it; a prop's resolves to its non-vehicle template.
    #[test]
    fn an_entity_named_by_its_model_resolves_to_its_vehicle_template() {
        let mut db = Templates::default();
        let trailer = TemplateInfo {
            model: Some(7),
            vehicle: Some(VehicleKind::Car),
            engine: None,
            person: false,
            human: false,
        };
        let crate_ = TemplateInfo {
            vehicle: None,
            ..trailer
        };
        db.names.insert(0x8000_0001, "Fuel Trailer".to_owned());
        db.infos.insert(0x8000_0001, trailer);
        db.by_name.insert("fuel trailer".to_owned(), trailer);
        db.names.insert(0x8000_0002, "Crate".to_owned());
        db.infos.insert(0x8000_0002, crate_);
        db.by_name.insert("crate".to_owned(), crate_);
        let (name, t) = entity_template(&db, "_oc_veh_semi_fueltrailer", 0x8000_0001).unwrap();
        assert_eq!(name, "Fuel Trailer");
        assert!(t.vehicle.is_some());
        let (name, t) = entity_template(&db, "Fuel Trailer", 0).unwrap();
        assert_eq!(name, "Fuel Trailer");
        assert!(t.vehicle.is_some());
        let (_, t) = entity_template(&db, "crate_on_dock", 0x8000_0002).unwrap();
        assert!(t.vehicle.is_none());
        assert!(entity_template(&db, "nothing", 0x8000_0099).is_none());
    }

    // A catalogue car takes its model's template's tuning (no template is
    // named by a model's name): `civ_veh_car_phoenix` is "Phoenix
    // (crappy)"'s model, 2000 kg; "Phoenix", Xenia's 2500 kg one, is
    // `global_veh_phoenix_body`'s (the installed data's masses).
    #[test]
    fn a_catalogue_car_takes_its_models_template_mass() {
        let mut db = Templates::default();
        let car = |model| TemplateInfo {
            model: Some(model),
            vehicle: Some(VehicleKind::Car),
            engine: None,
            person: false,
            human: false,
        };
        for (id, name, model, mass) in [
            (0x8000_5c55, "Phoenix", 0x4a57_9010, 2500.0),
            (0x8000_85c1, "Phoenix (crappy)", 0x8c83_f560, 2000.0),
        ] {
            db.names.insert(id, name.to_owned());
            db.infos.insert(id, car(model));
            db.by_name.insert(name.to_ascii_lowercase(), car(model));
            db.tuning.insert(
                id,
                VehicleTuning {
                    mass: Some(mass),
                    ..VehicleTuning::default()
                },
            );
        }
        let mass = |name, model| db.tuning_for(name, model).and_then(|t| t.mass);
        assert_eq!(mass("civ_veh_car_phoenix", 0x8c83_f560), Some(2000.0));
        assert_eq!(mass("global_veh_phoenix_body", 0x4a57_9010), Some(2500.0));
        assert_eq!(mass("Phoenix", 0), Some(2500.0));
    }

    use super::*;

    #[test]
    fn a_vehicle_s_winch_is_its_own_template_s_else_its_model_s() {
        let info = |model| TemplateInfo {
            model: Some(model),
            vehicle: None,
            engine: None,
            person: false,
            human: false,
        };
        let w = |length| crate::winch::WinchParams {
            length,
            ..Default::default()
        };
        let db = Templates {
            names: HashMap::from([
                (0x8000_0001, "Mi35 (base)".to_owned()),
                (0x8000_0002, "Mi35 (Driver)".to_owned()),
                (0x8000_0003, "Mi35 (Full)".to_owned()),
            ]),
            infos: HashMap::from([
                (0x8000_0001, info(7)),
                (0x8000_0002, info(7)),
                (0x8000_0003, info(7)),
            ]),
            winches: HashMap::from([(0x8000_0002, w(8.0)), (0x8000_0003, w(9.0))]),
            ..Templates::default()
        };
        assert_eq!(db.winch_for("Mi35 (Full)", 7).map(|p| p.length), Some(9.0));
        // No winch of its own: its model's lowest id's.
        assert_eq!(db.winch_for("Mi35 (base)", 7).map(|p| p.length), Some(8.0));
        assert_eq!(db.winch_for("Other", 8), None);
    }

    fn gun(template: u32, semi: bool, blast: bool) -> crate::weapons::WeaponSpec {
        let b = crate::weapons::Blast {
            template: 99,
            radius: 2.0,
            damage: 40.0,
            min_damage: 0.0,
            max_force: 0.0,
            key: None,
            detail: 0,
            arc: 0.0,
        };
        crate::weapons::WeaponSpec {
            template,
            name: format!("gun {template}"),
            model: Some(template + 100),
            class: None,
            clip_name: None,
            semi,
            rate_of_fire: 150.0,
            aim_ai: 15f32.to_radians(),
            clip: 8,
            reserve_clips: 4,
            pellets: 1,
            rounds_per_reload: 0,
            scatter: 1.0,
            ammo: crate::weapons::Ammo {
                template: template + 200,
                velocity: 42.5,
                max_velocity: 300.0,
                human_boost: 8.0,
                gravity: 0.0,
                damage: 10.0,
                damage_min: 5.0,
                falloff: (15.0, 50.0),
                dropoff: 1.0,
                hero: 1.0,
                key: Some(7),
                blast: blast.then_some(b),
                timer: None,
                timer_blast: None,
                homing: None,
                model: None,
                sticky: false,
                noise: None,
            },
            lock_on: None,
            seeker: None,
            pickup: None,
            feel: Default::default(),
            hint: None,
            ui: None,
            assist: None,
            camera: None,
            scope: None,
        }
    }

    // A soldier listed only a launcher and a pistol carries the pistol;
    // one listed a rifle as well carries the rifle, whatever comes first.
    #[test]
    fn a_bridge_segment_is_a_model_but_other_junctions_are_not() {
        // ChiCon002's `_maracaibo_bridge_segmenta`: a junction that blows up.
        assert!(!leaves_out("RoadIntersection", true));
        assert!(leaves_out("RoadIntersection", false));
        // Whatever else it has that isn't a prop still leaves it out.
        assert!(leaves_out("Path", true));
        assert!(leaves_out("Ai", true));
    }

    // A spawner stands in its template's model (the 360's layer loader
    // makes every entity with its template's physics): OilCon050's OC
    // guard towers, whose posts are 7.3 m up, are put up with their
    // defender's spawner; a person's own components still leave theirs
    // out.
    #[test]
    fn a_spawner_still_stands_in_its_templates_model() {
        let left_out = |c: &str| {
            (NOT_TEMPLATES.contains(&c) || NOT_PROPS.contains(&c)) && leaves_out(c, false)
        };
        assert!(!left_out("PopulationSimpleSpawner"));
        assert!(left_out("Ai"));
        assert!(left_out("PopulationDensity"));
    }

    /// A state layer placing entities `placed` (id, name, template), each
    /// of `components` with a record for the entities listed; made-up data.
    fn state_layer<R>(
        placed: &[(u32, &str, u32)],
        components: &[(&str, &[u32])],
        f: impl FnOnce(&Layer<'_>) -> R,
    ) -> R {
        use m2_assets::layer::Component;
        let mut names = Vec::new();
        let mut transforms = Vec::new();
        for &(id, name, template) in placed {
            names.extend(id.to_le_bytes());
            names.extend(name.as_bytes());
            names.extend([0, 0]);
            transforms.extend(id.to_le_bytes());
            for v in [5.0f32, 6.0, 7.0, 0.0, 0.0, 0.0, 0.0, 1.0] {
                transforms.extend(v.to_le_bytes());
            }
            transforms.extend(template.to_le_bytes());
            transforms.extend([0, 0]);
        }
        let records: Vec<(&str, u32, Vec<u8>)> = components
            .iter()
            .map(|&(c, ids)| {
                let data = ids.iter().flat_map(|e| [*e, 0]).flat_map(u32::to_le_bytes);
                (c, ids.len() as u32, data.collect())
            })
            .collect();
        let n = placed.len() as u32;
        let table = [("Name", n, names), ("Transform", n, transforms)]
            .into_iter()
            .chain(records)
            .collect::<Vec<_>>();
        f(&Layer {
            header: [0; 2],
            enums: &[],
            components: table
                .iter()
                .map(|(name, count, data)| Component {
                    name,
                    hash: name_hash(name),
                    version: 1,
                    count: *count,
                    flags: 0,
                    record_size: 0,
                    fields: Vec::new(),
                    data,
                    grouped: false,
                })
                .collect(),
            flgt: 0,
            flags: &[],
            uniq: &[],
        })
    }

    /// Assets whose templates are an emplaced gun (its template with AI, as
    /// a crewed one's may be), a soldier and a crate.
    fn gun_assets() -> Assets {
        let mut templates = Templates::default();
        for (id, name, person, human) in [
            (0x8000_0001, "Emplaced Gun (Driver)", true, false),
            (0x8000_0002, "Soldier", true, true),
            (0x8000_0003, "Crate", false, false),
            (0x8000_0004, "Emplaced Thing", false, false),
        ] {
            let t = TemplateInfo {
                model: (id != 0x8000_0004).then_some(id & 0xff),
                vehicle: None,
                engine: None,
                person,
                human,
            };
            templates.names.insert(id, name.to_owned());
            templates.infos.insert(id, t);
            templates.by_name.insert(name.to_ascii_lowercase(), t);
        }
        templates
            .leavings
            .labels
            .insert(0x8000_0001, vec![name_hash("Emplacedweapon")]);
        Assets {
            models: HashSet::new(),
            any: HashSet::new(),
            types: HashMap::new(),
            templates,
        }
    }

    // OilCon002's `Emplaced ZU23 (Driver)` had its marker over an empty
    // ring (play of 2026-12-24): a gun with a crew or AI of its own was
    // taken for a person and stood nowhere. That its own records are these
    // is inferred, not read.
    #[test]
    fn a_crewed_emplaced_gun_stands_and_is_no_person() {
        let assets = gun_assets();
        let placed = [
            (10, "Emplaced Gun (Driver) 0x0000000a", 0x8000_0001),
            (11, "renamed_gun", 0x8000_0001),
            (12, "Soldier 0x0000000c", 0x8000_0002),
            (13, "Crate 0x0000000d", 0x8000_0003),
            (14, "Crate 0x0000000e", 0x8000_0003),
            (15, "Emplaced Thing 0x0000000f", 0x8000_0004),
            (16, "Emplaced Gun (Driver) 0x00000010", 0x8000_0001),
        ];
        let own: [(&str, &[u32]); 3] = [
            ("Rider", &[10, 14]),
            ("Ai", &[10, 12]),
            ("PopulationFlow", &[16]),
        ];
        let w = state_layer(&placed, &own, |layer| {
            let mut w = WorldIndex::default();
            w.add_state_objects(layer, &assets);
            w.add_people(layer, 1, &mut Routes::default(), false, &assets.templates);
            w
        });
        let mut up: Vec<u32> = w.state_objects.keys().copied().collect();
        up.sort_unstable();
        // The guns and the plain crate; not the soldier, nor any other
        // thing with a crew's records.
        assert_eq!(up, [10, 11, 13]);
        assert_eq!(w.state_objects[&10].model, 1);
        let people: Vec<u32> = w.spawns.iter().map(|s| s.entity).collect();
        assert_eq!(people, [12]);
        // The log says what became of each gun but the plain ones.
        assert!(w.emplaced_notes[&10].contains("put up, with"));
        assert!(w.emplaced_notes[&15].contains("no model"));
        assert!(w.emplaced_notes[&16].contains("PopulationFlow"));
        assert!(!w.emplaced_notes.contains_key(&13));
        // One the scripts make stands too.
        let made = |name: &str| {
            let db = &assets.templates;
            db.scripted_prop(99, name, Vec3::ZERO, 0.0).is_some()
        };
        assert!(made("Emplaced Gun (Driver)") && !made("Soldier"));
    }

    #[test]
    fn a_soldier_without_a_rifle_carries_his_pistol() {
        let mut t = Templates::default();
        for (id, name) in [(1, "RPG"), (2, "Pistol"), (3, "Assault Rifle")] {
            t.names.insert(id, name.to_owned());
        }
        t.arms.weapons.insert(1, gun(1, true, true));
        t.arms.weapons.insert(2, gun(2, true, false));
        let rifle = HandGun::from_spec(&gun(3, false, false));
        t.guns.insert(3, rifle);
        t.equipment.insert(10, vec![1, 2]);
        t.equipment.insert(11, vec![2, 3]);
        t.equipment.insert(12, vec![1]);
        let (name, pistol) = t.rifle_of(10).unwrap();
        assert_eq!((name, pistol.template, pistol.damage), ("Pistol", 2, 10.0));
        assert_eq!(pistol.damage_key, Some(7));
        assert_eq!(t.rifle_of(11).map(|g| g.0), Some("Assault Rifle"));
        assert_eq!(t.rifle_of(12), None);
    }

    #[test]
    fn blockers_for_the_ai_alone_go_by_their_name() {
        assert!(ai_collision("_marsh_bridgemid_AIcollision"));
        assert!(ai_collision("_pmcoutpost_bridge_aicollision"));
        assert!(!ai_collision("_marsh_bridgemid"));
        assert!(!ai_collision("_pmcoutpost_bridgepole"));
    }

    #[test]
    fn start_points_end_start_and_a_number() {
        assert!(is_start("Starter_Pmc_Start1"));
        assert!(is_start("PmcCon001_Start1"));
        assert!(is_start("VzaCon001_start12"));
        assert!(!is_start("VzaCon001_StartingBoat"));
        assert!(!is_start("loc_pmc"));
        assert!(!is_start("Start1"));
    }

    #[test]
    fn a_models_engine_is_the_one_most_of_its_templates_use() {
        let t = |model, engine| TemplateInfo {
            model: Some(model),
            vehicle: Some(VehicleKind::Car),
            engine,
            person: false,
            human: false,
        };
        let db = Templates {
            by_name: HashMap::from([
                ("valiant".to_owned(), t(1, Some(0xaa))),
                ("valiant (driver)".to_owned(), t(1, Some(0xaa))),
                ("valiant (python)".to_owned(), t(1, Some(0xbb))),
                ("valiant (base)".to_owned(), t(1, None)),
                ("hmmwv".to_owned(), t(2, None)),
            ]),
            names: HashMap::from([(0x8000_0001, "Valiant (Python)".to_owned())]),
            ..Templates::default()
        };
        assert_eq!(
            db.by_id(0x8000_0001).map(|(n, _)| n),
            Some("Valiant (Python)")
        );
        assert_eq!(db.by_id(0x8000_0002), None);
        assert_eq!(db.engine_for_model(1), Some(0xaa));
        assert_eq!(db.engine_for_model(2), None);
        assert_eq!(db.engine_for_model(3), None);
    }

    #[test]
    fn a_fighters_aim_is_found_by_his_templates_name() {
        let ai = |accuracy, honorable| AiProfile {
            accuracy,
            honorable,
            ..AiProfile::default()
        };
        let named = |id, n: &str| (id, n.to_owned());
        let db = Templates {
            names: HashMap::from([
                named(1, "Allied Soldier"),
                named(2, "Allied Soldier"),
                named(3, "Crate"),
            ]),
            ai: HashMap::from([(1, ai(0.9, 0.8)), (2, ai(0.1, 0.1)), (4, ai(0.2, 0.2))]),
            ..Templates::default()
        };
        assert_eq!(
            db.fighter_aims(),
            HashMap::from([("allied soldier".to_owned(), (0.9, 0.8))])
        );
    }

    // PirCon004's scripts spawn its organ boxes (a prop's template) onto
    // its truck: put up as props, where they say; a person's or a
    // vehicle's template is no prop.
    #[test]
    fn a_prop_the_scripts_spawn_is_placed_where_they_say() {
        let t = |model, vehicle, human| TemplateInfo {
            model: Some(model),
            vehicle,
            engine: None,
            person: human,
            human,
        };
        let db = Templates {
            infos: HashMap::from([
                (0x8000_0001, t(7, None, false)),
                (0x8000_0002, t(8, None, true)),
                (0x8000_0003, t(9, Some(VehicleKind::Car), false)),
            ]),
            names: HashMap::from([
                (0x8000_0001, "_global_containertransplant".to_owned()),
                (0x8000_0002, "Pirate Thug".to_owned()),
                (0x8000_0003, "T300 (empty)".to_owned()),
            ]),
            ..Templates::default()
        };
        let at = Vec3::new(676.6, -7.9, 1285.6);
        let o = db
            .scripted_prop(0x1234, "_global_containertransplant", at, 0.5)
            .unwrap();
        assert_eq!(
            (o.entity, o.model, o.position, o.template),
            (0x1234, 7, at, 0x8000_0001)
        );
        assert!(o.rotation.abs_diff_eq(Quat::from_rotation_y(0.5), 1e-6));
        assert!(db.scripted_prop(1, "Pirate Thug", at, 0.0).is_none());
        assert!(db.scripted_prop(1, "T300 (empty)", at, 0.0).is_none());
        assert!(db.scripted_prop(1, "nothing", at, 0.0).is_none());
    }

    // Round 93's crate rockets gave her nothing: found by name, the RPG's
    // info was another's (likely a second template named "RPG").
    #[test]
    fn same_named_templates_keep_their_own_infos() {
        let t = |model| TemplateInfo {
            model: Some(model),
            vehicle: None,
            engine: None,
            person: false,
            human: false,
        };
        let db = Templates {
            by_name: HashMap::from([("rpg".to_owned(), t(1))]),
            infos: HashMap::from([(0x8000_0001, t(1)), (0x8000_0002, t(2))]),
            names: HashMap::from([
                (0x8000_0001, "RPG".to_owned()),
                (0x8000_0002, "RPG".to_owned()),
            ]),
            ..Templates::default()
        };
        assert_eq!(db.by_id(0x8000_0002).map(|(_, i)| i.model), Some(Some(2)));
        assert_eq!(db.get("RPG").map(|i| i.model), Some(Some(1)));
        assert_eq!(db.id("rpg"), Some(0x8000_0001));
    }

    #[test]
    fn a_vehicles_templates_are_its_own_then_its_models() {
        let t = |model| TemplateInfo {
            model: Some(model),
            vehicle: Some(VehicleKind::Car),
            engine: None,
            person: false,
            human: false,
        };
        let db = Templates {
            by_name: HashMap::from([
                ("amx30 (full)".to_owned(), t(1)),
                ("amx30".to_owned(), t(1)),
                ("m151".to_owned(), t(2)),
            ]),
            names: HashMap::from([(0x8000_0001, "AMX30 (Full)".to_owned())]),
            ..Templates::default()
        };
        assert_eq!(
            db.names_for("amx30 (full)", 1),
            ["AMX30 (Full)", "amx30", "amx30 (full)"]
        );
        assert_eq!(db.names_for("vz_veh_m151", 2), ["m151"]);
        assert!(db.names_for("nothing", 3).is_empty());
    }

    /// Synthetic templates, one of each kind: a soft-top jeep with no
    /// weapon link and a gun jeep on the same model, a tank with its
    /// cannon and MG, and two ruins and a seatless base template that must
    /// not count as variants. No game data is read.
    #[test]
    fn a_vehicle_has_only_the_guns_its_own_template_links() {
        use crate::weapons::{Armament, Mount};
        let (jeep, tank, gunboat) = (1, 2, 3);
        let templates = [
            (1, "M151 Softtop (VZ)", jeep),
            (2, "M151 .50Cal (VZ)", jeep),
            (3, "M151 (Base)", jeep),
            (4, "AMX30 (Full)", tank),
            (5, "AMX30 (Driver)", tank),
            (6, "AMX30 (Base)", tank),
            (7, "AMX30_RUIN", tank),
            (8, "Boat (Gun)", gunboat),
            (9, "Boat (Other Gun)", gunboat),
        ];
        let info = |model| TemplateInfo {
            model: Some(model),
            vehicle: Some(VehicleKind::Car),
            engine: None,
            person: false,
            human: false,
        };
        let id = |n: u32| 0x8000_0000 + n;
        let driver = name_hash("seat_driver");
        let gunner = name_hash("seat_gunner");
        let arm = |seat: u32, links: &[u32]| Armament {
            mounts: links
                .iter()
                .map(|&link| Mount {
                    link,
                    weapon: 100 + link,
                    hardpoint: 200 + link,
                })
                .collect(),
            couplings: Vec::new(),
            seats: vec![(seat, links.to_vec())],
        };
        let mut db = Templates {
            by_name: templates
                .iter()
                .map(|&(_, n, m)| (n.to_ascii_lowercase(), info(m)))
                .collect(),
            names: templates
                .iter()
                .map(|&(n, name, _)| (id(n), name.to_owned()))
                .collect(),
            vehicle_seats: [1, 2, 4, 5, 7, 8, 9]
                .into_iter()
                .map(|n| (id(n), Default::default()))
                .collect(),
            ruined: HashSet::from([id(7)]),
            ..Templates::default()
        };
        let jeep_mg = arm(gunner, &[1]);
        let tank_guns = arm(driver, &[2, 3]);
        db.arms.armaments.insert(id(2), jeep_mg.clone());
        db.arms.armaments.insert(id(4), tank_guns.clone());
        db.arms.armaments.insert(id(5), tank_guns.clone());
        db.arms.armaments.insert(id(8), arm(gunner, &[4]));
        db.arms.armaments.insert(id(9), arm(driver, &[5]));

        // The soft-top, however it is named, borrows no gun.
        assert_eq!(db.armament_for("M151 Softtop (VZ)", jeep), None);
        assert_eq!(db.armament_for("m151 softtop (vz) 0x0012abcd", jeep), None);
        // The gun jeep and the tank keep their own.
        assert_eq!(db.armament_for("M151 .50Cal (VZ)", jeep), Some(&jeep_mg));
        assert_eq!(db.armament_for("AMX30 (Full)", tank), Some(&tank_guns));
        // A label that names no template: a jeep that may be either gets
        // none; a tank or boat armed in every variant keeps its guns, the
        // driver's first.
        assert_eq!(db.armament_for("vz_veh_truck_m151", jeep), None);
        assert_eq!(db.armament_for("vz_veh_tank_amx30", tank), Some(&tank_guns));
        assert_eq!(
            db.armament_for("boat", gunboat).map(|a| a.mounts[0].link),
            Some(5)
        );
        assert_eq!(db.armament_for("nothing", 99), None);
        assert_eq!(db.arming("nothing", 99), Arming::Unknown);
        assert_eq!(db.arming("M151 Softtop (VZ)", jeep), Arming::OwnNone);
        assert_eq!(db.arming("vz_veh_truck_m151", jeep), Arming::VariantsDiffer);
    }

    /// A tank or an APC keeps its guns under a texture's label though one
    /// variant of its model has no armament, since that variant has the
    /// seat they are fired from; a jeep whose soft-top has no such seat is
    /// given none. Synthetic templates.
    #[test]
    fn one_variant_without_weapons_disarms_no_tank() {
        use crate::weapons::{Armament, Mount};
        let (driver, gunner) = (name_hash("seat_driver"), name_hash("seat_gunner"));
        let seat = |name| crate::seats::Seat {
            name,
            hardpoint: None,
            driver: name == driver,
            gunner: name == gunner,
            hijackable: false,
            player_use: true,
            toss_speed: -1.0,
            min_ditch_speed: 0.0,
            die_action: Default::default(),
            rows: Vec::new(),
            links: Vec::new(),
            turret: None,
            flags: Default::default(),
            camera: None,
        };
        // (model, armed variant's firing seats, the bare variant's seats)
        let cases: [(u32, &[u32], &[u32], bool); 4] = [
            (1, &[driver, gunner], &[driver], true),
            (2, &[gunner], &[driver, gunner], true),
            (3, &[gunner], &[driver], false),
            // Weapons no seat fires say nothing of a mixed model.
            (4, &[], &[driver], false),
        ];
        let mut db = Templates::default();
        for (model, fires, bare, _) in cases {
            for (n, name, seats) in [
                (0, "Bare", bare),
                (1, "Gun", [&[driver][..], fires].concat().as_slice()),
            ] {
                let id = 0x8000_0000 + model * 2 + n;
                let name = format!("M{model} ({name})");
                let info = TemplateInfo {
                    model: Some(model),
                    vehicle: Some(VehicleKind::Car),
                    engine: None,
                    person: false,
                    human: false,
                };
                db.by_name.insert(name.to_ascii_lowercase(), info);
                db.names.insert(id, name);
                let seats = crate::seats::VehicleSeats {
                    seats: seats.iter().map(|&s| seat(s)).collect(),
                    ..Default::default()
                };
                db.vehicle_seats.insert(id, seats.into());
                if n == 1 {
                    let arm = Armament {
                        mounts: vec![Mount {
                            link: 1,
                            weapon: 2,
                            hardpoint: 3,
                        }],
                        couplings: Vec::new(),
                        seats: fires.iter().map(|&s| (s, vec![1])).collect(),
                    };
                    db.arms.armaments.insert(id, arm);
                }
            }
        }
        for (model, _, _, kept) in cases {
            let gun = db.armament_for(&format!("M{model} (Gun)"), model);
            assert!(gun.is_some());
            let found = db.armament_for("vz_veh_texture", model);
            assert_eq!(found, gun.filter(|_| kept), "{model}");
            // The variant itself, asked for by name, has its own: none.
            let bare = db.armament_for(&format!("M{model} (Bare)"), model);
            assert_eq!(bare, None, "{model}");
        }
    }

    #[test]
    fn distance_to_a_cell_square() {
        let c = Vec3::new(0.0, 5.0, 0.0);
        assert_eq!(square_distance(c, 0.0, 0.0), 0.0);
        assert_eq!(square_distance(c, 199.0, -150.0), 0.0);
        assert_eq!(square_distance(c, 300.0, 0.0), 100.0);
        assert!((square_distance(c, 230.0, 240.0) - 50.0).abs() < 1e-4);
    }

    #[test]
    fn triangles_wound_against_the_rest_are_turned_round() {
        let mut mesh = TerrainMesh::empty(Vec3::ZERO);
        for (x, z) in [(0.0f32, 0.0f32), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
            for f in [x, 0.0, z, 0.0, 1.0, 0.0, 0.0, 0.0] {
                mesh.vertices.extend(f.to_le_bytes());
            }
            mesh.vertices.extend([255, 0, 0, 0]);
            mesh.vertices.extend([0u8; 16]);
        }
        // Two triangles one way round, the third the other.
        let buckets = HashMap::from([(0, vec![0, 1, 2, 0, 2, 3, 0, 3, 2])]);
        mesh.finish(buckets);
        assert_eq!(mesh.flipped, 1);
        assert_eq!(mesh.indices, vec![0, 1, 2, 0, 2, 3, 0, 2, 3]);
    }

    // A cell collides by its own PHY2 mesh where it has one, not its drawn
    // ground: here the PHY2 stands 0.12 m over the drawn ground (as cell
    // B57346DA's does under OilCon020's El Grande, Xenia sub2), and each of
    // its triangles takes its nearest ground triangle's material (INVENTED:
    // the PHY2 triangles carry none).
    #[test]
    fn a_cell_collides_by_its_own_phy2_mesh() {
        let mut mesh = TerrainMesh::empty(Vec3::ZERO);
        mesh.surfaces.push(TerrainSurface::Ground {
            colour_map: None,
            detail_map: None,
            layers: Vec::new(),
        });
        for (x, z) in [(0.0f32, 0.0f32), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)] {
            for f in [x, 2.0, z, 0.0, 1.0, 0.0, 0.0, 0.0] {
                mesh.vertices.extend(f.to_le_bytes());
            }
            mesh.vertices.extend([255, 0, 0, 0]);
            mesh.vertices.extend([0u8; 16]);
        }
        mesh.indices.extend([0, 1, 2, 0, 2, 3]);
        mesh.ranges = vec![(0, 6, 0)];
        let dirt = m2_assets::name_hash("TERRAIN_DIRT");
        mesh.made_of = vec![dirt];
        mesh.build_collision();
        let shape = m2_assets::physics::Shape {
            radius: 0.0,
            geometry: m2_assets::physics::Geometry::Mesh {
                vertices: vec![
                    [0.0, 2.12, 0.0],
                    [4.0, 2.12, 0.0],
                    [4.0, 2.12, 4.0],
                    [0.0, 2.12, 4.0],
                ],
                triangles: vec![[0, 2, 1], [0, 3, 2]],
                flags: vec![10, 10],
            },
            part: 0,
            record: [0; 26],
        };
        let phy = m2_assets::physics::Physics {
            version: 0,
            model: 0,
            unk_0x14: [0; 3],
            parts: Vec::new(),
            bodies: Vec::new(),
            shapes: vec![shape],
            constraints: Vec::new(),
        };
        let collision = mesh.collision_of(&phy).expect("a PHY2 mesh");
        assert!(
            collision.surfaces.iter().all(|&(_, m)| m == dirt),
            "{:?}",
            collision.surfaces
        );
        // No body: no material of its own.
        assert_eq!(collision.material, None);
        // Its fixed body's friction (record +0x3C, 1.0 on the cells), no
        // bounce: as the 360's body builder gives a TerrainObject's.
        let body = m2_assets::physics::Body {
            inertia: [0.0; 9],
            centre_of_mass: [0.0; 3],
            mass: 0.0,
            unk: [0.0, 1.0, 0.0, 0.8],
            unk_words: [0; 8],
        };
        let bodied = m2_assets::physics::Physics {
            bodies: vec![body],
            ..phy.clone()
        };
        let material = mesh
            .collision_of(&bodied)
            .and_then(|c| c.material)
            .expect("a material");
        assert_eq!(material.friction, 1.0);
        assert_eq!(material.restitution, 0.0);
        let mut physics = crate::Physics::new();
        physics.add_static(
            crate::physics::StaticKey::Cell(1),
            &collision,
            Vec3::ZERO,
            Quat::IDENTITY,
        );
        physics.step(1.0 / 60.0);
        let from = Vec3::new(2.0, 5.0, 1.5);
        let (d, _) = physics.cast_ray(from, Vec3::NEG_Y, 10.0).expect("ground");
        assert!((from.y - d - 2.12).abs() < 1e-3, "ground at {}", from.y - d);
        // Two neighbouring cells' PHY2 meshes, quantised to +-199.99998 m,
        // meet without a seam: a ray straight down on their boundary hits.
        let edge = |x0: f32, x1: f32| m2_assets::physics::Shape {
            geometry: m2_assets::physics::Geometry::Mesh {
                vertices: vec![
                    [x0, 0.0, -5.0],
                    [x1, 0.0, -5.0],
                    [x1, 0.0, 5.0],
                    [x0, 0.0, 5.0],
                ],
                triangles: vec![[0, 2, 1], [0, 3, 2]],
                flags: vec![10, 10],
            },
            ..phy.shapes[0].clone()
        };
        let mut seam = crate::Physics::new();
        for (k, (x0, x1, at)) in [(-10.0, 199.99998, 0.0), (-199.99998, 10.0, 400.0)]
            .into_iter()
            .enumerate()
        {
            let one = m2_assets::physics::Physics {
                shapes: vec![edge(x0, x1)],
                ..phy.clone()
            };
            let c = mesh.collision_of(&one).expect("mesh");
            seam.add_static(
                crate::physics::StaticKey::Cell(k as u32),
                &c,
                Vec3::new(at, 0.0, 0.0),
                Quat::IDENTITY,
            );
        }
        seam.step(1.0 / 60.0);
        let hit = seam.cast_ray(Vec3::new(200.0, 5.0, 0.0), Vec3::NEG_Y, 10.0);
        assert!(hit.is_some(), "a ray on the cells' boundary fell through");
        // Without a mesh shape, none (the drawn ground stays).
        let empty = m2_assets::physics::Physics {
            shapes: Vec::new(),
            ..phy
        };
        assert!(mesh.collision_of(&empty).is_none());
    }

    #[test]
    fn skirts_hang_below_open_edges_only() {
        // A 1 m quad of two triangles sharing the edge 0-2 (four open
        // edges), its corner at (x0, z0) in cell space.
        let quad = |x0: f32, z0: f32| {
            let mut mesh = TerrainMesh::empty(Vec3::ZERO);
            mesh.surfaces.push(TerrainSurface::Ground {
                colour_map: None,
                detail_map: None,
                layers: Vec::new(),
            });
            add_quad(&mut mesh, x0, z0, 2.0);
            mesh
        };
        fn add_quad(mesh: &mut TerrainMesh, x0: f32, z0: f32, y: f32) {
            let base = mesh.vertex_count();
            for (x, z) in [(0.0f32, 0.0f32), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
                for f in [x0 + x, y, z0 + z, 0.0, 1.0, 0.0, 0.0, 0.0] {
                    mesh.vertices.extend(f.to_le_bytes());
                }
                mesh.vertices.extend([255, 0, 0, 0]);
                mesh.vertices.extend([0u8; 16]);
            }
            mesh.indices.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
            mesh.ranges = vec![(0, mesh.indices.len() as u32, 0)];
            mesh.bounds = (
                mesh.bounds.0.min(Vec3::new(x0, y, z0)),
                mesh.bounds.1.max(Vec3::new(x0 + 1.0, y, z0 + 1.0)),
            );
        }
        let mut mesh = quad(0.0, 0.0);
        mesh.add_skirts(4.0);
        assert_eq!(mesh.vertex_count(), 8);
        assert_eq!(mesh.indices.len(), 6 + 4 * 12);
        assert_eq!(mesh.ranges, vec![(0, 6 + 4 * 12, 0)]);
        assert_eq!(mesh.bounds.0.y, -2.0);
        assert!(mesh.indices.iter().all(|&i| i < 8));
        // The ground's collision is made of what its range's material is.
        mesh.made_of = vec![m2_assets::name_hash("TERRAIN_DIRT")];
        mesh.build_collision();
        let collision = mesh.collision.as_ref().unwrap();
        assert_eq!(
            &collision.surfaces[..],
            &[(0, m2_assets::name_hash("TERRAIN_DIRT"))]
        );
    }

    #[test]
    fn member_names_stem_to_their_model() {
        assert_eq!(
            member_stem("_commercial_bld_corner8x16a 26"),
            "commercial_bld_corner8x16a"
        );
        assert_eq!(
            member_stem("_commercial_bld_segment8x16a 0x001384eb"),
            "commercial_bld_segment8x16a"
        );
        assert_eq!(member_stem("plain"), "plain");
        assert_eq!(member_stem("_"), "");
        assert_eq!(member_stem("AMX30 (Full)"), "AMX30 (Full)");
        assert_eq!(
            member_stem("M151 Softtop (VZ) 0x0012abcd"),
            "M151 Softtop (VZ)"
        );
    }

    #[test]
    fn nearest_cells_first() {
        let mut w = WorldIndex::default();
        w.cells.insert(1, Vec3::new(0.0, 10.0, 0.0));
        w.cells.insert(2, Vec3::new(400.0, 20.0, 0.0));
        w.cells.insert(3, Vec3::new(2000.0, 30.0, 0.0));
        let near: Vec<u32> = w
            .cells_near(250.0, 0.0, 500.0)
            .iter()
            .map(|c| c.0)
            .collect();
        assert_eq!(near, [2, 1]);
        assert_eq!(w.rough_height(1990.0, 0.0), 30.0);
    }
}

/// How far from a road's line trees are cleared (metres). Invented: the
/// road records hold no width; the PC footage shows the mission's dirt
/// roads clear (round DX found decoded trees up to 3.2 m from the
/// line of the road to the tank drop).
const ROAD_CLEAR: f32 = 3.5;

/// The island's road lines on the ground plane, binned for nearness
/// tests.
#[derive(Default)]
struct RoadLines {
    /// Segments (x0, z0, x1, z1) by bin.
    bins: HashMap<(i32, i32), Vec<[f32; 4]>>,
}

/// Side of a [`RoadLines`] bin (metres).
const ROAD_BIN: f32 = 32.0;

impl WorldIndex {
    /// Each road's path, placed by its entity's transform, with its
    /// layer and how wide its template's name says it is.
    fn add_roads<R: Read + Seek>(
        &mut self,
        source: &mut AssetSource<R>,
        roads: &[PlacedRoad],
        templates: &Templates,
    ) {
        let mut paths: HashMap<u32, Vec<Vec3>> = HashMap::new();
        // Each kind's half-widths, a road each, by its box.
        let mut spreads: HashMap<u32, Vec<f32>> = HashMap::new();
        let mut placed: Vec<(&PlacedRoad, Vec<Vec3>)> = Vec::new();
        for road in roads {
            let points = paths.entry(road.path).or_insert_with(|| {
                source
                    .asset(road.path, PATH_TYPE)
                    .ok()
                    .and_then(|data| Path::parse(&data).ok())
                    .map(|p| p.points.into_iter().map(Vec3::from).collect())
                    .unwrap_or_default()
            });
            if points.len() < 2 {
                continue;
            }
            if let Some(spread) = road.bounds.and_then(|b| box_spread(points, b)) {
                spreads.entry(road.kind).or_default().push(spread);
            }
            placed.push((road, points.clone()));
        }
        let half: HashMap<u32, f32> = spreads
            .into_iter()
            .filter_map(|(kind, mut s)| {
                s.sort_by(f32::total_cmp);
                Some((kind, *s.get(s.len() / 2)?))
            })
            .collect();
        let kinds = &templates.population.road_kinds;
        for (road, points) in placed {
            let template = templates.by_id(road.template).map_or("", |(n, _)| n);
            let kind = kinds.get(&road.kind);
            self.roads.push(Road {
                entity: road.entity,
                layer: road.layer,
                points: points.iter().map(|&p| road.at + road.turn * p).collect(),
                width: half
                    .get(&road.kind)
                    .filter(|&&h| h > 0.0)
                    .map_or_else(|| road_width(template), |h| 2.0 * h),
                kind: road.kind,
                lanes: kind
                    .and_then(|k| k.lanes)
                    .map(|l| road_lanes(l, road.direction)),
                named_road: kind.is_some_and(|k| k.lanes.is_none()),
                ends: road.ends,
            });
        }
    }

    /// A layer's `RoadIntersection`s: each names up to six roads (its
    /// first six fields) and where each meets it (six offsets from its
    /// place, at 28). Read off the install (free roam round F3): the
    /// roads' paths end at these ports.
    fn add_junctions(&mut self, layer: &Layer<'_>) {
        let placements = layer.placements();
        if let Some(c) = layer.component("IntersectionToIntersection") {
            for (entity, rec) in c.records().unwrap_or_default() {
                let (Some(p), Some(a), Some(b)) =
                    (placements.get(&entity), rec.get(0..4), rec.get(4..8))
                else {
                    continue;
                };
                let word = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                self.junction_links.push(JunctionLink {
                    entity,
                    at: Vec3::from(p.position),
                    to: [word(a), word(b)],
                });
            }
        }
        let Some(c) = layer.component("RoadIntersection") else {
            return;
        };
        for (entity, rec) in c.records().unwrap_or_default() {
            let Some(p) = placements.get(&entity) else {
                continue;
            };
            let (at, q) = (Vec3::from(p.position), rotation(p.rotation));
            let word = |o: usize| {
                rec.get(o..o + 4)
                    .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            };
            let float = |o: usize| word(o).map(f32::from_bits).filter(|f| f.is_finite());
            let ports: Vec<(u32, Vec3)> = (0..6)
                .filter_map(|i| {
                    let road = word(i * 4).filter(|&r| r != 0)?;
                    let o = JUNCTION_PORTS + i * 12;
                    let off = Vec3::new(float(o)?, float(o + 4)?, float(o + 8)?);
                    Some((road, at + q * off))
                })
                .collect();
            if !ports.is_empty() {
                self.junctions.push(Junction {
                    entity,
                    position: at,
                    ports,
                });
            }
        }
    }
}

impl WorldIndex {
    /// A passer-by who comes out on road `road` (an index into
    /// [`WorldIndex::roads`]) `along` metres from its start, on its outer
    /// walkway on side `side` (1 or -1), as spawn entity `entity`: a
    /// spawner of the people list of the zone of `zones` that rules there,
    /// walking to and fro along a stretch of the walkway, standing while
    /// that zone's layer is in. `zones` are those whose layer is in: the
    /// 360 looks through one list for people and vehicles alike, which a
    /// zone joins as its object is made (0x823FF9B0) and leaves as it goes
    /// (0x823FFA18); inferred: a layer's objects are there only while it is
    /// in. None where the road has no walkway or no zone there sends
    /// people. From the 360 code: the placer puts people on a lane of the road's walkway kind (0x8226A438)
    /// and takes their template from the list of the zone at the spot
    /// (0x8226C618 through 0x82233A30 and 0x82249B90).
    pub fn walker_at(
        &self,
        zones: &[&crate::population::DensityZone],
        road: usize,
        along: f32,
        side: f32,
        entity: u32,
    ) -> Option<SpawnPoint> {
        let road = self.roads.get(road)?;
        let &out = road.walk_offsets().last()?;
        let length = path_length(&road.points);
        let (mid, _) = point_along(&road.points, along.clamp(0.0, length));
        let zone = crate::population::zone_at(zones.iter().copied(), mid.x, mid.z)
            .filter(|z| z.people > 0 && z.people_list != 0)?;
        let templates = &self.template_db;
        let list: Vec<(String, u32, f32)> = templates
            .list_of(zone.people_list)
            .into_iter()
            .filter_map(|(name, w)| {
                let info = templates.get(&name)?;
                let model = info.model.filter(|_| info.human)?;
                Some((name, model, w))
            })
            .collect();
        if list.is_empty() {
            return None;
        }
        let from = (along - WALKER_STRETCH / 2.0).clamp(0.0, (length - WALKER_STRETCH).max(0.0));
        let at = |t: f32| {
            let (at, dir) = point_along(&road.points, t.min(length));
            at + Vec3::new(dir.z, 0.0, -dir.x) * out * side
        };
        // It comes out where it was placed, then walks its stretch.
        let mut route = vec![at(along)];
        route.extend((0..=6).map(|i| at(from + WALKER_STRETCH * i as f32 / 6.0)));
        let distance = templates
            .list_distance(&list)
            .unwrap_or(crate::population::HIBERNATION_DEFAULT);
        Some(SpawnPoint {
            entity,
            name: format!("walker of {}", zone.name),
            template: None,
            position: route[0],
            rotation: Quat::IDENTITY,
            route,
            layer: Some(zone.layer),
            static_layer: zone.static_layer,
            model: None,
            list,
            ai: None,
            gun: None,
            launcher: None,
            cycle: None,
            path_count: 0,
            rules: None,
            distance,
            owner_distance: distance,
        })
    }
}
/// How long a path is along the ground, metres.
pub fn path_length(points: &[Vec3]) -> f32 {
    points.windows(2).map(|w| w[0].distance(w[1])).sum()
}

/// The point `s` metres along a path and the way it runs there (level,
/// unit length); past either end, the end.
pub fn point_along(points: &[Vec3], s: f32) -> (Vec3, Vec3) {
    let mut left = s.max(0.0);
    for w in points.windows(2) {
        let d = w[0].distance(w[1]);
        let dir = Vec3::new(w[1].x - w[0].x, 0.0, w[1].z - w[0].z).normalize_or(Vec3::Z);
        if left <= d || d == 0.0 && left == 0.0 {
            let t = if d > 0.0 { left / d } else { 0.0 };
            return (w[0].lerp(w[1], t), dir);
        }
        left -= d;
    }
    match points {
        [.., a, b] => (
            *b,
            Vec3::new(b.x - a.x, 0.0, b.z - a.z).normalize_or(Vec3::Z),
        ),
        [a] => (*a, Vec3::Z),
        [] => (Vec3::ZERO, Vec3::Z),
    }
}

/// Where a `RoadIntersection` record's six port offsets start.
const JUNCTION_PORTS: usize = 28;

/// A `Road` record's kind (its template's name hash, without the
/// underscore) and its box's two corners ([`Road`]).
const ROAD_KIND: usize = 4;
const ROAD_BOX: usize = 16;

/// A road as its layer places it.
struct PlacedRoad {
    entity: u32,
    layer: u32,
    /// Its entity's template (the placement's parent).
    template: u32,
    at: Vec3,
    turn: Quat,
    /// Its path asset.
    path: u32,
    kind: u32,
    /// Its record's junctions, first point's and last's.
    ends: [u32; 2],
    /// Its record's box, in the entity's space.
    bounds: Option<(Vec3, Vec3)>,
    /// Its own `LaneDirection`, else its template's.
    direction: Option<u32>,
}

/// A placed road's `LaneDirection`: its own record in its layer (`own`),
/// else its template's.
fn road_direction(
    entity: u32,
    template: u32,
    own: &HashMap<u32, u32>,
    templates: &HashMap<u32, u32>,
) -> Option<u32> {
    own.get(&entity).or(templates.get(&template)).copied()
}

/// Its kind's lanes with the placed road's direction, else the kind's.
fn road_lanes(
    kind: crate::population::RoadLanes,
    direction: Option<u32>,
) -> crate::population::RoadLanes {
    crate::population::RoadLanes {
        direction: direction.or(kind.direction),
        ..kind
    }
}

/// How far a road's box reaches past its path's own, the most of its
/// four sides (x and z): its half-width where the path runs along an
/// axis.
fn box_spread(points: &[Vec3], (lo, hi): (Vec3, Vec3)) -> Option<f32> {
    let first = *points.first()?;
    let (a, b) = points
        .iter()
        .fold((first, first), |(a, b), &p| (a.min(p), b.max(p)));
    let spread = (a.x - lo.x).max(hi.x - b.x).max(a.z - lo.z).max(hi.z - b.z);
    (spread.is_finite() && spread >= 0.0).then_some(spread)
}

/// How wide a road is, metres, by its template's name: the number after
/// "road" (`_commercial_road10t`, `_outskirt_road5`, `A8 15m Road`);
/// 8 where the name has none. Inferred from the names: only for a road
/// whose kind's boxes say nothing ([`Road`]).
pub fn road_width(template: &str) -> f32 {
    let lower = template.to_ascii_lowercase();
    let after = lower.find("road").map(|i| &lower[i + 4..]);
    let before = lower.find("m road").map(|i| {
        let head = &lower[..i];
        let start = head
            .rfind(|c: char| !c.is_ascii_digit())
            .map_or(0, |j| j + 1);
        &head[start..]
    });
    let digits = |s: &str| -> Option<f32> {
        let n: String = s.chars().take_while(char::is_ascii_digit).collect();
        n.parse().ok().filter(|&w: &f32| (3.0..=40.0).contains(&w))
    };
    after
        .and_then(digits)
        .or_else(|| before.and_then(digits))
        .unwrap_or(8.0)
}

impl RoadLines {
    fn bin(x: f32, z: f32) -> (i32, i32) {
        ((x / ROAD_BIN).floor() as i32, (z / ROAD_BIN).floor() as i32)
    }

    /// Files segment `s` in every bin its box, widened by the clearance,
    /// touches.
    fn add(&mut self, s: [f32; 4]) {
        let pad = ROAD_CLEAR;
        let lo = Self::bin(s[0].min(s[2]) - pad, s[1].min(s[3]) - pad);
        let hi = Self::bin(s[0].max(s[2]) + pad, s[1].max(s[3]) + pad);
        // A runaway segment would fill the map; real ones are short.
        if (hi.0 - lo.0 + 1) * (hi.1 - lo.1 + 1) > 4096 {
            return;
        }
        for bx in lo.0..=hi.0 {
            for bz in lo.1..=hi.1 {
                self.bins.entry((bx, bz)).or_default().push(s);
            }
        }
    }

    /// Whether ground point (`x`, `z`) lies within `d` of a road's line.
    fn near(&self, x: f32, z: f32, d: f32) -> bool {
        let Some(segments) = self.bins.get(&Self::bin(x, z)) else {
            return false;
        };
        segments.iter().any(|s| {
            let (ax, az, bx, bz) = (s[0], s[1], s[2], s[3]);
            let (dx, dz) = (bx - ax, bz - az);
            let len = dx * dx + dz * dz;
            let t = if len > 0.0 {
                (((x - ax) * dx + (z - az) * dz) / len).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (px, pz) = (ax + t * dx - x, az + t * dz - z);
            px * px + pz * pz < d * d
        })
    }
}

#[cfg(test)]
mod road_tests {
    use super::*;

    #[test]
    fn a_roads_width_is_in_its_templates_name() {
        assert_eq!(road_width("_commercial_road10t"), 10.0);
        assert_eq!(road_width("_outskirt_road5"), 5.0);
        assert_eq!(road_width("_commercial_road20Clean"), 20.0);
        assert_eq!(road_width("A8 15m Road"), 15.0);
        assert_eq!(road_width("Road"), 8.0);
        assert_eq!(road_width(""), 8.0);
    }

    // A placed road's own `LaneDirection` goes before its template's, and
    // that before its kind's.
    #[test]
    fn a_roads_own_direction_goes_before_its_templates() {
        let own = HashMap::from([(1, 1)]);
        let templates = HashMap::from([(7, 0)]);
        assert_eq!(road_direction(1, 7, &own, &templates), Some(1));
        assert_eq!(road_direction(2, 7, &own, &templates), Some(0));
        assert_eq!(road_direction(2, 8, &own, &templates), None);
        let kind = crate::population::RoadLanes {
            strips: [(0, 8.0), (1, 4.0), (3, 4.0), (3, 5.0)],
            direction: Some(0),
        };
        assert_eq!(road_lanes(kind, Some(1)).one_way(), Some(false));
        assert_eq!(road_lanes(kind, None).one_way(), Some(true));
    }

    #[test]
    fn a_roads_box_spreads_past_its_path_by_its_half_width() {
        // A `commercial_road10` off the install: its path runs 78.42 m up
        // z, about a metre off the axis; its box reaches 13 m past it.
        let path = [
            Vec3::new(-1.16, -0.11, 0.0),
            Vec3::new(0.3, 0.0, 40.0),
            Vec3::new(1.15, 0.0, 78.42),
        ];
        let b = (Vec3::new(-14.16, -0.11, 0.0), Vec3::new(14.15, 0.17, 78.42));
        let s = box_spread(&path, b).unwrap();
        assert!((s - 13.0).abs() < 1e-3, "{s}");
        assert_eq!(box_spread(&[], b), None);
    }

    #[test]
    fn only_roads_with_a_lane_of_traffic_are_driven() {
        use crate::population::RoadLanes;
        let mut r = Road {
            entity: 1,
            layer: 0,
            points: vec![Vec3::ZERO, Vec3::Z * 50.0],
            width: 26.0,
            kind: 0,
            lanes: Some(RoadLanes {
                strips: [(3, 5.0), (0, 8.0), (1, 4.0), (3, 5.0)],
                direction: None,
            }),
            named_road: false,
            ends: [0, 0],
        };
        assert!(r.drivable());
        let one = |v: Vec<f32>, want: f32| v.len() == 1 && (v[0] - want).abs() < 1e-4;
        // Its lane 8 m wide from the line, in metres (0x8223E508); its
        // walkway a share of the half-width.
        assert!(one(r.lane_offsets(), 4.0));
        assert!(one(r.walk_offsets(), 13.0 * 10.0 / 12.0));
        // One way: its lane on its line, 8 m wide.
        let one_way = |direction| {
            Some(RoadLanes {
                strips: [(0, 8.0), (1, 4.0), (3, 4.0), (3, 5.0)],
                direction,
            })
        };
        r.lanes = one_way(Some(0));
        assert_eq!(r.one_way(), Some(true));
        assert_eq!(r.lane_offsets(), vec![0.0]);
        assert_eq!(r.lane_strips(), vec![(-4.0, 4.0)]);
        r.lanes = one_way(Some(1));
        assert_eq!(r.one_way(), Some(false));
        r.lanes = one_way(None);
        assert_eq!(r.one_way(), None);
        // With a second lane of traffic it is still entered one way only
        // (0x8223DC58), but its traffic is not of the one-way class
        // (0x8223E9D8).
        r.lanes = Some(RoadLanes {
            strips: [(0, 8.0), (0, 8.0), (1, 4.0), (3, 5.0)],
            direction: Some(1),
        });
        assert_eq!((r.entered(), r.one_way()), (Some(false), None));
        assert_eq!(r.lane_numbers(), [0, 1]);
        // A direction says nothing of a road with its lane elsewhere.
        r.lanes = Some(RoadLanes {
            strips: [(3, 5.0), (0, 8.0), (1, 4.0), (3, 5.0)],
            direction: Some(0),
        });
        assert_eq!((r.entered(), r.one_way()), (None, None));
        assert_eq!(r.lane_numbers(), [1]);
        // A curb: no strips.
        r.lanes = Some(RoadLanes {
            strips: [(3, 5.0); 4],
            direction: None,
        });
        assert!(!r.drivable());
        assert!(r.walk_offsets().is_empty());
        // No `LaneData`: driven if its template is named a road.
        r.lanes = None;
        assert!(!r.drivable());
        r.named_road = true;
        assert!(r.drivable());
        assert_eq!(r.lane_offsets(), vec![6.5]);
    }

    #[test]
    fn points_along_a_path() {
        let p = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 10.0),
            Vec3::new(10.0, 0.0, 10.0),
        ];
        assert_eq!(path_length(&p), 20.0);
        assert_eq!(point_along(&p, 5.0), (Vec3::new(0.0, 0.0, 5.0), Vec3::Z));
        assert_eq!(point_along(&p, 15.0), (Vec3::new(5.0, 0.0, 10.0), Vec3::X));
        assert_eq!(point_along(&p, 99.0), (Vec3::new(10.0, 0.0, 10.0), Vec3::X));
        assert!(is_walker(WALKER_BASE + 7) && !is_walker(0x0012_3456));
    }

    #[test]
    fn finds_points_near_a_road() {
        let mut roads = RoadLines::default();
        roads.add([0.0, 0.0, 100.0, 0.0]);
        assert!(roads.near(50.0, 3.0, ROAD_CLEAR));
        assert!(roads.near(-2.0, 0.0, ROAD_CLEAR));
        assert!(!roads.near(50.0, 5.0, ROAD_CLEAR));
        assert!(!roads.near(110.0, 0.0, ROAD_CLEAR));
    }
}

#[cfg(test)]
mod vehicle_patrol_tests {
    use super::*;
    use m2_assets::layer::Component;

    /// A component's table of `count` records, `data`.
    fn component<'a>(name: &'a str, count: u32, data: &'a [u8]) -> Component<'a> {
        Component {
            name,
            hash: m2_assets::name_hash(name),
            version: 1,
            count,
            flags: 0,
            record_size: 0,
            fields: Vec::new(),
            data,
            grouped: false,
        }
    }

    // A made-up layer, as a contract's trucks would be placed: a truck, a
    // boat and a soldier, each with an `AiPatrol` naming the same path
    // entity, and a truck without one. The truck's order is kept with its
    // path in the world; the boat's stays the traffic's and the soldier's
    // his spawn's.
    #[test]
    fn a_placed_trucks_own_patrol_is_its_order() {
        const TRUCK: u32 = 0x100;
        const BOAT: u32 = 0x101;
        const SOLDIER: u32 = 0x102;
        const PARKED: u32 = 0x103;
        const PATH: u32 = 0x200;
        let ids = |n: u32| TEMPLATE_BIT | n;
        let mut transforms = Vec::new();
        for (id, x, parent) in [
            (TRUCK, 5.0f32, ids(1)),
            (BOAT, 6.0, ids(2)),
            (SOLDIER, 7.0, ids(3)),
            (PARKED, 8.0, ids(1)),
            (PATH, 100.0, 0),
        ] {
            transforms.extend(id.to_le_bytes());
            for v in [x, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0] {
                transforms.extend(v.to_le_bytes());
            }
            transforms.extend(parent.to_le_bytes());
            transforms.extend(0u16.to_le_bytes());
        }
        let mut patrols = Vec::new();
        for id in [TRUCK, BOAT, SOLDIER] {
            for w in [id, 0, 0, PATH, 0.3f32.to_bits(), 0, 0] {
                patrols.extend(w.to_le_bytes());
            }
        }
        let path: Vec<u8> = [PATH, 0xabc].iter().flat_map(|w| w.to_le_bytes()).collect();
        let layer = Layer {
            header: [0; 2],
            enums: &[],
            components: vec![
                component("Transform", 5, &transforms),
                component("AiPatrol", 3, &patrols),
                component("Path", 1, &path),
            ],
            flgt: 0,
            flags: &[],
            uniq: &[],
        };
        let mut templates = Templates::default();
        for (n, name, vehicle) in [
            (1, "A Truck", Some(VehicleKind::Car)),
            (2, "A Boat", Some(VehicleKind::Boat)),
            (3, "A Soldier", None),
        ] {
            templates.names.insert(ids(n), name.to_owned());
            templates.infos.insert(
                ids(n),
                TemplateInfo {
                    model: None,
                    vehicle,
                    engine: None,
                    person: vehicle.is_none(),
                    human: vehicle.is_none(),
                },
            );
        }
        let mut world = WorldIndex::default();
        let mut routes = Routes::default();
        world.add_people(&layer, 1, &mut routes, false, &templates);
        world.add_vehicle_patrols(&layer, &templates);
        assert_eq!(world.vehicle_patrols.keys().collect::<Vec<_>>(), [&TRUCK]);
        let order = &world.vehicle_patrols[&TRUCK];
        assert_eq!((order.path, order.haste), (PATH, 0.3));
        let route = routes.route(TRUCK, &mut |asset| {
            assert_eq!(asset, 0xabc);
            vec![Vec3::ZERO, Vec3::new(0.0, 0.0, 50.0)]
        });
        assert_eq!(
            route,
            Some(vec![
                Vec3::new(100.0, 0.0, 0.0),
                Vec3::new(100.0, 0.0, 50.0)
            ])
        );
        assert_eq!(routes.route(PARKED, &mut |_| Vec::new()), None);
    }
}

#[cfg(test)]
mod link_tests {
    use super::*;

    #[test]
    fn what_stands_on_another_falls_with_it() {
        // The dock (1) names its lamp (2) with direction 1; the lamp names
        // the dock with 2: either way, the lamp goes when the dock does.
        assert_eq!(falls(1, 2, 1), vec![(1, 2)]);
        assert_eq!(falls(2, 1, 2), vec![(1, 2)]);
        // The villa gate's leaves (3) name its arch (4) with 2.
        assert_eq!(falls(3, 4, 2), vec![(4, 3)]);
        // A pipe and its support go together.
        assert_eq!(falls(5, 6, 3), vec![(5, 6), (6, 5)]);
        assert!(falls(5, 6, 0).is_empty());
    }
}

#[cfg(test)]
mod tree_tests {
    use super::*;

    #[test]
    fn a_tree_is_an_instance_of_its_species_template() {
        let placed = |entity, template| ObjectPlacement {
            entity,
            model: 1,
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            named: true,
            fade: None,
            template,
        };
        let index = WorldIndex {
            objects: vec![
                // Species 1's third tree, as an index built before trees
                // carried their template had it; then as it does.
                placed(TREE_ENTITIES | 1 << 16 | 2, 0),
                placed(TREE_ENTITIES | 1 << 16 | 2, 0x8000_89be),
                // A layer's entity.
                placed(0x0012_3456, 0x8000_4ce8),
                placed(0x0012_3457, 0),
            ],
            tree_templates: vec![0x8000_4ce8, 0x8000_89be],
            ..WorldIndex::default()
        };
        assert_eq!(index.object_template(0), 0x8000_89be);
        assert_eq!(index.object_template(1), 0x8000_89be);
        assert_eq!(index.object_template(2), 0x8000_4ce8);
        assert_eq!(index.object_template(3), 0);
        assert_eq!(index.object_template(9), 0);
    }
}
