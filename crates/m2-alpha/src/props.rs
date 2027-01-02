//! Models the state layers place while they are in: a mission's gates,
//! barricades and crates ([`WorldIndex::state_objects`]). They stand once
//! the scripts load their layer (or the start-up did), go when it
//! unloads, and break when the scripts' object dies: drawn as their wreck
//! when the model has one, else gone, and no longer in the way; one that
//! breaks apart ([`Breakup`], a gate) throws its pieces, which lie where
//! they land. Those whose model comes loose ([`Loose`]) are knocked loose
//! by vehicles and blasts, and vehicles break them as their template says
//! ([`crate::destruct`]), as the island's are.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::BufReader;
use std::panic::AssertUnwindSafe;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use m2_assets::model::ModelInfo;
use m2_engine::close_foliage::{self, Close};
use m2_engine::coarse_log::{self, Coarse};
use m2_engine::disposer::{Admit, Pool, pool_for};
use m2_engine::durability::BlastPush;
use m2_engine::gate::Gate;
use m2_engine::memory::{Held, Seen, map};
use m2_engine::model::MODEL_TEXTURE_WIDTH;
use m2_engine::stream::PROP_SIZES;
use m2_engine::world::ObjectPlacement;
use m2_engine::{
    AssetSource, Breakup, CollisionShape, CpuModel, DebrisId, Frustum, GpuModel, Install, Loose,
    MaterialCache, Physics, StaticKey, Templates, WorldIndex,
};
use m2_math::glam::{Mat4, Quat, Vec3};
use m2_render::{DrawQueue, RenderBackend};

/// What a prop riding a load bed weighs when neither its `PHY2` nor its
/// template says, kg (invented, as [`m2_engine::durability`]'s light
/// prop).
const CARGO_KG: f32 = 50.0;

/// A prop riding loose on a vehicle's load bed ([`Props::load`]).
#[derive(Clone, Copy, Debug)]
struct Riding {
    /// The vehicle, by its index among the scene's (which stays when it
    /// is placed afresh); `usize::MAX` once another vehicle has that slot
    /// ([`Props::forget_vehicle`]).
    vehicle: usize,
    /// Its body in the physics world.
    piece: DebrisId,
    /// Its model's collision box (model space), which it rides as.
    bounds: (Vec3, Vec3),
    /// Still on the bed, as last seen ([`Props::carry`]).
    aboard: bool,
    /// Where it was loaded, in the vehicle's frame (for
    /// [`Props::cargo_from_loaded`]).
    loaded: Option<Mat4>,
}

/// One shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Prop {
    pub model: u32,
    pub position: Vec3,
    pub rotation: Quat,
    /// Broken: drawn as its wreck, and nothing to bump into.
    pub wrecked: bool,
    /// The template its entity is an instance of (0 for none): vehicles
    /// break it as its `PhysicsPropertyCrashable` says, as they do the
    /// island's objects of it ([`crate::destruct`]).
    pub template: u32,
    /// Placed by its entity's name rather than a `ModelName`: on the
    /// island one whose model has no collision of its own is in nobody's
    /// way; here it is only logged ([`through_on_island`]).
    pub named: bool,
    /// Its template's collision preset ([`m2_engine::collision_layers::Preset`]).
    pub preset: m2_engine::collision_layers::Preset,
}

/// A prop a winch might take ([`Props::loads_near`]).
#[derive(Clone, Copy, Debug)]
pub struct LoadNear {
    pub entity: u32,
    pub body: DebrisId,
    pub model: u32,
    pub template: u32,
    /// Its model's space into its body's.
    pub from_model: Mat4,
}

/// A model's GPU copy and collision, once loaded, and how it breaks
/// apart.
#[derive(Debug)]
struct PropModel {
    gpu: GpuModel,
    collision: Option<CollisionShape>,
    /// What stands in the way once it is wrecked
    /// ([`CollisionShape::for_wreck`]).
    wreck: Option<Arc<CollisionShape>>,
    breakup: Option<Arc<Breakup>>,
    sent_off: Option<Arc<m2_engine::SentOff>>,
    /// For a merged batch (a `TINY` model), the entities it is made of: it
    /// isn't drawn while any of them is shown on its own.
    members: Vec<u32>,
    /// Its hinged leaves, a gate's ([`m2_engine::gate`]), and its
    /// collision with them swung open.
    gate: Option<GateModel>,
    /// Its wind parts, a tree's or a bush's ([`Wind`]).
    wind: Option<Wind>,
    /// Its node hierarchy, which a script's switched parts hide and turn
    /// ([`m2_engine::bone_spin`]).
    skeleton: Option<Arc<m2_engine::anim::Skeleton>>,
}

/// A model's wind parts ([`m2_engine::foliage_push`]): per node, what is
/// hidden at rest (the swaying set) and while pushed (the still set), and
/// its node hierarchy, which the swaying bones turn in
/// ([`m2_engine::wind_sway`]).
#[derive(Clone, Debug)]
struct Wind {
    rest: Vec<bool>,
    pushed: Vec<bool>,
    skeleton: Option<Arc<m2_engine::anim::Skeleton>>,
}

impl Wind {
    /// Model `parsed`'s, if it has both the still and the swaying node.
    fn of(parsed: &m2_assets::model::Model<'_>) -> Option<Self> {
        let names: Vec<u32> = parsed.nodes.iter().map(|n| n.name_hash).collect();
        let parents: Vec<Option<u16>> = parsed.nodes.iter().map(|n| n.parent).collect();
        Some(Self {
            rest: m2_engine::foliage_push::wind_hidden(&names, &parents, false)?,
            pushed: m2_engine::foliage_push::wind_hidden(&names, &parents, true)?,
            skeleton: Some(Arc::new(m2_engine::anim::Skeleton::from_nodes(
                &parsed.nodes,
            ))),
        })
    }

    fn hidden(&self, pushed: bool) -> &[bool] {
        if pushed { &self.pushed } else { &self.rest }
    }
}

/// A gate's leaves, and its collision with them open: the 360's leaves
/// are bodies of their own on their hinges, so where they stand they are
/// in the way ([`CollisionShape::for_model_posed`]).
#[derive(Debug)]
struct GateModel {
    gate: Gate,
    open: Option<CollisionShape>,
}

/// A gate the scripts opened or shut ([`Props::open_gate`]): which way it
/// is going and how far open it is (0 shut, 1 open).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Swing {
    open: bool,
    at: f32,
}

/// The state layers' models in play.
#[derive(Debug, Default)]
pub struct Props {
    shown: m2_render::fasthash::FastMap<u32, Prop>,
    /// By hash, once some shown prop wants it: `None` until it has loaded
    /// (and when it failed).
    models: m2_render::fasthash::FastMap<u32, Option<PropModel>>,
    /// Wanted, not yet asked of the loaders.
    waiting: HashSet<u32>,
    /// Asked of the loaders, not yet uploaded.
    asked: HashSet<u32>,
    /// Decoded, not yet uploaded.
    decoded: Vec<Load>,
    /// Started with the first model wanted.
    loaders: Option<Loaders>,
    /// Models that failed to load.
    failed: HashSet<u32>,
    /// How near the props wanting each model are, as last worked out.
    near: Option<Near>,
    /// Changes to those shown (put up, taken down, moved, gone).
    changes: u64,
    /// Those of [`changes`](Self::changes) that put props up or took
    /// them down (not the scripts' moves, which may come every tick).
    placed: u64,
    /// The nearness [`counts`](Self::counts) worked out of the waiting
    /// models, as of change [`placed`](Self::placed): taken again only
    /// when props are put up or taken down.
    fresh: std::cell::RefCell<Option<(u64, HashMap<u32, f32>)>>,
    /// How far from the focus models were last wanted (metres).
    reach: f32,
    /// Where the focus was when far models were last freed
    /// ([`free_far_models`](Self::free_far_models)).
    freed_at: Option<Vec3>,
    /// Each template's quality distances (its `HibernationControl`
    /// `Q2`/`Q1`/`Q0Distance`), by id; the defaults for the rest.
    pub quality: HashMap<u32, QualityDistances>,
    /// Each template's `OSMParameter` names, by id, and every template's
    /// name hash: the `CreateObject` keys an object resolves
    /// ([`m2_engine::part_runner::Runner::with_keys`]). Both empty: every
    /// key resolves.
    pub create_keys: HashMap<u32, Vec<(u32, u32)>>,
    pub template_hashes: std::sync::Arc<HashSet<u32>>,
    /// The `_DebrisPhysics` `Mass` of the templates that give one, by
    /// name hash: what a part sent off as each weighs.
    pub debris_masses: HashMap<u32, f32>,
    /// Set (`M2_WHOLE_PROP_MODELS`): every model is read whole, as before
    /// the quality bands, for A/B runs.
    pub whole_models: bool,
    /// Each shown prop's quality band, as last worked out.
    bands: HashMap<u32, u8>,
    /// The scripts' quality references (`Object.AddQualityRef`): the
    /// finest level each held object's model is held at
    /// ([`Self::set_quality_holds`]).
    holds: HashMap<u32, u8>,
    /// The level each loaded model was read at.
    levels: HashMap<u32, u8>,
    /// The level the props of each model ask for (the finest of theirs)
    /// and how near (squared) the nearest is, as of where the focus was
    /// and change [`placed`](Self::placed).
    wanted: Option<(Vec3, u64, Wanted)>,
    /// Loaded models asked of the loaders again at another level.
    releveling: HashSet<u32>,
    /// Those knocked loose: their pieces, in [`Loose`] order.
    knocked: HashMap<u32, Vec<DebrisId>>,
    /// The templates' collision presets, from the first put up.
    presets: Option<HashMap<u32, m2_engine::collision_layers::Preset>>,
    /// Those riding loose on a vehicle's load bed (PirCon002's rum jugs on
    /// its truck, OilCon020's guns on the El Grande): [`Props::load`].
    cargo: HashMap<u32, Riding>,
    /// Those broken apart: their pieces, in their [`Breakup`]'s order.
    broken: HashMap<u32, Vec<DebrisId>>,
    /// Those wrecked by a blast: their intact parts going down into the
    /// ground ([`SINK_ACCEL`]) as their wreck shows.
    sinking: HashMap<u32, Sinking>,
    /// Those whose walls went all under since
    /// [`take_collapsed`](Self::take_collapsed), of those heard coming
    /// down ([`heard_collapse`](Self::heard_collapse)): their collapse is
    /// over.
    collapsed: Vec<u32>,
    heard: HashSet<u32>,
    /// Knocked loose since [`take_knocked`](Self::take_knocked).
    fresh_knocks: Vec<u32>,
    /// Props that come loose whole are bodies of their own from the start
    /// (gap P7, [`as_bodies`](Self::as_bodies)), as the 360's props are;
    /// this keeps them fixed until knocked instead (the port's old way,
    /// for comparing).
    pub bodies_off: bool,
    /// Those that are: put up as sleeping bodies, not knocked by anything.
    as_body: std::collections::BTreeSet<u32>,
    /// Where each one's first body was as it was made: its authored place.
    /// Not the prop's, which follows the body ([`follow_body`](Self::follow_body)).
    body_starts: HashMap<u32, Vec3>,
    /// The material animations playing on them
    /// ([`play_material_animation`](Self::play_material_animation)).
    material_anims: HashMap<u32, m2_engine::material_anim::Playing>,
    /// The part machines of those destroyed, running on
    /// ([`destroy_parts`](Self::destroy_parts)).
    part_runners: HashMap<u32, m2_engine::part_runner::Runner>,
    /// Props whose parts take messages one at a time (a building's node
    /// destroyed by the scripts): their runners are kept for the parts'
    /// states, settled or not ([`send_part`](Self::send_part)).
    kept_runners: HashSet<u32>,
    /// The damage those parts' states sent the object's other parts since
    /// [`take_part_hurts`](Self::take_part_hurts): (entity, share of the
    /// part's most health, the part's node name hash).
    part_hurts: Vec<(u32, f32, u32)>,
    /// Their changes since last asked: (entity, change).
    part_changes: Vec<(u32, m2_engine::part_runner::Change)>,
    /// Those taken down since [`take_taken_down`](Self::take_taken_down).
    taken_down: HashSet<u32>,
    /// The step [`apply_states`](Self::apply_states) is on (one a call,
    /// a game step).
    steps: u32,
    /// Kept runners whose parts' states changed, to be applied the step
    /// after: (entity, the step it changed on). The 360 queues an
    /// object's change of state (0x83232DB0) and applies it a step on
    /// (0x8222D2F0): its shown nodes rebuilt from its parts' states
    /// (0x821C7648), its physics rebuilt for the parts shown
    /// (0x82182CE8), the state's commands run (0x82231520).
    due_states: Vec<(u32, u32)>,
    /// The states a message put parts in ([`send_part`](Self::send_part)),
    /// whose effects start as they are applied: (entity, part, state, step).
    due_fx: Vec<(u32, u32, u32, u32)>,
    /// Parts sent off as objects of their own, not yet made bodies:
    /// (entity, the part's node, the other node it is made at).
    due_sent: Vec<(u32, u16, Option<u16>, u32)>,
    /// The parts sent off small enough to be falling points (no
    /// collision; [`m2_engine::DEBRIS_BODY_MIN`]), by entity: (the part's
    /// node, its piece, where it is, its velocity).
    points: HashMap<u32, Vec<(u16, usize, Mat4, Vec3)>>,
    /// Blasts still pushing what comes within their reach ([`blast`]):
    /// (the push, its age in seconds, the steps it has seen).
    ///
    /// [`blast`]: Self::blast
    blasts: Vec<(BlastPush, f32, u32)>,
    /// How hard a blast pushes a part sent off as each template, by name
    /// hash (its `ExplosionFudge`).
    pub debris_fudges: HashMap<u32, f32>,
    /// Each template's `Crusher` `DamageModifier`, by id and by name hash
    /// ([`m2_engine::crush`]).
    pub crushers: (HashMap<u32, f32>, HashMap<u32, f32>),
    /// The template each part sent off goes as, by its body (name hash).
    sent_as: HashMap<DebrisId, u32>,
    /// The parts sent off and flying or lying, by entity: (the part's
    /// node, its piece in [`SentOff`] order, its body).
    sent: HashMap<u32, Vec<(u16, usize, DebrisId)>>,
    /// Applied since [`take_applied`](Self::take_applied).
    applied: Vec<Applied>,
    /// Node matrices of those that move on their own, by entity
    /// ([`crate::moving`]).
    poses: HashMap<u32, Vec<Mat4>>,
    /// Node matrices of the emplaced gun she mans, turned and tilted to
    /// where its turret has got ([`set_turned`](Self::set_turned)).
    turned: HashMap<u32, Vec<Mat4>>,
    /// The gates opened or shut, by entity, until shut again.
    swings: HashMap<u32, Swing>,
    /// Those only a support strike brings down (a mission's gates): no
    /// vehicle or common blast knocks them loose.
    pub sturdy: HashSet<u32>,
    /// What of those broken apart is drawn (the gate test's pictures).
    pub parts: Parts,
    /// One left undrawn (the gate test's picture of what else stands
    /// where a gate does).
    pub skip: Option<u32>,
    /// The layer that put each up, by entity (the gate test's lists).
    layers: HashMap<u32, Arc<str>>,
    /// How far any loaded model reaches from its origin, metres (its
    /// box's middle, and half its size beyond).
    widest: f32,
    /// Tests: how many props [`maybe_within`](Self::maybe_within) has let
    /// through to be looked up.
    #[cfg(test)]
    looked_up: std::cell::Cell<usize>,
    /// The templates whose objects are physics props (`_PropPhysics`), by
    /// id: those whose model has no body that moves come loose as one.
    pub physics_props: HashMap<u32, m2_engine::durability::PropPhysics>,
    /// Each template's `PhysicsPropertyGravityScaler`, by id: its bodies
    /// are pulled that many times the world's gravity
    /// ([`Physics::set_debris_gravity`]).
    pub gravity_scales: HashMap<u32, f32>,
    /// Those with wind parts a push source reaches now, showing their
    /// swaying set ([`Props::blow`]).
    pushed: HashSet<u32>,
    /// Each template's `BoneCtrlWind` record ([`m2_engine::wind_sway`]),
    /// by id.
    pub wind_records: HashMap<u32, Vec<(u32, f32)>>,
    /// The wind tracks bound to shown props, by entity, with the push
    /// they last summed (0..1): bound the first time a push reaches them
    /// (0x82414440 binds on its first update), dropped when they go.
    sways: HashMap<u32, (m2_engine::wind_sway::Sway, f32)>,
    /// Each alarm tower template's `VehiclePart`s and turning bones, by id.
    pub switch_parts: HashMap<u32, Vec<m2_engine::vehicle_parts::Part>>,
    pub switch_spins: HashMap<u32, Vec<m2_engine::bone_spin::SpinRecord>>,
    /// The parts the scripts switched on shown props, by entity
    /// ([`Props::switch_part`]).
    switched: HashMap<u32, m2_engine::bone_spin::Switched>,
    /// Those asked of props not shown yet (kind, on), the last of a kind.
    switch_asks: HashMap<u32, Vec<(u32, bool)>>,
    /// The world's foliage-push sources ([`m2_engine::foliage_push`]),
    /// and who holds them: people by index (her as `usize::MAX`) with
    /// their last place, helicopters by vehicle index.
    pub foliage: m2_engine::foliage_push::Pool,
    pub walker_pushes: HashMap<usize, (m2_engine::foliage_push::PersonPush, Vec3)>,
    pub rotor_pushes: HashMap<usize, m2_engine::foliage_push::HeliPush>,
    /// Blasts pushing plants for their life.
    pub blast_pushes: Vec<m2_engine::foliage_push::BlastSource>,
    /// Each template's fake-physics masses, by id
    /// ([`m2_engine::durability::FakeMass`]): a fake prop's bodies give way
    /// to real ones ([`Physics::set_debris_fake`]).
    pub fake_masses: HashMap<u32, m2_engine::durability::FakeMass>,
    /// Shown since their model came in, their collision (or body) not yet
    /// up: built in order within the rebuild's budget each update
    /// ([`BuildQueue`]).
    unwalled: BuildQueue,
    /// Put up by the scripts from a template with no physics component
    /// ([`m2_engine::durability::physical`]): drawn, but with no
    /// collision, as on the 360 (the paradrop plane, whose jumpers are
    /// made inside it: q618g, 7 of 16 stood on it at 123 m).
    bodiless: HashSet<u32>,
    /// Goods standing on a scripts' vehicle's load bed, not loaded yet
    /// ([`Props::hold_on_bed`]): no collision of their own until they are
    /// (Xenia p769a: OilCon020's crates had no body until their first
    /// physics, after the El Grande under them slept).
    held: HashSet<u32>,
    /// Those a vehicle broke some parts of, a part at a time (a hedge's
    /// sections, a gate's leaf): which parts, and the nodes that hides.
    parts_down: HashMap<u32, PartsDown>,
    /// What each piece of a prop weighs once it breaks apart, kg, by
    /// entity, where its template says ([`m2_engine::durability::piece_masses`]):
    /// its model's pieces otherwise weigh as stone of their size.
    piece_mass: HashMap<u32, f32>,
    /// How hard blasts push each prop, of their push, by entity, where its
    /// template says (`ExplosionFudge`).
    fudge: HashMap<u32, f32>,
    /// Wrecked since [`take_fallen`](Self::take_fallen): what falls with
    /// them is brought down too (`DestructionLink`).
    fallen: Vec<u32>,
    /// What blasts threw and placed objects that came loose, kept in
    /// check: past each of the 360's five pools' cap the lightest is
    /// taken away ([`m2_engine::disposer`]).
    disposer: m2_engine::disposer::Pools,
    /// Placed objects no pool took in as they were to come loose: they
    /// stay as they stand, for good (0x8220A928).
    refused: HashSet<u32>,
    /// The templates labelled `tree`, and those with the label that
    /// sends an object to the fourth pool
    /// ([`m2_engine::disposer::pool_for`]), by id.
    pub trees: HashSet<u32>,
    pub fourth_pool: HashSet<u32>,
    /// Each template's `HibernationControl` `Distance`, the templates
    /// whose objects hibernation deletes (and whether placed ones are
    /// kept: [`m2_engine::population::hibernation_deletes`]), by id; and
    /// the ids by name hash, for the templates broken-off pieces and
    /// parts sent off go as.
    pub hibernation: HashMap<u32, f32>,
    pub hibernation_deletes: HashMap<u32, bool>,
    pub template_ids: HashMap<u32, u32>,
    /// Seconds played ([`advance`](Self::advance)), and the eye's last
    /// place ([`update`](Self::update)): what the disposer weighs by.
    clock: f32,
    eye: Vec3,
    /// Taken away by the disposer since last asked.
    disposed: Vec<u32>,
    /// How many props blasts have thrown.
    thrown: usize,
    /// Vehicles (by index) and prop bodies in contact the step before
    /// ([`met_bodies`](Self::met_bodies)).
    bumping: HashSet<(usize, DebrisId)>,
    /// The island's placed objects blasts threw, held by the disposer
    /// too (keys with the top bit set: [`ISLAND`]): each one's first body
    /// and half its box, for how big it looks.
    island_thrown: HashMap<u32, (DebrisId, f32)>,
    /// The broken-off pieces the disposer holds ([`piece_key`]), each with
    /// half its box's diagonal; and how many it was ever asked to.
    held_pieces: HashMap<u32, (DebrisId, f32)>,
    asked_pieces: u32,
    /// The island's placed objects the disposer took away, for the world
    /// to remove ([`take_disposed_island`](Self::take_disposed_island)).
    disposed_island: Vec<usize>,
}

/// A prop's parts' states applied ([`Props::apply_states`]): which nodes
/// that showed and hid, by name hash, and the steps.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Applied {
    pub entity: u32,
    /// The step the states changed on (the message's), and the step they
    /// were applied on.
    pub sent: u32,
    pub landed: u32,
    /// Nodes shown that were hidden, and hidden that were shown.
    pub shown: Vec<u32>,
    pub hidden: Vec<u32>,
    /// How many of its parts are down now.
    pub down: usize,
}

/// A prop that is a body of its own near a blast ([`Props::bodies_near`]):
/// its entity, its template, its bodies and its box as it now stands.
pub type BodyNear = (u32, u32, Vec<DebrisId>, (Vec3, Vec3));

/// The disposer's keys for the island's placed objects: the object's index
/// with this bit set. A prop's entity may have it too (`0xA000D60D`): which
/// a key is goes by [`Props`]'s island entries, not by the bit (q744e: a
/// thrown prop was taken for an island object and dropped as gone).
pub const ISLAND: u32 = 0x8000_0000;

/// The key the disposer holds the `n`th broken-off piece by: the top two
/// bits set, over every entity's ([`Props::admit_pieces`]).
fn piece_key(n: u32) -> u32 {
    0xc000_0000 | n & 0x3fff_ffff
}

/// Which parts of a prop are broken ([`m2_engine::ModelParts`]), and the
/// nodes hidden for it.
#[derive(Clone, Debug, Default, PartialEq)]
struct PartsDown {
    wrecked: Vec<bool>,
    hidden: Vec<bool>,
}

/// What [`Props::draw`] draws of a model broken apart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Parts {
    /// The rest of it and its pieces.
    #[default]
    All,
    /// The rest of it alone.
    Rest,
    /// Its pieces alone.
    Pieces,
}

/// What brings a prop down ([`Props::wreck`], [`Props::wreck_crashed`]).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    /// A blast, if known: what breaks apart is pushed by it
    /// ([`BlastPush::throw`]), this many times as fast.
    Blast(Option<BlastPush>, f32),
    /// A vehicle running into it: what breaks apart goes on at this
    /// velocity (m/s), turning at this spin (radians a second).
    Crash(Vec3, Vec3),
}

/// How the props stand ([`Props::counts`]): how many are shown, and of
/// the models they use how many have loaded, are loading, wait (within
/// reach, and in all) and failed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PropCounts {
    pub shown: usize,
    pub loaded: usize,
    pub loading: usize,
    pub waiting_near: usize,
    pub waiting: usize,
    pub failed: usize,
}

impl std::fmt::Display for PropCounts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} shown; their models: {} loaded, {} loading, {} waiting within reach \
             ({} in all), {} failed",
            self.shown, self.loaded, self.loading, self.waiting_near, self.waiting, self.failed
        )
    }
}

/// For each model not yet loaded, how far (squared) the nearest shown prop
/// using it stood from `focus` ([`Props::nearness`]), as of change
/// `changes` to those shown.
#[derive(Debug)]
struct Near {
    focus: Vec3,
    changes: u64,
    /// [`Props::placed`] then.
    placed: u64,
    by_model: HashMap<u32, f32>,
}

/// How long uploading loaded models may take a frame (at least one is).
const UPLOAD_BUDGET: Duration = Duration::from_millis(4);

/// The rebuild's time each update ([`BuildQueue`]): from the 360 code, 0.01 s
/// (0x820B7AE0, read in 0x82152780).
const REBUILD_BUDGET: Duration = Duration::from_millis(10);

/// The objects waiting for their collision or body, as the 360's object
/// rebuild queue runs them (0x82152780, from the physics manager's update
/// 0x82152B68):
/// - in the order they were queued (first in, first built);
/// - before each build the time since the loop began, by the time base
///   (TBLr over 0x82E80668's rate), is checked against 0.01 s (0x820B7AE0),
///   and once over it the loop stops (so at least one builds each update);
/// - what is left stays queued, in order, for the next update.
///
/// The port measures with the wall clock ([`Instant`]). INFERRED: its build
/// costs differ from the 360's, so where a batch splits differs.
#[derive(Debug, Default)]
pub(crate) struct BuildQueue {
    order: std::collections::VecDeque<u32>,
    queued: HashSet<u32>,
}

impl BuildQueue {
    /// Queues `e` (once).
    pub(crate) fn insert(&mut self, e: u32) -> bool {
        let new = self.queued.insert(e);
        if new {
            self.order.push_back(e);
        }
        new
    }

    /// Whether `e` waits.
    pub(crate) fn contains(&self, e: &u32) -> bool {
        self.queued.contains(e)
    }

    /// The next to build, if `elapsed` since this update's loop began is
    /// not over `budget` (checked before each build, 0x82152780).
    pub(crate) fn next_within(&mut self, budget: Duration, elapsed: Duration) -> Option<u32> {
        if elapsed > budget {
            return None;
        }
        let e = self.order.pop_front()?;
        self.queued.remove(&e);
        Some(e)
    }
}

/// Threads decoding models.
const LOADERS: usize = 3;

/// How many models may be asked of the loaders and not yet uploaded:
/// few, so that whatever is nearest when one finishes goes next. A start-up
/// puts up thousands of props, and a mission's gate has to load while the
/// player walks up to it, not after all of them.
const IN_FLIGHT: usize = 8;

/// Which models are nearest is worked out again once the focus has moved
/// this far (metres), or those shown have changed.
const RENEAR: f32 = 50.0;

/// The level each model's props ask for is worked out again once the
/// focus has moved this far (metres), or props were put up or taken down.
/// **Invented**: the 360's grid job bands each object every pass.
const RELEVEL: f32 = 5.0;

use m2_engine::population::{QualityDistances, quality_band, quality_level};
use m2_engine::stream::MODEL_KEEP_MARGIN;

/// What a loading thread decoded: a model (and, for a merged batch, the
/// entities it is made of), or why not.
/// A prop model decoded off the main thread: its model, the members of a
/// merged batch, a gate's leaves, its wind parts and its nodes.
type DecodedModel = (
    CpuModel,
    Vec<u32>,
    Option<GateModel>,
    Option<Wind>,
    Arc<m2_engine::anim::Skeleton>,
);
type Decoded = Result<DecodedModel, String>;

/// By model: the level its props ask for, and how near (squared) the
/// nearest is.
type Wanted = HashMap<u32, (u8, f32)>;

/// A model decoded on a loading thread at a quality level.
type Load = (u32, u8, Decoded);

/// The loading threads: models are asked by hash and quality level and
/// come back decoded.
#[derive(Debug)]
struct Loaders {
    ask: Sender<(u32, u8)>,
    done: Receiver<Load>,
}

/// The quality band of a prop `to` away from the player (the 360 grid
/// job, [`quality_band`]), its model `bound` metres round and with its
/// template's distances `q`, from band `old`. Props never sleep in the
/// alpha, so it is always 1 or more.
fn prop_band(old: u8, to: Vec3, bound: f32, q: QualityDistances) -> u8 {
    let flat = to.with_y(0.0).length();
    quality_band(old.max(1), flat, to.length(), f32::INFINITY, bound, q).max(1)
}

/// How far round a model's bounds reach from their middle: half their
/// diagonal (**inferred**: the 360 reads the model record's +0x90).
fn bound_of((lo, hi): (Vec3, Vec3)) -> f32 {
    let r = (hi - lo).length() * 0.5;
    if r.is_finite() { r } else { 0.0 }
}

/// Whether `local` (in a box's model space) is at the top of box `lo`..`hi`,
/// over its footprint: `pad` metres of slack each way.
fn on_top_of(local: Vec3, lo: Vec3, hi: Vec3, pad: f32) -> bool {
    local.x >= lo.x - pad
        && local.x <= hi.x + pad
        && local.z >= lo.z - pad
        && local.z <= hi.z + pad
        && (local.y - hi.y).abs() <= pad
}

/// The random numbers (each 0..1) entity `entity`'s wind track draws its
/// seeds and clocks from. Invented: the 360 draws them from its shared
/// generator (0x8215E160), whose state depends on everything drawn
/// before; here each entity has a stream of its own, so a plant sways
/// the same way every time it is seen.
fn seeds(entity: u32) -> impl FnMut() -> f32 {
    let mut state = u64::from(entity).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 40) as f32 / (1u64 << 24) as f32
    }
}

impl Props {
    /// Each shown prop with wind parts takes the push at its model's
    /// bounds centre (its place plus the centre, unturned, as 0x82414440
    /// adds them) from `pool`: above 0 it shows its swaying set, at 0 its
    /// still set. Its wind track (its template's `BoneCtrlWind` bound to
    /// its model once a push first reaches it) keeps the push and gains
    /// `dt` on its clocks ([`m2_engine::wind_sway`]). Returns how many
    /// swapped.
    pub fn blow(&mut self, pool: &m2_engine::foliage_push::Pool, dt: f32) -> usize {
        let mut swapped = 0;
        let shown = &self.shown;
        self.sways.retain(|e, _| shown.contains_key(e));
        for (&e, p) in &self.shown {
            let Some(Some(m)) = self.models.get(&p.model) else {
                continue;
            };
            let Some(wind) = &m.wind else {
                continue;
            };
            let (lo, hi) = m.gpu.bounds;
            let strength = pool.strength_at(p.position + (lo + hi) * 0.5);
            if let Some(s) = self.sways.get_mut(&e) {
                s.0.clocks.step(dt);
                s.1 = strength;
            } else if strength > 0.0
                && let (Some(record), Some(skel)) =
                    (self.wind_records.get(&p.template), &wind.skeleton)
                && let Some(sway) =
                    m2_engine::wind_sway::Sway::bind(&skel.name_hashes, record, &mut seeds(e))
            {
                self.sways.insert(e, (sway, strength));
            }
            let mut part = m2_engine::foliage_push::WindPart {
                pushed: self.pushed.contains(&e),
            };
            if part.update(strength) {
                swapped += 1;
                if part.pushed {
                    self.pushed.insert(e);
                } else {
                    self.pushed.remove(&e);
                }
            }
        }
        swapped
    }

    /// `Vehicle.SetParts` on `entity`: its parts of `kind` go on or off
    /// ([`m2_engine::bone_spin`]), if its template is an alarm tower's.
    /// Asked before it is shown, it is done as it is.
    pub fn switch_part(&mut self, entity: u32, kind: u32, on: bool) {
        let Some(p) = self.shown.get(&entity) else {
            let asks = self.switch_asks.entry(entity).or_default();
            asks.retain(|a| a.0 != kind);
            asks.push((kind, on));
            return;
        };
        let Some(parts) = self.switch_parts.get(&p.template) else {
            return;
        };
        let spins = self.switch_spins.get(&p.template);
        self.switched
            .entry(entity)
            .or_insert_with(|| {
                m2_engine::bone_spin::Switched::new(spins.map_or(&[], Vec::as_slice))
            })
            .set(parts, kind, on);
    }

    /// Tests: the lamp nodes switched on `entity`.
    #[cfg(test)]
    pub(crate) fn lamps_for_test(&self, entity: u32) -> &[(u32, bool)] {
        self.switched.get(&entity).map_or(&[], |s| &s.lamps)
    }

    /// The switched parts `dt` seconds on: the bones turning turn.
    pub fn step_switched(&mut self, dt: f32) {
        let ready: Vec<u32> = (self.switch_asks.keys().copied())
            .filter(|e| self.shown.contains_key(e))
            .collect();
        for e in ready {
            for (kind, on) in self.switch_asks.remove(&e).unwrap_or_default() {
                self.switch_part(e, kind, on);
            }
        }
        for s in self.switched.values_mut() {
            s.step(dt);
        }
    }

    /// `entity`'s wind track, if bound, and the push it last summed.
    #[cfg(test)]
    fn sway(&self, entity: u32) -> Option<&(m2_engine::wind_sway::Sway, f32)> {
        self.sways.get(&entity)
    }

    /// What the props hold in memory, for the memory log
    /// ([`crate::mem_log`]). Count what stands in the physics first: the
    /// models' collision here is then only what no static uses.
    pub fn memory(&self, seen: &mut Seen) -> Vec<Held> {
        let (mut collision, mut broken, mut models, mut kept) = (0, 0, 0, 0);
        for m in self.models.values().flatten() {
            models += 1;
            kept += m.gpu.memory(seen);
            collision += m.collision.as_ref().map_or(0, |c| c.memory(seen));
            collision += m.wreck.as_ref().map_or(0, |c| c.memory(seen));
            let open = m.gate.as_ref().and_then(|g| g.open.as_ref());
            collision += open.map_or(0, |c| c.memory(seen));
            broken += m.breakup.as_ref().map_or(0, |b| b.pieces.memory(seen));
            broken += m.sent_off.as_ref().map_or(0, |s| s.memory(seen));
        }
        let waiting = self.decoded.iter().filter_map(|(_, _, d)| d.as_ref().ok());
        let waiting = waiting.map(|(m, ..)| m.bytes()).sum();
        vec![
            Held::new("models' collision not standing", models, collision),
            Held::new("models' pieces", models, broken),
            Held::new("read, not yet uploaded", self.decoded.len(), waiting),
            Held::new("models' nodes and parts", models, kept),
            Held::new("shown", self.shown.len(), map(&self.shown)),
        ]
    }

    /// The state layers' models on the GPU.
    pub fn gpu_models(&self) -> impl Iterator<Item = &GpuModel> {
        self.models.values().flatten().map(|m| &m.gpu)
    }

    /// How many of `entity`'s `parts` (those its template's objects are
    /// broken in, one at a time, by vehicles: a hedge's sections) stand:
    /// none once it is wrecked or gone.
    pub fn parts_standing(&self, entity: u32, parts: usize) -> usize {
        match self.shown.get(&entity) {
            Some(p) if !p.wrecked => {
                let down = self
                    .parts_down
                    .get(&entity)
                    .map_or(0, |d| d.wrecked.iter().filter(|&&w| w).count());
                parts.saturating_sub(down)
            }
            _ => 0,
        }
    }

    /// The parts of `entity` a vehicle breaks one at a time, if its model
    /// has them ([`m2_engine::ModelParts`]) and it stands.
    pub fn model_parts(&self, entity: u32) -> Option<&Arc<m2_engine::ModelParts>> {
        let p = self.shown.get(&entity).filter(|p| !p.wrecked)?;
        self.models.get(&p.model)?.as_ref()?.gpu.parts.as_ref()
    }

    /// `entity`'s model parts, wrecked or not.
    fn any_model_parts(&self, entity: u32) -> Option<&Arc<m2_engine::ModelParts>> {
        let p = self.shown.get(&entity)?;
        self.models.get(&p.model)?.as_ref()?.gpu.parts.as_ref()
    }

    /// Whether any of `entity`'s parts is broken, the rest standing.
    pub fn parts_broken(&self, entity: u32) -> bool {
        self.parts_down
            .get(&entity)
            .is_some_and(|d| d.wrecked.contains(&true))
    }

    /// Whether part `k` of `entity` is broken.
    pub fn part_down(&self, entity: u32, k: usize) -> bool {
        self.parts_down
            .get(&entity)
            .is_some_and(|d| d.wrecked.get(k).copied().unwrap_or(false))
    }

    /// Breaks part `k` of `entity` alone ([`m2_engine::ModelParts`]): it
    /// shows its own wreck (a hedge section's stumps; a gate leaf's
    /// nothing, its pieces not thrown) and its collision goes, the rest
    /// standing. Once every part with something of its own to show is
    /// broken, the whole is wrecked as a vehicle breaks it
    /// ([`wreck_crashed`](Self::wreck_crashed), with `push`). True if it
    /// broke anything.
    pub fn wreck_part(
        &mut self,
        physics: &mut Physics,
        entity: u32,
        k: usize,
        push: impl FnOnce(f32) -> (Vec3, Vec3),
    ) -> bool {
        let Some(parts) = self.model_parts(entity).cloned() else {
            return false;
        };
        if k >= parts.count() || self.part_down(entity, k) {
            return false;
        }
        let down = self.parts_down.entry(entity).or_default();
        down.wrecked.resize(parts.count(), false);
        down.wrecked[k] = true;
        let all = (0..parts.count()).all(|j| down.wrecked[j] || parts.part_box(j).is_none());
        if all {
            self.parts_down.remove(&entity);
            return self.wreck_crashed(physics, entity, push);
        }
        down.hidden = parts.hidden(&down.wrecked);
        let wrecked = down.wrecked.clone();
        self.changed();
        // Its collision without the broken parts' shapes (one cut from
        // its drawn triangles stays whole).
        if !parts.meshes.is_empty()
            && let Some(p) = self.shown.get(&entity)
        {
            physics.remove_static(StaticKey::Entity(entity));
            // The rest stands in the way, an island object put up to
            // break a part at a time too.
            if let Some(shape) = parts.collision(&wrecked) {
                physics.add_static(StaticKey::Entity(entity), &shape, p.position, p.rotation);
            }
        }
        true
    }

    /// `entity`, one of the island's objects put up to break a part at a
    /// time, stands in the way whole, its own copy taken off the island.
    pub fn stand_whole(&mut self, physics: &mut Physics, entity: u32) {
        let Some(parts) = self.model_parts(entity).cloned() else {
            return;
        };
        let wrecked = vec![false; parts.count()];
        let own = self.shown.get(&entity).and_then(|p| {
            let model = self.models.get(&p.model)?.as_ref()?;
            model.collision.clone()
        });
        if let (Some(p), Some(shape)) = (
            self.shown.get(&entity),
            own.or_else(|| parts.collision(&wrecked)),
        ) {
            physics.add_static(StaticKey::Entity(entity), &shape, p.position, p.rotation);
        }
        self.parts_down.insert(
            entity,
            PartsDown {
                hidden: parts.hidden(&wrecked),
                wrecked,
            },
        );
        self.changed();
    }

    /// Those wrecked since this was last asked (for what falls with them,
    /// `DestructionLink`).
    pub fn take_fallen(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.fallen)
    }

    /// The template of shown prop `entity`.
    pub fn template_of(&self, entity: u32) -> Option<u32> {
        self.shown.get(&entity).map(|p| p.template)
    }

    /// The model of shown prop `entity`, and where it stands.
    pub fn placed(&self, entity: u32) -> Option<(u32, Vec3)> {
        self.shown.get(&entity).map(|p| (p.model, p.position))
    }

    /// Sets the node matrices the props that move on their own are drawn
    /// with, by entity (those left out stand in their rest pose).
    pub fn set_poses(&mut self, poses: HashMap<u32, Vec<Mat4>>) {
        self.poses = poses;
    }

    /// Draws `entity` with the node matrices `nodes` (an emplaced gun's
    /// turret turned, [`m2_engine::vehicle::Aimer::pose`]), or in its rest
    /// pose again with `None`.
    pub fn set_turned(&mut self, entity: u32, nodes: Option<Vec<Mat4>>) {
        match nodes {
            Some(n) => {
                self.turned.insert(entity, n);
            }
            None => {
                self.turned.remove(&entity);
            }
        }
    }

    /// Puts up the models of those of `entities` the state layers place
    /// (others are ignored); their models load nearest first as
    /// [`Props::update`] goes. How many were new.
    pub fn show(
        &mut self,
        install: &Install,
        index: &WorldIndex,
        entities: impl IntoIterator<Item = u32>,
    ) -> usize {
        let mut added = 0;
        for e in entities {
            // What became of an emplaced gun that isn't put up plainly.
            if let Some(what) = index.emplaced_notes.get(&e) {
                eprintln!("emplaced gun {e:#x} {what}");
            }
            let Some(o) = index.state_objects.get(&e) else {
                continue;
            };
            // A ruin stands as its model's wreck from the start.
            if self.put_up(&index.template_db, o, index.ruined.contains(&e)) {
                added += 1;
            }
        }
        if !self.waiting.is_empty() && self.loaders.is_none() {
            self.loaders = Some(Loaders::start(install));
        }
        added
    }

    /// Puts up a prop the scripts make (`Pg.Spawn`), placed as `o` says,
    /// as a layer's would be ([`show`](Self::show)). False if it is up.
    /// One whose template has no physics component gets no collision
    /// ([`bodiless`](Self::bodiless)).
    pub fn show_spawned(&mut self, install: &Install, db: &Templates, o: &ObjectPlacement) -> bool {
        self.note_bodiless(db, o);
        let up = self.put_up(db, o, false);
        if !self.waiting.is_empty() && self.loaders.is_none() {
            self.loaders = Some(Loaders::start(install));
        }
        up
    }

    /// Notes `o`, which the scripts made, as [`bodiless`](Self::bodiless)
    /// if its template has no physics component.
    fn note_bodiless(&mut self, db: &Templates, o: &ObjectPlacement) {
        if !db.physical.contains(&o.template) {
            self.bodiless.insert(o.entity);
        }
    }

    /// Whether `e`, shown as `p`, has its collision up once its model is
    /// in: not adopted by the destruction, wrecked, bodiless, knocked
    /// loose or swinging open.
    fn walled(&self, e: u32, p: &Prop) -> bool {
        stands(e)
            && !p.wrecked
            && !self.bodiless.contains(&e)
            && !self.held.contains(&e)
            && !self.knocked.contains_key(&e)
            && !self.swings.contains_key(&e)
    }

    /// Puts what still stands of `e`, wrecked, in the way
    /// ([`CollisionShape::for_wreck`]): a blown-up villa front's floor and
    /// steps (#1531). One of the island's objects put up to come down too:
    /// its own collision is gone. Not one whose pieces went flying whole,
    /// nor one without a physics component.
    fn wall_wreck(&self, physics: &mut Physics, e: u32) {
        let Some(p) = self.shown.get(&e).filter(|p| p.wrecked) else {
            return;
        };
        if self.bodiless.contains(&e) || self.held.contains(&e) || self.knocked.contains_key(&e) {
            return;
        }
        let model = self.models.get(&p.model).and_then(Option::as_ref);
        if let Some(shape) = model.and_then(|m| m.wreck.as_deref()) {
            physics.add_static_as(
                StaticKey::Entity(e),
                shape,
                p.position,
                p.rotation,
                p.preset,
            );
        }
    }

    /// Puts up `o` (as its entity), its model asked for. False if it is up.
    fn put_up(&mut self, db: &Templates, o: &ObjectPlacement, wrecked: bool) -> bool {
        let e = o.entity;
        if self.shown.contains_key(&e) {
            return false;
        }
        self.shown.insert(
            e,
            Prop {
                model: o.model,
                position: o.position,
                rotation: o.rotation,
                wrecked,
                template: o.template,
                named: o.named,
                preset: db.presets.get(&o.template).copied().unwrap_or_default(),
            },
        );
        if self.presets.is_none() {
            self.presets = Some(db.presets.clone());
        }
        if let Some(&kg) = db.piece_masses.get(&o.template) {
            self.piece_mass.insert(e, kg);
        }
        if let Some(&k) = db.explosion_fudges.get(&o.template) {
            self.fudge.insert(e, k);
        }
        self.changed();
        match self.models.entry(o.model) {
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert(None);
                self.waiting.insert(o.model);
            }
            // Its model is in already: its collision goes up at the
            // next update (round 6b found barricades and crates put up
            // again by a later layer standing with none).
            std::collections::hash_map::Entry::Occupied(m) if m.get().is_some() => {
                self.unwalled.insert(e);
            }
            std::collections::hash_map::Entry::Occupied(_) => {}
        }
        true
    }

    /// Puts up one of the island's placed objects as a prop under `key`
    /// (not an entity of the state layers), to bring it down as they are
    /// brought down: its model loads as [`Props::update`] goes
    /// ([`get`](Self::get) says when). False if `key` is already shown.
    pub fn adopt(
        &mut self,
        install: &Install,
        key: u32,
        o: &m2_engine::world::ObjectPlacement,
    ) -> bool {
        if self.shown.contains_key(&key) {
            return false;
        }
        self.shown.insert(
            key,
            Prop {
                model: o.model,
                position: o.position,
                rotation: o.rotation,
                wrecked: false,
                template: o.template,
                named: o.named,
                preset: self
                    .presets
                    .as_ref()
                    .and_then(|p| p.get(&o.template).copied())
                    .unwrap_or_default(),
            },
        );
        self.changed();
        if let std::collections::hash_map::Entry::Vacant(slot) = self.models.entry(o.model) {
            slot.insert(None);
            self.waiting.insert(o.model);
        }
        if self.loaders.is_none() {
            self.loaders = Some(Loaders::start(install));
        }
        true
    }

    /// Notes that `layer` puts up `entities`.
    pub fn note_layer(&mut self, entities: impl IntoIterator<Item = u32>, layer: &str) {
        let layer: Arc<str> = layer.into();
        for e in entities {
            self.layers.insert(e, layer.clone());
        }
    }

    /// The layer that put `entity` up, if one was noted.
    pub fn layer(&self, entity: u32) -> Option<&str> {
        self.layers.get(&entity).map(|l| &**l)
    }

    /// Takes down those of `entities` that are shown (their loose pieces
    /// too), with the state machines of their parts and all those had under
    /// way: shown again, one stands as new. From the 360 code: an object
    /// placed has its part machines made for it (0x8222D850).
    pub fn hide(&mut self, physics: &mut Physics, entities: impl IntoIterator<Item = u32>) {
        for e in entities {
            self.as_body.remove(&e);
            if self.shown.remove(&e).is_some() {
                physics.remove_static(StaticKey::Entity(e));
                self.changed();
            }
            self.taken_down.insert(e);
            if self.part_runners.remove(&e).is_some() | self.kept_runners.remove(&e) {
                self.part_hurts.retain(|h| h.0 != e);
                self.part_changes.retain(|c| c.0 != e);
                self.due_states.retain(|d| d.0 != e);
                self.due_fx.retain(|d| d.0 != e);
                self.due_sent.retain(|d| d.0 != e);
            }
            self.parts_down.remove(&e);
            self.swings.remove(&e);
            self.switched.remove(&e);
            self.switch_asks.remove(&e);
            self.sinking.remove(&e);
            self.bodiless.remove(&e);
            let broken = self.broken.remove(&e).into_iter().flatten();
            let sent = self.sent.remove(&e).into_iter().flatten().map(|s| s.2);
            self.points.remove(&e);
            let broken = broken.chain(sent);
            let riding = self.cargo.remove(&e).map(|r| r.piece);
            for d in self
                .knocked
                .remove(&e)
                .into_iter()
                .flatten()
                .chain(broken)
                .chain(riding)
            {
                physics.remove_debris(d);
            }
        }
    }

    /// How `entity`'s model comes loose, if it does: whole, once it is a
    /// body of its own ([`as_body`](Self::as_bodies)).
    fn loose(&self, entity: u32) -> Option<&Loose> {
        let loose = self.model_loose(entity)?;
        match &loose.intact {
            Some(whole) if self.as_body.contains(&entity) => Some(whole),
            _ => Some(loose),
        }
    }

    fn model_loose(&self, entity: u32) -> Option<&Loose> {
        let p = self.shown.get(&entity)?;
        let m = self.models.get(&p.model)?.as_ref()?;
        m.collision.as_ref()?.loose.as_deref()
    }

    /// Puts up as bodies of their own, asleep where they stand, the props
    /// within `reach` of `at` that break apart but move whole first
    /// ([`Loose::intact`]): what a winch's magnet looks over. The 360 has
    /// every such prop so from the start; here the rest still stand fixed
    /// until they break. Not those in `but`, nor the
    /// [`sturdy`](Self::sturdy).
    pub fn free_whole(&mut self, physics: &mut Physics, at: Vec3, reach: f32, but: &[u32]) {
        let mut near: Vec<u32> = (self.shown.iter())
            .filter(|&(e, p)| {
                !p.wrecked
                    && stands(*e)
                    && !but.contains(e)
                    && !self.sturdy.contains(e)
                    && !self.knocked.contains_key(e)
                    && !self.broken.contains_key(e)
                    && !self.cargo.contains_key(e)
                    && !self.held.contains(e)
                    && self.model_loose(*e).is_some_and(|l| l.intact.is_some())
                    && physics.has_static(StaticKey::Entity(*e))
            })
            .filter_map(|(&e, _)| Some((e, self.world_box(e)?)))
            .filter(|(_, (lo, hi))| at.clamp(*lo, *hi).distance(at) <= reach)
            .map(|(e, _)| e)
            .collect();
        near.sort_unstable();
        for e in near {
            if self.admit_loose(physics, e) {
                physics.remove_static(StaticKey::Entity(e));
                // First, for its bodies to be those it has whole.
                self.as_body.insert(e);
                self.make_body(physics, e);
            }
        }
    }

    /// The mass to shift (kg) to knock `entity` loose; `None` unless it
    /// stands whole, its model comes loose, and it isn't
    /// [`sturdy`](Self::sturdy).
    pub fn loose_mass(&self, physics: &Physics, entity: u32) -> Option<f32> {
        if self.sturdy.contains(&entity) {
            return None;
        }
        self.any_loose_mass(physics, entity)
    }

    /// [`loose_mass`](Self::loose_mass), sturdy or not.
    fn any_loose_mass(&self, physics: &Physics, entity: u32) -> Option<f32> {
        let p = self.shown.get(&entity)?;
        if p.wrecked
            || self.knocked.contains_key(&entity)
            || !physics.has_static(StaticKey::Entity(entity))
        {
            return None;
        }
        self.loose(entity).map(|l| l.mass)
    }

    /// Knocks `entity` loose: its standing collision goes and its pieces
    /// fly off at `velocity` (m/s), turning at `spin` (radians a second
    /// about each axis). False unless it came loose; one that is
    /// [`sturdy`](Self::sturdy) only does with `strike` (a support strike).
    pub fn knock(
        &mut self,
        physics: &mut Physics,
        entity: u32,
        velocity: Vec3,
        spin: Vec3,
        strike: bool,
    ) -> bool {
        let mass = match strike {
            true => self.any_loose_mass(physics, entity),
            false => self.loose_mass(physics, entity),
        };
        mass.is_some()
            && self.admit_loose(physics, entity)
            && self.fling(physics, entity, velocity, spin)
    }

    /// Tests: [`show_loose_for_test`](Self::show_loose_for_test), then a
    /// sleeping body of its own from the start, as the build queue puts up
    /// one that comes loose whole.
    #[cfg(test)]
    pub(crate) fn show_body_for_test(&mut self, physics: &mut Physics, entity: u32, at: Vec3) {
        self.show_loose_for_test(physics, entity, at);
        physics.remove_static(StaticKey::Entity(entity));
        self.make_body(physics, entity);
    }

    /// Tests and `--starter-talk-check`: `entity` shown at `at`, its model
    /// loaded (an empty one).
    pub(crate) fn show_for_test(&mut self, entity: u32, at: Vec3) {
        let model = 0x7e57_0000 | entity;
        self.shown.insert(
            entity,
            Prop {
                model,
                position: at,
                rotation: Quat::IDENTITY,
                wrecked: false,
                template: 0,
                named: false,
                preset: Default::default(),
            },
        );
        self.models.insert(
            model,
            Some(PropModel {
                gpu: crate::npc::empty_model(),
                collision: None,
                wreck: None,
                breakup: None,
                sent_off: None,
                members: Vec::new(),
                gate: None,
                wind: None,
                skeleton: None,
            }),
        );
    }

    /// Tests: `entity` shown at `at` as one of `template`, its model's box
    /// `bounds` (model space).
    #[cfg(test)]
    pub(crate) fn show_box_for_test(
        &mut self,
        entity: u32,
        at: Vec3,
        template: u32,
        bounds: (Vec3, Vec3),
    ) {
        self.show_for_test(entity, at);
        let Some(p) = self.shown.get_mut(&entity) else {
            return;
        };
        p.template = template;
        if let Some(Some(m)) = self.models.get_mut(&p.model) {
            m.gpu.bounds = bounds;
        }
        self.note_reach(bounds);
    }

    /// Tests: `entity` shown at `at` as one of `template`, its model of
    /// `parts` with their state machines.
    #[cfg(test)]
    pub(crate) fn show_parts_for_test(
        &mut self,
        entity: u32,
        at: Vec3,
        template: u32,
        parts: m2_engine::ModelParts,
        states: (m2_assets::model::PartStates, Vec<u32>),
    ) {
        self.show_for_test(entity, at);
        let Some(p) = self.shown.get_mut(&entity) else {
            return;
        };
        p.template = template;
        if let Some(Some(m)) = self.models.get_mut(&p.model) {
            let boxes = (0..parts.count()).filter_map(|k| parts.part_box(k));
            m.gpu.bounds = boxes
                .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
                .unwrap_or_default();
            m.gpu.parts = Some(Arc::new(parts));
            m.gpu.part_states = Some(Arc::new(states));
            let bounds = m.gpu.bounds;
            self.note_reach(bounds);
        }
    }

    /// Tests: `entity` shown at `at` as one of `template`, whose model
    /// starts `effect` at its origin on entering `state`.
    #[cfg(test)]
    pub(crate) fn show_effect_for_test(
        &mut self,
        entity: u32,
        at: Vec3,
        template: u32,
        (state, effect): (u32, u32),
    ) {
        self.show_for_test(entity, at);
        let Some(p) = self.shown.get_mut(&entity) else {
            return;
        };
        p.template = template;
        if let Some(Some(m)) = self.models.get_mut(&p.model) {
            m.gpu.state_fx = vec![m2_engine::StateFx {
                part: 0,
                state,
                effect,
                at: Some(Vec3::ZERO),
            }]
            .into();
        }
    }

    /// Tests: `entity` shown at `at` as one of `template`, a box 1 m
    /// across that comes loose, with `hardpoint` (a node after its root).
    #[cfg(test)]
    pub(crate) fn show_mount_for_test(
        &mut self,
        physics: &mut Physics,
        entity: u32,
        at: Vec3,
        template: u32,
        hardpoint: (u32, Mat4),
    ) {
        self.show_loose_for_test(physics, entity, at);
        let p = self.shown.get_mut(&entity).unwrap();
        p.template = template;
        let Some(Some(m)) = self.models.get_mut(&p.model) else {
            unreachable!()
        };
        m.gpu.bounds = (Vec3::splat(-0.5), Vec3::splat(0.5));
        m.gpu.hardpoints = Arc::new(vec![(1, Mat4::IDENTITY), hardpoint]);
    }

    /// Tests: `entity` is one of `template`.
    #[cfg(test)]
    pub(crate) fn retemplate_for_test(&mut self, entity: u32, template: u32) {
        self.shown.get_mut(&entity).unwrap().template = template;
    }

    /// Tests: `entity` shown at `at` as one of `template`, its model
    /// breaking apart into one piece.
    #[cfg(test)]
    pub(crate) fn show_breaking_for_test(&mut self, entity: u32, at: Vec3, template: u32) {
        self.show_for_test(entity, at);
        let p = self.shown.get_mut(&entity).unwrap();
        p.template = template;
        let model = p.model;
        let Some(Some(m)) = self.models.get_mut(&model) else {
            unreachable!()
        };
        m.gpu = crate::npc::tests::model_hiding([vec![false, true], vec![true, true]]);
        let block = m2_engine::LoosePiece::block(Some(1), Vec3::Y, Vec3::splat(0.5), 100.0);
        let rest = vec![Mat4::IDENTITY; 2];
        let pieces = Loose::on_nodes(&[None, Some(0)], vec![block], true, rest).unwrap();
        m.breakup = Some(Arc::new(m2_engine::Breakup {
            pieces,
            points: Vec::new(),
        }));
    }

    /// Tests: what the model `entity` shows starts on its part states.
    #[cfg(test)]
    pub(crate) fn state_fx_for_test(&mut self, entity: u32, fx: Vec<m2_engine::StateFx>) {
        let p = &self.shown[&entity];
        if let Some(Some(m)) = self.models.get_mut(&p.model) {
            m.gpu.state_fx = Arc::new(fx);
        }
    }

    /// Tests: from here on a blast looks up every prop, as before #1759.
    #[cfg(test)]
    pub(crate) fn look_up_all_for_test(&mut self) {
        self.widest = f32::INFINITY;
    }

    /// Tests: how many props blasts have looked up.
    #[cfg(test)]
    pub(crate) fn looked_up_for_test(&self) -> usize {
        self.looked_up.get()
    }

    /// Tests: part change `change` of `entity`, as its machines tell it.
    #[cfg(test)]
    pub(crate) fn change_part_for_test(
        &mut self,
        entity: u32,
        change: m2_engine::part_runner::Change,
    ) {
        self.part_changes.push((entity, change));
    }

    /// Tests: `entity` taken down and put up again as it was placed, as
    /// its layer read afresh does ([`hide`](Self::hide),
    /// [`show`](Self::show)).
    #[cfg(test)]
    pub(crate) fn reload_for_test(&mut self, physics: &mut Physics, db: &Templates, entity: u32) {
        let p = &self.shown[&entity];
        let o = ObjectPlacement {
            entity,
            model: p.model,
            position: p.position,
            rotation: p.rotation,
            named: p.named,
            fade: None,
            template: p.template,
        };
        self.hide(physics, [entity]);
        assert!(self.put_up(db, &o, false));
    }

    /// Tests: `entity` shown at `at` as a box 1 m across of 100 kg that
    /// comes loose as one.
    #[cfg(test)]
    pub(crate) fn show_loose_for_test(&mut self, physics: &mut Physics, entity: u32, at: Vec3) {
        let half = Vec3::splat(0.5);
        let mut shape = CollisionShape::cuboid(half);
        let piece = m2_engine::LoosePiece::block(None, Vec3::ZERO, half, 100.0);
        shape.loose = Some(Arc::new(Loose::single(piece)));
        physics.add_static(StaticKey::Entity(entity), &shape, at, Quat::IDENTITY);
        self.show_for_test(entity, at);
        let model = self.shown[&entity].model;
        let Some(Some(m)) = self.models.get_mut(&model) else {
            unreachable!()
        };
        m.collision = Some(shape);
    }

    /// Holds `entity`, standing on a scripts' vehicle's load bed, without
    /// collision of its own until it is loaded ([`load`](Self::load)): the
    /// vehicle settles and sleeps under it rather than against it. From
    /// Xenia p769a: the El Grande slept at 265.6 s with its 20 crates
    /// standing in its bed, and they had no body until their first
    /// physics from 281.3 s. Whether a hibernating object has collision on
    /// the 360 is otherwise not traced. True if newly held.
    pub fn hold_on_bed(&mut self, physics: &mut Physics, entity: u32) -> bool {
        if self.cargo.contains_key(&entity) || !self.held.insert(entity) {
            return false;
        }
        physics.remove_static(StaticKey::Entity(entity));
        true
    }

    /// A body of its own from the start still where it was authored gives
    /// up its bodies, for [`hold_on_bed`](Self::hold_on_bed) to take it:
    /// one already moved keeps them. True if it gave them up.
    pub fn unbody_on_bed(&mut self, physics: &mut Physics, entity: u32) -> bool {
        let unmoved = self.as_body.contains(&entity)
            && (|| {
                let ids = self.knocked.get(&entity)?;
                let start = *self.body_starts.get(&entity)?;
                let now = physics.debris_place(*ids.first()?)?;
                Some(now.w_axis.truncate().distance(start) < 0.01)
            })() == Some(true);
        if unmoved {
            self.drop_bodies(physics, entity);
        }
        unmoved
    }

    /// Puts `entity` loose on the load bed of vehicle `index` (placed as
    /// `id`) where it stands, moving with it: a body of its own, its
    /// model's collision box, that lies on the bed's own shapes
    /// ([`Physics::add_bed`]) and slides, tips and falls off as the
    /// vehicle turns, brakes and hits (as the game's goods do: OilCon020's
    /// guns are lost off a driven pickup). Its standing collision goes.
    /// It starts at its authored place, asleep, as the 360's goods do
    /// (Xenia p769a), even where that is in the bed (the truck settled
    /// under its authored goods). False unless both are in play and it has
    /// a collision box.
    pub fn load(
        &mut self,
        physics: &mut Physics,
        entity: u32,
        (index, id): (usize, m2_engine::VehicleId),
    ) -> bool {
        // A body of its own from the start (the goods came in before the
        // vehicle): its bodies give way to its ride.
        if self.as_body.contains(&entity) {
            self.drop_bodies(physics, entity);
        }
        // Not before the rebuild has built it ([`BuildQueue`]): the 360's
        // goods are bodies only once their object is built (0x82182848).
        if self.unwalled.contains(&entity) {
            return false;
        }
        let Some(p) = self.shown.get(&entity) else {
            return false;
        };
        let Some(collision) = self
            .models
            .get(&p.model)
            .and_then(|m| m.as_ref())
            .and_then(|m| m.collision.as_ref())
        else {
            return false;
        };
        let bounds = collision.bounds();
        let (lo, hi) = bounds;
        if !(lo.cmple(hi).all() && (hi - lo).is_finite()) {
            return false;
        }
        // Its `PHY2` bodies' mass, else its template's.
        let kg = collision
            .loose
            .as_deref()
            .map(|l| l.mass)
            .or_else(|| self.physics_props.get(&p.template).map(|t| t.kg()))
            .unwrap_or(CARGO_KG);
        let half = ((hi - lo) * 0.5).max(Vec3::splat(0.05));
        let mut piece = m2_engine::LoosePiece::block(None, (lo + hi) * 0.5, half, kg);
        // It slides as its own `PHY2` body does (friction 0.3 on
        // OilCon020's guns and crates, models a250fa25 and 2a47d96b).
        if let Some(m) = collision.material {
            piece.material = m;
        }
        // At its authored place and turn, as the 360 adds it: Xenia p769a,
        // every one of OilCon020's 20 crates got its body exactly where it
        // was authored (to 1e-4 m, at rest), though the El Grande under
        // them had settled (-0.20, +0.18, +0.03) m from its own authored
        // place first. They lie in the bed's collision so, asleep, until
        // something awake touches them.
        let at = Mat4::from_rotation_translation(p.rotation, p.position);
        if let Some(place) = physics.vehicle_transform(id) {
            let (lo, _) = box_around(place.inverse() * at, bounds);
            eprintln!(
                "cargo: {entity:#x} loaded at its authored place, its bottom {:.2} m up the vehicle (asleep {})",
                lo.y,
                physics.vehicle_asleep(id)
            );
        }
        let template = p.template;
        self.held.remove(&entity);
        physics.remove_static(StaticKey::Entity(entity));
        // Asleep, at rest, until something awake touches it
        // ([`Physics::add_cargo`]).
        let piece = physics.add_cargo(&piece, at);
        if let Some(&g) = self.gravity_scales.get(&template) {
            physics.set_debris_gravity(piece, g);
        }
        // A fake physics prop riding as goods is as fake as one standing
        // (0x8218EFC8 runs for every object flagged fake, wherever it
        // stands): it slides at
        // [`m2_engine::physics::FAKE_PROP_FRICTION`], at its own mass
        // ([`Physics::set_cargo_fake`]).
        if self.fake_masses.get(&template).is_some_and(|f| f.fake) {
            physics.set_cargo_fake(piece);
        }
        if let Some((kg, felt, fake)) = physics.goods_weight(piece, id) {
            eprintln!(
                "cargo: {entity:#x} weighs {kg:.1} kg ({} prop), the vehicle feels {felt:.1} kg",
                if fake { "fake physics" } else { "real" }
            );
        }
        let loaded = physics
            .vehicle_transform(id)
            .map(|place| place.inverse() * at);
        self.cargo.insert(
            entity,
            Riding {
                vehicle: index,
                piece,
                bounds,
                aboard: true,
                loaded,
            },
        );
        true
    }

    /// Each prop loaded on vehicle `index` (placed as `id`): how far its
    /// place (its origin, what the 360's object record holds: Xenia
    /// settle3 measured that) now is from where it was loaded, in the
    /// vehicle's frame (metres), and whether it is still aboard.
    pub fn cargo_from_loaded(
        &self,
        physics: &Physics,
        index: usize,
        id: m2_engine::VehicleId,
    ) -> Vec<(u32, f32, bool)> {
        let Some(place) = physics.vehicle_transform(id) else {
            return Vec::new();
        };
        let inv = place.inverse();
        let mut out: Vec<(u32, f32, bool)> = self
            .cargo
            .iter()
            .filter(|(_, r)| r.vehicle == index)
            .filter_map(|(&e, r)| {
                let at = physics.debris_place(r.piece)?;
                let now = (inv * at).w_axis.truncate();
                let then = r.loaded?.w_axis.truncate();
                Some((e, now.distance(then), r.aboard))
            })
            .collect();
        out.sort_by_key(|c| c.0);
        out
    }

    /// How many goods ride vehicles. Log only.
    pub fn cargo_count(&self) -> usize {
        self.cargo.len()
    }

    /// Each of vehicle `index`'s goods (vehicle `id`): its offset from
    /// where it was loaded, in the vehicle's frame, and whether its body is
    /// asleep (`None` without one). By entity. Log only.
    pub fn cargo_states(
        &self,
        physics: &Physics,
        index: usize,
        id: m2_engine::VehicleId,
    ) -> Vec<(u32, Vec3, Option<bool>)> {
        let Some(place) = physics.vehicle_transform(id) else {
            return Vec::new();
        };
        let inv = place.inverse();
        let mut out: Vec<(u32, Vec3, Option<bool>)> = self
            .cargo
            .iter()
            .filter(|(_, r)| r.vehicle == index)
            .filter_map(|(&e, r)| {
                let at = physics.debris_place(r.piece)?;
                let now = (inv * at).w_axis.truncate();
                let then = r.loaded?.w_axis.truncate();
                Some((e, now - then, physics.debris_asleep(r.piece)))
            })
            .collect();
        out.sort_by_key(|c| c.0);
        out
    }

    /// Moves what is aboard vehicle `index` with it as it is put down
    /// elsewhere: from where it was, `from`, to `to` (the autoplay's hop,
    /// which lifts a stuck vehicle out; the goods go with it at rest).
    pub fn shift_cargo(&mut self, physics: &mut Physics, index: usize, from: Mat4, to: Mat4) {
        let moved = to * from.inverse();
        for r in self
            .cargo
            .values()
            .filter(|r| r.vehicle == index && r.aboard)
        {
            if let Some(at) = physics.debris_place(r.piece) {
                physics.move_debris(r.piece, moved * at);
            }
        }
    }

    /// Forgets the vehicle that was in slot `i` of the scene's: another has
    /// it now ([`crate::scene::Scene::reused_since`]). Goods it left keep
    /// their bodies where they lie, off any vehicle, as those fallen off
    /// do; its rotor pushes the plants no more.
    pub fn forget_vehicle(&mut self, i: usize) {
        for r in self.cargo.values_mut().filter(|r| r.vehicle == i) {
            (r.vehicle, r.aboard) = (usize::MAX, false);
        }
        self.bumping.retain(|b| b.0 != i);
        if let Some(id) = self.rotor_pushes.remove(&i).and_then(|p| p.id) {
            self.foliage.remove(id);
        }
    }

    /// Tests: `entity`, shown at `at`, rides on vehicle `vehicle` as a box
    /// 1 m across.
    #[cfg(test)]
    pub(crate) fn ride_for_test(
        &mut self,
        physics: &mut Physics,
        entity: u32,
        vehicle: usize,
        at: Vec3,
    ) {
        let half = Vec3::splat(0.5);
        let piece = m2_engine::LoosePiece::block(None, Vec3::ZERO, half, 50.0);
        self.show_for_test(entity, at);
        let riding = Riding {
            vehicle,
            piece: physics.add_cargo(&piece, Mat4::from_translation(at)),
            bounds: (-half, half),
            aboard: true,
            loaded: None,
        };
        self.cargo.insert(entity, riding);
    }

    /// Whether anything is still aboard vehicle `index`.
    pub fn carrying(&self, index: usize) -> bool {
        self.cargo.values().any(|r| r.vehicle == index && r.aboard)
    }

    /// What is loaded on vehicles: each prop, its vehicle's index, the
    /// middle of its collision box (world) and whether it is still aboard.
    /// Read from where its body is now, not where it was last shown: so
    /// right after the bodies are moved (`--cargo-check`'s rigid move to
    /// a clear straight), before the props follow ([`carry`](Self::carry)),
    /// it is where they went.
    pub fn cargo_riding_now(&self, physics: &Physics) -> Vec<(u32, usize, Vec3, bool)> {
        self.cargo
            .iter()
            .filter_map(|(&e, r)| {
                let at = physics.debris_place(r.piece)?;
                let (lo, hi) = r.bounds;
                Some((e, r.vehicle, at.transform_point3((lo + hi) * 0.5), r.aboard))
            })
            .collect()
    }

    /// The bodies of what rides aboard vehicle `vehicle` still.
    pub fn cargo_pieces(&self, vehicle: usize) -> Vec<DebrisId> {
        let mut out: Vec<(u32, DebrisId)> = self
            .cargo
            .iter()
            .filter(|(_, r)| r.vehicle == vehicle && r.aboard)
            .map(|(&e, r)| (e, r.piece))
            .collect();
        out.sort_by_key(|&(e, _)| e);
        out.into_iter().map(|(_, d)| d).collect()
    }

    /// Whether `entity` was loaded on a vehicle ([`load`](Self::load)),
    /// aboard still or fallen off.
    pub fn is_cargo(&self, entity: u32) -> bool {
        self.cargo.contains_key(&entity)
    }

    /// Moves what was loaded on vehicles to where its body is, and finds
    /// what has come off: `aboard(vehicle, centre)` says whether a point is
    /// still on that vehicle's bed. Returns those fallen off since the
    /// last call, with the vehicle and where they are.
    pub fn carry(
        &mut self,
        physics: &Physics,
        aboard: impl Fn(usize, Vec3) -> bool,
    ) -> Vec<(u32, usize, Vec3)> {
        let mut off = Vec::new();
        for (&e, r) in &mut self.cargo {
            let Some(at) = physics.debris_place(r.piece) else {
                continue;
            };
            let (_, rotation, position) = at.to_scale_rotation_translation();
            if let Some(p) = self.shown.get_mut(&e) {
                p.position = position;
                p.rotation = rotation;
            }
            let (lo, hi) = r.bounds;
            let centre = at.transform_point3((lo + hi) * 0.5);
            if r.aboard && !aboard(r.vehicle, centre) {
                r.aboard = false;
                off.push((e, r.vehicle, centre));
            }
        }
        if !self.cargo.is_empty() {
            self.changes += 1;
        }
        off
    }

    /// Where each prop loaded on a vehicle is, its heading, and the world
    /// box round its collision (what the scripts' area searches meet:
    /// `Pg.GetObjectsInArea`).
    pub fn cargo_places(&self) -> Vec<(u32, Vec3, f32, (Vec3, Vec3))> {
        self.cargo
            .iter()
            .filter_map(|(e, r)| {
                let p = self.shown.get(e)?;
                let f = p.rotation * Vec3::Z;
                let at = Mat4::from_rotation_translation(p.rotation, p.position);
                Some((*e, p.position, f.x.atan2(f.z), box_around(at, r.bounds)))
            })
            .collect()
    }

    /// Where each prop knocked loose whole (not broken into its pieces)
    /// has gone, and its heading: its first piece's place in the physics.
    /// The scripts hear it ([`m2_game::mission::Mission::place`]), so that
    /// a ball knocked into a goal's boundary is seen there (`Goal`).
    pub fn loose_places(&self, physics: &Physics) -> Vec<(u32, Vec3, f32)> {
        self.knocked
            .iter()
            .filter(|(e, _)| self.loose(**e).is_some_and(|l| !l.breaks))
            .filter_map(|(e, pieces)| {
                let at = physics.debris_place(*pieces.first()?)?;
                let f = at.transform_vector3(Vec3::Z);
                Some((*e, at.w_axis.truncate(), f.x.atan2(f.z)))
            })
            .collect()
    }

    /// Where the model of `entity`, a body of its own or knocked loose
    /// whole, has its origin now (`None`: it still stands).
    pub fn loose_origin(&self, physics: &Physics, entity: u32) -> Option<Vec3> {
        let body = *self.knocked.get(&entity)?.first()?;
        let from_model = self.loose(entity)?.pieces.first()?.from_model;
        Some((physics.debris_place(body)? * from_model).w_axis.truncate())
    }

    /// What a winch's magnet might take of the props, within `reach` of
    /// `at`: those lying loose as one body of their own (from the start,
    /// knocked, or loaded on a vehicle), not standing fixed or broken
    /// apart (a body with no mass is passed over, 0x82197710).
    pub fn loads_near(&self, physics: &Physics, at: Vec3, reach: f32) -> Vec<LoadNear> {
        let lying = (self.knocked.iter())
            .filter(|(e, _)| self.loose(**e).is_some_and(|l| !l.breaks))
            .filter_map(|(&e, ids)| Some((e, *ids.first()?)));
        let riding = self.cargo.iter().map(|(&e, r)| (e, r.piece));
        lying
            .chain(riding)
            .filter(|&(_, body)| physics.debris_within(body, at, reach))
            .filter_map(|(entity, body)| {
                let p = self.shown.get(&entity)?;
                Some(LoadNear {
                    entity,
                    body,
                    model: p.model,
                    template: p.template,
                    from_model: self.loose(entity)?.pieces.first()?.from_model,
                })
            })
            .collect()
    }

    /// Whether `entity` was knocked loose (`None` if not): broken into
    /// its pieces, its model's [`Loose::breaks`], or gone as one.
    pub fn knocked_loose(&self, entity: u32) -> Option<bool> {
        // A body of its own from the start was knocked by nothing.
        (!self.as_body.contains(&entity) && self.knocked.contains_key(&entity))
            .then(|| self.loose(entity).is_some_and(|l| l.breaks))
    }

    /// Those knocked loose since the last call.
    pub fn take_knocked(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.fresh_knocks)
    }

    /// Those standing whole with their models loaded that a vehicle may
    /// break, with any of their model within `reach` metres of `at` (as
    /// far as its box's middle less half its size): not the
    /// [`sturdy`](Self::sturdy) (a mission's gates fall to its scripts),
    /// nor the island's objects put up to come down.
    /// Every prop shown whose place is within `reach` of `at`, with
    /// words on why [`standing_near`](Self::standing_near) might pass it
    /// over (for the log).
    pub fn told_near(&self, at: Vec3, reach: f32) -> Vec<String> {
        self.shown
            .iter()
            .filter(|(_, p)| p.position.distance(at) <= reach)
            .map(|(&e, p)| {
                let model = match self.models.get(&p.model) {
                    Some(Some(m)) if !m.members.is_empty() => "a merged batch",
                    Some(Some(_)) => "loaded",
                    Some(None) => "not loaded",
                    None => "not asked for",
                };
                format!(
                    "{e:#x} model {:08x} at {:.2} ({model}{}{}{}{}{})",
                    p.model,
                    p.position,
                    if p.wrecked { ", wrecked" } else { "" },
                    if crate::destruct::adopted(e) {
                        ", adopted"
                    } else {
                        ""
                    },
                    if self.sturdy.contains(&e) {
                        ", sturdy"
                    } else {
                        ""
                    },
                    if self.knocked.contains_key(&e) {
                        ", knocked"
                    } else {
                        ""
                    },
                    if self.broken.contains_key(&e) {
                        ", broken"
                    } else {
                        ""
                    },
                )
            })
            .collect()
    }

    pub fn standing_near(&self, at: Vec3, reach: f32) -> Vec<u32> {
        // Asked every tick for every vehicle going: those too far for any
        // model to reach are passed over first, cheaply.
        let far = reach + self.widest;
        self.shown
            .iter()
            .filter(|&(_, p)| !p.wrecked && p.position.distance_squared(at) <= far * far)
            .filter_map(|(&e, p)| {
                let m = self.models.get(&p.model)?.as_ref()?;
                let (lo, hi) = m.gpu.bounds;
                let centre = p.position + p.rotation * ((lo + hi) * 0.5);
                let d = centre.distance(at) - (hi - lo).length() * 0.5;
                (d <= reach).then_some(e)
            })
            .filter(|e| {
                (!crate::destruct::adopted(*e) || self.parts_down.contains_key(e))
                    && !self.sturdy.contains(e)
                    && !self.knocked.contains_key(e)
                    && !self.broken.contains_key(e)
            })
            .collect()
    }

    /// Those shown that may have some of their model within `reach` metres
    /// of `at`: near enough, by their place alone, for the widest model
    /// loaded. A blast asks this of every prop up on the island, and few
    /// are near it; the rest are passed over before anything of theirs is
    /// looked up (#1759). The metre more is for rounding.
    fn maybe_within(&self, at: Vec3, reach: f32) -> impl Iterator<Item = (&u32, &Prop)> {
        let far = reach + self.widest + 1.0;
        let near = self
            .shown
            .iter()
            .filter(move |(_, p)| p.position.distance_squared(at) <= far * far);
        #[cfg(test)]
        let near = near.inspect(|_| self.looked_up.set(self.looked_up.get() + 1));
        near
    }

    /// Those standing whole with their models loaded that a blast at `at`
    /// reaching `reach` metres hits, the [`sturdy`](Self::sturdy) too, with
    /// how far each is from it ([`m2_engine::durability::blast_distance`]).
    pub fn reached(&self, at: Vec3, reach: f32) -> Vec<(u32, f32)> {
        self.maybe_within(at, reach)
            .filter(|&(e, p)| {
                !p.wrecked
                    && (!crate::destruct::adopted(*e) || self.parts_down.contains_key(e))
                    && !self.knocked.contains_key(e)
                    && !self.broken.contains_key(e)
            })
            .filter_map(|(&e, p)| {
                let (lo, hi) = self.models.get(&p.model)?.as_ref()?.gpu.bounds;
                let d = m2_engine::durability::blast_distance(at, p.position, p.rotation, lo, hi);
                (d <= reach).then_some((e, d))
            })
            .collect()
    }

    /// Those standing that come loose with any of their model within
    /// `reach` metres of `at` (as far as its box's middle less half its
    /// size), with how far; the [`sturdy`](Self::sturdy) too with
    /// `strike` (a support strike).
    pub fn loose_near(
        &self,
        physics: &Physics,
        at: Vec3,
        reach: f32,
        strike: bool,
    ) -> Vec<(u32, f32)> {
        self.maybe_within(at, reach)
            .filter(|&(&e, _)| match strike {
                true => self.any_loose_mass(physics, e).is_some(),
                false => self.loose_mass(physics, e).is_some(),
            })
            .filter_map(|(&e, p)| {
                let m = self.models.get(&p.model)?.as_ref()?;
                let (lo, hi) = m.gpu.bounds;
                let centre = p.position + p.rotation * ((lo + hi) * 0.5);
                let d = (centre.distance(at) - (hi - lo).length() * 0.5).max(0.0);
                (d <= reach).then_some((e, d))
            })
            .collect()
    }

    /// Breaks `entity` if it is shown and whole: its wreck if the model
    /// has one, else it goes. One that breaks apart throws its pieces
    /// as `blast` (what broke it) pushes them ([`BlastPush::throw`]), and
    /// a building whose collapse animation sinks its intact walls has
    /// them go down into the ground as its wreck shows (one found broken,
    /// as after loading a game, shows its wreck alone). True if it was
    /// one.
    pub fn wreck(&mut self, physics: &mut Physics, entity: u32, blast: Option<BlastPush>) -> bool {
        self.wreck_scaled(physics, entity, blast, 1.0)
    }

    /// [`wreck`](Self::wreck), what breaks apart thrown `scale` times as
    /// fast (the gate test's tries).
    pub fn wreck_scaled(
        &mut self,
        physics: &mut Physics,
        entity: u32,
        blast: Option<BlastPush>,
        scale: f32,
    ) -> bool {
        self.wreck_by(physics, entity, Hit::Blast(blast, scale))
    }

    /// [`wreck`](Self::wreck) by a vehicle running into it: nothing
    /// sinks, and what breaks apart is knocked on as the vehicle knocks
    /// loose what it hits, not thrown as from a blast. `push` gives the
    /// pieces' velocity (m/s) and spin (radians a second) for the mass
    /// (kg) they make up together.
    pub fn wreck_crashed(
        &mut self,
        physics: &mut Physics,
        entity: u32,
        push: impl FnOnce(f32) -> (Vec3, Vec3),
    ) -> bool {
        let mass = self
            .shown
            .get(&entity)
            .and_then(|p| self.models.get(&p.model)?.as_ref()?.breakup.as_deref())
            .map_or(0.0, |b| {
                weighed(b, self.piece_mass.get(&entity).copied())
                    .pieces
                    .mass
            });
        let (velocity, spin) = push(mass);
        self.wreck_by(physics, entity, Hit::Crash(velocity, spin))
    }

    fn wreck_by(&mut self, physics: &mut Physics, entity: u32, hit: Hit) -> bool {
        let broke = self.wreck_hit(physics, entity, hit);
        // What broke apart asked for its pieces ([`admit_pieces`](Self::admit_pieces)).
        if broke && matches!(hit, Hit::Blast(..)) {
            if self.broken.contains_key(&entity) {
                self.thrown += 1;
            } else {
                self.blast_thrown(physics, entity);
            }
        }
        broke
    }

    /// A blast threw `entity` (broke it apart, or knocked it loose): it
    /// goes to the disposer as the 360's blast puts every object it
    /// pushes there (0x82289F40 -> 0x82246A08, [`m2_engine::disposer`]).
    /// One the disposer takes away to make room is hidden, its pieces
    /// gone.
    pub fn blast_thrown(&mut self, physics: &mut Physics, entity: u32) {
        self.thrown += 1;
        let seen = self.seen(physics, entity).unwrap_or(0.0);
        self.dispose_for(physics, Pool::Light, entity, seen);
    }

    /// Placed `entity` is to come loose: it asks the disposer for a place
    /// (from the 360 code: 0x8220A9A8 -> 0x822099B8, the pool by
    /// [`pool_for`] from its labels and its loose mass in tonnes, which
    /// reading is inferred). False if refused: it is marked so and stays
    /// as it stands.
    fn admit_loose(&mut self, physics: &mut Physics, entity: u32) -> bool {
        if self.disposer.holds(entity) {
            return true;
        }
        if self.refused.contains(&entity) {
            return false;
        }
        let template = self.shown.get(&entity).map_or(0, |p| p.template);
        let tonnes = self.loose(entity).map_or(1.0, |l| l.mass / 1000.0);
        let pool = pool_for(
            self.fourth_pool.contains(&template),
            self.trees.contains(&template),
            tonnes,
        );
        let seen = self.seen(physics, entity).unwrap_or(0.0);
        if self.dispose_for(physics, pool, entity, seen) == Admit::Refused {
            self.refused.insert(entity);
            return false;
        }
        true
    }

    /// The pieces something broke into, each an object of its own, ask
    /// the disposer for a place in turn, by their tonnes ([`pool_for`]):
    /// `pieces` gives each with its tonnes and half its box's diagonal. One
    /// refused is gone at once, and so is what one taken in displaces.
    ///
    /// From the 360 code (0x8220A9A8 -> 0x822099B8, as an object's physics
    /// is made), and seen in Xenia (2026-12-17, issue #1545): the jungle
    /// gate's 42 pieces are made in the order of their nodes; the first 16
    /// light ones and every heavy one appeared, the 11 light ones after them
    /// were gone before the first look.
    fn admit_pieces(&mut self, physics: &mut Physics, pieces: &[(DebrisId, f32, f32)]) {
        let mut refused = 0;
        for &(id, tonnes, half) in pieces {
            let Some(at) = physics.debris_place(id) else {
                continue;
            };
            let key = piece_key(self.asked_pieces);
            self.asked_pieces = self.asked_pieces.wrapping_add(1);
            let away = at.w_axis.truncate().distance(self.eye);
            let seen = m2_engine::disposer::seen_size(half, away);
            let pool = pool_for(false, false, tonnes);
            self.held_pieces.insert(key, (id, half));
            if self.dispose_for(physics, pool, key, seen) == Admit::Refused {
                self.held_pieces.remove(&key);
                physics.remove_debris(id);
                refused += 1;
            }
        }
        if refused > 0 {
            crate::spans::say!(
                "props: the disposer has no place for {refused} of the pieces: gone"
            );
        }
    }

    /// Whether `entity` stands fixed for good because the disposer had no
    /// place for it and it has no wreck to show
    /// ([`admit_loose`](Self::admit_loose)): running into it doesn't bring
    /// it down.
    pub fn stands_refused(&self, entity: u32) -> bool {
        self.refused.contains(&entity) && !self.has_wreck(entity)
    }

    /// A blast threw the island's placed object `i` (a body of its own):
    /// the disposer holds it as it holds props (`first` its first body,
    /// `half` half its box's diagonal).
    pub fn island_thrown(&mut self, physics: &mut Physics, i: usize, first: DebrisId, half: f32) {
        self.thrown += 1;
        let key = i as u32 | ISLAND;
        self.island_thrown.insert(key, (first, half));
        let seen = self.seen(physics, key).unwrap_or(0.0);
        self.dispose_for(physics, Pool::Light, key, seen);
    }

    fn dispose_for(&mut self, physics: &mut Physics, pool: Pool, key: u32, seen: f32) -> Admit {
        let admit = self.disposer.admit(pool, key, self.clock, seen);
        if let Admit::Disposing(old) = admit {
            crate::spans::say!(
                "props: the disposer takes {old:#x} away for {key:#x} ({} held)",
                self.disposer.len()
            );
            if let Some((id, _)) = self.held_pieces.remove(&old) {
                physics.remove_debris(id);
            } else if self.island_thrown.contains_key(&old) {
                self.island_thrown.remove(&old);
                self.disposed_island.push((old & !ISLAND) as usize);
                self.disposed.push(old);
            } else if self.as_body.contains(&old) {
                // A placed prop made a body as it woke goes back to standing
                // where its bodies took it, fixed, and asks no more
                // (inferred: 0x822480A8 removes an object only when no
                // record of it is kept at 0x83657FA8, which placed layer
                // objects are taken to have; not read).
                self.drop_bodies(physics, old);
                self.refused.insert(old);
                self.unwalled.insert(old);
            } else {
                self.hide(physics, [old]);
                self.disposed.push(old);
            }
        }
        admit
    }

    /// The island's placed objects the disposer took away since last
    /// asked: the world removes them.
    pub fn take_disposed_island(&mut self) -> Vec<usize> {
        std::mem::take(&mut self.disposed_island)
    }

    /// How big `entity` looks from the eye ([`m2_engine::disposer::seen_size`]):
    /// its first loose piece's place (where it was, if none) and half its
    /// model's box. `None` once it is gone.
    fn seen(&self, physics: &Physics, entity: u32) -> Option<f32> {
        let alone = self.held_pieces.get(&entity);
        if let Some(&(first, half)) = alone.or_else(|| self.island_thrown.get(&entity)) {
            let at = physics.debris_place(first)?.w_axis.truncate();
            return Some(m2_engine::disposer::seen_size(half, at.distance(self.eye)));
        }
        let p = self.shown.get(&entity)?;
        let m = self.models.get(&p.model)?.as_ref()?;
        let (lo, hi) = m.gpu.bounds;
        let first = self
            .knocked
            .get(&entity)
            .or_else(|| self.broken.get(&entity))
            .and_then(|v| v.first().copied());
        let at = first
            .and_then(|d| physics.debris_place(d))
            .map_or(p.position, |m| m.w_axis.truncate());
        Some(m2_engine::disposer::seen_size(
            (hi - lo).length() * 0.5,
            at.distance(self.eye),
        ))
    }

    /// Those the disposer took away since last asked.
    pub fn take_disposed(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.disposed)
    }

    /// Deletes what has hibernated whose template says so
    /// ([`m2_engine::population::deleted_on_hibernation`], 0x823FF5C0),
    /// the player at `focus`.
    fn delete_hibernated(&mut self, physics: &mut Physics, focus: Vec3) {
        // Broken-off pieces and parts sent off the player has left behind
        // hibernate, and are deleted if their template says so
        // ([`hibernation_deletes`](m2_engine::population::hibernation_deletes);
        // they are spawned objects). Their slots stay, so the rest keep
        // their places; a gone piece is drawn as nothing.
        let mut gone = 0;
        let debris = m2_assets::model::DEBRIS_TEMPLATE;
        let mut doomed = Vec::new();
        for (e, pieces) in &self.broken {
            let made = (self.shown.get(e))
                .and_then(|p| self.create_keys.get(&p.template))
                .and_then(|o| o.iter().find(|x| x.0 == debris))
                .map_or(debris, |x| x.1);
            if let Some(distance) = self.deleting_distance(made, true) {
                doomed.extend(pieces.iter().map(|&d| (d, distance)));
            }
        }
        for (d, made) in self
            .sent
            .values()
            .flatten()
            .map(|s| (s.2, self.sent_as.get(&s.2)))
        {
            if let Some(distance) = made.and_then(|&m| self.deleting_distance(m, true)) {
                doomed.push((d, distance));
            }
        }
        for (d, distance) in doomed {
            if physics
                .debris_place(d)
                .is_some_and(|m| piece_hibernates(m.w_axis.truncate(), focus, distance))
            {
                physics.remove_debris(d);
                gone += 1;
            }
        }
        if gone > 0 {
            eprintln!("props: {gone} broken-off pieces and parts hibernated and were deleted");
        }
        // Placed props whose template has hibernation delete them, and not
        // keep placed ones, go as they hibernate.
        let placed: Vec<u32> = (self.shown.iter())
            .filter_map(|(&e, p)| {
                let id = p.template;
                let keep = self.hibernation_deletes.get(&id).copied();
                if !m2_engine::population::deleted_on_hibernation(keep, false) {
                    return None;
                }
                let distance = self.hibernation.get(&id).copied();
                let distance = distance.unwrap_or(m2_engine::population::HIBERNATION_DEFAULT);
                let at = (self.knocked.get(&e))
                    .and_then(|v| physics.debris_place(*v.first()?))
                    .map_or(p.position, |m| m.w_axis.truncate());
                piece_hibernates(at, focus, distance).then_some(e)
            })
            .collect();
        if !placed.is_empty() {
            eprintln!(
                "props: {} placed props hibernated and were deleted (their templates' Flags)",
                placed.len()
            );
            self.hide(physics, placed);
        }
    }

    /// The `Distance` a spawned object of template `name` (a name hash)
    /// hibernates by, if hibernation deletes it
    /// ([`m2_engine::population::deleted_on_hibernation`]). One whose
    /// template is not in the database is taken to be deleted at 100 m,
    /// as an object without a record (invented).
    fn deleting_distance(&self, name: u32, spawned: bool) -> Option<f32> {
        use m2_engine::population::{HIBERNATION_DEFAULT, deleted_on_hibernation};
        let Some(id) = self.template_ids.get(&name) else {
            return Some(HIBERNATION_DEFAULT);
        };
        let keep = self.hibernation_deletes.get(id).copied();
        deleted_on_hibernation(keep, spawned).then(|| {
            self.hibernation
                .get(id)
                .copied()
                .unwrap_or(HIBERNATION_DEFAULT)
        })
    }

    /// Loose pieces `gone` were taken away out of the world
    /// ([`Physics::take_out_of_world`]): a prop loose whole or thrown off
    /// all of whose pieces went is taken away with them, as the 360
    /// removes each object out of the world (0x822569C0). A breakup's
    /// pieces that went are drawn as nothing.
    pub fn out_of_world(&mut self, physics: &mut Physics, gone: &[DebrisId]) {
        let gone: HashSet<DebrisId> = gone.iter().copied().collect();
        let all_gone = |v: &Vec<DebrisId>| {
            v.iter().any(|d| gone.contains(d))
                && v.iter().all(|&d| physics.debris_place(d).is_none())
        };
        let whole: Vec<u32> = (self.knocked.iter())
            .filter(|(_, v)| all_gone(v))
            .map(|(&e, _)| e)
            .collect();
        let thrown: Vec<u32> = (self.island_thrown.iter())
            .filter(|(_, (d, _))| gone.contains(d))
            .map(|(&k, _)| k)
            .collect();
        for k in thrown {
            self.island_thrown.remove(&k);
            self.disposed_island.push((k & !ISLAND) as usize);
        }
        if !whole.is_empty() {
            eprintln!(
                "props: {} fell out of the world and are taken away",
                whole.len()
            );
            self.hide(physics, whole);
        }
    }

    /// How many the disposer holds.
    pub fn disposer_held(&self) -> usize {
        self.disposer.len()
    }

    /// How many each of the disposer's five pools holds, and how many
    /// placed objects it refused.
    pub fn disposer_pools(&self) -> ([usize; 5], usize) {
        let pools = [
            Pool::Light,
            Pool::Heavy,
            Pool::Third,
            Pool::Labelled,
            Pool::Trees,
        ]
        .map(|p| self.disposer.len_of(p));
        (pools, self.refused.len())
    }

    /// How many props blasts have thrown ([`blast_thrown`](Self::blast_thrown)).
    pub fn blast_thrown_count(&self) -> usize {
        self.thrown
    }

    /// The prop whose body from the start `d` is ([`make_body`](Self::make_body)).
    pub fn body_entity(&self, d: DebrisId) -> Option<u32> {
        self.as_body
            .iter()
            .find(|e| self.knocked.get(e).is_some_and(|v| v.contains(&d)))
            .copied()
    }

    /// The vehicles (by index) and prop bodies in contact this step:
    /// those that weren't the step before, a meeting each (the 360 sends
    /// one collision event for each new contact).
    pub fn met_bodies(&mut self, now: &[(usize, DebrisId)]) -> Vec<(usize, DebrisId)> {
        let fresh: Vec<(usize, DebrisId)> = now
            .iter()
            .copied()
            .filter(|p| !self.bumping.contains(p))
            .collect();
        self.bumping = now.iter().copied().collect();
        fresh
    }

    /// The props that are bodies of their own from the start within
    /// `reach` of `at` (their first body's place): each entity, its
    /// template, its bodies and its box as it now stands.
    pub fn bodies_near(&self, physics: &Physics, at: Vec3, reach: f32) -> Vec<BodyNear> {
        // Parts gone off as bodies of their own: each pushed on its own
        // box, as the 360 pushes any moving body a blast reaches.
        let sent = self.sent.iter().flat_map(|(&e, parts)| {
            parts.iter().filter_map(move |&(_, i, id)| {
                let p = self.shown.get(&e)?;
                let so = self.models.get(&p.model)?.as_ref()?.sent_off.as_deref()?;
                let centre = physics.debris_place(id)?.w_axis.truncate();
                let half = so.extent(i) * 0.5;
                (centre.distance(at) - half.length() <= reach)
                    .then(|| (e, p.template, vec![id], (centre - half, centre + half)))
            })
        });
        self.as_body
            .iter()
            .filter_map(|&e| {
                let ids = self.knocked.get(&e)?;
                let place = physics.debris_place(*ids.first()?)?;
                let p = self.shown.get(&e)?;
                let m = self.models.get(&p.model)?.as_ref()?;
                let (lo, hi) = m.gpu.bounds;
                let centre = place.w_axis.truncate();
                let half = (hi - lo) * 0.5;
                (centre.distance(at) - half.length() <= reach)
                    .then(|| (e, p.template, ids.clone(), (centre - half, centre + half)))
            })
            .chain(sent)
            .collect()
    }

    /// A blast goes off: the parts gone off as points get its push now,
    /// and it pushes each part sent off as a body within its reach for
    /// [`PUSH_LIFE`](m2_engine::durability::PUSH_LIFE) (those there now
    /// are pushed by [`bodies_near`](Self::bodies_near)).
    pub fn blast(&mut self, push: BlastPush) {
        for points in self.points.values_mut() {
            for (_, _, at, v) in points.iter_mut() {
                *v = push.point(at.w_axis.truncate(), *v);
            }
        }
        self.blasts.push((push, 0.0, 0));
    }

    /// Every piece lying knocked loose (not a body from the start).
    pub fn knocked_pieces(&self) -> Vec<DebrisId> {
        self.knocked
            .iter()
            .filter(|(e, _)| !self.as_body.contains(e))
            .flat_map(|(_, v)| v.iter().copied())
            .collect()
    }

    fn wreck_hit(&mut self, physics: &mut Physics, entity: u32, hit: Hit) -> bool {
        // A body of its own from the start: already loose. With a wreck to
        // show, its bodies go and the wreck comes where it now stands;
        // without, it stays as its bodies (nothing more to break).
        if self.as_body.contains(&entity) && !self.unbody(physics, entity) {
            return false;
        }
        // One a vehicle knocks loose that has no wreck to show asks the
        // disposer for a place first; refused, it stands
        // ([`admit_loose`](Self::admit_loose)). What a blast throws goes
        // to the first pool after ([`blast_thrown`](Self::blast_thrown)).
        if matches!(hit, Hit::Crash(..))
            && !self.knocked.contains_key(&entity)
            && !self.has_wreck(entity)
            && !self.admit_loose(physics, entity)
        {
            return false;
        }
        // Its box in the world, for a blast's push on it whole.
        let whole = self
            .placed_bounds(entity)
            .map(|(at, bounds)| box_around(at, bounds));
        let Some(p) = self.shown.get_mut(&entity).filter(|p| !p.wrecked) else {
            return false;
        };
        physics.remove_static(StaticKey::Entity(entity));
        self.fallen.push(entity);
        self.parts_down.remove(&entity);
        // How hard blasts push it, of their push (`ExplosionFudge`; all
        // of it without one).
        let fudge = self.fudge.get(&entity).copied().unwrap_or(1.0);
        let model = self.models.get(&p.model).and_then(Option::as_ref);
        if let Some(m) = model.filter(|m| m.gpu.has_wreck()) {
            p.wrecked = true;
            let placed = Mat4::from_rotation_translation(p.rotation, p.position);
            let sinking = match hit {
                Hit::Blast(Some(from), _) if m.gpu.sinks() => {
                    Sinking::from(entity, placed, m.gpu.bounds, from.at)
                }
                _ => Sinking::under(),
            };
            self.sinking.insert(entity, sinking);
            if let Some(breakup) = m.breakup.as_deref()
                && !self.knocked.contains_key(&entity)
            {
                // What their own bodies weigh, and half their boxes' diagonals.
                let sizes: Vec<PieceSize> = (breakup.pieces.pieces.iter())
                    .map(|p| (p.mass / 1000.0, p.extent().length() * 0.5, p.is_small()))
                    .collect();
                let breakup = &weighed(breakup, self.piece_mass.get(&entity).copied());
                let pieces = match hit {
                    Hit::Blast(blast, scale) => {
                        let scale = scale * fudge;
                        throw(physics, entity, breakup, &sizes, placed, blast, scale)
                    }
                    Hit::Crash(velocity, spin) => Some(knock_on(
                        physics, entity, breakup, &sizes, placed, velocity, spin,
                    )),
                };
                if let Some(pieces) = pieces {
                    match hit {
                        Hit::Blast(blast, _) => crate::spans::say!(
                            "props: {entity:#x} ({:08x}) breaks apart into {} pieces, away from \
                             {:.1}, burning at {} points, intact walls {}",
                            p.model,
                            pieces.len(),
                            blast.map(|b| b.at).unwrap_or_default(),
                            breakup.points.len(),
                            if sinking.done(m.gpu.bounds) {
                                "gone at once (no collapse animation)".to_owned()
                            } else {
                                format!("sinking {:.1} deg over", sinking.lean.to_degrees())
                            }
                        ),
                        Hit::Crash(velocity, _) => eprintln!(
                            "props: {entity:#x} ({:08x}) breaks apart into {} pieces ({:.0} kg) \
                             under a vehicle, knocked on at {:.1} m/s",
                            p.model,
                            pieces.len(),
                            breakup.pieces.mass,
                            velocity.length()
                        ),
                    }
                    // A part sent off before it broke apart is the piece:
                    // it stays the one body, where it has got to.
                    let mut pieces = pieces;
                    if let (Some(sent), Some(off)) =
                        (self.sent.get_mut(&entity), m.sent_off.as_deref())
                    {
                        sent.retain(|&(node, i, id)| {
                            let same = (breakup.pieces.pieces.iter())
                                .position(|q| q.node == Some(node))
                                .and_then(|k| pieces.get_mut(k));
                            if let Some(piece) = same {
                                physics.remove_debris(std::mem::replace(piece, id));
                                return false;
                            }
                            let held = off.in_pieces_of(i, &breakup.pieces);
                            if held {
                                physics.remove_debris(id);
                            }
                            !held
                        });
                    }
                    let asking: Vec<_> = (pieces.iter().zip(&sizes))
                        .filter(|(_, s)| !s.2)
                        .map(|(&id, s)| (id, s.0, s.1))
                        .collect();
                    self.broken.insert(entity, pieces);
                    self.admit_pieces(physics, &asking);
                }
            }
            self.wall_wreck(physics, entity);
        } else if !self.knocked.contains_key(&entity) {
            // No wreck to show, but it comes loose (a barricade, a café
            // chair): it goes flying rather than vanish.
            let (velocity, spin) = match hit {
                Hit::Crash(velocity, spin) => (velocity, spin),
                Hit::Blast(Some(push), scale) => {
                    let (lo, hi) = whole.unwrap_or((p.position, p.position));
                    let (velocity, spin) = push.throw(lo, hi, fudge);
                    (velocity * scale, spin * scale)
                }
                Hit::Blast(None, _) => (Vec3::ZERO, Vec3::ZERO),
            };
            if !self.fling(physics, entity, velocity, spin) {
                // Loose pieces stay where they fell.
                self.shown.remove(&entity);
                self.changed();
            }
        }
        true
    }

    /// Sends `entity`'s model flying as it comes loose (its standing
    /// collision already gone): its pieces off at `velocity` (m/s),
    /// turning at `spin`. False unless its model comes loose.
    fn fling(&mut self, physics: &mut Physics, entity: u32, velocity: Vec3, spin: Vec3) -> bool {
        let (Some(p), Some(loose)) = (self.shown.get(&entity), self.loose(entity)) else {
            return false;
        };
        physics.remove_static(StaticKey::Entity(entity));
        let placed = Mat4::from_rotation_translation(p.rotation, p.position);
        let pieces = loose
            .pieces
            .iter()
            .zip(loose.starts(placed))
            .map(|(piece, at)| physics.add_debris(piece, at, velocity, spin))
            .collect::<Vec<_>>();
        if let Some(&g) = self.gravity_scales.get(&p.template) {
            for &d in &pieces {
                physics.set_debris_gravity(d, g);
            }
        }
        if self.fake_masses.get(&p.template).is_some_and(|f| f.fake) {
            for &d in &pieces {
                physics.set_debris_fake(d);
            }
        }
        physics.group_debris(&pieces, placed);
        self.knocked.insert(entity, pieces);
        self.fresh_knocks.push(entity);
        true
    }

    /// `entity`, which comes loose whole, put up as sleeping bodies of its
    /// own where it stands (its model's `PHY2` bodies that move, their
    /// shapes and mass: [`m2_engine::physics::Loose`]), not as fixed
    /// collision. From the 360 code: a prop's physics object is made with
    /// its bodies (0x821831B0, each by 0x8216A290 from the rigid-body
    /// defaults 0x82621820, its mass the record's +0x34), at rest until
    /// something touches it, and sleeps by the world's rule
    /// ([`Physics::add_prop_body`]). One that breaks apart keeps its fixed
    /// intact body until it breaks (its pieces' bodies are made for the
    /// parts its broken state shows: 0x82182CE8 -> 0x82152780), unless its
    /// intact body has mass and a winch looks it over
    /// ([`free_whole`](Self::free_whole)).
    ///
    /// Only once the disposer has taken it in ([`admit_loose`](Self::admit_loose)).
    /// From the 360 code: the prop's component is asked whether it can
    /// wake (0x824056B0, slot +0x10 of its manager's table at 0x820EB5C4,
    /// which `Hib_CanWake` 0x8225A368 calls), and asks 0x8220A9A8, which
    /// makes the physics object only when 0x822099B8 finds it a pool place
    /// (0x82246A08 -> 0x82247230, which takes the lightest entry's place
    /// in a full pool and disposes of it, 0x822480A8). One refused is
    /// marked so (state 2, 0x8220A928) and stands fixed for good: neither
    /// waking again nor a knock asks again (0x8220A9A8 answers a marked
    /// one at once). So at most the pools' places hold such bodies.
    fn make_body(&mut self, physics: &mut Physics, entity: u32) {
        let (Some(p), Some(loose)) = (self.shown.get(&entity), self.loose(entity)) else {
            return;
        };
        let placed = Mat4::from_rotation_translation(p.rotation, p.position);
        let pieces = loose
            .pieces
            .iter()
            .zip(loose.starts(placed))
            .map(|(piece, at)| physics.add_prop_body(piece, at, true))
            .collect::<Vec<_>>();
        if let Some(&g) = self.gravity_scales.get(&p.template) {
            for &d in &pieces {
                physics.set_debris_gravity(d, g);
            }
        }
        if self.fake_masses.get(&p.template).is_some_and(|f| f.fake) {
            for &d in &pieces {
                physics.set_debris_fake(d);
            }
        }
        let start = loose.starts(placed).first().map(|m| m.w_axis.truncate());
        physics.group_debris(&pieces, placed);
        if let Some(start) = start {
            self.body_starts.insert(entity, start);
        }
        self.knocked.insert(entity, pieces);
        self.as_body.insert(entity);
    }

    /// `entity`, a body of its own from the start, is to be wrecked: if
    /// its model has a wreck to show, its bodies go and the prop is put
    /// where they had taken it (its first body's place, as it started
    /// against the prop's), true; else false and it stays as it is.
    fn unbody(&mut self, physics: &mut Physics, entity: u32) -> bool {
        if !self.has_wreck(entity) {
            return false;
        }
        self.drop_bodies(physics, entity);
        true
    }

    /// Whether `entity`'s model has a wreck to show.
    fn has_wreck(&self, entity: u32) -> bool {
        self.shown
            .get(&entity)
            .and_then(|p| self.models.get(&p.model)?.as_ref())
            .is_some_and(|m| m.gpu.has_wreck())
    }

    /// `entity`, a body of its own from the start, gives up its bodies:
    /// the prop is put where they had taken it (its first body's place,
    /// as it started against the prop's).
    fn drop_bodies(&mut self, physics: &mut Physics, entity: u32) {
        let ids = self.knocked.remove(&entity).unwrap_or_default();
        let moved = (|| {
            let p = self.shown.get(&entity)?;
            let loose = self.loose(entity)?;
            let placed = Mat4::from_rotation_translation(p.rotation, p.position);
            let start = *loose.starts(placed).first()?;
            let now = physics.debris_place(*ids.first()?)?;
            Some(now * start.inverse() * placed)
        })();
        for d in ids {
            physics.remove_debris(d);
        }
        self.as_body.remove(&entity);
        if let (Some(m), Some(p)) = (moved, self.shown.get_mut(&entity)) {
            let (_, rotation, position) = m.to_scale_rotation_translation();
            p.rotation = rotation.normalize();
            p.position = position;
        }
        self.changed();
    }

    /// The props that are bodies of their own from the start whose first
    /// body lies within `reach` of `at`: goods a vehicle's layers put on
    /// its load bed come in as such before the vehicle is placed.
    pub fn bodies_standing_near(&self, physics: &Physics, at: Vec3, reach: f32) -> Vec<u32> {
        self.as_body
            .iter()
            .filter(|e| {
                self.knocked
                    .get(e)
                    .and_then(|v| physics.debris_place(*v.first()?))
                    .is_some_and(|m| m.w_axis.truncate().distance(at) <= reach)
            })
            .copied()
            .collect()
    }

    /// Where the body of `entity` (a body of its own from the start) has
    /// taken it, put on the prop ([`drop_bodies`](Self::drop_bodies)
    /// keeps the bodies): for what asks where the prop is.
    pub fn follow_body(&mut self, physics: &Physics, entity: u32) {
        let moved = (|| {
            let ids = self.knocked.get(&entity)?;
            let p = self.shown.get(&entity)?;
            let loose = self.loose(entity)?;
            let placed = Mat4::from_rotation_translation(p.rotation, p.position);
            let start = *loose.starts(placed).first()?;
            let now = physics.debris_place(*ids.first()?)?;
            Some((now * start.inverse() * placed, now, start))
        })();
        let Some((m, now, start)) = moved else {
            return;
        };
        if now.w_axis.distance(start.w_axis) < 0.01 {
            return;
        }
        // Its bodies' starts move with it: they are taken as from here on.
        let (_, rotation, position) = m.to_scale_rotation_translation();
        if let Some(p) = self.shown.get_mut(&entity) {
            p.rotation = rotation.normalize();
            p.position = position;
        }
    }

    /// The props that are bodies of their own from the start
    /// (unless [`bodies_off`](Self::bodies_off)): each entity and its
    /// bodies.
    pub fn as_bodies(&self) -> impl Iterator<Item = (u32, &[DebrisId])> + '_ {
        self.as_body
            .iter()
            .filter_map(|e| Some((*e, self.knocked.get(e)?.as_slice())))
    }

    /// Whether `entity` broke apart (its pieces thrown).
    pub fn broke_apart(&self, entity: u32) -> bool {
        self.broken.contains_key(&entity)
    }

    /// Moves `entity` (the scripts placed it elsewhere).
    pub fn put(&mut self, physics: &mut Physics, entity: u32, position: Vec3) {
        let Some(p) = self.shown.get_mut(&entity) else {
            return;
        };
        p.position = position;
        self.changes += 1;
        // Put up whole again.
        self.sinking.remove(&entity);
        let broken = self.broken.remove(&entity).into_iter().flatten();
        let sent = self.sent.remove(&entity).into_iter().flatten().map(|s| s.2);
        self.points.remove(&entity);
        let broken = broken.chain(sent).collect::<Vec<_>>();
        for d in self
            .knocked
            .remove(&entity)
            .into_iter()
            .flatten()
            .chain(broken)
        {
            physics.remove_debris(d);
        }
        if let Some(Some(m)) = self.models.get(&p.model)
            && let Some(shape) = &m.collision
            && !p.wrecked
            && stands(entity)
            && !self.bodiless.contains(&entity)
        {
            physics.add_static_as(
                StaticKey::Entity(entity),
                shape,
                p.position,
                p.rotation,
                p.preset,
            );
        }
        self.wall_wreck(physics, entity);
    }

    /// Turns `entity` to `yaw` (radians about +y) where it stands, its
    /// collision with it (the scripts turned it). From the 360 code:
    /// `Object.SetTransformToObject` (0x8232F510) and `Object.SetYaw`
    /// (0x8232F8B0) write the object's whole transform (0x823F8178),
    /// whatever kind of object it is. Left as it is, the port's own
    /// choice: one riding a load bed, or whose pieces lie about.
    pub fn turn(&mut self, physics: &mut Physics, entity: u32, yaw: f32) {
        let to = Quat::from_rotation_y(yaw);
        let body = self.as_body.contains(&entity) && self.knocked.contains_key(&entity);
        if self.cargo.contains_key(&entity)
            || self.broken.contains_key(&entity)
            || self.sent.contains_key(&entity)
            || self.points.contains_key(&entity)
            || self.sinking.contains_key(&entity)
            || (self.knocked.contains_key(&entity) && !body)
        {
            return;
        }
        // A body of its own is made again where it has got to.
        if body {
            self.drop_bodies(physics, entity);
        }
        let Some(p) = self.shown.get_mut(&entity) else {
            return;
        };
        p.rotation = to;
        self.changed();
        if body {
            self.make_body(physics, entity);
            return;
        }
        // Its collision, if it is up. One still to come takes its turn
        // from the prop.
        let Some(p) = self.shown.get(&entity) else {
            return;
        };
        if !physics.has_static(StaticKey::Entity(entity)) {
            return;
        }
        if self.walled(entity, p)
            && let Some(Some(m)) = self.models.get(&p.model)
            && let Some(shape) = &m.collision
        {
            let key = StaticKey::Entity(entity);
            physics.add_static_as(key, shape, p.position, p.rotation, p.preset);
        }
        self.wall_wreck(physics, entity);
    }

    /// Whether `point` is within `pad` metres of `entity`'s model's box;
    /// `None` unless it is shown and its model has loaded.
    pub fn touches(&self, entity: u32, point: Vec3, pad: f32) -> Option<bool> {
        let p = self.shown.get(&entity)?;
        let m = self.models.get(&p.model)?.as_ref()?;
        let local = p.rotation.inverse() * (point - p.position);
        let (lo, hi) = m.gpu.bounds;
        Some(local.cmpge(lo - pad).all() && local.cmple(hi + pad).all())
    }

    /// Whether feet at `point` are on top of `entity`'s model's box, not
    /// merely beside it: over its footprint and at its top, within `pad`
    /// metres; `None` unless it is shown and its model has loaded.
    pub fn stood_on(&self, entity: u32, point: Vec3, pad: f32) -> Option<bool> {
        let p = self.shown.get(&entity)?;
        let m = self.models.get(&p.model)?.as_ref()?;
        let local = p.rotation.inverse() * (point - p.position);
        let (lo, hi) = m.gpu.bounds;
        Some(on_top_of(local, lo, hi, pad))
    }

    /// Where `entity` stands and its model's box (model space); `None`
    /// unless it is shown and its model has loaded.
    /// What `entity`'s model starts on entering part state `state` (its
    /// `StartEmitter`s, [`m2_engine::StateFx`]): each effect template's
    /// name hash and where, in the world. From the 360 code: one on a
    /// hardpoint the model doesn't have starts nothing (0x8222FA68 returns
    /// when 0x8241E720 finds no node of that name).
    ///
    /// Of every part that has the state: for an object all of whose parts
    /// enter it at once. One part's own are
    /// [`part_effects`](Self::part_effects).
    pub fn state_effects(&self, entity: u32, state: u32) -> Vec<(u32, Vec3)> {
        self.effects_of(entity, |fx| fx.state == state)
    }

    /// What part `part` of `entity`'s model (its node's name hash) starts
    /// on entering `state`: its own state's commands alone, as the 360
    /// runs them (0x82231520). Parts often share a state by name (a burning
    /// tree's five to seven canopies): each starting all of theirs set off
    /// the square of their number (#1522).
    pub fn part_effects(&self, entity: u32, part: u32, state: u32) -> Vec<(u32, Vec3)> {
        self.effects_of(entity, |fx| fx.part == part && fx.state == state)
    }

    /// Which of `entity`'s model's state effects `wanted` picks: each
    /// effect template's name hash and where, in the world.
    fn effects_of(
        &self,
        entity: u32,
        wanted: impl Fn(&m2_engine::StateFx) -> bool,
    ) -> Vec<(u32, Vec3)> {
        let Some((placed, _)) = self.placed_bounds(entity) else {
            return Vec::new();
        };
        let Some(m) = self
            .shown
            .get(&entity)
            .and_then(|p| self.models.get(&p.model)?.as_ref())
        else {
            return Vec::new();
        };
        m.gpu
            .state_fx
            .iter()
            .filter(|fx| wanted(fx))
            .filter_map(|fx| Some((fx.effect, placed.transform_point3(fx.at?))))
            .collect()
    }

    /// What `entity`'s model sends on entering part state `state`, or on
    /// leaving it with `exit` (its `SendMessage`s,
    /// [`m2_engine::StateMessage`]): each message and its second operand,
    /// once each.
    pub fn state_messages(&self, entity: u32, state: u32, exit: bool) -> Vec<(u32, u32)> {
        let Some(m) = self
            .shown
            .get(&entity)
            .and_then(|p| self.models.get(&p.model)?.as_ref())
        else {
            return Vec::new();
        };
        let mut out: Vec<(u32, u32)> = Vec::new();
        for s in m
            .gpu
            .state_messages
            .iter()
            .filter(|s| s.state == state && s.on_exit == exit)
        {
            if !out.contains(&(s.message, s.param)) {
                out.push((s.message, s.param));
            }
        }
        out
    }

    /// Shown prop `entity`'s hardpoint `name` (a name hash), as the
    /// 360's `Hardpoint_FindInModel` finds it on a model without a
    /// skeleton ([`m2_engine::model::hardpoint`]): its place and turn on
    /// the prop, and the prop's place and turn. `None` when the prop isn't
    /// shown, its model hasn't loaded, or no node of it has that name.
    pub fn hardpoint(&self, entity: u32, name: u32) -> Option<((Vec3, Quat), (Vec3, Quat))> {
        let p = self.shown.get(&entity)?;
        let m = self.models.get(&p.model)?.as_ref()?;
        let at = m2_engine::model::hardpoint(&m.gpu.hardpoints, name)?;
        let (_, turn, place) = at.to_scale_rotation_translation();
        Some(((place, turn), (p.position, p.rotation)))
    }

    /// Per node of shown prop `entity`'s model, whether it is hidden as
    /// the prop stands now; `None` unless its model has loaded.
    pub fn hidden_now(&self, entity: u32) -> Option<Vec<bool>> {
        let p = self.shown.get(&entity)?;
        Some(self.models.get(&p.model)?.as_ref()?.gpu.hidden_now())
    }

    pub fn placed_bounds(&self, entity: u32) -> Option<(Mat4, (Vec3, Vec3))> {
        let p = self.shown.get(&entity)?;
        let m = self.models.get(&p.model)?.as_ref()?;
        Some((
            Mat4::from_rotation_translation(p.rotation, p.position),
            m.gpu.bounds,
        ))
    }

    /// [`placed_bounds`](Self::placed_bounds), but where `entity` has got
    /// to: one pushed, thrown or lifted in one piece is where its body is.
    pub fn bounds_now(&self, physics: &Physics, entity: u32) -> Option<(Mat4, (Vec3, Vec3))> {
        let (placed, bounds) = self.placed_bounds(entity)?;
        let moved = (|| {
            let body = *self.knocked.get(&entity)?.first()?;
            let loose = self.loose(entity).filter(|l| !l.breaks)?;
            Some(physics.debris_place(body)? * loose.pieces.first()?.from_model)
        })();
        Some((moved.unwrap_or(placed), bounds))
    }

    /// The other shown props whose boxes meet `entity`'s (the gate test
    /// lists what else stands at a gate), biggest first: each one's
    /// entity, how much of its box is inside `entity`'s (0 to 1), and a
    /// line on it: its model, the layer that put it up, where it stands,
    /// its box (world axes), that share, and whether it is wrecked or in
    /// the way.
    pub fn others_in_box(&self, physics: &Physics, entity: u32) -> Vec<(u32, f32, String)> {
        let world_box = |e: u32| {
            self.placed_bounds(e)
                .map(|(at, bounds)| box_around(at, bounds))
        };
        let Some((lo, hi)) = world_box(entity) else {
            return Vec::new();
        };
        let volume = |v: Vec3| v.x.max(0.01) * v.y.max(0.01) * v.z.max(0.01);
        let mut out: Vec<(f32, u32, f32, String)> = self
            .shown
            .iter()
            .filter(|&(&e, _)| e != entity)
            .filter_map(|(&e, p)| {
                let (a, b) = world_box(e)?;
                let (c, d) = (a.max(lo), b.min(hi));
                if !c.cmplt(d).all() {
                    return None;
                }
                let size = b - a;
                let share = volume(d - c) / volume(size);
                let line = format!(
                    "{e:#x} ({:08x}) of {} at {:.1}, {:.1}x{:.1}x{:.1} m, {:.0}% inside{}{}",
                    p.model,
                    self.layer(e).unwrap_or("no layer noted"),
                    p.position,
                    size.x,
                    size.y,
                    size.z,
                    share * 100.0,
                    if p.wrecked { ", wrecked" } else { "" },
                    if physics.has_static(StaticKey::Entity(e)) {
                        ", in the way"
                    } else {
                        ""
                    }
                );
                Some((volume(size), e, share, line))
            })
            .collect();
        out.sort_by(|a, b| b.0.total_cmp(&a.0));
        out.into_iter()
            .map(|(_, e, share, line)| (e, share, line))
            .collect()
    }

    /// `entity`'s model's box in the world, as the box round its eight
    /// corners (least and most); `None` unless it is shown and its model
    /// has loaded.
    /// `entity`'s model's box: its model-to-world matrix and its least
    /// and most corners in the model; `None` unless it is shown and its
    /// model has loaded.
    pub fn model_box(&self, entity: u32) -> Option<(Mat4, Vec3, Vec3)> {
        let p = self.shown.get(&entity)?;
        let m = self.models.get(&p.model)?.as_ref()?;
        let (lo, hi) = m.gpu.bounds;
        Some((
            Mat4::from_rotation_translation(p.rotation, p.position),
            lo,
            hi,
        ))
    }

    /// `entity`'s model's collision shape (model space), as it stood
    /// before it broke; `None` unless it is shown and its model has one.
    pub fn collision_of(&self, entity: u32) -> Option<CollisionShape> {
        let p = self.shown.get(&entity)?;
        self.models.get(&p.model)?.as_ref()?.collision.clone()
    }

    pub fn world_box(&self, entity: u32) -> Option<(Vec3, Vec3)> {
        let p = self.shown.get(&entity)?;
        let m = self.models.get(&p.model)?.as_ref()?;
        let (lo, hi) = m.gpu.bounds;
        let mut out = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
        for i in 0..8 {
            let c = Vec3::new(
                if i & 1 == 0 { lo.x } else { hi.x },
                if i & 2 == 0 { lo.y } else { hi.y },
                if i & 4 == 0 { lo.z } else { hi.z },
            );
            let w = p.position + p.rotation * c;
            out = (out.0.min(w), out.1.max(w));
        }
        Some(out)
    }

    /// The middle of `entity`'s model's box in the world; `None` unless it
    /// is shown and its model has loaded.
    pub fn centre(&self, entity: u32) -> Option<Vec3> {
        let p = self.shown.get(&entity)?;
        let m = self.models.get(&p.model)?.as_ref()?;
        let (lo, hi) = m.gpu.bounds;
        Some(p.position + p.rotation * ((lo + hi) * 0.5))
    }

    /// The middle of the top of `entity`'s model's box in the world (where
    /// the satellite bomb lands on a gate); `None` unless it is shown and
    /// its model has loaded.
    pub fn top(&self, entity: u32) -> Option<Vec3> {
        let p = self.shown.get(&entity)?;
        let m = self.models.get(&p.model)?.as_ref()?;
        let (lo, hi) = m.gpu.bounds;
        Some(p.position + p.rotation * Vec3::new((lo.x + hi.x) * 0.5, hi.y, (lo.z + hi.z) * 0.5))
    }

    /// How `entity` stands, if it is shown, for the autoplay's pictures of
    /// a gate the bomb brought down: broken, how many of its pieces fly,
    /// how far the rest has sunk, and what is drawn of it.
    pub fn describe(&self, physics: &Physics, entity: u32) -> Option<String> {
        let p = self.shown.get(&entity)?;
        let mut s = format!("{entity:#x} ({:08x}) at {:.1}", p.model, p.position);
        let Some(Some(m)) = self.models.get(&p.model) else {
            return Some(s + ", its model not loaded");
        };
        if p.wrecked {
            s += ", wrecked";
        }
        let loose = match (self.broken.get(&entity), self.knocked.get(&entity)) {
            (Some(pieces), _) => Some((m.breakup.as_deref().map(|b| &b.pieces), pieces)),
            (None, Some(pieces)) => Some((self.loose(entity), pieces)),
            (None, None) => None,
        };
        if let Some((loose, pieces)) = loose {
            let places: Vec<Option<Mat4>> =
                pieces.iter().map(|&d| physics.debris_place(d)).collect();
            let placed = places.iter().flatten().count();
            s += &format!(", {placed} of {} pieces placed", pieces.len());
            if let Some(loose) = loose {
                // Those still where they started (a piece that never flew
                // stands as it did).
                let at = Mat4::from_rotation_translation(p.rotation, p.position);
                let still = loose
                    .starts(at)
                    .iter()
                    .zip(&places)
                    .filter(|(start, now)| {
                        now.is_some_and(|now| {
                            now.w_axis.truncate().distance(start.w_axis.truncate()) < 0.5
                        })
                    })
                    .count();
                s += &format!(" ({still} still where they started)");
                let (rest, flown, skinned) =
                    m.gpu.drawn_moved(loose.breaks || p.wrecked, loose.flying());
                s += &format!(
                    "; drawn: {rest} parts with the rest, {flown} flying, {skinned} of them \
                     skinned"
                );
            }
        }
        if let Some(sink) = self.sinking.get(&entity)
            && let Some(Some(m)) = self.models.get(&p.model)
        {
            let bounds = m.gpu.bounds;
            s += &format!(
                "; intact walls sunk {:.1} of {:.1} m after {:.1} s{}",
                sink.depth(bounds),
                bounds.1.y - bounds.0.y,
                sink.time,
                if sink.done(bounds) { ", under" } else { "" }
            );
        }
        Some(s)
    }

    /// How `entity`'s pieces set off as it broke apart (the gate test asks
    /// as it breaks): each one's node, its box's sides along the model's
    /// own axes and its middle in the model (metres from its origin), how
    /// far it was lifted out of the ground, and how fast it goes (and
    /// upward) and spins.
    pub fn pieces_report(&self, physics: &Physics, entity: u32) -> Option<String> {
        let p = self.shown.get(&entity)?;
        let breakup = self.models.get(&p.model)?.as_ref()?.breakup.as_deref()?;
        let ids = self.broken.get(&entity)?;
        let placed = Mat4::from_rotation_translation(p.rotation, p.position);
        let back = placed.inverse();
        let starts = breakup.pieces.starts(placed);
        let each: Vec<String> = breakup
            .pieces
            .pieces
            .iter()
            .zip(&starts)
            .zip(ids)
            .map(|((piece, &start), &id)| {
                let (lo, hi) = corners(start, piece)
                    .iter()
                    .map(|&c| back.transform_point3(c))
                    .fold((Vec3::MAX, Vec3::MIN), |(a, b), c| (a.min(c), b.max(c)));
                let (size, middle) = (hi - lo, (lo + hi) * 0.5);
                let lift = physics
                    .debris_place(id)
                    .map_or(0.0, |now| now.w_axis.y - start.w_axis.y);
                let (v, w) = physics.debris_velocity(id).unwrap_or_default();
                format!(
                    "n{} {:.1}x{:.1}x{:.1} at {:.1},{:.1},{:.1} lift {lift:.1} v {:.1} up {:.1} \
                     spin {:.1}",
                    piece.node.map_or(-1, i32::from),
                    size.x,
                    size.y,
                    size.z,
                    middle.x,
                    middle.y,
                    middle.z,
                    v.length(),
                    v.y,
                    w.length()
                )
            })
            .collect();
        Some(each.join("; "))
    }

    /// Where `entity`'s pieces have gone since it broke apart (the gate
    /// test): how many are within a metre of where they started, how many
    /// have turned less than 15 degrees, and how many have their tops more
    /// than 4 m above the model's base; then each one's node, how far its
    /// middle has moved (metres), how far it has turned (degrees) and how
    /// high its top is above the model's base.
    pub fn pieces_moved(&self, physics: &Physics, entity: u32) -> Option<String> {
        let p = self.shown.get(&entity)?;
        let m = self.models.get(&p.model)?.as_ref()?;
        let breakup = m.breakup.as_deref()?;
        let ids = self.broken.get(&entity)?;
        let placed = Mat4::from_rotation_translation(p.rotation, p.position);
        let base = placed.transform_point3(Vec3::Y * m.gpu.bounds.0.y).y;
        let starts = breakup.pieces.starts(placed);
        let (mut near, mut level, mut high) = (0, 0, 0);
        let mut each = Vec::new();
        for ((piece, &start), &id) in breakup.pieces.pieces.iter().zip(&starts).zip(ids) {
            let Some(now) = physics.debris_place(id) else {
                continue;
            };
            let is = corners(now, piece);
            let moved = box_middle(&is).distance(box_middle(&corners(start, piece)));
            let turned = Quat::from_mat4(&now)
                .angle_between(Quat::from_mat4(&start))
                .to_degrees();
            let top = is.iter().map(|c| c.y).fold(f32::MIN, f32::max) - base;
            near += usize::from(moved < 1.0);
            level += usize::from(turned < 15.0);
            high += usize::from(top > 4.0);
            each.push(format!(
                "n{} {moved:.1} m {turned:.0} deg top {top:.1}",
                piece.node.map_or(-1, i32::from)
            ));
        }
        Some(format!(
            "{near} of {} within 1 m of where they started, {level} turned under 15 deg, \
             {high} with their tops over 4 m up: {}",
            ids.len(),
            each.join("; ")
        ))
    }

    /// `entity`'s pieces still within `within` metres of where they
    /// started since it broke apart, each with the statics it touches (the
    /// gate test asks what holds them): its node, then those.
    pub fn pieces_held(
        &self,
        physics: &Physics,
        entity: u32,
        within: f32,
    ) -> Vec<(i32, Vec<StaticKey>)> {
        let (Some(p), Some(ids)) = (self.shown.get(&entity), self.broken.get(&entity)) else {
            return Vec::new();
        };
        let Some(breakup) = self
            .models
            .get(&p.model)
            .and_then(Option::as_ref)
            .and_then(|m| m.breakup.as_deref())
        else {
            return Vec::new();
        };
        let placed = Mat4::from_rotation_translation(p.rotation, p.position);
        let starts = breakup.pieces.starts(placed);
        breakup
            .pieces
            .pieces
            .iter()
            .zip(&starts)
            .zip(ids)
            .filter_map(|((piece, &start), &id)| {
                let now = physics.debris_place(id)?;
                let moved =
                    box_middle(&corners(now, piece)).distance(box_middle(&corners(start, piece)));
                (moved < within)
                    .then(|| (piece.node.map_or(-1, i32::from), physics.debris_statics(id)))
            })
            .collect()
    }

    /// `entity`'s, if it is shown, and whether its model has loaded.
    pub fn get(&self, entity: u32) -> Option<(&Prop, bool)> {
        let p = self.shown.get(&entity)?;
        Some((p, self.models.get(&p.model).is_some_and(Option::is_some)))
    }

    /// The props with any of their model within `reach` metres of `at`,
    /// where they are now (a loose one where its body lies).
    pub fn shown_near<'a>(
        &'a self,
        physics: &'a Physics,
        at: Vec3,
        reach: f32,
    ) -> impl Iterator<Item = u32> + 'a {
        self.shown
            .iter()
            .filter(move |&(&e, p)| {
                let (lo, hi) = self
                    .placed_bounds(e)
                    .map_or((Vec3::ZERO, Vec3::ZERO), |(_, b)| b);
                let centre = self
                    .body_at(physics, e)
                    .unwrap_or_else(|| p.position + p.rotation * ((lo + hi) * 0.5));
                centre.distance(at) - (hi - lo).length() * 0.5 <= reach
            })
            .map(|(&e, _)| e)
    }

    /// Which of its models `entity` is drawn as.
    pub fn drawn_as(&self, entity: u32) -> &'static str {
        match self.get(entity) {
            None => "not shown",
            Some((p, false)) if p.wrecked => "wrecked, model not in",
            Some((p, true)) if p.wrecked => {
                let has = self.models.get(&p.model).and_then(Option::as_ref);
                if has.is_some_and(|m| m.gpu.has_wreck()) {
                    "wreck"
                } else {
                    "nothing (wrecked)"
                }
            }
            Some(_) if self.parts_broken(entity) => "parts broken",
            Some(_) => "intact",
        }
    }

    /// Where `entity`'s first loose body lies, if it has one.
    pub fn body_at(&self, physics: &Physics, entity: u32) -> Option<Vec3> {
        let id = *self.knocked.get(&entity)?.first()?;
        physics.debris_place(id).map(|m| m.w_axis.truncate())
    }

    /// Where `entity` was shown (put up), if it is.
    pub fn place_of(&self, entity: u32) -> Option<Vec3> {
        self.shown.get(&entity).map(|p| p.position)
    }

    /// Those shown, by entity.
    pub fn shown(&self) -> impl Iterator<Item = (u32, &Prop)> {
        self.shown.iter().map(|(&e, p)| (e, p))
    }

    /// Whether every model wanted within reach (as last asked) has loaded
    /// or failed: none is being loaded, and none waits within reach.
    pub fn settled(&self) -> bool {
        let within = self.reach * self.reach;
        self.asked.is_empty()
            && self.decoded.is_empty()
            && (self.waiting.is_empty()
                || self.near.as_ref().is_some_and(|n| {
                    self.waiting
                        .iter()
                        .all(|h| n.by_model.get(h).is_none_or(|&d| d > within))
                }))
    }

    /// How many are shown, and of the models they use how many have
    /// loaded, are loading, wait to be loaded (within reach, and further)
    /// and failed.
    pub fn counts(&self) -> PropCounts {
        let within = self.reach * self.reach;
        // Props put up since the nearness was last taken (a state layer's,
        // before the next update asks for their models) are counted too
        // (playtest 7: the villa's buildings, put up again as PmcCon001
        // ended, were not, and she landed 41 m under them). That nearness
        // is kept till props are put up or taken down again: worked out
        // anew at each call, it went over every shown prop (89,000 on the
        // island) several times a tick while the update had not taken it
        // again, which it doesn't while nothing is asked of the loaders,
        // and play ran at 1 fps (playtest 7).
        let waiting_near = match &self.near {
            _ if self.waiting.is_empty() => 0,
            None => 0,
            Some(n) if n.placed == self.placed => self
                .waiting
                .iter()
                .filter(|h| n.by_model.get(h).is_some_and(|&d| d <= within))
                .count(),
            Some(n) => {
                let mut fresh = self.fresh.borrow_mut();
                if fresh.as_ref().is_none_or(|(at, _)| *at != self.placed) {
                    *fresh = Some((self.placed, self.waiting_nearness(n.focus)));
                }
                let by_model = fresh.as_ref().map(|(_, m)| m);
                self.waiting
                    .iter()
                    .filter(|h| {
                        by_model
                            .and_then(|m| m.get(h))
                            .is_some_and(|&d| d <= within)
                    })
                    .count()
            }
        };
        PropCounts {
            shown: self.shown.len(),
            loaded: self.models.values().filter(|m| m.is_some()).count(),
            loading: self.asked.len() + self.decoded.len(),
            waiting_near,
            waiting: self.waiting.len(),
            failed: self.failed.len(),
        }
    }

    /// Uploads models that have loaded, nearest `focus` first (as many as
    /// fit in [`UPLOAD_BUDGET`], at least one), gives the props using them
    /// their collision, and asks the loaders for the nearest still wanted
    /// by a prop within `reach` metres (those further load as she nears
    /// them).
    pub fn update(
        &mut self,
        backend: &mut dyn RenderBackend,
        materials: &mut MaterialCache,
        source: &mut AssetSource<BufReader<File>>,
        physics: &mut Physics,
        focus: Vec3,
        reach: f32,
    ) -> anyhow::Result<()> {
        self.reach = reach;
        // The disposer weighs what it holds again.
        self.eye = focus;
        let seen: HashMap<u32, f32> = self
            .disposer
            .keys()
            .filter_map(|e| Some((e, self.seen(physics, e)?)))
            .collect();
        for e in self.disposer.keys().filter(|e| !seen.contains_key(e)) {
            eprintln!(
                "props: the disposer drops {e:#x}: gone ({})",
                if self.island_thrown.contains_key(&e) || self.held_pieces.contains_key(&e) {
                    "its body is gone"
                } else if self.shown.contains_key(&e) {
                    "its model is not in"
                } else {
                    "no longer shown"
                }
            );
        }
        self.disposer.update(self.clock, |e| seen.get(&e).copied());
        let disposer = &self.disposer;
        self.held_pieces.retain(|&k, _| disposer.holds(k));
        // A placed object put up as sleeping bodies of its own comes loose
        // when something first wakes it: it asks the disposer for a place
        // then; refused, it gives its bodies up and stands where they took
        // it, for good ([`admit_loose`](Self::admit_loose)).
        let woke: Vec<u32> = self
            .as_body
            .iter()
            .copied()
            .filter(|e| !self.disposer.holds(*e) && !self.refused.contains(e))
            .filter(|e| {
                let first = self.knocked.get(e).and_then(|v| v.first());
                first.and_then(|&d| physics.debris_asleep(d)) == Some(false)
            })
            .collect();
        for e in woke {
            if !self.admit_loose(physics, e) {
                eprintln!("props: {e:#x} comes loose, but the disposer refuses it: it stands");
                self.drop_bodies(physics, e);
            }
        }
        self.delete_hibernated(physics, focus);
        // Gates swung open: their collision with their leaves open; one
        // whose model came in without a hinge stops swinging.
        let mut unhinged = Vec::new();
        for (&e, s) in &self.swings {
            let Some(p) = self.shown.get(&e) else {
                continue;
            };
            let Some(Some(m)) = self.models.get(&p.model) else {
                continue;
            };
            match &m.gate {
                Some(g) if s.open && s.at >= 1.0 && !physics.has_static(StaticKey::Entity(e)) => {
                    if let Some(shape) = &g.open {
                        physics.add_static_as(
                            StaticKey::Entity(e),
                            shape,
                            p.position,
                            p.rotation,
                            p.preset,
                        );
                    }
                }
                Some(_) => {}
                None => unhinged.push(e),
            }
        }
        for e in unhinged {
            self.swings.remove(&e);
            self.unwalled.insert(e);
        }
        // Those shown since their model came in: their collision, in the
        // order they came, within the rebuild's budget ([`BuildQueue`]).
        let started = Instant::now();
        while let Some(e) = self.unwalled.next_within(REBUILD_BUDGET, started.elapsed()) {
            let Some(p) = self.shown.get(&e) else {
                continue;
            };
            let whole = self
                .loose(e)
                .is_some_and(|l| !l.breaks && !l.pieces.is_empty());
            let wants_body = !self.bodies_off
                && whole
                && !self.sturdy.contains(&e)
                && stands(e)
                && !p.wrecked
                && !self.knocked.contains_key(&e)
                && !self.swings.contains_key(&e)
                && !self.cargo.contains_key(&e)
                && !self.held.contains(&e)
                && !self.refused.contains(&e);
            if wants_body && self.admit_loose(physics, e) {
                self.make_body(physics, e);
                continue;
            }
            let Some(p) = self.shown.get(&e) else {
                continue;
            };
            if p.wrecked {
                self.wall_wreck(physics, e);
                continue;
            }
            let model = (self.models.get(&p.model)).and_then(Option::as_ref);
            // Some parts broken: the rest's collision.
            let partial = (model.and_then(|m| m.gpu.parts.as_ref()))
                .filter(|parts| !parts.meshes.is_empty())
                .zip(self.parts_down.get(&e))
                .map(|(parts, down)| parts.collision(&down.wrecked));
            let shape = model.and_then(|m| m.collision.as_ref());
            let shape = match &partial {
                Some(s) => s.as_ref(),
                None => shape,
            };
            if let Some(shape) = shape
                && self.walled(e, p)
                && !physics.has_static(StaticKey::Entity(e))
            {
                physics.add_static_as(
                    StaticKey::Entity(e),
                    shape,
                    p.position,
                    p.rotation,
                    p.preset,
                );
            }
        }
        self.free_far_models(backend, materials, focus)?;
        let Some(loaders) = &self.loaders else {
            return Ok(());
        };
        self.decoded.extend(loaders.done.try_iter());
        self.ask_levels(focus);
        if self.decoded.is_empty() && (self.waiting.is_empty() || self.in_flight() >= IN_FLIGHT) {
            return Ok(());
        }
        let near = match self.near.take() {
            Some(n) if n.changes == self.changes && n.focus.distance(focus) <= RENEAR => n,
            _ => Near {
                focus,
                changes: self.changes,
                placed: self.placed,
                by_model: self.nearness(focus),
            },
        };
        let far = |hash: &u32| near.by_model.get(hash).copied().unwrap_or(f32::INFINITY);
        let started = Instant::now();
        while let Some(i) = (0..self.decoded.len())
            .min_by(|&a, &b| far(&self.decoded[a].0).total_cmp(&far(&self.decoded[b].0)))
        {
            let (hash, level, cpu) = self.decoded.swap_remove(i);
            if !self.releveling.remove(&hash) {
                self.asked.remove(&hash);
                self.upload(backend, materials, source, hash, level, cpu)?;
            } else if matches!(self.models.get(&hash), Some(Some(_))) {
                self.swap_level(backend, materials, source, physics, hash, level, cpu)?;
            } else if self.waiting.remove(&hash) {
                // Freed while it was read again: it comes back at this.
                self.upload(backend, materials, source, hash, level, cpu)?;
            }
            if started.elapsed() > UPLOAD_BUDGET {
                break;
            }
        }
        // A model no shown prop uses any more isn't wanted; showing one
        // again wants it again.
        let unwanted: Vec<u32> = self
            .waiting
            .iter()
            .copied()
            .filter(|h| !near.by_model.contains_key(h))
            .collect();
        for h in unwanted {
            self.waiting.remove(&h);
            self.models.remove(&h);
            self.levels.remove(&h);
        }
        let room = IN_FLIGHT.saturating_sub(self.in_flight());
        if room > 0 && !self.waiting.is_empty() {
            let within = reach * reach;
            let mut next: Vec<u32> = self
                .waiting
                .iter()
                .copied()
                .filter(|h| far(h) <= within)
                .collect();
            next.sort_by(|a, b| far(a).total_cmp(&far(b)));
            for hash in next.into_iter().take(room) {
                self.waiting.remove(&hash);
                self.asked.insert(hash);
                let level = self.wanted_level(hash);
                if let Some(loaders) = &self.loaders
                    && loaders.ask.send((hash, level)).is_err()
                {
                    // The loaders are gone: nothing more will load.
                    self.asked.remove(&hash);
                    self.failed.insert(hash);
                }
            }
        }
        self.near = Some(near);
        Ok(())
    }

    /// [`nearness`](Self::nearness) of the waiting models alone.
    fn waiting_nearness(&self, focus: Vec3) -> HashMap<u32, f32> {
        let mut near = HashMap::new();
        for p in self.shown.values() {
            if !self.waiting.contains(&p.model) {
                continue;
            }
            let d = p.position.distance_squared(focus);
            near.entry(p.model)
                .and_modify(|n: &mut f32| *n = n.min(d))
                .or_insert(d);
        }
        near
    }

    /// Frees the loaded models no shown prop stands within their reach
    /// plus [`MODEL_KEEP_MARGIN`] of `focus`, with the materials and
    /// textures only they used, as the island's own models are freed
    /// ([`m2_engine::World`]); they wait to load again as she comes back.
    /// A model is kept while any prop drawn with it is in play beyond
    /// standing (knocked loose, breaking, sinking, carried, swinging,
    /// posed, animated or with parts down), as those hold its pieces.
    /// Worked out again once the focus has moved [`RENEAR`].
    fn free_far_models(
        &mut self,
        backend: &mut dyn RenderBackend,
        materials: &mut MaterialCache,
        focus: Vec3,
    ) -> Result<(), m2_render::BackendError> {
        if self.freed_at.is_some_and(|at| at.distance(focus) <= RENEAR) {
            return Ok(());
        }
        self.freed_at = Some(focus);
        let keep = self.reach + MODEL_KEEP_MARGIN;
        let keep = keep * keep;
        let mut kept = HashSet::new();
        for (e, p) in &self.shown {
            if !kept.contains(&p.model)
                && (self.in_play(e) || p.position.distance_squared(focus) <= keep)
            {
                kept.insert(p.model);
            }
        }
        let far: Vec<u32> = (self.models.iter())
            .filter(|(h, m)| m.is_some() && !kept.contains(*h))
            .map(|(&h, _)| h)
            .collect();
        if far.is_empty() {
            return Ok(());
        }
        let mut textures = 0;
        for h in &far {
            if let Some(Some(m)) = self.models.insert(*h, None) {
                textures += m.gpu.release(backend, materials)?.len();
            }
            self.levels.remove(h);
            self.waiting.insert(*h);
        }
        // The nearness of those waiting is taken again.
        self.changes += 1;
        eprintln!(
            "props: freed {} far models and {textures} textures only they used (none within \
             {:.0} m)",
            far.len(),
            keep.sqrt()
        );
        Ok(())
    }

    /// Whether prop `e` is in play beyond standing (knocked loose,
    /// breaking, sinking, carried, swinging, posed, animated or with parts
    /// down): its model's pieces are held, so the model isn't freed, and
    /// read again at another level it keeps its collision and breaking
    /// ([`swap_level`](Self::swap_level)).
    fn in_play(&self, e: &u32) -> bool {
        self.knocked.contains_key(e)
            || self.broken.contains_key(e)
            || self.sinking.contains_key(e)
            || self.cargo.contains_key(e)
            || self.as_body.contains(e)
            || self.material_anims.contains_key(e)
            || self.part_runners.contains_key(e)
            || self.kept_runners.contains(e)
            || self.poses.contains_key(e)
            || self.turned.contains_key(e)
            || self.swings.contains_key(e)
            || self.held.contains(e)
            || self.parts_down.contains_key(e)
            || self.island_thrown.contains_key(e)
    }

    /// Models asked of the loaders and not yet in: new ones and those read
    /// again at another level.
    fn in_flight(&self) -> usize {
        self.asked.len() + self.releveling.len()
    }

    /// The level model `hash`'s props ask for (level 3, the coarsest, when
    /// none within reach does; level 0 with [`whole_models`](Self::whole_models)).
    fn wanted_level(&self, hash: u32) -> u8 {
        if self.whole_models {
            return 0;
        }
        (self.wanted.as_ref())
            .and_then(|(_, _, w)| w.get(&hash))
            .map_or(3, |w| w.0)
    }

    /// Works out each shown prop's quality band and the level each model's
    /// props ask for: as the 360's grid job bands each object by its
    /// template's quality distances and its model's bounding radius
    /// (`HibGrid_TestCellSlots` 0x8285B030) and sets its model's level to
    /// 4 − band (`ObjModel_SetLevelTree` 0x8226D6B0). Props share a model
    /// here, so it is read at the finest level any prop within reach asks
    /// for. Bands of props whose model isn't in yet take a radius of 0.
    fn band_levels(&mut self, focus: Vec3) -> HashMap<u32, (u8, f32)> {
        let reach = self.reach * self.reach;
        let mut wanted: HashMap<u32, (u8, f32)> = HashMap::new();
        let mut bands = HashMap::with_capacity(self.shown.len());
        for (&e, p) in &self.shown {
            let to = p.position - focus;
            let q = self.quality.get(&p.template).copied().unwrap_or_default();
            let bound = match self.models.get(&p.model) {
                Some(Some(m)) => bound_of(m.gpu.bounds),
                _ => 0.0,
            };
            let band = prop_band(self.bands.get(&e).copied().unwrap_or(0), to, bound, q);
            bands.insert(e, band);
            let d = to.length_squared();
            if d > reach {
                continue;
            }
            // A model the scripts hold at a level is read at least that
            // finely (from the 360 code: `Object.AddQualityRef` adds a
            // level reference to the object's model, 0x82333050).
            let level = quality_level(band)
                .unwrap_or(3)
                .min(self.holds.get(&e).copied().unwrap_or(3));
            wanted
                .entry(p.model)
                .and_modify(|w| *w = (w.0.min(level), w.1.min(d)))
                .or_insert((level, d));
        }
        self.bands = bands;
        wanted
    }

    /// What the props draw below its finest level close to `at`
    /// ([`m2_engine::coarse_log`]); `names`: the templates', by id.
    pub fn coarse_near(
        &self,
        materials: &MaterialCache,
        names: &HashMap<u32, String>,
        physics: &Physics,
        at: Vec3,
    ) -> Vec<Coarse> {
        let mut out = Vec::new();
        for (e, p) in &self.shown {
            let Some(Some(m)) = self.models.get(&p.model) else {
                continue;
            };
            let nearest = self.nearest_drawn(physics, *e, p, m, at);
            let Some((d, lies)) = nearest.filter(|n| n.0 <= coarse_log::CLOSE) else {
                continue;
            };
            let owner = format!(
                "prop {e:08x}{} at [{:.0}, {:.0}] {d:.0} m off, read at level {}, level {} asked for",
                if p.wrecked { " (wrecked)" } else { "" },
                lies.x,
                lies.z,
                self.levels.get(&p.model).copied().unwrap_or(0),
                self.wanted_level(p.model)
            );
            let template = names.get(&p.template).map(String::as_str);
            out.extend(coarse_log::of_model(&owner, template, &m.gpu, materials));
        }
        out
    }

    /// The standing trees and plants [`draw`](Self::draw) draws large close
    /// to `eye` ([`m2_engine::close_foliage`]); those in pieces are left
    /// out.
    pub fn close_foliage(&self, physics: &Physics, eye: Vec3, frustum: &Frustum) -> Vec<Close> {
        let mut out = Vec::new();
        for (e, p) in &self.shown {
            let Some(Some(m)) = self.models.get(&p.model) else {
                continue;
            };
            if m.wind.is_none() && !self.trees.contains(&p.template) {
                continue;
            }
            let at = Mat4::from_rotation_translation(p.rotation, p.position);
            let (lo, hi) = m.gpu.bounds;
            let (d, size) = close_foliage::box_from(at, m.gpu.bounds, eye);
            let fill = close_foliage::fill(size, d);
            if fill < close_foliage::LARGE
                || !frustum.sees(
                    at.transform_point3((lo + hi) * 0.5),
                    (hi - lo).length() * 0.5,
                )
                || self.left_out(*e, m)
                || self.in_pieces(physics, *e, m).is_some()
            {
                continue;
            }
            // As `draw` has it: a wreck, or one posed otherwise, takes no
            // push.
            let swaying = m.wind.is_some()
                && self.pushed.contains(e)
                && !p.wrecked
                && !self.turned.contains_key(e)
                && !self.poses.contains_key(e);
            let leaves = match self.sways.get(e) {
                Some((_, push)) if swaying && *push > 0.0 => {
                    format!(", its swaying leaves turned by a push of {push:.2}")
                }
                _ if swaying => ", its swaying leaves shown, not turned".into(),
                _ => String::new(),
            };
            out.push(Close {
                kind: close_foliage::Kind::Model,
                id: u64::from(*e),
                fill,
                line: format!(
                    "foliage close: model {:08x} of prop {e:08x}{} at [{:.0}, {:.0}] {d:.1} m off its box, {size:.1} m across{leaves}",
                    p.model,
                    if p.wrecked { " (wrecked)" } else { "" },
                    p.position.x,
                    p.position.z,
                ),
            });
        }
        out
    }

    /// Whether [`draw`](Self::draw) leaves prop `e` out: the one skipped,
    /// or a merged batch whose members stand (or lie broken) as props of
    /// their own, which would draw them whole a second time.
    fn left_out(&self, e: u32, m: &PropModel) -> bool {
        self.skip == Some(e) || m.members.iter().any(|x| self.shown.contains_key(x))
    }

    /// Prop `e`'s pieces and where they are (`None` for one deleted) when
    /// it is knocked loose or broken: the inner `None` when it is not
    /// drawn so.
    #[allow(clippy::type_complexity)]
    fn in_pieces<'a>(
        &'a self,
        physics: &Physics,
        e: u32,
        m: &'a PropModel,
    ) -> Option<Option<(&'a Loose, Vec<Option<Mat4>>)>> {
        let (loose, pieces) = match (self.broken.get(&e), self.knocked.get(&e)) {
            (Some(pieces), _) => (m.breakup.as_deref().map(|b| &b.pieces), pieces),
            (None, Some(pieces)) => (self.loose(e), pieces),
            (None, None) => return None,
        };
        let places: Vec<Option<Mat4>> = pieces.iter().map(|&d| physics.debris_place(d)).collect();
        // A piece deleted as it hibernated is drawn as nothing (its nodes
        // squashed to a point); one knocked loose has all of its pieces
        // until it is put back.
        let whole = self.broken.contains_key(&e) || places.iter().all(Option::is_some);
        Some(loose.filter(|_| whole).map(|l| (l, places)))
    }

    /// The parts of prop `entity` gone off as objects of their own: each
    /// one's place, and the model's nodes and which of them go with it.
    fn sent_parts(
        &self,
        physics: &Physics,
        entity: u32,
        p: &Prop,
        m: &PropModel,
    ) -> Vec<(usize, Mat4, Vec<Mat4>, Vec<bool>)> {
        let Some(so) = m.sent_off.as_deref() else {
            return Vec::new();
        };
        let at = Mat4::from_rotation_translation(p.rotation, p.position);
        let bodies = (self.sent.get(&entity).into_iter().flatten())
            .filter_map(|&(_, i, id)| Some((i, physics.debris_place(id)?)));
        let points = (self.points.get(&entity).into_iter().flatten()).map(|&(_, i, at, _)| (i, at));
        (bodies.chain(points))
            .map(|(i, now)| {
                let (nodes, flying) = so.posed(i, at, now);
                (i, now, nodes, flying)
            })
            .collect()
    }

    /// How far from `at` the nearest part [`draw`](Self::draw) draws of
    /// prop `e` is, and its middle: standing, or its pieces where they lie
    /// and what is left standing of it, and its parts gone off. `None` when
    /// nothing of it is drawn.
    fn nearest_drawn(
        &self,
        physics: &Physics,
        e: u32,
        p: &Prop,
        m: &PropModel,
        at: Vec3,
    ) -> Option<(f32, Vec3)> {
        if self.left_out(e, m) {
            return None;
        }
        let placed = Mat4::from_rotation_translation(p.rotation, p.position);
        let mut found = Vec::new();
        let mut gone: Vec<bool> = Vec::new();
        for (_, _, nodes, flying) in self.sent_parts(physics, e, p, m) {
            let rest: Vec<bool> = flying.iter().map(|f| !f).collect();
            found.extend(m.gpu.nearest_piece(at, placed, &nodes, &rest, &[]));
            gone = either(&gone, Some(&flying));
        }
        match self.in_pieces(physics, e, m) {
            Some(Some((loose, places))) => {
                let places: Vec<Mat4> = (places.iter()).map(|p| p.unwrap_or(Mat4::ZERO)).collect();
                found.extend(m.gpu.nearest_piece(
                    at,
                    placed,
                    &loose.posed(placed, &places),
                    m.gpu.hidden_as(loose.breaks || p.wrecked),
                    loose.flying(),
                ));
            }
            Some(None) => {}
            None => {
                let down = self.parts_down.get(&e).filter(|_| !p.wrecked);
                let hidden = down.map_or(m.gpu.hidden_as(p.wrecked), |d| &d.hidden);
                let hidden = either(hidden, Some(&gone));
                found.extend(m.gpu.nearest_piece(at, placed, &[], &hidden, &[]));
            }
        }
        found.into_iter().min_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// The scripts' quality references now: `(object, level)` pairs; an
    /// object held more than once takes the finest.
    pub fn set_quality_holds(&mut self, holds: impl IntoIterator<Item = (u32, u8)>) {
        self.holds.clear();
        for (e, level) in holds {
            let h = self.holds.entry(e).or_insert(level);
            *h = (*h).min(level);
        }
    }

    /// Asks the loaders again for loaded models whose props now ask for
    /// another level, nearest first, within the loaders' room
    /// ([`IN_FLIGHT`]), in play or not: the 360 sets a model's level by its
    /// object's band alone (the frame update 0x8221E340, `ObjModel_SetLevelTree`
    /// 0x8226D6B0), whatever the object is doing.
    fn ask_levels(&mut self, focus: Vec3) {
        let stale = self
            .wanted
            .as_ref()
            .is_none_or(|(at, placed, _)| *placed != self.placed || at.distance(focus) > RELEVEL);
        if stale {
            let wanted = self.band_levels(focus);
            self.wanted = Some((focus, self.placed, wanted));
        }
        if self.whole_models {
            return;
        }
        let room = IN_FLIGHT.saturating_sub(self.in_flight());
        let (Some(loaders), Some((_, _, wanted)), true) = (&self.loaders, &self.wanted, room > 0)
        else {
            return;
        };
        let mut next: Vec<(u32, u8, f32)> = (self.models.iter())
            .filter(|(h, m)| m.is_some() && !self.releveling.contains(*h))
            .filter_map(|(&h, _)| {
                let &(level, d) = wanted.get(&h)?;
                (self.levels.get(&h).copied().unwrap_or(0) != level).then_some((h, level, d))
            })
            .collect();
        if next.is_empty() {
            return;
        }
        next.sort_by(|a, b| a.2.total_cmp(&b.2));
        let mut asked = Vec::new();
        for (hash, level, _) in next.into_iter().take(room) {
            if loaders.ask.send((hash, level)).is_err() {
                break;
            }
            asked.push(hash);
        }
        self.releveling.extend(asked);
    }

    /// Puts model `hash`, read again at `level`, in place of the one
    /// loaded: its geometry swapped in ([`GpuModel::swap`], the new level's
    /// textures held before the old let go, as `ResReq_SetLevel`
    /// 0x82847968 does), its collision and breaking taken from the new
    /// read, and its props' collision put up again. While a prop has it in
    /// play only what is drawn changes: the pieces in play go by the
    /// collision and breaking they came from.
    #[allow(clippy::too_many_arguments)]
    fn swap_level(
        &mut self,
        backend: &mut dyn RenderBackend,
        materials: &mut MaterialCache,
        source: &mut AssetSource<BufReader<File>>,
        physics: &mut Physics,
        hash: u32,
        level: u8,
        cpu: Decoded,
    ) -> anyhow::Result<()> {
        let mut cpu = match cpu {
            Ok((cpu, ..)) => cpu,
            Err(e) => {
                eprintln!("props: model {hash:08x} at level {level}: {e}");
                return Ok(());
            }
        };
        let users: Vec<u32> = (self.shown.iter())
            .filter(|(_, p)| p.model == hash)
            .map(|(&e, _)| e)
            .collect();
        let in_play = users.iter().any(|e| self.in_play(e));
        self.weigh(hash, &mut cpu);
        materials.load_model_textures_at(backend, source, &cpu, level)?;
        let Some(Some(m)) = self.models.get_mut(&hash) else {
            return Ok(());
        };
        if !m.gpu.swap(backend, materials, &cpu)? {
            return Ok(());
        }
        // Its textures follow its level (`ResParts_SetLevel` 0x8256E970).
        m.gpu.hold_texture_level(materials, level);
        self.levels.insert(hash, level);
        if in_play {
            return Ok(());
        }
        m.collision = cpu.collision;
        m.wreck = cpu.wreck;
        m.breakup = cpu.breakup;
        for e in users {
            if physics.has_static(StaticKey::Entity(e)) {
                physics.remove_static(StaticKey::Entity(e));
                self.unwalled.insert(e);
            }
        }
        Ok(())
    }

    /// A physics prop (`_PropPhysics`) whose model `hash` has no body that
    /// moves comes loose as one, of its template's mass.
    fn weigh(&self, hash: u32, cpu: &mut CpuModel) {
        let physics_prop = (self.shown.values())
            .filter(|p| p.model == hash)
            .find_map(|p| self.physics_props.get(&p.template).copied());
        if let (Some(c), Some(prop)) = (cpu.collision.as_mut(), physics_prop)
            && c.loose.is_none()
            && let Some(whole) = &c.whole
        {
            c.loose = Some(Arc::new(whole.weighing(prop.kg())));
        }
    }

    /// A prop was put up or taken down (or broke).
    fn changed(&mut self) {
        self.changes += 1;
        self.placed += 1;
    }

    /// For each model not yet loaded, how far (squared) its nearest shown
    /// prop is from `focus`.
    fn nearness(&self, focus: Vec3) -> HashMap<u32, f32> {
        let mut near = HashMap::new();
        for p in self.shown.values() {
            if !matches!(self.models.get(&p.model), Some(None)) {
                continue;
            }
            let d = p.position.distance_squared(focus);
            near.entry(p.model)
                .and_modify(|n: &mut f32| *n = n.min(d))
                .or_insert(d);
        }
        near
    }

    /// A model whose box is `(lo, hi)` came in: takes it into
    /// [`widest`](Self::widest).
    fn note_reach(&mut self, (lo, hi): (Vec3, Vec3)) {
        let reach = ((lo + hi) * 0.5).length() + (hi - lo).length() * 0.5;
        if reach.is_finite() {
            self.widest = self.widest.max(reach);
        }
    }

    /// Uploads model `hash`, loaded (or not), and queues the props using it
    /// for their collision ([`BuildQueue`]).
    fn upload(
        &mut self,
        backend: &mut dyn RenderBackend,
        materials: &mut MaterialCache,
        source: &mut AssetSource<BufReader<File>>,
        hash: u32,
        level: u8,
        cpu: Decoded,
    ) -> anyhow::Result<()> {
        let (mut cpu, members, gate, wind, skeleton) = match cpu {
            Ok(cpu) => cpu,
            Err(e) => {
                eprintln!("state layer model {hash:08x}: {e}");
                self.failed.insert(hash);
                return Ok(());
            }
        };
        self.weigh(hash, &mut cpu);
        self.levels.insert(hash, level);
        materials.load_model_textures_at(backend, source, &cpu, level)?;
        let mut gpu = GpuModel::upload(backend, materials, &cpu)?;
        gpu.hold_texture_level(materials, level);
        self.note_reach(gpu.bounds);
        let mut queued = Vec::new();
        if let Some(shape) = &cpu.collision {
            let mut through = Vec::new();
            for (&e, p) in self.shown.iter().filter(|(_, p)| p.model == hash) {
                if !stands(e) {
                    continue;
                }
                if through_on_island(p, shape) {
                    through.push(format!("{e:#x} (template {:08x})", p.template));
                }
                // As at every other place its collision goes up
                // ([`walled`](Self::walled)): q618h, the paradrop plane's
                // model coming in after it was shown put its collision up,
                // bodiless or not. Queued for the rebuild ([`BuildQueue`]),
                // as the 360 builds an object once its model's physics is
                // in (0x82182848), not at once.
                if self.walled(e, p) || (p.wrecked && cpu.wreck.is_some()) {
                    queued.push(e);
                }
            }
            if !through.is_empty() {
                through.sort_unstable();
                eprintln!(
                    "props: {hash:08x} has no collision of its own (no PHY2): {} placed by name \
                     kept in the way, though the island's are in nobody's way: {}",
                    through.len(),
                    through.join(", ")
                );
            }
        }
        if !members.is_empty() {
            let users: Vec<String> = (self.shown.iter())
                .filter(|(_, p)| p.model == hash)
                .map(|(e, _)| format!("{e:#x}"))
                .collect();
            let alone: Vec<String> = (members.iter())
                .filter(|m| self.shown.contains_key(m))
                .map(|m| format!("{m:#x}"))
                .collect();
            let all: Vec<String> = members.iter().map(|m| format!("{m:#x}")).collect();
            eprintln!(
                "props: {hash:08x} (put up as {}) is a merged batch of {} [{}]; shown on their \
                 own: [{}]; not drawn while any is",
                users.join(" "),
                members.len(),
                all.join(" "),
                alone.join(" ")
            );
        }
        self.models.insert(
            hash,
            Some(PropModel {
                gpu,
                collision: cpu.collision,
                wreck: cpu.wreck,
                breakup: cpu.breakup,
                sent_off: cpu.sent_off,
                members,
                gate,
                wind,
                skeleton: Some(skeleton),
            }),
        );
        for e in queued {
            self.unwalled.insert(e);
        }
        Ok(())
    }

    /// Opens or shuts gate `entity` (`Object.OpenGate`, `CloseGate`): its
    /// leaves swing or slide that way ([`m2_engine::gate`]). Swinging, it
    /// stands in nobody's way; open, its collision is its leaves' open
    /// one; shut again, its own ([`update`](Self::update)). Whether it
    /// swings: `None` when it isn't shown, `Some(false)` when its model is
    /// in and has no hinge or slide (the 360's OpenGate then has no joint to drive
    /// and does nothing), and when shutting one never opened. One whose
    /// model isn't in yet is taken to swing.
    pub fn open_gate(&mut self, physics: &mut Physics, entity: u32, open: bool) -> Option<bool> {
        let p = self.shown.get(&entity)?;
        let hinged = match self.models.get(&p.model) {
            Some(Some(m)) => m.gate.is_some(),
            _ => true,
        };
        if !hinged || (!open && !self.swings.contains_key(&entity)) {
            return Some(false);
        }
        let s = self.swings.entry(entity).or_insert(Swing { open, at: 0.0 });
        s.open = open;
        physics.remove_static(StaticKey::Entity(entity));
        Some(true)
    }

    /// How far gate `entity` is open (0 shut, 1 open), once the scripts
    /// have opened it and until it is shut again.
    pub fn gate_open(&self, entity: u32) -> Option<f32> {
        self.swings.get(&entity).map(|s| s.at)
    }

    /// Moves on `dt` seconds: what breaks apart sinks.
    pub fn advance(&mut self, dt: f32) {
        self.clock += dt;
        // Parts gone off as points fall, through anything
        // (`Ballistic_Step` 0x8218B8D0); dropped once far under (invented:
        // they are out of sight).
        for points in self.points.values_mut() {
            for (_, _, at, v) in points.iter_mut() {
                v.y -= m2_engine::DEBRIS_POINT_GRAVITY * dt;
                at.w_axis += (*v * dt).extend(0.0);
            }
        }
        for (e, points) in self.points.iter_mut() {
            let Some(p) = self.shown.get(e) else { continue };
            points.retain(|x| x.2.w_axis.y > p.position.y - POINT_DEPTH);
        }
        for b in &mut self.blasts {
            b.1 += dt;
            b.2 += 1;
        }
        self.blasts
            .retain(|b| b.1 < m2_engine::durability::PUSH_LIFE);
        for a in self.material_anims.values_mut() {
            a.advance(dt);
        }
        for (e, r) in self.part_runners.iter_mut() {
            r.advance(dt);
            self.due_sent
                .extend(r.take_sent().into_iter().map(|(n, at, k)| (*e, n, at, k)));
            let changes = r.take_changes();
            let hurts = r.take_hurts();
            if self.kept_runners.contains(e) {
                self.part_hurts
                    .extend(hurts.into_iter().map(|(s, n)| (*e, s, n)));
                if !changes.is_empty() {
                    self.due_states.push((*e, self.steps));
                }
            }
            self.part_changes
                .extend(changes.into_iter().map(|c| (*e, c)));
        }
        let kept = &self.kept_runners;
        self.part_runners
            .retain(|e, r| !r.settled() || kept.contains(e));
        // Gates swing on; a shut one stands in the way again
        // ([`update`](Self::update) puts its collision back).
        // Each at its widest leaf's pace, a quarter turn where its model
        // isn't in (invented).
        for (e, s) in self.swings.iter_mut() {
            let to = if s.open { 1.0 } else { 0.0 };
            let gate = self
                .shown
                .get(e)
                .and_then(|p| self.models.get(&p.model)?.as_ref()?.gate.as_ref());
            let was = s.at;
            s.at = match gate {
                Some(g) => g.gate.moved(s.at, to, dt),
                None => m2_engine::gate::swing(s.at, to, std::f32::consts::FRAC_PI_2, dt),
            };
            if gate.is_some() && was < 1.0 && s.at >= 1.0 {
                eprintln!("gate: {e:#x} stands open");
            }
        }
        let shut: Vec<u32> = (self.swings.iter())
            .filter(|(_, s)| !s.open && s.at <= 0.0)
            .map(|(&e, _)| e)
            .collect();
        for e in shut {
            self.swings.remove(&e);
            self.unwalled.insert(e);
        }
        for (e, s) in self.sinking.iter_mut() {
            s.time += dt;
            let bounds = self
                .shown
                .get(e)
                .and_then(|p| self.models.get(&p.model)?.as_ref())
                .map(|m| m.gpu.bounds);
            if !s.ended && bounds.is_some_and(|b| s.done(b)) {
                s.ended = true;
                if self.heard.remove(e) {
                    self.collapsed.push(*e);
                }
            }
        }
    }

    /// `entity`'s part machines, its `CreateObject`s making only what its
    /// template's keys resolve (on the 360, its `OSMParameter` of that
    /// name, else a template so named; 0x82230030).
    fn runner(
        &self,
        entity: u32,
        machines: &m2_assets::model::PartStates,
        name: impl Fn(u16) -> u32,
    ) -> m2_engine::part_runner::Runner {
        let runner = m2_engine::part_runner::Runner::new(machines, name, entity);
        if self.template_hashes.is_empty() {
            return runner;
        }
        let own = self
            .shown
            .get(&entity)
            .and_then(|p| self.create_keys.get(&p.template))
            .cloned()
            .unwrap_or_default();
        let named = self.template_hashes.clone();
        runner.with_keys(move |k| own.iter().any(|o| o.0 == k) || named.contains(&k))
    }

    /// `entity` was destroyed: its model's part machines take `message`
    /// (`DestroyMsg`, or the fire-destroy message from an explosion) and
    /// run on from there ([`m2_engine::part_runner`]). Nothing for a model
    /// with no part states.
    pub fn destroy_parts(&mut self, entity: u32, message: u32) {
        let Some(states) = self
            .shown
            .get(&entity)
            .and_then(|p| self.models.get(&p.model)?.as_ref())
            .and_then(|m| m.gpu.part_states.clone())
        else {
            return;
        };
        let (machines, names) = &*states;
        let name = |n: u16| names.get(usize::from(n)).copied().unwrap_or(0);
        let mut runner = self.runner(entity, machines, name);
        runner.deliver(message);
        self.due_sent.extend(
            runner
                .take_sent()
                .into_iter()
                .map(|(n, at, k)| (entity, n, at, k)),
        );
        self.part_changes
            .extend(runner.take_changes().into_iter().map(|c| (entity, c)));
        if !runner.settled() {
            self.part_runners.insert(entity, runner);
        }
    }

    /// Part `machine` (its node's name hash) of `entity` takes `message`
    /// (a node's `DestroyMsg` from the scripts) from the state it is in
    /// now: the part machines are run as the 360 runs them on the object
    /// (0x82289020 -> the part's state machine, [`m2_engine::part_runner`]),
    /// each part keeping its state between messages. Returns the changes
    /// it makes at once (later ones come with
    /// [`take_part_changes`](Self::take_part_changes)); none for a model
    /// with no part states or no such part.
    pub fn send_part(
        &mut self,
        entity: u32,
        machine: u32,
        message: u32,
    ) -> Vec<m2_engine::part_runner::Change> {
        if !self.part_runners.contains_key(&entity) {
            let Some(states) = self
                .shown
                .get(&entity)
                .and_then(|p| self.models.get(&p.model)?.as_ref())
                .and_then(|m| m.gpu.part_states.clone())
            else {
                return Vec::new();
            };
            let (machines, names) = &*states;
            let name = |n: u16| names.get(usize::from(n)).copied().unwrap_or(0);
            let runner = self.runner(entity, machines, name);
            self.part_runners.insert(entity, runner);
        }
        self.kept_runners.insert(entity);
        let Some(r) = self.part_runners.get_mut(&entity) else {
            return Vec::new();
        };
        r.deliver_named(machine, message);
        let hurts = r.take_hurts();
        self.part_hurts
            .extend(hurts.into_iter().map(|(s, n)| (entity, s, n)));
        self.due_sent.extend(
            r.take_sent()
                .into_iter()
                .map(|(n, at, k)| (entity, n, at, k)),
        );
        let changes = r.take_changes();
        if !changes.is_empty() {
            self.due_states.push((entity, self.steps));
            self.due_fx.extend(
                changes
                    .iter()
                    .map(|c| (entity, c.machine, c.state, self.steps)),
            );
        }
        changes
    }

    /// The damage the parts' states sent their object's other parts since
    /// last asked (`SendDamage`, [`m2_engine::part_runner::Runner::take_hurts`]):
    /// (entity, share of the part's most health, the part's node name
    /// hash). A building's slice coming down takes its neighbours with it.
    pub fn take_part_hurts(&mut self) -> Vec<(u32, f32, u32)> {
        std::mem::take(&mut self.part_hurts)
    }

    /// The props taken down ([`hide`](Self::hide)) since last asked, shown
    /// again or not: what they had been worn down by went with them.
    pub fn take_taken_down(&mut self) -> HashSet<u32> {
        std::mem::take(&mut self.taken_down)
    }

    /// Whether `entity` was taken down since that was last asked.
    pub fn was_taken_down(&self, entity: u32) -> bool {
        self.taken_down.contains(&entity)
    }

    /// Whether `entity`'s parts take messages one at a time
    /// ([`send_part`](Self::send_part)): their states, not a part's wreck,
    /// say what of it shows.
    pub fn parts_by_state(&self, entity: u32) -> bool {
        self.kept_runners.contains(&entity)
    }

    /// The parts' states changed before this step, applied: what of each
    /// prop shows is rebuilt from the states its parts are in (each
    /// state's own nodes shown and hidden, [`m2_engine::ModelParts::hidden_in_states`]),
    /// the parts with nothing of their own left shown are down, and its
    /// collision is rebuilt once for the rest. Returns the effects the
    /// states a message entered start, each with its prop (as
    /// [`state_effects`](Self::state_effects));
    /// those of states due later come with
    /// [`take_part_changes`](Self::take_part_changes).
    pub fn apply_states(&mut self, physics: &mut Physics) -> Vec<(u32, Vec<(u32, Vec3)>)> {
        self.steps += 1;
        let now = self.steps;
        let (ready, wait): (Vec<_>, Vec<_>) = std::mem::take(&mut self.due_states)
            .into_iter()
            .partition(|&(_, step)| step < now);
        self.due_states = wait;
        let (fx, wait): (Vec<_>, Vec<_>) = std::mem::take(&mut self.due_fx)
            .into_iter()
            .partition(|&(_, _, _, step)| step < now);
        self.due_fx = wait;
        let mut done = HashSet::new();
        for (e, sent) in ready {
            if !done.insert(e) {
                continue;
            }
            // Applied even once the object is wrecked: its death sends
            // its nodes' messages in the same step (0x82289F40), and the
            // 360 applies the queued states all the same.
            let Some(parts) = self.any_model_parts(e).cloned() else {
                continue;
            };
            let Some(states) = self.part_runners.get(&e).map(|r| r.states()) else {
                continue;
            };
            let m2_engine::model::StatesApplied {
                hidden,
                wrecked,
                shown,
                gone,
            } = parts.apply_states(
                |k| states.get(k).copied().flatten(),
                self.parts_down.get(&e).map(|d| d.hidden.as_slice()),
            );
            let collision_changed = self
                .parts_down
                .get(&e)
                .map_or(wrecked.contains(&true), |d| d.wrecked != wrecked);
            let down = wrecked.iter().filter(|&&w| w).count();
            self.parts_down.insert(
                e,
                PartsDown {
                    wrecked: wrecked.clone(),
                    hidden,
                },
            );
            self.changed();
            // Its physics for the parts shown, once; a wreck's own stands
            // already.
            let walled_wreck = self.shown.get(&e).is_some_and(|p| {
                let model = self.models.get(&p.model).and_then(Option::as_ref);
                p.wrecked && model.is_some_and(|m| m.wreck.is_some())
            });
            if collision_changed
                && !walled_wreck
                && !parts.meshes.is_empty()
                && let Some(p) = self.shown.get(&e)
            {
                physics.remove_static(StaticKey::Entity(e));
                if let Some(shape) = parts.collision(&wrecked) {
                    physics.add_static(StaticKey::Entity(e), &shape, p.position, p.rotation);
                }
            }
            self.applied.push(Applied {
                entity: e,
                sent,
                landed: now,
                shown,
                hidden: gone,
                down,
            });
        }
        self.send_off(physics);
        fx.into_iter()
            .map(|(e, part, state, _)| (e, self.part_effects(e, part, state)))
            .collect()
    }

    /// The parts sent off since last step made bodies of their own
    /// ([`m2_engine::SentOff`]): each starts at rest at the node its
    /// command names (the other bone, else its own) and falls, drawn
    /// where its body is and no longer on the object it left.
    fn send_off(&mut self, physics: &mut Physics) {
        for (e, node, at, key) in std::mem::take(&mut self.due_sent) {
            let Some(p) = self.shown.get(&e) else {
                continue;
            };
            let Some(sent) = self
                .models
                .get(&p.model)
                .and_then(|m| m.as_ref()?.sent_off.clone())
            else {
                continue;
            };
            if self
                .sent
                .get(&e)
                .is_some_and(|s| s.iter().any(|x| x.0 == node))
                || self
                    .points
                    .get(&e)
                    .is_some_and(|s| s.iter().any(|x| x.0 == node))
            {
                continue;
            }
            // Broken apart, it has sent this part off already: one
            // `CreateObject` makes one object (0x82230030).
            let breakup = (self.models.get(&p.model))
                .and_then(|m| m.as_ref()?.breakup.as_deref())
                .filter(|_| self.broken.contains_key(&e));
            if let Some(breakup) = breakup
                && let Some((i, ..)) = sent.piece(node, None, Mat4::IDENTITY, None)
                && sent.in_pieces_of(i, &breakup.pieces)
            {
                continue;
            }
            let placed = Mat4::from_rotation_translation(p.rotation, p.position);
            // At the bone's place as the object is drawn now, if posed.
            let posed = self
                .turned
                .get(&e)
                .or_else(|| self.poses.get(&e))
                .map(Vec::as_slice);
            let Some((i, piece, start)) = sent.piece(node, at, placed, posed) else {
                continue;
            };
            // The template the key names: the object's own parameter of
            // that name, else the template so named.
            let made = self
                .create_keys
                .get(&p.template)
                .and_then(|o| o.iter().find(|x| x.0 == key))
                .map_or(key, |x| x.1);
            let kg = self.debris_masses.get(&made).copied();
            if sent.is_point(i) {
                crate::spans::say!(
                    "props: {e:#x}'s part (node {node}) goes off as a falling point at node {}",
                    at.unwrap_or(node)
                );
                // A blast pushes the points there are in its first step;
                // here part states come a step late, so a point made in
                // the step after it still counts (inferred).
                let here = start.w_axis.truncate();
                let velocity = self
                    .blasts
                    .iter()
                    .filter(|b| b.2 <= 1)
                    .fold(Vec3::ZERO, |v, b| b.0.point(here, v));
                self.points
                    .entry(e)
                    .or_default()
                    .push((node, i, start, velocity));
                self.changed();
                continue;
            }
            let mut piece = piece.clone();
            if let Some(kg) = kg {
                piece.mass = kg;
            }
            // Every blast still going whose reach it is in pushes it once
            // (0x8215C280 takes in each new body near it for its life,
            // 0x8215CBC8 pushes it).
            let centre = start.transform_point3(piece.centre());
            let half = piece.extent() * 0.5;
            let fudge = self.debris_fudges.get(&made).copied().unwrap_or(1.0);
            let (velocity, spin) = self
                .blasts
                .iter()
                .filter(|b| centre.distance(b.0.at) - half.length() <= b.0.radius)
                .fold((Vec3::ZERO, Vec3::ZERO), |(v, w), b| {
                    let (dv, dw) = b.0.throw(centre - half, centre + half, fudge);
                    (v + dv, w + dw)
                });
            let id = physics.add_debris(&piece, start, velocity, spin);
            crate::spans::say!(
                "props: {e:#x}'s part (node {node}) goes off as an object of its own at node {} \
                 ({:.0} kg, {})",
                at.unwrap_or(node),
                piece.mass,
                if sent.is_bodied(i) {
                    "its PHY2 bodies"
                } else {
                    "a box"
                }
            );
            self.sent.entry(e).or_default().push((node, i, id));
            self.sent_as.insert(id, made);
            self.changed();
        }
    }

    /// The `Crusher` `DamageModifier` of the template loose body `body`
    /// goes as, if a prop's and that template carries one
    /// ([`m2_engine::crush`]; from #743):
    ///
    /// - a part its states sent off: the template its `CreateObject`
    ///   names (the object's `OSMParameter` of that key, else the
    ///   template so named);
    /// - a piece of a prop broken apart all at once: the prop's
    ///   `DebrisTemplate` (inferred: what its state machine makes its
    ///   debris as);
    /// - a prop knocked loose whole: its own template (it is the object
    ///   itself, moving).
    pub fn crusher_of(&self, body: DebrisId) -> Option<f32> {
        let (by_id, by_name) = &self.crushers;
        if let Some(made) = self.sent_as.get(&body) {
            return by_name.get(made).copied();
        }
        let template = |e: &u32| self.shown.get(e).map(|p| p.template);
        if let Some((e, _)) = self.broken.iter().find(|(_, v)| v.contains(&body)) {
            let debris = m2_assets::model::DEBRIS_TEMPLATE;
            let made = template(e)
                .and_then(|t| self.create_keys.get(&t))
                .and_then(|o| o.iter().find(|x| x.0 == debris))
                .map_or(debris, |x| x.1);
            return by_name.get(&made).copied();
        }
        self.knocked
            .iter()
            .find(|(_, v)| v.contains(&body))
            .and_then(|(e, _)| by_id.get(&template(e)?).copied())
    }

    /// The parts' states applied since last asked
    /// ([`apply_states`](Self::apply_states)).
    pub fn take_applied(&mut self) -> Vec<Applied> {
        std::mem::take(&mut self.applied)
    }

    /// The part machines' changes since last asked ([`destroy_parts`]).
    ///
    /// [`destroy_parts`]: Self::destroy_parts
    pub fn take_part_changes(&mut self) -> Vec<(u32, m2_engine::part_runner::Change)> {
        std::mem::take(&mut self.part_changes)
    }

    /// Plays material animation `anim` on `entity` (the scripts'
    /// `Object.PlayMaterialAnimation`), in place of any it played.
    pub fn play_material_animation(
        &mut self,
        entity: u32,
        anim: m2_assets::material_animation::MaterialAnimation,
        looped: bool,
    ) {
        self.material_anims
            .insert(entity, m2_engine::material_anim::Playing::new(anim, looped));
    }

    /// `entity` was heard coming down as a building: its collapse's end
    /// will be told ([`take_collapsed`](Self::take_collapsed)).
    pub fn heard_collapse(&mut self, entity: u32) {
        self.heard.insert(entity);
    }

    /// Those whose collapse ended (their walls all under) since last
    /// asked: as a building's `CollapseState` is left (inferred: its
    /// collapse animation's end is read as the state's).
    pub fn take_collapsed(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.collapsed)
    }

    /// Draws those `frustum` may see within their reach of `eye`, as the
    /// island's props are drawn: each no further than [`PROP_SIZES`] times
    /// its size, nor than `limit`; those knocked loose or broken apart with
    /// their pieces where `physics` has them.
    pub fn draw(
        &self,
        backend: &mut dyn RenderBackend,
        queue: &mut DrawQueue,
        physics: &Physics,
        eye: Vec3,
        frustum: &Frustum,
        limit: f32,
    ) -> Result<(), m2_render::BackendError> {
        for (e, p) in &self.shown {
            let Some(Some(m)) = self.models.get(&p.model) else {
                continue;
            };
            if self.left_out(*e, m) {
                continue;
            }
            // Its material animation's values, or its materials as they
            // are (the model is shared by every prop of it).
            if !self.material_anims.is_empty() {
                let surfaces = self
                    .material_anims
                    .get(e)
                    .map(m2_engine::material_anim::Playing::surfaces)
                    .unwrap_or_default();
                m.gpu.set_surfaces(&surfaces);
            }
            let moved = self.in_pieces(physics, *e, m);
            // Its parts gone off as objects of their own: drawn where their
            // bodies are, and not on it.
            let gone = self.draw_sent(queue, physics, (*e, p, m), (eye, limit));
            queue.moved(false);
            if let Some(moved) = moved {
                let Some((loose, places)) = moved else {
                    continue;
                };
                let near = places
                    .iter()
                    .flatten()
                    .any(|at| at.w_axis.truncate().distance(eye) <= limit);
                if near {
                    let places: Vec<Mat4> =
                        places.iter().map(|p| p.unwrap_or(Mat4::ZERO)).collect();
                    let placed = Mat4::from_rotation_translation(p.rotation, p.position);
                    let nodes = loose.posed(placed, &places);
                    let flying = loose.flying();
                    self.draw_sinking(queue, *e, m, placed);
                    let wrecked = loose.breaks || p.wrecked;
                    queue.place("prop", u64::from(*e), &places);
                    match self.parts {
                        Parts::All => m.gpu.draw_moved(queue, placed, &nodes, wrecked, flying),
                        Parts::Rest => m.gpu.draw_moved(queue, placed, &nodes, wrecked, &[]),
                        Parts::Pieces => m.gpu.draw_flying(queue, placed, &nodes, flying),
                    }
                }
                continue;
            }
            let (lo, hi) = m.gpu.bounds;
            let size = (hi - lo).length();
            let reach = (size * PROP_SIZES).min(limit);
            let centre = p.position + p.rotation * ((lo + hi) * 0.5);
            if centre.distance_squared(eye) > reach * reach || !frustum.sees(centre, size * 0.5) {
                continue;
            }
            let at = Mat4::from_rotation_translation(p.rotation, p.position);
            queue.place("prop", u64::from(*e), &[at]);
            // A gate the scripts opened or shut, as far open as it is.
            let swung = (self.swings.get(e).zip(m.gate.as_ref()))
                .filter(|_| !p.wrecked)
                .map(|(s, g)| g.gate.nodes(s.at));
            let switched = self.switched.get(e).zip(m.skeleton.as_deref());
            match (
                swung
                    .as_ref()
                    .or(self.turned.get(e).filter(|_| !p.wrecked))
                    .or(self.poses.get(e).filter(|_| !p.wrecked)),
                self.parts_down.get(e),
            ) {
                (Some(nodes), _) => m.gpu.draw_moved(queue, at, nodes, false, &[]),
                // Some parts broken, the rest standing; a tree's wind
                // parts showing one set of the two; the parts a script
                // switched as they are.
                (None, down)
                    if !p.wrecked && (down.is_some() || m.wind.is_some() || switched.is_some()) =>
                {
                    // What its state hides (its intact set when no part
                    // is down), and the wind set it isn't showing.
                    let mut base = down.map_or_else(|| m.gpu.hidden_now(), |d| d.hidden.clone());
                    if let Some((s, skel)) = switched {
                        s.hide(skel, &mut base);
                    }
                    let pushed = self.pushed.contains(e);
                    let hidden: Vec<bool> = match &m.wind {
                        Some(w) => {
                            let w = w.hidden(pushed);
                            (0..base.len().max(w.len()))
                                .map(|k| {
                                    base.get(k).copied().unwrap_or(false)
                                        || w.get(k).copied().unwrap_or(false)
                                })
                                .collect()
                        }
                        None => base,
                    };
                    let hide = either(&hidden, gone.as_deref());
                    // The swaying set, skinned to the record's bones,
                    // turned by its wind track while pushed.
                    let posed = m.wind.as_ref().and_then(|w| w.skeleton.as_ref());
                    match (posed, self.sways.get(e)) {
                        (Some(skel), Some((sway, push))) if pushed && *push > 0.0 => {
                            let pose = sway.pose(skel, *push);
                            let nodes = skel.model_matrices(&pose);
                            let skin = skel.skin_matrices(&pose);
                            m.gpu
                                .draw_posed_as(backend, queue, at, &nodes, &skin, Some(&hide))?;
                        }
                        _ => match switched.and_then(|(s, k)| Some((k, s.pose(k)?))) {
                            // A bone turning on its own (a tower's):
                            // in another place each frame.
                            Some((skel, pose)) => {
                                queue.moved(true);
                                let nodes = skel.model_matrices(&pose);
                                let skin = skel.skin_matrices(&pose);
                                m.gpu.draw_posed_as(
                                    backend,
                                    queue,
                                    at,
                                    &nodes,
                                    &skin,
                                    Some(&hide),
                                )?;
                            }
                            None => m.gpu.draw_hiding(queue, at, &hide),
                        },
                    }
                }
                _ => match &gone {
                    Some(g) => {
                        m.gpu
                            .draw_hiding(queue, at, &either(m.gpu.hidden_as(p.wrecked), Some(g)))
                    }
                    None => m.gpu.draw_as(queue, at, p.wrecked),
                },
            }
            self.draw_sinking(queue, *e, m, at);
        }
        queue.moved(false);
        Ok(())
    }

    /// The weapon models the shown props carry at their hardpoints (the
    /// receiver and barrel on an emplaced gun's tripod, manned or not):
    /// each one's prop, its place among that prop's, its model and where it
    /// stands (world). Those of props `frustum` may see within their reach
    /// of `eye`, as [`draw`](Self::draw) draws them.
    ///
    /// From the template data: an emplaced gun's own model is its mount
    /// alone; the weapon it `PhysicalLink`s has a model of its own (the
    /// heavy machine gun's, the recoilless rifle's and the grenade
    /// launcher's tripods are one model with three weapons), linked with no
    /// offset. One whose linked weapon names no model (the ZU-23) has its
    /// barrel in its own. From the 360 code: a spawned template's links are
    /// spawned with it as objects of their own (0x82408C30), whoever is at
    /// the gun, and placed on their parent's posed bones
    /// (`LinkPlace_Children` 0x8225D6E8), so the weapon turns with the
    /// turret. Invented, as for vehicles' (`docs/fidelity/GAPS.md`): one
    /// wrecked or broken apart shows none.
    pub fn linked_weapons(
        &self,
        physics: &Physics,
        arms: &m2_engine::weapons::Arms,
        eye: Vec3,
        frustum: &Frustum,
        limit: f32,
    ) -> Vec<(u32, usize, u32, Mat4)> {
        let mut out = Vec::new();
        for (&e, p) in &self.shown {
            let Some(arm) = arms.armaments.get(&p.template) else {
                continue;
            };
            let Some(Some(m)) = self.models.get(&p.model) else {
                continue;
            };
            if p.wrecked || self.broken.contains_key(&e) || self.left_out(e, m) {
                continue;
            }
            let mut at = Mat4::from_rotation_translation(p.rotation, p.position);
            // Knocked loose, or a body of its own: where its body has it.
            if let Some(pieces) = self.in_pieces(physics, e, m) {
                let Some((loose, places)) = pieces else {
                    continue;
                };
                let (Some(&start), Some(&Some(now)), false) =
                    (loose.starts(at).first(), places.first(), loose.breaks)
                else {
                    continue;
                };
                at = now * start.inverse() * at;
            }
            let (lo, hi) = m.gpu.bounds;
            let size = (hi - lo).length();
            let centre = at.transform_point3((lo + hi) * 0.5);
            // Its weapon stands out of its box: seen by twice its radius.
            if centre.distance(eye) > (size * PROP_SIZES).min(limit) || !frustum.sees(centre, size)
            {
                continue;
            }
            let turned = self.turned.get(&e);
            let mut used: Vec<usize> = Vec::new();
            for mount in &arm.mounts {
                let Some(model) = arms.weapons.get(&mount.weapon).and_then(|w| w.model) else {
                    continue;
                };
                let nodes = &m.gpu.hardpoints;
                let Some(k) = nodes.iter().position(|n| n.0 == mount.hardpoint) else {
                    continue;
                };
                // Some templates list one link twice (the grenade
                // launcher's): one weapon to a hardpoint.
                if used.contains(&k) {
                    continue;
                }
                let node = turned.and_then(|t| t.get(k)).unwrap_or(&nodes[k].1);
                out.push((e, used.len(), model, at * *node));
                used.push(k);
            }
        }
        out
    }

    /// Draws the parts of `entity` gone off as objects of their own where
    /// their bodies are, those within `limit` of `eye`; gives which nodes
    /// they are drawn with, `None` without any.
    fn draw_sent(
        &self,
        queue: &mut DrawQueue,
        physics: &Physics,
        (entity, p, m): (u32, &Prop, &PropModel),
        (eye, limit): (Vec3, f32),
    ) -> Option<Vec<bool>> {
        let at = Mat4::from_rotation_translation(p.rotation, p.position);
        let mut gone: Option<Vec<bool>> = None;
        for (i, now, nodes, flying) in self.sent_parts(physics, entity, p, m) {
            if now.w_axis.truncate().distance(eye) <= limit {
                queue.place("prop part", u64::from(entity) << 32 | i as u64, &[now]);
                m.gpu.draw_flying(queue, at, &nodes, &flying);
            }
            let g = gone.get_or_insert_with(|| vec![false; flying.len()]);
            for (g, f) in g.iter_mut().zip(flying) {
                *g |= f;
            }
        }
        gone
    }

    /// Draws `entity`'s intact walls going down, if they are on their way.
    fn draw_sinking(&self, queue: &mut DrawQueue, entity: u32, m: &PropModel, placed: Mat4) {
        if let Some(s) = self.sinking.get(&entity)
            && !s.done(m.gpu.bounds)
        {
            m.gpu.draw_sinking(queue, placed, s.place(m.gpu.bounds));
        }
    }
}

/// How far under its object a part gone off as a falling point is
/// dropped (m): invented, as the 360's points fall on until their object
/// goes.
const POINT_DEPTH: f32 = 50.0;

/// Per node, hidden by `a` or by `b` (the parts gone off as objects of
/// their own, [`Props::send_off`]).
fn either(a: &[bool], b: Option<&[bool]>) -> Vec<bool> {
    let b = b.unwrap_or(&[]);
    (0..a.len().max(b.len()))
        .map(|k| a.get(k).copied().unwrap_or(false) || b.get(k).copied().unwrap_or(false))
        .collect()
}

/// Whether prop `entity`'s model's collision stands in the way while it
/// stands: not for one of the island's objects put up only to come down
/// ([`crate::destruct::adopted`]), whose collision is already gone.
fn stands(entity: u32) -> bool {
    !crate::destruct::adopted(entity)
}

/// Whether prop `p`'s collision, `shape`, is a stand-in cut from its
/// model's drawn triangles for one placed by name (its model has no
/// `PHY2`): the island's such are in nobody's way ([`m2_engine::World`]
/// puts none up for them). A state layer's are kept in the way and only
/// logged until a census of the models without `PHY2` shows the island's
/// rule holds for them too: an outpost's sandbags and walls, or a
/// mission's gate, may be among them.
fn through_on_island(p: &Prop, shape: &CollisionShape) -> bool {
    p.named && shape.stand_in
}

/// How a building's intact walls go down as it collapses, as its
/// template's `BuildingCollapseAnim` has it (`SinkAccel` 2.5,
/// `SinkSpeedMax` -1, no limit, `LeanAngleMin` 8 and `LeanAngleMax` 10):
/// round D6 read the part states of five buildings. A building's
/// `CollapseState` shows its wreck and starts that animation on its intact
/// node (`StartAnim` .. `CollapseAnim`), which goes into the ground ever
/// faster (this many metres a second more each second), leaning over as
/// it goes to between the least and the most (degrees), away from the
/// blast; its `DestroyedState` shows the wreck, which nothing hides or
/// moves after (no timer, no `Kill`), and one loaded destroyed shows the
/// wreck alone. A gate has no such animation: its wreck simply shows, and
/// the Xbox 360 video keeps its arch standing after the bomb. How far the
/// walls lean on the way down, as a share of the way under, is inferred.
/// Whether an object at `at` whose template's `HibernationControl`
/// `Distance` is `distance` has hibernated, the player at `focus`: past
/// 1.2 x its `Distance` plus 7 m, flat, as an awake object goes to sleep
/// ([`m2_engine::population::hibernation_awake`]). From the 360 code: a
/// broken-off piece is an object of its model's `DebrisTemplate` made as
/// its prop breaks (0x82230030), not placed in the level, and a spawned
/// object whose template has `Flags` is deleted as it hibernates
/// (0x823FF5C0); every debris template has it (from samples).
fn piece_hibernates(at: Vec3, focus: Vec3, distance: f32) -> bool {
    let flat = (at - focus).with_y(0.0).length();
    !m2_engine::population::hibernation_awake(true, flat, distance)
}

const SINK_ACCEL: f32 = 2.5;
const LEAN_LEAST: f32 = 8.0;
const LEAN_MOST: f32 = 10.0;

/// A building's intact walls going down ([`SINK_ACCEL`]).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Sinking {
    /// Seconds since it broke.
    time: f32,
    /// How far over it leans once under, radians, and about which axis
    /// (model space, level).
    lean: f32,
    axis: Vec3,
    /// Whether its end has been told ([`Props::take_collapsed`]).
    ended: bool,
}

impl Sinking {
    /// Going down from now, the model placed at `placed` with its box
    /// `bounds`, leaning across its line away from a blast at `from`
    /// (either way for one on its line).
    fn from(entity: u32, placed: Mat4, (lo, hi): (Vec3, Vec3), from: Vec3) -> Self {
        let middle = placed.transform_point3((lo + hi) * 0.5);
        let off = (middle - from).dot(placed.z_axis.truncate());
        let side = if off.abs() > 0.3 {
            off.signum()
        } else if scatter(entity, 0) < 0.0 {
            -1.0
        } else {
            1.0
        };
        let lean = LEAN_LEAST + (LEAN_MOST - LEAN_LEAST) * (scatter(entity, 1) + 0.5);
        Self {
            time: 0.0,
            lean: lean.to_radians(),
            // Its top goes along `side` of its z.
            axis: Vec3::X * side,
            ended: false,
        }
    }

    /// Already down (one found broken, or one with nothing to sink).
    fn under() -> Self {
        Self {
            time: f32::INFINITY,
            lean: 0.0,
            axis: Vec3::X,
            ended: false,
        }
    }

    /// How far down it is now (metres), at most its height (`bounds`).
    fn depth(&self, (lo, hi): (Vec3, Vec3)) -> f32 {
        let height = (hi.y - lo.y).max(0.0);
        let depth = 0.5 * SINK_ACCEL * self.time * self.time;
        if depth.is_nan() {
            height
        } else {
            depth.min(height)
        }
    }

    /// Whether it is all under the ground.
    fn done(&self, bounds: (Vec3, Vec3)) -> bool {
        self.depth(bounds) >= (bounds.1.y - bounds.0.y).max(0.0)
    }

    /// Where the intact walls, their box `bounds`, are now, in the model's
    /// own space: sunk, and leaning by as much of its lean as of the way
    /// under they have gone.
    fn place(&self, (lo, hi): (Vec3, Vec3)) -> Mat4 {
        let depth = self.depth((lo, hi));
        let height = (hi.y - lo.y).max(1e-3);
        let pivot = Vec3::new((lo.x + hi.x) * 0.5, lo.y, (lo.z + hi.z) * 0.5);
        let lean = self.lean * depth / height;
        Mat4::from_translation(pivot - Vec3::Y * depth)
            * Mat4::from_axis_angle(self.axis, lean)
            * Mat4::from_translation(-pivot)
    }
}

/// A piece that starts in the ground (a gate's footings) is lifted out
/// of it as it breaks, under the flash, by at most this much (metres):
/// one left in it sticks there.
const UNBURY_MOST: f32 = 4.0;

/// A piece's own body's tonnes, half its box's diagonal (metres), and
/// whether it is too small for a body.
type PieceSize = (f32, f32, bool);

/// Throws `breakup`'s pieces, the model placed at `placed`, as `blast`
/// pushes each ([`BlastPush::throw`], by its own box, the 360 code's),
/// `scale` times as fast, each lifted out of the ground it starts in.
/// `None` (nothing thrown) without a blast.
fn throw(
    physics: &mut Physics,
    entity: u32,
    breakup: &Breakup,
    sizes: &[PieceSize],
    placed: Mat4,
    blast: Option<BlastPush>,
    scale: f32,
) -> Option<Vec<DebrisId>> {
    let push = blast?;
    let loose = &breakup.pieces;
    let pieces = loose
        .pieces
        .iter()
        .zip(loose.starts(placed))
        .zip(sizes)
        .map(|((piece, at), &(tonnes, ..))| {
            let corners = corners(at, piece);
            let lift = Mat4::from_translation(Vec3::Y * buried(physics, &corners));
            let (velocity, spin) = launch(&corners, push, scale);
            physics.add_rubble(piece, lift * at, velocity, spin, entity, tonnes)
        })
        .collect();
    Some(pieces)
}

/// Sends `breakup`'s pieces, the model placed at `placed`, on at
/// `velocity` (m/s) turning at `spin` (radians a second), as a vehicle
/// sends on what it knocks loose: no blast throws them. Each is lifted out
/// of the ground it starts in, as [`throw`] lifts them.
/// `breakup` with each piece weighing `kg` (its template's debris, as
/// [`Props::piece_mass`] holds it), or as it is.
fn weighed(breakup: &Breakup, kg: Option<f32>) -> std::borrow::Cow<'_, Breakup> {
    let Some(kg) = kg else {
        return std::borrow::Cow::Borrowed(breakup);
    };
    let mut pieces = breakup.pieces.clone();
    for p in &mut pieces.pieces {
        p.mass = kg;
    }
    pieces.mass = kg * pieces.pieces.len() as f32;
    std::borrow::Cow::Owned(Breakup {
        pieces,
        points: breakup.points.clone(),
    })
}

fn knock_on(
    physics: &mut Physics,
    entity: u32,
    breakup: &Breakup,
    sizes: &[PieceSize],
    placed: Mat4,
    velocity: Vec3,
    spin: Vec3,
) -> Vec<DebrisId> {
    let loose = &breakup.pieces;
    loose
        .pieces
        .iter()
        .zip(loose.starts(placed))
        .zip(sizes)
        .map(|((piece, at), &(tonnes, ..))| {
            let lift = Mat4::from_translation(Vec3::Y * buried(physics, &corners(at, piece)));
            physics.add_rubble(piece, lift * at, velocity, spin, entity, tonnes)
        })
        .collect()
}

/// The corners of `piece`'s box, its node placed at `at`.
fn corners(at: Mat4, piece: &m2_engine::LoosePiece) -> [Vec3; 8] {
    let (centre, half) = (piece.centre(), piece.extent() * 0.5);
    std::array::from_fn(|k| {
        let pick = |bit: usize| if k & bit == 0 { -1.0 } else { 1.0 };
        at.transform_point3(centre + half * Vec3::new(pick(1), pick(2), pick(4)))
    })
}

/// The world box round the model box `lo` to `hi` placed at `at`.
pub(crate) fn box_around(at: Mat4, (lo, hi): (Vec3, Vec3)) -> (Vec3, Vec3) {
    (0..8)
        .map(|i| {
            at.transform_point3(Vec3::new(
                if i & 1 == 0 { lo.x } else { hi.x },
                if i & 2 == 0 { lo.y } else { hi.y },
                if i & 4 == 0 { lo.z } else { hi.z },
            ))
        })
        .fold((Vec3::MAX, Vec3::MIN), |(a, b), c| (a.min(c), b.max(c)))
}

/// The middle of a box with these `corners`.
fn box_middle(corners: &[Vec3; 8]) -> Vec3 {
    corners.iter().sum::<Vec3>() / 8.0
}

/// How far (metres) a box with these `corners` starts in the island's
/// ground: its lowest corner's depth under the highest ground beneath its
/// four lowest corners and its middle, at most [`UNBURY_MOST`].
fn buried(physics: &Physics, corners: &[Vec3; 8]) -> f32 {
    let (bottom, top) = corners
        .iter()
        .fold((f32::MAX, f32::MIN), |(a, b), c| (a.min(c.y), b.max(c.y)));
    let mut low = *corners;
    low.sort_by(|a, b| a.y.total_cmp(&b.y));
    let reach = top - bottom + UNBURY_MOST + 2.0;
    low[..4]
        .iter()
        .copied()
        .chain([box_middle(corners)])
        .filter_map(|c| physics.island_below(c.with_y(top + 1.0), reach))
        .map(|ground| ground - bottom)
        .fold(0.0, f32::max)
        .min(UNBURY_MOST)
}

/// How a piece of a model broken apart, its box's `corners` as it starts,
/// goes as `push` pushes it ([`BlastPush::throw`] of its world box),
/// `scale` times as fast: its velocity (m/s) and spin (radians a second).
fn launch(corners: &[Vec3; 8], push: BlastPush, scale: f32) -> (Vec3, Vec3) {
    let (lo, hi) = corners
        .iter()
        .fold((Vec3::MAX, Vec3::MIN), |(a, b), &c| (a.min(c), b.max(c)));
    let (velocity, spin) = push.throw(lo, hi, 1.0);
    (velocity * scale, spin * scale)
}

/// A number from -0.5 to 0.5 for piece `i`, `k`th of its kind: the same
/// every time, different for each.
fn scatter(i: u32, k: u32) -> f32 {
    let x = i.wrapping_mul(0x9e37_79b9) ^ k.wrapping_mul(0x85eb_ca6b);
    let x = (x ^ (x >> 15)).wrapping_mul(0x2c1b_3c6d);
    ((x ^ (x >> 12)) & 0xffff) as f32 / 65535.0 - 0.5
}

impl Loaders {
    /// Starts [`LOADERS`] threads, each reading `install` on its own and
    /// decoding the models (with their collision) asked of it.
    fn start(install: &Install) -> Self {
        let (ask, asked) = channel::<(u32, u8)>();
        let asked = Arc::new(Mutex::new(asked));
        let (tx, done) = channel();
        for _ in 0..LOADERS {
            let (install, asked, tx) = (install.clone(), asked.clone(), tx.clone());
            std::thread::spawn(move || {
                let mut source = install.open_loader().map_err(|e| e.to_string());
                loop {
                    // Held only while waiting for the next ask.
                    let next = match asked.lock() {
                        Ok(asked) => asked.recv(),
                        Err(_) => return,
                    };
                    // The game has quit.
                    let Ok((m, level)) = next else {
                        return;
                    };
                    // One model that can't be read (even one that panics)
                    // doesn't hold up the rest.
                    let cpu = match &mut source {
                        Ok(source) => std::panic::catch_unwind(AssertUnwindSafe(|| {
                            source
                                .model_at(m, level)
                                .and_then(|data| {
                                    let mut cpu = CpuModel::from_data(&data, 0)?;
                                    let parsed = data.parse()?;
                                    // Its pieces' bodies are the model's own `PHY2`'s.
                                    let phy2 = m2_assets::ucfx::Ucfx::parse(&data.base)
                                        .ok()
                                        .and_then(|u| u.top_level(*b"PHY2"));
                                    cpu.breakup = Breakup::of(&parsed, phy2, 0).map(Arc::new);
                                    cpu.wreck =
                                        CollisionShape::for_wreck(&parsed, phy2).map(Arc::new);
                                    cpu.sent_off =
                                        CpuModel::sent_off_of(&data, &parsed, 0).map(Arc::new);
                                    cpu.decode_textures_at(source, MODEL_TEXTURE_WIDTH, level);
                                    // A merged batch is in no one's way: its
                                    // members are, as their own props (the
                                    // island's batches are the same).
                                    let mut members = Vec::new();
                                    if parsed.info.flags & ModelInfo::FLAG_TINY != 0 {
                                        cpu.collision = None;
                                        members = parsed.tiny_members();
                                    }
                                    // Its leaves, from its
                                    // `PHY2` constraints.
                                    let ucfx = m2_assets::Ucfx::parse(&data.base).ok();
                                    let phy2 = ucfx.as_ref().and_then(|u| u.top_level(*b"PHY2"));
                                    let gate = phy2
                                        .and_then(|d| m2_assets::physics::Physics::parse(d).ok())
                                        .and_then(|p| {
                                            let skeleton = m2_engine::anim::Skeleton::from_nodes(
                                                &parsed.nodes,
                                            );
                                            Gate::of(&skeleton, &p)
                                        })
                                        .map(|gate| GateModel {
                                            open: CollisionShape::for_model_posed(
                                                &parsed,
                                                phy2,
                                                0,
                                                &gate.nodes(1.0),
                                            ),
                                            gate,
                                        });
                                    // Its wind parts' two sets, if it has them.
                                    let wind = Wind::of(&parsed);
                                    let skeleton = Arc::new(m2_engine::anim::Skeleton::from_nodes(
                                        &parsed.nodes,
                                    ));
                                    Ok((cpu, members, gate, wind, skeleton))
                                })
                                .map_err(|e| e.to_string())
                        }))
                        .unwrap_or_else(|_| Err("panicked while decoding".to_owned())),
                        Err(e) => Err(e.clone()),
                    };
                    if tx.send((m, level, cpu)).is_err() {
                        return;
                    }
                }
            });
        }
        Self { ask, done }
    }
}

#[cfg(test)]
mod tests {
    /// An emplaced gun's receiver and barrel are its linked weapon's own
    /// model: drawn on its hardpoint, manned or not, turned with its
    /// turret, moved with its body; not on a wreck (PmcCon031, playtest of
    /// 2026-12-24: shields, tripod and cradle, but no gun).
    #[test]
    fn an_emplaced_gun_carries_its_weapons_model() {
        use m2_engine::weapons::{Armament, Arms, Mount};
        const GUN: u32 = 0x8000_0010;
        const CRATE: u32 = 0x8000_0011;
        const HARDPOINT: u32 = 0x59db_5579;
        let mut weapon = crate::combat::tests::gun(7, 100, false);
        weapon.model = Some(0xbb03);
        let mount = Mount {
            link: 1,
            weapon: 7,
            hardpoint: HARDPOINT,
        };
        // Listed twice, as the grenade launcher's template does.
        let arm = Armament {
            mounts: vec![mount, mount],
            ..Armament::default()
        };
        let mut arms = Arms::default();
        arms.weapons.insert(7, weapon);
        arms.armaments.insert(GUN, arm);

        let mut physics = Physics::new();
        let mut props = Props::default();
        let at = Vec3::new(10.0, 50.0, 0.0);
        let up = Mat4::from_translation(Vec3::Y);
        for (e, t, at) in [
            (1, GUN, at),
            (2, CRATE, at + Vec3::Z * 20.0),
            (3, GUN, at + Vec3::X * 900.0),
        ] {
            props.show_mount_for_test(&mut physics, e, at, t, (HARDPOINT, up));
        }
        let seen = |props: &Props, physics: &Physics| {
            let all = Frustum::everything();
            props.linked_weapons(physics, &arms, at, &all, 200.0)
        };
        // Nobody at it; the crate has none, the far one is out of reach.
        let place = Mat4::from_translation(at);
        assert_eq!(seen(&props, &physics), [(1, 0, 0xbb03, place * up)]);
        // Its turret turned: the weapon with it.
        let turn = Mat4::from_rotation_y(1.0) * up;
        props.set_turned(1, Some(vec![Mat4::IDENTITY, turn]));
        assert_eq!(seen(&props, &physics), [(1, 0, 0xbb03, place * turn)]);
        props.set_turned(1, None);
        // Knocked loose: where its body has got to.
        assert!(props.knock(&mut physics, 1, Vec3::X * 10.0, Vec3::ZERO, true));
        for _ in 0..30 {
            physics.step(1.0 / 60.0);
        }
        let body = props.loose_places(&physics)[0].1;
        assert!(body.distance(at) > 2.0, "{body}");
        let moved = seen(&props, &physics);
        let off = moved[0].3.w_axis.truncate().distance(body);
        assert!((off - 1.0).abs() < 1e-2, "{off} m off its body");
        // Wrecked: none.
        props.shown.get_mut(&1).unwrap().wrecked = true;
        assert!(seen(&props, &physics).is_empty());
    }

    #[test]
    fn a_broken_off_piece_hibernates_past_its_distance_and_a_margin() {
        let focus = Vec3::new(10.0, 0.0, 0.0);
        // 1.2 x 75 + 7 = 97 m, flat: height doesn't count.
        assert!(!super::piece_hibernates(
            Vec3::new(10.0, 50.0, 96.9),
            focus,
            75.0
        ));
        assert!(super::piece_hibernates(
            Vec3::new(10.0, 0.0, 97.1),
            focus,
            75.0
        ));
        assert!(super::piece_hibernates(
            Vec3::new(-90.0, 0.0, 0.0),
            focus,
            75.0
        ));
    }

    /// A burning tree's canopies share their state's name: one entering it
    /// starts its own fire, not all of theirs (#1522: five canopies started
    /// 25 fires, and their sound 25 times at one spot).
    #[test]
    fn a_part_entering_a_state_starts_its_own_effects_alone() {
        const BURNS: u32 = 0x4c88_281b;
        let mut gpu = crate::npc::tests::empty_model();
        gpu.state_fx = Arc::new(
            (1..=5)
                .map(|part| m2_engine::StateFx {
                    part,
                    state: BURNS,
                    effect: 0x100 + part,
                    at: Some(Vec3::new(part as f32, 0.0, 0.0)),
                })
                .collect(),
        );
        let mut props = Props::default();
        props.shown.insert(
            1,
            Prop {
                model: 7,
                position: Vec3::new(30.0, 0.0, 0.0),
                rotation: Quat::IDENTITY,
                wrecked: false,
                template: 0,
                named: false,
                preset: Default::default(),
            },
        );
        props.models.insert(
            7,
            Some(PropModel {
                gpu,
                collision: None,
                wreck: None,
                breakup: None,
                sent_off: None,
                members: Vec::new(),
                gate: None,
                wind: None,
                skeleton: None,
            }),
        );
        assert_eq!(
            props.part_effects(1, 3, BURNS),
            [(0x103, Vec3::new(33.0, 0.0, 0.0))]
        );
        let all: usize = (1..=5).map(|p| props.part_effects(1, p, BURNS).len()).sum();
        assert_eq!(all, 5);
        assert_eq!(props.state_effects(1, BURNS).len(), 5);
    }

    /// A plant at the camera is named, with its leaves pushed or not; what
    /// is no plant, or stands off, is not.
    #[test]
    fn a_plant_large_at_the_camera_is_named() {
        let physics = Physics::new();
        let mut props = Props::default();
        props.show_for_test(1, Vec3::new(2.0, 0.0, 0.0));
        let model = props.shown[&1].model;
        let m = props.models.get_mut(&model).unwrap().as_mut().unwrap();
        m.gpu.bounds = (Vec3::new(-1.0, 0.0, -1.0), Vec3::new(1.0, 3.0, 1.0));
        let everything = Frustum::everything();
        let named = |props: &Props, eye| -> Vec<String> {
            (props.close_foliage(&physics, eye, &everything).into_iter())
                .map(|c| c.line)
                .collect()
        };
        assert!(named(&props, Vec3::Y).is_empty());
        props.trees.insert(0);
        let line = "foliage close: model 7e570001 of prop 00000001 at [2, 0] 1.0 m off its box, \
                    3.0 m across";
        assert_eq!(named(&props, Vec3::Y), [line]);
        // Pushed, but without wind parts.
        props.pushed.insert(1);
        assert_eq!(named(&props, Vec3::Y), [line]);
        let m = props.models.get_mut(&model).unwrap().as_mut().unwrap();
        m.wind = Some(Wind {
            rest: Vec::new(),
            pushed: Vec::new(),
            skeleton: None,
        });
        assert_eq!(
            named(&props, Vec3::Y),
            [format!("{line}, its swaying leaves shown, not turned")]
        );
        // Its wreck takes no push.
        props.shown.get_mut(&1).unwrap().wrecked = true;
        assert_eq!(
            named(&props, Vec3::Y),
            [line.replace("00000001 at", "00000001 (wrecked) at")]
        );
        props.shown.get_mut(&1).unwrap().wrecked = false;
        assert!(named(&props, Vec3::new(-2.0, 1.0, 0.0)).is_empty());
    }

    /// A palm with wind parts shows its still set until a helicopter's
    /// rotor (40 m) or someone walking by (5 m) reaches it, then its
    /// swaying set, and its still set again once they have gone.
    #[test]
    fn a_palm_swaps_to_its_swaying_set_while_pushed() {
        use m2_engine::foliage_push::{HeliPush, PersonPush};
        let mut props = Props::default();
        props.shown.insert(
            1,
            Prop {
                model: 7,
                position: Vec3::new(30.0, 0.0, 0.0),
                rotation: Quat::IDENTITY,
                wrecked: false,
                template: 0,
                named: false,
                preset: Default::default(),
            },
        );
        props.models.insert(
            7,
            Some(PropModel {
                gpu: crate::npc::tests::empty_model(),
                collision: None,
                wreck: None,
                breakup: None,
                sent_off: None,
                members: Vec::new(),
                gate: None,
                wind: Some(Wind {
                    rest: vec![false, false, true],
                    pushed: vec![false, true, false],
                    skeleton: None,
                }),
                skeleton: None,
            }),
        );
        let pool = props.foliage.clone();
        assert_eq!(props.blow(&pool, 0.0), 0);
        assert!(!props.pushed.contains(&1));
        let mut heli = HeliPush::default();
        heli.step(&mut props.foliage, Vec3::ZERO, 1.0);
        let pool = props.foliage.clone();
        assert_eq!(props.blow(&pool, 0.0), 1);
        assert!(props.pushed.contains(&1));
        heli.step(&mut props.foliage, Vec3::ZERO, 0.0);
        let pool = props.foliage.clone();
        assert_eq!(props.blow(&pool, 0.0), 1);
        assert!(!props.pushed.contains(&1));
        // Someone walking 4 m from it.
        let mut walker = PersonPush::default();
        walker.step(&mut props.foliage, Vec3::new(26.0, 0.0, 0.0), true, 1.5);
        let pool = props.foliage.clone();
        assert_eq!(props.blow(&pool, 0.0), 1);
        assert_eq!(
            props.models[&7]
                .as_ref()
                .unwrap()
                .wind
                .as_ref()
                .unwrap()
                .hidden(true),
            &[false, true, false]
        );
    }

    /// A plant whose template has a `BoneCtrlWind` record binds its wind
    /// track the first time a push reaches it (the model's named bones,
    /// seeds drawn the same for the same entity), keeps the push, gains
    /// the step on its clocks, and is dropped once it is no longer shown.
    #[test]
    fn a_pushed_plant_binds_its_wind_track_and_sways() {
        use m2_engine::foliage_push::HeliPush;
        let rest = m2_engine::anim::Local {
            translation: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        };
        let skeleton = m2_engine::anim::Skeleton {
            name_hashes: vec![0x10, 0x20, 0x30],
            parents: vec![None, Some(0), Some(1)],
            rest: vec![rest; 3],
            inverse_bind: vec![Mat4::IDENTITY; 3],
        };
        let mut props = Props::default();
        props.wind_records.insert(5, vec![(0x30, 0.2)]);
        props.shown.insert(
            1,
            Prop {
                model: 7,
                position: Vec3::new(30.0, 0.0, 0.0),
                rotation: Quat::IDENTITY,
                wrecked: false,
                template: 5,
                named: false,
                preset: Default::default(),
            },
        );
        props.models.insert(
            7,
            Some(PropModel {
                gpu: crate::npc::tests::empty_model(),
                collision: None,
                wreck: None,
                breakup: None,
                sent_off: None,
                members: Vec::new(),
                gate: None,
                wind: Some(Wind {
                    rest: vec![false, false, true],
                    pushed: vec![false, true, false],
                    skeleton: Some(Arc::new(skeleton.clone())),
                }),
                skeleton: None,
            }),
        );
        // No push: nothing bound.
        let pool = props.foliage.clone();
        props.blow(&pool, 0.1);
        assert!(props.sway(1).is_none());
        let mut heli = HeliPush::default();
        heli.step(&mut props.foliage, Vec3::ZERO, 1.0);
        let pool = props.foliage.clone();
        props.blow(&pool, 0.1);
        let (sway, push) = props.sway(1).cloned().unwrap();
        assert!(push > 0.0);
        assert_eq!(sway.bones.len(), 1);
        assert_eq!((sway.bones[0].0, sway.bones[0].1), (2, 0.2));
        let s = sway.bones[0].2;
        assert!((0.0..1.0).contains(&s.x) && (0.0..1.0).contains(&s.z));
        // The same entity draws the same seeds.
        assert_eq!(
            m2_engine::wind_sway::Sway::bind(&[0x30], &[(0x30, 0.2)], &mut seeds(1))
                .unwrap()
                .bones[0]
                .2,
            s
        );
        // Its clocks gain the step; the swaying bone turns, the rest stay.
        props.blow(&pool, 0.25);
        let (later, _) = props.sway(1).cloned().unwrap();
        assert!((later.clocks.0[0] - sway.clocks.0[0] - 0.25).abs() < 1e-6);
        let pose = later.pose(&skeleton, push);
        assert_ne!(pose.0[2].rotation, Quat::IDENTITY);
        assert_eq!(pose.0[1].rotation, Quat::IDENTITY);
        // Gone from view: dropped.
        props.shown.clear();
        props.blow(&pool, 0.1);
        assert!(props.sway(1).is_none());
    }

    /// An alarm tower's switched parts: asked before it is shown they wait
    /// for it, a template that is no tower's takes none, and they go with
    /// it.
    #[test]
    fn a_towers_switched_parts_wait_for_it_and_go_with_it() {
        use m2_engine::bone_spin::{CTRL_ROTATION, SpinRecord};
        use m2_engine::vehicle_parts::Part;
        let part = |kind, node| Part {
            kind,
            node,
            effect: 0,
        };
        let mut props = Props::default();
        props
            .switch_parts
            .insert(5, vec![part(3, 0x20), part(CTRL_ROTATION, 0x51)]);
        props.switch_spins.insert(
            5,
            vec![SpinRecord {
                name: 0x51,
                bone: 0x20,
                axis: Vec3::Y,
                speed: 2.0,
                up: 0.0,
                down: 0.0,
            }],
        );
        let prop = |template| Prop {
            model: 7,
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            wrecked: false,
            template,
            named: false,
            preset: Default::default(),
        };
        props.switch_part(1, 3, false);
        props.switch_part(1, 3, true);
        props.switch_part(1, CTRL_ROTATION, true);
        props.step_switched(1.0);
        assert!(props.switched.is_empty());
        props.shown.insert(1, prop(5));
        props.shown.insert(2, prop(6));
        props.switch_part(2, 3, false);
        props.step_switched(0.5);
        // Drawn: its light, a piece on node 1, turned; put out, not drawn.
        let mut backend = m2_render::RecordingBackend::new();
        let mut cpu = m2_engine::osprey::model();
        cpu.pieces.truncate(1);
        cpu.pieces[0].node = Some(1);
        cpu.pieces[0].at = 1;
        let rest = m2_engine::anim::Local {
            translation: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        };
        props.models.insert(
            7,
            Some(PropModel {
                gpu: GpuModel::upload(&mut backend, &mut MaterialCache::new(), &cpu).unwrap(),
                collision: None,
                wreck: None,
                breakup: None,
                sent_off: None,
                members: Vec::new(),
                gate: None,
                wind: None,
                skeleton: Some(Arc::new(m2_engine::anim::Skeleton {
                    name_hashes: vec![0x10, 0x20],
                    parents: vec![None, Some(0)],
                    rest: vec![rest; 2],
                    inverse_bind: vec![Mat4::IDENTITY; 2],
                })),
            }),
        );
        let mut drawn = |props: &Props| -> Vec<Mat4> {
            let mut queue = DrawQueue::new();
            let (eye, all) = (Vec3::ZERO, Frustum::everything());
            props
                .draw(&mut backend, &mut queue, &Physics::new(), eye, &all, 1e3)
                .unwrap();
            let view = m2_render::View::default();
            backend.take_commands();
            backend.begin_frame(&view).unwrap();
            queue.flush(&view, &mut backend).unwrap();
            backend.end_frame().unwrap();
            backend.draws().map(|d| d.world).collect()
        };
        props.shown.remove(&2);
        let at = drawn(&props);
        assert!(!at.is_empty());
        let want = Mat4::from_rotation_y(1.0);
        assert!(at.iter().all(|m| m.abs_diff_eq(want, 1e-5)), "{at:?}");
        props.switch_part(1, 3, false);
        assert!(drawn(&props).is_empty());
        props.switch_part(1, 3, true);
        let s = &props.switched[&1];
        assert_eq!(s.lamps, [(0x20, true)]);
        assert_eq!(s.spins[0].angle, 1.0);
        assert!(props.switch_asks.is_empty() && !props.switched.contains_key(&2));
        let mut physics = Physics::new();
        props.hide(&mut physics, [1]);
        assert!(props.switched.is_empty());
    }

    /// Models of props left far behind are freed and wait to load again;
    /// one with a prop near, or one in play (knocked loose), is kept.
    #[test]
    fn far_models_are_freed_and_wait_to_load_again() {
        let mut backend = m2_render::NullBackend::default();
        let mut materials = MaterialCache::new();
        let mut props = Props {
            reach: 300.0,
            ..Props::default()
        };
        let prop = |model, x| Prop {
            model,
            position: Vec3::new(x, 0.0, 0.0),
            rotation: Quat::IDENTITY,
            wrecked: false,
            template: 0,
            named: false,
            preset: Default::default(),
        };
        let loaded = || {
            Some(PropModel {
                gpu: crate::npc::tests::empty_model(),
                collision: None,
                wreck: None,
                breakup: None,
                sent_off: None,
                members: Vec::new(),
                gate: None,
                wind: None,
                skeleton: None,
            })
        };
        // Near, far, and far but knocked loose.
        for (e, model, x) in [(1, 7, 100.0), (2, 8, 1000.0), (3, 9, 1000.0)] {
            props.shown.insert(e, prop(model, x));
            props.models.insert(model, loaded());
        }
        props.knocked.insert(3, Vec::new());
        props
            .free_far_models(&mut backend, &mut materials, Vec3::ZERO)
            .unwrap();
        assert!(matches!(props.models.get(&7), Some(Some(_))));
        assert!(matches!(props.models.get(&8), Some(None)));
        assert!(props.waiting.contains(&8) && !props.waiting.contains(&7));
        assert!(matches!(props.models.get(&9), Some(Some(_))));
        // Kept within reach + 100 m: 350 m off it stays.
        props.models.insert(8, loaded());
        props.shown.insert(2, prop(8, 350.0));
        props.freed_at = None;
        props
            .free_far_models(&mut backend, &mut materials, Vec3::ZERO)
            .unwrap();
        assert!(matches!(props.models.get(&8), Some(Some(_))));
    }

    /// Each model is read at the finest level its props within reach ask
    /// for by their quality bands (defaults 160 / 60 / 20 m, or their
    /// template's), with the grid job's 7 m hysteresis going coarser; a
    /// loaded model whose props now ask for another level is asked of the
    /// loaders again, unless a prop has it in play.
    #[test]
    fn a_models_props_ask_for_the_finest_level_and_it_is_read_again() {
        let mut props = Props {
            reach: 900.0,
            ..Props::default()
        };
        let prop = |model, x, template| Prop {
            model,
            position: Vec3::new(x, 0.0, 0.0),
            rotation: Quat::IDENTITY,
            wrecked: false,
            template,
            named: false,
            preset: Default::default(),
        };
        // Template 5 bands from farther out.
        props.quality.insert(
            5,
            QualityDistances {
                q2: 600.0,
                q1: 60.0,
                q0: 20.0,
            },
        );
        for (e, model, x, template) in [
            (1, 7, 300.0, 0),
            (2, 7, 40.0, 0),
            (3, 8, 500.0, 0),
            (4, 9, 1000.0, 0),
            (5, 10, 500.0, 5),
            (6, 11, 10.0, 0),
        ] {
            props.shown.insert(e, prop(model, x, template));
        }
        let w = props.band_levels(Vec3::ZERO);
        // 40 m (inside Q1): level 1; the one at 300 m asks for no less.
        assert_eq!(w[&7].0, 1);
        assert_eq!(w[&8].0, 3);
        assert_eq!(w[&10].0, 2);
        assert_eq!(w[&11].0, 0);
        // Beyond reach: not wanted.
        assert!(!w.contains_key(&9));
        // Going away it keeps its band 7 m past the edge.
        assert_eq!(props.band_levels(Vec3::new(-25.0, 0.0, 0.0))[&7].0, 1);
        assert_eq!(props.band_levels(Vec3::new(-30.0, 0.0, 0.0))[&7].0, 2);
        // The scripts hold prop 3's model at level 0 (`Object.AddQualityRef`):
        // read finest though it stands at 500 m; released, coarse again.
        props.set_quality_holds([(3, 0), (3, 2)]);
        assert_eq!(props.band_levels(Vec3::ZERO)[&8].0, 0);
        props.set_quality_holds([]);
        assert_eq!(props.band_levels(Vec3::ZERO)[&8].0, 3);

        // Loaded at other levels: 7 read whole, 8 whole and in play (the
        // PMC HQ's room, always animated, stayed as coarse as it was first
        // read: playtest of build-20261217).
        let (ask, asked) = std::sync::mpsc::channel();
        let (_tx, done) = std::sync::mpsc::channel();
        props.loaders = Some(Loaders { ask, done });
        props.bands.clear();
        for (model, level) in [(7, 0), (8, 0), (10, 2)] {
            props.models.insert(
                model,
                Some(PropModel {
                    gpu: crate::npc::tests::empty_model(),
                    collision: None,
                    wreck: None,
                    breakup: None,
                    sent_off: None,
                    members: Vec::new(),
                    gate: None,
                    wind: None,
                    skeleton: None,
                }),
            );
            props.levels.insert(model, level);
        }
        props.knocked.insert(3, Vec::new());
        props.ask_levels(Vec3::ZERO);
        let sent: Vec<(u32, u8)> = asked.try_iter().collect();
        assert_eq!(sent, vec![(7, 1), (8, 3)]);
        assert!(props.releveling.contains(&7) && props.in_flight() == 2);
        // Not asked twice while it is being read.
        props.wanted = None;
        props.ask_levels(Vec3::ZERO);
        assert_eq!(asked.try_iter().count(), 0);
        // Whole models (A/B): every model read at level 0.
        props.whole_models = true;
        assert_eq!(props.wanted_level(8), 0);
    }

    /// The log of what is coarse goes by what `draw` draws: a prop knocked
    /// loose or broken where its pieces lie, a broken one's wreck where it
    /// stands too, and nothing for the one skipped or a merged batch whose
    /// members stand as their own props.
    #[test]
    fn what_is_coarse_is_named_where_it_is_drawn() {
        let mut backend = m2_render::NullBackend::default();
        let mut materials = MaterialCache::new();
        let mut physics = Physics::new();
        let mut props = Props::default();
        // Two pieces of geometry: node 0 stands, node 1 is what comes off.
        let mut cpu = m2_engine::osprey::model();
        cpu.pieces.truncate(2);
        for (n, p) in cpu.pieces.iter_mut().enumerate() {
            (p.at, p.node) = (n as u16, Some(n as u16));
            (p.local, p.centre, p.radius) = (Mat4::IDENTITY, Vec3::ZERO, 1.0);
        }
        cpu.lods = (1, 0);
        let block = |node| LoosePiece::block(node, Vec3::ZERO, Vec3::splat(0.5), 50.0);
        let on = |node, breaks| {
            Loose::on_nodes(
                &[None, None],
                vec![block(Some(node))],
                breaks,
                vec![Mat4::IDENTITY; 2],
            )
            .unwrap()
        };
        let away = Vec3::new(150.0, 0.0, 0.0);
        let flown = physics.add_debris(
            &block(None),
            Mat4::from_translation(away),
            Vec3::ZERO,
            Vec3::ZERO,
        );
        props.show_for_test(1, Vec3::ZERO);
        let hash = props.shown[&1].model;
        cpu.hash = hash;
        let gpu =
            |backend: &mut m2_render::NullBackend,
             materials: &mut MaterialCache,
             cpu: &CpuModel| { GpuModel::upload(backend, materials, cpu).unwrap() };
        let m = props.models.get_mut(&hash).unwrap().as_mut().unwrap();
        m.gpu = gpu(&mut backend, &mut materials, &cpu);
        m.breakup = Some(Arc::new(Breakup {
            pieces: on(1, true),
            points: Vec::new(),
        }));
        let named = |props: &Props, physics: &Physics, at| {
            // Its geometry alone is coarse: no textures are looked at.
            let lines = props.coarse_near(&MaterialCache::new(), &HashMap::new(), physics, at);
            assert!(lines.len() < 2);
            lines.len() == 1
        };
        // Standing.
        assert!(named(&props, &physics, Vec3::ZERO));
        assert!(!named(&props, &physics, away));
        // Broken: its wreck where it stood, its piece where it flew.
        props.broken.insert(1, vec![flown]);
        assert!(named(&props, &physics, Vec3::ZERO));
        assert!(named(&props, &physics, away));
        // One that leaves no wreck is only where its piece is.
        cpu.hidden = [vec![false, true], vec![true, true]];
        props.models.get_mut(&hash).unwrap().as_mut().unwrap().gpu =
            gpu(&mut backend, &mut materials, &cpu);
        assert!(!named(&props, &physics, Vec3::ZERO));
        assert!(named(&props, &physics, away));
        // Its piece gone, nothing of it is drawn.
        physics.remove_debris(flown);
        assert!(!named(&props, &physics, Vec3::ZERO));
        assert!(!named(&props, &physics, away));

        // Knocked loose whole.
        props.broken.clear();
        cpu.hidden = Default::default();
        let mut shape = CollisionShape::cuboid(Vec3::splat(0.5));
        shape.loose = Loose::on_nodes(
            &[None, Some(0)],
            vec![block(Some(0))],
            false,
            vec![Mat4::IDENTITY; 2],
        )
        .map(Arc::new);
        let m = props.models.get_mut(&hash).unwrap().as_mut().unwrap();
        m.gpu = gpu(&mut backend, &mut materials, &cpu);
        m.collision = Some(shape);
        let body = physics.add_debris(
            &block(None),
            Mat4::from_translation(away),
            Vec3::ZERO,
            Vec3::ZERO,
        );
        props.knocked.insert(1, vec![body]);
        assert!(!named(&props, &physics, Vec3::ZERO));
        assert!(named(&props, &physics, away));

        // Not drawn: skipped, or a batch whose member is shown itself.
        props.knocked.clear();
        assert!(named(&props, &physics, Vec3::ZERO));
        props.skip = Some(1);
        assert!(!named(&props, &physics, Vec3::ZERO));
        props.skip = None;
        props.show_for_test(2, away);
        let m = props.models.get_mut(&hash).unwrap().as_mut().unwrap();
        m.members = vec![2];
        assert!(!named(&props, &physics, Vec3::ZERO));
    }

    /// A wrecked prop asks for its model at the level its distance gives,
    /// as one standing does (from the 360 code: the band goes by distance
    /// alone, 0x8285B030), and a far prop of the same model does not hold
    /// it coarser.
    #[test]
    fn a_wreck_close_by_asks_for_the_finest_level() {
        let mut props = Props {
            reach: 900.0,
            ..Props::default()
        };
        for (e, x, wrecked) in [(1, 10.0, true), (2, 300.0, false)] {
            props.shown.insert(
                e,
                Prop {
                    model: 7,
                    position: Vec3::new(x, 0.0, 0.0),
                    rotation: Quat::IDENTITY,
                    wrecked,
                    template: 0,
                    named: false,
                    preset: Default::default(),
                },
            );
        }
        assert_eq!(props.band_levels(Vec3::ZERO)[&7].0, 0);
        // From beside the standing one the wreck is 290 m off.
        assert_eq!(props.band_levels(Vec3::new(300.0, 0.0, 0.0))[&7].0, 0);
        // Far from both: the coarsest.
        assert_eq!(props.band_levels(Vec3::new(600.0, 0.0, 0.0))[&7].0, 3);
    }

    /// A gate the scripts open swings open over its time and stands in
    /// nobody's way meanwhile; shut, it swings back and stands in the way
    /// again once shut. One not shown can't be opened; one never opened
    /// isn't shut.
    /// A blast pushes the points gone off now, and goes on pushing new
    /// pieces for a second (0x8215C560, +0x238 = 1.0).
    #[test]
    fn a_blast_reaches_a_contracts_target_as_it_does_the_rest() {
        let mut props = Props::default();
        props.show_for_test(1, Vec3::ZERO);
        props.show_for_test(2, Vec3::new(5.0, 0.0, 0.0));
        props.show_for_test(3, Vec3::new(30.0, 0.0, 0.0));
        props.sturdy.insert(1);
        let mut reached = props.reached(Vec3::ZERO, 20.0);
        reached.sort_by_key(|r| r.0);
        assert_eq!(reached, [(1, 0.0), (2, 5.0)]);
        // A vehicle's crash still passes a sturdy one over.
        assert_eq!(props.standing_near(Vec3::ZERO, 20.0), [2]);
    }

    /// #1759: every blast looked up every prop on the island. Those too far
    /// for any model to reach are passed over by their place, and what is
    /// reached is the same, a long building's far end too.
    #[test]
    fn a_blast_looks_up_only_the_props_it_may_reach() {
        let mut physics = Physics::new();
        let mut props = Props::default();
        for e in 1..=500 {
            let at = Vec3::X * (200.0 + e as f32);
            props.show_loose_for_test(&mut physics, e, at);
        }
        props.show_loose_for_test(&mut physics, 501, Vec3::X * 5.0);
        // Placed 60 m off, its box to 10 m of the blast.
        let long = (Vec3::new(0.0, -1.0, -1.0), Vec3::new(50.0, 1.0, 1.0));
        props.show_box_for_test(502, Vec3::X * -60.0, 0, long);
        let mut reached = props.reached(Vec3::ZERO, 20.0);
        reached.sort_by_key(|r| r.0);
        assert_eq!(reached.iter().map(|r| r.0).collect::<Vec<_>>(), [501, 502]);
        assert_eq!(props.looked_up.get(), 2);
        let loose = props.loose_near(&physics, Vec3::ZERO, 20.0, true);
        assert_eq!(loose.iter().map(|l| l.0).collect::<Vec<_>>(), [501]);
        assert_eq!(props.looked_up.get(), 4);
    }

    #[test]
    fn a_blast_pushes_points_and_lasts_a_second() {
        let mut props = Props::default();
        props.points.entry(1).or_default().push((
            0,
            0,
            Mat4::from_translation(Vec3::X * 5.0),
            Vec3::ZERO,
        ));
        props.blast(BlastPush {
            at: Vec3::ZERO,
            radius: 10.0,
            force: 4.0,
        });
        let v = props.points[&1][0].3;
        assert!(v.x > 0.0 && v.y > 0.0, "{v}");
        props.advance(0.5);
        assert_eq!(props.blasts.len(), 1);
        props.advance(0.5);
        assert!(props.blasts.is_empty());
    }

    #[test]
    fn a_gate_swings_open_and_shut_out_of_the_way() {
        let mut physics = Physics::new();
        let mut props = Props::default();
        props.shown.insert(
            1,
            Prop {
                model: 7,
                position: Vec3::ZERO,
                rotation: Quat::IDENTITY,
                wrecked: false,
                template: 0,
                named: false,
                preset: Default::default(),
            },
        );
        let shape = CollisionShape::cuboid(Vec3::ONE);
        physics.add_static(StaticKey::Entity(1), &shape, Vec3::ZERO, Quat::IDENTITY);
        assert_eq!(props.open_gate(&mut physics, 2, true), None);
        // Shutting one never opened does nothing (the 360's CloseGate only
        // sets its joints' targets).
        assert_eq!(props.open_gate(&mut physics, 1, false), Some(false));
        assert!(physics.has_static(StaticKey::Entity(1)));
        assert_eq!(props.open_gate(&mut physics, 1, true), Some(true));
        assert!(!physics.has_static(StaticKey::Entity(1)));
        props.advance(1.0);
        let at = props.gate_open(1).unwrap();
        let quarter = std::f32::consts::FRAC_PI_2;
        assert!((at - m2_engine::gate::swing(0.0, 1.0, quarter, 1.0)).abs() < 1e-6);
        props.advance(5.0);
        assert_eq!(props.gate_open(1), Some(1.0));
        // Shut: back, then gone from the swings (its collision goes back
        // up as the props update).
        props.open_gate(&mut physics, 1, false);
        props.advance(1.0);
        assert!(props.gate_open(1).is_some_and(|a| a < 1.0));
        props.advance(5.0);
        assert_eq!(props.gate_open(1), None);
        assert!(props.unwalled.contains(&1), "its collision goes back up");
    }
    use super::*;
    use m2_engine::{CollisionShape, LoosePiece};

    /// A blown-up villa front keeps its floor and steps in the way: its
    /// wreck's own collision takes the standing one's place (#1531: he
    /// fell through the floor and walked under the courtyard). One whose
    /// wreck has none is in nobody's way, as before.
    #[test]
    fn a_wrecks_floor_still_stands() {
        for floor in [true, false] {
            let mut physics = Physics::new();
            let mut props = Props::default();
            props.shown.insert(
                1,
                Prop {
                    model: 7,
                    position: Vec3::ZERO,
                    rotation: Quat::IDENTITY,
                    wrecked: false,
                    template: 0,
                    named: false,
                    preset: Default::default(),
                },
            );
            props.models.insert(
                7,
                Some(PropModel {
                    gpu: crate::npc::tests::model_hiding([vec![false, true], vec![true, false]]),
                    collision: Some(CollisionShape::cuboid(Vec3::new(5.0, 10.0, 5.0))),
                    wreck: floor
                        .then(|| Arc::new(CollisionShape::cuboid(Vec3::new(5.0, 1.0, 5.0)))),
                    breakup: None,
                    sent_off: None,
                    members: Vec::new(),
                    gate: None,
                    wind: None,
                    skeleton: None,
                }),
            );
            let shape = CollisionShape::cuboid(Vec3::new(5.0, 10.0, 5.0));
            physics.add_static(StaticKey::Entity(1), &shape, Vec3::ZERO, Quat::IDENTITY);
            let top = |physics: &mut Physics| {
                physics.step(1.0 / 60.0);
                let from = Vec3::new(1.0, 30.0, 1.0);
                physics
                    .cast_ray_fixed(from, Vec3::NEG_Y, 60.0)
                    .map(|h| (from.y - h.0).round())
            };
            assert_eq!(top(&mut physics), Some(10.0));
            assert!(props.wreck(&mut physics, 1, None));
            assert_eq!(top(&mut physics), floor.then_some(1.0));
            // Gone with its layer.
            props.hide(&mut physics, [1]);
            assert_eq!(top(&mut physics), None);
        }
    }

    /// A broken prop's piece is one object, the one its state's
    /// `CreateObject` makes (0x82230030), not a drawn piece and an unseen
    /// body of it as well (#1601): whether its state sends it off after
    /// the prop breaks apart or did so before, and one the breaking has
    /// no piece for goes off on its own.
    #[test]
    fn a_broken_props_piece_is_one_body() {
        use m2_engine::{Breakup, Loose, SentOff};
        for before in [false, true] {
            let mut physics = Physics::new();
            let mut props = Props::default();
            props.show_for_test(1, Vec3::ZERO);
            props.shown.get_mut(&1).unwrap().model = 7;
            // Two nodes it breaks into, and one only its state sends off.
            let block = |n: u16| {
                let at = Vec3::new(f32::from(n) * 5.0, 2.0, 0.0);
                LoosePiece::block(Some(n), at, Vec3::splat(0.5), 100.0)
            };
            let parents = [None, Some(0), Some(0), Some(0)];
            let on = |nodes: &[u16]| {
                let pieces = nodes.iter().map(|&n| block(n)).collect();
                Loose::on_nodes(&parents, pieces, true, vec![Mat4::IDENTITY; 4]).unwrap()
            };
            props.models.insert(
                7,
                Some(PropModel {
                    gpu: crate::npc::tests::model_hiding([
                        vec![false, true, true, true],
                        vec![true; 4],
                    ]),
                    collision: None,
                    wreck: None,
                    breakup: Some(Arc::new(Breakup {
                        pieces: on(&[1, 2]),
                        points: Vec::new(),
                    })),
                    sent_off: Some(Arc::new(SentOff::of_pieces(on(&[1, 2, 3])))),
                    members: Vec::new(),
                    gate: None,
                    wind: None,
                    skeleton: None,
                }),
            );
            let push = BlastPush {
                at: Vec3::new(5.0, 0.0, 4.0),
                radius: 50.0,
                force: 500.0,
            };
            let due: Vec<_> = (1..4).map(|n| (1, n, None, 0xdeb)).collect();
            let mut first = None;
            if before {
                props.due_sent = due[..1].to_vec();
                props.send_off(&mut physics);
                first = Some(props.sent[&1][0].2);
            }
            let wrote = crate::spans::WRITES.get();
            assert!(props.wreck(&mut physics, 1, Some(push)));
            // Its line in one write (#1759).
            assert_eq!(crate::spans::WRITES.get() - wrote, 1);
            props.due_sent = due;
            let wrote = crate::spans::WRITES.get();
            props.send_off(&mut physics);
            // The one part that goes off: its line in one write.
            assert_eq!(crate::spans::WRITES.get() - wrote, 1);
            physics.step(1.0 / 60.0);
            let pieces = &props.broken[&1];
            assert_eq!(pieces.len(), 2);
            if let Some(first) = first {
                assert_eq!(pieces[0], first, "the one sent off is the piece");
            }
            let sent: Vec<u16> = (props.sent.get(&1).into_iter().flatten())
                .map(|s| s.0)
                .collect();
            assert_eq!(sent, [3], "only what it has no piece of");
            assert_eq!(physics.debris_awake(), 3, "a body for each part");
        }
    }

    /// A part sent off that is too small for a body falls as a point, its
    /// line logged in one write (#1759).
    #[test]
    fn a_small_part_sent_off_is_a_point_said_in_one_write() {
        let mut physics = Physics::new();
        let mut props = Props::default();
        props.show_for_test(1, Vec3::ZERO);
        let model = props.shown[&1].model;
        let bit = LoosePiece::block(Some(1), Vec3::Y, Vec3::splat(0.01), 1.0);
        let rest = vec![Mat4::IDENTITY; 2];
        let bit = Loose::on_nodes(&[None, Some(0)], vec![bit], true, rest).unwrap();
        let sent = m2_engine::SentOff::of_pieces(bit);
        props
            .models
            .get_mut(&model)
            .unwrap()
            .as_mut()
            .unwrap()
            .sent_off = Some(Arc::new(sent));
        props.due_sent = vec![(1, 1, None, 0xdeb)];
        let wrote = crate::spans::WRITES.get();
        props.send_off(&mut physics);
        assert_eq!(props.points[&1].len(), 1);
        assert!(!props.sent.contains_key(&1), "no body");
        assert_eq!(crate::spans::WRITES.get() - wrote, 1);
    }

    /// What the jungle gate leaves in the 360 game (Xenia, 2026-12-17): of
    /// the pieces something breaks into, the first 16 light ones and every
    /// heavy one find a place at the disposer; the other light ones go.
    #[test]
    fn a_break_up_keeps_sixteen_light_pieces_and_every_heavy_one() {
        let mut physics = Physics::new();
        let mut props = Props::default();
        let piece = LoosePiece::block(None, Vec3::ZERO, Vec3::splat(0.5), 40.0);
        // Every third is heavy, the rest light: 14 and 28.
        let pieces: Vec<_> = (0..42)
            .map(|k| {
                let tonnes = if k % 3 == 0 { 4.0 } else { 3.9 };
                let at = Mat4::from_translation(Vec3::new(k as f32 * 3.0, 5.0, 0.0));
                let id = physics.add_rubble(&piece, at, Vec3::ZERO, Vec3::ZERO, 1, tonnes);
                (id, tonnes, 1.0)
            })
            .collect();
        let wrote = crate::spans::WRITES.get();
        props.admit_pieces(&mut physics, &pieces);
        // One line for all those with no place, in one write (#1759).
        assert_eq!(crate::spans::WRITES.get() - wrote, 1);
        let stays: Vec<usize> = (pieces.iter().enumerate())
            .filter(|(_, p)| physics.debris_place(p.0).is_some())
            .map(|(k, _)| k)
            .collect();
        let expected: Vec<usize> = (0..42).filter(|k| k % 3 == 0 || *k < 24).collect();
        assert_eq!(stays, expected);
        assert_eq!(props.disposer_pools().0, [16, 14, 0, 0, 0]);
    }

    /// A placed object coming loose asks the disposer for a place by the
    /// 360's choice (0x822099B8): trees the fifth pool, those labelled
    /// 0x4AD655B0 the fourth, the rest (with no model to weigh, 1 t) the
    /// first. One refused stays refused; past a pool's cap the lightest
    /// is taken away, so no more than 172 are ever loose.
    #[test]
    fn placed_objects_come_loose_into_the_360s_pools_and_no_more() {
        let mut physics = Physics::new();
        let mut props = Props::default();
        props.trees.insert(0x7ee);
        props.fourth_pool.insert(0xf0e1);
        let show = |props: &mut Props, e: u32, template: u32| {
            props.show_for_test(e, Vec3::new(e as f32, 0.0, 0.0));
            props.shown.get_mut(&e).unwrap().template = template;
        };
        show(&mut props, 1, 0x7ee);
        show(&mut props, 2, 0xf0e1);
        show(&mut props, 3, 0);
        for e in 1..=3 {
            assert!(props.admit_loose(&mut physics, e));
        }
        assert_eq!(props.disposer_pools(), ([1, 0, 0, 1, 1], 0));
        // The first pool takes 16 between two updates: the 17th is
        // refused, and stays refused after.
        for e in 10..25 {
            show(&mut props, e, 0);
            assert!(props.admit_loose(&mut physics, e));
        }
        show(&mut props, 99, 0);
        assert!(!props.admit_loose(&mut physics, 99));
        props.disposer.update(1.0, |_| Some(0.5));
        assert!(!props.admit_loose(&mut physics, 99), "refused for good");
        assert_eq!(props.disposer_pools().1, 1);
        // Hundreds of trees and others coming loose over many updates.
        let wrote = crate::spans::WRITES.get();
        for round in 0..30u32 {
            for k in 0..20 {
                let e = 1000 + round * 100 + k;
                show(&mut props, e, if k % 2 == 0 { 0x7ee } else { 0 });
                props.admit_loose(&mut physics, e);
            }
            props.disposer.update(round as f32 + 2.0, |_| Some(0.5));
            assert!(props.disposer_held() <= m2_engine::disposer::MOST_HELD);
        }
        let (pools, _) = props.disposer_pools();
        assert_eq!(pools[4], 20, "the trees' pool holds its 20");
        assert_eq!(pools[0], 40, "the first pool its 40");
        // Those taken away are gone from the world.
        assert!(!props.shown.contains_key(&1), "the first tree went");
        let disposed = props.take_disposed().len();
        assert!(disposed > 300);
        // A line for each, each in one write (#1759).
        assert_eq!(crate::spans::WRITES.get() - wrote, disposed);
    }

    /// What hibernation deletes (0x823FF5C0): a part sent off (spawned)
    /// whose template has `Flags`, at that template's `Distance`, not one
    /// whose template lacks it; a placed prop whose template has `Flags`
    /// without `NoDelOnHibernateIfPreplaced`, not one with it.
    #[test]
    fn hibernation_deletes_flagged_parts_and_unkept_placed_props() {
        let mut physics = Physics::new();
        let mut props = Props::default();
        let (detach, kept_part, pole, rifle) = (0xde7a_c400, 0xbeef_0000, 0x1, 0x2);
        props.template_ids = HashMap::from([(detach, 10), (kept_part, 11)]);
        props.hibernation = HashMap::from([(10, 50.0), (pole, 100.0), (rifle, 125.0)]);
        props.hibernation_deletes = HashMap::from([(10, false), (pole, false), (rifle, true)]);
        let piece = LoosePiece::block(None, Vec3::ZERO, Vec3::splat(0.5), 5.0);
        let far = Mat4::from_translation(Vec3::new(90.0, 0.0, 0.0));
        let a = physics.add_debris(&piece, far, Vec3::ZERO, Vec3::ZERO);
        let b = physics.add_debris(&piece, far, Vec3::ZERO, Vec3::ZERO);
        props.show_for_test(5, Vec3::ZERO);
        props.sent.insert(5, vec![(1, 0, a), (2, 1, b)]);
        props.sent_as.insert(a, detach);
        props.sent_as.insert(b, kept_part);
        // Two placed props 200 m off, past 1.2 x 125 + 7.
        let away = Vec3::new(200.0, 0.0, 0.0);
        for (e, t) in [(6, pole), (7, rifle)] {
            props.show_for_test(e, away);
            props.shown.get_mut(&e).unwrap().template = t;
        }
        props.shown.get_mut(&5).unwrap().position = Vec3::ZERO;
        props.delete_hibernated(&mut physics, Vec3::ZERO);
        // 90 m is past 1.2 x 50 + 7 for `detach`; the other has no `Flags`.
        assert!(physics.debris_place(a).is_none());
        assert!(physics.debris_place(b).is_some());
        assert!(!props.shown.contains_key(&6), "the pole went");
        assert!(props.shown.contains_key(&7), "the placed rifle is kept");
    }

    /// Playtest item 21: an outpost's intercom, spawned unturned and then
    /// put on its set's hardpoint, kept the way it was made.
    #[test]
    fn a_prop_the_scripts_turn_is_turned_with_its_collision() {
        let mut physics = Physics::new();
        let mut props = Props::default();
        let yaw = std::f32::consts::FRAC_PI_4;
        // A box 1 m across reaches 0.71 m along x only once turned.
        let corner = |physics: &mut Physics, x: f32| {
            physics.step(1.0 / 60.0);
            let over = Vec3::new(x + 0.6, 5.0, 0.0);
            physics.cast_ray(over, Vec3::NEG_Y, 10.0).is_some()
        };
        let turned = |props: &Props, e: u32| {
            let to = Quat::from_rotation_y(yaw);
            props.shown[&e].rotation.angle_between(to) < 1e-3
        };
        // One that stands fixed.
        props.show_loose_for_test(&mut physics, 5, Vec3::ZERO);
        assert!(!corner(&mut physics, 0.0));
        let drawn = props.placed;
        props.turn(&mut physics, 5, yaw);
        assert!(turned(&props, 5) && corner(&mut physics, 0.0));
        assert_eq!(props.shown[&5].position, Vec3::ZERO);
        assert_ne!(props.placed, drawn);
        // One that is a body of its own stays one.
        let at = Vec3::new(20.0, 0.0, 0.0);
        props.show_body_for_test(&mut physics, 6, at);
        assert!(!corner(&mut physics, 20.0));
        props.turn(&mut physics, 6, yaw);
        assert!(turned(&props, 6) && corner(&mut physics, 20.0));
        assert!(props.as_body.contains(&6) && props.knocked.contains_key(&6));
        assert!(!physics.has_static(StaticKey::Entity(6)));
        // Pushed off since, it is turned where it has got to.
        let pushed = at + Vec3::X * 20.0;
        physics.move_debris(props.knocked[&6][0], Mat4::from_translation(pushed));
        props.turn(&mut physics, 6, yaw);
        assert!(props.shown[&6].position.distance(pushed) < 1e-3);
        assert!(turned(&props, 6) && corner(&mut physics, 40.0));
        assert!(!corner(&mut physics, 20.0));
        // One without collision up gets none by it.
        props.show_for_test(7, Vec3::X * 40.0);
        props.turn(&mut physics, 7, yaw);
        assert!(turned(&props, 7));
        assert!(!physics.has_static(StaticKey::Entity(7)));
    }

    /// A prop knocked loose whose pieces all fell out of the world is
    /// taken away with them (0x822569C0); one with a piece left stays.
    #[test]
    fn a_prop_whose_pieces_fell_out_of_the_world_goes() {
        let mut physics = Physics::new();
        let mut props = Props::default();
        let piece = LoosePiece::block(None, Vec3::ZERO, Vec3::splat(0.5), 50.0);
        let at = |y: f32| Mat4::from_translation(Vec3::new(0.0, y, 0.0));
        let gone = physics.add_debris(&piece, at(-3000.0), Vec3::ZERO, Vec3::ZERO);
        let also = physics.add_debris(&piece, at(-3000.0), Vec3::ZERO, Vec3::ZERO);
        let kept = physics.add_debris(&piece, at(10.0), Vec3::ZERO, Vec3::ZERO);
        props.show_for_test(1, Vec3::ZERO);
        props.show_for_test(2, Vec3::ZERO);
        props.knocked.insert(1, vec![gone]);
        props.knocked.insert(2, vec![also, kept]);
        physics.step(1.0 / 60.0);
        let out = physics.take_out_of_world();
        assert_eq!(out.len(), 2);
        props.out_of_world(&mut physics, &out);
        assert!(!props.shown.contains_key(&1), "all its pieces went");
        assert!(props.shown.contains_key(&2), "one piece is left");
    }

    /// Goods standing on a scripts' vehicle's bed have no collision of
    /// their own until loaded (Xenia p769a: the El Grande slept with its
    /// crates standing in its bed, which had no bodies yet): held, their
    /// standing collision goes and the rebuild doesn't put it back.
    #[test]
    fn goods_held_on_a_bed_have_no_collision_until_loaded() {
        let mut physics = Physics::new();
        let mut props = Props::default();
        let prop = Prop {
            model: 7,
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            wrecked: false,
            template: 0,
            named: false,
            preset: Default::default(),
        };
        props.shown.insert(0x1225f9, prop);
        let shape = CollisionShape::cuboid(Vec3::ONE);
        physics.add_static(
            StaticKey::Entity(0x1225f9),
            &shape,
            Vec3::ZERO,
            Quat::IDENTITY,
        );
        assert!(props.walled(0x1225f9, &prop));
        assert!(props.hold_on_bed(&mut physics, 0x1225f9));
        assert!(!physics.has_static(StaticKey::Entity(0x1225f9)));
        assert!(
            !props.walled(0x1225f9, &prop),
            "the rebuild would put it back"
        );
        // Held once.
        assert!(!props.hold_on_bed(&mut physics, 0x1225f9));
    }

    // Goods are added asleep and at rest (the 360's add, activation 0,
    // 0x82165958), and wake once something awake touches them: a moving
    // truck's bed, here a body dropped onto them.
    // The rebuild builds in the order queued, checking its 0.01 s before
    // each build (0x82152780): a batch over the budget is split across
    // updates, the rest kept in order for the next; one under it builds in
    // one update; at least one builds each update.
    // A placed prop gets its body only once a pool takes it in (360:
    // 0x824056B0 -> 0x8220A9A8 -> 0x822099B8). The first pool takes 16
    // between two updates; the 17th is refused, marked so, and does not
    // ask again after the next update (0x8220A9A8 answers state 2 at
    // once).
    #[test]
    fn a_placed_prop_refused_a_pool_place_stays_fixed_for_good() {
        let mut physics = crate::npc::tests::ground();
        let mut props = Props::default();
        let taken: Vec<bool> = (1..=17)
            .map(|e| props.admit_loose(&mut physics, e))
            .collect();
        assert!(taken[..16].iter().all(|&t| t), "sixteen taken in");
        assert!(!taken[16], "the seventeenth refused this update");
        assert!(props.refused.contains(&17));
        assert_eq!(props.disposer.len(), 16);
        props.disposer.update(1.0, |_| Some(0.0));
        assert!(!props.admit_loose(&mut physics, 17), "refused for good");
        assert!(props.admit_loose(&mut physics, 18), "a new one is taken");
        assert!(props.admit_loose(&mut physics, 1), "one held stays held");
    }

    // A vehicle running into a refused prop is told it stands, every time
    // (#1528: told it broke, the jeep kept 23 m/s for 23 ticks into two more
    // barricades and went up at 8 m/s).
    #[test]
    fn a_refused_prop_run_into_stands() {
        let mut physics = crate::npc::tests::ground();
        let mut props = Props::default();
        for e in 1..=17 {
            props.admit_loose(&mut physics, e);
        }
        assert!(props.stands_refused(17) && !props.stands_refused(1));
        for _ in 0..3 {
            let broke = props.wreck_crashed(&mut physics, 17, |_| (Vec3::Z * 23.0, Vec3::ZERO));
            assert!(!broke);
            assert!(!props.fallen.contains(&17));
        }
    }

    #[test]
    fn the_rebuild_builds_in_order_within_its_budget() {
        let mut q = BuildQueue::default();
        for e in [5, 3, 9, 3, 7] {
            q.insert(e);
        }
        // Each build "costs" 4 ms of a 10 ms budget: three this update.
        let mut spent = Duration::ZERO;
        let mut first = Vec::new();
        while let Some(e) = q.next_within(REBUILD_BUDGET, spent) {
            first.push(e);
            spent += Duration::from_millis(4);
        }
        assert_eq!(first, vec![5, 3, 9], "in order, split by the budget");
        assert!(q.contains(&7));
        // The next update: the leftovers, in order.
        let mut spent = Duration::ZERO;
        let mut second = Vec::new();
        while let Some(e) = q.next_within(REBUILD_BUDGET, spent) {
            second.push(e);
            spent += Duration::from_millis(4);
        }
        assert_eq!(second, vec![7]);
        // Under the budget: all in one update.
        for e in [1, 2] {
            q.insert(e);
        }
        let all: Vec<u32> =
            std::iter::from_fn(|| q.next_within(REBUILD_BUDGET, Duration::ZERO)).collect();
        assert_eq!(all, vec![1, 2]);
        // Even a long first build: one each update.
        q.insert(4);
        q.insert(6);
        assert_eq!(q.next_within(REBUILD_BUDGET, Duration::ZERO), Some(4));
        assert_eq!(
            q.next_within(REBUILD_BUDGET, Duration::from_millis(30)),
            None
        );
        assert!(q.contains(&6));
    }

    // Goods loaded where their records overlap (0.3-0.5 m, as the El
    // Grande's do) go back to sleep together after the step they were
    // added at, at rest, and are not pushed apart (Xenia settle8: one
    // island asleep throughout, velocity 0); within the batch, Rapier's
    // wake of a body just added keeps none awake.
    #[test]
    fn overlapping_goods_loaded_together_stay_asleep_and_put() {
        let mut physics = crate::npc::tests::ground();
        let piece = LoosePiece::block(None, Vec3::ZERO, Vec3::splat(0.4), 50.0);
        let places = [
            Vec3::new(0.0, 0.41, 0.0),
            Vec3::new(0.35, 0.41, 0.0),
            Vec3::new(0.0, 0.41, 0.45),
            Vec3::new(0.3, 0.61, 0.3),
        ];
        let crates: Vec<_> = places
            .iter()
            .map(|&p| physics.add_cargo(&piece, Mat4::from_translation(p)))
            .collect();
        for _ in 0..120 {
            physics.step(1.0 / 60.0);
        }
        for (c, p) in crates.iter().zip(places) {
            assert_eq!(physics.debris_asleep(*c), Some(true), "awake at {p}");
            assert_eq!(physics.debris_velocity(*c).map(|v| v.0), Some(Vec3::ZERO));
            let at = physics.debris_place(*c).unwrap().w_axis.truncate();
            // At most the one step Rapier runs a body just added awake
            // (a step of gravity, g dt² = 2.7 mm), not pushed apart.
            assert!((at - p).length() < 5e-3, "pushed from {p} to {at}");
        }
    }

    // The same goods built over several updates, as the rebuild's budget
    // splits a batch (0x82152780; Xenia settle8: 7, then 3 a tenth of a
    // second later): those already asleep are not woken and pushed apart by
    // the new ones' first contacts.
    #[test]
    fn overlapping_goods_loaded_over_several_updates_stay_put() {
        let mut physics = crate::npc::tests::ground();
        let piece = LoosePiece::block(None, Vec3::ZERO, Vec3::splat(0.4), 50.0);
        let places = [
            Vec3::new(0.0, 0.41, 0.0),
            Vec3::new(0.35, 0.41, 0.0),
            Vec3::new(0.0, 0.41, 0.45),
            Vec3::new(0.3, 0.61, 0.3),
        ];
        let mut crates = Vec::new();
        for &p in &places {
            crates.push(physics.add_cargo(&piece, Mat4::from_translation(p)));
            // The next update's build comes 6 steps on.
            for _ in 0..6 {
                physics.step(1.0 / 60.0);
            }
        }
        for _ in 0..120 {
            physics.step(1.0 / 60.0);
        }
        for (c, p) in crates.iter().zip(places) {
            assert_eq!(physics.debris_asleep(*c), Some(true), "awake at {p}");
            let at = physics.debris_place(*c).unwrap().w_axis.truncate();
            // Not pushed apart: across, as good as still; down, at most a
            // step of gravity for each later add Rapier wakes it for (three
            // here, 2.7 mm each).
            assert!(
                (at - p).with_y(0.0).length() < 1e-3,
                "pushed from {p} to {at}"
            );
            assert!((at.y - p.y).abs() < 9e-3, "dropped from {p} to {at}");
        }
    }

    #[test]
    fn loaded_goods_start_asleep_and_wake_when_touched() {
        let mut physics = crate::npc::tests::ground();
        let piece = LoosePiece::block(None, Vec3::ZERO, Vec3::splat(0.3), 50.0);
        let at = Mat4::from_translation(Vec3::new(0.0, 0.31, 0.0));
        let crate_ = physics.add_cargo(&piece, at);
        assert_eq!(physics.debris_asleep(crate_), Some(true));
        assert_eq!(
            physics.debris_velocity(crate_).map(|v| v.0),
            Some(Vec3::ZERO)
        );
        for _ in 0..30 {
            physics.step(1.0 / 60.0);
        }
        assert_eq!(
            physics.debris_asleep(crate_),
            Some(true),
            "nothing touched it"
        );
        let place = physics.debris_place(crate_).unwrap().w_axis.truncate();
        // Rapier steps a body whose collider was just added once before it
        // sleeps again ([`Physics::add_cargo`]): a few millimetres at most.
        assert!((place - at.w_axis.truncate()).length() < 0.01, "{place}");
        // An awake body dropped on it wakes it.
        let ball = LoosePiece::block(None, Vec3::ZERO, Vec3::splat(0.2), 20.0);
        let falling = physics.add_prop_body(
            &ball,
            Mat4::from_translation(Vec3::new(0.0, 1.5, 0.0)),
            false,
        );
        let mut woke = false;
        for _ in 0..120 {
            physics.step(1.0 / 60.0);
            if physics.debris_asleep(crate_) == Some(false) {
                woke = true;
                break;
            }
        }
        assert!(woke, "touched by an awake body, it wakes");
        let _ = falling;
    }

    // What rides a truck is read from its body as it is now: moved 40 m
    // (as `--cargo-check` moves the truck and its crates), the shown
    // place is where it was until the props follow (q680, 3d99c9b7: the
    // crates measured 39.85 m off the moved truck), the body's is where
    // it went.
    #[test]
    fn cargo_is_read_from_its_body_where_it_went() {
        let mut physics = Physics::new();
        let mut props = Props::default();
        let piece = LoosePiece::block(None, Vec3::ZERO, Vec3::splat(0.5), 50.0);
        let at = Mat4::from_translation(Vec3::new(0.0, 100.0, 0.0));
        let body = physics.add_cargo(&piece, at);
        props.shown.insert(
            9,
            Prop {
                model: 7,
                position: Vec3::new(0.0, 100.0, 0.0),
                rotation: Quat::IDENTITY,
                wrecked: false,
                template: 0,
                named: false,
                preset: Default::default(),
            },
        );
        let bounds = (Vec3::splat(-0.5), Vec3::splat(0.5));
        props.cargo.insert(
            9,
            Riding {
                vehicle: 3,
                piece: body,
                bounds,
                aboard: true,
                loaded: None,
            },
        );
        let moved = Mat4::from_translation(Vec3::new(40.0, 0.0, 0.0));
        physics.move_debris(body, moved * at);
        let shown = props.shown[&9].position;
        let now = props.cargo_riding_now(&physics)[0];
        assert!(shown.distance(Vec3::new(0.0, 100.0, 0.0)) < 1e-3, "{shown}");
        assert_eq!((now.0, now.1, now.3), (9, 3, true));
        assert!(
            now.2.distance(Vec3::new(40.0, 100.0, 0.0)) < 1e-3,
            "{}",
            now.2
        );
    }

    // A prop the scripts make from a template with no physics component
    // (the paradrop plane) is drawn but stands in nobody's way; one whose
    // template has one (a `_PropPhysics` crate) is in the way as before.
    #[test]
    fn a_scripted_prop_without_physics_has_no_collision() {
        let mut db = Templates::default();
        db.physical.insert(2);
        let mut props = Props::default();
        let place = |entity, template| ObjectPlacement {
            entity,
            template,
            model: 7,
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            named: false,
            fade: None,
        };
        for (e, t) in [(10, 1), (20, 2)] {
            let o = place(e, t);
            props.note_bodiless(&db, &o);
            props.put_up(&db, &o, false);
        }
        assert!(!props.walled(10, &props.shown[&10]), "the plane");
        assert!(props.walled(20, &props.shown[&20]), "the crate");
        assert!(props.shown.contains_key(&10), "still drawn");
        let mut physics = Physics::new();
        props.hide(&mut physics, [10]);
        assert!(!props.bodiless.contains(&10));
    }

    #[test]
    fn on_top_of_a_box_is_not_beside_it() {
        let (lo, hi) = (Vec3::new(-3.0, 0.0, -1.0), Vec3::new(3.0, 8.0, 1.0));
        assert!(on_top_of(Vec3::new(1.0, 8.5, 0.0), lo, hi, 1.0));
        // At its wall, feet on the ground: inside the padded box, not on it.
        assert!(!on_top_of(Vec3::new(1.0, 0.0, 1.5), lo, hi, 1.0));
        assert!(!on_top_of(Vec3::new(5.0, 8.0, 0.0), lo, hi, 1.0));
    }

    #[test]
    fn a_buildings_intact_walls_sink_leaning_until_under() {
        // A shop block 20 m along x, 9.1 m high.
        let bounds = (Vec3::new(-10.0, 0.0, -6.0), Vec3::new(10.0, 9.1, 6.0));
        let placed = Mat4::from_translation(Vec3::new(100.0, -3.0, 50.0));
        // The blast a little to its -z side.
        let mut s = Sinking::from(7, placed, bounds, Vec3::new(100.0, 2.0, 40.0));
        let lean = s.lean.to_degrees();
        assert!((LEAN_LEAST..=LEAN_MOST).contains(&lean), "{lean}");
        let top = |s: &Sinking| s.place(bounds).transform_point3(Vec3::new(0.0, 9.1, 0.0));
        assert!(top(&s).distance(Vec3::new(0.0, 9.1, 0.0)) < 1e-4);
        assert!(!s.done(bounds));
        // A second on, 1.25 m down, leaning away from the blast.
        s.time = 1.0;
        let at = top(&s);
        assert!((s.depth(bounds) - 1.25).abs() < 1e-4);
        assert!(at.y < 7.9 && at.z > 0.0, "{at}");
        // Under after sqrt(2 x 9.1 / 2.5) = 2.7 s, and it stays there.
        s.time = 2.6;
        assert!(!s.done(bounds));
        s.time = 2.8;
        assert!(s.done(bounds));
        s.time = 60.0;
        assert!((s.depth(bounds) - 9.1).abs() < 1e-4);
        // One found broken is under already.
        assert!(Sinking::under().done(bounds));
    }

    #[test]
    fn a_prop_without_collision_of_its_own_stays_in_the_way_but_is_noted() {
        let mut shape = CollisionShape::cuboid(Vec3::ONE);
        let p = Prop {
            model: 1,
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            wrecked: false,
            template: 0,
            named: true,
            preset: Default::default(),
        };
        assert!(stands(5) && !through_on_island(&p, &shape));
        // Cut from its drawn triangles: the island puts none up for one
        // placed by name; a state layer's stays in the way, only noted.
        shape.stand_in = true;
        assert!(stands(5) && through_on_island(&p, &shape));
        assert!(!through_on_island(&Prop { named: false, ..p }, &shape));
        // One of the island's put up to come down has lost its collision.
        assert!(!stands(crate::destruct::key(3)));
    }

    // The air strike bomb's push (its frag's: 500 over 50 m) on a gate's
    // pieces, as the 360 code gives it: out as fast as up, as fast for a
    // heavy piece as a light one, half as hard on one over 2 m³, and
    // still 0.3 of it however far.
    #[test]
    fn a_blast_pushes_pieces_out_and_up_by_their_size() {
        let push = BlastPush {
            at: Vec3::new(0.0, 9.0, 0.0),
            radius: 50.0,
            force: 500.0,
        };
        let slab = LoosePiece::block(
            None,
            Vec3::new(-2.6, 3.0, 0.76),
            Vec3::new(2.5, 3.0, 0.75),
            1000.0,
        );
        let (velocity, spin) = launch(&corners(Mat4::IDENTITY, &slab), push, 1.0);
        // 45 m³: half the push; 3 m from the blast to its top.
        let each = 7.5 * 500.0 * 0.5 * (1.0 - 3.0 / 50.0) * 0.004;
        assert!((velocity.y - each).abs() < 0.02, "{velocity}");
        assert!(
            (velocity.with_y(0.0).length() - each).abs() < 0.02,
            "{velocity}"
        );
        assert!(
            velocity.x < 0.0 && velocity.z > 0.0,
            "away from it: {velocity}"
        );
        // It tips away from the blast: its top goes the way it is pushed.
        assert!(
            spin.y == 0.0 && spin.cross(Vec3::Y).dot(velocity.with_y(0.0)) > 0.0,
            "{spin}"
        );
        // A block 1.2 m across goes with all of the push, whatever it
        // weighs.
        let block =
            |kg| LoosePiece::block(None, Vec3::new(8.0, 7.0, 0.0), Vec3::new(0.6, 0.5, 0.6), kg);
        let (light, _) = launch(&corners(Mat4::IDENTITY, &block(10.0)), push, 1.0);
        let (heavy, _) = launch(&corners(Mat4::IDENTITY, &block(5000.0)), push, 1.0);
        assert_eq!(light, heavy);
        // From the blast to its nearest corner.
        let d = Vec3::new(7.4, 7.5, 0.0).distance(push.at);
        assert!(
            (light.y - 7.5 * 500.0 * (1.0 - d / 50.0) * 0.004).abs() < 0.05,
            "{light}"
        );
        // Past its reach, 0.3 of it.
        let far = LoosePiece::block(
            None,
            Vec3::new(80.0, 3.0, 0.0),
            Vec3::new(0.5, 0.5, 0.5),
            100.0,
        );
        let (v, _) = launch(&corners(Mat4::IDENTITY, &far), push, 1.0);
        assert!((v.y - 7.5 * 500.0 * 0.3 * 0.004).abs() < 1e-3, "{v}");
    }

    #[test]
    fn a_gates_footings_come_out_of_the_ground_and_fly() {
        let mut physics = Physics::new();
        let half = 100.0;
        let v = [
            Vec3::new(-half, 0.0, -half),
            Vec3::new(half, 0.0, -half),
            Vec3::new(half, 0.0, half),
            Vec3::new(-half, 0.0, half),
        ];
        let ground = CollisionShape::mesh(&v, &[[0, 1, 2], [0, 2, 3]]).unwrap();
        physics.add_static(StaticKey::Cell(1), &ground, Vec3::ZERO, Quat::IDENTITY);
        physics.step(1.0 / 60.0);
        // A wall slab 5 m wide, 6 m high and 1.5 m thick, its footing a
        // metre in the ground, the bomb 6 m over the gate beside it.
        let push = BlastPush {
            at: Vec3::new(0.0, 9.0, 0.0),
            radius: 50.0,
            force: 500.0,
        };
        let piece = LoosePiece::block(
            None,
            Vec3::new(4.0, 2.0, 0.76),
            Vec3::new(2.5, 3.0, 0.75),
            1000.0,
        );
        let box_at = corners(Mat4::IDENTITY, &piece);
        let lift = buried(&physics, &box_at);
        assert!((lift - 1.0).abs() < 0.05, "lifted {lift}");
        let (velocity, spin) = launch(&box_at, push, 1.0);
        let id = physics.add_rubble(
            &piece,
            Mat4::from_translation(Vec3::Y * lift),
            velocity,
            spin,
            1,
            1.0,
        );
        for _ in 0..240 {
            physics.step(1.0 / 60.0);
        }
        // Out of the ground and away from the blast, along the wall.
        let at = physics
            .debris_place(id)
            .unwrap()
            .transform_point3(Vec3::new(4.0, 2.0, 0.76));
        assert!(at.x > 6.0 && at.x < 25.0, "{at}");
    }
}
