//! The engine libraries the scripts call most (`Pg`, `Object`, `Player`,
//! `Vehicle`, `Ai`, `Net`, `Debug`), over a [`ScriptWorld`]: the scripts'
//! view of the game.
//!
//! The game (m2-alpha) keeps the world in step each frame: it registers
//! the objects scripts may name, updates their positions, health and
//! seats, and takes the [`Command`]s the scripts issued (spawn this, move
//! that, give this soldier a goal) to carry out. Keeping the scripts' view
//! separate means a Lua call never reaches into the game's own state.
//!
//! Argument orders come from the game's call sites (`wad -- calls`):
//! positions are three numbers, not tables; `Pg.Spawn(what, x, y, z,
//! yaw, ...)` returns the new object; `Ai.Goal{ AIGuid, Goal, Location,
//! Target, Priority, Force, Callback, CallbackData }`.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

pub use m2_engine::heli_land::DropZone;
use m2_math::glam::Vec3;
use mlua::{Function, Lua, MultiValue, Table, Value};

use crate::events::{Death, Message, SeatMove, SeatSpot, SeatStep, World};
use crate::script::safe_function;
use crate::watched::Watched;

/// Guids handed to objects scripts spawn start here, above any layer's
/// entity ids.
pub const FIRST_SPAWNED: u32 = 0x4000_0000;

/// The damage the rider system posts to the player as the vehicle she
/// rides dies (the float at 0x820D9F18, from 0x822A5D98).
pub const WRECK_DAMAGE: f32 = 100.0;
/// What crews a vehicle spawned with its driver.
pub const PILOT: &str = "Pilot";
/// The Lua registry name `Disguise.Init`'s `InvestigatorCallback` is
/// kept by.
pub const INVESTIGATOR: &str = "m2.disguise_investigator";

/// 0x82446790: an AI came onto her disguise's watcher list, or left it:
/// calls the `InvestigatorCallback` with (player, ai, came).
pub fn investigator(lua: &Lua, player: Option<u32>, ai: u32, came: bool) -> mlua::Result<()> {
    if let Value::Function(f) = lua.named_registry_value::<Value>(INVESTIGATOR)? {
        f.call::<()>((guid_value(player), guid_value(Some(ai)), came))?;
    }
    Ok(())
}

/// `Object.GetWinchState`'s names, by state (0x823336E8), and
/// `Object.SetWinchState`'s (0x823337E8, by their hashes 0xA62D3A27,
/// 0x07D744CF, 0x0A765168, 0xBB522D10).
pub const WINCH_STATES: [&str; 4] = ["retracted", "deployed", "deploying", "retracting"];
/// Guids of object templates start here.
pub const FIRST_TEMPLATE: u32 = 0x3000_0000;

/// Where the guids that go by a template's name start. Those below are
/// never given: older builds counted templates up from [`FIRST_TEMPLATE`]
/// as each was first used, and their saves still hold such numbers. Such a
/// number says nothing of which template it was, so it must find none
/// rather than another.
const FIRST_NAMED_TEMPLATE: u32 = FIRST_TEMPLATE + 0x10_0000;

/// How many guids go by a name, from [`FIRST_NAMED_TEMPLATE`] on.
const NAMED_TEMPLATES: u32 = FIRST_SPAWNED - FIRST_NAMED_TEMPLATE;

/// The guid of the template named `key` (lower case).
fn named_template(key: &str) -> u32 {
    FIRST_NAMED_TEMPLATE + m2_assets::name_hash(key) % NAMED_TEMPLATES
}

/// Whether `guid` is an object template's ([`ScriptWorld::template`]): a
/// record scripts copy with `Pg.Spawn`, not an object in the world.
pub fn is_template_guid(guid: u32) -> bool {
    (FIRST_TEMPLATE..FIRST_SPAWNED).contains(&guid)
}
/// How far off an object can be seen on screen, metres (inferred: about
/// as far as the game draws the scripts' vehicles; the engine's own draw
/// distance isn't read).
pub const VISIBLE_RANGE: f32 = 400.0;
/// The scripts put objects they don't want seen far under the island
/// (about 40 km down): those below this height are hidden.
const HIDDEN_BELOW: f32 = -1000.0;
/// An awake object goes to sleep this far beyond its wake radius
/// (metres), so one at the edge doesn't wake and sleep by turns (from the
/// 360 code: 0x820D329C, 7.0).
const HIBERNATION_MARGIN: f32 = 7.0;
/// An object's wake radius is its hibernation `Distance` times this, in
/// single player (from the 360 code: `Hib_RadiusFor` 0x8227A4D8, S =
/// 1.2 at 0x820C9BB8).
const HIBERNATION_SCALE: f32 = 1.2;

/// Each template's `HibernationControl` `Distance` (a u16 at the field's
/// offset, metres), by name in lower case (the component's record:
/// `hibernation.md`, from the 360 code and samples).
pub fn template_hibernation(db: &m2_assets::layer::Layer<'_>) -> HashMap<String, u16> {
    let Some(c) = db.component("HibernationControl") else {
        return HashMap::new();
    };
    let names = db.names();
    m2_engine::population::hibernation(c)
        .into_iter()
        .filter_map(|(id, d)| Some((names.get(&id)?.to_ascii_lowercase(), d as u16)))
        .collect()
}

/// Each template's `AiBehavior` switches, by name in lower case.
pub fn template_ai_flags(
    db: &m2_assets::layer::Layer<'_>,
) -> HashMap<String, m2_engine::ai::AiFlags> {
    let names = db.names();
    m2_engine::ai::behaviour(db)
        .into_iter()
        .filter_map(|(id, f)| Some((names.get(&id)?.to_ascii_lowercase(), f)))
        .collect()
}

/// The objects hibernation tests, kept compact: the 360's grid blocks
/// (0x82279480 sets the grid up, 256-unit cells of up to 32 objects each,
/// their places packed), which every frame are all tested
/// (0x8227A8C0, 0x8285B030). Each placed object's flat place, wake radius
/// and state, from which those that would sleep or wake are found without
/// reading every object. An object written to through its [`Watched`]
/// values is looked at again at the next update; one whose place was
/// written to since it was listed is a mover from then on, tested from
/// where it is ([`HibList::movers`]).
#[derive(Debug, Default)]
struct HibList {
    /// Its world's tag for [`Watched`] values (0 until first used).
    world: u32,
    entries: Vec<HibEntry>,
    /// Each listed object's place in `entries`.
    slot: HashMap<u32, usize>,
    /// Those that moved since they were listed: tested where they are.
    movers: BTreeSet<u32>,
    /// Who rides something.
    riders: BTreeSet<u32>,
    /// Every object looked at (listed, a mover, or neither: a template).
    known: HashSet<u32>,
    /// Come since the last update, to be looked at.
    came: Vec<u32>,
    /// Since last counted ([`ScriptWorld::hib_census`]): objects looked
    /// at, and full rebuilds.
    looks: u64,
    rebuilds: u32,
}

/// One listed object ([`HibList`]).
#[derive(Clone, Copy, Debug)]
struct HibEntry {
    guid: u32,
    /// Where it stands, x and z: the test is flat.
    at: [f32; 2],
    radius: f32,
    awake: bool,
}

impl HibList {
    /// The world's tag, given on first use.
    fn world(&mut self) -> u32 {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
        if self.world == 0 {
            self.world = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        self.world
    }

    /// Leaves `guid` out.
    fn forget(&mut self, guid: u32) {
        self.known.remove(&guid);
        self.movers.remove(&guid);
        self.riders.remove(&guid);
        self.came.retain(|&g| g != guid);
        if let Some(i) = self.slot.remove(&guid) {
            self.entries.swap_remove(i);
            if let Some(e) = self.entries.get(i) {
                self.slot.insert(e.guid, i);
            }
        }
    }

    /// Looks at `guid` as it is now.
    fn look(&mut self, guid: u32, o: &mut Object) {
        self.looks += 1;
        let world = self.world();
        o.position.tie(world, guid);
        o.awake.tie(world, guid);
        o.vehicle.tie(world, guid);
        o.hibernation_distance.tie(world, guid);
        self.known.insert(guid);
        if o.vehicle.is_some() {
            self.riders.insert(guid);
        } else {
            self.riders.remove(&guid);
        }
        let at = [o.position[0], o.position[2]];
        let entry = HibEntry {
            guid,
            at,
            radius: o.wake_radius(),
            awake: *o.awake,
        };
        if (FIRST_TEMPLATE..FIRST_SPAWNED).contains(&guid) || self.movers.contains(&guid) {
            return;
        }
        match self.slot.get(&guid) {
            // Moved since it was listed: a mover from now on.
            Some(&i) if self.entries[i].at != at => {
                self.forget_entry(guid);
                self.movers.insert(guid);
            }
            Some(&i) => self.entries[i] = entry,
            None => {
                self.slot.insert(guid, self.entries.len());
                self.entries.push(entry);
            }
        }
    }

    fn forget_entry(&mut self, guid: u32) {
        if let Some(i) = self.slot.remove(&guid) {
            self.entries.swap_remove(i);
            if let Some(e) = self.entries.get(i) {
                self.slot.insert(e.guid, i);
            }
        }
    }

    /// Brings the list up to date with `objects`: all of them afresh when
    /// it lost count (objects put in or taken out of the map directly),
    /// else those come, those written to, and `also`.
    fn sync(&mut self, objects: &mut HashMap<u32, Object>, also: &[u32]) {
        let world = self.world();
        let touched = crate::watched::touched(world);
        for g in std::mem::take(&mut self.came) {
            if let Some(o) = objects.get_mut(&g) {
                self.look(g, o);
            }
        }
        if self.known.len() != objects.len() {
            self.rebuilds += 1;
            self.known.retain(|g| objects.contains_key(g));
            let gone: Vec<u32> = self
                .slot
                .keys()
                .chain(self.movers.iter())
                .chain(self.riders.iter())
                .filter(|g| !objects.contains_key(g))
                .copied()
                .collect();
            for g in gone {
                self.forget(g);
            }
            for (&g, o) in objects.iter_mut() {
                self.look(g, o);
            }
            return;
        }
        for g in touched.into_iter().chain(also.iter().copied()) {
            match objects.get_mut(&g) {
                Some(o) => self.look(g, o),
                None => self.forget(g),
            }
        }
    }

    /// The listed objects that would sleep (`true`) or wake (`false`)
    /// with the player at `at`.
    fn changes(&self, at: Vec3) -> impl Iterator<Item = (u32, bool)> + '_ {
        self.entries.iter().filter_map(move |e| {
            let d = flat(Vec3::new(e.at[0], 0.0, e.at[1]), at);
            let sleeps = e.awake && d > e.radius + HIBERNATION_MARGIN;
            let wakes = !e.awake && d <= e.radius;
            (sleeps || wakes).then_some((e.guid, sleeps))
        })
    }
}

/// The distance from `a` to `b` across the ground (x and z).
fn flat(a: Vec3, b: Vec3) -> f32 {
    (a - b).with_y(0.0).length()
}

/// Where the player's camera looks from and how wide it sees: the game
/// feeds it each tick, for `Event.ObjectIsVisible`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub eye: [f32; 3],
    /// The way it looks.
    pub forward: [f32; 3],
    /// The field of view from bottom to top, radians.
    pub fov_y: f32,
    /// The screen's width over its height.
    pub aspect: f32,
    /// How far off anything is drawn, metres ([`VISIBLE_RANGE`]).
    pub range: f32,
}

impl Camera {
    /// Whether `point` is on screen: in front of the camera, within its
    /// field of view's four sides and its range (`+y` up).
    pub fn sees(&self, point: [f32; 3]) -> bool {
        let forward = Vec3::from(self.forward).normalize_or_zero();
        let d = Vec3::from(point) - Vec3::from(self.eye);
        let depth = d.dot(forward);
        if forward == Vec3::ZERO || depth <= 0.0 || d.length() > self.range {
            return false;
        }
        let right = forward.cross(Vec3::Y).normalize_or(Vec3::X);
        let up = right.cross(forward);
        let tall = (self.fov_y * 0.5).tan();
        d.dot(up).abs() <= depth * tall && d.dot(right).abs() <= depth * tall * self.aspect
    }
}

/// One object the scripts can see.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Object {
    pub name: String,
    /// Where it stands. Written through [`Watched`], so its world's
    /// hibernation list hears that it moved.
    pub position: Watched<[f32; 3]>,
    /// Radians about the vertical axis.
    pub yaw: f32,
    /// Its whole turn (x, y, z, w) as its layer authored it, while it
    /// stands where it was authored: a parked vehicle is placed so, tilt
    /// and all. `None` once moved, or for one not from a layer.
    pub rotation: Option<[f32; 4]>,
    pub health: f32,
    pub max_health: f32,
    pub alive: bool,
    /// Labels the scripts gave it ([`labels`](Self::labels)). Private, as
    /// are its hashed labels: once it is placed they change only through
    /// [`ScriptWorld::edit_labels`], which says so for the events' label
    /// index ([`crate::events::World::labels_generation`]).
    labels: Vec<String>,
    /// Labels from the data (its template's and its own), as name hashes.
    label_hashes: Vec<u32>,
    /// The vehicle it rides in ([`Watched`]: the hibernation list keeps
    /// who rides).
    pub vehicle: Watched<Option<u32>>,
    /// Seated in `vehicle` other than at its controls: a passenger,
    /// gunner or commander (`Vehicle.Enter`'s seat `"p"`, `"g"`, `"c"`,
    /// the letters `Vehicle.GetRiders` filters by), or she boarding the
    /// scripts' helicopter as a passenger. Never its driver
    /// ([`ScriptWorld::driver_of`]).
    pub not_driving: bool,
    /// The seat it comes into the world in, by its `SeatLink` `Name`
    /// (hashed), when its vehicle's crew names one.
    pub comes_in_seat: Option<u32>,
    pub player_controlled: bool,
    /// Simulated near the player rather than hibernating
    /// ([`ScriptWorld::update_hibernation`]).
    pub awake: Watched<bool>,
    /// Its own hibernation distance, whole metres, when a script set one
    /// (`Object.SetHibernationDistance`); else its template's.
    /// From the 360 code: the engine keeps it per object as a 16-bit
    /// count, which `Object.GetHibernationDistance` reads back.
    pub hibernation_distance: Watched<Option<u16>>,
    /// Its template's `HibernationControl` `Distance`, once looked up
    /// (`Some(None)`: the template has none).
    pub template_distance: Option<Option<u16>>,
    /// Hidden by the scripts (`Object.SetVisible(o, false)`): not on
    /// screen.
    pub hidden: bool,
    /// Fuel for the player's support (`Player.GetFuel`), in the units of
    /// `Player.GetFuelCapacity`.
    pub fuel: f32,
    /// The faction it belongs to (`Ai.GetFactionGuid`): the name hash of
    /// the faction's template (`"VZ"`), as the HUD's faction guids are.
    pub faction: Option<u32>,
    /// Who killed or destroyed it, when the game knows (her, for what her
    /// shots, blasts and rams kill): `ObjectDeath` passes it on
    /// ([`crate::events::World::killer`]).
    pub killer: Option<u32>,
    /// The faction manager was told of this civilian as a casualty already
    /// (`ResolveCivCasualty`), hers or not: it does not judge their death
    /// again
    /// ([`crate::events::World::casualty_told`]).
    pub casualty_told: bool,
}

impl Object {
    /// The labels the scripts gave it (`Object.AddLabel`), and the hero's.
    pub fn labels(&self) -> &[String] {
        &self.labels
    }

    /// Its labels from the data (its template's and its own), as name
    /// hashes.
    pub fn label_hashes(&self) -> &[u32] {
        &self.label_hashes
    }

    /// It with `labels` added, for one not yet placed: placing it
    /// ([`ScriptWorld::insert`]) says its labels changed.
    #[must_use]
    pub fn with_labels<S: Into<String>>(mut self, labels: impl IntoIterator<Item = S>) -> Self {
        self.labels.extend(labels.into_iter().map(Into::into));
        self
    }

    /// It with `hashes` as its data labels, for one not yet placed.
    #[must_use]
    pub fn with_label_hashes(mut self, hashes: impl IntoIterator<Item = u32>) -> Self {
        self.label_hashes = hashes.into_iter().collect();
        self
    }

    /// Whether it has every label of `terms` that isn't negated and none
    /// that is ([`crate::events::class_terms`]).
    pub fn is_of(&self, terms: &[(u32, bool)]) -> bool {
        terms.iter().all(|&(h, not)| {
            let has = self.label_hashes.contains(&h)
                || self.labels.iter().any(|l| m2_assets::name_hash(l) == h);
            has != not
        })
    }

    /// The faction it belongs to, by its template's name (`"VZ"`): its own
    /// (a zone's), else the faction its template's name begins with (`VZ Heavy (AA
    /// Missile)`, `Chinese Soldier`): inferred from the layers' person
    /// templates, as `m2-alpha`'s `npc::faction_of`; a template's own
    /// faction link isn't read.
    pub fn faction_name(&self) -> Option<&'static str> {
        if let Some(h) = self.faction {
            return FACTIONS.into_iter().find(|f| m2_assets::name_hash(f) == h);
        }
        let n = self.name.to_ascii_lowercase();
        [
            ("vz ", "VZ"),
            ("allied ", "Allied"),
            ("chinese ", "China"),
            ("china ", "China"),
            ("guerilla ", "Guerilla"),
            ("guerrilla ", "Guerilla"),
            ("oc ", "OC"),
            ("pirate ", "Pirate"),
        ]
        .into_iter()
        .find_map(|(prefix, f)| n.starts_with(prefix).then_some(f))
    }

    /// Its labels as name hashes: those scripts gave it and the data's.
    pub fn all_labels(&self) -> Vec<u32> {
        self.labels
            .iter()
            .map(|l| m2_assets::name_hash(l))
            .chain(self.label_hashes.iter().copied())
            .collect()
    }

    /// Its hibernation `Distance`, metres, as `Object.GetHibernationDistance`
    /// answers it: the scripts' own, else its template's; -1 without
    /// hibernation data (from the 360 code: 0x82330DE0, -1.0 at
    /// 0x82DE896C).
    pub fn hibernation_distance(&self) -> f32 {
        self.distance().map_or(-1.0, f32::from)
    }

    /// Its `Distance`: the scripts' own, else its template's.
    fn distance(&self) -> Option<u16> {
        self.hibernation_distance
            .or(self.template_distance.flatten())
    }

    /// How near the player it wakes, flat: [`HIBERNATION_SCALE`] x its
    /// `Distance` (the scripts' or its template's), without one x
    /// [`HIBERNATION_DISTANCE`] (from the 360 code, `Hib_RadiusFor`).
    pub fn wake_radius(&self) -> f32 {
        self.distance().map_or(HIBERNATION_DISTANCE, f32::from) * HIBERNATION_SCALE
    }

    pub fn new(name: &str, position: [f32; 3]) -> Self {
        Self {
            fuel: 100.0,
            name: name.to_owned(),
            position: position.into(),
            health: 100.0,
            max_health: 100.0,
            alive: true,
            awake: true.into(),
            ..Self::default()
        }
    }
}

/// Something a script asked the game to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// A load is under way (the retry's, `Pg.LoadGame("retry")`): the
    /// world's own resets run now, before what the scripts do with the
    /// save (from the 360 code: 0x8230C880 runs the reset 0x8230C740
    /// before handing the scripts their data).
    LoadReset,
    /// What a script asked of a vehicle ([`crate::vehicle_state`]).
    Vehicle(crate::vehicle_state::VehicleCommand),
    /// A hijack's own requests (`crate::hijack`).
    Hijack(crate::hijack::HijackCommand),
    /// Open (or close) vehicle `guid`'s door `door`, a part's name hash
    /// (`"pivot"`): `Vehicle.OpenDoor` and `Vehicle.CloseDoor`, which the
    /// 360 queues for the vehicle to swing.
    Door {
        guid: u32,
        door: u32,
        open: bool,
    },
    /// Turn vehicle `guid`'s parts of kind `part` (1 to 8,
    /// [`vehicle_part`]) on or off: `Vehicle.SetParts`.
    Part {
        guid: u32,
        part: u8,
        on: bool,
    },
    /// Drop every goal person `guid` has (`Ai.RemoveGoal` with handle 0).
    ClearGoals {
        guid: u32,
    },
    /// Set (or clear) AI state `state` (`"Vip"`) on person `guid`
    /// (`Ai.SetState`).
    AiState {
        guid: u32,
        state: String,
        on: bool,
    },
    /// `Ai.AddInfraction(who, faction, amount)`: the faction's people who
    /// perceive `who` hold an infraction (the engine's kind 6) against
    /// them, `amount` of it; `faction` is its template's guid, or 0 for
    /// every faction.
    Infraction {
        who: u32,
        faction: u32,
        amount: f32,
    },
    /// Create `what` (an object template's name, such as `"Veyron"` or
    /// `"Explosion (Grenade)"`) as `guid`.
    Spawn {
        guid: u32,
        what: String,
        position: [f32; 3],
        yaw: f32,
    },
    /// What the natives of [crate::ported_player] ask of the game.
    Ported(crate::ported_player::PortedCommand),
    Remove(u32),
    Kill(u32),
    /// `ObjectState.SendDamage` dealt `damage` to `guid`'s node `node`
    /// (0: the whole object), leaving it `health` (`None` for the whole
    /// object); the node takes `message`, if any, and the object's
    /// `Health` took `pass_through` of the damage, leaving it
    /// `object_health` ([`crate::node_damage`]). A node destroyed by its
    /// object's death comes as one with no damage. The death itself
    /// follows as [`Command::Kill`].
    NodeDamage {
        guid: u32,
        node: u32,
        damage: f32,
        health: Option<u16>,
        message: Option<u32>,
        pass_through: f32,
        object_health: f32,
    },
    /// `Object.Revive(object, fraction)`: back in play, at that share of
    /// its most health.
    Revive {
        guid: u32,
        health: f32,
    },
    /// `Object.ApplyImpulse`: a push (kg m/s) through its centre of
    /// mass, world space, or its own space when `local` (the game turns
    /// it by the object's whole transform, as 0x82331638 does).
    Impulse {
        guid: u32,
        impulse: [f32; 3],
        local: bool,
    },
    /// `Object.ApplyPointImpulse`: a push (kg m/s) at a point, both
    /// world space, or both its own space when `local` (the game turns
    /// the push and places the point by the object's transform, as
    /// 0x82331748 does).
    PointImpulse {
        guid: u32,
        impulse: [f32; 3],
        point: [f32; 3],
        local: bool,
    },
    /// `Player.SetScopeEnabled`: whether she may use a scope now.
    ScopeEnabled(bool),
    /// `Human.SetFireLock`: whether the person may not fire.
    FireLock {
        guid: u32,
        on: bool,
    },
    /// `Sound.SetMasterVolume(volume, seconds)`.
    MasterVolume {
        volume: f32,
        seconds: f32,
    },
    /// `Camera.SetYaw`: the camera turned to this yaw (radians).
    CameraYaw(f32),
    /// `ObjectState.StartEmitter` / `StopEmitter` (0x823341F0,
    /// 0x82334298): an effect template started on the object's hardpoint,
    /// or stopped, by the two name hashes the scripts give. From the 360
    /// code: the second argument is the hardpoint `Effect_StartOnHardpoint`
    /// (0x8222FA68) places it on, the third the template it spawns.
    Emitter {
        guid: u32,
        hardpoint: u32,
        effect: u32,
        on: bool,
    },
    /// `Object.PlayMaterialAnimation(object, name, loop)`.
    MaterialAnimation {
        guid: u32,
        name: String,
        looped: bool,
    },
    /// `Graphics.SetShadowBaseDistance(metres)`.
    ShadowBaseDistance(f32),
    /// `VO.SetCinematicMode(on)`.
    VoCinematic(bool),
    /// The armies go for `guid` before anything else
    /// (`Ai.SetPriorityTarget`).
    PriorityTarget(u32),
    Move {
        guid: u32,
        position: [f32; 3],
    },
    Turn {
        guid: u32,
        yaw: f32,
    },
    SetHealth {
        guid: u32,
        health: f32,
    },
    /// An AI order: `goal` is the game's name for it ("MoveTo", "Idle",
    /// "Exit", "Pickup", "HeliLand", ...).
    Goal {
        guid: u32,
        goal: String,
        location: Option<[f32; 3]>,
        target: Option<u32>,
        /// Its `Haste`, if given (PmcCon001's garage smash gives 1).
        haste: Option<f32>,
        /// A `PathMove`'s own settings ([`crate::path_order`]); `None`
        /// for other goals.
        path: Option<crate::path_order::PathOrder>,
    },
    /// An AI order of [`crate::ai_order`]: `guid` is to get into a seat or
    /// out of it, stop, face, speak, attack, take off.
    Order {
        guid: u32,
        order: crate::ai_order::Order,
    },
    ExitVehicle(u32),
    /// Whether a helicopter idling on its goal keeps its rotor turning
    /// (`MaintainRotorSpeed` on `Ai.Goal` or `Ai.Deploy`; the 360's idle
    /// task 0x822AF0E0 then sends a lift of 5.0, else -1): `guid` is the
    /// one the goal is for (its pilot, or the vehicle a deploy names).
    KeepRotor {
        guid: u32,
        keep: bool,
    },
    /// A person keeps near `target` (`Ai.Role` `Follow`: a VIP being
    /// delivered, `MrxFollow`), within `near` metres (its
    /// `MoveDistance`); `None`: no longer following (another role).
    Follow {
        guid: u32,
        target: Option<u32>,
        near: f32,
        /// The whole role ([`crate::follow_role`]); `None` with no target.
        role: Option<crate::follow_role::FollowRole>,
    },
    /// Open a gate or door (`Object.OpenGate`): PmcCon001's villa doors
    /// as the player comes near them.
    OpenGate(u32),
    /// The `Ai.Deliver` order just given to helicopter pilot `0` is
    /// careless: its load is dropped on the move (the order's sixth
    /// value, the scripts' `bCareless`; 0x82311C50 reads it as a bool,
    /// 0x822DC468 sets the goal's +0x3C by it).
    CarelessDelivery(u32),
    /// A road junction is opened to traffic or closed (`Pg.EnableIntersection(on,
    /// object)`): ChiCon002 closes the two segments of the Maracaibo
    /// bridge it is about to bring down.
    Intersection {
        guid: u32,
        on: bool,
    },
    /// An AI takes part in the living world or stops (`Ai.LivingWorld`
    /// with `Attrib = "LivingWorldBehaviour"`): `MrxFollow` turns it off
    /// for someone following her.
    LivingWorld {
        guid: u32,
        on: bool,
    },
    /// Shut a gate or door again (`Object.CloseGate`).
    CloseGate(u32),
    /// Whether `guid` may take up its weapons (`Human.DisableWeapons` and
    /// `EnableWeapons`): the HQ's briefings put the starter's and the
    /// player's away, a teleport the hero's while she moves.
    Weapons {
        guid: u32,
        on: bool,
    },
    /// Whether vehicle `guid` may be got into (`Vehicle.Usable(vehicle,
    /// usable)`): story vehicles the scripts keep for themselves (JetCon001's
    /// scramble copter, ChiCon009's ZBD2000, a race's tank).
    Usable {
        guid: u32,
        on: bool,
    },
    /// An AI's haste from here on (`Ai.SetHaste(ai, haste)`), held to
    /// 0..=2 as the 360 code does (82311968).
    SetHaste {
        guid: u32,
        haste: f32,
    },
    /// An AI keeps within `radius` metres of a point (`Ai.Anchor`): `at`,
    /// or where `target` is, as the call gave one (from the 360 code,
    /// 82310EB8: `AnchorGuid`, else `AnchorPosition`, else where the AI
    /// itself stands).
    Anchor {
        guid: u32,
        radius: f32,
        target: Option<u32>,
        at: Option<[f32; 3]>,
    },
    /// An object fades from sight over `seconds` (`Object.FadeOut(object,
    /// seconds, flag)`): from the 360 code (0x821B8630) its alpha goes
    /// from 1 to 0 over them; with `flag` it then goes (the scripts' world
    /// removes it and sends [`Command::Remove`]). OilCon001's executive
    /// leaves this way.
    FadeOut {
        guid: u32,
        seconds: f32,
        flag: bool,
    },
    /// An ambience by name starts or stops (`Sound.CueAmbience`,
    /// `Sound.StopAmbience`).
    Ambience {
        name: String,
        on: bool,
    },
    /// The spawners attached to object `guid` are changed
    /// (`Ai.TweakAttachedSpawners`, `...InGroup`): the object's whole
    /// record as it stands after the call ([`crate::spawner_tweak`]); one
    /// with nothing set means the object has none any more.
    TweakSpawners {
        guid: u32,
        record: Box<crate::spawner_tweak::SpawnerRecord>,
    },
    /// The player's fuel goes up by this (`Player.AddFuel`: a fuel
    /// pickup's script), up to the tanks' capacity.
    AddFuel(f32),
    /// The soldiers of faction `faction` (its template's name: `OC`,
    /// `Allied`) pursue the player for `seconds`, or until the scripts
    /// clear it (`None`: `Pg.LockPursuit`, a custom pursuit of -1 s).
    Pursuit {
        faction: String,
        seconds: Option<f32>,
    },
    /// A locked or custom pursuit ends (`Pg.ClearPursuitLock`,
    /// `Pg.ClearCustomPursuit`).
    PursuitClear,
    /// Character `guid` plays keyed action `action` (`Human.DoAction`).
    DoAction {
        guid: u32,
        action: String,
    },
    /// Character `guid` puts down whom it carries (`Human.Drop`).
    Drop(u32),
    /// Play the clip named `clip` once on character `guid`, holding them
    /// in it (`Human.PlayRawAnimation`: the faction HQs' animated
    /// briefings); the game reports the clip's events back
    /// ([`crate::mission::Mission::animation_event`]). `driven`: the
    /// clip's root moves them off their place, as it was made to.
    RawClip {
        guid: u32,
        clip: String,
        driven: bool,
    },
    /// Character `guid` wears model `model` from now on
    /// (`Player.SetOutfit`: the wardrobe's pick, `pmc_hum_jen_v3`).
    Outfit {
        guid: u32,
        model: String,
    },
    /// Seat a character in a vehicle (seat as the scripts name it, `"d"`
    /// for the driver); `instant` skips the climb-in.
    EnterVehicle {
        guid: u32,
        vehicle: u32,
        seat: String,
        instant: bool,
    },
    /// A script set a helicopter's winch state (`Object.SetWinchState`:
    /// 0 retracted, 1 deployed, 2 deploying, 3 retracting).
    WinchState {
        carrier: u32,
        state: u8,
    },
    /// Hook cargo onto a carrier's winch, or let it go (`carrier` `None`).
    Winch {
        cargo: u32,
        carrier: Option<u32>,
    },
    /// Stream a layer in or out; report it done with
    /// [`crate::layers::finished`].
    Layer {
        op: crate::layers::LayerOp,
        name: String,
    },
    /// The scripts asked for a game state (`"WaitForStreaming"`): the
    /// game goes into it, and sets [`ScriptWorld::game_state`] back to
    /// `"Game"` when it is done (the world has streamed in).
    GameState(String),
    /// Put an atmosphere region (`rgn_atmo_carmonaislandrain`) on its
    /// record named `setting` (`"night"`).
    Atmosphere {
        region: u32,
        setting: String,
    },
    /// Atmosphere changes from now on happen at once (true) or ease in
    /// over their records' time (false).
    AtmosphereImmediate(bool),
    /// A mission script's `Graphics.Atmosphere.Begin`..`End`: its light,
    /// eased in over `End`'s time ([`crate::atmosphere_natives`]).
    ScriptLight(m2_engine::atmosphere::ScriptAtmosphere),
    /// The loading screen up (true) or down (`Net.SetLoadingScreen`): the
    /// teleport helpers and state changes put it up before a move, and
    /// `MrxState._GlobalExit` takes it down once the states it waited for
    /// are over.
    LoadingScreen(bool),
    /// A call the game only needs to hear about:
    /// `"Pg.ContractActivated"`, `"Pg.ContractCompleted"`, ...
    Notify(String),
    /// Save the game now, in slot `slot`: the scripts' retry save as a
    /// contract starts (`Pg.SaveGame("retry")`, kept in memory, not
    /// written: [`ScriptWorld::retry_save`]), and their autosaves (`Sys.RequestAutosave`
    /// after a contract, `Pg.SaveGame("autosave")`) in slot [`AUTOSAVE`].
    Save {
        slot: String,
    },
    /// The scripts gave the player a support item free
    /// (`MrxSupportData.AddFreebie`): its key (`"VzaCon01_SatBomb"`), how
    /// many, and the most she may hold, if they said.
    Freebie {
        key: String,
        quantity: u32,
        limit: Option<u32>,
    },
    /// The scripts took a free support item back
    /// (`MrxSupportData.RemoveFreebie`), by its key.
    RemoveFreebie(String),
    /// A scripted voice line (`VO.Cue`): `cue` names it
    /// (`"Fiona-In-Mission-Contract-Vz01-146"`), `speaker` says it
    /// (`None`: over the radio). Report its length with
    /// [`crate::mission::Mission::line_length`].
    Say {
        id: u32,
        speaker: Option<u32>,
        cue: String,
    },
    /// Stop line `id` (`VO.Cancel`).
    Hush(u32),
    /// `guid` can (no longer) be hurt: on while the scripts hold any
    /// reason for it (`"MrxState"` while the screen fades, `"Fanfare"`).
    Invincible {
        guid: u32,
        on: bool,
    },
    /// `guid` can (no longer) be killed, though it can be hurt: on while
    /// the scripts hold any reason for it (`Object.SetUnkillable`).
    Unkillable {
        guid: u32,
        on: bool,
    },
    /// Whether `guid`'s body may be cleared away once dead
    /// (`Human.SetAllowCorpseCleanup`; the verify objective keeps a
    /// target's until it is photographed).
    CorpseCleanup {
        guid: u32,
        allow: bool,
    },
    /// Play a music cue (`mu_fac_pmc_explore_01`), looped unless it is a
    /// one-shot, in place of what plays; `None` stops the music.
    Music(Option<String>),
    /// Run the world's sounds through this reverb, or none
    /// (`Sound.SetReverb`, `Sound.SetReverbPreset`).
    Reverb(Option<m2_engine::reverb::ReverbPreset>),
    /// Play a sound cue by name (`Sound.CueSound`):
    /// `"ui_HUD_Objective_New"`; `at` the object it sounds from (`None`:
    /// flat, as the interface's sounds).
    CueSound {
        at: Option<u32>,
        cue: String,
    },
    /// Stop a sound cue started with [`Command::CueSound`]
    /// (`Sound.StopSound`): the scripts name it by where it sounds from
    /// and its cue, never by a handle.
    StopSound {
        at: Option<u32>,
        cue: String,
    },
    /// Fade sound category `category` (`non_ui`, `chatter`, `music`,
    /// `vo`) to `level` over `seconds` (`Sound.FadeCategoryDown`/`Up`:
    /// the world ducks under a radio conversation, and more in the
    /// survival rescue).
    FadeSound {
        category: String,
        level: f32,
        seconds: f32,
    },
    /// Play sound category `category` at `pitch` times its own, gliding
    /// over `seconds` (`Sound.PitchCategoryActivate`/`Deactivate`: the
    /// survival rescue slows the world).
    PitchSound {
        category: String,
        pitch: f32,
        seconds: f32,
    },
    /// The player can't be killed while on (`Player.SetHealthClamp`): her
    /// health stops short of nothing, for the survival system to step in.
    HealthClamp(bool),
    /// Her survival mode on or off (`Player.SetSurvivalMode`): while on, the
    /// 360 cuts the damage others do her (0x822889F8). `beat`: the call's
    /// third argument (true unless given false; 0x8233D030), whether the
    /// screen beats in it (the player's +0x188, 0x8243AED8).
    SurvivalMode {
        on: bool,
        beat: bool,
    },
    /// A voice bank the scripts load (`true`) or let go (`false`) by its
    /// localised name (`vo_job_pmc.english`): `MrxSoundBanks.LoadTempBank`
    /// and `LoadSoundBank` for an HQ's briefings and a contract's lines,
    /// whose cue tables and sounds are not among the resident sets.
    VoiceBank {
        name: String,
        load: bool,
    },
    /// The player's controls on or off (`Player.SetInputEnabled`): the
    /// state system turns them off on entering a loading fade and back on
    /// once the screen has faded in.
    InputEnabled(bool),
    /// `who` now carries weapons of these templates, in order, each with
    /// nothing in reserve (`Human.Inventory.SetAllWeapons`: VzaCon001
    /// hands her a carbine, grenades and C4).
    Loadout {
        who: u32,
        weapons: Vec<String>,
    },
    /// A script set the reserve of `who`'s weapon of template `weapon`
    /// (`Weapon.SetReserveAmmo`).
    Reserve {
        who: u32,
        weapon: String,
        rounds: u32,
    },
    /// `who` let go of their weapon of template `weapon`
    /// (`Human.Inventory.DropWeapon`: Carmona, seated, is disarmed).
    DropWeapon {
        who: u32,
        weapon: String,
    },
    /// An aircraft of template `what` flies in level from `from` to `to`
    /// at `speed` m/s (`Airstrike.Flyby`); report it there with
    /// [`crate::mission::Mission::flyby_arrived`].
    Flyby {
        guid: u32,
        what: String,
        from: [f32; 3],
        to: [f32; 3],
        speed: f32,
    },
    /// Ordnance of template `what` (`"Cluster Bomb Projectile"`) sets off
    /// from `at`, aimed at `target` (an object, else the point) if it
    /// homes; report it going off with
    /// [`crate::mission::Mission::ordnance_burst`].
    Ordnance {
        guid: u32,
        what: String,
        at: [f32; 3],
        launch: crate::airstrike::Launch,
        fuse: crate::airstrike::Fuse,
        target: Option<(Option<u32>, [f32; 3])>,
        owner: Option<u32>,
    },
    /// An effect (`global_particle_airstrike_fuelairbomb`) at `at`,
    /// facing `direction` (`Airstrike.SpawnDirectedObject`).
    DirectedEffect {
        guid: u32,
        what: String,
        at: [f32; 3],
        direction: [f32; 3],
    },
    /// `who` takes up a designator (`Airstrike.EquipDesignator`: `kind`
    /// is its template, `"Smoke Designator"`), as weapon `weapon`; when
    /// she throws it, tell [`crate::mission::Mission::designator_thrown`].
    EquipDesignator {
        who: u32,
        weapon: u32,
        kind: String,
    },
    /// `who` puts the designator away (`Airstrike.RemoveDesignator`).
    RemoveDesignator {
        who: u32,
    },
    /// The camera takes the engine's named shot `shot`
    /// (`"OverTheShoulderLeft"`) from object `base` to `target`
    /// (`Camera.SetShot`), until the scene ends ([`Command::Cinematic`]).
    CameraShot {
        shot: String,
        base: u32,
        target: u32,
    },
    /// A scene of the scripts' begins (true) or ends
    /// (`Player.SetCinematicMode`): on its end the camera is hers again.
    Cinematic(bool),
    /// `Camera.SetPitch(camera, degrees)` on her camera, radians
    /// (0x82316D10 posts `0xDD8FBBCF` with the degrees made radians): each
    /// camera takes it its own way (the helicopter's sets its pitch, the
    /// car's its pitch offset, on foot it is added to the 0..1).
    CameraPitch(f32),
    /// The player's aiming is on or off (`Player.SetAimMode(player, on)`):
    /// the HQ turns it off as she goes in, with `Human.DisableWeapons`,
    /// and on again as she leaves; off, she has no reticle.
    AimMode(bool),
}

/// An action the player can take beside an object (`Pg.AddContextAction`):
/// the HQ's exits and entrances, talking to a starter, the wardrobe.
///
/// From the scripts: `Pg.AddContextAction(guid, text, reach, 0, 0, 255,
/// reach, false)`; the HQ's exits pass 2 (twice), a starter's talk 4, the
/// wardrobe only its guid, text and 1. The third argument is taken as how
/// near (metres) she must stand: inferred, as the only distance-like value
/// every call gives, growing with the size of what is used; the rest are
/// not read. `Event.ContextAction` `{ 0, guid }` waits for her to take it.
#[derive(Clone, Debug, PartialEq)]
pub struct ContextAction {
    /// The prompt's text id (`[ContextAction.Exit]`).
    pub text: String,
    /// Metres from the object within which it is offered.
    pub reach: f32,
}

/// Reach (metres) for a context action whose call gives none. From the
/// 360 code: `Pg.AddContextAction` (0x823381E8) defaults its reach to the
/// constant 2.0 at 0x820C77A4.
pub const CONTEXT_REACH: f32 = 2.0;

/// The pursuit (`Pg.SetPursuit`, `LockPursuit`, `SetCustomPursuit`,
/// `GetPursuitState`): the faction manager raises its level by one each
/// time a faction at its lowest standing reports her (`IncrementPursuit`,
/// at most 3), and the story locks one for a scene (ChiCon003's Allied, a
/// VZ chase).
///
/// From the scripts: the calls and their arguments, the level read back as
/// `GetPursuitState().Level`, and the level times (`SetPursuitLevelTimes(120,
/// 300)`). From the 360 code: how long one lasts is the engine's clock's
/// ([`PursuitClock`]): the seconds a level starts at (0x822384C0, from
/// the level times or their defaults 200 and 400), run down a second at a
/// time until it is over (0x82238020); `SetPursuitSeconds` sets them
/// outright (0x82238570).
#[derive(Debug, Default)]
pub struct Pursuit {
    /// Seconds a pursuit lasts below level 3 and at it, once set.
    pub times: Option<(f32, f32)>,
    /// The level under way (0: none).
    pub level: i64,
    /// The faction pursuing (its template's guid).
    pub faction: Option<u32>,
    /// The engine's own pursuit, which sends the faction's units
    /// ([`PursuitClock`]).
    pub clock: PursuitClock,
    /// What the scripts hold back from being sent
    /// ([`PursuitRestrictions`]).
    pub restrict: PursuitRestrictions,
    /// A custom pursuit's lists, while one is under way
    /// ([`CustomPursuit`]).
    pub custom: Option<CustomPursuit>,
    /// Counts the custom pursuits started, so a reader knows a new one
    /// (its lists shuffled afresh).
    pub custom_serial: u32,
}

/// The kinds of unit a pursuit sends, in the 360's order (0x8223A8C0
/// turns the scripts' names into these: `Human`, `Car`, `Tank`, `Boat`,
/// `Helicopter` or `Heli`).
pub const PURSUIT_KINDS: [&str; 5] = ["Human", "Car", "Tank", "Boat", "Helicopter"];

/// The six factions' order (`Faction_InitIndex` 0x82236010), by their
/// templates' names.
pub const PURSUIT_FACTIONS: [&str; 6] = ["Allied", "China", "Guerilla", "OC", "Pirate", "VZ"];

/// Her states a custom pursuit's lists are kept by: the pursuit counts
/// table's `Player Is` names (0x82B7C698), in the 360's order. The map
/// the custom table's entries are looked up in (0x8356CCB0, read by
/// 0x8223B568) is the one 0x82237790 fills from that table.
pub const PURSUIT_STATES: [&str; 6] = ["Heli", "Tank", "Boat", "OffRoad", "Stopped", "Driving"];

/// Most unit entries a custom pursuit's table is read for (0x8233A118
/// stops at 1,024).
pub const CUSTOM_UNITS_MAX: usize = 1024;

/// A custom pursuit's own lists (`Pg.SetCustomPursuit` 0x8233A858).
///
/// From the 360 code: the table is a list of entries `{state, units,
/// counts}` (`lua_ParseCustomPursuit` 0x8233A458). `state` is one of
/// [`PURSUIT_STATES`] by name (any case); an entry with another is
/// skipped. `counts` is a list of `{kind, n}`: how many of that kind it
/// wants out while she is in that state (0x8233A320; n below 1 skipped,
/// a later one for the same kind replaces an earlier one). `units` is a
/// list of `{kind, template, n}`: the template goes into that state and
/// kind's list n times (0x8233A118). `Pursuit_SetCustom` (0x8223A4F8)
/// starts nothing when the counts sum to less than 1, or no template was
/// listed; each list is then shuffled (0x82235E70) and sent from round
/// and round (0x82235E08), with no levels: the counts stand in for the
/// ordinary table's three (0x822371F8). From the samples: the six mission
/// scripts that start one (`MrxFactionManager.SetCustomPursuit`) pass
/// `-1` s and tables of the kind above (for example M151s, by her
/// state, with their own counts).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CustomPursuit {
    /// Wanted out, by her state's index ([`PURSUIT_STATES`]) and the
    /// kind's ([`PURSUIT_KINDS`]). Kept as the 360 keeps them, a byte.
    pub counts: [[i8; 5]; 6],
    /// The templates, by her state's index and the kind's, each listed as
    /// many times as its entry says.
    pub lists: [[Vec<String>; 5]; 6],
}

impl CustomPursuit {
    /// Reads the scripts' table (`None`: nothing would start).
    pub fn read(table: &Table) -> Option<Self> {
        let text = |v: &Value| match v {
            Value::String(s) => Some(s.to_string_lossy().to_string()),
            _ => None,
        };
        // `mlua::Integer` is i64 on the host and i32 on i686: the cast
        // narrows on one and is a no-op on the other.
        #[allow(clippy::unnecessary_cast)]
        let int = |v: &Value| match v {
            Value::Integer(i) => Some(*i as i32),
            Value::Number(n) => Some(*n as i32),
            _ => None,
        };
        let mut out = Self::default();
        let mut listed = 0usize;
        let mut templates = 0i64;
        for entry in table.sequence_values::<Value>().map_while(Result::ok) {
            let Value::Table(entry) = entry else {
                continue;
            };
            let Some(state) = entry
                .raw_get::<Value>(1)
                .ok()
                .as_ref()
                .and_then(text)
                .and_then(|n| {
                    PURSUIT_STATES
                        .iter()
                        .position(|s| s.eq_ignore_ascii_case(&n))
                })
            else {
                continue;
            };
            if let Ok(Value::Table(counts)) = entry.raw_get::<Value>(3) {
                for c in counts.sequence_values::<Value>().map_while(Result::ok) {
                    let Value::Table(c) = c else { continue };
                    let n = c
                        .raw_get::<Value>(2)
                        .ok()
                        .as_ref()
                        .and_then(int)
                        .unwrap_or(0);
                    let kind = c
                        .raw_get::<Value>(1)
                        .ok()
                        .as_ref()
                        .and_then(text)
                        .and_then(|k| pursuit_kind(&k));
                    if let (true, Some(kind)) = (n >= 1, kind) {
                        out.counts[state][kind] = n as i8;
                    }
                }
            }
            if let Ok(Value::Table(units)) = entry.raw_get::<Value>(2) {
                for u in units.sequence_values::<Value>().map_while(Result::ok) {
                    if listed >= CUSTOM_UNITS_MAX {
                        break;
                    }
                    let Value::Table(u) = u else { continue };
                    let field = |i: usize| u.raw_get::<Value>(i).ok();
                    let kind = field(1)
                        .as_ref()
                        .and_then(text)
                        .and_then(|k| pursuit_kind(&k));
                    let template = field(2).as_ref().and_then(text).filter(|t| !t.is_empty());
                    let (Some(kind), Some(template)) = (kind, template) else {
                        continue;
                    };
                    let n = field(3).as_ref().and_then(int).unwrap_or(0);
                    listed += 1;
                    templates += i64::from(n);
                    for _ in 0..n.max(0) {
                        out.lists[state][kind].push(template.clone());
                    }
                }
            }
        }
        let wanted: i32 = out.counts.iter().flatten().map(|&n| i32::from(n)).sum();
        (wanted >= 1 && templates >= 1).then_some(out)
    }

    /// Wanted out of `kind` while she is in `state` (their indices).
    pub fn wanted(&self, state: usize, kind: usize) -> usize {
        self.counts
            .get(state)
            .and_then(|k| k.get(kind))
            .map_or(0, |&n| n.max(0) as usize)
    }
}

/// A pursuit kind's index from its name (0x8223A8C0); none for others.
pub fn pursuit_kind(name: &str) -> Option<usize> {
    match name.to_ascii_lowercase().as_str() {
        "human" => Some(0),
        "car" => Some(1),
        "tank" => Some(2),
        "boat" => Some(3),
        "helicopter" | "heli" => Some(4),
        _ => None,
    }
}

/// A faction's index from its template's name (`Faction_Index`
/// 0x822360C0); none for others.
pub fn pursuit_faction(name: &str) -> Option<usize> {
    PURSUIT_FACTIONS
        .iter()
        .position(|f| f.eq_ignore_ascii_case(name))
}

/// The scripts' restrictions on what a pursuit sends, as the 360 keeps
/// them: one flag for all (0x8313414D, `Pg.RestrictAllPursuit`), one per
/// faction (six bytes at 0x82F0BEE0, `RestrictPursuitFaction`) and one
/// per kind of unit (five at 0x82F0BEE8, `RestrictPursuitType`), cleared
/// by group (`ClearPursuitRestrictions`, 0x82239F58). The pursuit's send
/// (0x822371F8) sends nothing while the first or the pursuing faction's
/// is set, and no unit of a kind whose flag is set.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PursuitRestrictions {
    pub all: bool,
    pub factions: [bool; 6],
    pub kinds: [bool; 5],
}

impl PursuitRestrictions {
    /// Sets flag `i` of `flags` by the scripts' `mode`: 1 held, 0 free,
    /// -1 every other held and this one free (0x82339BF8, 0x82339D18).
    fn set<const N: usize>(flags: &mut [bool; N], i: usize, mode: i64) {
        match mode {
            -1 => {
                *flags = [true; N];
                flags[i] = false;
            }
            0 => flags[i] = false,
            1 => flags[i] = true,
            _ => {}
        }
    }

    /// `RestrictPursuitFaction(faction, mode)` by the faction's index.
    pub fn faction(&mut self, i: usize, mode: i64) {
        Self::set(&mut self.factions, i, mode);
    }

    /// `RestrictPursuitType(kind, mode)` by the kind's index.
    pub fn kind(&mut self, i: usize, mode: i64) {
        Self::set(&mut self.kinds, i, mode);
    }

    /// `ClearPursuitRestrictions(all, factions, kinds)`.
    pub fn clear(&mut self, all: bool, factions: bool, kinds: bool) {
        if all {
            self.all = false;
        }
        if factions {
            self.factions = [false; 6];
        }
        if kinds {
            self.kinds = [false; 5];
        }
    }

    /// Whether a pursuit by faction `faction` (its index; none for one
    /// out of the six) may send units of kind `kind` (its index).
    pub fn sends(&self, faction: Option<usize>, kind: usize) -> bool {
        !self.all
            && !faction.is_some_and(|f| self.factions.get(f) == Some(&true))
            && !self.kinds.get(kind).copied().unwrap_or(false)
    }
}

/// The engine's pursuit, as the 360 code keeps it (its manager at
/// 0x822371F8..0x8223A900): one faction at a time, at a level (0 to 2:
/// the pursuit tables' `Threat1` to `Threat3`) that its seconds left
/// decide. While it is active the faction's units are sent up to the
/// table's count for the level (the game's side, `crate::reinforce`).
///
/// From the 360 code: the defaults (0x82236410: level times 200 and 400,
/// at most 700 s and level 2), the level a number of seconds makes
/// (0x82238670: under 1 none, under the first time 0, from the second 2,
/// else 1), the seconds a level starts at (0x822384C0: the first time's
/// half, at most 100; the middle of the two times, at most the first
/// plus 100; the middle of the second and the most, at most the second
/// plus 100), `SetPursuit` (0x82238398: level 1 to 3 as 0 to 2, an
/// active one kept unless forced), `SetPursuitSeconds` (0x82238570: its
/// seconds, the level they make), a lock (0x823390C8) and the clock
/// (0x82238020: a second off each whole second unlocked, the level
/// dropping with it, over once below level 0).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PursuitClock {
    /// Under way (`GetPursuitState().Active`).
    pub active: bool,
    /// Held where it is (`LockPursuit`).
    pub locked: bool,
    /// The faction (its template's guid).
    pub faction: Option<u32>,
    /// Seconds left, whole.
    pub seconds: i32,
    /// Its level, 0 to [`max_level`](Self::max_level); -1 when none.
    pub level: i32,
    /// Where levels 1 and 2 start, in seconds left (`SetPursuitLevelTimes`).
    pub times: (i32, i32),
    /// The most seconds it may have.
    pub max_seconds: i32,
    /// The highest level it may reach.
    pub max_level: i32,
    /// A custom pursuit is under way (0x83134155, `SetCustomPursuit`):
    /// the level stays where it started, and it ends when its seconds run
    /// out.
    pub custom: bool,
    /// The part of a second run since the last whole one.
    carry: f32,
}

impl Default for PursuitClock {
    fn default() -> Self {
        Self {
            active: false,
            locked: false,
            faction: None,
            seconds: 0,
            level: -1,
            times: (200, 400),
            max_seconds: 700,
            max_level: 2,
            custom: false,
            carry: 0.0,
        }
    }
}

impl PursuitClock {
    /// The level `seconds` left make (-1: over).
    pub fn level_of(&self, seconds: i32) -> i32 {
        if seconds < 1 {
            -1
        } else if seconds < self.times.0 {
            0
        } else if seconds >= self.times.1 {
            self.max_level.min(2)
        } else {
            self.max_level.min(1)
        }
    }

    /// The seconds a pursuit at `level` starts with.
    pub fn start_of(&self, level: i32) -> i32 {
        let (a, b) = self.times;
        let s = match level {
            0 => (a / 2).min(100),
            1 => ((a + b) / 2).min(a + 100),
            2 => ((b + self.max_seconds) / 2).min(b + 100),
            _ => 0,
        };
        s.min(self.max_seconds)
    }

    /// Ends it.
    pub fn end(&mut self) {
        self.active = false;
        self.locked = false;
        self.faction = None;
        self.seconds = 0;
        self.level = -1;
        self.carry = 0.0;
    }

    /// `SetPursuit(faction, level, force)`: starts one at `level` (1 to 3);
    /// one under way stays unless `force`. False if it didn't start (a
    /// custom or locked one under way, 0x82238398).
    pub fn set(&mut self, faction: u32, level: i32, force: bool) -> bool {
        if self.custom || self.locked || (self.active && !force) || level < 1 {
            return false;
        }
        self.end();
        self.level = (level - 1).min(self.max_level);
        self.seconds = self.start_of(self.level);
        self.faction = Some(faction);
        self.active = true;
        true
    }

    /// `SetPursuitSeconds(faction, seconds, force)`: starts one with
    /// `seconds` left, at the level they make.
    pub fn set_seconds(&mut self, faction: u32, seconds: i32, force: bool) -> bool {
        if self.locked || (self.active && !force) || seconds < 1 {
            return false;
        }
        self.end();
        self.seconds = seconds.min(self.max_seconds);
        self.level = self.level_of(self.seconds);
        self.faction = Some(faction);
        self.active = true;
        true
    }

    /// `LockPursuit(faction, level)`: held at `level` until cleared.
    pub fn lock(&mut self, faction: u32, level: i32) {
        self.end();
        self.level = (level - 1).clamp(0, self.max_level);
        self.seconds = self.start_of(self.level);
        self.faction = Some(faction);
        self.active = true;
        self.locked = true;
    }

    /// Runs on by `dt` seconds (0x82238020): a custom one ends once its
    /// seconds are gone, any other drops a level at a time to the level
    /// its seconds make.
    pub fn step(&mut self, dt: f32) {
        if !self.active {
            return;
        }
        self.carry += dt;
        let whole = self.carry.floor();
        self.carry -= whole;
        if whole < 1.0 || self.locked {
            return;
        }
        self.seconds -= whole as i32;
        if self.custom {
            if self.seconds < 1 {
                self.level_down();
            }
            return;
        }
        while self.active && self.level_of(self.seconds) < self.level {
            self.level_down();
        }
    }

    /// One level up (`Pursuit_LevelUp` 0x82238320): not while custom or
    /// locked, nor from level 3 (index 2); at most its highest level, its
    /// seconds then where that level starts.
    pub fn level_up(&mut self) {
        if self.custom || self.locked || self.level >= 2 {
            return;
        }
        self.level = (self.level + 1).min(self.max_level);
        self.seconds = self.start_of(self.level);
    }

    /// One level down (`Pursuit_LevelDown` 0x822382A8): a custom one is
    /// cleared; at the lowest level it ends; else a level down, its
    /// seconds where that level starts.
    pub fn level_down(&mut self) {
        if self.custom {
            self.clear_custom();
        } else if self.level <= 0 {
            self.end();
        } else {
            self.level -= 1;
            self.seconds = self.start_of(self.level);
        }
    }

    /// Adds `seconds` (`Pursuit_AddSeconds` 0x822381F8; less than 0
    /// takes them): under way and unlocked, up to the most it may have,
    /// then a level up at a time while the seconds make a higher level.
    pub fn add_seconds(&mut self, seconds: i32) {
        if !self.active || self.locked {
            return;
        }
        if seconds < 0 {
            return self.take_seconds(-seconds);
        }
        self.seconds = (self.seconds + seconds).min(self.max_seconds);
        while self.level_of(self.seconds) > self.level {
            let was = self.level;
            self.level_up();
            // A custom one at its level never rises (the 360 would loop).
            if self.level == was {
                break;
            }
        }
    }

    /// Takes `seconds` (`Pursuit_RemoveSeconds` 0x82238168): under way
    /// and unlocked, then a level down at a time while the seconds make
    /// a lower level (ending it below the first).
    pub fn take_seconds(&mut self, seconds: i32) {
        if !self.active || self.locked {
            return;
        }
        if seconds < 0 {
            return self.add_seconds(-seconds);
        }
        self.seconds -= seconds;
        while self.active && self.level_of(self.seconds) < self.level {
            self.level_down();
        }
    }

    /// `SetMaxPursuitLevel(level)` (0x82339F28): 1 to 3; one under way
    /// above it comes down to it.
    pub fn set_max_level(&mut self, level: i32) {
        if !(1..=3).contains(&level) {
            return;
        }
        self.max_level = level - 1;
        if self.active && self.max_level < self.level {
            self.level = self.max_level;
        }
    }

    /// `SetMaxPursuitTime(seconds)` (0x82339FE0): above 0; one under way
    /// with as many or more comes down to it.
    pub fn set_max_seconds(&mut self, seconds: i32) {
        if seconds <= 0 {
            return;
        }
        self.max_seconds = seconds;
        if self.active && seconds <= self.seconds {
            self.seconds = seconds;
        }
    }

    /// A custom pursuit (`Pursuit_SetCustom` 0x8223A4F8): any under way
    /// ends; it runs at the middle level, for `seconds`, or with none (the
    /// scripts' seconds below 0) for 100 s, locked until cleared.
    pub fn start_custom(&mut self, faction: Option<u32>, seconds: Option<i32>) {
        self.clear_custom();
        self.end();
        self.custom = true;
        self.faction = faction;
        self.active = true;
        self.level = 1;
        match seconds {
            Some(s) => self.seconds = s,
            None => {
                self.seconds = 100;
                self.locked = true;
            }
        }
    }

    /// `ClearCustomPursuit` (`Pursuit_ClearCustom` 0x8223A838): ends a
    /// custom pursuit under way; any other runs on.
    pub fn clear_custom(&mut self) {
        if self.custom {
            self.end();
            self.custom = false;
        }
    }

    /// `GetPursuitState().Level`: its level counted from 1, 0 when none.
    pub fn shown_level(&self) -> i64 {
        if self.active {
            i64::from(self.level + 1)
        } else {
            0
        }
    }
}

impl Pursuit {
    /// Seconds the pursuit under way lasts: what its clock has left
    /// ([`PursuitClock::seconds`]); none when it is not under way.
    pub fn seconds(&self) -> Option<f32> {
        (self.clock.active && !self.clock.locked).then_some(self.clock.seconds as f32)
    }
}

/// How long after a honk the friendly faction gates know she is in her
/// vehicle, seconds (invented: the gate script needs her within 20 m to
/// judge her, and the game's text says only that she must honk). Disguised
/// as the gate's faction, she needs none ([`crate::events::World::unheard_at_gate`]).
pub const HONK_HEARD: f32 = 3.0;

/// The reserve that stands for infinite ammunition
/// (`Object.SetInfiniteAmmo`), rounds (invented).
pub const INFINITE_RESERVE: u32 = 999;

/// `Pg.GetTetherDiameterStart`'s answer, metres (from the 360 code,
/// 82446B68).
pub const TETHER_DIAMETER_START: f64 = 400.0;

/// The objects by the key of their names ([`ScriptWorld::by_name`]).
#[derive(Debug)]
struct NameIndex {
    /// The labels generation and object count it was read at.
    stamp: (u64, usize),
    by: HashMap<u64, Vec<u32>>,
}

/// A name's key, the same whatever its letters' case.
fn name_key(name: &str) -> u64 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for b in name.bytes() {
        h.write_u8(b.to_ascii_lowercase());
    }
    h.finish()
}

/// The scripts' view of the game, and what they asked of it.
/// Generations of the objects' labels ([`ScriptWorld::labels_changed`]),
/// unique across worlds.
static LABELS_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

#[derive(Debug, Default)]
pub struct ScriptWorld {
    pub objects: HashMap<u32, Object>,
    /// The scripts' quality references (`Object.AddQualityRef`), by
    /// handle: the object whose model is held and the level it is held at
    /// (0 finest to 3 coarsest).
    pub quality_refs: std::collections::BTreeMap<u32, (u32, u8)>,
    /// The handle the next quality reference gets.
    pub next_quality_ref: u32,
    /// Moved by [`ScriptWorld::labels_changed`]: the events keep their
    /// label index while it stays ([`crate::events::World::labels_generation`]).
    labels_generation: u64,
    /// The objects by name ([`ScriptWorld::by_name`]), read at a labels
    /// generation and object count.
    names: std::cell::RefCell<Option<NameIndex>>,
    /// The labels generation and object count at which every object's
    /// template `Distance` was last looked up ([`update_hibernation`]
    /// (Self::update_hibernation)): only a newcomer lacks one.
    distances_read: Option<(u64, usize)>,
    /// The objects hibernation looks at, kept compact
    /// ([`Self::update_hibernation`]).
    hib: HibList,
    /// Each object's mass as its physics reports it, kg
    /// (`Object.GetMass`), as the game last said: its vehicles'.
    pub masses: HashMap<u32, f32>,
    /// Each character's last raw clip (`Human.PlayRawAnimation`): seconds
    /// left once the game has said its length ([`ScriptWorld::raw_clip_length`]),
    /// `None` until then.
    pub raw_clips: HashMap<u32, Option<f32>>,
    /// Objects fading from sight (`Object.FadeOut`): seconds left, and
    /// whether the object goes once faded ([`ScriptWorld::tick_fades`]).
    pub fades: HashMap<u32, (f32, bool)>,
    /// The player's character.
    pub player: Option<u32>,
    /// Damage messages posted to the player as the vehicle she rode died
    /// (her, the vehicle, the damage), oldest first: not dealt (see
    /// `Mission::kill`).
    pub wreck_damage: Vec<(u32, u32, f32)>,
    pub commands: Vec<Command>,
    /// `Debug.Printf` output, oldest first.
    pub printed: Vec<String>,
    /// Where each `Pg.ContractCancelled` was called from, oldest first:
    /// the Lua call stack above it, one frame a line (for the log; the
    /// scripts' own reason for cancelling, such as a timer or an escort's
    /// death, is in the frames' functions and lines).
    pub cancelled_from: Vec<String>,
    next_spawn: u32,
    /// Spawned since hibernation was last updated: they start in play, so
    /// the scripts' next look finds them awake wherever they are
    /// ([`Self::update_hibernation`]).
    fresh: Vec<u32>,
    /// Objects waiting to wake ([`m2_engine::hibernation::WakeQueue`]).
    pub wake_queue: m2_engine::hibernation::WakeQueue,
    /// The `Distance`s the scripts gave (`Object.SetHibernationDistance`),
    /// by object, for the game's people.
    pub set_distances: HashMap<u32, u16>,
    /// Objects whose components are not ready to wake, as the game sets
    /// them each frame: their models still being read
    /// ([`Self::update_hibernation`]).
    pub unready: HashSet<u32>,
    /// Who may ride something: those riding at the last pass over every
    /// object ([`Self::update_hibernation`]) and those put aboard or
    /// spawned aboard since (a few may have got out). Lets the crews
    /// riding be found without going over every object each tick, which
    /// with a contract's 76,000 objects cost a fifth of play's time (perf
    /// round 1).
    pub riders: Vec<u32>,
    /// What `Sys.GetAssetRequestMax` answers; scripts raise it while
    /// layers load and put it back.
    pub asset_request_max: u32,
    /// The game state (`Sys.RequestGameState`), `"Game"` while playing.
    pub game_state: String,
    /// What the system, sound and player ports of missing natives keep
    /// ([crate::ported_sys]).
    pub sys: crate::ported_sys::SysState,
    /// The player's cash (`Player.GetCash`, `Player.SetCash`); the
    /// scripts' `MrxPmc.AddCashQty` reads it, adds and clamps.
    pub cash: f64,
    /// What the scripts set her fuel tanks to hold
    /// (`Player.SetFuelCapacity`), if they have.
    pub fuel_capacity: Option<f32>,
    /// Layers the archives hold and which are loaded.
    pub layers: crate::layers::LayerState,
    /// The goals the scripts gave each AI ([`crate::goal_queue`]).
    pub(crate) goals: crate::goal_queue::GoalQueues,
    /// Callbacks of goals over as soon as they were given, called on the
    /// next tick: who had each, and whether it was done.
    pub(crate) goal_calls: Vec<(u32, crate::goal_queue::Callback, bool)>,
    /// Those whose last goal asked to keep a helicopter's rotor turning
    /// ([`Command::KeepRotor`]).
    pub(crate) rotor_kept: HashSet<u32>,
    /// Each person's `Follow` role's callback, with its data.
    role_callbacks: Vec<(u32, Function, Option<Table>)>,
    /// Drop zone tests asked for (`Ai.TestDropZone`) and not yet
    /// answered: their number, callback, the point tested and the test.
    drop_tests: Vec<(u32, Function, [f32; 3], DropZone)>,
    /// Drop zone tests' outcomes from the game ([`ScriptWorld::answer_drop_test`]):
    /// number, found, the spot.
    drop_answers: Vec<(u32, bool, [f32; 3])>,
    /// Whether the game searches the drop zones
    /// ([`ScriptWorld::search_drop_zones`]); if not, each test is answered
    /// found at its point.
    drop_searcher: bool,
    next_drop_test: u32,
    /// Assets asked for with a callback (`Pg.LoadAsset(name, type,
    /// callback, data)`): answered as loaded on the next tick
    /// ([`answer_asset_loads`]).
    pub(crate) asset_loads: Vec<(Function, Value)>,
    /// The outlines of region objects (`LineRegion`), by the region's guid;
    /// placed at the object's position and yaw.
    pub regions: HashMap<u32, m2_assets::Region>,
    /// The object link table ([`crate::links`]).
    pub links: crate::links::Links,
    /// The layers' data-authored links by parent entity: (link name hash,
    /// child entity), made into [`Self::links`] as the parent is placed.
    pub physical_links: HashMap<u32, Vec<(u32, u32)>>,
    /// The layers' squad links by unit
    /// ([`crate::mission::GameData::squad_links`]), entered in
    /// [`Self::squad_units`] as the unit is placed.
    pub squad_links: HashMap<u32, u32>,
    /// The squad link table (the 360's 0x8365269C): each unit's squad.
    /// A unit is in one squad at most (`AddUnit` drops its old link).
    pub squad_units: HashMap<u32, u32>,
    /// The squads whose members the scripts have read, each logged once
    /// (`squad: <name> has N members`, for the game check).
    pub squads_read: HashSet<u32>,
    /// The child templates spawned with a template, by its name in lower
    /// case ([`crate::mission::GameData::template_children`]).
    pub template_children: HashMap<String, Vec<(u32, String)>>,
    /// The sound engine's state the scripts set (`crate::script_sound`).
    pub sound: crate::script_sound::SoundSettings,
    /// The level and shell names and the post-processing values the
    /// scripts set (`crate::script_shell`).
    pub shell: crate::script_shell::ShellState,
    /// `Sys.RequiredAsset`'s list and `CameraFade` (`crate::script_effects`).
    pub effects: crate::script_effects::EffectsState,
    /// What `Pg.GetAllLandingZones(kind)` answers, by kind: the zones by
    /// their number. The transit script reads kinds 1 and 2 (where each
    /// player lands) as tables keyed alike.
    pub landing_zones: HashMap<i64, BTreeMap<i64, u32>>,
    /// Cargo on winches: what carries each, `None` once let go.
    pub winch: HashMap<u32, Option<u32>>,
    /// Vehicles' doors the scripts opened (true) or closed, by (vehicle,
    /// door's name hash).
    pub doors: HashMap<(u32, u32), bool>,
    /// Vehicles' parts the scripts turned on (true) or off, by (vehicle,
    /// kind of part, [`vehicle_part`]).
    pub parts: HashMap<(u32, u8), bool>,
    /// AI states the scripts set (`Ai.SetState`), by (person, state in
    /// lower case).
    pub ai_states: HashMap<(u32, String), bool>,
    /// `Pg.StartHeliWaveSpawner`'s waves under way.
    pub heli_waves: crate::heliwaves::HeliWaves,
    /// Faction skirmishes ([`crate::skirmish`]): the scripts' tables and
    /// formations, and the placed `SkirmishZone` points.
    pub skirmishes: crate::skirmish::Skirmishes,
    /// How each person regards another (`Ai.SetFeeling`), by (person,
    /// other).
    pub feelings: HashMap<(u32, u32), f32>,
    /// How many reasons the scripts gave for her scope to be off
    /// (`Player.SetScopeEnabled`); she may use it at 0.
    pub scope_off: u32,
    /// Textures the scripts asked the GUI to load (`Gui.LoadTexture`), by
    /// name hash.
    pub textures_asked: Vec<u32>,
    /// Whether the other players' markers show (`Gui.EnablePlayerMarkers`),
    /// once the scripts said.
    pub player_markers: Option<bool>,
    /// The PDA map's callbacks for its two modes
    /// (`Player.SetPDAMapModeCallback`).
    pub pda_map_callbacks: [Option<Function>; 2],
    /// The PDA map mode while the scripts have it up
    /// (`Player.SetPDAMapMode`: the satellite view).
    pub pda_map: Option<crate::pda_map::MapMode>,
    /// `Player.SetWaitForInGame`: the player waits for the game proper.
    pub wait_for_in_game: bool,
    /// Places people kept by `Human.PersistTransform`: place and yaw.
    pub persisted: HashMap<u32, ([f32; 3], f32)>,
    /// The VO system's (speaker, priority) sequences (`VO.AddSequence`).
    pub vo_sequences: Vec<(u32, i32)>,
    /// The helicopters with a winch (a `Winch` component; the 360's
    /// `PhysicsActorWinch` store 0x83657220) and its state (+0x140: 0
    /// retracted, 1 deployed, 2 deploying, 3 retracting).
    pub winches: HashMap<u32, u8>,
    /// What the scripts want on the player's screen.
    pub hud: crate::hud::Hud,
    /// Object templates scripts have named (`"Supply Drop (GL)"`), by
    /// name in lower case.
    templates: HashMap<String, u32>,
    /// Scripted voice lines playing.
    pub vo: crate::vo::Lines,
    /// The player has subtitles off (`Sys.SubtitlesEnabled`).
    pub subtitles_off: bool,
    /// What `Sys.RequestAutosave` last said: the contract, time played
    /// and percent done each save stamps into its record.
    pub autosave_info: crate::save_record::AutosaveInfo,
    /// The player has the tutorial tips off (`Sys.TutorialsEnabled`).
    pub tutorials_off: bool,
    /// The developer's skip-to-mission switch (`Sys.GetSkipMission`, read
    /// from the game's INI in the original): the bootstrap's new game
    /// hands it to `MrxCheatBootstrap.EnableSkipMode`, and the mission
    /// flow then completes each story contract it unlocks until this one
    /// (read from the game's own scripts, `MrxMissionFlow.UnlockMission`).
    pub skip_mission: Option<String>,
    /// With [`skip_mission`](Self::skip_mission), whether it stops at the
    /// contract's briefing (`Sys.GetINIBriefing`).
    pub skip_briefing: bool,
    /// The score.
    pub music: crate::music::Music,
    /// The environmental reverb.
    pub reverb: crate::reverb::Reverb,
    /// What the single-player ports of missing natives keep
    /// ([crate::ported_sp]).
    pub sp: crate::ported_sp::SpState,
    /// Why each object is invincible (`Object.SetInvincible` reasons).
    pub invincible: HashMap<u32, std::collections::BTreeSet<String>>,
    /// `Object.SetUnkillable`'s reason bits by object ([`crate::ported_physics`]).
    pub unkillable: HashMap<u32, u16>,
    /// Each object's physics body kind as the 360 numbers them (0 prop,
    /// 1 human, 2 car, 3 tank, 4 helicopter, 8 jet, 10 boat...), as the game
    /// says (`Object.GetPhysicsType`).
    pub physics_kinds: HashMap<u32, u8>,
    /// The play area's boundaries (`Player.AddBoundary`: story-stage
    /// regions such as `BoundaryIntro`), the callback told when the player
    /// leaves or comes back, and whether the player is out.
    pub boundaries: Vec<u32>,
    pub boundary_callback: Option<Function>,
    /// What the setter ports of missing natives keep ([crate::ported_misc]).
    pub misc: crate::ported_misc::MiscState,
    /// The alarms in play and their messages ([crate::alarm]).
    pub alarms: crate::alarm::Alarms,
    pub outside: bool,
    /// What the initialiser ports of missing natives keep ([crate::ported_init]).
    pub init: crate::ported_init::InitState,
    /// The point under her reticle and the object there, as the game
    /// keeps them (`Player.GetTargetUnderReticle`: [`crate::player_target`]).
    pub reticle_target: Option<([f32; 3], Option<u32>)>,
    /// Templates' labels (name hashes) by name in lower case, for spawns.
    pub template_labels: HashMap<String, Vec<u32>>,
    /// Templates' object scripts by name in lower case: the module's hash
    /// and its data ([`crate::mission::GameData::template_scripts`]).
    pub template_scripts: HashMap<String, (u32, Option<u32>)>,
    /// Objects spawned since the last tick whose template names an object
    /// script (guid, script, data), for the mission to run it on them;
    /// those it ran one on, by guid; and those of them removed since.
    pub script_spawns: Vec<(u32, u32, Option<u32>)>,
    pub scripted: HashMap<u32, u32>,
    pub script_removals: Vec<(u32, u32)>,
    /// Templates' cash values by name in lower case ([`crate::cash`]).
    pub template_cash: HashMap<String, i32>,
    /// Templates carrying `Crusher` ([`crate::crusher`]), by name in
    /// lower case.
    pub template_crushers: HashMap<String, f32>,
    /// Templates' `HibernationControl` `Distance` by name in lower case
    /// ([`template_hibernation`]).
    pub template_hibernation: HashMap<String, u16>,
    /// Templates' `AiBehavior` switches by name in lower case
    /// ([`template_ai_flags`]): where `Ai.GetState` starts.
    pub template_ai_flags: HashMap<String, m2_engine::ai::AiFlags>,
    /// Placed objects' own `HibernationControl` `Distance`, by guid
    /// (ahead of their template's).
    pub placed_hibernation: HashMap<u32, u16>,
    /// Templates' `NodeHealth` records by name in lower case, and the
    /// node tables built from them, by object ([`crate::node_damage`]).
    pub template_nodes: HashMap<String, crate::node_damage::TemplateNodes>,
    pub node_tables: HashMap<u32, m2_engine::node_health::NodeTable>,
    /// The string table keys of the names the game shows
    /// (`LocalizedName`): templates' by name in lower case, and the placed
    /// objects' own.
    pub template_localized: HashMap<String, u32>,
    pub localized: HashMap<u32, u32>,
    /// The nodes of objects' models the game has hidden (a building's
    /// broken part and what hangs under it), by object, as name hashes: a
    /// node there no longer keeps its object alive
    /// ([`crate::node_damage`]).
    pub hidden_nodes: HashMap<u32, std::collections::HashSet<u32>>,
    /// Every template the template database names, in lower case: the
    /// names `Pg.GetGuidByName` answers with a template's guid
    /// ([`ScriptWorld::is_template`]).
    pub template_names: std::collections::HashSet<String>,
    /// Who drives each template's vehicle, by name in lower case, as its
    /// `Rider` in the driver's seat names them: a vehicle spawned without
    /// "(Driver)" in its name comes with them ([`ScriptWorld::spawn`]).
    pub template_drivers: HashMap<String, String>,
    /// Who else rides each template's vehicle (its other `Rider`
    /// records): a `(Full)` vehicle spawned comes with them too.
    pub template_passengers: HashMap<String, Vec<String>>,
    /// Each vehicle template's seats, by name in lower case
    /// ([`crate::vehicle_seats::template_seats`]).
    pub template_seats: HashMap<String, Vec<crate::vehicle_seats::SeatRow>>,
    /// Every layer entity's place, loaded or not; and the layers' markers'
    /// guids by name in lower case ([`crate::mission::Entity::is_marker`]):
    /// `Pg.GetGuidByName` finds markers (landing zones) of layers that
    /// aren't in, and scripts measure to them. Any other object of a layer
    /// that isn't in is not found by name: from samples, the shipped HQ
    /// scripts spawn each faction's interior when no `HqInterior` exists
    /// (`MrxUtil.SpawnActor`), so the PMC's, of its own layer, must not
    /// stand in for it once that layer is out.
    pub entities: HashMap<u32, [f32; 3]>,
    /// The world box round the collision of those the game moves loose
    /// (goods riding a vehicle's bed), lowest corner then highest: what
    /// `Pg.GetObjectsInArea` meets of them ([`crate::Mission::set_bounds`]).
    pub bounds: HashMap<u32, ([f32; 3], [f32; 3])>,
    pub entity_names: HashMap<String, u32>,
    /// A save's script data to load, as Lua text ([`crate::savedata`]):
    /// while it is here `Pg.LoadGame` answers that a save is loading.
    pub saved: Option<String>,
    /// The scripts' save data taken at a contract's start
    /// (`Pg.SaveGame("retry")`), kept in memory for the fail fanfare's
    /// Retry (`Pg.LoadGame("retry")`). From the 360 code: the retry slot is
    /// never written as a user save; 0x8230C200 hands it to 0x8230C4A8,
    /// which keeps it compressed in a buffer of the game's own (the size
    /// at +0x473C of the block at 0x82F0EDF0) where other slots go to the
    /// profile (0x8239ACB0). The game fills it in
    /// ([`crate::Mission::keep_retry`]).
    pub retry_save: Option<String>,
    /// The retry save was taken during the scripts' `Pg.SaveGame("retry")`
    /// call itself, since the scripts last ran
    /// ([`crate::Mission`]'s `RETRY_AT_CALL`).
    pub retry_kept: bool,
    /// `Pg.LoadIsRetry`: whether the last `Pg.LoadGame` was of the retry
    /// slot. From the 360 code: 0x8230C880 sets the byte at +0xC3D to
    /// `slot == "retry"` on every call, and `LoadIsRetry` (0x823389F8)
    /// answers it.
    pub load_is_retry: bool,
    /// The scripts asked for the retry save to be loaded
    /// (`Pg.LoadGame("retry")` with one kept): [`crate::Mission`] loads
    /// it once the call that asked has returned.
    pub retry_load: bool,
    /// `Player.SetHealthClamp` and `Player.SetSurvivalMode`, as last set.
    pub health_clamp: bool,
    pub survival_mode: bool,
    /// The weapons people carry.
    pub inventory: crate::inventory::Inventory,
    /// Faction relations, -100 to 100, by (template, template) names in
    /// lower case, in order: the templates' own `Relationship` records,
    /// and what `Ai.SetRelation` wrote over them.
    pub relations: HashMap<(String, String), f32>,
    /// What `Ai.SetRelation` set where a side is one object, not a
    /// template: a guard's army to the prisoner they hold. Tried before
    /// [`relations`](Self::relations).
    pub own_relations: HashMap<(RelationSide, RelationSide), f32>,
    /// Actions playing and the pad, for hijacks.
    pub hijack: crate::hijack::HijackWorld,
    /// The player's latest presses of the GUI's named buttons, with
    /// their game time ([`crate::events::World::button_presses`]).
    pub buttons: Vec<(f64, String)>,
    /// The context actions on offer, by object ([`ContextAction`]).
    pub context_actions: std::collections::BTreeMap<u32, ContextAction>,
    /// What happened and the events have yet to be told, by channel.
    pub queues: crate::events::Queues,
    /// Characters' human states (`Stance.Action`; `Upright.Idle` when
    /// none is set), and
    /// who carries whom (`Human.IsCarrying`) ([`crate::mission::Mission::set_human_state`]).
    pub human_states: HashMap<u32, String>,
    /// Objects a script killed (`Object.Kill` of a live one) whose own
    /// script has not heard of its death yet
    /// ([`crate::mission::Mission::tick`] tells it: `OnDeath`).
    pub script_killed: Vec<u32>,
    /// What the scripts have changed of each object's attached spawners,
    /// by object ([`crate::spawner_tweak`]).
    pub spawner_records: HashMap<u32, crate::spawner_tweak::SpawnerRecord>,
    /// How fast objects move, m/s, as the game last said
    /// ([`crate::mission::Mission::set_speed`]); none for one at rest or
    /// never reported (`Object.GetVelocity`).
    pub speeds: HashMap<u32, f32>,
    /// The points of the layers' path entities in the world, by guid
    /// (`Pg.GetDistantSpawnPointOnPath` walks one).
    pub paths: HashMap<u32, Vec<[f32; 3]>>,
    pub carrying: HashMap<u32, u32>,
    /// The joined callback is running for the local player and has not
    /// made her character yet ([`crate::mission::Mission::set_script_join`]):
    /// its `Pg.Spawn` answers the character the game already made.
    pub joining: bool,
    /// The template the joined callback asked for as her character.
    pub joined_template: Option<String>,
    /// The costume the player's profile keeps (`Player.GetProfileCostume`,
    /// `SetProfileCostume`: the wardrobe's pick, counted from 0).
    pub profile_costume: f64,
    /// The scripts let the player grapple (`Player.SetGrappleEnabled`:
    /// on once the PMC has a mechanic, 01a266d2).
    pub grapple_enabled: bool,
    /// The player is on her grappling hook's line (`Human.IsGrappling`),
    /// as the game last said.
    pub grappling: bool,
    /// The crews the layers' vehicles came into play with, by vehicle:
    /// (seat, rider template), as each entity's own `Rider` records say
    /// (the HQ interior's `HqInterior` seats Fiona, its PMC boss), else
    /// its template's.
    pub crews: HashMap<u32, Vec<(String, String)>>,
    /// The riders those crews came in as, each with what it came in on: a
    /// rider out of its seat is still known by it (the HQ's starter, out
    /// of her seat for her briefing).
    pub crew_riders: HashMap<u32, u32>,
    /// The template each of the layers' objects in play was placed as, by
    /// object ([`crate::mission::Entity::template`]).
    pub placed_as: HashMap<u32, String>,
    /// The player is in a scene of the scripts' (`Player.SetCinematicMode`).
    pub cinematic: bool,
    /// The scripts' camera while a scene has it ([`crate::script_camera`]).
    pub script_camera: Option<crate::script_camera::Cinematic>,
    /// Characters swimming, as the game last said (`Human.IsSwimming`).
    pub swimming: HashSet<u32>,
    /// Witnesses reporting her, and what each faction has against her
    /// (`Report`, [`crate::report`]).
    pub reports: crate::report::Reports,
    /// The pursuit as the scripts set it ([`Pursuit`]).
    pub pursuit: Pursuit,
    /// The `Sys` flags: build switches and the player's options.
    pub sys_flags: crate::script_flags::SysFlags,
    /// The engine's game and real clocks (`Sys.MainTime`, the time
    /// stamps), stepped each frame.
    pub clocks: crate::script_time::Clocks,
    /// Strikes and designators under way.
    pub strikes: crate::airstrike::Strikes,
    /// Whether vehicle disguises work (`Player.SetVehicleDisguise`): the
    /// mission flow turns them off for a new game and back on only once
    /// OilCon021 is done, so off until a script says otherwise.
    pub vehicle_disguise: bool,
    /// `Player.SetVehicleControlsLock`: her vehicle's controls locked.
    pub vehicle_controls_locked: bool,
    /// `Player.VehicleDisguise`'s `AutoRemove`.
    pub vehicle_disguise_auto_remove: bool,
    /// The vehicle entrance markers' settings, by player
    /// ([`crate::vehicle_state::EntranceMarkers`]).
    pub entrance_markers: [crate::vehicle_state::EntranceMarkers; 2],
    /// Her disguise while she drives another faction's vehicle with
    /// disguises on: how much is left (0..=100) and whether it holds.
    /// `None` out of one.
    pub disguise: Option<(f32, bool)>,
    /// `Player.GetVehicleDisguiseState`'s second answer: the owner-chain
    /// root she is seen as (0x82445778), as the game last said.
    pub disguise_seen_as: Option<u32>,
    /// The friendly faction gates in play: objects the engine runs
    /// `friendlygate` on ([`crate::mission::OBJECT_SCRIPTS`]).
    pub gates: HashSet<u32>,
    /// Vehicles that sank ([`crate::mission::Mission::vehicle_sinking`]):
    /// their `"VehicleSinking"` physics event is not sent again.
    pub sunk: HashSet<u32>,
    /// Objects the scripts removed (`Object.Remove`) while alive: gone,
    /// not dead, so an `ObjectDeath` on them never fires (inferred:
    /// JetCon001's death events on its bunker busters outlive their
    /// pickup, `Event.Delete` being handed their names, and the
    /// munitions taken up are removed; were removal a death, the
    /// contract would cancel itself every time).
    pub removed_alive: HashSet<u32>,
    /// Seconds the gates still hear her last honk ([`HONK_HEARD`]): until
    /// then they know her for who she is, and she is a candidate for
    /// their opening as their script judges her.
    pub honk_heard: f32,
    /// The player's camera as the game last fed it; `None` until it has.
    pub camera: Option<Camera>,
    /// The light now and whether it is easing, as the game last told
    /// (`Graphics.Atmosphere.GetValue`, `IsInterpolating`).
    pub light_now: Option<(m2_engine::atmosphere::Atmosphere, bool)>,
    /// A `Graphics.Atmosphere.Begin` block open: the light it began from
    /// and the values set since ([`crate::atmosphere_natives`]).
    pub light_block: Option<crate::atmosphere_natives::Block>,
    /// Objects the game found behind something solid from the camera at
    /// its last look (it looks at those `ObjectIsVisible` events wait
    /// for: [`crate::mission::Mission::sight_watched`]).
    pub unseen: HashSet<u32>,
    /// The vehicles off the ground, as the game last said
    /// ([`World::grounded`]: anything not here stands on it).
    pub airborne: HashSet<u32>,
    /// The vehicles lying flipped, as the game last said
    /// (`Vehicle.IsFlipped`).
    pub flipped: HashSet<u32>,
    /// The vehicles' seats and who sits in which
    /// ([`crate::vehicle_seats`]).
    pub seats: crate::vehicle_seats::Seats,
}

/// What the game calls an object ([`ScriptWorld::localized_name`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Localized<'a> {
    /// The string table's key of its name.
    Key(u32),
    /// The port's own objects, of no template the database has: the name
    /// they were made with.
    Own(&'a str),
}

impl ScriptWorld {
    /// What the scripts' side of the world holds and queues, for the
    /// memory log ([`m2_engine::memory`]).
    pub fn memory(&self) -> Vec<m2_engine::memory::Held> {
        use m2_engine::memory::{Held, map, vec};
        let own = |o: &Object| {
            let labels = o.labels.iter().map(String::capacity).sum::<usize>();
            (o.name.capacity() + labels) as u64 + vec(&o.labels) + vec(&o.label_hashes)
        };
        let objects = map(&self.objects) + self.objects.values().map(own).sum::<u64>();
        let text = |lines: &Vec<String>| {
            vec(lines) + lines.iter().map(|l| l.capacity() as u64).sum::<u64>()
        };
        // Lists the game or the log is to empty.
        let queued = [
            (self.commands.len(), vec(&self.commands)),
            (self.printed.len(), text(&self.printed)),
            (self.cancelled_from.len(), text(&self.cancelled_from)),
            (self.wreck_damage.len(), vec(&self.wreck_damage)),
            (self.fresh.len(), vec(&self.fresh)),
            (self.asset_loads.len(), vec(&self.asset_loads)),
            (self.drop_tests.len(), vec(&self.drop_tests)),
            (self.vo_sequences.len(), vec(&self.vo_sequences)),
            (self.script_spawns.len(), vec(&self.script_spawns)),
            (self.script_removals.len(), vec(&self.script_removals)),
            (self.script_killed.len(), vec(&self.script_killed)),
        ];
        vec![
            Held::new("objects", self.objects.len(), objects),
            Held::new(
                "queues and lines to log",
                queued.iter().map(|q| q.0).sum(),
                queued.iter().map(|q| q.1).sum(),
            ),
        ]
    }

    /// Whether her vehicle disguise holds, as `Object.IsDisguised` answers
    /// the scripts (0x823309B0).
    pub fn is_disguised(&self) -> bool {
        self.disguise.is_some_and(|(_, held)| held)
    }

    /// Whether she is disguised as the faction of `gate`: her disguise
    /// holds, and what she rides carries the gate's faction label.
    pub fn disguised_for_gate(&self, gate: u32) -> bool {
        let faction = |g: u32| self.objects.get(&g).and_then(crate::mission::gate_faction);
        let ride = self.player.and_then(|p| *self.objects.get(&p)?.vehicle);
        self.is_disguised()
            && ride
                .and_then(faction)
                .is_some_and(|f| Some(f) == faction(gate))
    }

    /// What the game calls `guid`: by its own `LocalizedName` record, else
    /// its template's (0x823DAF68); `None` when neither has one (the game
    /// shows nothing then).
    pub fn localized_name(&self, guid: u32) -> Option<Localized<'_>> {
        if let Some(&k) = self.localized.get(&guid) {
            return Some(Localized::Key(k));
        }
        let o = self.objects.get(&guid)?;
        let template = self
            .placed_as
            .get(&guid)
            .unwrap_or(&o.name)
            .to_ascii_lowercase();
        if let Some(&k) = self.template_localized.get(&template) {
            return Some(Localized::Key(k));
        }
        ((guid == 1 || guid >= FIRST_SPAWNED) && !self.template_names.contains(&template))
            .then_some(Localized::Own(&o.name))
    }

    /// The hibernation list's size for a census line: objects listed,
    /// movers, riders, and since last asked the objects looked at again
    /// and the full rebuilds.
    pub fn hib_census(&mut self) -> [u64; 5] {
        let h = &mut self.hib;
        let out = [
            h.entries.len() as u64,
            h.movers.len() as u64,
            h.riders.len() as u64,
            h.looks,
            u64::from(h.rebuilds),
        ];
        h.looks = 0;
        h.rebuilds = 0;
        out
    }

    /// Merges a call's spawner settings into object `guid`'s record, for
    /// one group or all ([`crate::spawner_tweak`]), and tells the game
    /// the record as it now stands. A record left with nothing set is
    /// dropped.
    pub fn tweak_spawners(
        &mut self,
        guid: u32,
        group: Option<usize>,
        tweak: &crate::spawner_tweak::GroupTweak,
    ) {
        let record = self.spawner_records.entry(guid).or_default();
        record.merge(group, tweak);
        let record = record.clone();
        if record.is_empty() {
            self.spawner_records.remove(&guid);
        }
        self.commands.push(Command::TweakSpawners {
            guid,
            record: Box::new(record),
        });
    }

    /// Whether world spot (x, z) is out of the play area
    /// (`Player.IsPositionOutBoundary`).
    ///
    /// From the 360 code (0x8233d860, 0x8243e500): the player's play-area
    /// boundaries are tested in turn, and the spot is in bounds if any of
    /// them holds it. With no boundaries at all, nothing is out of bounds.
    /// The engine keeps exclusion boundaries in a second list (0x8243d4d0
    /// files a boundary there when its object is marked as one), and this
    /// test skips that list. It also tests only regions of kinds 2 and 4.
    ///
    /// From samples: every region shape in `vz.wad` (625) is of kind 2,
    /// so that filter passes them all here. Exclusions are told by name
    /// (see `mission::is_exclusion`).
    pub fn position_out_of_bounds(&self, x: f32, z: f32) -> bool {
        let mut any = false;
        for &b in &self.boundaries {
            let Some(at) = self.objects.get(&b) else {
                continue;
            };
            if crate::mission::is_exclusion(&at.name) {
                continue;
            }
            let Some(region) = self.regions.get(&b) else {
                continue;
            };
            any = true;
            if region.contains([at.position[0], at.position[2]], at.yaw, x, z) {
                return false;
            }
        }
        any
    }

    /// Says an object's labels changed (or one came or went) outside
    /// [`insert`](Self::insert) and [`remove_object`](Self::remove_object),
    /// which say so themselves: the events read the labels afresh.
    /// Changes a placed object's labels (the scripts' and the data's) and
    /// says so ([`labels_changed`](Self::labels_changed)): the one way they
    /// change once it is placed. `edit`'s answer, or `None` without it.
    pub fn edit_labels<R>(
        &mut self,
        guid: u32,
        edit: impl FnOnce(&mut Vec<String>, &mut Vec<u32>) -> R,
    ) -> Option<R> {
        let kept = self.names_in_step();
        let o = self.objects.get_mut(&guid)?;
        let answer = edit(&mut o.labels, &mut o.label_hashes);
        self.labels_changed();
        // Names stay as they were.
        self.names_stepped(kept, |_| {});
        Some(answer)
    }

    /// Object `guid` is now aboard `vehicle`, at its controls unless it is
    /// [`Object::not_driving`], or out of any ([`Self::change_seat`]). One
    /// already aboard keeps its seat.
    pub fn set_aboard(&mut self, guid: u32, vehicle: Option<u32>) {
        let Some(o) = self.objects.get(&guid) else {
            return;
        };
        if o.vehicle == vehicle {
            return;
        }
        let driving = !o.not_driving;
        self.change_seat(guid, vehicle, |seats| {
            if let Some(v) = vehicle {
                seats.sit(guid, v, None, driving);
            }
        });
    }

    /// Object `guid` is now aboard `vehicle`, in the seat `sit` puts it
    /// in, or out of any, and the seat events are told: out of the seat it
    /// was in, then into the new one. The player gives up or takes the
    /// controls of her character with it.
    ///
    /// From the 360 code: getting in posts a seat message of type 3
    /// (0x822A0958) and getting out one of type 7 (0x822A2648), each by
    /// seat; put in another seat, even of the same vehicle, it is put out
    /// of its own first (0x822A03F8). Her controls change hands with a
    /// message each (0x8243A398, 0x824385F8); the order of those two is
    /// inferred: what she leaves, then what she takes.
    pub(crate) fn change_seat(
        &mut self,
        guid: u32,
        vehicle: Option<u32>,
        sit: impl FnOnce(&mut crate::vehicle_seats::Seats),
    ) {
        if !self.objects.contains_key(&guid) {
            return;
        }
        crate::vehicle_seats::in_vehicle(self, guid);
        let from = self.seats.spot(guid);
        if let Some(v) = vehicle {
            self.give_seats(v);
            sit(&mut self.seats);
        } else {
            self.seats.leave(guid);
        }
        let to = self.seats.spot(guid);
        let Some(o) = self.objects.get_mut(&guid) else {
            return;
        };
        let was = std::mem::replace(&mut *o.vehicle, vehicle);
        if was == vehicle && from == to {
            return;
        }
        if let Some(vehicle) = was {
            self.queues.post(Message::Seat(SeatMove {
                rider: guid,
                vehicle,
                step: SeatStep::Out,
                to: from,
                from,
            }));
        }
        if let Some(vehicle) = vehicle {
            self.queues.post(Message::Seat(SeatMove {
                rider: guid,
                vehicle,
                step: SeatStep::In,
                to,
                from: SeatSpot::default(),
            }));
        }
        if Some(guid) == self.player && was.is_some() != vehicle.is_some() {
            let (left, taken) = if vehicle.is_some() {
                ("human", "vehicle")
            } else {
                ("vehicle", "human")
            };
            self.queues.post(Message::Controls(left, false));
            self.queues.post(Message::Controls(taken, true));
        }
    }

    /// `rider` moves over to `seat` of the vehicle it sits in, if `go`
    /// lets it, and the seat events are told. From the 360 code: one
    /// message of type 0xB, with the seat entered and the seat left
    /// (0x822A7198).
    pub(crate) fn move_over<E>(
        &mut self,
        rider: u32,
        seat: u32,
        go: impl FnOnce(&mut crate::vehicle_seats::Seats) -> Result<(), E>,
    ) -> Result<(), E> {
        crate::vehicle_seats::in_vehicle(self, rider);
        let from = self.seats.spot(rider);
        go(&mut self.seats)?;
        let to = self.seats.spot(rider);
        if let Some(s) = self.seats.get(seat) {
            let (vehicle, driver) = (s.vehicle, s.params.driver);
            if let Some(o) = self.objects.get_mut(&rider) {
                o.not_driving = !driver;
            }
            self.queues.post(Message::Seat(SeatMove {
                rider,
                vehicle,
                step: SeatStep::Over,
                to,
                from,
            }));
        }
        Ok(())
    }

    /// Gives `vehicle` its template's seats, if it has none yet and its
    /// template is known to have some.
    pub(crate) fn give_seats(&mut self, vehicle: u32) {
        if self.seats.has(vehicle) {
            return;
        }
        let name =
            (self.placed_as.get(&vehicle)).or_else(|| self.objects.get(&vehicle).map(|o| &o.name));
        if let Some(rows) = name.and_then(|n| self.template_seats.get(&n.to_ascii_lowercase())) {
            self.seats.add(vehicle, rows.iter().cloned());
        }
    }

    /// Object `guid` dies, killed by `killer` if that is known, and the
    /// events are told; false if it was dead already or isn't there. From
    /// the 360 code: one death message a life (0x82232558, kept to one by
    /// bit 0x80 of +0x1A of the object's hibernation record), after the
    /// damage that did it.
    pub fn dies(&mut self, guid: u32, killer: Option<u32>) -> bool {
        let Some(o) = self.objects.get_mut(&guid) else {
            return false;
        };
        o.health = 0.0;
        if !std::mem::replace(&mut o.alive, false) {
            return false;
        }
        if killer.is_some() {
            o.killer = killer;
        }
        let killer = o.killer;
        self.queues.post(Message::Hurt(guid));
        self.queues.post(Message::Died(Death::of(guid, killer)));
        true
    }

    /// `cargo` now hangs from `carrier`'s winch, or from nobody's, and the
    /// events are told. From the 360 code: hooking on posts 1
    /// (0x82195E58), letting go 2 (0x82195FF8).
    pub fn set_winch(&mut self, cargo: u32, carrier: Option<u32>) {
        let was = self.winch.insert(cargo, carrier).flatten();
        if was == carrier {
            return;
        }
        for (carrier, attached) in [(was, false), (carrier, true)] {
            if let Some(carrier) = carrier {
                self.queues.post(Message::Winch {
                    carrier,
                    cargo,
                    attached,
                });
            }
        }
    }

    /// The game goes into `state`, and the events are told of the one it
    /// left (0x82217578) and this one (0x822174A0).
    pub fn enter_state(&mut self, state: &str) {
        let was = std::mem::replace(&mut self.game_state, state.to_owned());
        if !was.eq_ignore_ascii_case(state) {
            self.queues.post(Message::GameState(was, false));
            self.queues.post(Message::GameState(state.to_owned(), true));
        }
    }

    pub fn labels_changed(&mut self) {
        self.labels_generation =
            LABELS_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// Adds (or replaces) an object scripts can name.
    pub fn insert(&mut self, guid: u32, object: Object) {
        let key = name_key(&object.name);
        let kept = self.names_in_step();
        self.labels_changed();
        let seated = (*object.vehicle, object.comes_in_seat);
        if self.objects.insert(guid, object).is_some() {
            self.hib.forget(guid);
        }
        self.hib.came.push(guid);
        if let (Some(vehicle), name) = seated {
            self.riders.push(guid);
            self.give_seats(vehicle);
            // With no seat named, the first aboard drives.
            let drives = if self.seats.has(vehicle) {
                self.seats.by_type(vehicle, b'd', true).is_some()
            } else {
                !self.riders.iter().any(|&r| {
                    r != guid && (self.objects.get(&r)).is_some_and(|o| o.vehicle == Some(vehicle))
                })
            };
            self.seats.sit(guid, vehicle, name, drives);
            self.queues.post(Message::Seat(SeatMove {
                rider: guid,
                vehicle,
                step: SeatStep::In,
                to: self.seats.spot(guid),
                from: SeatSpot::default(),
            }));
        }
        self.names_stepped(kept, |by| by.entry(key).or_default().push(guid));
    }

    /// Takes `guid` out of the map, keeping the name index in step; no
    /// more ([`remove_object`](Self::remove_object) tells the scripts).
    pub fn take_object(&mut self, guid: u32) -> Option<Object> {
        let kept = self.names_in_step();
        self.labels_changed();
        let gone = self.objects.remove(&guid);
        if let Some(o) = &gone {
            self.queues.post(Message::Removed(guid));
            self.seats.leave(guid);
            // Its own relations go with it (inferred: the 360 keeps them
            // by the object): loaded again, it is regarded as its army.
            let own = RelationSide::One(guid);
            self.own_relations
                .retain(|(x, y), _| *x != own && *y != own);
            self.hib.forget(guid);
            // What held of it goes with it: its layer loaded again (a
            // Retry's) brings a fresh one under the same guid.
            self.sunk.remove(&guid);
            let key = name_key(&o.name);
            self.names_stepped(kept, |by| {
                if let Some(at) = by.get_mut(&key) {
                    at.retain(|&g| g != guid);
                }
            });
        }
        gone
    }

    /// Whether the name index ([`by_name`](Self::by_name)) is read at
    /// the map as it stands, before a change through this world's own
    /// methods.
    fn names_in_step(&self) -> bool {
        let stamp = (self.labels_generation, self.objects.len());
        self.names
            .borrow()
            .as_ref()
            .is_some_and(|n| n.stamp == stamp)
    }

    /// After such a change: an index that was in step takes it in
    /// (`change`) and stays in step, so that objects coming and going
    /// don't have every name read again (perf: 85,000 objects with
    /// ChiCon002's layers in, read again as each came or went, 3 ms a
    /// tick as traffic and people came and went).
    fn names_stepped(&self, kept: bool, change: impl FnOnce(&mut HashMap<u64, Vec<u32>>)) {
        if !kept {
            return;
        }
        let stamp = (self.labels_generation, self.objects.len());
        if let Some(n) = self.names.borrow_mut().as_mut() {
            change(&mut n.by);
            n.stamp = stamp;
        }
    }

    /// Puts `guid` aboard `vehicle`: at its controls, or as a passenger when
    /// somebody else drives it.
    pub fn put_aboard(&mut self, guid: u32, vehicle: u32) {
        let driven = self.driver_of(vehicle).is_some_and(|d| d != guid);
        self.seat(guid, vehicle, driven);
    }

    /// Puts `guid` aboard `vehicle`, `not_driving` when it takes a seat
    /// other than the driver's ([`Object::not_driving`]).
    pub fn seat(&mut self, guid: u32, vehicle: u32, not_driving: bool) {
        self.seat_named(guid, vehicle, not_driving, None);
    }

    /// [`Self::seat`] in the seat named `name` (its `SeatLink` `Name`,
    /// hashed), when the vehicle has one so named. One already aboard, in
    /// such a seat, keeps it.
    pub fn seat_named(&mut self, guid: u32, vehicle: u32, not_driving: bool, name: Option<u32>) {
        let Some(o) = self.objects.get_mut(&guid) else {
            return;
        };
        let stays = name.is_none() && o.vehicle == Some(vehicle) && o.not_driving == not_driving;
        o.not_driving = not_driving;
        if stays {
            return;
        }
        self.riders.push(guid);
        self.change_seat(guid, Some(vehicle), |seats| {
            seats.sit(guid, vehicle, name, !not_driving);
        });
    }

    /// Puts `guid` aboard `vehicle` in a seat of `kind` (`d`, `p`, `g`,
    /// `c`), as `Vehicle.Enter` names it.
    fn seat_by_type(&mut self, guid: u32, vehicle: u32, kind: u8) {
        let Some(o) = self.objects.get_mut(&guid) else {
            return;
        };
        o.not_driving = seat_not_driving(kind);
        self.riders.push(guid);
        self.change_seat(guid, Some(vehicle), |seats| {
            seats.sit_by_type(guid, vehicle, kind);
        });
    }

    /// Puts `guid` aboard `vehicle` in `seat`, its driver's if `driver`;
    /// false if somebody else sits there.
    pub(crate) fn seat_at(&mut self, guid: u32, vehicle: u32, seat: u32, driver: bool) -> bool {
        let Some(o) = self.objects.get_mut(&guid) else {
            return false;
        };
        if self.seats.rider_in(seat).is_some_and(|r| r != guid) {
            return false;
        }
        o.not_driving = !driver;
        self.riders.push(guid);
        self.change_seat(guid, Some(vehicle), |seats| {
            seats.move_to(guid, seat);
        });
        true
    }

    /// The vehicle `guid` drives.
    pub fn driven_by(&self, guid: u32) -> Option<u32> {
        let v = (*self.objects.get(&guid)?.vehicle)?;
        (self.driver_of(v) == Some(guid)).then_some(v)
    }

    /// Who drives `vehicle`, as `Vehicle.GetDriver` answers: the 360's
    /// (0x823467C8, through 0x8229C958) walks the vehicle's riders and
    /// returns the one in the driver's seat, never a passenger, and nil
    /// when that seat is empty. Riders whose seat isn't known here stand
    /// for the driver as before, the first made (lowest guid) first: a
    /// crewed spawn's driver is made before its passengers.
    pub fn driver_of(&self, vehicle: u32) -> Option<u32> {
        self.objects
            .iter()
            .filter(|(_, o)| o.vehicle == Some(vehicle) && !o.not_driving)
            .map(|(&g, _)| g)
            .min()
    }

    /// Who drives each vehicle that is driven, by guid, as
    /// [`Self::driver_of`] gives it, in one pass over those riding.
    pub fn drivers(&self) -> HashMap<u32, u32> {
        let mut out = HashMap::new();
        for &g in &self.riders {
            let Some(o) = self.objects.get(&g).filter(|o| !o.not_driving) else {
                continue;
            };
            if let Some(v) = *o.vehicle {
                let driver = out.entry(v).or_insert(g);
                *driver = g.min(*driver);
            }
        }
        out
    }

    /// The object called `name` (layer entity names are unique enough;
    /// the first match wins).
    ///
    /// From an index of the names, read again when an object comes, goes
    /// or is renamed ([`labels_changed`](Self::labels_changed)) or the
    /// count of objects moves: a scan over every object took 13 us of
    /// each `ObjectProximity` check's 15 on ChiCon002, at a few dozen
    /// checks a tick. Each candidate is checked against its name now.
    pub fn by_name(&self, name: &str) -> Option<u32> {
        let stamp = (self.labels_generation, self.objects.len());
        let mut names = self.names.borrow_mut();
        if names.as_ref().is_none_or(|n| n.stamp != stamp) {
            let mut by: HashMap<u64, Vec<u32>> = HashMap::new();
            for (&g, o) in &self.objects {
                by.entry(name_key(&o.name)).or_default().push(g);
            }
            *names = Some(NameIndex { stamp, by });
        }
        names
            .as_ref()?
            .by
            .get(&name_key(name))?
            .iter()
            .copied()
            .filter(|g| {
                self.objects
                    .get(g)
                    .is_some_and(|o| o.name.eq_ignore_ascii_case(name))
                    && !self.inventory.carried.contains_key(g)
            })
            .min()
    }

    /// Where an object is: in play, else where its layer places it.
    fn place_of(&self, guid: u32) -> Option<[f32; 3]> {
        self.objects
            .get(&guid)
            .map(|o| *o.position)
            .or_else(|| self.entities.get(&guid).copied())
    }

    /// The template whose guid `guid` is (a faction's, `"VZ"`), if any.
    pub fn template_name(&self, guid: u32) -> Option<&str> {
        self.templates
            .iter()
            .find(|(_, g)| **g == guid)
            .map(|(n, _)| n.as_str())
    }

    /// The templates a save writes by name, as [`crate::savedata::generate`]
    /// takes them: those made so far that every build finds again by
    /// `Pg.GetGuidByName`, the ones the template database names.
    pub fn saved_templates(&self) -> HashMap<u32, String> {
        let plain = |n: &str| !n.contains(['"', '\\', '\n', '\r', '\0']);
        self.templates
            .iter()
            .filter(|(name, _)| self.is_template(name) && plain(name))
            .map(|(name, &g)| {
                let name = self.objects.get(&g).map_or(name, |o| &o.name);
                (g, name.clone())
            })
            .collect()
    }

    /// Whether `name` is an object template's: one the template database
    /// names (`"Supply Drop (GL)"`, `"AMX30"`, the factions' `"OC"`). A
    /// name that only looks like one is not: `"HqInterior"`, which the
    /// HQ scripts give the interiors they spawn.
    pub fn is_template(&self, name: &str) -> bool {
        self.template_names.contains(&name.to_ascii_lowercase())
    }

    /// Takes the commands issued since the last call.
    pub fn take_commands(&mut self) -> Vec<Command> {
        std::mem::take(&mut self.commands)
    }

    /// The template `name` names, made on first use: an object scripts
    /// can copy with `Pg.Spawn`, but not in the world.
    ///
    /// Its guid goes by its name, so it is the same in every session, as
    /// the 360's are: there a template's guid is its id in the data
    /// (Recovered: 0x824A0C38 tells one by its top bit). The numbers
    /// themselves are the port's own (Invented); a save keeps the name
    /// instead ([`saved_templates`](Self::saved_templates)).
    pub(crate) fn template(&mut self, name: &str) -> u32 {
        let key = name.to_ascii_lowercase();
        if let Some(&g) = self.templates.get(&key) {
            return g;
        }
        let mut g = named_template(&key);
        // Two names with one number: the later takes the next free one.
        while self.objects.contains_key(&g) {
            g = FIRST_NAMED_TEMPLATE + (g + 1 - FIRST_NAMED_TEMPLATE) % NAMED_TEMPLATES;
        }
        self.templates.insert(key, g);
        let mut o = Object::new(name, [0.0; 3]);
        *o.awake = false;
        self.insert(g, o);
        g
    }

    /// Spawns a copy of `what` and tells the game to. A crewed vehicle
    /// (`"Mi26 (VZA Intro) (Driver)"`) comes with its pilot in the
    /// driver's seat, as scripts expect of `Vehicle.GetDriver`; so does one
    /// whose template seats its own driver (the support helicopters,
    /// `"AH1Z (Ewan)"`: Ewan, `"Recruit Ewen Garret"`).
    pub(crate) fn spawn(&mut self, what: String, position: [f32; 3], yaw: f32) -> u32 {
        let lower = what.to_ascii_lowercase();
        let driver = if lower.ends_with("(driver)") {
            Some(PILOT.to_owned())
        } else {
            self.template_drivers.get(&lower).cloned()
        };
        let guid = self.spawn_guid();
        let mut object = Object::new(&what, position);
        object.yaw = yaw;
        if let Some(l) = self.template_labels.get(&what.to_ascii_lowercase()) {
            object = object.with_label_hashes(l.iter().copied());
        }
        self.insert(guid, object);
        self.fresh.push(guid);
        self.note_script(guid, &lower);
        self.commands.push(Command::Spawn {
            guid,
            what,
            position,
            yaw,
        });
        if let Some(driver) = driver {
            let pilot = self.spawn_guid();
            let mut o = Object::new(&driver, position);
            *o.vehicle = Some(guid);
            self.insert(pilot, o);
            self.commands.push(Command::Spawn {
                guid: pilot,
                what: driver,
                position,
                yaw,
            });
            self.commands.push(Command::EnterVehicle {
                guid: pilot,
                vehicle: guid,
                seat: "d".into(),
                instant: true,
            });
        }
        // A full one (`"Ka29b (Full)"`, a soldier delivery's) comes with its
        // passengers too, as its other `Rider` records name them
        // (inferred from the name: `MrxSoldierDelivery` takes them out with
        // `Ai.Deploy` once it has landed). So does an army's pursuit
        // helicopter (`"MH53J (Pursuit)"`), whose own script
        // (`pursuitcopter`) lands it and takes them out the same way.
        if lower.contains("(full)") || lower.contains("(pursuit)") {
            for rider in self
                .template_passengers
                .get(&lower)
                .cloned()
                .unwrap_or_default()
            {
                let g = self.spawn_guid();
                let mut o = Object::new(&rider, position);
                *o.vehicle = Some(guid);
                if let Some(l) = self.template_labels.get(&rider.to_ascii_lowercase()) {
                    o = o.with_label_hashes(l.iter().copied());
                }
                self.insert(g, o);
                self.commands.push(Command::Spawn {
                    guid: g,
                    what: rider,
                    position,
                    yaw,
                });
                self.commands.push(Command::EnterVehicle {
                    guid: g,
                    vehicle: guid,
                    seat: "p".into(),
                    instant: true,
                });
            }
        }
        guid
    }

    /// The way the player's camera looks across the ground, radians about
    /// y (0 is +z). From the 360 code: `Camera.GetYaw` (0x82316ad8),
    /// `Pg.FindPointFromCamera` (0x823374c0) and `Pg.SpawnFromCamera`
    /// (0x82336e58) read the player's view (its matrix at +0x38), not how
    /// she stands. Before the game has fed a camera, her own yaw.
    fn camera_yaw(&self) -> Option<f32> {
        match self.camera {
            // Straight up or down, the 360 takes +x (0x823374c0).
            Some(c) if c.forward[0] == 0.0 && c.forward[2] == 0.0 => {
                Some(std::f32::consts::FRAC_PI_2)
            }
            Some(c) => Some(c.forward[0].atan2(c.forward[2])),
            None => self.objects.get(&self.player?).map(|o| o.yaw),
        }
    }

    /// The point `distance` ahead of the player's camera across the
    /// ground, turned by `turn` radians, and `up` over her feet: from the
    /// camera's own place ([`Self::camera_yaw`]'s 360 code). INVENTED: the
    /// height is over hers, where the 360 takes the terrain's or the
    /// water's at that point, whichever is higher (0x82194e20, 0x821d15a0).
    fn ahead_of_camera(&self, distance: f32, up: f32, turn: f32) -> Option<[f32; 3]> {
        let her = self.objects.get(&self.player?)?;
        let eye = self.camera.map_or(*her.position, |c| c.eye);
        let (s, c) = (self.camera_yaw()? + turn).sin_cos();
        Some([
            eye[0] + s * distance,
            her.position[1] + up,
            eye[2] + c * distance,
        ])
    }

    /// The template a script means by `given`: its guid, a name's guid
    /// from a save of another session (not made yet in this one), or an
    /// object whose template it is.
    fn given_template(&mut self, given: u32) -> Option<u32> {
        if let Some(name) = self.objects.get(&given).map(|o| o.name.clone()) {
            return Some(match is_template_guid(given) {
                true => given,
                false => self.template(&name),
            });
        }
        let name = is_template_guid(given)
            .then(|| {
                self.template_names
                    .iter()
                    .find(|n| named_template(n) == given)
            })
            .flatten()?
            .clone();
        Some(self.template(&name))
    }

    /// A new weapon of `template` in `who`'s hands, with nothing in
    /// reserve; it is not in their list yet.
    fn new_weapon(&mut self, who: u32, template: u32) -> Option<u32> {
        let name = self.objects.get(&template)?.name.clone();
        let at = self.objects.get(&who).map_or([0.0; 3], |o| *o.position);
        let guid = self.spawn_guid();
        let mut o = Object::new(&name, at);
        if let Some(l) = self.template_labels.get(&name.to_ascii_lowercase()) {
            o = o.with_label_hashes(l.iter().copied());
        }
        self.insert(guid, o);
        let carried = crate::inventory::Carried {
            owner: who,
            template,
            reserve: 0,
        };
        self.inventory.carried.insert(guid, carried);
        Some(guid)
    }

    /// Gives `who` the weapons `given` (guids) in place of what they
    /// carried. Recovered (0x824A0C38): a template's guid makes a fresh
    /// weapon, here with nothing in reserve; a weapon's own guid gives
    /// that very weapon, so with the reserve it had (the shooting range
    /// contracts take hers away and hand the same ones back).
    fn arm(&mut self, who: u32, given: &[u32]) {
        let mut had: HashMap<u32, crate::inventory::Carried> = HashMap::new();
        for w in self.inventory.weapons.remove(&who).unwrap_or_default() {
            had.extend(self.inventory.carried.remove(&w).map(|c| (w, c)));
        }
        let (mut list, mut names, mut kept) = (Vec::new(), Vec::new(), Vec::new());
        for &g in given {
            let own = had
                .remove(&g)
                .or_else(|| self.inventory.laid_down.remove(&g))
                .filter(|_| self.objects.contains_key(&g));
            let weapon = if let Some(c) = own {
                let c = crate::inventory::Carried { owner: who, ..c };
                self.inventory.carried.insert(g, c);
                kept.push(g);
                Some(g)
            } else {
                self.given_template(g).and_then(|t| self.new_weapon(who, t))
            };
            if let Some(weapon) = weapon {
                names.extend(self.weapon_name(weapon));
                list.push(weapon);
            }
        }
        for w in had.into_keys() {
            self.take_object(w);
        }
        self.inventory.weapons.insert(who, list);
        self.commands.push(Command::Loadout {
            who,
            weapons: names,
        });
        for g in kept {
            if let Some(weapon) = self.weapon_name(g) {
                let rounds = self.inventory.carried[&g].reserve;
                self.commands.push(Command::Reserve {
                    who,
                    weapon,
                    rounds,
                });
            }
        }
    }

    /// The game says what `who` carries: each weapon's template name and
    /// its reserve, in `GetAllWeapons`' order. The scripts' list follows,
    /// with no command back: a weapon still there keeps its guid, a new
    /// one gets one, one gone goes. So the scripts see the guns she
    /// started with or picked up, as on the 360, where the natives read
    /// the engine's own list (Recovered: 0x82325EA0, store 0x83656B58).
    ///
    /// Not while a change of the scripts' is still on its way to the game.
    /// A designator is the scripts' own to give and take. Invented: a
    /// reserve at [`INFINITE_RESERVE`], the port's stand-in for the 360's
    /// infinite-ammo list (0x823305f0), stays at it whatever the game says.
    pub fn carries(&mut self, who: u32, held: &[(String, u32)]) {
        let under_way = self.commands.iter().any(|c| match c {
            Command::Loadout { who: w, .. }
            | Command::Reserve { who: w, .. }
            | Command::DropWeapon { who: w, .. } => *w == who,
            _ => false,
        });
        if under_way {
            return;
        }
        let designator = self.strikes.equipped.get(&who).copied();
        let mut had = self.inventory.of(who).to_vec();
        let mut list = Vec::with_capacity(had.len());
        for (name, reserve) in held {
            let same = had.iter().position(|&w| {
                Some(w) != designator
                    && self
                        .weapon_name(w)
                        .is_some_and(|n| n.eq_ignore_ascii_case(name))
            });
            let weapon = match same {
                Some(i) => Some(had.remove(i)),
                None => {
                    let template = self.template(name);
                    self.new_weapon(who, template)
                }
            };
            let Some(weapon) = weapon else { continue };
            if let Some(c) = self.inventory.carried.get_mut(&weapon)
                && c.reserve != INFINITE_RESERVE
            {
                c.reserve = *reserve;
            }
            list.push(weapon);
        }
        for w in had {
            if Some(w) == designator {
                list.push(w);
            } else {
                self.inventory.carried.remove(&w);
                self.take_object(w);
            }
        }
        self.inventory.weapons.insert(who, list);
    }

    /// The name of weapon `weapon`'s template.
    fn weapon_name(&self, weapon: u32) -> Option<String> {
        let c = self.inventory.carried.get(&weapon)?;
        self.objects.get(&c.template).map(|o| o.name.clone())
    }

    /// `who`'s first (or second) weapon that isn't thrown.
    fn held(&self, who: u32, nth: usize) -> Option<u32> {
        self.inventory
            .of(who)
            .iter()
            .copied()
            .filter(|&w| {
                self.weapon_name(w)
                    .is_some_and(|n| !self.inventory.thrown.contains(&n.to_ascii_lowercase()))
            })
            .nth(nth)
    }

    /// Notes that `guid`, just spawned from template `lower` (its name in
    /// lower case), is to have its template's object script run on it, as
    /// the engine runs it on every object of the template.
    pub(crate) fn note_script(&mut self, guid: u32, lower: &str) {
        if let Some(&(script, data)) = self.template_scripts.get(lower) {
            self.script_spawns.push((guid, script, data));
            self.scripted.insert(guid, script);
        }
    }

    pub(crate) fn spawn_guid(&mut self) -> u32 {
        self.next_spawn += 1;
        FIRST_SPAWNED + self.next_spawn
    }

    /// The game says how long `guid`'s last raw clip is (seconds): it
    /// runs out from now.
    pub fn raw_clip_length(&mut self, guid: u32, seconds: f32) {
        self.raw_clips.insert(guid, Some(seconds));
    }

    /// Takes object `guid` out of the world, as `Object.Remove` does: its
    /// object script hears it went, and the game is told.
    pub fn remove_object(&mut self, guid: u32) {
        if self.take_object(guid).is_some_and(|o| o.alive) {
            self.removed_alive.insert(guid);
        }
        if let Some(script) = self.scripted.remove(&guid) {
            self.script_removals.push((guid, script));
        }
        self.inventory.drop(guid);
        self.fades.remove(&guid);
        self.no_goals(guid);
        self.commands.push(Command::Remove(guid));
    }

    /// Moves the fades on by `dt` seconds. From the 360 code (0x821B8630):
    /// a fade's time left runs down; once it is below 0, an object faded
    /// with the flag goes, by the queue `Object.Remove` uses (0x822567D0
    /// on 0x8357F9B8); without it, it stays.
    pub fn tick_fades(&mut self, dt: f32) {
        let mut gone = Vec::new();
        self.fades.retain(|&g, (left, remove)| {
            *left -= dt;
            if *left < 0.0 {
                if *remove {
                    gone.push(g);
                }
                return false;
            }
            true
        });
        gone.sort_unstable();
        for g in gone {
            self.remove_object(g);
        }
    }

    /// Moves the raw clips on by `dt` seconds.
    pub fn tick_raw_clips(&mut self, dt: f32) {
        for left in self.raw_clips.values_mut().flatten() {
            *left -= dt;
        }
    }

    /// Wakes the objects the player has come within their hibernation
    /// distance of ([`Object::wake_radius`]) and puts to sleep those she has left
    /// [`HIBERNATION_MARGIN`] beyond it: what `Object.IsAwake` and
    /// `Event.ObjectHibernation` read. The engine hibernates what is far
    /// from the player (inferred from the scripts: PmcCon001's gate
    /// opener waits for the villa's front door to sleep, then to wake as
    /// she comes back). She, what she rides, templates and carried
    /// weapons keep theirs. Objects of layers not loaded aren't in play
    /// at all, and never awake.
    ///
    /// What the scripts spawned since the last update is left awake this
    /// once: a spawn starts in play, and the supply drops wait for their
    /// helicopter to be awake (`Event.ObjectHibernation`) before they hang
    /// its cargo and send it off. The helicopters start at the contract's
    /// spawn points, which can lie beyond the hibernation distance
    /// (VzaCon001's weapon drop: about 190 m from where she lands, 172 m
    /// from the drop zone); in the real game's recording that helicopter
    /// comes 4 s after the objective is shown, so it isn't waiting for her
    /// to come near (inferred from the scripts and the footage).
    ///
    /// The same pass finds who rides something, for [`Self::riders`].
    pub fn update_hibernation(&mut self) {
        let since = std::time::Instant::now();
        self.update_hibernation_by(|| since.elapsed().as_secs_f32() * 1.0e6);
    }

    /// [`Self::update_hibernation`] with the wakes' budget spent by
    /// `clock`, which reads in microseconds: real time in play. How many
    /// wake in one update then depends on how busy the machine is, so the
    /// tests that count them give a clock of their own.
    fn update_hibernation_by(&mut self, clock: impl Fn() -> f32) {
        let fresh = std::mem::take(&mut self.fresh);
        // Each object's template `Distance`, looked up once: the template
        // it was placed as, else the one it is named after. Only objects
        // that came since the last look-up lack one: with none come
        // (whatever comes moves the labels generation or the count), the
        // pass over every object is skipped (85,500 on ChiCon002: 0.5 ms
        // a tick).
        let stamp = (self.labels_generation, self.objects.len());
        let mut looked_up = Vec::new();
        if (!self.template_hibernation.is_empty() || !self.placed_hibernation.is_empty())
            && self.distances_read != Some(stamp)
        {
            self.distances_read = Some(stamp);
            for (g, o) in &mut self.objects {
                if o.template_distance.is_none() {
                    let name = self.placed_as.get(g).unwrap_or(&o.name);
                    o.template_distance =
                        Some(self.placed_hibernation.get(g).copied().or_else(|| {
                            self.template_hibernation
                                .get(&name.to_ascii_lowercase())
                                .copied()
                        }));
                    looked_up.push(*g);
                }
            }
        }
        // The list is brought up to date: newcomers, those gone, and those
        // whose place, state, ride or distance was written to since.
        self.hib.sync(&mut self.objects, &looked_up);
        self.riders.clear();
        self.riders.extend(self.hib.riders.iter().copied());
        let Some(her) = self.player.and_then(|p| self.objects.get(&p)) else {
            return;
        };
        let (at, riding) = (Vec3::from(her.position), *her.vehicle);
        // Attached objects (a rider, a carried weapon) are left out: they
        // take their parent's state below (`HibLink_OnAttach0..4`).
        let mut queue = std::mem::take(&mut self.wake_queue);
        // Whether each would sleep or wake, first: few do in a tick, and
        // only those need the checks of who keeps theirs (look-ups in
        // the carried weapons and the fresh spawns, which cost a 1440p
        // story tick more than all the rest of the pass). From the 360
        // code: the placed objects are tested from their packed places in
        // the grid's blocks, every block every frame (0x8227A8C0 sends
        // them all to the job 0x8285B958, whose 0x8285B030 posts only
        // those whose state changes, 0x82279F28); here the compact list
        // stands for the blocks, and those that moved since they were
        // placed are tested from where they are.
        let candidates: Vec<(u32, bool)> = self
            .hib
            .changes(at)
            .chain(self.hib.movers.iter().filter_map(|g| {
                let o = self.objects.get(g)?;
                let d = flat(Vec3::from(o.position), at);
                let wake = o.wake_radius();
                let sleeps = *o.awake && d > wake + HIBERNATION_MARGIN;
                let wakes = !*o.awake && d <= wake;
                (sleeps || wakes).then_some((*g, sleeps))
            }))
            .collect();
        for (g, sleeps) in candidates {
            let Some(o) = self.objects.get_mut(&g) else {
                continue;
            };
            if Some(g) == self.player
                || Some(g) == riding
                || (FIRST_TEMPLATE..FIRST_SPAWNED).contains(&g)
                || o.vehicle.is_some()
                || self.inventory.carried.contains_key(&g)
                || fresh.contains(&g)
            {
                continue;
            }
            // Leaving: hibernates at once. Coming in: joins the pending
            // queue (`Hib_UpdateFrame` 0x8225AE18).
            if sleeps {
                *o.awake = false;
                queue.cancel(g);
            } else {
                queue.request(g);
            }
        }
        // One waiting that has gone out of reach again hibernates.
        let gone: Vec<u32> = queue
            .pending()
            .filter(|p| {
                self.objects
                    .get(p)
                    .is_none_or(|o| flat(Vec3::from(o.position), at) > o.wake_radius())
            })
            .collect();
        for p in gone {
            queue.cancel(p);
        }
        // The ready ones wake, first in first out, within the frame's
        // budget (in microseconds, inferred). From the 360 code
        // (`Hib_CanWake` 0x8225A368): an object is ready once each of its
        // components that takes part says so (17 of the 100 managers
        // registered by 0x82405920; each asks the resource manager whether
        // what the component names, its model, animation set or script,
        // is resident), and its attached objects are. Here the game names
        // those still reading their model ([`Self::unready`]); the
        // watchdog forces the rest.
        let start = clock();
        let unready = &self.unready;
        static HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if let Some(g) = queue.pending().find(|g| unready.contains(g))
            && !HELD.swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            eprintln!("hibernation: {g:#x}'s wake waits for its model to be read");
        }
        let frame = queue.frame(
            |g, force| force || !unready.contains(&g),
            || clock() - start,
            false,
        );
        for g in frame.woken {
            if let Some(o) = self.objects.get_mut(&g) {
                *o.awake = true;
            }
        }
        self.wake_queue = queue;
        // Attached objects take their parent's state: riders their
        // vehicle's, carried weapons their holder's.
        let children: Vec<u32> = self
            .riders
            .iter()
            .chain(self.inventory.carried.keys())
            .copied()
            .collect();
        let objects = &self.objects;
        let carried = &self.inventory.carried;
        let follow = m2_engine::hibernation::follow_parents(
            &children,
            |c| {
                objects
                    .get(&c)
                    .and_then(|o| *o.vehicle)
                    .or_else(|| carried.get(&c).map(|w| w.owner))
            },
            |r| objects.get(&r).map(|o| *o.awake),
        );
        // Written only when it changes: a write marks the object to be
        // looked at again ([`Watched`]).
        for (c, awake) in follow {
            if let Some(o) = self.objects.get_mut(&c)
                && *o.awake != awake
            {
                *o.awake = awake;
            }
        }
    }
}

impl World for ScriptWorld {
    fn position(&self, guid: u32) -> Option<[f32; 3]> {
        self.objects.get(&guid).map(|o| *o.position)
    }
    fn is_alive(&self, guid: u32) -> bool {
        self.objects.get(&guid).is_some_and(|o| o.alive)
    }
    fn killer(&self, guid: u32) -> Option<u32> {
        self.objects.get(&guid)?.killer
    }
    fn casualty_told(&self, guid: u32) -> bool {
        self.objects.get(&guid).is_some_and(|o| o.casualty_told)
    }
    fn vehicle_of(&self, guid: u32) -> Option<u32> {
        *self.objects.get(&guid)?.vehicle
    }
    fn grounded(&self, guid: u32) -> bool {
        !self.airborne.contains(&guid)
    }
    fn player(&self) -> Option<u32> {
        self.player
    }
    fn is_awake(&self, guid: u32) -> bool {
        self.objects.get(&guid).is_some_and(|o| *o.awake)
    }
    fn raw_clip_left(&self, guid: u32) -> Option<f32> {
        self.raw_clips.get(&guid).copied().flatten()
    }
    /// On screen: in play, not hidden (nor put under the island), its
    /// place (a rider's, its vehicle's) inside the camera's view, and not
    /// found behind something solid at the game's last look.
    fn is_visible(&self, guid: u32) -> Option<bool> {
        let camera = self.camera?;
        let Some(o) = self.objects.get(&guid) else {
            return Some(false);
        };
        let at = o
            .vehicle
            .and_then(|v| self.objects.get(&v))
            .map_or(*o.position, |v| *v.position);
        Some(!o.hidden && at[1] > HIDDEN_BELOW && camera.sees(at) && !self.unseen.contains(&guid))
    }
    fn labels(&self, guid: u32) -> Vec<u32> {
        self.objects
            .get(&guid)
            .map_or_else(Vec::new, Object::all_labels)
    }
    fn health(&self, guid: u32) -> Option<f32> {
        self.objects.get(&guid).map(|o| o.health)
    }
    fn inside(&self, guid: u32, boundary: u32) -> Option<bool> {
        let region = self.regions.get(&boundary)?;
        let at = self.objects.get(&boundary)?;
        // A rider is where its vehicle is.
        let o = self.objects.get(&guid)?;
        let p = o
            .vehicle
            .and_then(|v| self.objects.get(&v))
            .map_or(*o.position, |v| *v.position);
        Some(region.contains([at.position[0], at.position[2]], at.yaw, p[0], p[2]))
    }
    fn labelled(&self, label: &str) -> Vec<u32> {
        let alternatives = crate::events::class_alternatives(label);
        let mut out: Vec<u32> = self
            .objects
            .iter()
            .filter(|(_, o)| alternatives.iter().any(|terms| o.is_of(terms)))
            .map(|(&g, _)| g)
            .collect();
        out.sort_unstable();
        out
    }
    fn visit_labels(&self, visit: &mut dyn FnMut(u32, &mut dyn Iterator<Item = u32>)) -> bool {
        for (&g, o) in &self.objects {
            let mut labels = o
                .labels
                .iter()
                .map(|l| m2_assets::name_hash(l))
                .chain(o.label_hashes.iter().copied());
            visit(g, &mut labels);
        }
        true
    }
    fn unheard_at_gate(&self, a: u32, gate: u32) -> bool {
        // Only in a vehicle does she have a horn to sound (inferred;
        // [`crate::events::World::unheard_at_gate`]).
        let hers = self
            .player
            .is_some_and(|p| self.vehicle_of(p).is_some_and(|v| a == p || a == v));
        hers && self.gates.contains(&gate)
            && self.honk_heard <= 0.0
            && !self.disguised_for_gate(gate)
    }
    fn died(&self, guid: u32) -> bool {
        !self.is_alive(guid) && !self.removed_alive.contains(&guid)
    }
    fn labels_generation(&self) -> Option<u64> {
        // With the world's place and its object count, so that a world
        // whose objects came or went without saying so is read afresh.
        // Whatever changes an object's labels says so
        // ([`ScriptWorld::labels_changed`]): counting every object's labels
        // here went over all of them each update (76,000 with a
        // contract's layers in: 0.8 ms a tick on ChiCon002).
        let at = std::ptr::from_ref(self) as u64;
        Some(self.labels_generation ^ ((self.objects.len() as u64) << 40) ^ at.rotate_left(20))
    }
    fn named(&self, name: &str) -> Option<u32> {
        self.by_name(name)
    }

    fn hijack_presses(&self) -> &[(f64, u32)] {
        self.hijack.presses()
    }

    fn button_presses(&self) -> &[(f64, String)] {
        &self.buttons
    }

    fn take_messages(&mut self, channel: u8, most: usize) -> Vec<crate::events::Message> {
        self.queues.take(channel, most)
    }

    fn hijack_held_since(&self, button: u32) -> Option<f64> {
        self.hijack.held_since(button)
    }
}

/// The world shared between the game and the script libraries.
pub type Shared = Rc<RefCell<ScriptWorld>>;

/// Whether `Vehicle.Enter`'s seat argument names a seat other than the
/// driver's. The scripts pass a letter (`"d"`, `"D"`, `"p"`); the 360's
/// `Vehicle.GetRiders` (0x82346530) reads the same letters as roles:
/// `d` driver, `g` gunner, `c` commander, `p` passenger. Anything else
/// (no seat given) is left as it was: it may be the driver.
fn seat_not_driving(kind: u8) -> bool {
    matches!(kind.to_ascii_lowercase(), b'p' | b'g' | b'c')
}

/// Reports that `guid` reached `at` (its AI goal's location): it, its
/// vehicle and any cargo on that vehicle's winch are there, the cargo is
/// let go (a delivery) and moved there in play too (a [`Command::Move`]:
/// the game may have put it down where it was made, before the winch took
/// it), and the goal's callbacks run. Returns any errors.
pub fn arrived(world: &Shared, guid: u32, at: [f32; 3]) -> Vec<mlua::Error> {
    {
        let mut w = world.borrow_mut();
        let carrier = w.vehicle_of(guid).unwrap_or(guid);
        let cargo: Vec<u32> = w
            .winch
            .iter()
            .filter(|(_, c)| **c == Some(carrier))
            .map(|(&g, _)| g)
            .collect();
        let riders: Vec<u32> = w
            .objects
            .iter()
            .filter(|(_, o)| o.vehicle == Some(carrier))
            .map(|(&g, _)| g)
            .collect();
        for g in [carrier]
            .into_iter()
            .chain(riders)
            .chain(cargo.iter().copied())
        {
            if let Some(o) = w.objects.get_mut(&g) {
                *o.position = at;
                o.rotation = None;
            }
        }
        for g in cargo {
            w.set_winch(g, None);
            w.commands.push(Command::Move {
                guid: g,
                position: at,
            });
        }
    }
    goal_finished(world, guid)
}

impl ScriptWorld {
    /// The script side of the engine's reset before a retry load (the 360's
    /// 0x8230C740). From the 360 code: it stops the helicopter waves
    /// (0x8223B390 frees the table `Pg.StartHeliWaveSpawner` wrote and
    /// zeroes its state), and AI_ResetForLoad (0x822F8868) frees every AI
    /// agent and cancels their pending requests (0x822FA340). Inferred: an
    /// agent freed takes its goal with it, so no goal callback waiting on
    /// the AI may fire into the reloaded scripts. Then the transients go
    /// ([`ScriptWorld::remove_transients`]).
    pub fn reset_for_load(&mut self) {
        self.heli_waves.stop();
        self.reset_goals();
        self.remove_transients();
        // Her object lives again, ahead of the load's scripts: what they
        // set of her health then holds (inferred, not traced).
        if let Some(o) = self.player.and_then(|p| self.objects.get_mut(&p))
            && !o.alive
        {
            o.alive = true;
            o.health = o.max_health;
        }
    }

    /// Takes away every object made since the level was laid out, as the
    /// retry's `World_RemoveTransients` (0x82211670) does; returns how
    /// many. From the 360 code: every object whose record (0x8365808C)
    /// has flag 0x40 at +0x1A goes to the removal queue `Object.Remove`
    /// uses (0x822567D0 on 0x8357F9B8). The scripts' spawns set that flag
    /// (`Pg.Spawn`, `Pg.SpawnRelative`, `Pg.SpawnFromCamera`,
    /// `Junk.SpawnWithModel`, `Junk.SpawnHomingProjectile`, the air
    /// strikes' spawns), as do the engine's own (riders it seats, thrown
    /// weapons, projectiles, debris, traffic and passers-by). First, for
    /// each player, the flag is cleared on her and on everything linked
    /// under her, all the way down (0x82211598 walks the link table
    /// 0x83656008, [`crate::links`]), so she and what she holds stay.
    /// Inferred: the weapons she carries are linked under her. Here, the
    /// objects made with a spawned guid ([`FIRST_SPAWNED`] and up) are the
    /// flagged ones.
    pub fn remove_transients(&mut self) -> usize {
        let mut keep = HashSet::new();
        let mut open: Vec<u32> = self.player.into_iter().collect();
        while let Some(g) = open.pop() {
            if keep.insert(g) {
                open.extend(self.links.children(g));
                open.extend(self.inventory.of(g).iter().copied());
            }
        }
        let mut gone: Vec<u32> = self
            .objects
            .keys()
            .copied()
            .filter(|&g| g >= FIRST_SPAWNED && !keep.contains(&g))
            .collect();
        gone.sort_unstable();
        for &g in &gone {
            self.remove_object(g);
        }
        gone.len()
    }

    /// The game searches the drop zones the scripts test from now on
    /// ([`ScriptWorld::drop_tests`], [`ScriptWorld::answer_drop_test`]).
    pub fn search_drop_zones(&mut self) {
        self.drop_searcher = true;
    }

    /// The drop zone tests under way: number, point, test.
    pub fn drop_tests(&self) -> Vec<(u32, [f32; 3], DropZone)> {
        self.drop_tests
            .iter()
            .map(|(id, _, at, zone)| (*id, *at, *zone))
            .collect()
    }

    /// Drop zone test `id` ended: `found`, and the spot (the search's
    /// window either way, as the 360 reports it). Its callback hears so on
    /// the next tick.
    pub fn answer_drop_test(&mut self, id: u32, found: bool, at: [f32; 3]) {
        self.drop_answers.push((id, found, at));
    }
}

/// Answers the drop zone tests whose outcome is in: the game's searches'
/// ([`ScriptWorld::answer_drop_test`]), the callback hearing `(found, x,
/// y, z)` as the 360's does (0x822CEB80); or, with no game searching
/// them (a run of the scripts alone), every test found at its point.
/// Returns any errors.
pub fn answer_drop_tests(world: &Shared) -> Vec<mlua::Error> {
    let due: Vec<(Function, bool, [f32; 3])> = {
        let mut w = world.borrow_mut();
        if w.drop_searcher {
            let answers = std::mem::take(&mut w.drop_answers);
            answers
                .into_iter()
                .filter_map(|(id, found, at)| {
                    let i = w.drop_tests.iter().position(|t| t.0 == id)?;
                    Some((w.drop_tests.remove(i).1, found, at))
                })
                .collect()
        } else {
            std::mem::take(&mut w.drop_tests)
                .into_iter()
                .map(|(_, f, at, _)| (f, true, at))
                .collect()
        }
    };
    let mut errors = Vec::new();
    for (f, found, [x, y, z]) in due {
        if let Err(e) = f.call::<()>((found, x, y, z)) {
            errors.push(e);
        }
    }
    errors
}

/// Tells the scripts the assets they asked for have loaded: each load's
/// callback with its data unpacked, as `MrxUtil.CallWithOptionalArgs`
/// calls it (a table's items, else the value itself). The callbacks take
/// that shape (`MrxBriefing`'s takes the asset's name and false for "not
/// timed out", `MrxStarter`'s its name, type and false, `MrxUtil.
/// LoadingCallback` its counter); their own 15 s timers give the same call
/// with true. Returns any errors.
pub fn answer_asset_loads(world: &Shared) -> Vec<mlua::Error> {
    let loads = std::mem::take(&mut world.borrow_mut().asset_loads);
    let mut errors = Vec::new();
    for (f, data) in loads {
        let args: Vec<Value> = match data {
            Value::Table(t) => t.sequence_values().filter_map(Result::ok).collect(),
            Value::Nil => Vec::new(),
            other => vec![other],
        };
        if let Err(e) = f.call::<()>(MultiValue::from_vec(args)) {
            errors.push(e);
        }
    }
    let goals = std::mem::take(&mut world.borrow_mut().goal_calls);
    for (guid, callback, done) in goals {
        errors.extend(call_goal_back(guid, callback, done).err());
    }
    errors
}

/// `guid`'s goal is done ([`goal_ended`]).
pub fn goal_finished(world: &Shared, guid: u32) -> Vec<mlua::Error> {
    goal_ended(world, guid, true)
}

/// The goal `guid` was on ended: it leaves the queue, the next one starts
/// ([`crate::goal_queue`]), and its callback is called with its data, who
/// had it, and 1 when it was done or 0 when it failed. From the 360 code:
/// a task done (3) gives 1, one failed (4) 0 (0x822D94D8 → 0x822D95F0 →
/// 0x822D05C8 → 0x822CF1A0). Returns any errors.
pub fn goal_ended(world: &Shared, guid: u32, done: bool) -> Vec<mlua::Error> {
    let callback = world.borrow_mut().pop_goal(guid);
    callback
        .and_then(|c| call_goal_back(guid, c, done).err())
        .into_iter()
        .collect()
}

/// Calls a goal's callback.
fn call_goal_back(
    guid: u32,
    (f, data): crate::goal_queue::Callback,
    done: bool,
) -> mlua::Result<()> {
    let mut args: Vec<Value> = match data {
        Some(t) => t.sequence_values().filter_map(Result::ok).collect(),
        None => Vec::new(),
    };
    args.extend([
        guid_value(Some(guid)),
        Value::Integer(mlua::Integer::from(u8::from(done))),
    ]);
    f.call::<()>(MultiValue::from_vec(args))
}

/// `guid`'s `Follow` role ended for `reason` (`"targetdead"`,
/// `"targettoofar"`, ...): its callback runs with its data, who had the
/// role, then the reason (from the 360 code, 0x822D12A8), and is dropped.
/// Returns any errors.
pub fn role_ended(world: &Shared, lua: &Lua, guid: u32, reason: &str) -> Vec<mlua::Error> {
    let done: Vec<_> = {
        let mut w = world.borrow_mut();
        let (done, keep) = std::mem::take(&mut w.role_callbacks)
            .into_iter()
            .partition(|(g, _, _)| *g == guid);
        w.role_callbacks = keep;
        done
    };
    let mut errors = Vec::new();
    for (_, f, data) in done {
        let mut args: Vec<Value> = match data {
            Some(t) => t.sequence_values().filter_map(Result::ok).collect(),
            None => Vec::new(),
        };
        let reason = lua.create_string(reason).map_or(Value::Nil, Value::String);
        args.extend([guid_value(Some(guid)), reason]);
        if let Err(e) = f.call::<()>(MultiValue::from_vec(args)) {
            errors.push(e);
        }
    }
    errors
}

/// Whether `Human.PlayRawAnimation`'s optional arguments (after the clip)
/// have the clip's root drive the character: two booleans, a number, then
/// the boolean asked for, each taken only if the next argument is of its
/// type (0x82324990). A nil is a boolean, false (0x82308230).
fn driven_clip(rest: &[Value]) -> bool {
    let mut rest = rest.iter().peekable();
    let is_bool = |v: &&Value| matches!(v, Value::Boolean(_) | Value::Nil);
    rest.next_if(is_bool);
    rest.next_if(is_bool);
    rest.next_if(|v| matches!(v, Value::Integer(_) | Value::Number(_)));
    matches!(rest.next(), Some(Value::Boolean(true)))
}

fn id(v: Option<&Value>) -> Option<u32> {
    crate::events::as_guid(v?)
}

/// A faction argument (`"Pmc"`), in lower case.
/// The bound of a relation either way (from the 360 code: -100 and 100
/// at 0x820f8c3c and 0x820d9f18).
const RELATION_LIMIT: f32 = 100.0;

impl ScriptWorld {
    /// Sets how `from` regards `to`, in that order only.
    fn set_relation(&mut self, from: RelationSide, to: RelationSide, value: f32) {
        use RelationSide::Template;
        let value = value.clamp(-RELATION_LIMIT, RELATION_LIMIT);
        match (from, to) {
            (Template(a), Template(b)) => self.relations.insert((a, b), value),
            pair => self.own_relations.insert(pair, value),
        };
    }

    /// The record of exactly this pair, if there is one.
    fn relation_record(&self, from: &RelationSide, to: &RelationSide) -> Option<f32> {
        use RelationSide::Template;
        match (from, to) {
            (Template(a), Template(b)) => self.relations.get(&(a.clone(), b.clone())),
            _ => self.own_relations.get(&(from.clone(), to.clone())),
        }
        .copied()
    }
}

/// One side of a relation, as the relation table keys it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum RelationSide {
    /// A template's name in lower case (`"oc"`).
    Template(String),
    /// One object, by its guid.
    One(u32),
}

/// A side of a relation as given, then the parent it falls back to while
/// no record is found. A name stands for itself; a template's guid
/// (`Pg.GetGuidByName("OC")`) for its name; anyone else for themselves,
/// then their faction, the parent the 360 code walks up to (inferred: the
/// parent chain itself isn't read, only the faction), else their own
/// name. The player is her faction alone: the port keeps one relation to
/// her.
fn relation_sides(w: &ScriptWorld, v: Option<&Value>) -> Option<Vec<RelationSide>> {
    use RelationSide::{One, Template};
    if let Some(Value::String(s)) = v {
        return Some(vec![Template(s.to_string_lossy().to_ascii_lowercase())]);
    }
    let g = id(v)?;
    let o = w.objects.get(&g)?;
    if (FIRST_TEMPLATE..FIRST_SPAWNED).contains(&g) {
        return Some(vec![Template(o.name.to_ascii_lowercase())]);
    }
    let parent = Template(
        o.faction_name()
            .unwrap_or(o.name.as_str())
            .to_ascii_lowercase(),
    );
    Some(if w.player == Some(g) {
        vec![parent]
    } else {
        vec![One(g), parent]
    })
}

/// A sound category argument (`non_ui`), as named.
fn category(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) => Some(s.to_string_lossy()),
        _ => None,
    }
}

/// The factions' templates' names: their name hashes are the factions'
/// guids (`MrxGuiHudVehicleDisguise.Init`'s faction textures are keyed by
/// them).
pub const FACTIONS: [&str; 9] = [
    "Allied", "China", "Civ", "Guerilla", "OC", "Pirate", "PMC", "VZ", "Police",
];

/// How many VO sequences the engine keeps (from the 360 code: 0x20).
const VO_SEQUENCES: usize = 32;

/// The `Distance` an object without hibernation data wakes by, metres:
/// [`HIBERNATION_SCALE`] x it is its wake radius (120 m). From the 360
/// code: `Hib_RadiusFor` 0x8227A4D8 takes 100.0 (0x820D9F18) for an
/// object with no `HibernationControl` record.
const HIBERNATION_DISTANCE: f32 = m2_engine::population::HIBERNATION_DEFAULT;

/// A distance as `Object.SetHibernationDistance` keeps it: truncated to
/// whole metres (the PowerPC's float-to-integer conversion), low 16 bits
/// (from the 360 code).
fn hibernation_metres(d: f32) -> u16 {
    (d as i32) as u16
}

/// A place argument at `a[i]`: three numbers (x, y, z), else an object's
/// place; and the index of the argument after it.
fn place_arg(w: &ScriptWorld, a: &[Value], i: usize) -> Option<([f32; 3], usize)> {
    if let (Some(x), Some(y), Some(z)) = (num(a.get(i)), num(a.get(i + 1)), num(a.get(i + 2))) {
        return Some(([x, y, z], i + 3));
    }
    Some((w.place_of(id(a.get(i))?)?, i + 1))
}

/// `Object.GetDistanceFrom`'s measure from `p` to `q`: flat (x and z
/// only) or not, squared or not (0x8232F688).
fn distance_from(p: [f32; 3], q: [f32; 3], flat: bool, squared: bool) -> f32 {
    let (dx, dy, dz) = (p[0] - q[0], p[1] - q[1], p[2] - q[2]);
    let d2 = if flat {
        dx * dx + dz * dz
    } else {
        dx * dx + dy * dy + dz * dz
    };
    if squared { d2 } else { d2.sqrt() }
}

/// `Sys.ToStringL` (0x82344170), from the 360 code: with no argument,
/// `""`; for a value that is not a table (the last argument; the scripts
/// pass one), what the global `_tostring` makes of it; for a table, one
/// line `"<key> - <value>\n"` per pair (each through `_tostring`), each
/// new line put in front of those before, in `next` order (the port's
/// Lua's order; the 360's own Lua may walk a table in another), or
/// `"(empty)"` when it has none.
fn to_string_l(lua: &Lua, args: MultiValue) -> mlua::Result<Value> {
    let Some(v) = args.into_iter().last() else {
        return Ok(Value::String(lua.create_string("")?));
    };
    let plain: Function = lua.globals().get("_tostring")?;
    let Value::Table(t) = v else {
        return plain.call(v);
    };
    let mut out: Vec<u8> = Vec::new();
    let mut pairs = 0;
    for pair in t.pairs::<Value, Value>() {
        let (k, v) = pair?;
        // Concatenated as Lua would: strings and numbers.
        let text = |v: Value| -> mlua::Result<mlua::String> {
            let made = plain.call::<Value>(v)?;
            let name = made.type_name();
            lua.coerce_string(made)?.ok_or_else(|| {
                mlua::Error::runtime(format!("attempt to concatenate a {name} value"))
            })
        };
        let mut line = text(k)?.as_bytes().to_vec();
        line.extend_from_slice(b" - ");
        line.extend_from_slice(&text(v)?.as_bytes());
        line.push(b'\n');
        line.extend_from_slice(&out);
        out = line;
        pairs += 1;
    }
    if pairs == 0 {
        return Ok(Value::String(lua.create_string("(empty)")?));
    }
    Ok(Value::String(lua.create_string(out)?))
}

/// A whole-number argument, as the 360's `0x82308320` reads one: the
/// number converted to a 32-bit integer, truncated toward zero (PowerPC
/// `fctiwz`, which saturates as Rust's `as` does). Not a number: none.
fn whole(v: Option<&Value>) -> Option<i32> {
    match v? {
        Value::Integer(i) => Some(saturate(*i)),
        Value::Number(n) => Some(*n as i32),
        _ => None,
    }
}

/// A Lua integer (64-bit, or 32-bit on 32-bit targets) held to 32 bits.
fn saturate(i: impl Into<i64>) -> i32 {
    i.into().clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// An optional flag argument, as the 360's `0x82308230` reads one: true
/// only for the boolean true; nil, false, a missing argument and any other
/// type read as false.
fn keep_flag(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::Boolean(true)))
}

fn num(v: Option<&Value>) -> Option<f32> {
    match v? {
        Value::Integer(i) => Some(*i as f32),
        Value::Number(n) => Some(*n as f32),
        _ => None,
    }
}

/// `Ai.Squad`'s actions, by the hash of their `Action` name, as
/// `lua_Ai_Squad` (0x82310428) tells them apart.
mod squad_action {
    pub const ADD_UNIT: u32 = 0x902B_FF30;
    pub const ADD_UNITS: u32 = 0x71CF_B7D3;
    pub const REMOVE_UNIT: u32 = 0xD7AD_DDEF;
    pub const REMOVE_SQUAD: u32 = 0xB975_4669;
    pub const ADD_COMMAND: u32 = 0x7481_E995;
    pub const CLEAR_COMMANDS: u32 = 0xF9E6_FB73;
    pub const GET_UNITS: u32 = 0x784A_FFE8;
    pub const GET_ACTIVE_UNITS: u32 = 0xCB9C_0BCE;
    pub const GET_UNIT_COUNT: u32 = 0xBD2C_9DCA;
    pub const GET_ACTIVE_UNIT_COUNT: u32 = 0x1530_7D18;
}

impl ScriptWorld {
    /// Squad `squad`'s units: the links naming it, in guid order
    /// (inferred: the 360 walks its link table's order), the active ones
    /// only if `active`. From the 360 code, a unit is active while it has
    /// an `Ai` component (0x822F8F50, table 0x836535B0); inferred: while
    /// it is a living object.
    fn squad_units_of(&self, squad: u32, active: bool) -> Vec<u32> {
        let mut out: Vec<u32> = self
            .squad_units
            .iter()
            .filter(|&(_, &s)| s == squad)
            .map(|(&u, _)| u)
            .filter(|u| !active || self.objects.get(u).is_some_and(|o| o.alive))
            .collect();
        out.sort_unstable();
        out
    }
}

/// `Vehicle.OpenDoor(v, door)` or `Vehicle.CloseDoor`: the door is a part's
/// name, hashed (or the hash itself).
fn door_request(w: &mut ScriptWorld, a: &[Value], open: bool) -> mlua::Result<MultiValue> {
    let door = match a.get(1) {
        Some(Value::String(s)) => Some(m2_assets::name_hash(&s.to_string_lossy())),
        Some(Value::Integer(i)) => Some(*i as u32),
        _ => None,
    };
    if let (Some(guid), Some(door)) = (id(a.first()), door) {
        w.doors.insert((guid, door), open);
        w.commands.push(Command::Door { guid, door, open });
    }
    values([])
}

/// The kind of vehicle part `Vehicle.SetParts` names, by its name hash:
/// from the 360 code's table (0x82348af8). The names known are those the
/// scripts pass, and two whose hashes match: `LightBrake` 1,
/// `LightReverse` 2, `LightFront` 3, `CtrlRotation` 4; kinds 5 to 8 by
/// hash alone.
pub fn vehicle_part(hash: u32) -> Option<u8> {
    Some(match hash {
        0x8194_f448 => 1, // LightBrake
        0xdd45_b6c3 => 2, // LightReverse
        0x7139_75a4 => 3, // LightFront
        0xc079_3c78 => 4, // CtrlRotation
        0x98f3_790f => 5,
        0x4905_c3bd => 6,
        0xe91f_1b2f => 7,
        0x3273_505d => 8,
        _ => return None,
    })
}

/// `Pg.StartHeliWaveSpawner`'s argument: its waves, in order, as the 360
/// reads them (0x8233b4d0, 0x8233b1c0): `NumToSpawn` (1), `WaveDelay`
/// (15), `SpawnDist` (150) and `units`, each `{ template, weight }` with
/// the weight 1 when left out and at least 1. A unit that isn't a table
/// with a template is left out.
fn heli_waves(t: &mlua::Table) -> mlua::Result<Vec<crate::heliwaves::Wave>> {
    use crate::heliwaves::{DEFAULT_DELAY, DEFAULT_DISTANCE, Wave};
    let mut out = Vec::new();
    for v in t.sequence_values::<Value>() {
        let Value::Table(w) = v? else { continue };
        let number = |k: &str| num(w.raw_get::<Value>(k).ok().as_ref());
        let mut units = Vec::new();
        if let Ok(Value::Table(u)) = w.raw_get::<Value>("units") {
            for unit in u.sequence_values::<Value>() {
                let Value::Table(unit) = unit? else { continue };
                let template = id(unit.raw_get::<Value>(1).ok().as_ref());
                let weight = num(unit.raw_get::<Value>(2).ok().as_ref()).unwrap_or(1.0);
                if let Some(template) = template {
                    units.push((template, (weight as i32).max(1) as u32));
                }
            }
        }
        out.push(Wave {
            count: number("NumToSpawn").map_or(1, |n| (n as i32).max(1) as u32),
            delay: number("WaveDelay").unwrap_or(DEFAULT_DELAY),
            distance: number("SpawnDist").unwrap_or(DEFAULT_DISTANCE),
            units,
        });
    }
    Ok(out)
}

impl crate::heliwaves::WaveWorld for ScriptWorld {
    fn player(&self) -> Option<([f32; 3], f32)> {
        let o = self.objects.get(&self.player?)?;
        Some((*o.position, o.yaw))
    }
    fn spawn(&mut self, template: u32, at: [f32; 3], yaw: f32) -> Option<u32> {
        let name = self.objects.get(&template)?.name.clone();
        Some(ScriptWorld::spawn(self, name, at, yaw))
    }
    fn alive_at(&self, guid: u32) -> Option<[f32; 3]> {
        self.objects
            .get(&guid)
            .filter(|o| o.alive)
            .map(|o| *o.position)
    }
}

impl crate::skirmish::SkirmishWorld for ScriptWorld {
    fn relation(&self, a: u32, b: u32) -> f32 {
        let name = |h: u32| {
            FACTIONS
                .iter()
                .find(|f| m2_assets::name_hash(f) == h)
                .map(|f| f.to_ascii_lowercase())
        };
        match (name(a), name(b)) {
            (Some(x), Some(y)) => match self.relations.get(&(x.clone(), y.clone())) {
                Some(&r) => r,
                None if x == y => RELATION_LIMIT,
                None => 0.0,
            },
            _ => 0.0,
        }
    }
    fn object(&self, guid: u32) -> Option<([f32; 3], f32)> {
        self.objects.get(&guid).map(|o| (*o.position, o.yaw))
    }
    fn spawn(&mut self, template: u32, at: [f32; 3], yaw: f32) -> Option<u32> {
        let name = self.objects.get(&template)?.name.clone();
        Some(ScriptWorld::spawn(self, name, at, yaw))
    }
    fn done(&self, guid: u32) -> bool {
        self.objects.get(&guid).is_none_or(|o| !o.alive)
    }
    fn move_to(&mut self, guid: u32, at: [f32; 3]) -> bool {
        if !self.objects.contains_key(&guid) {
            return false;
        }
        self.commands.push(Command::Goal {
            guid,
            goal: "MoveTo".into(),
            location: Some(at),
            target: None,
            haste: None,
            path: None,
        });
        true
    }
}

type Native = fn(&mut ScriptWorld, &Lua, &[Value]) -> mlua::Result<MultiValue>;

/// Natives ported from the 360 code one by one (the PMC thread's share of
/// the gap list), each with its function's address.
fn install_ported(
    lib: &dyn Fn(&str) -> mlua::Result<Table>,
    add: &dyn Fn(&Table, &str, Native) -> mlua::Result<()>,
) -> mlua::Result<()> {
    let object = lib("Object")?;
    // Object.Revive(object, fraction) (0x823300f8): its health back to
    // `fraction` (1 when left out) of its most, kept between 0 and the
    // most; out of the destroyed state; true, or nil for no object.
    add(&object, "Revive", |w, _, a| {
        let Some(guid) = id(a.first()) else {
            return values([Value::Nil]);
        };
        let fraction = num(a.get(1)).unwrap_or(1.0);
        let Some(o) = w.objects.get_mut(&guid) else {
            return values([Value::Nil]);
        };
        let health = (o.max_health * fraction).min(o.max_health).max(0.0);
        o.health = health;
        o.alive = true;
        o.casualty_told = false;
        // From the 360 code (0x8222C9B8, which the native calls): every
        // node's health back to its most.
        if let Some(t) = w.node_tables.get_mut(&guid) {
            t.restore();
        }
        w.commands.push(Command::Revive { guid, health });
        values([Value::Boolean(true)])
    })?;
    // Object.ApplyImpulse(object, x, y, z, local) (0x82331638): a push on
    // its physics body; with `local` true the push is in the object's own
    // space, which the game turns by its transform. True, or nil for no
    // body.
    add(&object, "ApplyImpulse", |w, _, a| {
        let Some(guid) = id(a.first()) else {
            return values([Value::Nil]);
        };
        let Some((impulse, next)) = place_arg(w, a, 1) else {
            return values([Value::Nil]);
        };
        let local = matches!(a.get(next), Some(Value::Boolean(true)));
        if !w.objects.contains_key(&guid) {
            return values([Value::Nil]);
        }
        w.commands.push(Command::Impulse {
            guid,
            impulse,
            local,
        });
        values([Value::Boolean(true)])
    })?;
    // Object.ApplyPointImpulse(object, ix, iy, iz, px, py, pz, local)
    // (0x82331748): a push at a point on its physics body, three numbers
    // each (0x82308620); with `local` true both are in the object's own
    // space (the push turned, 0x82855A48, the point placed, 0x828561A8,
    // by its transform, 0x823F8370). It goes to the body's vtable +0x14
    // and the native answers true. Nil here for an object it does not
    // know (the 360 raises an argument error, 0x82206F20).
    add(&object, "ApplyPointImpulse", |w, _, a| {
        let Some(guid) = id(a.first()) else {
            return values([Value::Nil]);
        };
        let three = |i: usize| Some([num(a.get(i))?, num(a.get(i + 1))?, num(a.get(i + 2))?]);
        let (Some(impulse), Some(point)) = (three(1), three(4)) else {
            return values([Value::Nil]);
        };
        let local = matches!(a.get(7), Some(Value::Boolean(true)));
        if !w.objects.contains_key(&guid) {
            return values([Value::Nil]);
        }
        w.commands.push(Command::PointImpulse {
            guid,
            impulse,
            point,
            local,
        });
        values([Value::Boolean(true)])
    })?;
    // Object.GetMass(object) (0x82330A90): its physics' mass, kg (vtable
    // +0x60: a vehicle's bodies' masses together, 0 while one of them
    // does not move), as the game last said ([`ScriptWorld::masses`]).
    // Nil here for an object whose mass the game has not said (the 360
    // raises an argument error for one with no physics).
    add(&object, "GetMass", |w, _, a| {
        let mass = id(a.first()).and_then(|g| w.masses.get(&g));
        values([mass.map_or(Value::Nil, |m| Value::Number(f64::from(*m)))])
    })?;

    let player = lib("Player")?;
    // Player.GetPlayer(number) (0x8233e2c0): the player in that slot, nil
    // for an empty one. One player here, in slot 0, guid 1.
    add(&player, "GetPlayer", |_, _, a| {
        let Some(n) = num(a.first()) else {
            return values([Value::Nil]);
        };
        values([guid_value((n == 0.0).then_some(1))])
    })?;
    // Player.IsRemote(number) (0x8233e610): whether that player plays on
    // another machine; never alone.
    add(&player, "IsRemote", |_, _, a| {
        if num(a.first()).is_none() {
            return values([Value::Nil]);
        }
        values([Value::Boolean(false)])
    })?;
    // Player.SetScopeEnabled(player, on) (0x82340030): a count of reasons
    // the scope is off, one more for each false, one fewer (not below 0)
    // for each true; she may use it at 0. True, nil for bad arguments.
    add(&player, "SetScopeEnabled", |w, _, a| {
        let (Some(_), Some(Value::Boolean(on))) = (id(a.first()), a.get(1)) else {
            return values([Value::Nil]);
        };
        let was = w.scope_off == 0;
        w.scope_off = if *on {
            w.scope_off.saturating_sub(1)
        } else {
            w.scope_off + 1
        };
        if was != (w.scope_off == 0) {
            w.commands.push(Command::ScopeEnabled(w.scope_off == 0));
        }
        values([Value::Boolean(true)])
    })?;

    let human = lib("Human")?;
    // Human.SetFireLock(person, on) (0x82325498): whether the person may
    // not fire; true, nil for bad arguments.
    add(&human, "SetFireLock", |w, _, a| {
        let (Some(guid), Some(Value::Boolean(on))) = (id(a.first()), a.get(1)) else {
            return values([Value::Nil]);
        };
        w.commands.push(Command::FireLock { guid, on: *on });
        values([Value::Boolean(true)])
    })?;

    let sound = lib("Sound")?;
    // Sound.SetMasterVolume(volume, seconds) (0x82343fb8): both numbers
    // needed (nil else); answers nothing.
    add(&sound, "SetMasterVolume", |w, _, a| {
        let (Some(volume), Some(seconds)) = (num(a.first()), num(a.get(1))) else {
            return values([Value::Nil]);
        };
        w.commands.push(Command::MasterVolume { volume, seconds });
        values([])
    })?;

    let camera = lib("Camera")?;
    // Camera.SetYaw(camera, degrees) (0x82316ba8): the camera turned
    // (degrees, as every angle the scripts pass); true when there is such
    // a camera (here: a known holder), nil for bad arguments.
    add(&camera, "SetYaw", |w, _, a| {
        let (Some(holder), Some(degrees)) = (id(a.first()), num(a.get(1))) else {
            return values([Value::Nil]);
        };
        let known = w.objects.contains_key(&holder);
        if known {
            w.commands.push(Command::CameraYaw(degrees.to_radians()));
        }
        values([Value::Boolean(known)])
    })?;

    let state = lib("ObjectState")?;
    // ObjectState.StartEmitter / StopEmitter(object, state, emitter)
    // (0x823341f0, 0x82334298): the two names as hashes, light userdata
    // as `String.GetHash` and `Sys.StringToGuid` give them (0x823089b8
    // reads both); nothing back, nil for bad arguments.
    fn emitter(w: &mut ScriptWorld, a: &[Value], on: bool) -> mlua::Result<MultiValue> {
        let hash = |v: Option<&Value>| match v {
            Some(Value::String(s)) => Some(m2_assets::name_hash(&s.to_string_lossy())),
            Some(Value::Integer(i)) => Some(*i as u32),
            v => id(v),
        };
        let (Some(guid), Some(hardpoint), Some(effect)) =
            (id(a.first()), hash(a.get(1)), hash(a.get(2)))
        else {
            return values([Value::Nil]);
        };
        w.commands.push(Command::Emitter {
            guid,
            hardpoint,
            effect,
            on,
        });
        values([])
    }
    add(&state, "StartEmitter", |w, _, a| emitter(w, a, true))?;
    add(&state, "StopEmitter", |w, _, a| emitter(w, a, false))?;
    Ok(())
}

fn guid_value(g: Option<u32>) -> Value {
    g.map_or(Value::Nil, crate::events::guid_value)
}

fn values<I: IntoIterator<Item = Value>>(v: I) -> mlua::Result<MultiValue> {
    Ok(MultiValue::from_iter(v))
}

/// The save slot of the scripts' autosaves ([`Command::Save`]).
pub const AUTOSAVE: &str = "autosave";

/// The save slot the scripts take at a contract's start and the fail
/// fanfare's Retry loads (`Pg.SaveGame("retry")`, `Pg.LoadGame("retry")`;
/// from the 360 code, the string at 0x820D3A34 both compare against).
pub const RETRY: &str = "retry";

/// The table of the game's own functions that hear the scripts' free
/// support items (`AddFreebie`, `RemoveFreebie`).
/// The global holding the port's own object-name lookup: `name =
/// __m2_object_name(guid)`, the text `Object.GetName` gave before it
/// answered the 360's hash.
pub const OBJECT_NAME: &str = "__m2_object_name";

pub const SUPPORT_EARS: &str = "__m2_support";

/// The global that tells the save's writer ([`crate::savedata`]) which
/// guids are templates it writes by name
/// ([`ScriptWorld::saved_templates`]).
pub const SAVED_TEMPLATES: &str = "__m2_saved_templates";

/// Installs the libraries over `world`. Functions not written here stay
/// missing (or stubs, with `ScriptHost::stub_missing_globals`).
/// The engine's libraries (the rest of the globals scripts use are their
/// own modules); see `ScriptHost::complete_libraries`.
pub const LIBRARIES: [&str; 29] = [
    "Ai",
    "Airstrike",
    "Camera",
    "Controller",
    "Debug",
    "Event",
    "Graphics",
    "Gui",
    "Hud",
    "Human",
    "Junk",
    "Marker",
    "Math",
    "Munitions",
    "Net",
    "Object",
    "ObjectFilter",
    "ObjectState",
    "Pda",
    "Pg",
    "Player",
    "Report",
    "Sound",
    "String",
    "Sys",
    "Table",
    "Vehicle",
    "VO",
    "Weapon",
];

pub fn install(lua: &Lua, world: &Shared) -> mlua::Result<()> {
    let globals = lua.globals();
    let lib = |name: &str| -> mlua::Result<Table> {
        match globals.raw_get::<Value>(name)? {
            Value::Table(t) if t.metatable().is_none() => Ok(t),
            _ => {
                let t = lua.create_table()?;
                globals.raw_set(name, &t)?;
                Ok(t)
            }
        }
    };
    // Each function gets the shared world and its arguments as a slice.
    let add = |table: &Table,
               name: &str,
               f: fn(&mut ScriptWorld, &Lua, &[Value]) -> mlua::Result<MultiValue>|
     -> mlua::Result<()> {
        let w = Rc::clone(world);
        table.set(
            name,
            safe_function(lua, move |lua, args| {
                let args: Vec<Value> = args.into_iter().collect();
                f(&mut w.borrow_mut(), lua, &args)
            })?,
        )
    };

    crate::airstrike::install(&lib("Airstrike")?, &add)?;
    crate::ported_player::install(&lib, &add)?;
    crate::ported_sp::install(&lib, &add)?;
    crate::shop::install(lua, &lib("Hud")?)?;
    crate::ported::install(&lib, &add)?;
    crate::pda_map::install(&lib, &add)?;
    crate::ported_sys::install(&lib, &add)?;
    crate::cash::install(&lib, &add)?;
    crate::node_damage::install(&lib, &add)?;

    // A string's hash, as the scripts key tables by name (their recruits'
    // states). The archive's name hash: the scripts only compare hashes
    // with each other, so any one hash they all share serves.
    // The engine's hash, as light userdata (`crate::script_hash`).
    add(&lib("String")?, "GetHash", |_, _, a| {
        Ok(crate::script_hash::get_hash_native(a))
    })?;
    add(&lib("ObjectState")?, "GetStringHash", |_, _, a| {
        Ok(crate::script_hash::get_hash_native(a))
    })?;

    let debug = lib("Debug")?;
    add(&debug, "Printf", |w, _, a| {
        let text: Vec<String> = a
            .iter()
            .map(|v| match v {
                Value::String(s) => s.to_string_lossy(),
                other => format!("{other:?}"),
            })
            .collect();
        w.printed.push(text.concat());
        values([])
    })?;

    add(&debug, "GetCallstack", |_, lua, _| {
        values([Value::String(lua.create_string("")?)])
    })?;

    let junk = lib("Junk")?;
    add(&junk, "FormatTime", |_, lua, a| {
        crate::script_junk::format_time_native(lua, a)
    })?;
    add(&junk, "IsInstallable", |_, _, _| {
        Ok(crate::script_junk::is_installable())
    })?;

    let pg = lib("Pg")?;
    // The helicopter wave spawner ([`crate::heliwaves`]): both natives
    // return nothing (from the 360 code, 0x8233b6c0 and 0x8233b990).
    add(&pg, "StartHeliWaveSpawner", |w, _, a| {
        if let Some(Value::Table(t)) = a.first() {
            let waves = heli_waves(t)?;
            w.heli_waves.start(waves);
        }
        values([])
    })?;
    add(&pg, "StopHeliWaveSpawner", |w, _, _| {
        w.heli_waves.stop();
        values([])
    })?;
    // Faction skirmishes ([`crate::skirmish`]; natives 0x8233A9B8,
    // 0x8233AF50 and 0x8233B128). All three return nothing.
    add(&pg, "SetSkirmishTable", |w, _, a| {
        if let Some(Value::Table(t)) = a.first()
            && let Some(faction) = id(Some(&t.raw_get::<Value>("Faction")?))
            && let Some(kind) = num(Some(&t.raw_get::<Value>("Type")?))
            && let Value::Table(list) = t.raw_get::<Value>("list")?
        {
            let n = list.raw_len();
            let mut pairs = Vec::new();
            for k in (1..=n).step_by(2) {
                let template = id(Some(&list.raw_get::<Value>(k)?));
                let weight = num(Some(&list.raw_get::<Value>(k + 1)?)).unwrap_or(0.0);
                if let Some(t) = template.filter(|t| w.objects.contains_key(t)) {
                    pairs.push((t, weight as u32));
                }
            }
            if kind >= 0.0 {
                w.skirmishes.set_table(faction, kind as usize, &pairs);
            }
        }
        values([])
    })?;
    add(&pg, "AddSkirmishTemplate", |w, _, a| {
        if let Some(Value::Table(t)) = a.first() {
            let name = match t.raw_get::<Value>("name")? {
                Value::String(s) => Some(m2_assets::name_hash(&s.to_string_lossy())),
                v => id(Some(&v)),
            };
            if let (Some(name), Value::Table(setup), Some(faction)) = (
                name,
                t.raw_get::<Value>("setup")?,
                id(Some(&t.raw_get::<Value>("Faction")?)),
            ) {
                let mut rows = Vec::new();
                for k in 1..=setup.raw_len() {
                    let Value::Table(r) = setup.raw_get::<Value>(k)? else {
                        continue;
                    };
                    let Value::Table(places) = r.raw_get::<Value>(1)? else {
                        continue;
                    };
                    let places = (1..=places.raw_len().min(crate::skirmish::MAX_PLACES))
                        .filter_map(|i| num(Some(&places.raw_get::<Value>(i).ok()?)))
                        .map(|v| v as i32)
                        .collect();
                    let float = |i| num(Some(&r.raw_get::<Value>(i).ok()?));
                    rows.push(crate::skirmish::Row {
                        places,
                        floats: [float(2).unwrap_or(0.0), float(3).unwrap_or(0.0)],
                    });
                }
                w.skirmishes.add_formation(crate::skirmish::Formation {
                    name,
                    faction,
                    rows,
                });
            }
        }
        values([])
    })?;
    add(&pg, "SetGlobalSkirmishState", |w, _, a| {
        let on = match a.first() {
            Some(Value::Boolean(b)) => *b,
            v => num(v).is_some_and(|n| n != 0.0),
        };
        let mut s = std::mem::take(&mut w.skirmishes);
        s.set_on(on, &*w);
        w.skirmishes = s;
        values([])
    })?;
    // The pursuit ([`Pursuit`]).
    add(&pg, "SetPursuitLevelTimes", |w, _, a| {
        if let (Some(low), Some(high)) = (num(a.first()), num(a.get(1))) {
            w.pursuit.times = Some((low, high));
            // The engine's level times, the lower first (0x8233A078).
            let (a, b) = (low as i32, high as i32);
            w.pursuit.clock.times = (a.min(b), a.max(b));
        }
        values([])
    })?;
    // The engine's pursuit as 0x82339808 gives it.
    add(&pg, "GetPursuitState", |w, lua, _| {
        let c = &w.pursuit.clock;
        let t = lua.create_table()?;
        t.set("Active", c.active)?;
        t.set("Locked", c.locked)?;
        t.set("Level", c.shown_level())?;
        t.set("SecondsLeftInLevel", c.seconds)?;
        t.set("SecondsLeft", c.seconds)?;
        if let Some(f) = c.faction.filter(|_| c.active) {
            t.set("Faction", guid_value(Some(f)))?;
        }
        values([Value::Table(t)])
    })?;
    // (faction, level, _) for a while; (faction, level) locked.
    //
    // The answer, from the 360 code (0x823392b8 -> 0x82238398 and
    // 0x823390c8): whether a pursuit started (SetPursuit: not with one
    // locked, nor over one under way without force, nor below level 1;
    // LockPursuit: a level of 1 or more); nil for bad arguments.
    fn pursue(w: &mut ScriptWorld, a: &[Value], locked: bool) -> Option<bool> {
        let f = id(a.first())?;
        let asked = num(a.get(1)).map_or(1, |l| l as i64);
        let level = asked.clamp(1, 3);
        let name = w
            .templates
            .iter()
            .find(|(_, g)| **g == f)
            .map(|(n, _)| n.clone())?;
        w.pursuit.level = level;
        w.pursuit.faction = Some(f);
        let started = if locked {
            w.pursuit.clock.lock(f, level as i32);
            true
        } else {
            let force = matches!(a.get(2), Some(Value::Boolean(true)));
            w.pursuit.clock.set(f, level as i32, force)
        };
        // One the engine turned down (one locked, or one under way
        // without force) changes nothing; one started lasts its clock's
        // seconds, a locked one until cleared.
        if started {
            let seconds = if locked { None } else { w.pursuit.seconds() };
            w.commands.push(Command::Pursuit {
                faction: name,
                seconds,
            });
        }
        Some(started && asked >= 1)
    }
    add(&pg, "SetPursuit", |w, _, a| {
        values([pursue(w, a, false).map_or(Value::Nil, Value::Boolean)])
    })?;
    add(&pg, "LockPursuit", |w, _, a| {
        values([pursue(w, a, true).map_or(Value::Nil, Value::Boolean)])
    })?;
    // (faction, seconds, levels): -1 s until cleared.
    add(&pg, "SetCustomPursuit", |w, _, a| {
        let forever = num(a.get(1)).is_none_or(|s| s < 0.0);
        let Some(f) = id(a.first()) else {
            return values([]);
        };
        let Some(name) = w
            .templates
            .iter()
            .find(|(_, g)| **g == f)
            .map(|(n, _)| n.clone())
        else {
            return values([]);
        };
        // Any custom pursuit under way ends first; a table that lists
        // nothing to send starts none (0x8233A858, 0x8223A4F8).
        if w.pursuit.clock.custom {
            w.pursuit.level = 0;
            w.pursuit.faction = None;
            w.pursuit.clock.clear_custom();
            w.commands.push(Command::PursuitClear);
        }
        w.pursuit.custom = None;
        let custom = match a.get(2) {
            Some(Value::Table(t)) => CustomPursuit::read(t),
            _ => None,
        };
        let Some(custom) = custom else {
            return values([]);
        };
        w.pursuit.custom = Some(custom);
        w.pursuit.custom_serial = w.pursuit.custom_serial.wrapping_add(1);
        w.pursuit.level = w.pursuit.level.max(1);
        w.pursuit.faction = Some(f);
        let seconds = (!forever).then(|| num(a.get(1)).unwrap_or(0.0));
        // The engine's clock: the middle level, its seconds or 100 s
        // locked (0x8223A4F8).
        w.pursuit
            .clock
            .start_custom(Some(f), seconds.map(|s| s as i32));
        w.commands.push(Command::Pursuit {
            faction: name,
            seconds,
        });
        values([])
    })?;
    // (end): true ends the pursuit (0x82237F70), false only unlocks it
    // (0x82339230).
    add(&pg, "ClearPursuitLock", |w, _, a| {
        if matches!(a.first(), Some(Value::Boolean(false))) {
            w.pursuit.clock.locked = false;
            pursuit_follows(w);
            return values([]);
        }
        w.pursuit.level = 0;
        w.pursuit.faction = None;
        w.pursuit.clock.end();
        w.commands.push(Command::PursuitClear);
        values([])
    })?;
    // A custom pursuit under way ends; any other runs on (0x8223A838).
    add(&pg, "ClearCustomPursuit", |w, _, _| {
        if w.pursuit.clock.custom || !w.pursuit.clock.active {
            w.pursuit.level = 0;
            w.pursuit.faction = None;
            w.pursuit.clock.clear_custom();
            w.commands.push(Command::PursuitClear);
        }
        // The lists are emptied whatever was under way (0x8223A838).
        w.pursuit.custom = None;
        values([])
    })?;
    // (amount, start, faction): `amount` levels up or down
    // (`Pg.AdjustPursuitLevel` 0x82339498): nothing while the pursuit is
    // locked, nor for another faction than the one under way (false);
    // with none under way and `start`, one at level `amount`, forced
    // (but never for the first faction, the Allies: the 360 tests the
    // faction's index for 0). Answers true, false, or nothing for bad
    // arguments or an amount of 0.
    add(&pg, "AdjustPursuitLevel", |w, _, a| {
        values(adjust_pursuit(w, a, None, |c, n| {
            if n > 0 {
                (0..n).for_each(|_| c.level_up());
            } else {
                for _ in n..0 {
                    if !c.active {
                        break;
                    }
                    c.level_down();
                }
            }
        }))
    })?;
    // (seconds, start, faction): as `AdjustPursuitLevel`, the seconds
    // added or taken (`Pg.AdjustPursuitTimer` 0x82339668); with none
    // under way and `start`, one at level 1.
    add(&pg, "AdjustPursuitTimer", |w, _, a| {
        values(adjust_pursuit(w, a, Some(1), |c, n| {
            if n > 0 {
                c.add_seconds(n)
            } else {
                c.take_seconds(-n)
            }
        }))
    })?;
    add(&pg, "SetMaxPursuitLevel", |w, _, a| {
        if let Some(n) = num(a.first()) {
            w.pursuit.clock.set_max_level(n as i32);
            pursuit_follows(w);
        }
        values([])
    })?;
    add(&pg, "SetMaxPursuitTime", |w, _, a| {
        if let Some(n) = num(a.first()) {
            w.pursuit.clock.set_max_seconds(n as i32);
            pursuit_follows(w);
        }
        values([])
    })?;
    add(&pg, "RestrictAllPursuit", |w, _, a| {
        if let Some(Value::Boolean(b)) = a.first() {
            w.pursuit.restrict.all = *b;
        }
        values([])
    })?;
    // (faction, mode): 1 held, 0 free, -1 all others held.
    add(&pg, "RestrictPursuitFaction", |w, _, a| {
        let i = id(a.first())
            .and_then(|f| w.template_name(f))
            .and_then(pursuit_faction);
        if let (Some(i), Some(mode)) = (i, num(a.get(1))) {
            w.pursuit.restrict.faction(i, mode as i64);
        }
        values([])
    })?;
    // (kind, mode): the kind by name (`"Tank"`).
    add(&pg, "RestrictPursuitType", |w, _, a| {
        let i = match a.first() {
            Some(Value::String(s)) => s.to_str().ok().and_then(|s| pursuit_kind(&s)),
            _ => None,
        };
        if let (Some(i), Some(mode)) = (i, num(a.get(1))) {
            w.pursuit.restrict.kind(i, mode as i64);
        }
        values([])
    })?;
    // (all, factions, kinds): which groups to clear.
    add(&pg, "ClearPursuitRestrictions", |w, _, a| {
        let flag = |i: usize| matches!(a.get(i), Some(Value::Boolean(true)));
        w.pursuit.restrict.clear(flag(0), flag(1), flag(2));
        values([])
    })?;
    // The game follows the engine's clock after a native changed it: the
    // pursuit under way for its seconds left (none while locked), or none.
    fn pursuit_follows(w: &mut ScriptWorld) {
        let c = w.pursuit.clock;
        let name = c
            .faction
            .filter(|_| c.active)
            .and_then(|g| w.template_name(g).map(str::to_owned));
        match name {
            Some(faction) => {
                w.pursuit.level = c.shown_level();
                w.pursuit.faction = c.faction;
                let seconds = w.pursuit.seconds();
                w.commands.push(Command::Pursuit { faction, seconds });
            }
            None => {
                w.pursuit.level = 0;
                w.pursuit.faction = None;
                w.commands.push(Command::PursuitClear);
            }
        }
    }
    // The adjust natives' shared part (0x82339498, 0x82339668): `adjust`
    // runs on the clock with the amount when the pursuit is under way.
    // With none under way and `start`, one starts at `level` (none: the
    // amount).
    fn adjust_pursuit(
        w: &mut ScriptWorld,
        a: &[Value],
        level: Option<i32>,
        adjust: impl FnOnce(&mut PursuitClock, i32),
    ) -> Vec<Value> {
        let (Some(n), Some(Value::Boolean(start))) = (num(a.first()), a.get(1)) else {
            return Vec::new();
        };
        let n = n as i32;
        let faction = id(a.get(2));
        let index = match faction {
            Some(f) => match w.template_name(f).and_then(pursuit_faction) {
                Some(i) => Some(i),
                None => return Vec::new(),
            },
            None => None,
        };
        let c = &mut w.pursuit.clock;
        let others = c.active
            && index.is_some()
            && faction.and_then(|f| c.faction.map(|g| g != f)) == Some(true);
        if c.locked || others {
            return vec![Value::Boolean(false)];
        }
        if n == 0 {
            return Vec::new();
        }
        if c.active {
            adjust(c, n);
        } else if n > 0
            && *start
            && let (Some(f), Some(i)) = (faction, index)
            && i != 0
        {
            c.set(f, level.unwrap_or(n), true);
        }
        pursuit_follows(w);
        vec![Value::Boolean(true)]
    }
    // (faction, seconds, force): the engine's pursuit restarted with that
    // many seconds left (0x823393B0 -> 0x82238570), at the level they
    // make: the faction manager's `IncrementPursuit` gives 5, level 0.
    add(&pg, "SetPursuitSeconds", |w, _, a| {
        // The answer (0x82238570): whether it started; nil for bad
        // arguments.
        let (Some(f), Some(s)) = (id(a.first()), num(a.get(1))) else {
            return values([Value::Nil]);
        };
        let force = matches!(a.get(2), Some(Value::Boolean(true)));
        let started = w.pursuit.clock.set_seconds(f, s as i32, force);
        values([Value::Boolean(started)])
    })?;
    // The objects of a kind within a radius of a point (x, y, z, radius),
    // as a list: what the strikes hit (the bunker buster's buildings, the
    // tank buster's tanks, the air patrol's aircraft). Which labels make
    // each kind is inferred from the templates' labels ("Vehicle",
    // "helicopter"...), not read from the engine.
    add(&pg, "FastCollectBuildings", |w, lua, a| {
        collect(w, lua, a, &["Building", "Structure"], &[], false)
    })?;
    // Pg.GetAwakeObjects(x, y, z, radius, filter): the awake objects
    // within the radius of the point, as a list (the gunship looks for
    // what is in play within 100 m of where it aims). From the 360 code
    // (823356B0): every awake object when the radius is left out or not
    // above 0; the distance is in all three axes. Its last argument, an
    // object filter to pass as well, isn't applied here: the scripts'
    // one call gives none.
    add(&pg, "GetAwakeObjects", |w, lua, a| {
        let at = match (num(a.first()), num(a.get(1)), num(a.get(2))) {
            (Some(x), Some(y), Some(z)) => Some([x, y, z]),
            _ => None,
        };
        let radius = num(a.get(if at.is_some() { 3 } else { 0 })).unwrap_or(-1.0);
        let at = at.unwrap_or([0.0; 3]);
        let mut found: Vec<u32> = w
            .objects
            .iter()
            .filter(|&(&g, o)| {
                let off = [
                    at[0] - o.position[0],
                    at[1] - o.position[1],
                    at[2] - o.position[2],
                ];
                w.is_awake(g)
                    && (radius <= 0.0
                        || off[0] * off[0] + off[2] * off[2] + off[1] * off[1] <= radius * radius)
            })
            .map(|(&g, _)| g)
            .collect();
        found.sort_unstable();
        let list = lua.create_table()?;
        for (i, g) in found.into_iter().enumerate() {
            list.raw_set(i + 1, guid_value(Some(g)))?;
        }
        values([Value::Table(list)])
    })?;
    // Pg.GetTetherDiameterStart(): how far apart the two players may be
    // before the tether starts to pull, metres. From the 360 code
    // (823385A8 reads it; 82446B68, the only code that sets it, makes it
    // 400).
    add(&pg, "GetTetherDiameterStart", |_, _, _| {
        values([Value::Number(TETHER_DIAMETER_START)])
    })?;
    // Pg.FastCollectHumans(x, y, z, radius, filter): the living people
    // there. From the 360 code: it (0x82335210) walks the list of people's
    // physics bodies in the world, and a ragdoll's start (0x82427828)
    // takes the person's body out of the world (0x821819E8), so the dead
    // aren't in it. An outpost counts on that: it sends for whoever this
    // gives, waits 20 s for them and never asks whether they live
    // (AllCon053). Not followed here: one knocked down alive is out of it
    // too until they are up.
    add(&pg, "FastCollectHumans", |w, lua, a| {
        collect(w, lua, a, &["Human", "Soldier", "Civilian"], &[], true)
    })?;
    // Pg.GetObjectsInArea(x, y, z, radius, name): the objects of that
    // name (a template's label: PirCon002's `"RumJug"`s on its truck's
    // bed, OilCon020's `"OilCon020gun"`s on its pickup's, counted with
    // `table.getn`) whose collision's box meets the box reaching `radius`
    // each way from the point. From the 360 code: the binding (0x82335908)
    // asks the physics broadphase (0x82153D28, through its query at
    // vtable 0x40) for the bodies whose boxes overlap that axis-aligned
    // cube, not a sphere; OilCon020 counts its 20 guns with a radius of 1
    // round `HP_Truckbed`, which a sphere round their origins misses
    // (one of the 20, as they were put down on the bed). Those without a
    // box of their own ([`ScriptWorld::bounds`]) meet it by their place.
    add(&pg, "GetObjectsInArea", |w, lua, a| {
        let list = lua.create_table()?;
        let (Some(x), Some(y), Some(z), Some(r), Some(Value::String(name))) = (
            num(a.first()),
            num(a.get(1)),
            num(a.get(2)),
            num(a.get(3)),
            a.get(4),
        ) else {
            return values([Value::Table(list)]);
        };
        let name = name.to_string_lossy();
        let label = [
            m2_assets::name_hash(&name),
            m2_assets::name_hash(&name.to_ascii_lowercase()),
        ];
        // By its label, or by its name (a layer's `RumJug 03`, or the
        // template name a spawned one carries).
        let mut found: Vec<u32> = w
            .objects
            .iter()
            .filter(|(_, o)| !o.hidden && o.alive)
            .filter(|(_, o)| {
                o.all_labels().iter().any(|l| label.contains(l))
                    || m2_engine::world::member_stem(&o.name).eq_ignore_ascii_case(&name)
            })
            .filter_map(|(&g, _)| {
                let (lo, hi) = match w.bounds.get(&g) {
                    Some(&b) => b,
                    None => {
                        let p = w.place_of(g)?;
                        (p, p)
                    }
                };
                let c = [x, y, z];
                (0..3)
                    .all(|k| lo[k] <= c[k] + r && hi[k] >= c[k] - r)
                    .then_some(g)
            })
            .collect();
        found.sort_unstable();
        for g in found {
            list.raw_push(guid_value(Some(g)))?;
        }
        values([Value::Table(list)])
    })?;
    add(&pg, "FastCollectTanks", |w, lua, a| {
        collect(w, lua, a, &["Tank"], &[], false)
    })?;
    add(&pg, "FastCollectHelicopters", |w, lua, a| {
        collect(w, lua, a, &["helicopter"], &[], false)
    })?;
    add(&pg, "FastCollectFlying", |w, lua, a| {
        collect(w, lua, a, &["helicopter", "Plane", "Aircraft"], &[], false)
    })?;
    add(&pg, "FastCollectGroundVehicles", |w, lua, a| {
        collect(
            w,
            lua,
            a,
            &["Vehicle"],
            &["helicopter", "Plane", "Aircraft"],
            false,
        )
    })?;
    // A region's outline in the world: the corners' x and z as two lists
    // (the PDA map and radar draw the play area with them).
    add(&pg, "GetLineRegionPoints", |w, lua, a| {
        let guid = match a.first() {
            Some(Value::String(s)) => w.by_name(&s.to_string_lossy()),
            v => id(v),
        };
        let (xs, zs) = (lua.create_table()?, lua.create_table()?);
        if let Some(g) = guid
            && let (Some(r), Some(o)) = (w.regions.get(&g), w.objects.get(&g))
        {
            // Out of the region's own space, as `Region::contains` goes in.
            let (s, c) = (-o.yaw).sin_cos();
            for (i, [px, pz]) in r.corners.iter().enumerate() {
                xs.raw_set(i + 1, o.position[0] + px * c - pz * s)?;
                zs.raw_set(i + 1, o.position[2] + px * s + pz * c)?;
            }
        }
        values([Value::Table(xs), Value::Table(zs)])
    })?;
    // Pg.GetDistantSpawnPointOnPath(path, from, other, distance): see
    // [`crate::spawn_point`]. Gives true, x, y, z and a heading in
    // degrees, or false alone.
    add(&pg, "GetDistantSpawnPointOnPath", |w, _, a| {
        let (Some(path), Some(from)) = (id(a.first()), id(a.get(1))) else {
            return values([]);
        };
        // The third is the other object (0 for none); all four are
        // needed.
        let Some(distance) = num(a.get(3)) else {
            return values([]);
        };
        let point = w
            .paths
            .get(&path)
            .zip(w.place_of(from))
            .and_then(|(points, from)| crate::spawn_point::distant(points, from, distance));
        match point {
            Some(p) if p.found => values([
                Value::Boolean(true),
                Value::Number(f64::from(p.at[0])),
                Value::Number(f64::from(p.at[1])),
                Value::Number(f64::from(p.at[2])),
                Value::Number(f64::from(p.heading())),
            ]),
            _ => values([Value::Boolean(false)]),
        }
    })?;
    add(&pg, "GetGuidByName", |w, _, a| {
        let g = match a.first() {
            Some(Value::String(s)) => {
                let name = s.to_string_lossy();
                w.by_name(&name)
                    .or_else(|| w.entity_names.get(&name.to_ascii_lowercase()).copied())
                    .or_else(|| w.is_template(&name).then(|| w.template(&name)))
            }
            _ => None,
        };
        values([guid_value(g)])
    })?;
    // Scripts also call it bare. From the 360 code: the `Pg` library's line
    // of Lua (0x820D7358) makes the global once its functions are in.
    // `GetAllGuidsByName` gets one too there; we have no such native, and no
    // script calls it.
    globals.raw_set("GetGuidByName", pg.get::<Function>("GetGuidByName")?)?;
    // A copy of a template (a name or guid) in front of a character, as
    // supply drops make their cargo: template, distance, height, then
    // flags. From the 360 code (0x82336e58): distance 10 and height 1 when
    // left out (0x820baeec, 0x820baee8), the height over the ground there.
    // INVENTED: the ground is taken at her height, and the flags, the
    // player and the lift clear of what stands there aren't used.
    add(&pg, "SpawnFromCamera", |w, _, a| {
        let what = match a.first() {
            Some(Value::String(s)) => s.to_string_lossy(),
            v => match id(v).and_then(|g| w.objects.get(&g)) {
                Some(o) => o.name.clone(),
                None => return values([Value::Nil]),
            },
        };
        let Some(at) = w.ahead_of_camera(
            num(a.get(1)).unwrap_or(10.0),
            num(a.get(2)).unwrap_or(1.0),
            0.0,
        ) else {
            return values([Value::Nil]);
        };
        let yaw = w.camera_yaw().unwrap_or(0.0);
        values([crate::events::guid_value(w.spawn(what, at, yaw))])
    })?;
    // Pg.FindPointFromCamera(distance, height, radius, player, degrees):
    // the point `distance` ahead of the player's camera, flat, turned by
    // `degrees`, `height` over the ground there. From the 360 code
    // (0x823374c0): distance 10 and height 1 when left out (0x820baeec,
    // 0x820baee8); the camera is the player's (the local one when left
    // out); the angle is degrees (x 0.01745, 0x820f8c74); the ground is
    // the terrain (0x82194e20) or the sea over it (0x821d15a0) and, for a
    // radius over 0, the point is lifted clear of what stands within it
    // (0x82336528). INVENTED: the ground is taken at her height, and the
    // radius isn't used.
    add(&pg, "FindPointFromCamera", |w, _, a| {
        let at = w.ahead_of_camera(
            num(a.first()).unwrap_or(10.0),
            num(a.get(1)).unwrap_or(1.0),
            num(a.get(4)).unwrap_or(0.0).to_radians(),
        );
        values(match at {
            Some(p) => p.map(|c| Value::Number(f64::from(c))).to_vec(),
            None => vec![Value::Nil],
        })
    })?;
    // Pg.EnableIntersection(on, object): see [`Command::Intersection`].
    // From the 360 code (82338740): both are needed, and it gives
    // nothing.
    add(&pg, "EnableIntersection", |w, _, a| {
        if let (Some(Value::Boolean(on)), Some(guid)) = (a.first(), id(a.get(1))) {
            w.commands.push(Command::Intersection { guid, on: *on });
        }
        values([])
    })?;
    add(&pg, "Spawn", |w, _, a| {
        let what = match a.first() {
            Some(Value::String(s)) => s.to_string_lossy(),
            // A guid names an object to copy (a delivery vehicle).
            Some(v) => match id(Some(v)).and_then(|g| w.objects.get(&g)) {
                Some(o) => o.name.clone(),
                None => return values([Value::Nil]),
            },
            None => return values([Value::Nil]),
        };
        // `MrxPlayer.CreatePlayerCharacter`'s spawn while she joins: the
        // game has made her already, so it is her that is answered, where
        // she stands (invented: on the 360 this spawn makes her).
        if let Some(her) = w.player.filter(|_| w.joining) {
            w.joining = false;
            w.joined_template = Some(what);
            return values([crate::events::guid_value(her)]);
        }
        let position = [
            num(a.get(1)).unwrap_or(0.0),
            num(a.get(2)).unwrap_or(0.0),
            num(a.get(3)).unwrap_or(0.0),
        ];
        // Degrees (the 360 multiplies by 0.0174533); scripts pass 0 or 90.
        let yaw = num(a.get(4)).unwrap_or(0.0).to_radians();
        values([crate::events::guid_value(w.spawn(what, position, yaw))])
    })?;

    crate::ported_physics::install(&lib, &add)?;
    let object = lib("Object")?;
    // Whether the player passes for her vehicle's faction (the faction
    // manager then takes the vehicle's faction for hers).
    add(&object, "IsDisguised", |w, _, a| {
        let her = id(a.first()).is_some_and(|g| Some(g) == w.player);
        values([Value::Boolean(her && w.is_disguised())])
    })?;
    add(&object, "GetPosition", |w, _, a| {
        match id(a.first()).and_then(|g| w.objects.get(&g)) {
            Some(o) => values(o.position.map(|c| Value::Number(f64::from(c)))),
            // From the 360 code (0x8232eb58): one nil.
            None => values([Value::Nil]),
        }
    })?;
    add(&object, "SetPosition", |w, _, a| {
        if let (Some(guid), Some(x), Some(y), Some(z)) =
            (id(a.first()), num(a.get(1)), num(a.get(2)), num(a.get(3)))
        {
            let position = [x, y, z];
            if let Some(o) = w.objects.get_mut(&guid) {
                *o.position = position;
                o.rotation = None;
            }
            w.commands.push(Command::Move { guid, position });
        }
        values([])
    })?;
    // Object.SetName(object, name): what it is called from now on, so
    // `Pg.GetGuidByName(name)` finds it. `MrxUtil.SpawnActor` names a
    // faction HQ's spawned interior `HqInterior` this way; the HQ then
    // finds it by that name to teleport her in and, leaving, to remove it
    // (from the scripts: MrxUtil's `SpawnActor`, MrxHq's `_LoadInterior`
    // and `Unload`).
    add(&object, "SetName", |w, _, a| {
        if let (Some(g), Some(Value::String(name))) = (id(a.first()), a.get(1))
            && let Some(o) = w.objects.get_mut(&g)
        {
            o.name = name.to_string_lossy();
            w.labels_changed();
            // From the 360 code (0x8232f000): true.
            return values([Value::Boolean(true)]);
        }
        values([Value::Nil])
    })?;
    // Angles cross the script boundary in degrees (from the 360 code:
    // `Object.GetYaw` 0x8232ebd8 multiplies by 57.29583, `Object.SetYaw`
    // 0x8232f8b0 and `Pg.Spawn` 0x82336b70 by 0.0174533, `Camera.GetYaw`
    // 0x82316ad8 by 57.29578). Here objects keep radians.
    add(&object, "GetYaw", |w, _, a| {
        let yaw = id(a.first()).and_then(|g| w.objects.get(&g)).map(|o| o.yaw);
        values([yaw.map_or(Value::Nil, |y| Value::Number(f64::from(y.to_degrees())))])
    })?;
    // (holder, object): whether `object` is still in `holder`'s hands. A
    // designator the game reports thrown has left them.
    add(&object, "IsAttached", |_, _, _| {
        values([Value::Boolean(false)])
    })?;
    // Object.SetTransformToObject(object, target[, hardpoint]): `object`
    // goes where `target` (a guid, or an object's name: the sickbay's
    // "Sickbay Hero Respawn 1") stands, turned as it is. From the scripts'
    // 4 call sites: the HQ's briefings put the player and the starter at
    // their `..._BriefingLoc` locators, the sickbay its hero at a respawn
    // point, the teleport helper its hero at an object's hardpoint (where
    // the game knows that hardpoint, else at the object itself).
    //
    // From the 360 code (0x8232F510): it finds the hardpoint
    // (`Hardpoint_Find` 0x8241E3D0), takes the world transform (0x823F8370)
    // and writes a transform to the object (0x823F8178). Inferred from
    // those calls, the name and the separate `SetPositionToObject`
    // (0x8232F390): one put on a hardpoint is turned as the hardpoint is,
    // not as the object that has it. Here by its heading alone; where the
    // game has not said it, the object's (a stand-in).
    add(&object, "SetTransformToObject", |w, _, a| {
        let target = match a.get(1) {
            Some(Value::String(s)) => w.by_name(&s.to_string_lossy()),
            v => id(v),
        };
        let (Some(guid), Some(t)) = (id(a.first()), target) else {
            return values([]);
        };
        let Some(to) = w.objects.get(&t).map(|o| (*o.position, o.yaw)) else {
            return values([]);
        };
        let hardpoint = match a.get(2) {
            Some(Value::String(s)) => {
                let name = m2_assets::name_hash(&s.to_string_lossy());
                w.hijack
                    .hardpoint(t, name)
                    .map(|at| (at, w.hijack.hardpoint_yaw(t, name).unwrap_or(to.1)))
            }
            _ => None,
        };
        let (position, yaw) = hardpoint.unwrap_or(to);
        if let Some(o) = w.objects.get_mut(&guid) {
            *o.position = position;
            o.rotation = None;
            o.yaw = yaw;
        }
        w.commands.push(Command::Move { guid, position });
        w.commands.push(Command::Turn { guid, yaw });
        // From the 360 code (0x8232f510): true; nil when there is nothing
        // to take the place from.
        values([Value::Boolean(true)])
    })?;
    // How far off an object goes to sleep (metres). The deliveries place
    // a helicopter's cargo by it, with 155 as their own fallback: that,
    // until the templates' hibernation data is read.
    //
    // From the 360 code (`Object.GetHibernationDistance`, 0x82330de0): an
    // object without hibernation data answers -1. Here every object in
    // play has some.
    add(&object, "GetHibernationDistance", |w, _, a| {
        let d = id(a.first())
            .and_then(|g| w.objects.get(&g))
            .map_or(-1.0, |o| f64::from(o.hibernation_distance()));
        values([Value::Number(d)])
    })?;
    // From the 360 code (`Object.SetHibernationDistance`, 0x82330ea0): the
    // distance is cut to whole metres and kept in 16 bits in the object's
    // hibernation data, which the engine then updates; the answer is
    // whether the object has such data (else nothing changes). PmcCon004
    // keeps its paradropped APCs awake out to 300 m this way, then waits
    // for them to wake (`Event.ObjectHibernation`).
    add(&object, "SetHibernationDistance", |w, _, a| {
        let set = match (id(a.first()), num(a.get(1))) {
            (Some(g), Some(d)) => match w.objects.get_mut(&g) {
                Some(o) => {
                    let metres = hibernation_metres(d);
                    *o.hibernation_distance = Some(metres);
                    w.set_distances.insert(g, metres);
                    true
                }
                None => false,
            },
            _ => false,
        };
        values([Value::Boolean(set)])
    })?;
    // Object.SetYaw(object, degrees): from the 360 code (0x8232f8b0) it
    // answers true, or nil for a bad argument or an object with no place.
    add(&object, "SetYaw", |w, _, a| {
        let (Some(guid), Some(degrees)) = (id(a.first()), num(a.get(1))) else {
            return values([Value::Nil]);
        };
        let yaw = degrees.to_radians();
        let Some(o) = w.objects.get_mut(&guid) else {
            return values([Value::Nil]);
        };
        o.yaw = yaw;
        w.commands.push(Command::Turn { guid, yaw });
        values([Value::Boolean(true)])
    })?;
    // (object, boundary): whether the object (a rider: its vehicle) is
    // inside the boundary, as the `Boundary` event judges it. From the 8
    // call sites: an object and a region's guid, read as a truth
    // (MecCon001 closes the garage once the truck is in
    // `mechanicHQ.rgn.inside`, else hands the park objective out again).
    add(&object, "InsideBoundary", |w, _, a| {
        let inside = match (id(a.first()), id(a.get(1))) {
            (Some(o), Some(b)) => w.inside(o, b).unwrap_or(false),
            _ => false,
        };
        values([Value::Boolean(inside)])
    })?;
    // From the 360 code (`Pg.IsPointInBoundary(x, y, z, boundary)`,
    // 0x82337828): a point, then the boundary object; the answer is
    // whether the boundary's shape holds the point (false when it has
    // none). The 360 tests only two kinds of shape there (kinds 2 and 4 of
    // the shape record); which of the regions read here those are isn't
    // established, so every region is tested (inferred). A bad argument
    // is the usual argument error (nil here). GurCon001 asks whether the
    // jammer is in `LR_TowerBase`.
    add(&pg, "IsPointInBoundary", |w, _, a| {
        let Some((p, next)) = place_arg(w, a, 0) else {
            return values([Value::Nil]);
        };
        let Some(boundary) = id(a.get(next)) else {
            return values([Value::Nil]);
        };
        let inside = match (w.regions.get(&boundary), w.objects.get(&boundary)) {
            (Some(region), Some(at)) => {
                region.contains([at.position[0], at.position[2]], at.yaw, p[0], p[2])
            }
            _ => false,
        };
        values([Value::Boolean(inside)])
    })?;
    // Object.IsValid(object): whether the call was handed an object at
    // all (ChiCon009 asks before it stops its ambulance's health bar).
    // From the 360 code (8232FF50): it does not look the object up.
    // Inferred: a null guid doesn't count.
    add(&object, "IsValid", |_, _, a| {
        values([Value::Boolean(id(a.first()).is_some_and(|g| g != 0))])
    })?;
    add(&object, "IsAlive", |w, _, a| {
        values([Value::Boolean(id(a.first()).is_some_and(|g| w.is_alive(g)))])
    })?;
    add(&object, "IsAwake", |w, _, a| {
        values([Value::Boolean(id(a.first()).is_some_and(|g| w.is_awake(g)))])
    })?;
    // Object.IsHibernated(object): not awake. From the 360 code
    // (82330BE8): the same test as `Object.IsAwake`'s (82330C90), turned
    // round; nothing for what isn't an object.
    add(&object, "IsHibernated", |w, _, a| match id(a.first()) {
        Some(g) if w.objects.contains_key(&g) => values([Value::Boolean(!w.is_awake(g))]),
        _ => values([]),
    })?;
    // Object.FadeOut(object, seconds, flag): the object fades from sight
    // over the seconds; gives true. From the 360 code (8232FDB0): the
    // object and the seconds are needed, the flag is false when left out.
    // The fade (0x821B8768, 0x821B8630) takes its alpha from 1 to 0 over
    // the seconds; with the flag the object then goes, as `Object.Remove`
    // has it go ([`ScriptWorld::tick_fades`]). OilCon001's executive
    // leaves this way.
    add(&object, "FadeOut", |w, _, a| {
        let (Some(guid), Some(seconds)) = (id(a.first()), num(a.get(1))) else {
            return values([]);
        };
        let remove = matches!(a.get(2), Some(Value::Boolean(true)));
        if seconds < 0.0 {
            // Done already (0x821B8768): gone at once with the flag.
            if remove {
                w.remove_object(guid);
            }
        } else {
            w.fades.insert(guid, (seconds, remove));
        }
        w.commands.push(Command::FadeOut {
            guid,
            seconds,
            flag: matches!(a.get(2), Some(Value::Boolean(true))),
        });
        values([Value::Boolean(true)])
    })?;
    // Object.GetVelocity(object): how fast it moves, one number (m/s),
    // not a vector. From the 360 code (8232ED50): the length of a moving
    // body's velocity, else the speed kept for it; nothing for what isn't
    // an object.
    add(&object, "GetVelocity", |w, _, a| match id(a.first()) {
        Some(g) if w.objects.contains_key(&g) => {
            let speed = w.speeds.get(&g).copied().unwrap_or(0.0);
            values([Value::Number(f64::from(speed))])
        }
        _ => values([]),
    })?;
    // Object.IsVisible(object): whether it is awake and on the player's
    // screen. From the 360 code (82331C10): false for one asleep, out of
    // view or not in play; nothing when the call names no object.
    add(&object, "IsVisible", |w, _, a| match id(a.first()) {
        Some(g) => {
            use crate::events::World as _;
            values([Value::Boolean(
                w.objects.contains_key(&g) && w.is_awake(g) && w.is_visible(g) == Some(true),
            )])
        }
        None => values([]),
    })?;
    add(&object, "GetHealth", |w, _, a| {
        let o = id(a.first()).and_then(|g| w.objects.get(&g));
        values([o.map_or(Value::Nil, |o| Value::Number(f64::from(o.health)))])
    })?;
    add(&object, "GetMaxHealth", |w, _, a| {
        let o = id(a.first()).and_then(|g| w.objects.get(&g));
        values([o.map_or(Value::Nil, |o| Value::Number(f64::from(o.max_health)))])
    })?;
    // From the 360 code (0x8232e6a8): the health is kept between 0 and the
    // object's most; the answer is true, or nil for no object (or no
    // health) or a bad argument. It only writes the health: no damage is
    // posted, so `ObjectHealthLessThan` waits for the next hit.
    add(&object, "SetHealth", |w, _, a| {
        let (Some(guid), Some(health)) = (id(a.first()), num(a.get(1))) else {
            return values([Value::Nil]);
        };
        let Some(o) = w.objects.get_mut(&guid) else {
            return values([Value::Nil]);
        };
        // A dead player is not healed back: the scripts' regeneration
        // timers run on past her death. Invented: the native writes the
        // health, and what it does for a dead object is not traced.
        if Some(guid) == w.player && !o.alive {
            return values([Value::Boolean(true)]);
        }
        // Most objects' most health isn't read here yet (100 stands in), so
        // only the player's, which the game sets, caps it.
        let capped = if Some(guid) == w.player {
            health.min(o.max_health)
        } else {
            health
        };
        let health = capped.max(0.0);
        o.health = health;
        w.commands.push(Command::SetHealth { guid, health });
        values([Value::Boolean(true)])
    })?;
    add(&object, "SetInvincible", |w, _, a| {
        let Some(guid) = id(a.first()) else {
            return values([]);
        };
        let on = matches!(a.get(1), Some(Value::Boolean(true)));
        let reason = match a.get(2) {
            Some(Value::String(r)) => r.to_string_lossy(),
            _ => String::new(),
        };
        let reasons = w.invincible.entry(guid).or_default();
        let was = !reasons.is_empty();
        if on {
            reasons.insert(reason);
        } else {
            reasons.remove(&reason);
        }
        let now = !reasons.is_empty();
        if now != was {
            w.commands.push(Command::Invincible { guid, on: now });
        }
        // From the 360 code (0x82330450): true.
        values([Value::Boolean(true)])
    })?;
    add(&object, "Kill", |w, _, a| {
        if let Some(guid) = id(a.first()) {
            if w.dies(guid, None) {
                w.script_killed.push(guid);
            }
            w.commands.push(Command::Kill(guid));
        }
        values([])
    })?;
    add(&object, "Remove", |w, _, a| {
        if let Some(guid) = id(a.first()) {
            w.remove_object(guid);
        }
        values([])
    })?;
    // (gate): opens a gate or door, by guid (or name); the game swings it
    // out of the way. PmcCon001's gate opener opens the villa's doors
    // this way as each wakes.
    add(&object, "OpenGate", |w, _, a| {
        let gate = id(a.first()).or_else(|| match a.first() {
            Some(Value::String(s)) => w.by_name(&s.to_string_lossy()),
            _ => None,
        });
        if let Some(guid) = gate {
            w.commands.push(Command::OpenGate(guid));
        }
        values([])
    })?;
    // (gate): shuts it again (3 scripts: the mine's gate, `vz_mine_gate`,
    // and two outposts' gate scripts once their convoy is through).
    add(&object, "CloseGate", |w, _, a| {
        let gate = id(a.first()).or_else(|| match a.first() {
            Some(Value::String(s)) => w.by_name(&s.to_string_lossy()),
            _ => None,
        });
        if let Some(guid) = gate {
            // Fully closed at once (inferred: nothing here waits for the
            // gate to have swung; the 360 sends this as it shuts,
            // 0x82161460).
            w.queues.post(Message::Physics(guid, "gatefullyclosed"));
            w.commands.push(Command::CloseGate(guid));
        }
        values([])
    })?;
    // What an object is a copy of: a weapon's template (saves keep it and
    // hand it back to `SetAllWeapons`), a spawned object's.
    add(&object, "GetParent", |w, _, a| {
        let Some(g) = id(a.first()) else {
            return values([Value::Nil]);
        };
        if let Some(c) = w.inventory.carried.get(&g) {
            return values([guid_value(Some(c.template))]);
        }
        let name = match w.objects.get(&g) {
            Some(o) if w.is_template(&o.name) && !w.templates.values().any(|&t| t == g) => {
                o.name.clone()
            }
            _ => return values([Value::Nil]),
        };
        values([guid_value(Some(w.template(&name)))])
    })?;

    // The witnesses' reports ([`crate::report`]).
    let report = lib("Report")?;
    add(&report, "Init", |w, _, a| {
        if let Some(Value::Table(t)) = a.first() {
            w.reports.callback = t.get::<Option<Function>>("Callback").ok().flatten();
            w.reports.init = (
                t.get::<Option<i64>>("SimultaneousReporters").ok().flatten(),
                t.get::<Option<f32>>("LossThreshold").ok().flatten(),
                t.get::<Option<f32>>("GoalPriority").ok().flatten(),
            );
        }
        values([])
    })?;
    add(&report, "Failed", |w, _, a| {
        if let Some(g) = id(a.first())
            && w.reports.reporting.remove(&g).is_some()
        {
            w.reports.ended.push((g, false));
        }
        values([])
    })?;
    add(&report, "Completed", |w, _, a| {
        if let Some(g) = id(a.first())
            && w.reports.reporting.remove(&g).is_some()
        {
            w.reports.ended.push((g, true));
        }
        values([])
    })?;
    add(&report, "GetInfractions", |w, lua, a| {
        let g = id(a.first()).unwrap_or(0);
        values([Value::Table(w.reports.infractions(lua, g)?)])
    })?;
    // (reporter, seconds; 15 by default): his slot's timer (0x82340918).
    add(&report, "SetDelay", |w, _, a| {
        if let Some(g) = id(a.first()) {
            let s = match a.get(1) {
                Some(Value::Number(n)) => *n as f32,
                Some(Value::Integer(n)) => *n as f32,
                _ => 15.0,
            };
            w.reports.delays.push((g, s));
        }
        values([])
    })?;
    // Weapons as objects: a loadout of templates, each weapon with its own
    // reserve of ammunition.
    crate::links::install(&lib, &add)?;
    crate::character_binding::install(&lib, &add)?;
    crate::script_sound::install(&lib, &add)?;
    crate::script_shell::install(lua, &lib, &add)?;
    crate::script_effects::install(lua, &lib, &add)?;
    crate::screen_queries::install(&lib, &add)?;
    let human = lib("Human")?;
    // Human.SetAllowCorpseCleanup(character, allow): whether the game may
    // clear its body away (the verify objective keeps a target's until it
    // is photographed). From the 360 code (0x823257E8): not allowed tags
    // the character (0xFAF6DA61), which keeps its body out of the dead
    // bodies' list; allowed takes the tag off. The verify objective
    // prints what it answers; true here (inferred).
    add(&human, "SetAllowCorpseCleanup", |w, _, a| {
        if let (Some(guid), Some(Value::Boolean(allow))) = (id(a.first()), a.get(1)) {
            w.commands.push(Command::CorpseCleanup {
                guid,
                allow: *allow,
            });
        }
        values([Value::Boolean(true)])
    })?;
    // Human.DoAction(character, action): a keyed action of the human state
    // table (`VerifyCamera`, the verify's photo; `Cower`), played once;
    // `HumanActionComplete` fires as it ends.
    add(&human, "DoAction", |w, _, a| {
        if let (Some(guid), Some(Value::String(action))) = (id(a.first()), a.get(1)) {
            let action = action.to_string_lossy();
            w.hijack.start_action(guid, &action);
            w.commands.push(Command::DoAction { guid, action });
        }
        values([])
    })?;
    add(&human, "IsCarrying", |w, _, a| {
        let carrying = id(a.first()).is_some_and(|g| w.carrying.contains_key(&g));
        values([Value::Boolean(carrying)])
    })?;
    // Human.Drop(character): puts down whom it carries.
    // From the 360 code (0x82325100): whether the person was carrying
    // something (and so drops it); nil for no person.
    add(&human, "Drop", |w, _, a| {
        let Some(guid) = id(a.first()) else {
            return values([Value::Nil]);
        };
        let carrying = w.carrying.contains_key(&guid);
        if carrying {
            w.commands.push(Command::Drop(guid));
        }
        values([Value::Boolean(carrying)])
    })?;
    // Human.PlayRawAnimation(character, clip, bool, bool, number, driven,
    // ...): from the 360 code (0x82324C60, 0x82324990), the optional ones
    // are taken in turn, one of another type being passed over for the
    // next to try. The last, off when not given, has the clip's root drive
    // the character ([`driven_clip`]). The briefings' frames
    // (WifHq._NextCinematicFrame) are the scripts' only calls with it on.
    // The three before it are not used here.
    add(&human, "PlayRawAnimation", |w, _, a| {
        if let (Some(guid), Some(Value::String(clip))) = (id(a.first()), a.get(1)) {
            let clip = clip.to_string_lossy();
            let driven = driven_clip(a.get(2..).unwrap_or_default());
            w.raw_clips.insert(guid, None);
            w.commands.push(Command::RawClip { guid, clip, driven });
        }
        values([])
    })?;
    // Human.IsGrappling(character): the player's, as the game says; no
    // one else grapples.
    add(&human, "IsGrappling", |w, _, a| {
        // From the 360 code (0x823251e0): nil when the guid is no object
        // (a wildcard character among them), else the human's flag.
        match id(a.first()).filter(|g| w.objects.contains_key(g)) {
            Some(g) => values([Value::Boolean(Some(g) == w.player && w.grappling)]),
            None => values([Value::Nil]),
        }
    })?;
    // Human.DisableWeapons(character) / EnableWeapons(character).
    add(&human, "DisableWeapons", |w, _, a| {
        if let Some(guid) = id(a.first()) {
            w.commands.push(Command::Weapons { guid, on: false });
        }
        values([])
    })?;
    add(&human, "EnableWeapons", |w, _, a| {
        if let Some(guid) = id(a.first()) {
            w.commands.push(Command::Weapons { guid, on: true });
        }
        values([])
    })?;
    // Human.IsSwimming(character): out of her depth in the water, as the
    // game says ([`ScriptWorld::swimming`]); a vehicle's script asks it of
    // a character before acting (7c99e43e).
    add(&human, "IsSwimming", |w, _, a| {
        let on = id(a.first()).is_some_and(|g| w.swimming.contains(&g));
        values([Value::Boolean(on)])
    })?;
    let inventory = match human.raw_get::<Value>("Inventory")? {
        Value::Table(t) => t,
        _ => {
            let t = lua.create_table()?;
            human.raw_set("Inventory", &t)?;
            t
        }
    };
    add(&inventory, "GetAllWeapons", |w, lua, a| {
        // Recovered (0x82325EA0): a true second argument leaves out what
        // she only has for now, a support call's designator; `MrxPlayer`
        // passes it for its save.
        let who = id(a.first());
        let lasting = matches!(a.get(1), Some(Value::Boolean(true)));
        let designator = who
            .filter(|_| lasting)
            .and_then(|who| w.strikes.equipped.get(&who).copied());
        let list = who.map_or(&[][..], |who| w.inventory.of(who));
        let list = list.iter().filter(|&&g| Some(g) != designator);
        let t = lua.create_sequence_from(list.map(|&g| crate::events::guid_value(g)))?;
        values([Value::Table(t)])
    })?;
    add(&inventory, "GetPrimaryWeapon", |w, _, a| {
        values([guid_value(id(a.first()).and_then(|who| w.held(who, 0)))])
    })?;
    add(&inventory, "GetSecondaryWeapon", |w, _, a| {
        values([guid_value(id(a.first()).and_then(|who| w.held(who, 1)))])
    })?;
    add(&inventory, "SetAllWeapons", |w, _, a| {
        let Some(who) = id(a.first()) else {
            return values([]);
        };
        // A list, or one weapon alone: PmcCon034's sniper tower hands her
        // `Pg.GetGuidByName("Anti-Material Rifle")` (from the scripts; a
        // list only, she was left with nothing to break its statues with).
        let items: Vec<Value> = match a.get(1) {
            Some(Value::Table(list)) => list
                .clone()
                .sequence_values::<Value>()
                .collect::<mlua::Result<_>>()?,
            Some(
                v @ (Value::String(_)
                | Value::LightUserData(_)
                | Value::Integer(_)
                | Value::Number(_)),
            ) => vec![v.clone()],
            _ => return values([]),
        };
        let mut templates = Vec::new();
        for v in items {
            match v {
                Value::String(s) => templates.push(w.template(&s.to_string_lossy())),
                v => templates.extend(id(Some(&v))),
            }
        }
        w.arm(who, &templates);
        values([])
    })?;
    // (character, weapon): the weapon leaves whoever carries it.
    add(&inventory, "DropWeapon", |w, _, a| {
        let Some(weapon) = id(a.get(1)) else {
            return values([]);
        };
        let name = w.weapon_name(weapon);
        if let (Some(c), Some(weapon)) = (w.inventory.drop(weapon), name) {
            w.commands.push(Command::DropWeapon {
                who: c.owner,
                weapon,
            });
        }
        values([])
    })?;
    // Clips are the game's (`ReloadAll`), and so is which is in hand.
    for name in ["ReloadAll", "EquipWeapon"] {
        add(&inventory, name, |_, _, _| values([]))?;
    }
    let weapon = lib("Weapon")?;
    add(&weapon, "GetMaxReserveAmmo", |w, _, a| {
        let max = id(a.first()).and_then(|g| w.weapon_name(g)).and_then(|n| {
            w.inventory
                .max_reserve
                .get(&n.to_ascii_lowercase())
                .copied()
        });
        values([max.map_or(Value::Nil, |m| Value::Number(f64::from(m)))])
    })?;
    add(&weapon, "GetReserveAmmo", |w, _, a| {
        let n = id(a.first())
            .and_then(|g| w.inventory.carried.get(&g))
            .map(|c| c.reserve);
        values([n.map_or(Value::Nil, |n| Value::Number(f64::from(n)))])
    })?;
    // Object.SetInfiniteAmmo(character, on): her weapons don't run dry
    // (PmcCon034's sniper tower, after handing her its rifle; from the
    // scripts). Stood in for by a reserve no range empties (invented).
    //
    // From the 360 code (0x823305f0): the flag is true when left out; false
    // takes the object off the engine's infinite-ammo list; the answer is
    // true (nil for no object). Here infinite is a full-to-the-brim reserve,
    // so false puts each weapon back to its template's most (inferred: the
    // 360 just stops topping it up).
    add(&object, "SetInfiniteAmmo", |w, _, a| {
        let Some(who) = id(a.first()) else {
            return values([Value::Nil]);
        };
        let on = !matches!(a.get(1), Some(Value::Boolean(false)));
        for g in w.inventory.of(who).to_vec() {
            let Some(weapon) = w.weapon_name(g) else {
                continue;
            };
            let rounds = if on {
                INFINITE_RESERVE
            } else {
                match w.inventory.max_reserve.get(&weapon.to_ascii_lowercase()) {
                    Some(&max) => max,
                    None => continue,
                }
            };
            if let Some(c) = w.inventory.carried.get_mut(&g) {
                // Off leaves a weapon that wasn't topped up as it is.
                if !on && c.reserve != INFINITE_RESERVE {
                    continue;
                }
                c.reserve = rounds;
                w.commands.push(Command::Reserve {
                    who,
                    weapon,
                    rounds,
                });
            }
        }
        values([Value::Boolean(true)])
    })?;
    add(&weapon, "SetReserveAmmo", |w, _, a| {
        let (Some(g), Some(rounds)) = (id(a.first()), num(a.get(1))) else {
            return values([Value::Nil]);
        };
        let rounds = rounds.max(0.0) as u32;
        let name = w.weapon_name(g);
        if let (Some(c), Some(weapon)) = (w.inventory.carried.get_mut(&g), name) {
            c.reserve = rounds;
            let who = c.owner;
            w.commands.push(Command::Reserve {
                who,
                weapon,
                rounds,
            });
            // From the 360 code (0x82349b48): true for a weapon, nil else.
            return values([Value::Boolean(true)]);
        }
        values([Value::Nil])
    })?;
    // The number of the player controlling it (scripts pass it on to
    // `Player.IsLocal` and key tables by it), else nil.
    // Metres between two objects (or markers of layers not loaded).
    // From an object to another, or to a point x, y, z (`MrxUtil.
    // GetDistanceToObject(her, x, y, z)`, as the laser guided bomb and the
    // daisy cutter ask how far she is from their target).
    // From the 360 code (0x8232F688): two places, each an object or an x,
    // y, z, then two optional flags: the first measures flat (x and z
    // only: PmcCon004's nuke within 20 m of the bunker, measured from a
    // burst on its roof 53 m up), the second leaves the distance squared.
    add(&object, "GetDistanceFrom", |w, _, a| {
        let Some((p, i)) = place_arg(w, a, 0) else {
            return values([Value::Nil]);
        };
        let Some((q, j)) = place_arg(w, a, i) else {
            return values([Value::Nil]);
        };
        let flag = |k: usize| matches!(a.get(k), Some(Value::Boolean(true)));
        let d = distance_from(p, q, flag(j), flag(j + 1));
        values([Value::Number(f64::from(d))])
    })?;
    add(&object, "IsPlayerControlled", |w, _, a| {
        let o = id(a.first()).and_then(|g| w.objects.get(&g));
        // From the 360 code (0x8232ffc8): the player who controls it (as
        // Player.GetLocalPlayer names her, guid 1), else nil.
        values([guid_value(
            o.is_some_and(|o| o.player_controlled).then_some(1),
        )])
    })?;
    add(&object, "HasLabel", |w, _, a| {
        let has = match (id(a.first()).and_then(|g| w.objects.get(&g)), a.get(1)) {
            (Some(o), Some(Value::String(l))) => o
                .all_labels()
                .contains(&m2_assets::name_hash(&l.to_string_lossy())),
            _ => false,
        };
        values([Value::Boolean(has)])
    })?;
    add(&object, "AddLabel", |w, _, a| {
        if let (Some(g), Some(Value::String(l))) = (id(a.first()), a.get(1))
            && w.objects.contains_key(&g)
        {
            let l = l.to_string_lossy();
            if !w.objects[&g].labels.contains(&l) {
                w.edit_labels(g, |labels, _| labels.push(l));
            }
            // From the 360 code (0x82330700): true once it had a label and
            // an object.
            return values([Value::Boolean(true)]);
        }
        values([Value::Boolean(false)])
    })?;
    add(&object, "RemoveLabel", |w, _, a| {
        if let (Some(g), Some(Value::String(l))) = (id(a.first()), a.get(1))
            && w.objects.contains_key(&g)
        {
            let l = l.to_string_lossy();
            let h = m2_assets::name_hash(&l);
            w.edit_labels(g, |labels, hashes| {
                labels.retain(|x| *x != l);
                hashes.retain(|&x| x != h);
            });
            // From the 360 code (0x823307f8): true once it had a label and
            // an object, false without.
            return values([Value::Boolean(true)]);
        }
        values([Value::Boolean(false)])
    })?;
    // From the 360 code (`0x8232EF88`): the object's name hash, pushed as
    // light userdata like `String.GetHash` (`crate::script_hash`), nil for
    // a guid without a name (or a name hashing to 0). Not the name's
    // text: the port's own Lua reads that with `OBJECT_NAME`.
    add(&object, "GetName", |w, _, a| {
        let g = id(a.first());
        let o = g.and_then(|g| w.objects.get(&g));
        values([match (o, g) {
            (Some(o), _) => match crate::script_hash::engine_hash(o.name.as_bytes()) {
                0 => Value::Nil,
                h => crate::script_hash::hash_value(h),
            },
            // A faction's name as the faction zones look it up: keyed by
            // `String.GetHash` of the name, which its guid already is.
            (None, Some(g)) if FACTIONS.iter().any(|f| m2_assets::name_hash(f) == g) => {
                crate::script_hash::hash_value(g)
            }
            _ => Value::Nil,
        }])
    })?;
    // Winches: cargo hangs under a helicopter until it is let go.
    add(&object, "AttachCargoToWinch", |w, _, a| {
        if let (Some(cargo), Some(carrier)) = (id(a.first()), id(a.get(1))) {
            w.set_winch(cargo, Some(carrier));
            w.commands.push(Command::Winch {
                cargo,
                carrier: Some(carrier),
            });
        }
        values([])
    })?;
    add(&object, "DetachCargoFromWinch", |w, _, a| {
        if let Some(cargo) = id(a.first())
            && w.winch.get(&cargo).is_some_and(Option::is_some)
        {
            w.set_winch(cargo, None);
            w.commands.push(Command::Winch {
                cargo,
                carrier: None,
            });
        }
        values([])
    })?;
    // Hanging from a winch, not yet let go: a delivery's objective waits
    // for its cargo to be put down, not merely brought over the place.
    //
    // From the 360 code (`Object.IsWinched`, 0x82333330): not a boolean.
    // It walks the object's physics constraints for a rope whose owner's
    // winch (`PhysicsActorWinch`) holds this object, and answers that
    // owner (the helicopter); otherwise nil. The deliveries test the
    // answer against nil (`MrxTaskObjectiveDeliver`'s target setup:
    // `bWinched = IsWinched(o) ~= nil`), so a false here read as winched.
    add(&object, "IsWinched", |w, _, a| {
        let carrier = id(a.first()).and_then(|g| w.winch.get(&g).copied().flatten());
        values([guid_value(carrier)])
    })?;
    // A helicopter's winch (0x823331E0..0x823337E8, the store 0x83657220):
    // whether it has one, its state by name, what hangs on it.
    add(&object, "HasWinch", |w, _, a| {
        values([Value::Boolean(
            id(a.first()).is_some_and(|g| w.winches.contains_key(&g)),
        )])
    })?;
    add(&object, "GetWinchState", |w, lua, a| {
        match id(a.first()).and_then(|g| w.winches.get(&g)) {
            Some(&s) => values([Value::String(
                lua.create_string(WINCH_STATES[usize::from(s & 3)])?,
            )]),
            // 0x823336E8: no winch (or no object), nil (0x82206F20).
            None => values([Value::Nil]),
        }
    })?;
    add(&object, "SetWinchState", |w, _, a| {
        let state = match a.get(1) {
            Some(Value::String(s)) => {
                let h = m2_assets::name_hash(&s.to_string_lossy());
                WINCH_STATES
                    .iter()
                    .position(|n| m2_assets::name_hash(n) == h)
            }
            _ => None,
        };
        match (id(a.first()), state) {
            (Some(g), Some(s)) if w.winches.contains_key(&g) => {
                w.winches.insert(g, s as u8);
                w.commands.push(Command::WinchState {
                    carrier: g,
                    state: s as u8,
                });
                values([])
            }
            // 0x823337E8: no winch, or a name not among the four, is
            // let be and answers nil (0x82206F20, which pushes nil): not
            // an error, so the intro deliveries' callback (which sets
            // "deployed" on a helicopter the world has no winch for)
            // goes on to send it.
            _ => values([Value::Nil]),
        }
    })?;
    add(&object, "IsWinching", |w, _, a| {
        match id(a.first()).filter(|g| w.winches.contains_key(g)) {
            Some(heli) => {
                let cargo = w
                    .winch
                    .iter()
                    .filter(|(_, c)| **c == Some(heli))
                    .map(|(&g, _)| g)
                    .min();
                values([guid_value(cargo)])
            }
            None => Err(mlua::Error::runtime("Object.IsWinching: no winch")),
        }
    })?;
    // From the 360 code (0x8232E990): the object's `LocalizedName` key,
    // its own or its template's, as the text mark-up `[0x%08x]`, which
    // whatever shows it looks up; with a true second argument the key
    // itself; nothing without one.
    add(&object, "GetLocalizedName", |w, lua, a| {
        let Some(g) = id(a.first()) else {
            return values([Value::Nil]);
        };
        match w.localized_name(g) {
            Some(Localized::Key(k)) if matches!(a.get(1), Some(Value::Boolean(true))) => {
                values([Value::Number(f64::from(k))])
            }
            Some(Localized::Key(k)) => {
                values([Value::String(lua.create_string(format!("[{k:#010x}]"))?)])
            }
            Some(Localized::Own(name)) => values([Value::String(lua.create_string(name)?)]),
            None => values([]),
        }
    })?;
    add(&object, "InSeat", |w, _, a| {
        values([Value::Boolean(
            id(a.first()).is_some_and(|g| w.vehicle_of(g).is_some()),
        )])
    })?;

    crate::ported_misc::install(&lib, &add)?;
    crate::ported_play::install(lua, &lib, &add)?;
    crate::atmosphere_natives::install(lua, &lib, &add)?;
    let player = lib("Player")?;
    // From the 360 code (0x8233d400 -> 0x8243d4d0): true when the
    // boundary has a shape (already held or added), false without one;
    // nil for bad arguments.
    add(&player, "AddBoundary", |w, _, a| {
        let Some(b) = id(a.get(1)) else {
            return values([Value::Nil]);
        };
        // Kept even without a shape here: a region this world didn't read
        // may still be one the game has (the 360 keeps only shaped ones).
        if !w.boundaries.contains(&b) {
            w.boundaries.push(b);
        }
        values([Value::Boolean(w.regions.contains_key(&b))])
    })?;
    add(&player, "RemoveBoundary", |w, _, a| {
        // From the 360 code (0x8233d500 -> 0x8243d770): whether she had it.
        let Some(b) = id(a.get(1)) else {
            return values([Value::Nil]);
        };
        let had = w.boundaries.contains(&b);
        w.boundaries.retain(|&x| x != b);
        values([Value::Boolean(had)])
    })?;
    add(&player, "RemoveAllBoundary", |w, _, _| {
        w.boundaries.clear();
        // From the 360 code (0x8233d5d8): true.
        values([Value::Boolean(true)])
    })?;
    // (player, out): sets whether she is out of the play area, without the
    // callback hearing it: `WifVzBoundary`'s interior mode (the HQ) and the
    // tether's end clear it (false) once they took the boundaries away, so
    // that coming back is no "exit".
    add(&player, "SetOutBoundary", |w, _, a| {
        w.outside = matches!(a.get(1), Some(Value::Boolean(true)));
        // From the 360 code (0x8233ceb0): true.
        values([Value::Boolean(true)])
    })?;
    // Player.IsPositionOutBoundary(player, x, y, z): whether a spot is
    // outside the play area. The PDA's beacon check asks it
    // (`MrxGuiPda.HandleBeaconCheck`, OilCon020's tutorial): a beacon is
    // refused out of bounds, and also when this native is missing.
    add(&player, "IsPositionOutBoundary", |w, _, a| {
        let Some(_) = id(a.first()) else {
            return values([Value::Nil]);
        };
        let [x, z] = [num(a.get(1)), num(a.get(3))].map(|v| v.unwrap_or(0.0));
        values([Value::Boolean(w.position_out_of_bounds(x, z))])
    })?;
    // A character's camera: the game's one camera looks over the player,
    // so it is named by her guid.
    add(&player, "GetCamera", |w, _, a| {
        let who = id(a.first()).or(w.player);
        values([guid_value(who)])
    })?;
    crate::ported_init::install(&lib, &add)?;
    crate::player_target::install(&lib, &add)?;
    let camera = lib("Camera")?;
    // Her view's yaw (the carpet bomb's heading,
    // [`ScriptWorld::camera_yaw`]); in a world that has neither a camera
    // nor her (the HUD's own) it faces north. Always a
    // number: the PDA's map turns by it (`math.rad`), and nil broke its
    // Open half-way, leaving the PDA marked open and the support menu shut.
    crate::script_camera::install(&lib, &add)?;
    add(&camera, "GetYaw", |w, _, _| {
        let yaw = w.camera_yaw().unwrap_or(0.0);
        values([Value::Number(f64::from(yaw.to_degrees()))])
    })?;
    // Camera.SetShot(camera, shot, base, target, ...): a named shot of the
    // engine's (the HQ's briefings ask `OverTheShoulderLeft` and `Right`,
    // from one speaker to the other, `MrxBriefing`'s cheap cinematic),
    // held while the player is in cinematic mode.
    add(&camera, "SetShot", |w, _, a| {
        // From the 360 code (0x82317990): true once the camera takes the
        // shot, nil for bad arguments (a shot needs both objects).
        let name = match a.get(1) {
            Some(Value::String(s)) => s.to_string_lossy(),
            _ => return values([Value::Nil]),
        };
        let (Some(base), Some(target)) = (id(a.get(2)), id(a.get(3))) else {
            return values([Value::Nil]);
        };
        w.commands.push(Command::CameraShot {
            shot: name,
            base,
            target,
        });
        values([Value::Boolean(true)])
    })?;
    // Player.SetCinematicMode([player,] on, ...): the scripts take her
    // controls and the camera for a scene (the HQ's briefings), and give
    // them back with false; the first boolean is the switch (the scripts'
    // 1-argument and 5-argument calls).
    // Player.SetAimMode(player, on): the HQ's entry (with
    // `Human.DisableWeapons`) turns her aiming off, its exit on again.
    add(&player, "SetAimMode", |w, _, a| {
        if let Some(on) = a.iter().find_map(|v| match v {
            Value::Boolean(b) => Some(*b),
            _ => None,
        }) {
            w.commands.push(Command::AimMode(on));
        }
        // From the 360 code (0x8233fee0): true.
        values([Value::Boolean(true)])
    })?;
    add(&player, "SetCinematicMode", |w, _, a| {
        let Some(on) = a.iter().find_map(|v| match v {
            Value::Boolean(b) => Some(*b),
            _ => None,
        }) else {
            return values([]);
        };
        if on != w.cinematic {
            w.cinematic = on;
            w.cinematic_camera(on);
            w.commands.push(Command::Cinematic(on));
        }
        // From the 360 code (0x8233ccc0): true.
        values([Value::Boolean(true)])
    })?;
    add(&player, "InCinematicMode", |w, _, _| {
        values([Value::Boolean(w.cinematic)])
    })?;
    // (player number, on): the hero's survival script turns the clamp on
    // at set-up and off once its one rescue has cooled down.
    add(&player, "SetHealthClamp", |w, _, a| {
        let on = matches!(a.get(1), Some(Value::Boolean(true)));
        if on != w.health_clamp {
            w.health_clamp = on;
            w.commands.push(Command::HealthClamp(on));
        }
        // From the 360 code (0x8233d110): true.
        values([Value::Boolean(true)])
    })?;
    add(&player, "SetInputEnabled", |w, _, a| {
        let on = !matches!(a.get(1), Some(Value::Boolean(false)));
        w.commands.push(Command::InputEnabled(on));
        // From the 360 code (0x8233cf68): true.
        values([Value::Boolean(true)])
    })?;
    add(&player, "SetSurvivalMode", |w, _, a| {
        let on = matches!(a.get(1), Some(Value::Boolean(true)));
        let beat = !matches!(a.get(2), Some(Value::Boolean(false)));
        w.survival_mode = on;
        // Every call goes to the game: the engine also turns survival
        // mode on by itself (a hit the clamp caught), so "off" from the
        // scripts must reach it even when they never turned it on.
        w.commands.push(Command::SurvivalMode { on, beat });
        // From the 360 code (0x8233d030): true.
        values([Value::Boolean(true)])
    })?;
    add(&player, "SetBoundaryCallback", |w, _, a| {
        w.boundary_callback = match a.get(1) {
            Some(Value::Function(f)) => Some(f.clone()),
            _ => None,
        };
        // From the 360 code: true.
        values([Value::Boolean(true)])
    })?;
    // A new game starts at the usual marker.
    add(&player, "GetPlayerStart", |_, lua, _| {
        values([Value::String(lua.create_string("PlayerLocation_Start")?)])
    })?;
    // The PMC's fuel tank: invented, the game's figure is not decoded.
    add(&player, "GetCash", |w, _, _| {
        values([Value::Number(w.cash)])
    })?;
    // Player.AddCash(amount): her cash goes up (or down) by a whole
    // amount, and not below nothing. From the 360 code (8233F668): taking
    // more than she has leaves her with none. `MrxPmc` pays back a
    // client's reimbursement with it.
    add(&player, "AddCash", |w, _, a| {
        if let Some(amount) = whole(a.first()) {
            w.cash = (w.cash + f64::from(amount)).max(0.0);
        }
        values([])
    })?;
    // Player.SetCash(amount, keep): from the 360 code (0x8233F5C0) the
    // amount is read as a whole number (truncated, `0x82308320`) into the
    // profile's cash (+0x2C), unless the optional second argument is the
    // boolean true (`0x82308230`: any other type counts as false), when
    // nothing changes. Unlike `SetFuel` it does not mark the profile
    // changed.
    add(&player, "SetCash", |w, _, a| {
        if let Some(c) = whole(a.first())
            && !keep_flag(a.get(1))
        {
            w.cash = f64::from(c);
        }
        values([])
    })?;
    // Until the scripts set it, the profile's default (from the 360 code:
    // 300, `0x8239B028`; crate::profile).
    add(&player, "GetFuelCapacity", |w, _, _| {
        let default = crate::profile::ProfileOptions::default().fuel_capacity();
        values([Value::Number(f64::from(
            w.fuel_capacity.unwrap_or(default as f32),
        ))])
    })?;
    add(&player, "SetFuelCapacity", |w, _, a| {
        if let Some(c) = num(a.first()) {
            w.fuel_capacity = Some(c);
        }
        values([])
    })?;
    // Player.AddFuel(amount): a fuel pickup's script (133dde94) adds its
    // amount once it checked her tanks have room. From the 360 code
    // (`lua_Player_AddFuel` 0x8233F828): the engine only adds to the
    // player state's fuel, with no clamp and no look at the capacity
    // (`SetFuelCapacity` 0x8233F908 only stores it); any limit is the
    // scripts' own.
    add(&player, "AddFuel", |w, _, a| {
        // The amount is read as a whole number (`0x82308320`).
        if let Some(n) = whole(a.first()).map(|n| n as f32) {
            if let Some(o) = w.player.and_then(|p| w.objects.get_mut(&p)) {
                o.fuel += n;
            }
            w.commands.push(Command::AddFuel(n));
        }
        values([])
    })?;
    // The wardrobe (WifPmcInterior._CompleteChangeOutfit): the pick's
    // number, counted from 0, kept in the profile, then the character
    // dressed in the pick's model. The profile's number is what a player
    // joining reads back (`iCostume`, 8d35cf13), 0 until set.
    add(&player, "GetProfileCostume", |w, _, _| {
        values([Value::Number(w.profile_costume)])
    })?;
    add(&player, "SetProfileCostume", |w, _, a| {
        if let Some(n) = num(a.first()) {
            w.profile_costume = f64::from(n);
        }
        values([])
    })?;
    add(&player, "SetOutfit", |w, _, a| {
        if let (Some(guid), Some(Value::String(model))) = (id(a.first()), a.get(1)) {
            let model = model.to_string_lossy();
            w.commands.push(Command::Outfit { guid, model });
            // From the 360 code (0x8233fb90): true.
            return values([Value::Boolean(true)]);
        }
        values([Value::Nil])
    })?;
    // Player.SetGrappleEnabled(player, on): the one call site turns it on
    // for each player as the mechanic joins the PMC.
    add(&player, "SetGrappleEnabled", |w, _, a| {
        w.grapple_enabled = !matches!(a.get(1), None | Some(Value::Nil | Value::Boolean(false)));
        // From the 360 code: true.
        values([Value::Boolean(true)])
    })?;
    add(&player, "GetFuel", |w, _, _| {
        let fuel = w
            .player
            .and_then(|p| w.objects.get(&p))
            .map_or(0.0, |o| o.fuel);
        values([Value::Number(f64::from(fuel))])
    })?;
    // Player.SetFuel(amount, keep): as `SetCash`, into the profile's fuel
    // (+0x30); from the 360 code (0x8233F760) a change also marks the
    // profile changed since the last save (+0x10 bit 0), which the port's
    // saves do not track.
    add(&player, "SetFuel", |w, _, a| {
        if let (Some(p), Some(f)) = (w.player, whole(a.first()))
            && !keep_flag(a.get(1))
            && let Some(o) = w.objects.get_mut(&p)
        {
            o.fuel = f as f32;
        }
        values([])
    })?;
    // What the player controls: the vehicle she rides, else herself (the
    // hit arcs size a hit by its maximum health).
    add(&player, "GetControlledObject", |w, _, a| {
        let p = id(a.first()).or(w.player);
        values([guid_value(p.map(|p| w.vehicle_of(p).unwrap_or(p)))])
    })?;
    // Whether vehicle disguises work at all: the vehicle box shows its
    // disguise gauge only then. `MrxMissionFlow.SetVehicleDisguiseEnabled`
    // passes a boolean; 0 or 1 are taken too.
    add(&player, "SetVehicleDisguise", |w, _, a| {
        w.vehicle_disguise = match a.first() {
            Some(Value::Boolean(b)) => *b,
            v => num(v).is_some_and(|n| n != 0.0),
        };
        if !w.vehicle_disguise {
            w.disguise = None;
        }
        // From the 360 code (0x823401a0's setter): true.
        values([Value::Boolean(true)])
    })?;
    add(&player, "GetVehicleDisguise", |w, _, _| {
        values([Value::Boolean(w.vehicle_disguise)])
    })?;
    // `{ Player = character }`: whether her disguise holds, nil out of a
    // disguise (the disguise tutorial tells the two apart by
    // `tostring`).
    // 0x82340B20: `Disguise.Init { InvestigatorCallback = f }` keeps `f`
    // (0x83134548) for the disguise's watchers coming and going
    // ([`investigator`]); true for a table, false without one.
    let disguise = lib("Disguise")?;
    add(&disguise, "Init", |_, lua, a| {
        let Some(Value::Table(t)) = a.first() else {
            return values([Value::Boolean(false)]);
        };
        match t.get::<Value>("InvestigatorCallback")? {
            Value::Function(f) => lua.set_named_registry_value(INVESTIGATOR, f)?,
            _ => lua.unset_named_registry_value(INVESTIGATOR)?,
        }
        values([Value::Boolean(true)])
    })?;
    // 0x82340438 ({ Player = p }): two answers, whether she is disguised
    // (flag 0x40 with disguises on) and 0x82445778's value, the root of the
    // owner chain (store 0x836539A4, 0x82251E68) of her vehicle while
    // disguised, else of herself: inferred to be the faction she is seen
    // as. Nil where the game hasn't said.
    add(&player, "GetVehicleDisguiseState", |w, _, _| {
        let held = w.disguise.is_some_and(|(_, held)| held) && w.vehicle_disguise;
        values([
            w.disguise.map_or(Value::Nil, |_| Value::Boolean(held)),
            w.disguise_seen_as
                .map_or(Value::Nil, |g| Value::Number(f64::from(g))),
        ])
    })?;
    // One player slot; the game creates the player itself.
    add(&player, "GetMaximumPlayers", |_, _, _| {
        values([Value::Integer(1)])
    })?;
    add(&player, "CreatePlayer", |w, _, a| {
        let first = matches!(num(a.first()), Some(n) if n == 0.0);
        values([guid_value(w.player.filter(|_| first))])
    })?;
    for name in ["GetLocalCharacter", "GetPrimaryCharacter", "GetCharacter"] {
        add(&player, name, |w, _, _| values([guid_value(w.player)]))?;
    }
    // The wildcard characters (0x8233e8c8, 0x8233e928): light userdata
    // 0xf0000000 and 0xf0000001, which events take as any player's (every
    // player's) character ([`crate::events::ANY_CHARACTER`]).
    add(&player, "GetAnyCharacter", |_, _, _| {
        values([crate::events::guid_value(crate::events::ANY_CHARACTER)])
    })?;
    // The second player of co-op: none.
    add(&player, "GetSecondaryCharacter", |_, _, _| {
        values([Value::Nil])
    })?;
    add(&player, "GetAllCharacters", |_, _, _| {
        values([crate::events::guid_value(crate::events::ALL_CHARACTERS)])
    })?;
    // One player, guid 1, as userdata (from the scripts:
    // `MrxGuiBase.WidgetManager.GetWidgetByNameAndOwner` answers only for
    // a userdata owner, so a number found none of her widgets, the PDA
    // among them; the game HUD's thread answered the same already).
    for name in ["GetLocalPlayer", "GetPrimaryPlayer"] {
        add(&player, name, |_, _, _| values([guid_value(Some(1))]))?;
    }
    add(&player, "GetSecondaryPlayer", |_, _, _| {
        values([Value::Nil])
    })?;
    // From the 360 code (0x8233e528): a player's number (0 is hers) or a
    // player; nil for neither.
    add(&player, "IsLocal", |_, _, a| match a.first() {
        Some(Value::Integer(n)) => values([Value::Boolean(*n == 0)]),
        Some(Value::Number(n)) => values([Value::Boolean(*n == 0.0)]),
        v => match id(v) {
            Some(g) => values([Value::Boolean(g == 1)]),
            None => values([Value::Nil]),
        },
    })?;
    // The players, a list the scripts go through (`pairs`, `ipairs`)...
    add(&player, "GetAllPlayers", |_, lua, _| {
        let t = lua.create_table()?;
        t.raw_push(guid_value(Some(1)))?;
        values([Value::Table(t)])
    })?;
    // ...and how many there are, which they compare and count with
    // (`nPlayers == 2`, `1 < n`; from the scripts' use: PirCon004 did
    // sums on it and stopped short of its ending).
    // Player.IsCoopMultiplayer(): whether both players are in the game.
    // From the 360 code (8233E058): player 0 and player 1 both joined.
    // One player here.
    add(&player, "IsCoopMultiplayer", |_, _, _| {
        values([Value::Boolean(false)])
    })?;
    add(&player, "GetCurrentPlayers", |_, _, _| {
        values([Value::Integer(1)])
    })?;

    let vehicle = lib("Vehicle")?;
    // From the 360 code: `Vehicle.OpenDoor(v, door)` (0x82347ee0) and
    // `Vehicle.CloseDoor` (0x82347f80) read the vehicle and the door's
    // name (hashed), queue the request (open 0, close 1; at most 100 a
    // frame, 0x82245c98) and return nothing; bad arguments raise the
    // usual argument error. PmcCon033 opens and closes a vehicle's
    // `"pivot"` on timers, passing `Vehicle.OpenDoor` itself as the
    // timer's callback.
    add(&vehicle, "OpenDoor", |w, _, a| door_request(w, a, true))?;
    add(&vehicle, "CloseDoor", |w, _, a| door_request(w, a, false))?;
    // 0x82348358: whether a car lies flipped (the game's to say; the 360
    // asks the physics object's vtable +0x9C). True only for a car.
    add(&vehicle, "IsFlipped", |w, _, a| {
        let Some(v) = id(a.first()) else {
            return Err(mlua::Error::runtime("Vehicle.IsFlipped: bad argument"));
        };
        values([Value::Boolean(w.flipped.contains(&v))])
    })?;
    add(&vehicle, "GetDriver", |w, _, a| {
        let driver = id(a.first()).and_then(|v| w.driver_of(v));
        values([guid_value(driver)])
    })?;
    add(&vehicle, "GetFromRider", |w, _, a| {
        values([guid_value(id(a.first()).and_then(|g| w.vehicle_of(g)))])
    })?;
    // Vehicle.Usable(vehicle, usable): all three calls in the scripts pass
    // false, for vehicles the scripts keep for themselves (two of them a
    // race's tank, ChiCon008's and PmcCon016's). From the 360 code
    // (823487C0): it gives whether it was handed a vehicle; with a
    // vehicle and no second argument it does nothing and gives nothing.
    add(&vehicle, "Usable", |w, _, a| {
        let Some(guid) = id(a.first()) else {
            return values([Value::Boolean(false)]);
        };
        let Some(Value::Boolean(on)) = a.get(1) else {
            return values([]);
        };
        w.commands.push(Command::Usable { guid, on: *on });
        values([Value::Boolean(true)])
    })?;
    add(&vehicle, "GetRiders", |w, lua, a| {
        let v = id(a.first());
        let t = lua.create_table()?;
        let mut riders: Vec<u32> = w
            .objects
            .iter()
            .filter(|(_, o)| o.vehicle.is_some() && o.vehicle == v)
            .map(|(&g, _)| g)
            .collect();
        riders.sort_unstable();
        // `"p"`: the passengers, not the driver (as `Vehicle.GetDriver`
        // has it; a soldier delivery's soldiers).
        if matches!(a.get(1), Some(Value::String(s)) if s.as_bytes() == b"p")
            && let Some(driver) = v.and_then(|v| w.driver_of(v))
        {
            riders.retain(|&r| r != driver);
        }
        for r in riders {
            t.raw_push(crate::events::guid_value(r))?;
        }
        values([Value::Table(t)])
    })?;
    // Riders change seats at once here, so seat events see it on the next
    // update; the command lets the game animate it. Vehicle.Exit(vehicle,
    // rider, instant): all 21 calls in the scripts pass the vehicle first
    // (`Vehicle.GetFromRider(hero)`, `Player.GetControlledObject`) and the
    // rider second; a lone argument is the rider.
    add(&vehicle, "Exit", |w, _, a| {
        if let Some(guid) = id(a.get(1)).or_else(|| id(a.first())) {
            if let Some(o) = w.objects.get_mut(&guid) {
                o.not_driving = false;
            }
            w.set_aboard(guid, None);
            w.commands.push(Command::ExitVehicle(guid));
        }
        values([])
    })?;
    // Vehicle.Enter(vehicle, character, seat, instant).
    add(&vehicle, "Enter", |w, _, a| {
        let (Some(vehicle), Some(guid)) = (id(a.first()), id(a.get(1))) else {
            return values([Value::Boolean(false)]);
        };
        let seat = match a.get(2) {
            Some(Value::String(s)) => s.to_string_lossy(),
            _ => String::new(),
        };
        let instant = matches!(a.get(3), Some(Value::Boolean(true)));
        // The seat is named by its type's letter (`d`, `p`, `g`, `c`).
        let kind = (seat.as_bytes().first()).map_or(b'd', u8::to_ascii_lowercase);
        // Its seat move is a getting in ("e"), instant or not. From the 360
        // code: `lua_Vehicle_Enter` (0x82347558) seats an instant rider by
        // 0x822A03F8, whose 0x822A0958 posts the seat message of kind 3,
        // and `ObjectInSeat`'s test (0x82351C90) answers kind 3 with its
        // "e" bit (its parse, 0x82351A80: e 1, x 2, i 4, o 8); "i" and "o"
        // answer kind 0xB, which this call doesn't post. MecCon001's
        // checkpoint restore seats her in its Monster Truck at once and
        // waits for `{hero, uCar, "d", "e"}` before its assets count as
        // loaded: read as "i", the wait never fired and a Retry after its
        // checkpoint left the contract unstarted (the 11-27 diagnostic run).
        w.seat_by_type(guid, vehicle, kind);
        w.commands.push(Command::EnterVehicle {
            guid,
            vehicle,
            seat,
            instant,
        });
        values([Value::Boolean(true)])
    })?;

    // The sound library's version: the bootstrap picks named reverb
    // presets from version 10.
    let sound = lib("Sound")?;
    add(&sound, "_GetLibVersion", |_, _, _| {
        values([Value::Integer(10)])
    })?;
    // Where the sound banks are, relative to the install (`data\Audios`
    // holds `music.pws` and the rest), and the language of the voice
    // banks (`vo_stream.english.pws`).
    add(&sound, "GetAudioDir", |_, lua, _| {
        values([Value::String(lua.create_string(r"data\Audios")?)])
    })?;
    // `Graphics.Atmosphere`: the light of a line region, by the name of
    // one of its records.
    let graphics = lib("Graphics")?;
    // `Graphics.Camera` and `Graphics.Effect` (the hijack's
    // `SetFocusParams`, `CameraFade`): tables of their own, whose members
    // the library's stubbing fills in. Left out, the library's stubs
    // would answer them with functions.
    for name in ["Camera", "Effect"] {
        if !matches!(graphics.raw_get::<Value>(name)?, Value::Table(_)) {
            graphics.raw_set(name, lua.create_table()?)?;
        }
    }
    let atmosphere = match graphics.raw_get::<Value>("Atmosphere")? {
        Value::Table(t) if t.metatable().is_none() => t,
        _ => {
            let t = lua.create_table()?;
            graphics.raw_set("Atmosphere", &t)?;
            t
        }
    };
    add(&atmosphere, "ChangeLineRegionSetting", |w, _, a| {
        if let (Some(region), Some(Value::String(s))) = (id(a.first()), a.get(1)) {
            w.commands.push(Command::Atmosphere {
                region,
                setting: s.to_string_lossy(),
            });
        }
        values([])
    })?;
    add(&atmosphere, "EnableImmediatelyChangeMode", |w, _, a| {
        if let Some(Value::Boolean(on)) = a.first() {
            w.commands.push(Command::AtmosphereImmediate(*on));
        }
        values([])
    })?;
    let gui = lib("Gui")?;
    add(&gui, "GetLanguageName", |_, lua, _| {
        values([Value::String(lua.create_string("english")?)])
    })?;

    let ai = lib("Ai")?;
    // How one person regards another (`Ai.GetFeeling(ai, other)`,
    // `Ai.SetFeeling(ai, other, value)`), as the AI keeps it per person
    // it has perceived. From the 360 code: `GetFeeling` (0x82313350,
    // 0x822F9398) looks the other up in the AI's own store and answers
    // its feeling; with no AI there or no record of the other it answers
    // nil. A record flagged so (bit 22 of +0xe8) answers no more than -38
    // (0x820f8d38). `SetFeeling` (0x82313408, 0x822F9438) finds or makes
    // the AI's record of the other and sets it, answering whether it
    // could (false without an AI).
    //
    // Inferred here: records come only from `SetFeeling` (the 360 also
    // makes one as the AI perceives someone, which happens in the game,
    // not in the scripts' world); the -38 cap's flag isn't modelled; the
    // value is kept as given. OilCon021 asks whether the mailman's
    // feeling for her is down to -33 (hostile); a script elsewhere puts a
    // feeling below 0 back to 100.
    add(&ai, "GetFeeling", |w, _, a| {
        let feeling = match (id(a.first()), id(a.get(1))) {
            (Some(ai), Some(other)) if w.objects.get(&ai).is_some_and(|o| o.alive) => {
                w.feelings.get(&(ai, other)).copied()
            }
            _ => None,
        };
        values([feeling.map_or(Value::Nil, |f| Value::Number(f64::from(f)))])
    })?;
    add(&ai, "SetFeeling", |w, _, a| {
        let (Some(ai), Some(other), Some(value)) = (id(a.first()), id(a.get(1)), num(a.get(2)))
        else {
            return values([Value::Nil]);
        };
        let set = w.objects.get(&ai).is_some_and(|o| o.alive);
        if set {
            w.feelings.insert((ai, other), value);
        }
        values([Value::Boolean(set)])
    })?;
    // Ai.SetInfractionMultiplier(faction, m), the faction as its
    // template's guid (`Pg.GetGuidByName("OC")`): see
    // [`crate::report::Reports::multipliers`].
    add(&ai, "SetInfractionMultiplier", |w, _, a| {
        let name = id(a.first())
            .and_then(|g| w.objects.get(&g))
            .map(|o| o.name.to_ascii_lowercase());
        // From the 360 code (0x823138b8): a multiplier of 1 takes the
        // faction off the list; the answer is true, nil for bad arguments.
        let (Some(name), Some(m)) = (name, num(a.get(1))) else {
            return values([Value::Nil]);
        };
        if m == 1.0 {
            w.reports.multipliers.remove(&name);
        } else {
            w.reports.multipliers.insert(name, m);
        }
        values([Value::Boolean(true)])
    })?;
    // From the 360 code (`Ai.AddInfraction(who, faction, amount)`,
    // 0x823137c8, and 0x822F6FB8): `amount` is 1 when left out. Every AI
    // of that faction (of any, for faction 0) that has a record of `who`
    // with its +0x8c below 0.5 notes an infraction of the engine's kind 6
    // against them, and unless it is flagged not to, its feeling for
    // them drops by its faction's cost of that kind (0x822dd4d8). The
    // answer is whether `who` was given, not whether anyone saw. Who
    // perceives whom is the game's, so the request goes to it as a
    // command. AllCon003 sets China against her by 100 this way.
    add(&ai, "AddInfraction", |w, _, a| {
        let (Some(who), Some(faction)) = (id(a.first()), id(a.get(1))) else {
            return values([Value::Nil]);
        };
        let amount = num(a.get(2)).unwrap_or(1.0);
        w.commands.push(Command::Infraction {
            who,
            faction,
            amount,
        });
        values([Value::Boolean(true)])
    })?;
    add(&ai, "GetFactionGuid", |w, _, a| {
        // A zone's own; a person's, their faction's template (as
        // `Pg.GetGuidByName("China")` has it: an outpost compares the two).
        let o = id(a.first()).and_then(|g| w.objects.get(&g));
        let faction = match o.map(|o| (o.faction, o.faction_name())) {
            Some((Some(own), _)) => Some(own),
            Some((None, Some(name))) => Some(w.template(name)),
            _ => None,
        };
        values([guid_value(faction)])
    })?;
    // How one faction's AI regards another, -100 (hostile) to 100
    // (friendly), as the faction manager sets it (`Ai.SetRelation(a, b,
    // value)`); the faction manager reads attitudes back from it.
    //
    // From the 360 code: `Ai.SetRelation` (0x82313578, store 0x822F0600)
    // clamps the value to -100..100 (0x820f8c3c, 0x820d9f18), keeps it
    // for the pair in that order only, and answers true. `Ai.GetRelation`
    // (0x823134e0, lookup 0x822F0440/0x822F02C0) reads the same table,
    // which also holds the templates' own `Relationship` records (seeded
    // here from the template database): the pair in order, walking each
    // side up to its parent (a person to its faction) while none is
    // found. Never the other way round. A pair with no record answers 0,
    // unless both sides come to the same template: then 100.
    add(&ai, "SetRelation", |w, _, a| {
        let set = match (
            relation_sides(w, a.first()),
            relation_sides(w, a.get(1)),
            num(a.get(2)),
        ) {
            (Some(from), Some(to), Some(value)) => {
                w.set_relation(from[0].clone(), to[0].clone(), value);
                true
            }
            _ => false,
        };
        values([Value::Boolean(set)])
    })?;
    add(&ai, "GetRelation", |w, _, a| {
        let value = match (relation_sides(w, a.first()), relation_sides(w, a.get(1))) {
            (Some(from), Some(to)) => from
                .iter()
                .flat_map(|x| to.iter().map(move |y| (x, y)))
                .find_map(|(x, y)| w.relation_record(x, y))
                .unwrap_or(if from.last() == to.last() {
                    RELATION_LIMIT
                } else {
                    0.0
                }),
            _ => 0.0,
        };
        values([Value::Number(f64::from(value))])
    })?;
    // Whether a helicopter can set a load down near `Location` (a supply
    // drop, a vehicle, a pursuit's soldiers): the 360 (0x82312540) reads
    // the table's sizes into a landing-zone search (0x822CE968,
    // [`DropZone`]) and answers through `Callback` once it ends
    // ([`answer_drop_tests`]); true now, the test under way (false: its
    // 32 searches all busy, not modelled).
    add(&ai, "TestDropZone", |w, _, a| {
        let Some(Value::Table(t)) = a.first() else {
            return values([Value::Boolean(false)]);
        };
        // Unset sizes are the 360's default (0x820BAF14, its value not
        // read; taken as 0 here).
        let size = |k: &str| -> mlua::Result<f32> {
            Ok(num(Some(&t.raw_get::<Value>(k)?)).unwrap_or(0.0))
        };
        let flag = |k: &str| -> mlua::Result<bool> {
            Ok(matches!(t.raw_get::<Value>(k)?, Value::Boolean(true)))
        };
        let zone = DropZone {
            search_radius: size("SearchRadius")?,
            inner_radius: size("InnerRadius")?,
            outer_radius: size("OuterRadius")?,
            inner_height: size("InnerHeightTolerance")?,
            outer_height: size("OuterHeightTolerance")?,
            height_max: size("HeightMax")?,
            water: flag("Water")?,
            no_height_restriction: flag("NoHeightRestriction")?,
        };
        let at = match t.raw_get::<Value>("Location")? {
            Value::Table(l) => {
                let c = |i| num(l.raw_get::<Value>(i).ok().as_ref());
                c(1).zip(c(2)).zip(c(3)).map(|((x, y), z)| [x, y, z])
            }
            _ => None,
        };
        match (t.raw_get::<Value>("Callback")?, at) {
            (Value::Function(f), Some(at)) => {
                w.next_drop_test += 1;
                let id = w.next_drop_test;
                w.drop_tests.push((id, f, at, zone));
                values([Value::Boolean(true)])
            }
            _ => values([Value::Boolean(false)]),
        }
    })?;
    // Pg.LoadAsset(name, type[, callback, data]): the alpha reads what it
    // draws itself, so every asset is there at once; a callback hears so
    // on the next tick ([`answer_asset_loads`]). Of the scripts' calls,
    // most preload (name and type); four pass a callback: the HQ's starter
    // and its briefing wait on them before the screen comes down.
    add(&pg, "LoadAsset", |w, _, a| {
        if let Some(Value::Function(f)) = a.get(2) {
            w.asset_loads
                .push((f.clone(), a.get(3).cloned().unwrap_or(Value::Nil)));
        }
        values([])
    })?;
    add(&pg, "UnloadAsset", |_, _, _| values([]))?;
    // Pg.AddContextAction(guid, text[, reach, ...]) and
    // Pg.RemoveContextAction(guid): see [`ContextAction`]. Both return
    // true for an object: an action objective ASSERTs what they return
    // (`MrxTaskObjectiveAction`; inferred that they succeed).
    add(&pg, "AddContextAction", |w, _, a| {
        let (Some(guid), Some(Value::String(text))) = (id(a.first()), a.get(1)) else {
            // From the 360 code (0x823381e8): nil for bad arguments.
            return values([Value::Nil]);
        };
        let reach = num(a.get(2)).filter(|r| *r > 0.0).unwrap_or(CONTEXT_REACH);
        w.context_actions.insert(
            guid,
            ContextAction {
                text: text.to_string_lossy(),
                reach,
            },
        );
        values([Value::Boolean(true)])
    })?;
    add(&pg, "RemoveContextAction", |w, _, a| {
        if let Some(guid) = id(a.first()) {
            w.context_actions.remove(&guid);
            return values([Value::Boolean(true)]);
        }
        values([])
    })?;
    // A vehicle's riders get out (`Ai.Deploy{ Vehicle, Role = "Passenger",
    // Callback, CallbackData }`: a soldier delivery, once landed, puts its
    // soldiers down; its callback then has them follow her): those of the
    // role (all but the driver for passengers) step out beside it, and
    // the callback runs on the next tick with its data unpacked (when the
    // engine calls it, and with what more, is inferred).
    // Ai.Role{ AIGuid, Role, Target, MinDistance, MoveDistance,
    // MaxDistance, ... }: "Follow" keeps them near the target (the game's
    // follower: `MrxFollow`'s VIP); another role ("Idle") ends it. The
    // rest of a role (its priorities, the callback when cancelled) is not
    // kept.
    // Ai.LivingWorld({ AIGuid, Attrib, State }): see
    // [`Command::LivingWorld`]. From the 360 code (82311238): the AI and
    // the attribute are needed, the only attribute it knows is
    // `"LivingWorldBehaviour"`, the state is true when left out, and it
    // gives what setting it gave (taken here as whether there is such
    // an AI), false otherwise.
    add(&ai, "LivingWorld", |w, _, a| {
        let Some(Value::Table(t)) = a.first() else {
            return values([Value::Boolean(false)]);
        };
        let guid = id(t.raw_get::<Value>("AIGuid").ok().as_ref());
        let attrib = t.raw_get::<Option<String>>("Attrib").ok().flatten();
        let on = match t.raw_get::<Value>("State")? {
            Value::Boolean(b) => Some(b),
            Value::Nil => None,
            _ => Some(true),
        };
        let (Some(guid), Some(attrib), Some(on)) = (guid, attrib, on) else {
            return values([Value::Boolean(false)]);
        };
        if !attrib.eq_ignore_ascii_case("LivingWorldBehaviour") || !w.objects.contains_key(&guid) {
            return values([Value::Boolean(false)]);
        }
        w.commands.push(Command::LivingWorld { guid, on });
        values([Value::Boolean(true)])
    })?;
    add(&ai, "Role", |w, _, a| {
        let Some(Value::Table(t)) = a.first() else {
            return values([]);
        };
        let Some(guid) = id(t.raw_get::<Value>("AIGuid").ok().as_ref()) else {
            return values([]);
        };
        let follow = matches!(
            t.raw_get::<Value>("Role")?,
            Value::String(s) if s.as_bytes().eq_ignore_ascii_case(b"follow")
        );
        let target = id(t.raw_get::<Value>("Target").ok().as_ref()).filter(|_| follow);
        // From the 360 code (0x8230F770): `Follow` needs its `Target`, and
        // takes `MoveDistance` 7 when it gives none
        // ([`crate::follow_role`]).
        let role = crate::follow_role::FollowRole::read(t, target);
        if follow && role.is_none() {
            return values([Value::Integer(0)]);
        }
        let near = role.map_or(crate::follow_role::MOVE_DISTANCE, |r| r.move_distance);
        // A new role replaces the person's last, and its callback.
        w.role_callbacks.retain(|(g, _, _)| *g != guid);
        if follow && let Value::Function(f) = t.raw_get::<Value>("Callback")? {
            let data = t.raw_get::<Option<Table>>("CallbackData")?;
            w.role_callbacks.push((guid, f, data));
        }
        w.commands.push(Command::Follow {
            guid,
            target,
            near,
            role,
        });
        // From the 360 code (0x82310d50): a number, 1 when there was an AI
        // to give the role to (0 when not).
        values([Value::Integer(mlua::Integer::from(
            w.objects.contains_key(&guid),
        ))])
    })?;
    // `Ai.Squad{ SquadGuid (or Squad), Action, Guid / Guids }` over the
    // squad link table ([`ScriptWorld::squad_units`]). From the 360 code
    // (`lua_Ai_Squad` 0x82310428): no squad answers false; the action is
    // told by its name's hash:
    // - `AddUnit` (`Guid`): the unit's links dropped, one to the squad
    //   entered (0x82313C30); true. `AddUnits` (`Guids`, a list): each,
    //   true if all were.
    // - `RemoveUnit` (`Guid`): its link to the squad dropped; true.
    // - `RemoveSquad`: every link to the squad dropped; nothing back.
    // - `GetUnits` / `GetActiveUnits`: the units (the active ones only);
    //   `GetUnitCount` / `GetActiveUnitCount`: how many.
    // OilCon001 waits on `oc001.obj1.vzsquad1`'s units to fall: its
    // links (`SquadUnitLink`) name the officer too, not only the people
    // named `oc001.obj1.vz1`.
    // - `AddCommand`: a goal (its table as `Ai.Goal`'s) for every member
    //   (0x82313CF0), true; a goal that isn't built, nothing. The shipped
    //   scripts give only `MoveWithinBoundary` so.
    // - 0xF9E6FB73 clears every member's goals (0x82314228), as
    //   `AddCommand` does first with `Force`; true.
    // Not ported: the squad's most members (hash 0x082BB08F, `Max`).
    add(&ai, "Squad", |w, lua, a| {
        let Some(Value::Table(t)) = a.first() else {
            return values([]);
        };
        let squad = id(t.raw_get::<Value>("SquadGuid").ok().as_ref()).or_else(|| {
            match t.raw_get::<Value>("Squad").ok()? {
                Value::String(n) => w.by_name(&n.to_string_lossy()),
                v => id(Some(&v)),
            }
        });
        let Some(squad) = squad.filter(|&s| s != 0) else {
            return values([Value::Boolean(false)]);
        };
        let action = match t.raw_get::<Value>("Action")? {
            Value::String(s) => m2_assets::name_hash(&s.to_string_lossy()),
            Value::Integer(i) => i as u32,
            _ => 0,
        };
        let unit = id(t.raw_get::<Value>("Guid").ok().as_ref()).filter(|&u| u != 0);
        let list = |units: Vec<u32>| -> mlua::Result<MultiValue> {
            let list = lua.create_table()?;
            for (i, g) in units.into_iter().enumerate() {
                list.raw_set(i + 1, guid_value(Some(g)))?;
            }
            values([Value::Table(list)])
        };
        use squad_action::*;
        // The first read of a squad's members is logged (for the game
        // check; invented).
        if matches!(
            action,
            GET_UNITS | GET_ACTIVE_UNITS | GET_UNIT_COUNT | GET_ACTIVE_UNIT_COUNT
        ) && w.squads_read.insert(squad)
        {
            let n = w.squad_units_of(squad, false).len();
            let name = w.objects.get(&squad).map_or("", |o| o.name.as_str());
            eprintln!("squad: {name} has {n} members");
        }
        match action {
            ADD_UNIT => {
                let Some(unit) = unit else {
                    return values([]);
                };
                w.squad_units.insert(unit, squad);
                values([Value::Boolean(true)])
            }
            ADD_UNITS => {
                let Value::Table(units) = t.raw_get::<Value>("Guids")? else {
                    return values([]);
                };
                let mut all = true;
                for v in units.sequence_values::<Value>() {
                    match id(Some(&v?)).filter(|&u| u != 0) {
                        Some(u) => {
                            w.squad_units.insert(u, squad);
                        }
                        None => all = false,
                    }
                }
                values([Value::Boolean(all)])
            }
            REMOVE_UNIT => {
                let Some(unit) = unit else {
                    return values([]);
                };
                if w.squad_units.get(&unit) == Some(&squad) {
                    w.squad_units.remove(&unit);
                }
                values([Value::Boolean(true)])
            }
            REMOVE_SQUAD => {
                w.squad_units.retain(|_, s| *s != squad);
                values([])
            }
            ADD_COMMAND => {
                use crate::ai_order::{Order, Read};
                use crate::goal_queue::{Goal, callback, flag};
                let goal = t.raw_get::<Option<String>>("Goal")?.unwrap_or_default();
                let target = id(t.raw_get::<Value>("Target").ok().as_ref());
                let read = Read::goal(&goal, t, target, None, |g| w.place_of(g));
                let Read::Built(order @ Order::MoveWithinBoundary) = read else {
                    return values([]);
                };
                let force = flag(t, "Force")?;
                for guid in w.squad_units_of(squad, false) {
                    let goal = Goal {
                        command: Command::Order { guid, order },
                        callback: callback(t)?,
                        keep_rotor: false,
                    };
                    w.post_goal(guid, goal, force);
                }
                values([Value::Boolean(true)])
            }
            CLEAR_COMMANDS => {
                for guid in w.squad_units_of(squad, false) {
                    w.clear_goals(guid);
                }
                values([Value::Boolean(true)])
            }
            GET_UNITS => list(w.squad_units_of(squad, false)),
            GET_ACTIVE_UNITS => list(w.squad_units_of(squad, true)),
            GET_UNIT_COUNT => values([Value::Integer(
                w.squad_units_of(squad, false).len() as mlua::Integer
            )]),
            GET_ACTIVE_UNIT_COUNT => values([Value::Integer(
                w.squad_units_of(squad, true).len() as mlua::Integer
            )]),
            _ => values([]),
        }
    })?;
    add(&ai, "Deploy", |w, _, a| {
        let Some(Value::Table(t)) = a.first() else {
            return values([Value::Boolean(false)]);
        };
        let Some(vehicle) = id(t.raw_get::<Value>("Vehicle").ok().as_ref()) else {
            return values([Value::Boolean(false)]);
        };
        let passengers = matches!(
            t.raw_get::<Value>("Role")?,
            Value::String(s) if s.as_bytes().eq_ignore_ascii_case(b"passenger")
        );
        let mut riders: Vec<u32> = w
            .objects
            .iter()
            .filter(|(_, o)| o.vehicle == Some(vehicle))
            .map(|(&g, _)| g)
            .collect();
        riders.sort_unstable();
        if passengers && let Some(driver) = w.driver_of(vehicle) {
            riders.retain(|&r| r != driver);
        }
        let at = w.objects.get(&vehicle).map_or([0.0; 3], |o| *o.position);
        for (i, g) in riders.into_iter().enumerate() {
            // Round the vehicle, 4 m out, a step apart.
            let a = i as f32 * 0.7;
            let position = [at[0] + 4.0 * a.sin(), at[1], at[2] + 4.0 * a.cos()];
            if let Some(o) = w.objects.get_mut(&g) {
                o.not_driving = false;
                *o.position = position;
                o.rotation = None;
            }
            w.set_aboard(g, None);
            w.commands.push(Command::ExitVehicle(g));
            w.commands.push(Command::Move { guid: g, position });
        }
        let keep = crate::goal_queue::flag(t, "MaintainRotorSpeed")?;
        w.rotor(vehicle, keep);
        // From the 360 code: the driver gets an `Idle` to wait it out on
        // (0x82311ED0), and a helicopter's idling is done once it is over
        // (0x822AF0E0). It takes no time here, so only the end is left.
        if let Some(driver) = w.driver_of(vehicle) {
            w.deployed(driver);
        }
        if let Value::Function(f) = t.raw_get::<Value>("Callback")? {
            let data = t.raw_get::<Value>("CallbackData")?;
            w.asset_loads.push((f, data));
        }
        // From the 360 code (0x82311ed0): true once it has a vehicle, false
        // without one (or without a table).
        values([Value::Boolean(true)])
    })?;
    // From the 360 code (`Ai.RemoveGoal{ AIGuid, Handle }`, 0x82310308
    // and 0x822F9188): without an AI there it answers false; `Handle` 0
    // clears all its goals and answers true; another handle, `Ai.Goal`'s
    // answer, takes that goal back and answers whether it had it
    // ([`crate::goal_queue`]).
    add(&ai, "RemoveGoal", |w, _, a| {
        let Some(Value::Table(t)) = a.first() else {
            return values([Value::Boolean(false)]);
        };
        let guid = id(t.raw_get::<Value>("AIGuid").ok().as_ref());
        let handle = num(t.raw_get::<Value>("Handle").ok().as_ref()).unwrap_or(0.0);
        let Some(guid) = guid.filter(|g| w.objects.get(g).is_some_and(|o| o.alive)) else {
            return values([Value::Boolean(false)]);
        };
        if handle != 0.0 {
            return values([Value::Boolean(w.take_back_goal(guid, handle as i32))]);
        }
        w.clear_goals(guid);
        values([Value::Boolean(true)])
    })?;
    // From the 360 code (`Ai.SetState{ AIGuid, State, Value }`,
    // 0x823114a0): `Value` is true when left out; the state goes to the
    // AI's controller by name, and the answer is the controller's (false
    // without an AI). What each state does is the controller's and isn't
    // traced; it is kept per person and passed to the game, answering
    // true (inferred). PmcCon003 makes Carmona a VIP (`State = "Vip"`).
    add(&ai, "SetState", |w, _, a| {
        let Some(Value::Table(t)) = a.first() else {
            return values([Value::Nil]);
        };
        let guid = id(t.raw_get::<Value>("AIGuid").ok().as_ref());
        let state = t.raw_get::<Option<String>>("State")?;
        let on = !matches!(t.raw_get::<Value>("Value")?, Value::Boolean(false));
        let (Some(guid), Some(state)) = (guid, state) else {
            return values([Value::Nil]);
        };
        if !w.objects.get(&guid).is_some_and(|o| o.alive) {
            return values([Value::Boolean(false)]);
        }
        w.ai_states.insert((guid, state.to_ascii_lowercase()), on);
        w.commands.push(Command::AiState { guid, state, on });
        values([Value::Boolean(true)])
    })?;
    // Ai.SetHaste(ai, haste): the AI's haste from here on, held to 0..=2;
    // gives whether there is such an AI. From the 360 code (82311968).
    add(&ai, "SetHaste", |w, _, a| {
        let (Some(guid), Some(haste)) = (id(a.first()), num(a.get(1))) else {
            return values([Value::Boolean(false)]);
        };
        if !w.objects.contains_key(&guid) {
            return values([Value::Boolean(false)]);
        }
        w.commands.push(Command::SetHaste {
            guid,
            haste: haste.clamp(0.0, 2.0),
        });
        values([Value::Boolean(true)])
    })?;
    // Ai.Anchor({ AIGuid, AnchorRadius, AnchorGuid or AnchorPosition }):
    // the AI keeps within the radius of the object or point given, else
    // of where it stands; gives whether it had a place to anchor to.
    // From the 360 code (82310EB8): the AI and the radius are needed.
    add(&ai, "Anchor", |w, _, a| {
        let Some(Value::Table(t)) = a.first() else {
            return values([Value::Boolean(false)]);
        };
        let (Some(guid), Some(radius)) = (
            id(t.raw_get::<Value>("AIGuid").ok().as_ref()),
            num(t.raw_get::<Value>("AnchorRadius").ok().as_ref()),
        ) else {
            return values([Value::Boolean(false)]);
        };
        let target = id(t.raw_get::<Value>("AnchorGuid").ok().as_ref()).filter(|&g| g != 0);
        let at = match t.raw_get::<Value>("AnchorPosition")? {
            Value::Table(l) => {
                let c = |i| num(l.raw_get::<Value>(i).ok().as_ref());
                match (c(1), c(2), c(3)) {
                    (Some(x), Some(y), Some(z)) => Some([x, y, z]),
                    _ => None,
                }
            }
            _ => None,
        };
        if target.is_none() && at.is_none() && w.place_of(guid).is_none() {
            return values([Value::Boolean(false)]);
        }
        w.anchor_goals(guid, radius);
        w.commands.push(Command::Anchor {
            guid,
            radius,
            target,
            at: if target.is_some() { None } else { at },
        });
        values([Value::Boolean(true)])
    })?;
    // Ai.TweakAttachedSpawners(object, settings) and
    // Ai.TweakAttachedSpawnersInGroup(object, group, settings): see
    // [`crate::spawner_tweak`]. From the 360 code (8230D450, 8230D4E0):
    // the object and the table are needed (and the group, by name: a name
    // that is no group's does nothing), and neither gives anything.
    add(&ai, "TweakAttachedSpawners", |w, _, a| {
        if let (Some(guid), Some(Value::Table(t))) = (id(a.first()), a.get(1)) {
            w.tweak_spawners(guid, None, &crate::spawner_tweak::GroupTweak::read(t));
        }
        values([])
    })?;
    add(&ai, "TweakAttachedSpawnersInGroup", |w, _, a| {
        if let (Some(guid), Some(Value::String(group)), Some(Value::Table(t))) =
            (id(a.first()), a.get(1), a.get(2))
            && let Some(group) = crate::spawner_tweak::group_of(&group.to_string_lossy())
        {
            w.tweak_spawners(
                guid,
                Some(group),
                &crate::spawner_tweak::GroupTweak::read(t),
            );
        }
        values([])
    })?;
    add(&ai, "Goal", |w, _, a| {
        let Some(Value::Table(t)) = a.first() else {
            return values([]);
        };
        let Some(guid) = id(t.raw_get::<Value>("AIGuid").ok().as_ref()) else {
            return values([]);
        };
        // The 360 answers nil for no AI. The goal still goes to the game
        // here: the scripts' world may not hold everyone the game does
        // (a layer's people named before their layer is read).
        let known = w.objects.contains_key(&guid);
        let goal: String = t.raw_get::<Option<String>>("Goal")?.unwrap_or_default();
        let location = match t.raw_get::<Value>("Location")? {
            Value::Table(l) => {
                let c = |i| num(l.raw_get::<Value>(i).ok().as_ref());
                match (c(1), c(2), c(3)) {
                    (Some(x), Some(y), Some(z)) => Some([x, y, z]),
                    _ => None,
                }
            }
            _ => None,
        };
        let target = id(t.raw_get::<Value>("Target").ok().as_ref());
        // A landing may name its pad as a Target instead of a Location
        // (OilCon002's `UPHeliLand`: Ewan's Lucky Lady on
        // "TransitHeli_Landing"): it lands where the pad is.
        let location = location.or_else(|| {
            (goal == crate::mission::LAND)
                .then(|| target.and_then(|g| w.place_of(g)))
                .flatten()
        });
        let haste = num(t.raw_get::<Value>("Haste").ok().as_ref());
        // Without what it needs the goal is not built: the AI keeps those
        // it had ([`crate::ai_order`]).
        use crate::ai_order::Read;
        let order = Read::goal(&goal, t, target, location, |g| w.place_of(g));
        if order == Read::NotBuilt {
            return values([Value::Nil]);
        }
        let path = (goal == "PathMove")
            .then(|| crate::path_order::PathOrder::read(t))
            .transpose()?;
        let command = match order {
            Read::Built(order) => Command::Order { guid, order },
            _ => Command::Goal {
                guid,
                goal,
                location,
                target,
                haste,
                path,
            },
        };
        use crate::goal_queue::{Goal, callback, flag};
        let goal = Goal {
            command,
            callback: callback(t)?,
            keep_rotor: flag(t, "MaintainRotorSpeed")?,
        };
        let id = w.post_goal(guid, goal, flag(t, "Force")?);
        // From the 360 code (0x8230ffb8): the goal's handle, a number; nil
        // when `AIGuid` is no AI.
        if !known {
            return values([Value::Nil]);
        }
        values([Value::Number(f64::from(id))])
    })?;

    // The armies go for `guid` before anything else: it gets the object
    // property `PriorityTarget` (0x82311B98), which their target score
    // reads (0x822E0988). The support the player calls in is made one
    // (`MrxSupport.SetupDamageEvent`). The 360 has no way to unset it.
    add(&ai, "SetPriorityTarget", |w, _, a| {
        if let Some(guid) = id(a.first()) {
            w.commands.push(Command::PriorityTarget(guid));
        }
        values([])
    })?;

    // A pilot flies its vehicle, with any cargo on the winch, to a point
    // and lets the cargo go there: pilot, x, y, z, then how low the cargo
    // comes before it is let go (0x82311C50 puts the fifth value in the
    // order; 0x822DC468 makes it that height), carried as its haste.
    add(&ai, "Deliver", |w, _, a| {
        let Some(guid) = id(a.first()) else {
            return values([]);
        };
        let location = match (num(a.get(1)), num(a.get(2)), num(a.get(3))) {
            (Some(x), Some(y), Some(z)) => Some([x, y, z]),
            _ => None,
        };
        // From the 360 code (0x82311c50): false, once it has a place to go;
        // nothing without one.
        if location.is_none() {
            return values([]);
        }
        let goal = crate::goal_queue::Goal {
            command: Command::Goal {
                guid,
                goal: "Deliver".into(),
                location,
                target: None,
                haste: num(a.get(4)),
                path: None,
            },
            callback: None,
            keep_rotor: false,
        };
        w.post_goal(guid, goal, false);
        if matches!(a.get(5), Some(Value::Boolean(true))) {
            w.commands.push(Command::CarelessDelivery(guid));
        }
        values([Value::Boolean(false)])
    })?;

    // Single player: this machine is the server.
    let net = lib("Net")?;
    crate::ported_net::install(&lib, &add)?;
    add(&net, "IsServer", |_, _, _| values([Value::Boolean(true)]))?;
    // Net.SendCustomEvent(module, event, args, ...): a script's own event
    // sent to the other player's game (a race's gates). From the 360 code
    // (8232CC78): with no network game on it sends nothing and gives true.
    add(&net, "SendCustomEvent", |_, _, _| {
        values([Value::Boolean(true)])
    })?;
    for name in ["IsClient", "IsActive", "IsMultiplayer"] {
        add(&net, name, |_, _, _| values([Value::Boolean(false)]))?;
    }
    // Co-op bookkeeping around layer loads: nothing to do.
    for name in [
        "BeginLayerEventGroup",
        "EndLayerEventGroup",
        "DoneReloadingLayers",
    ] {
        add(&net, name, |_, _, _| values([]))?;
    }
    add(&net, "SetLoadingScreen", |w, _, a| {
        let on = matches!(a.first(), Some(Value::Boolean(true)));
        w.commands.push(Command::LoadingScreen(on));
        // From the 360 code (0x8232db28): true.
        values([Value::Boolean(true)])
    })?;

    // Calls the game only needs to hear about.
    add(&pg, "SaveGame", |w, _, a| {
        let slot = match a.first() {
            Some(Value::String(s)) => s.to_string_lossy(),
            _ => String::new(),
        };
        w.commands.push(Command::Save { slot });
        // From the 360 code (0x823387c8): the save's own answer; the game
        // saves here, so true (inferred).
        values([Value::Boolean(true)])
    })?;
    for name in ["ContractActivated", "ContractCompleted"] {
        pg.set(name, notifier(lua, world, format!("Pg.{name}"))?)?;
    }
    add(&pg, "ContractCancelled", |w, lua, _| {
        // The stack, and the event whose callback called it, if any: a
        // watcher's callback shows as one bare frame otherwise.
        let mut from = call_stack(lua);
        if let Some(event) = crate::events::firing() {
            from.push_str(&format!("\nwatcher {event}"));
        }
        w.cancelled_from.push(from);
        w.commands
            .push(Command::Notify("Pg.ContractCancelled".into()));
        values([])
    })?;
    add(&pg, "GetAllLandingZones", |w, lua, a| {
        let kind = num(a.first()).map_or(1, |k| k as i64);
        let t = lua.create_table()?;
        for (&n, &g) in w.landing_zones.get(&kind).into_iter().flatten() {
            t.raw_set(n, crate::events::guid_value(g))?;
        }
        values([Value::Table(t)])
    })?;
    add(&pg, "LoadIsRetry", |w, _, _| {
        values([Value::Boolean(w.load_is_retry)])
    })?;
    // The bootstrap's `Init` asks (`Pg.LoadGame("InitialSaveData")`)
    // whether a save is loading. Answered false, it starts a new game
    // itself (`LoadSingleton(nil)`); answered true it doesn't, and is
    // handed the save's data (`LoadSingleton(data)`) by the engine, here
    // by `Mission::start` (from the bootstrap's bytecode; the engine's
    // side is not read).
    //
    // From the 360 code (0x82338828 -> 0x8230C880): every call sets the
    // retry flag `LoadIsRetry` answers to whether the slot is "retry"
    // (0x820D3A34). The retry slot loads the save kept in memory at the
    // contract's start, and answers false when none is kept; its data is
    // compiled as `"return " .. data` and handed to the scripts'
    // `LoadSingleton` (0x820D3A90) in place, without starting the scripts
    // again. Here that load runs once this call has returned
    // ([`crate::Mission`]'s `answer_retry_load`).
    add(&pg, "LoadGame", |w, _, a| {
        let retry = matches!(a.first(), Some(Value::String(s)) if s.to_string_lossy() == RETRY);
        w.load_is_retry = retry;
        w.commands.push(Command::Notify("Pg.LoadGame".into()));
        if retry {
            w.retry_load = w.retry_save.is_some();
            return values([Value::Boolean(w.retry_load)]);
        }
        values([Value::Boolean(w.saved.is_some())])
    })?;

    // The game's ears on the scripts' support items: `MrxSupportData`'s
    // freebie calls are wrapped to call these as well
    // (`Mission::start`), as (key, quantity, player, flag, limit) and
    // (key).
    let support = lib(SUPPORT_EARS)?;
    add(&support, "AddFreebie", |w, _, a| {
        if let Some(Value::String(key)) = a.first() {
            w.commands.push(Command::Freebie {
                key: key.to_string_lossy(),
                quantity: num(a.get(1)).map_or(1, |q| q.max(0.0) as u32),
                limit: num(a.get(4)).map(|l| l.max(0.0) as u32),
            });
        }
        values([])
    })?;
    add(&support, "RemoveFreebie", |w, _, a| {
        if let Some(Value::String(key)) = a.first() {
            w.commands
                .push(Command::RemoveFreebie(key.to_string_lossy()));
        }
        values([])
    })?;

    let sound = lib("Sound")?;
    add(&sound, "CueSound", |w, _, a| {
        if let Some(Value::String(cue)) = a.get(1) {
            w.commands.push(Command::CueSound {
                at: id(a.first()).filter(|&g| g != 0),
                cue: cue.to_string_lossy(),
            });
        }
        values([])
    })?;

    // Sound.CueAmbience(name) and Sound.StopAmbience(name): an ambience
    // by name (OilCon001's `ksMissionAmbience`). From the 360 code
    // (82342F28, 82342FB0): the name is needed, and neither gives
    // anything.
    add(&sound, "CueAmbience", |w, _, a| {
        if let Some(Value::String(name)) = a.first() {
            w.commands.push(Command::Ambience {
                name: name.to_string_lossy(),
                on: true,
            });
        }
        values([])
    })?;
    add(&sound, "StopAmbience", |w, _, a| {
        if let Some(Value::String(name)) = a.first() {
            w.commands.push(Command::Ambience {
                name: name.to_string_lossy(),
                on: false,
            });
        }
        values([])
    })?;

    add(&sound, "StopSound", |w, _, a| {
        if let Some(Value::String(cue)) = a.get(1) {
            w.commands.push(Command::StopSound {
                at: id(a.first()).filter(|&g| g != 0),
                cue: cue.to_string_lossy(),
            });
        }
        values([])
    })?;

    // The scripts' sound sets (`MrxSoundCategories`) duck categories under
    // conversations and slow them in the survival rescue: Down and
    // Activate take (category, level or pitch, seconds), Up and Deactivate
    // (category, seconds) and bring it back.
    add(&sound, "FadeCategoryDown", |w, _, a| {
        if let Some(category) = category(a.first()) {
            w.commands.push(Command::FadeSound {
                category,
                level: num(a.get(1)).unwrap_or(0.3),
                seconds: num(a.get(2)).unwrap_or(0.5),
            });
        }
        values([])
    })?;
    add(&sound, "FadeCategoryUp", |w, _, a| {
        if let Some(category) = category(a.first()) {
            w.commands.push(Command::FadeSound {
                category,
                level: 1.0,
                seconds: num(a.get(1)).unwrap_or(0.5),
            });
        }
        values([])
    })?;
    add(&sound, "PitchCategoryActivate", |w, _, a| {
        if let Some(category) = category(a.first()) {
            w.commands.push(Command::PitchSound {
                category,
                pitch: num(a.get(1)).unwrap_or(1.0),
                seconds: num(a.get(2)).unwrap_or(0.5),
            });
        }
        values([])
    })?;
    add(&sound, "PitchCategoryDeactivate", |w, _, a| {
        if let Some(category) = category(a.first()) {
            w.commands.push(Command::PitchSound {
                category,
                pitch: 1.0,
                seconds: num(a.get(1)).unwrap_or(0.5),
            });
        }
        values([])
    })?;

    // The reverb (see `reverb`): `DefineReverbPreset(index, name, the
    // twelve I3DL2 numbers, three more)`, `SetReverbPreset(name or
    // index)`, `SetReverb(1 or 0)`.
    add(&sound, "DefineReverbPreset", |w, _, a| {
        let (Some(index), Some(Value::String(name))) = (num(a.first()), a.get(1)) else {
            return values([]);
        };
        let index = index as i64;
        let numbers: Vec<f32> = a[2..].iter().map_while(|v| num(Some(v))).collect();
        if let Some(p) =
            m2_engine::reverb::ReverbPreset::from_args(&name.to_string_lossy(), &numbers)
            && let Some(c) = w.reverb.define(index, p)
        {
            w.commands.push(c);
        }
        values([])
    })?;
    add(&sound, "SetReverbPreset", |w, _, a| {
        use crate::reverb::PresetName;
        let name = match a.first() {
            Some(Value::String(s)) => PresetName::Name(s.to_string_lossy()),
            Some(Value::Integer(i)) => PresetName::Index(lua_int(*i)),
            Some(Value::Number(n)) => PresetName::Index(*n as i64),
            _ => return values([Value::Boolean(false)]),
        };
        let (found, c) = w.reverb.choose(&name);
        w.commands.extend(c);
        values([Value::Boolean(found)])
    })?;
    add(&sound, "SetReverb", |w, _, a| {
        let on = match a.first() {
            Some(Value::Boolean(b)) => *b,
            v => num(v).is_some_and(|n| n != 0.0),
        };
        w.commands.extend(w.reverb.set_on(on));
        values([])
    })?;

    // The score (see `music`): factions, bindings and states.
    add(&sound, "SetFactionMusic", |w, _, a| {
        if let Some(Value::String(f)) = a.first() {
            w.music.set_faction(&f.to_string_lossy());
        }
        values([])
    })?;
    add(&sound, "SetRootFactionRegionMusic", |w, _, a| {
        if let Some(Value::String(f)) = a.first() {
            w.music.set_root(&f.to_string_lossy());
        }
        values([])
    })?;
    add(&sound, "ActivateFactionRegionMusic", |w, _, _| {
        if let Some(c) = w.music.activate_region() {
            w.commands.push(c);
        }
        values([])
    })?;
    add(&sound, "BindMusicCue", |w, _, a| {
        if let (Some(Value::String(cue)), Some(Value::String(state))) = (a.first(), a.get(1)) {
            w.music
                .bind(&cue.to_string_lossy(), &state.to_string_lossy());
        }
        values([])
    })?;
    add(&sound, "ClearMusicCues", |w, _, a| {
        if let Some(Value::String(state)) = a.first() {
            w.music.clear(&state.to_string_lossy());
        }
        values([])
    })?;
    add(&sound, "TransitionMusic", |w, _, a| {
        if let Some(Value::String(state)) = a.first()
            && let Some(c) = w.music.transition(&state.to_string_lossy())
        {
            w.commands.push(c);
        }
        values([])
    })?;
    // The radios' playlists ([`crate::music::Music::playlist`]):
    // (name, _), (name, cue), (name).
    add(&sound, "AddMusicSourcePlaylist", |w, _, a| {
        if let Some(Value::String(name)) = a.first() {
            w.music.add_playlist(&name.to_string_lossy());
        }
        values([])
    })?;
    add(&sound, "AddCueToMusicSourcePlaylist", |w, _, a| {
        if let (Some(Value::String(name)), Some(Value::String(cue))) = (a.first(), a.get(1)) {
            w.music
                .add_to_playlist(&name.to_string_lossy(), &cue.to_string_lossy());
        }
        values([])
    })?;
    add(&sound, "ClearMusicSourcePlaylist", |w, _, a| {
        if let Some(Value::String(name)) = a.first() {
            w.music.clear_playlist(&name.to_string_lossy());
        }
        values([])
    })?;
    add(&sound, "LockFactionMusic", |w, _, a| {
        if let Some(c) = w
            .music
            .lock(matches!(a.first(), Some(Value::Boolean(true))))
        {
            w.commands.push(c);
        }
        values([])
    })?;
    add(&sound, "IsFactionLockedMusic", |w, _, _| {
        values([Value::Boolean(w.music.locked)])
    })?;
    add(&sound, "SetDynamicMusic", |w, _, a| {
        w.music.fixed = !matches!(a.first(), Some(Value::Boolean(true)));
        values([])
    })?;
    add(&sound, "IsDynamicMusic", |w, _, _| {
        values([Value::Boolean(!w.music.fixed)])
    })?;
    // Sound.LoadTempBank(name, type, callback, data) and
    // Sound.LoadBankWithCallback(name, type, callback): how
    // `MrxSoundBanks` loads a bank, by its localised name
    // (`_GetLocalizedName`: `vo_job_pmc.english`). The HQ's briefings and
    // the contracts list theirs in `tAssetPreload` (`soundbank` and
    // `wavebank`, both the same name); a voice bank's lines are only
    // heard once it is in. The callback hears it loaded on the next tick,
    // as `Pg.LoadAsset`'s does; the unload calls let the bank go.
    fn bank(w: &mut ScriptWorld, a: &[Value], load: bool) -> mlua::Result<MultiValue> {
        if let Some(Value::String(name)) = a.first() {
            let name = name.to_string_lossy();
            if name.to_ascii_lowercase().starts_with("vo_") {
                w.commands.push(Command::VoiceBank { name, load });
            }
        }
        if let Some(Value::Function(f)) = a.get(2) {
            w.asset_loads
                .push((f.clone(), a.get(3).cloned().unwrap_or(Value::Nil)));
        }
        values([])
    }
    add(&sound, "LoadTempBank", |w, _, a| bank(w, a, true))?;
    add(&sound, "LoadBankWithCallback", |w, _, a| bank(w, a, true))?;
    add(&sound, "UnloadTempBank", |w, _, a| bank(w, a, false))?;
    add(&sound, "UnloadBankWithCallback", |w, _, a| {
        bank(w, a, false)
    })?;
    // The score's state machine ([`crate::music_machine`]). Each answers
    // nothing; with an argument missing the 360 answers nil and does
    // nothing, which here is nothing done.
    //
    // AddFactionMusic(name) (0x82341858): the new faction is the one in
    // use, so the states that follow are its own.
    add(&sound, "AddFactionMusic", |w, _, a| {
        if let Some(Value::String(name)) = a.first() {
            w.music.set_faction(&name.to_string_lossy());
        }
        values([])
    })?;
    // AddMusicState(name, length, level, delay, interval, flags [, least])
    // (0x82342130).
    add(&sound, "AddMusicState", |w, _, a| {
        let (Some(Value::String(name)), Some(length), Some(level), Some(delay)) =
            (a.first(), num(a.get(1)), num(a.get(2)), num(a.get(3)))
        else {
            return values([]);
        };
        let (Some(interval), Some(flags)) = (num(a.get(4)), num(a.get(5))) else {
            return values([]);
        };
        w.music.machine().add_state(crate::music_machine::State {
            name: name.to_string_lossy().to_ascii_lowercase(),
            length,
            level: level as i32,
            delay,
            interval,
            least: num(a.get(6)).unwrap_or(0.0),
            flags: flags as u8,
            thresholds: (0.0, 0.0),
            transitions: Vec::new(),
        });
        values([])
    })?;
    // AddMusicTransition(from, to, weight, sync, kind) (0x823422A0).
    add(&sound, "AddMusicTransition", |w, _, a| {
        if let (Some(Value::String(from)), Some(Value::String(to)), Some(weight)) =
            (a.first(), a.get(1), num(a.get(2)))
            && let (Some(sync), Some(kind)) = (num(a.get(3)), num(a.get(4)))
        {
            w.music.machine().add_transition(
                &from.to_string_lossy(),
                &to.to_string_lossy(),
                weight,
                sync as i32,
                kind as i32,
            );
        }
        values([])
    })?;
    // SetActionThresholdsMusic(state, first, second) (0x82341F68).
    add(&sound, "SetActionThresholdsMusic", |w, _, a| {
        if let (Some(Value::String(state)), Some(first), Some(second)) =
            (a.first(), num(a.get(1)), num(a.get(2)))
        {
            w.music
                .machine()
                .set_thresholds(&state.to_string_lossy(), first, second);
        }
        values([])
    })?;
    // SetActionLevelsMusic(a, b, c, d) (0x82341A88).
    add(&sound, "SetActionLevelsMusic", |w, _, a| {
        if let (Some(p), Some(q), Some(r), Some(s)) =
            (num(a.first()), num(a.get(1)), num(a.get(2)), num(a.get(3)))
        {
            w.music.set_action_levels(p, q, r, s);
        }
        values([])
    })?;
    // LockActionLevelMusic(on) (0x82341BB0).
    add(&sound, "LockActionLevelMusic", |w, _, a| {
        if let Some(Value::Boolean(on)) = a.first() {
            w.music.action_locked = *on;
        }
        values([])
    })?;

    // Scripted voice lines, as (speaker, cue, callback, values, priority,
    // send over the network); speaker 0 is the radio. The sequences that
    // cue them (`MrxVoSequence`) do their own ordering by priority, so
    // `AddSequence`/`RemoveSequence` need do nothing here.
    let vo = lib("VO")?;
    // `CueWithoutSubtitles` says the same with no subtitle; `Cue` puts
    // the line's text up as the game does, through `MrxSubtitle.Add`
    // (see [`crate::vo`]).
    //
    // The callbacks of the lines it cuts off are called before the new
    // line is added, and a refused line's before it answers, as on the
    // 360 (0x82277B38), each with the world let go.
    for (name, subtitled) in [("Cue", true), ("CueWithoutSubtitles", false)] {
        let world = Rc::clone(world);
        let f = safe_function(lua, move |lua, args| {
            let a: Vec<Value> = args.into_iter().collect();
            let Some(Value::String(cue)) = a.get(1) else {
                return values([Value::Boolean(false)]);
            };
            let cue = cue.to_string_lossy();
            let speaker = id(a.first()).filter(|&g| g != 0);
            let callback = match a.get(2) {
                Some(Value::Function(f)) => Some(f.clone()),
                _ => None,
            };
            // The callback takes two places (the function and its
            // values), so the priority is the fifth argument
            // (0x82349000).
            let priority = num(a.get(4)).map_or(crate::vo::DEFAULT_PRIORITY, |p| p as i32);
            let way = {
                let w = &mut *world.borrow_mut();
                w.vo.make_way(speaker, priority, &w.vo_sequences)
            };
            let Some(hush) = way else {
                world.borrow_mut().vo.refuse(cue, callback);
                crate::vo::tell_owed(&world, lua);
                return values([Value::Boolean(false)]);
            };
            world.borrow_mut().commands.extend(hush);
            crate::vo::tell_owed(&world, lua);
            let w = &mut *world.borrow_mut();
            let subtitled = subtitled && !w.subtitles_off;
            let say = w.vo.start(speaker, cue, callback, subtitled, priority);
            w.commands.push(say);
            values([Value::Boolean(true)])
        })?;
        vo.set(name, f)?;
    }
    // The natives that cancel, each telling the lines' callbacks before
    // it answers (0x82278658).
    let add_cancel = |name: &str,
                      f: fn(&mut ScriptWorld, &Lua, &[Value]) -> mlua::Result<MultiValue>|
     -> mlua::Result<()> {
        let world = Rc::clone(world);
        let f = safe_function(lua, move |lua, args| {
            let args: Vec<Value> = args.into_iter().collect();
            let answer = f(&mut world.borrow_mut(), lua, &args);
            crate::vo::tell_owed(&world, lua);
            answer
        })?;
        vo.set(name, f)
    };
    add_cancel("CancelAll", crate::script_sound::vo_cancel_all)?;
    add_cancel("Cancel", |w, _, a| {
        let speaker = id(a.first()).filter(|&g| g != 0);
        let cue = match a.get(1) {
            Some(Value::String(s)) => Some(s.to_string_lossy()),
            _ => None,
        };
        let hush = w.vo.cancel(speaker, cue.as_deref());
        // As called, and what it stopped: a nil speaker (or one that is no
        // guid) is taken for the radio, which is ours to decide.
        let raw = |v: Option<&Value>| match v {
            None | Some(Value::Nil) => "nil".to_owned(),
            Some(Value::String(s)) => format!("{:?}", s.to_string_lossy()),
            Some(Value::Integer(i)) => i.to_string(),
            Some(v) => v.type_name().to_owned(),
        };
        let ids: Vec<u32> = hush
            .iter()
            .filter_map(|c| match c {
                Command::Hush(id) => Some(*id),
                _ => None,
            })
            .collect();
        w.printed.push(format!(
            "VO.Cancel({}, {}): speaker {speaker:?}, stops lines {ids:?}",
            raw(a.first()),
            raw(a.get(1))
        ));
        w.commands.extend(hush);
        // From the 360 code (0x82349230, 0x82277cc0): always true.
        values([Value::Boolean(true)])
    })?;
    // From the 360 code: the VO system keeps up to 32 (speaker, priority)
    // pairs. `VO.AddSequence(speaker, priority)` (0x82349690) adds one
    // and answers true; false when the list is full or the speaker
    // already holds one with a higher number than the new one. The
    // engine also starts the speaker's sequence then (0x822783b0, not
    // traced). `VO.RemoveSequence(speaker, priority)` (0x823497b0) takes
    // out that exact pair and answers whether it was there. Nil for bad
    // arguments.
    add(&vo, "AddSequence", |w, _, a| {
        let (Some(speaker), Some(priority)) = (id(a.first()), num(a.get(1))) else {
            return values([Value::Nil]);
        };
        let priority = priority as i32;
        let full = w.vo_sequences.len() >= VO_SEQUENCES;
        let outranked = w
            .vo_sequences
            .iter()
            .any(|&(s, p)| s == speaker && priority < p);
        if full || outranked {
            return values([Value::Boolean(false)]);
        }
        w.vo_sequences.push((speaker, priority));
        values([Value::Boolean(true)])
    })?;
    add(&vo, "RemoveSequence", |w, _, a| {
        let (Some(speaker), Some(priority)) = (id(a.first()), num(a.get(1))) else {
            return values([Value::Nil]);
        };
        let pair = (speaker, priority as i32);
        let Some(at) = w.vo_sequences.iter().position(|&p| p == pair) else {
            return values([Value::Boolean(false)]);
        };
        w.vo_sequences.swap_remove(at);
        values([Value::Boolean(true)])
    })?;
    // Priorities the sequences copy at load and compare: a new sequence
    // whose number is no higher than the running one's cuts it off, so the
    // most important is lowest. Only the order is known, not the values.
    for (i, name) in [
        "PRIORITY_CINEMATIC",
        "PRIORITY_BRIEFING",
        "PRIORITY_SCRIPTED_CONTRACT",
        "PRIORITY_SCRIPTED_BOUNTIES",
        "PRIORITY_SCRIPTED_FREEPLAY",
    ]
    .into_iter()
    .enumerate()
    {
        vo.set(name, i as i64)?;
    }

    // Developer switches: skip to a mission (off unless asked for), and
    // force a new game (off).
    install_ported(&lib, &add)?;
    let sys = lib("Sys")?;
    // The game shows its tutorial tips, unless the player turned them off.
    add(&sys, "TutorialsEnabled", |w, _, _| {
        values([Value::Boolean(!w.tutorials_off)])
    })?;
    add(&sys, "GetSkipMission", |w, lua, _| {
        values([match &w.skip_mission {
            Some(m) => Value::String(lua.create_string(m)?),
            None => Value::Nil,
        }])
    })?;
    // The bootstrap clears it (`""`) once it has taken it.
    add(&sys, "SetSkipMission", |w, _, args| {
        w.skip_mission = category(args.first()).filter(|m| !m.is_empty());
        values([])
    })?;
    add(&sys, "GetINIBriefing", |w, _, _| {
        values([Value::Boolean(w.skip_briefing)])
    })?;
    add(&sys, "GetForceNewGame", |_, _, _| values([Value::Nil]))?;
    // `WifMissionFlow.Autosave` asks this after a contract (with whether
    // a mission is on, the last contract, the time played and the share
    // of the game done): the game saves. From the 360 code (0x82345D70):
    // the four are kept for every save after to stamp into its record
    // ([`crate::save_record::AutosaveInfo`]).
    add(&sys, "RequestAutosave", |w, _, a| {
        let text = match a.get(1) {
            Some(Value::String(s)) => Some(s.to_string_lossy()),
            _ => None,
        };
        w.autosave_info = crate::save_record::AutosaveInfo::from_args(
            match a.first() {
                Some(Value::Boolean(b)) => Some(*b),
                _ => None,
            },
            text.as_deref(),
            num(a.get(2)),
            num(a.get(3)),
        );
        w.commands.push(Command::Save {
            slot: AUTOSAVE.into(),
        });
        values([])
    })?;
    add(&sys, "SubtitlesEnabled", |w, _, _| {
        values([Value::Boolean(!w.subtitles_off)])
    })?;
    // Guids print as their number.
    add(&sys, "StringToGuid", |_, _, a| {
        let g = match a.first() {
            Some(Value::String(s)) => {
                let text = s.to_string_lossy();
                let text = text.trim();
                match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => text.parse::<u32>().ok(),
                }
            }
            _ => None,
        };
        values([guid_value(g)])
    })?;
    // Scripts also call it bare.
    globals.raw_set("StringToGuid", sys.get::<Function>("StringToGuid")?)?;
    // `Sys.ToStringL` (0x82344170), the scripts' `tostring`: the
    // registration's Lua line keeps Lua's own as `_tostring` and puts this
    // in its place. Kept once, so a second install does not wrap it.
    if globals.raw_get::<Value>("_tostring")?.is_nil() {
        globals.raw_set("_tostring", globals.raw_get::<Value>("tostring")?)?;
    }
    let to_string_l = lua.create_function(|lua, args: MultiValue| to_string_l(lua, args))?;
    sys.raw_set("ToStringL", &to_string_l)?;
    globals.raw_set("tostring", to_string_l)?;
    add(&sys, "GuidToString", |_, lua, a| {
        // From the 360 code (0x82344660): "0x%08X"; nil for a bad argument.
        let Some(g) = id(a.first()) else {
            return values([Value::Nil]);
        };
        values([Value::String(lua.create_string(format!("0x{g:08X}"))?)])
    })?;
    add(&sys, "RequestGameState", |w, _, a| {
        if let Some(Value::String(s)) = a.first() {
            let state = s.to_string_lossy();
            w.enter_state(&state);
            w.commands.push(Command::GameState(state));
        }
        // From the 360 code (0x82344710): true.
        values([Value::Boolean(true)])
    })?;
    {
        use crate::script_flags as f;
        add(&sys, "IsFinalConfig", |w, _, _| {
            Ok(f::yes_no(
                f::getter(&w.sys_flags, "IsFinalConfig").unwrap_or(false),
            ))
        })?;
        add(&sys, "NoHud", |w, _, _| {
            Ok(f::yes_no(f::getter(&w.sys_flags, "NoHud").unwrap_or(false)))
        })?;
        add(&sys, "AutoLoad", |w, _, _| {
            Ok(f::yes_no(
                f::getter(&w.sys_flags, "AutoLoad").unwrap_or(false),
            ))
        })?;
        add(&sys, "DisableAssetPreload", |w, _, _| {
            Ok(f::yes_no(
                f::getter(&w.sys_flags, "DisableAssetPreload").unwrap_or(false),
            ))
        })?;
        add(&sys, "FinishedShell", |w, _, _| {
            Ok(f::yes_no(
                f::getter(&w.sys_flags, "FinishedShell").unwrap_or(false),
            ))
        })?;
        add(&sys, "GetINILoadLastSave", |w, _, _| {
            Ok(f::yes_no(
                f::getter(&w.sys_flags, "GetINILoadLastSave").unwrap_or(false),
            ))
        })?;
        add(&sys, "IsDemoMode", |w, _, _| {
            Ok(f::yes_no(
                f::getter(&w.sys_flags, "IsDemoMode").unwrap_or(false),
            ))
        })?;
        add(&sys, "PlayIntroMovies", |w, _, _| {
            Ok(f::yes_no(
                f::getter(&w.sys_flags, "PlayIntroMovies").unwrap_or(false),
            ))
        })?;
        add(&sys, "StartWithResources", |w, _, _| {
            Ok(f::yes_no(
                f::getter(&w.sys_flags, "StartWithResources").unwrap_or(false),
            ))
        })?;
        add(&sys, "YAxisInverted", |w, _, _| {
            Ok(f::yes_no(
                f::getter(&w.sys_flags, "YAxisInverted").unwrap_or(false),
            ))
        })?;
        add(&sys, "IsAutosaveEnabled", |w, _, _| {
            Ok(f::yes_no(
                f::getter(&w.sys_flags, "IsAutosaveEnabled").unwrap_or(false),
            ))
        })?;
        add(&sys, "RumbleEnabled", |w, _, _| {
            Ok(f::yes_no(
                f::getter(&w.sys_flags, "RumbleEnabled").unwrap_or(false),
            ))
        })?;
        add(&sys, "IsConfirmOnCircle", |w, _, _| {
            Ok(f::yes_no(
                f::getter(&w.sys_flags, "IsConfirmOnCircle").unwrap_or(false),
            ))
        })?;
        add(&sys, "ForceNextAutosave", |w, _, _| {
            w.sys_flags.force_next_autosave = true;
            values([])
        })?;
        add(&sys, "SetAutosaveEnabled", |w, _, a| {
            Ok(f::set_autosave(&mut w.sys_flags, a))
        })?;
        add(&sys, "HaveActiveProfile", |w, _, _| {
            Ok(f::yes_no(w.sys_flags.have_profile))
        })?;
        add(&sys, "IsGermanSKU", |w, _, _| {
            Ok(f::yes_no(w.sys_flags.german_sku))
        })?;
        use crate::script_time::{self as t, ClockKind};
        add(&sys, "MainTime", |w, _, _| {
            Ok(t::time(&w.clocks, ClockKind::Main))
        })?;
        add(&sys, "RealTime", |w, _, _| {
            Ok(t::time(&w.clocks, ClockKind::Real))
        })?;
        add(&sys, "MainTimeStamp", |w, lua, _| {
            t::stamp(lua, &w.clocks, ClockKind::Main)
        })?;
        add(&sys, "RealTimeStamp", |w, lua, _| {
            t::stamp(lua, &w.clocks, ClockKind::Real)
        })?;
        add(&sys, "TimeStampMark", |w, _, a| t::mark(&w.clocks, a))?;
        add(&sys, "TimeStampGetElapsed", |w, _, a| {
            t::elapsed(&w.clocks, a)
        })?;
        add(&sys, "Clock", |_, _, _| Ok(t::clock()))?;
        add(&sys, "DiffTime", |_, _, a| t::diff_time_native(a))?;
    }
    add(&sys, "GetIgnoreLayers", |_, lua, _| {
        values([Value::Table(lua.create_table()?)])
    })?;
    // The streaming budget the layer manager raises while it loads.
    {
        let mut w = world.borrow_mut();
        if w.asset_request_max == 0 {
            w.asset_request_max = 8;
        }
        if w.game_state.is_empty() {
            w.game_state = "Game".into();
        }
    }
    add(&sys, "GetAssetRequestMax", |w, _, _| {
        values([Value::Number(f64::from(w.asset_request_max))])
    })?;
    add(&sys, "SetAssetRequestMax", |w, _, a| {
        // From the 360 code (0x82344e60 -> 0x8230aa70): true, unless it
        // would leave fewer slots than requests under way (false, and
        // nothing changes); nil for no number. No request waits here
        // (loads are at once), so true.
        let Some(n) = num(a.first()) else {
            return values([Value::Nil]);
        };
        w.asset_request_max = n as u32;
        values([Value::Boolean(true)])
    })?;

    // `Math` is the math library under the name some scripts use; the
    // engine's own additions go on both (`script_math`, from the 360).
    lua.load(
        r#"
        local M = rawget(_G, "Math")
        if type(M) ~= "table" then
            M = {}
            rawset(_G, "Math", M)
        end
        for k, v in pairs(math) do
            if rawget(M, k) == nil then M[k] = v end
        end
        "#,
    )
    .set_name("=m2-math")
    .exec()?;
    crate::script_math::install(lua, Rc::default())?;

    // The engine's table helpers: `Table.Create(narray, nhash)` makes a
    // table with room reserved, `Table.InsertI(t, value, i)` stores at
    // an index (MrxGuiBase's Widget:GetChildren builds its list so).
    lua.load(
        r#"
        local T = rawget(_G, "Table")
        if type(T) ~= "table" or getmetatable(T) ~= nil then
            T = {}
            rawset(_G, "Table", T)
        end
        function T.Create() return {} end
        function T.InsertI(t, value, i)
            if i == nil then
                t[#t + 1] = value
            else
                t[i] = value
            end
        end
        "#,
    )
    .set_name("=m2-table")
    .exec()?;

    // The menus' widget library, which `MrxGuiBase` builds every screen
    // with. Nothing is drawn yet: widgets get ids and keep their child
    // lists (the HUD walks them), other queries answer zero, and
    // everything else does nothing, so menus and the end of a contract
    // run.
    lua.load(
        r#"
        local n = 0
        local children = {}
        local G = {}
        function G.GetWidgetChildren(id)
            local list, copy = children[id] or {}, {}
            for i, c in ipairs(list) do copy[i] = c end
            return copy, #copy
        end
        function G.AddWidgetChild(parent, child)
            local list = children[parent]
            if list then list[#list + 1] = child end
        end
        function G.SetWidgetChild(parent, index, child)
            local list = children[parent]
            if not list then return end
            if type(index) == "number" and index >= 1 and index <= #list then
                list[index] = child
            else
                list[#list + 1] = child
            end
        end
        function G.RemoveWidgetChild(parent, child)
            local list = children[parent]
            if not list then return end
            for i = #list, 1, -1 do
                if list[i] == child then table.remove(list, i) end
            end
        end
        function G.RemoveAllWidgetChildren(parent)
            if children[parent] then children[parent] = {} end
        end
        function G.DeleteWidget(id)
            children[id] = nil
        end
        setmetatable(G, { __index = function(t, k)
            local f
            if type(k) ~= "string" then
                return nil
            elseif k:sub(1, 6) == "Create" then
                f = function() n = n + 1; children[n] = {}; return n end
            elseif k:sub(1, 3) == "Get" then
                f = function() return 0, 0, 0, 0 end
            elseif k:sub(1, 2) == "Is" then
                f = function() return false end
            else
                f = function() end
            end
            rawset(t, k, f)
            return f
        end })
        rawset(_G, "_GuiInternal", G)
        "#,
    )
    .set_name("=m2-gui")
    .exec()?;
    // The widget store the HUD draws from replaces the stand-in above.
    crate::gui_runtime::install(lua)?;

    // Object filters: sets of objects scripts build (objects added or
    // excluded one by one, the players, a label) and hand to objectives
    // and events. Events read the same fields (see `events::objects`).
    //
    // From the 360 code: a filter keeps its entries in the order added,
    // each marked included or excluded (`AddObject` 823587B0 / 82359A58:
    // adding one already there only changes its mark). `UsePlayers(f)`
    // (82358AD8) adds the any-player wildcard `Player.GetAnyCharacter()`;
    // `false` or nil adds nothing (0x82308230 takes nil as false; only
    // an absent flag is true). The wildcards (0xf0000000 any player,
    // 0xf0000001 all players, since #507 what `GetAnyCharacter` and
    // `GetAllCharacters` answer) are entries like any other:
    // - `GetObjects(f [, excluded])` (823588F0, 82359D58) lists the
    //   entries, wildcards too, all of them without the flag, else the
    //   included (false) or the excluded (true) only; then, when a
    //   wildcard is among them, each player's character as included.
    // - `GetCoopPlayerGuid(f)` (82358ED8, 82359EE8) answers the first
    //   wildcard entry itself, else nothing.
    // - `Eval(f, g)` (82358E50, 82359860, 82359F80) looks from the last
    //   entry back: for a player's character a wildcard entry holds (all
    //   players: once each has been seen, so with one player at once); an
    //   entry equal to `g` holds when included. Then the label.
    lua.load(
        r#"
        local F = {}
        local meta = { __index = F }
        local function wild(g)
            return g == Player.GetAnyCharacter() or g == Player.GetAllCharacters()
        end
        local function has(f, g)
            for _, v in ipairs(f.objs) do if v == g then return true end end
            return false
        end
        local function ok(f) return type(f) == "table" and getmetatable(f) == meta end
        function F.Create() return setmetatable({ objs = {}, ex = {} }, meta) end
        function F.AddObject(f, g, exclude)
            if not ok(f) or g == nil then return end
            if not has(f, g) then f.objs[#f.objs + 1] = g end
            f.ex[g] = exclude and true or nil
        end
        -- The flag as the 360 reads it (0x82308230): a boolean or nil
        -- (false) is taken; only when none is passed at all is it true.
        -- `MrxTaskObjective.Activated` passes `bTgtPlayers`, nil for most
        -- objectives: no players then.
        function F.UsePlayers(f, ...)
            local on = true
            if select('#', ...) > 0 then on = (...) and true or false end
            if ok(f) and on then F.AddObject(f, Player.GetAnyCharacter()) end
        end
        function F.SetFilter(f, label) if ok(f) then f.label = label end end
        function F.RemoveObject(f, g)
            if not ok(f) then return end
            -- A list of them: each.
            if type(g) == "table" then
                for _, one in ipairs(g) do F.RemoveObject(f, one) end
                return
            end
            for i, v in ipairs(f.objs) do
                if v == g then table.remove(f.objs, i) f.ex[g] = nil return end
            end
        end
        -- A copy to change on its own (the release objective's targets
        -- still far from her, `MrxTaskObjectiveRelease`).
        function F.Copy(f)
            if not ok(f) then return F.Create() end
            local c = F.Create()
            for i, v in ipairs(f.objs) do c.objs[i] = v end
            for k, v in pairs(f.ex) do c.ex[k] = v end
            c.label = f.label
            return c
        end
        function F.GetObjects(f, excluded)
            local r = {}
            if not ok(f) then return r end
            local any = false
            for _, v in ipairs(f.objs) do
                any = any or wild(v)
                local out = f.ex[v] == true
                if excluded == nil or out == (excluded and true or false) then r[#r + 1] = v end
            end
            -- A label (`SetFilter`) lists nothing: it is only matched,
            -- object by object (`Eval`, the death events). SetFilter
            -- (8235A0E0) only keeps the label's hash. So a label objective
            -- (a bounty's `sTgtLabelFilter`) puts no targets on the radar
            -- or the map, and counts its kills as they come.
            if any and excluded ~= true then
                local p = Player.GetLocalCharacter()
                if p ~= nil then r[#r + 1] = p end
            end
            return r
        end
        function F.GetCoopPlayerGuid(f)
            if not ok(f) then return nil end
            for _, v in ipairs(f.objs) do if wild(v) then return v end end
            return nil
        end
        function F.Eval(f, g)
            if not ok(f) or g == nil then return false end
            local her = g == Player.GetLocalCharacter()
            for i = #f.objs, 1, -1 do
                local v = f.objs[i]
                if her and wild(v) then return true end
                if v == g then return not f.ex[v] end
            end
            return f.label ~= nil and Object.HasLabel(g, f.label) or false
        end
        ObjectFilter = F
        "#,
    )
    .set_name("=m2-objectfilter")
    .exec()?;

    // The templates the save's writer names.
    lua.globals().raw_set(
        SAVED_TEMPLATES,
        safe_function(lua, {
            let w = Rc::clone(world);
            move |lua, _| {
                let names = lua.create_table_from(w.borrow().saved_templates())?;
                Ok(MultiValue::from_vec(vec![Value::Table(names)]))
            }
        })?,
    )?;
    // The port's own name lookup (the HUD shims, tests): an object's name
    // as text, which the scripts' `Object.GetName` no longer gives.
    lua.globals().raw_set(
        OBJECT_NAME,
        safe_function(lua, {
            let w = Rc::clone(world);
            move |lua, args| {
                let name = args
                    .front()
                    .and_then(|v| id(Some(v)))
                    .and_then(|g| w.borrow().objects.get(&g).map(|o| o.name.clone()));
                Ok(MultiValue::from_vec(vec![match name {
                    Some(n) => Value::String(lua.create_string(&n)?),
                    None => Value::Nil,
                }]))
            }
        })?,
    )?;

    // The game's assert: logged, and the script carries on, as a release
    // build would.
    lua.globals().raw_set(
        "ASSERT",
        safe_function(lua, {
            let w = Rc::clone(world);
            move |_, args| {
                let args: Vec<Value> = args.into_iter().collect();
                let holds = !matches!(
                    args.first(),
                    None | Some(Value::Nil | Value::Boolean(false))
                );
                if !holds {
                    let what = match args.get(1) {
                        Some(Value::String(s)) => s.to_string_lossy(),
                        _ => String::new(),
                    };
                    w.borrow_mut()
                        .printed
                        .push(format!("ASSERT failed: {what}"));
                }
                Ok(MultiValue::new())
            }
        })?,
    )?;
    crate::hud::install(lua, world)?;
    crate::minimap_calls::install(lua, world)?;
    crate::layers::install(lua, world)?;
    // Last, so the port's own versions (`Debug.Printf`) stay.
    crate::script_noops::install(lua)?;
    Ok(())
}

/// The objects in play within `a`'s radius of its point (x, y, z,
/// radius) with any of the labels `with` and none of `without`, as a
/// list ([`ScriptWorld::place_of`]: a rider is where its vehicle is).
/// `Pg.FastCollect..`'s search over objects labelled `with` and none of
/// `without` ([`collect`]).
pub(crate) fn collect_labelled(
    w: &mut ScriptWorld,
    lua: &Lua,
    a: &[Value],
    with: &[&str],
    without: &[&str],
) -> mlua::Result<MultiValue> {
    collect(w, lua, a, with, without, false)
}

fn collect(
    w: &mut ScriptWorld,
    lua: &Lua,
    a: &[Value],
    with: &[&str],
    without: &[&str],
    living: bool,
) -> mlua::Result<MultiValue> {
    let (Some(x), Some(y), Some(z), Some(r)) =
        (num(a.first()), num(a.get(1)), num(a.get(2)), num(a.get(3)))
    else {
        return values([Value::Table(lua.create_table()?)]);
    };
    let hashes = |names: &[&str]| -> Vec<u32> {
        names
            .iter()
            .map(|n| m2_assets::name_hash(&n.to_ascii_lowercase()))
            .chain(names.iter().map(|n| m2_assets::name_hash(n)))
            .collect()
    };
    let (with, without) = (hashes(with), hashes(without));
    // Then the factions to keep, by name: `"China"`, or several joined
    // with `||` (an outpost's `"China||VZ"`); none keeps all.
    let factions: Vec<&str> = a
        .iter()
        .skip(4)
        .filter_map(|v| match v {
            Value::String(s) => Some(s.to_string_lossy()),
            _ => None,
        })
        .collect::<String>()
        .split("||")
        .filter_map(|f| {
            FACTIONS
                .into_iter()
                .find(|x| x.eq_ignore_ascii_case(f.trim()))
        })
        .collect();
    let mut found: Vec<u32> = w
        .objects
        .iter()
        .filter(|(_, o)| !o.hidden && (o.alive || !living))
        .filter(|(_, o)| {
            factions.is_empty() || o.faction_name().is_some_and(|f| factions.contains(&f))
        })
        .filter(|(_, o)| {
            let labels = o.all_labels();
            labels.iter().any(|l| with.contains(l)) && !labels.iter().any(|l| without.contains(l))
        })
        .filter_map(|(&g, _)| {
            let p = w.place_of(g)?;
            let d = ((p[0] - x).powi(2) + (p[1] - y).powi(2) + (p[2] - z).powi(2)).sqrt();
            (d <= r).then_some(g)
        })
        .collect();
    found.sort_unstable();
    let list = lua.create_table()?;
    for g in found {
        list.raw_push(guid_value(Some(g)))?;
    }
    values([Value::Table(list)])
}

/// A function that records `call` as a [`Command::Notify`].
/// The Lua frames calling the native being run, innermost first, one a
/// line: `name (source:line)`, from the 12 innermost (the port's wrapper
/// of the native left out).
fn call_stack(lua: &Lua) -> String {
    let mut out = Vec::new();
    for level in 1..=12 {
        let Some(frame) = lua.inspect_stack(level, |d| {
            let names = d.names();
            let source = d.source();
            let src = source.short_src.as_deref().unwrap_or("?");
            // The port's own wrapper of the native is not the scripts'.
            if src.contains("m2-wrap") {
                return None;
            }
            Some(format!(
                "{} ({}:{})",
                names.name.as_deref().unwrap_or("?"),
                src,
                d.current_line().map_or(-1, |l| l as i64)
            ))
        }) else {
            break;
        };
        out.extend(frame);
    }
    out.join(
        "
",
    )
}

fn notifier(lua: &Lua, world: &Shared, call: String) -> mlua::Result<Function> {
    let w = Rc::clone(world);
    safe_function(lua, move |_, _| {
        w.borrow_mut().commands.push(Command::Notify(call.clone()));
        Ok(MultiValue::new())
    })
}

/// A Lua integer as an `i64`: `mlua::Integer` is `i64` on 64-bit hosts and
/// `i32` on the 32-bit game target.
#[allow(
    clippy::useless_conversion,
    reason = "an identity conversion on 64-bit hosts, a widening one on i686"
)]
fn lua_int(i: mlua::Integer) -> i64 {
    i.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::script::ScriptHost;

    #[test]
    fn get_guid_by_name_is_a_global_too() {
        // OilCon002 tells the oil company to spare the van's driver this way.
        let host = ScriptHost::new().unwrap();
        let world = Shared::default();
        install(host.lua(), &world).unwrap();
        world
            .borrow_mut()
            .insert(0x40, Object::new("Van", [0.0; 3]));
        let same: bool = host
            .lua()
            .load("return GetGuidByName('Van') ~= nil and GetGuidByName('Van') == Pg.GetGuidByName('Van')")
            .eval()
            .unwrap();
        assert!(same);
    }

    #[test]
    fn by_name_finds_what_a_scan_finds_as_objects_come_go_and_are_renamed() {
        let mut w = ScriptWorld::default();
        w.insert(5, Object::new("Tower", [0.0; 3]));
        w.insert(3, Object::new("tower", [0.0; 3]));
        w.insert(9, Object::new("Gate", [0.0; 3]));
        // Any case; the least guid of those so named.
        assert_eq!(w.by_name("TOWER"), Some(3));
        assert_eq!(w.by_name("gate"), Some(9));
        assert_eq!(w.by_name("Bridge"), None);
        // Carried: left out.
        w.inventory.carried.insert(
            3,
            crate::inventory::Carried {
                owner: 9,
                template: 0,
                reserve: 0,
            },
        );
        assert_eq!(w.by_name("Tower"), Some(5));
        // Taken out of the map straight: the count moves.
        w.objects.remove(&5);
        assert_eq!(w.by_name("Tower"), None);
        // Renamed, as `Object.SetName` does it.
        w.objects.get_mut(&9).unwrap().name = "Bridge".to_owned();
        w.labels_changed();
        assert_eq!(w.by_name("Gate"), None);
        assert_eq!(w.by_name("bridge"), Some(9));
        // Come in straight, with the count moving.
        w.objects.insert(11, Object::new("Gate", [0.0; 3]));
        assert_eq!(w.by_name("Gate"), Some(11));
        // Through the world's own ways: taken in without a fresh read.
        w.insert(12, Object::new("Mill", [0.0; 3]));
        assert!(w.names_in_step());
        assert_eq!(w.by_name("mill"), Some(12));
        w.remove_object(11);
        assert!(w.names_in_step());
        assert_eq!(w.by_name("Gate"), None);
        w.edit_labels(12, |labels, _| labels.push("windmill".into()));
        assert!(w.names_in_step());
        assert_eq!(w.by_name("Mill"), Some(12));
        // Replaced under the same guid, by another name.
        w.insert(12, Object::new("Barn", [0.0; 3]));
        assert_eq!(w.by_name("Mill"), None);
        assert_eq!(w.by_name("barn"), Some(12));
    }

    fn setup() -> (ScriptHost, Shared) {
        let host = ScriptHost::new().unwrap();
        let world: Shared = Rc::default();
        {
            let mut w = world.borrow_mut();
            let mut hero = Object::new("Mattias", [10.0, 0.0, 5.0]);
            hero.player_controlled = true;
            w.insert(1, hero);
            w.player = Some(1);
            let mut jeep = Object::new("_global_veh_jeep 0x0001", [0.0, 0.0, 0.0]);
            jeep = jeep.with_labels(["Vehicle"]);
            w.insert(50, jeep);
            // The template database's templates the tests' scripts name.
            w.template_names = [
                "carbine",
                "grenade",
                "supply drop (gl)",
                "oc",
                "allied",
                "pmc",
            ]
            .map(String::from)
            .into();
        }
        install(host.lua(), &world).unwrap();
        (host, world)
    }

    #[test]
    fn the_camera_sees_what_is_in_front_within_its_view_and_range() {
        // Looking down +z, 60 degrees tall, twice as wide.
        let camera = Camera {
            eye: [0.0, 2.0, 0.0],
            forward: [0.0, 0.0, 1.0],
            fov_y: 60f32.to_radians(),
            aspect: 2.0,
            range: VISIBLE_RANGE,
        };
        assert!(camera.sees([0.0, 2.0, 50.0]));
        // Behind, beyond the range, above the top edge (tan 30 = 0.58).
        assert!(!camera.sees([0.0, 2.0, -50.0]));
        assert!(!camera.sees([0.0, 2.0, VISIBLE_RANGE + 1.0]));
        assert!(!camera.sees([0.0, 2.0 + 35.0, 50.0]));
        // Off to the side: within the wider sides (2 x 0.58), not past.
        assert!(camera.sees([50.0, 2.0, 50.0]));
        assert!(!camera.sees([-60.0, 2.0, 50.0]));
    }

    #[test]
    fn objects_are_visible_on_screen_unless_hidden_or_behind_something() {
        let (_host, world) = setup();
        let mut w = world.borrow_mut();
        // No camera fed yet: unknown.
        assert_eq!(w.is_visible(50), None);
        w.camera = Some(Camera {
            eye: [0.0, 2.0, -20.0],
            forward: [0.0, 0.0, 1.0],
            fov_y: 1.0,
            aspect: 16.0 / 9.0,
            range: VISIBLE_RANGE,
        });
        assert_eq!(w.is_visible(50), Some(true));
        assert_eq!(w.is_visible(999), Some(false));
        w.unseen.insert(50);
        assert_eq!(w.is_visible(50), Some(false));
        w.unseen.clear();
        // Hidden (`Object.SetVisible`), or put under the island.
        w.objects.get_mut(&50).unwrap().hidden = true;
        assert_eq!(w.is_visible(50), Some(false));
        w.objects.get_mut(&50).unwrap().hidden = false;
        w.objects.get_mut(&50).unwrap().position[1] = -40_000.0;
        assert_eq!(w.is_visible(50), Some(false));
    }

    #[test]
    fn objects_far_from_the_player_hibernate_and_wake_as_she_nears() {
        let (_host, world) = setup();
        let mut w = world.borrow_mut();
        w.update_hibernation_by(STILL);
        assert!(w.is_awake(50));
        // Without hibernation data: 1.2 x 100 m (`Hib_RadiusFor`).
        let far = HIBERNATION_DISTANCE * HIBERNATION_SCALE + 5.0;
        assert!((far - 125.0).abs() < 1e-3);
        // Just past the distance: still awake (the margin), then asleep.
        *w.objects.get_mut(&1).unwrap().position = [far, 0.0, 0.0];
        w.update_hibernation_by(STILL);
        assert!(w.is_awake(50));
        *w.objects.get_mut(&1).unwrap().position = [far + HIBERNATION_MARGIN, 0.0, 0.0];
        w.update_hibernation_by(STILL);
        assert!(!w.is_awake(50));
        // She keeps hers.
        assert!(w.is_awake(1));
        *w.objects.get_mut(&1).unwrap().position = [far - 10.0, 0.0, 0.0];
        w.update_hibernation_by(STILL);
        assert!(w.is_awake(50));
    }

    /// A clock that stands still, for [`ScriptWorld::update_hibernation_by`]:
    /// the wakes cost nothing, so all that are ready wake at once, however
    /// busy the machine running the tests is.
    const STILL: fn() -> f32 = || 0.0;

    /// The hibernation pass as it was before it tested the distance
    /// first, over a copy of the objects, kept to check the new one
    /// against.
    fn hibernation_as_before(
        w: &ScriptWorld,
        objects: &mut HashMap<u32, Object>,
        fresh: &[u32],
    ) -> Vec<u32> {
        let mut riders = Vec::new();
        let her = w.player.and_then(|p| objects.get(&p)).unwrap();
        let (at, riding) = (Vec3::from(her.position), *her.vehicle);
        for (g, o) in objects.iter_mut() {
            let wake = o.wake_radius();
            if o.vehicle.is_some() {
                riders.push(*g);
            }
            if Some(*g) == w.player
                || Some(*g) == riding
                || (FIRST_TEMPLATE..FIRST_SPAWNED).contains(g)
                || o.vehicle.is_some()
                || w.inventory.carried.contains_key(g)
                || fresh.contains(g)
            {
                continue;
            }
            let d = flat(Vec3::from(o.position), at);
            if *o.awake && d > wake + HIBERNATION_MARGIN {
                *o.awake = false;
            } else if !*o.awake && d <= wake {
                *o.awake = true;
            }
        }
        // Riders take their vehicle's state (the woken ones all fit in
        // the budget here): the chain's root, at most 8 links up and not
        // back round to the rider (a vehicle the changes below set riding
        // itself, or two riding each other, would loop for ever).
        for r in &riders {
            let mut root = *objects[r].vehicle;
            for _ in 0..8 {
                match root.and_then(|v| *objects.get(&v)?.vehicle) {
                    Some(v) if v != *r => root = Some(v),
                    _ => break,
                }
            }
            if let Some(awake) = root.and_then(|v| objects.get(&v)).map(|o| *o.awake) {
                *objects.get_mut(r).unwrap().awake = awake;
            }
        }
        riders
    }

    #[test]
    fn hibernation_wakes_and_sleeps_the_same_objects_as_before() {
        let (_host, world) = setup();
        let mut w = world.borrow_mut();
        // Objects at every distance, awake or not, some riding, some
        // templates, some just spawned, and her in a vehicle.
        let mut seed = 12345u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            seed >> 8
        };
        for i in 0..3000u32 {
            let g = match i % 7 {
                0 => FIRST_TEMPLATE + i,
                _ => 1000 + i,
            };
            let r = next() as f32 / (1 << 24) as f32;
            let mut o = Object::new(
                "thing",
                [r * 600.0 - 300.0, 0.0, (next() % 600) as f32 - 300.0],
            );
            *o.awake = next() % 2 == 0;
            if next() % 11 == 0 {
                *o.vehicle = Some(50);
            }
            if next() % 13 == 0 {
                *o.hibernation_distance = Some((next() % 400) as u16);
            }
            w.objects.insert(g, o);
        }
        *w.objects.get_mut(&1).unwrap().vehicle = Some(50);
        for step in 0..5 {
            w.fresh = (0..40).map(|i| 1000 + i * 37 + step).collect();
            let mut before = w.objects.clone();
            let fresh = w.fresh.clone();
            let mut riders = hibernation_as_before(&w, &mut before, &fresh);
            w.update_hibernation_by(STILL);
            riders.sort_unstable();
            assert_eq!(riders, w.riders, "step {step}");
            let changed = w
                .objects
                .iter()
                .filter(|(g, o)| o.awake != before[*g].awake)
                .count();
            assert_eq!(changed, 0, "step {step}");
            // Move her for the next round.
            w.objects.get_mut(&1).unwrap().position[0] += 90.0;
        }
    }

    // The budget by a clock of the test's own, 400 us on at each look: two
    // and no more of five near her wake in the first update, the rest in
    // the next, and none is lost.
    #[test]
    fn wakes_over_the_budget_wait_for_the_next_update() {
        let (_host, world) = setup();
        let mut w = world.borrow_mut();
        for g in 2000..2005 {
            let mut o = Object::new("thing", [5.0, 0.0, 5.0]);
            *o.awake = false;
            w.insert(g, o);
        }
        let reads = std::cell::Cell::new(0u16);
        let slow = || {
            reads.set(reads.get() + 1);
            f32::from(reads.get()) * 400.0
        };
        let awake = |w: &ScriptWorld| (2000..2005).filter(|&g| w.is_awake(g)).count();
        w.update_hibernation_by(slow);
        assert_eq!((awake(&w), w.wake_queue.len()), (2, 3));
        w.update_hibernation_by(slow);
        assert_eq!((awake(&w), w.wake_queue.len()), (5, 0));
    }

    // The compact list against the pass over every object while objects
    // move, wake, sleep, board and leave, come and go between updates,
    // through the world's methods and straight in the map.
    #[test]
    fn the_hibernation_list_follows_objects_moved_and_changed_between_updates() {
        let (_host, world) = setup();
        let mut w = world.borrow_mut();
        let mut seed = 777u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            seed >> 8
        };
        for i in 0..2000u32 {
            let g = if i % 9 == 0 {
                FIRST_TEMPLATE + i
            } else {
                2000 + i
            };
            let mut o = Object::new(
                "thing",
                [
                    (next() % 800) as f32 - 400.0,
                    0.0,
                    (next() % 800) as f32 - 400.0,
                ],
            );
            *o.awake = next() % 2 == 0;
            if next() % 17 == 0 {
                *o.vehicle = Some(50);
            }
            w.insert(g, o);
        }
        for step in 0..12u32 {
            // Changes between updates, picked from the guids in order (the
            // map's own order differs from run to run).
            let mut guids: Vec<u32> = w.objects.keys().copied().collect();
            guids.sort_unstable();
            for _ in 0..150 {
                let g = guids[next() as usize % guids.len()];
                let r = next();
                let Some(o) = w.objects.get_mut(&g) else {
                    continue;
                };
                match r % 6 {
                    0 => o.position[0] += (r % 300) as f32 - 150.0,
                    1 => o.position.set([(r % 700) as f32 - 350.0, 1.0, 20.0]),
                    2 => *o.awake = !*o.awake,
                    3 => *o.vehicle = if o.vehicle.is_some() { None } else { Some(50) },
                    4 => *o.hibernation_distance = Some((r % 300) as u16),
                    _ => o.position[1] += 1.0,
                }
            }
            match step % 4 {
                0 => {
                    let g = 9000 + step;
                    w.insert(g, Object::new("new", [(step * 40) as f32, 0.0, 0.0]));
                }
                1 => {
                    let g = guids[next() as usize % guids.len()];
                    w.take_object(g);
                }
                2 => {
                    // Straight in the map, past the world's methods.
                    let g = 9500 + step;
                    w.objects.insert(g, Object::new("direct", [5.0, 0.0, 5.0]));
                }
                _ => {
                    let g = guids[next() as usize % guids.len()];
                    w.objects.remove(&g);
                }
            }
            let mut before = w.objects.clone();
            let mut riders = hibernation_as_before(&w, &mut before, &[]);
            w.update_hibernation_by(STILL);
            riders.sort_unstable();
            assert_eq!(riders, w.riders, "step {step}");
            let differ: Vec<u32> = w
                .objects
                .iter()
                .filter(|(g, o)| o.awake != before[*g].awake)
                .map(|(g, _)| *g)
                .collect();
            assert!(differ.is_empty(), "step {step}: {differ:?}");
            w.objects.get_mut(&1).unwrap().position[2] += 60.0;
        }
    }

    // `Hib_CanWake` 0x8225A368: one whose components aren't ready stays
    // asleep, waiting, until they are (or the watchdog forces it).
    #[test]
    fn an_object_still_reading_its_model_waits_to_wake() {
        let (_host, world) = setup();
        let mut w = world.borrow_mut();
        let far = HIBERNATION_DISTANCE * HIBERNATION_SCALE + HIBERNATION_MARGIN + 5.0;
        *w.objects.get_mut(&1).unwrap().position = [far, 0.0, 0.0];
        w.update_hibernation_by(STILL);
        assert!(!w.is_awake(50));
        w.unready.insert(50);
        *w.objects.get_mut(&1).unwrap().position = [10.0, 0.0, 0.0];
        for _ in 0..3 {
            w.update_hibernation_by(STILL);
            assert!(!w.is_awake(50));
            assert!(w.wake_queue.is_pending(50));
        }
        w.unready.clear();
        w.update_hibernation_by(STILL);
        assert!(w.is_awake(50));
    }

    // The pass over every object for its template `Distance` runs only
    // once something has come since the last: a newcomer still gets its
    // own, whether it came through `insert` or straight into the map.
    #[test]
    fn a_newcomer_gets_its_template_distance_after_a_quiet_update() {
        let (_host, world) = setup();
        let mut w = world.borrow_mut();
        w.template_hibernation.insert("tower".into(), 250);
        w.template_hibernation.insert("mill".into(), 40);
        w.update_hibernation_by(STILL);
        w.update_hibernation_by(STILL);
        w.insert(80, Object::new("Tower", [0.0; 3]));
        w.update_hibernation_by(STILL);
        assert_eq!(w.objects[&80].hibernation_distance(), 250.0);
        w.objects.insert(81, Object::new("Mill", [0.0; 3]));
        w.update_hibernation_by(STILL);
        assert_eq!(w.objects[&81].hibernation_distance(), 40.0);
    }

    // The 360 looks the record up per object: a placed object's own
    // record is ahead of its template's.
    #[test]
    fn a_placed_objects_own_record_is_ahead_of_its_templates() {
        let (_host, world) = setup();
        let mut w = world.borrow_mut();
        let name = w.objects[&50].name.to_ascii_lowercase();
        w.template_hibernation.insert(name, 50);
        w.placed_hibernation.insert(50, 300);
        w.update_hibernation_by(STILL);
        assert_eq!(w.objects[&50].hibernation_distance(), 300.0);
        assert!((w.objects[&50].wake_radius() - 360.0).abs() < 1e-3);
    }

    #[test]
    fn a_scripts_hibernation_distance_is_kept_per_object_in_whole_metres() {
        // PmcCon004's APC drop: Object.SetHibernationDistance(apc, 300).
        let (host, world) = setup();
        let (before, set, after, other, missing, unknown): (f64, bool, f64, f64, bool, f64) = host
            .lua()
            .load(
                "local before = Object.GetHibernationDistance(50)
                 local set = Object.SetHibernationDistance(50, 300.9)
                 return before, set, Object.GetHibernationDistance(50),
                   Object.GetHibernationDistance(1),
                   Object.SetHibernationDistance(999, 300),
                   Object.GetHibernationDistance(999)",
            )
            .eval()
            .unwrap();
        // No hibernation data: -1 (0x82330DE0).
        assert_eq!(before, -1.0);
        // Cut to whole metres, for that object alone.
        assert!(set);
        assert_eq!(after, 300.0);
        assert_eq!(other, -1.0);
        // No such object: nothing kept, and -1 for its distance.
        assert!(!missing);
        assert_eq!(unknown, -1.0);
        // Kept in 16 bits, as the engine keeps it.
        assert_eq!(hibernation_metres(65_536.0 + 12.5), 12);
        assert_eq!(world.borrow().objects[&50].hibernation_distance, Some(300));
    }

    #[test]
    fn an_object_with_a_longer_hibernation_distance_stays_awake_further_off() {
        let (_host, world) = setup();
        let mut w = world.borrow_mut();
        *w.objects.get_mut(&50).unwrap().hibernation_distance = Some(300);
        let gone = HIBERNATION_DISTANCE * HIBERNATION_SCALE + HIBERNATION_MARGIN + 20.0;
        *w.objects.get_mut(&1).unwrap().position = [gone, 0.0, 0.0];
        w.update_hibernation_by(STILL);
        assert!(w.is_awake(50));
        // 1.2 x 300 = 360 m, flat: height doesn't count.
        *w.objects.get_mut(&1).unwrap().position = [359.0, 500.0, 0.0];
        w.update_hibernation_by(STILL);
        assert!(w.is_awake(50));
        *w.objects.get_mut(&1).unwrap().position = [360.0 + HIBERNATION_MARGIN + 1.0, 0.0, 0.0];
        w.update_hibernation_by(STILL);
        assert!(!w.is_awake(50));
        // It wakes at its own radius, not the usual one.
        *w.objects.get_mut(&1).unwrap().position = [355.0, 0.0, 0.0];
        w.update_hibernation_by(STILL);
        assert!(w.is_awake(50));
    }

    #[test]
    fn an_object_wakes_by_its_templates_distance_unless_the_scripts_set_one() {
        let (_host, world) = setup();
        let mut w = world.borrow_mut();
        w.template_hibernation.insert("thing".into(), 50);
        let mut o = Object::new("Thing", [0.0; 3]);
        *o.awake = false;
        w.objects.insert(7000, o.clone());
        w.objects.insert(7001, o);
        *w.objects.get_mut(&7001).unwrap().hibernation_distance = Some(200);
        // 1.2 x 50 = 60 m from her: the template's wakes, so does the
        // scripts' 240 m one.
        *w.objects.get_mut(&1).unwrap().position = [59.0, 0.0, 0.0];
        w.update_hibernation_by(STILL);
        assert!(w.is_awake(7000) && w.is_awake(7001));
        assert_eq!(w.objects[&7000].hibernation_distance(), 50.0);
        // Past 60 + 7: the template's sleeps; the scripts' holds.
        *w.objects.get_mut(&1).unwrap().position = [68.0, 0.0, 0.0];
        w.update_hibernation_by(STILL);
        assert!(!w.is_awake(7000) && w.is_awake(7001));
    }

    // Hib_UpdateFrame 0x8225AE18 and HibLink_OnAttach0..4: one coming in
    // reach waits in the queue and wakes; a rider and a carried weapon
    // take their parent's state, wherever they are.
    #[test]
    fn wakes_go_through_the_queue_and_attached_objects_follow_their_parent() {
        let (_host, world) = setup();
        let mut w = world.borrow_mut();
        let mut car = Object::new("car", [0.0; 3]);
        *car.hibernation_distance = Some(100);
        *car.awake = false;
        let mut rider = Object::new("rider", [500.0, 0.0, 0.0]);
        *rider.vehicle = Some(7100);
        *rider.awake = true;
        let gun = Object::new("gun", [900.0, 0.0, 0.0]);
        w.objects.insert(7100, car);
        w.objects.insert(7101, rider);
        w.objects.insert(7102, gun);
        w.inventory.carried.insert(
            7102,
            crate::inventory::Carried {
                owner: 7101,
                template: 0,
                reserve: 0,
            },
        );
        // She is far from the car: it sleeps, and so do its rider and his
        // gun, though she stands by them.
        *w.objects.get_mut(&1).unwrap().position = [900.0, 0.0, 0.0];
        w.update_hibernation_by(STILL);
        assert!(!w.is_awake(7100) && !w.is_awake(7101) && !w.is_awake(7102));
        // She comes within 120 m of the car: it wakes through the queue,
        // and they with it.
        *w.objects.get_mut(&1).unwrap().position = [110.0, 0.0, 0.0];
        w.update_hibernation_by(STILL);
        assert!(w.wake_queue.is_empty());
        assert!(w.is_awake(7100) && w.is_awake(7101) && w.is_awake(7102));
    }

    #[test]
    fn custom_events_go_nowhere_in_single_player() {
        // PmcCon004 tells a co-op partner to change the atmosphere; alone,
        // the engine sends nothing and answers true.
        let (host, world) = setup();
        world.borrow_mut().take_commands();
        let sent: bool = host
            .lua()
            .load("return Net.SendCustomEvent('PmcCon004', 4, {}, true)")
            .eval()
            .unwrap();
        assert!(sent);
        assert!(world.borrow_mut().take_commands().is_empty());
        assert!(host.take_calls().is_empty());
    }

    #[test]
    fn a_spawn_far_off_is_awake_when_the_scripts_next_look() {
        // VzaCon001's weapon drop: the helicopter starts about 190 m from
        // her, and the drop waits for it to be awake before sending it.
        let (_host, world) = setup();
        let mut w = world.borrow_mut();
        *w.objects.get_mut(&1).unwrap().position = [0.0; 3];
        let far = [0.0, 80.0, 175.0];
        let copter = w.spawn("Alouette3 Transport (VZA Intro) (Driver)".into(), far, 0.0);
        w.update_hibernation_by(STILL);
        assert!(w.is_awake(copter));
        // After that look it sleeps as anything that far off does.
        w.update_hibernation_by(STILL);
        assert!(!w.is_awake(copter));
    }

    #[test]
    fn open_gate_asks_the_game_to_open_it() {
        let (host, world) = setup();
        host.lua()
            .load(
                "Object.OpenGate(Pg.GetGuidByName('_global_veh_jeep 0x0001'))\n\
                 Object.OpenGate('_global_veh_jeep 0x0001')",
            )
            .exec()
            .unwrap();
        assert_eq!(
            world.borrow_mut().take_commands(),
            [Command::OpenGate(50), Command::OpenGate(50)]
        );
    }

    #[test]
    fn the_hqs_aim_mode_reaches_the_game() {
        let (host, world) = setup();
        host.lua()
            .load(
                "Player.SetAimMode(Player.GetLocalPlayer(), false)\n\
                 Player.SetAimMode(Player.GetLocalPlayer(), true)",
            )
            .exec()
            .unwrap();
        assert_eq!(
            world.borrow_mut().take_commands(),
            [Command::AimMode(false), Command::AimMode(true)]
        );
    }

    #[test]
    fn a_closed_junction_reaches_the_game_and_an_object_is_valid_or_not() {
        let (host, world) = setup();
        let (valid, nothing, number): (bool, bool, bool) = host
            .lua()
            .load(
                r#"
                local bridge = Sys.StringToGuid("568220")
                Pg.EnableIntersection(false, bridge)
                Pg.EnableIntersection(true, bridge)
                Pg.EnableIntersection(bridge)
                return Object.IsValid(bridge), Object.IsValid(nil), Object.IsValid("bridge")
                "#,
            )
            .eval()
            .unwrap();
        // It does not ask whether the object is in the world.
        assert!(valid && !nothing && !number);
        assert_eq!(
            world.borrow_mut().take_commands(),
            [
                Command::Intersection {
                    guid: 568220,
                    on: false
                },
                Command::Intersection {
                    guid: 568220,
                    on: true
                },
            ]
        );
    }

    #[test]
    fn spawner_tweaks_add_up_per_object_and_group() {
        let (host, world) = setup();
        host.lua()
            .load(
                r#"
                local tower = Sys.StringToGuid("70")
                -- As the dangerous building and GurJob020 do.
                Ai.TweakAttachedSpawners(tower, { SpawnerState = "on", SpawnList = "Spawnlist (VZ Balcony)" })
                Ai.TweakAttachedSpawnersInGroup(tower, "Ground", { SpawnList = "Spawnlist (VZ Ground)" })
                Ai.TweakAttachedSpawnersInGroup(tower, "ground", { SpawnerState = "off" })
                -- No such group: nothing happens.
                Ai.TweakAttachedSpawnersInGroup(tower, "cellar", { SpawnerState = "off" })
                -- Nothing the engine reads: no record is kept.
                Ai.TweakAttachedSpawners(Sys.StringToGuid("71"), { ActiveRadius = 100 })
                "#,
            )
            .exec()
            .unwrap();
        let mut w = world.borrow_mut();
        let record = w.spawner_records[&70].clone();
        assert!(record.off(1));
        assert_eq!(
            record.groups[1].spawn_list.as_deref(),
            Some("Spawnlist (VZ Ground)")
        );
        assert!(!record.off(2));
        assert_eq!(
            record.groups[2].spawn_list.as_deref(),
            Some("Spawnlist (VZ Balcony)")
        );
        assert!(!w.spawner_records.contains_key(&71));
        let told: Vec<(u32, bool)> = w
            .take_commands()
            .into_iter()
            .filter_map(|c| match c {
                Command::TweakSpawners { guid, record } => Some((guid, record.is_empty())),
                _ => None,
            })
            .collect();
        // Three calls for the tower, each with its record so far; the
        // fourth named no group; the other object's is told as empty.
        assert_eq!(told, [(70, false), (70, false), (70, false), (71, true)]);
    }

    #[test]
    fn tostring_is_to_string_l_and_lists_tables() {
        let (host, _world) = setup();
        let lua = host.lua();
        let got = |code: &str| -> String { lua.load(code).eval().unwrap() };
        assert_eq!(got("return Sys.ToStringL()"), "");
        assert_eq!(got("return tostring(12)"), "12");
        assert_eq!(got("return tostring(nil) .. tostring(true)"), "niltrue");
        assert_eq!(got("return tostring({})"), "(empty)");
        assert_eq!(got("return tostring({ 7 })"), "1 - 7\n");
        // Each pair goes in front of those before it, in `next` order.
        let want = got("T = { a = 1, b = { } } local s = '' \
             for k, v in pairs(T) do s = _tostring(k) .. ' - ' .. _tostring(v) .. '\\n' .. s end \
             return s");
        assert_eq!(got("return tostring(T)"), want);
        assert!(want.starts_with("a - 1\n") || want.starts_with("b - table: "));
        // Installing again keeps Lua's own as `_tostring`.
        install(lua, &_world).unwrap();
        assert_eq!(got("return tostring({ 7 })"), "1 - 7\n");
    }

    #[test]
    fn set_cash_and_set_fuel_keep_whole_numbers_and_skip_on_true() {
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            w.insert(1, Object::new("Mattias", [0.0; 3]));
            w.player = Some(1);
        }
        let (cash, fuel): (f64, f64) = host
            .lua()
            .load(
                r#"
                Player.SetCash(1500.9)
                Player.SetCash(99, true)
                Player.SetCash(98, false)
                Player.SetCash(97, 1)
                Player.SetFuel(120.7)
                Player.SetFuel(5, true)
                Player.AddFuel(2.9)
                Player.AddCash(-0.5)
                return Player.GetCash(), Player.GetFuel()
                "#,
            )
            .eval()
            .unwrap();
        // Truncated; only the boolean true keeps the old value (a number
        // reads as false).
        assert_eq!(cash, 97.0);
        assert_eq!(fuel, 122.0);
        let (cash, fuel): (f64, f64) = host
            .lua()
            .load("Player.SetCash(-3.7) Player.SetFuel(-1.5) return Player.GetCash(), Player.GetFuel()")
            .eval()
            .unwrap();
        // Toward zero; `SetCash` does not clamp (only `AddCash` does).
        assert_eq!((cash, fuel), (-3.0, -1.0));
    }

    #[test]
    fn the_shared_modules_calls_are_answered() {
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            w.cash = 1000.0;
            w.insert(70, Object::new("Near", [10.0, 0.0, 0.0]));
            w.insert(71, Object::new("Far", [500.0, 0.0, 0.0]));
        }
        let (near, tether, living, wrong, nobody): (i64, f64, bool, bool, bool) = host
            .lua()
            .load(
                r#"
                local g = Sys.StringToGuid
                Player.AddCash(250.9)
                Player.AddCash(-5000)
                Player.AddCash(40)
                local list = Pg.GetAwakeObjects(0, 0, 0, 100)
                local near = 0
                for _, o in pairs(list) do if o == g("70") then near = near + 1 end
                    if o == g("71") then near = near + 100 end end
                return near, Pg.GetTetherDiameterStart(),
                    Ai.LivingWorld({ AIGuid = g("70"), Attrib = "LivingWorldBehaviour", State = false }),
                    Ai.LivingWorld({ AIGuid = g("70"), Attrib = "Other", State = false }),
                    Ai.LivingWorld({ AIGuid = g("72"), Attrib = "LivingWorldBehaviour", State = false })
                "#,
            )
            .eval()
            .unwrap();
        // Within 100 m and awake: the near one, not the far one.
        assert_eq!(near, 1);
        assert_eq!(tether, 400.0);
        assert!(living && !wrong && !nobody);
        let mut w = world.borrow_mut();
        // 1000 + 250 (whole), then more taken than she has: none; + 40.
        assert_eq!(w.cash, 40.0);
        assert_eq!(
            w.take_commands(),
            [Command::LivingWorld {
                guid: 70,
                on: false
            }]
        );
    }

    #[test]
    fn gates_weapons_usable_vehicles_and_fuel_reach_the_game() {
        let (host, world) = setup();
        world.borrow_mut().fuel_capacity = Some(50.0);
        host.lua()
            .load(
                "Object.CloseGate('_global_veh_jeep 0x0001')\n\
                 Human.DisableWeapons(Player.GetLocalCharacter())\n\
                 Human.EnableWeapons(Player.GetLocalCharacter())\n\
                 Vehicle.Usable(Pg.GetGuidByName('_global_veh_jeep 0x0001'), false)\n\
                 Player.AddFuel(80)",
            )
            .exec()
            .unwrap();
        let mut w = world.borrow_mut();
        assert_eq!(
            w.take_commands(),
            [
                Command::CloseGate(50),
                Command::Weapons { guid: 1, on: false },
                Command::Weapons { guid: 1, on: true },
                Command::Usable {
                    guid: 50,
                    on: false
                },
                Command::AddFuel(80.0),
            ]
        );
        // Added whole: the engine doesn't hold it to the tanks' capacity
        // (the 360's `Player.AddFuel`).
        assert_eq!(w.objects[&1].fuel, 180.0);
    }

    #[test]
    fn oilcon001s_calls_reach_the_game() {
        let (host, world) = setup();
        world
            .borrow_mut()
            .insert(70, Object::new("OilCon001_Exec", [5.0, 0.0, 7.0]));
        let (hasty, nobody, anchored, bare, faded, hibernated, unknown): (
            bool,
            bool,
            bool,
            bool,
            Value,
            Value,
            Value,
        ) = host
            .lua()
            .load(
                r#"
                local exec = Sys.StringToGuid("70")
                Sound.CueAmbience("amb_oilcon001")
                Sound.StopAmbience("amb_oilcon001")
                return Ai.SetHaste(exec, 5), Ai.SetHaste(Sys.StringToGuid("71"), 1),
                    Ai.Anchor({ AIGuid = exec, AnchorRadius = 0 }),
                    Ai.Anchor({ AIGuid = exec }),
                    Object.FadeOut(exec, 1, true),
                    Object.IsHibernated(exec),
                    Object.IsHibernated(Sys.StringToGuid("71"))
                "#,
            )
            .eval()
            .unwrap();
        // Haste is held to 0..=2; no such AI, no haste.
        assert!(hasty && !nobody);
        // Anchored where it stands; without a radius, not at all.
        assert!(anchored && !bare);
        assert_eq!(faded, Value::Boolean(true));
        assert!(matches!(hibernated, Value::Boolean(_)));
        assert_eq!(unknown, Value::Nil);
        let commands = world.borrow_mut().take_commands();
        assert_eq!(
            commands,
            [
                Command::Ambience {
                    name: "amb_oilcon001".into(),
                    on: true
                },
                Command::Ambience {
                    name: "amb_oilcon001".into(),
                    on: false
                },
                Command::SetHaste {
                    guid: 70,
                    haste: 2.0
                },
                Command::Anchor {
                    guid: 70,
                    radius: 0.0,
                    target: None,
                    at: None
                },
                Command::FadeOut {
                    guid: 70,
                    seconds: 1.0,
                    flag: true
                },
            ]
        );
    }

    #[test]
    fn a_spawn_point_down_the_path_and_a_spawner_tweak_reach_the_game() {
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            w.insert(70, Object::new("OilCon001_Exec", [0.0, 0.0, 0.0]));
            w.paths.insert(90, vec![[0.0, 0.0, 0.0], [100.0, 0.0, 0.0]]);
        }
        let (found, x, y, z, heading, lost, bare): (bool, f64, f64, f64, f64, Value, Value) = host
            .lua()
            .load(
                r#"
                local g = Sys.StringToGuid
                Ai.TweakAttachedSpawners(g("70"),
                    { SpawnerState = "on", SpawnList = "Spawnlist (VZ Balcony)" })
                local found, x, y, z, heading = Pg.GetDistantSpawnPointOnPath(g("90"), g("70"), 0, 60)
                -- A path the game doesn't know: false alone.
                local lost, more = Pg.GetDistantSpawnPointOnPath(g("91"), g("70"), 0, 60)
                assert(more == nil)
                return found, x, y, z, heading, lost, (Pg.GetDistantSpawnPointOnPath(g("90")))
                "#,
            )
            .eval()
            .unwrap();
        assert!(found);
        assert!((x - 60.0).abs() < 1e-3 && y == 0.0 && z.abs() < 1e-3);
        assert!((heading - 90.0).abs() < 1e-3);
        assert_eq!(lost, Value::Boolean(false));
        assert_eq!(bare, Value::Nil);
        // Every group on, from the balcony's list.
        let mut on_from_the_balcony = crate::spawner_tweak::SpawnerRecord::default();
        on_from_the_balcony.merge(
            None,
            &crate::spawner_tweak::GroupTweak {
                state: Some(1),
                spawn_list: Some("Spawnlist (VZ Balcony)".into()),
                ..Default::default()
            },
        );
        let mut w = world.borrow_mut();
        assert_eq!(
            w.take_commands(),
            [Command::TweakSpawners {
                guid: 70,
                record: Box::new(on_from_the_balcony.clone()),
            }]
        );
        assert_eq!(w.spawner_records[&70], on_from_the_balcony);
    }

    #[test]
    fn the_oil_contracts_questions_are_answered() {
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            w.insert(70, Object::new("OilCon003_Truck", [5.0, 0.0, 7.0]));
            w.speeds.insert(70, 12.5);
            w.insert(71, Object::new("OilCon003_Parked", [9.0, 0.0, 7.0]));
        }
        let (moving, parked, nothing, coop, unseen, no_object): (
            f64,
            f64,
            Value,
            bool,
            Value,
            Value,
        ) = host
            .lua()
            .load(
                r#"
                local g = Sys.StringToGuid
                return Object.GetVelocity(g("70")), Object.GetVelocity(g("71")),
                    (Object.GetVelocity(g("72"))), Player.IsCoopMultiplayer(),
                    Object.IsVisible(g("72")), (Object.IsVisible())
                "#,
            )
            .eval()
            .unwrap();
        // A speed, not a vector; at rest, 0; no such object, nothing.
        assert_eq!((moving, parked), (12.5, 0.0));
        assert_eq!(nothing, Value::Nil);
        assert!(!coop);
        // Not in play: not visible. No object named: nothing.
        assert_eq!(unseen, Value::Boolean(false));
        assert_eq!(no_object, Value::Nil);
    }

    #[test]
    fn usable_answers_whether_it_was_handed_a_vehicle() {
        let (host, world) = setup();
        let (set, none, bare): (Value, Value, Value) = host
            .lua()
            .load(
                "local jeep = Pg.GetGuidByName('_global_veh_jeep 0x0001')\n\
                 return Vehicle.Usable(jeep, true), Vehicle.Usable(nil, false), \
                 (Vehicle.Usable(jeep))",
            )
            .eval()
            .unwrap();
        assert_eq!(set, Value::Boolean(true));
        assert_eq!(none, Value::Boolean(false));
        // A vehicle and nothing to set it to: nothing done, nothing given.
        assert_eq!(bare, Value::Nil);
        assert_eq!(
            world.borrow_mut().take_commands(),
            [Command::Usable { guid: 50, on: true }]
        );
    }

    #[test]
    fn the_scripts_radio_playlists_are_kept_by_name_hash() {
        let (host, world) = setup();
        host.lua()
            .load(
                "Sound.AddMusicSourcePlaylist('mu_src_radio', 0)\n\
                 Sound.AddCueToMusicSourcePlaylist('mu_src_radio', 'MU_SRC_PMC_HQ_01')\n\
                 Sound.AddCueToMusicSourcePlaylist('mu_src_radio', 'MU_SRC_PMC_HQ_02')\n\
                 Sound.AddMusicSourcePlaylist('mu_src_civ', 0)\n\
                 Sound.AddCueToMusicSourcePlaylist('mu_src_civ', 'mu_src_civ')\n\
                 Sound.ClearMusicSourcePlaylist('mu_src_civ')",
            )
            .exec()
            .unwrap();
        let w = world.borrow();
        assert_eq!(
            w.music.playlist(m2_assets::name_hash("mu_src_radio")),
            ["MU_SRC_PMC_HQ_01", "MU_SRC_PMC_HQ_02"]
        );
        assert!(
            w.music
                .playlist(m2_assets::name_hash("mu_src_civ"))
                .is_empty()
        );
        assert!(w.music.playlist(0x1234).is_empty());
    }
    #[test]
    fn the_scripts_pursuit_calls_reach_the_game_and_read_back_their_level() {
        let (host, world) = setup();
        let run = |code: &str| host.lua().load(code).exec().unwrap();
        run("Pg.SetPursuitLevelTimes(120, 300)\n\
             __before = Pg.GetPursuitState().Level\n\
             Pg.SetPursuit(Pg.GetGuidByName('OC'), 1, true)\n\
             __one = Pg.GetPursuitState().Level\n\
             Pg.SetPursuit(Pg.GetGuidByName('OC'), 3, true)\n\
             Pg.LockPursuit(Pg.GetGuidByName('Allied'), 2)\n\
             Pg.ClearPursuitLock(true)\n\
             __after = Pg.GetPursuitState().Level");
        let g = host.lua().globals();
        assert_eq!(g.get::<i64>("__before").unwrap(), 0);
        assert_eq!(g.get::<i64>("__one").unwrap(), 1);
        assert_eq!(g.get::<i64>("__after").unwrap(), 0);
        let pursuit = |faction: &str, seconds| Command::Pursuit {
            faction: faction.into(),
            seconds,
        };
        assert_eq!(
            world.borrow_mut().take_commands(),
            [
                // The clock's start for each level (0x822384C0): level 1
                // at half the first time (60), level 3 at the middle of
                // the second and the most (500), no more than the second
                // plus 100.
                pursuit("oc", Some(60.0)),
                pursuit("oc", Some(400.0)),
                pursuit("allied", None),
                Command::PursuitClear,
            ]
        );
    }

    // The scripts' adjustments (0x82339498, 0x82339668 and the clock's
    // level and seconds steps): with level times 120 and 300 and at most
    // 700 s, levels start at 60, 210 and 400 s.
    #[test]
    fn the_scripts_adjust_the_pursuit_as_the_360_does() {
        let (host, world) = setup();
        let run = |code: &str| host.lua().load(code).exec().unwrap();
        run("Pg.SetPursuitLevelTimes(120, 300)\n\
             oc, allied = Pg.GetGuidByName('OC'), Pg.GetGuidByName('Allied')\n\
             Pg.SetPursuit(oc, 1, true)\n\
             function at() local s = Pg.GetPursuitState() return s.Level, s.SecondsLeft end\n\
             __up = Pg.AdjustPursuitLevel(1, false)\n\
             __l2, __s2 = at()\n\
             Pg.AdjustPursuitTimer(200, false)\n\
             __l3, __s3 = at()\n\
             __other = Pg.AdjustPursuitLevel(1, false, allied)\n\
             Pg.AdjustPursuitTimer(-350, false)\n\
             __l4, __s4 = at()\n\
             Pg.SetMaxPursuitLevel(1)\n\
             __l5 = at()\n\
             Pg.AdjustPursuitLevel(-1, false)\n\
             __l6 = at()\n\
             __none = Pg.AdjustPursuitLevel(0, false)\n\
             Pg.SetMaxPursuitLevel(3)\n\
             Pg.AdjustPursuitLevel(2, true, oc)\n\
             __l7 = at()\n\
             Pg.ClearPursuitLock(true)\n\
             Pg.AdjustPursuitLevel(2, true, allied)\n\
             __l8 = at()\n\
             Pg.LockPursuit(oc, 1)\n\
             __locked = Pg.AdjustPursuitLevel(1, false)");
        let g = host.lua().globals();
        let int = |k: &str| g.get::<i64>(k).unwrap();
        assert!(g.get::<bool>("__up").unwrap());
        assert_eq!((int("__l2"), int("__s2")), (2, 210));
        // 410 s make level 3: a level up, its seconds where it starts.
        assert_eq!((int("__l3"), int("__s3")), (3, 400));
        assert!(!g.get::<bool>("__other").unwrap());
        // 50 s make level 1: a level down, to where level 2 starts, which
        // makes level 2.
        assert_eq!((int("__l4"), int("__s4")), (2, 210));
        assert_eq!(int("__l5"), 1);
        assert_eq!(int("__l6"), 0);
        assert!(g.get::<Value>("__none").unwrap().is_nil());
        assert_eq!(int("__l7"), 2);
        // The Allies, the first faction, are never started this way.
        assert_eq!(int("__l8"), 0);
        assert!(!g.get::<bool>("__locked").unwrap());
        drop(world);
    }

    // A custom pursuit holds its level and ends with its seconds; with
    // none it is locked at 100 s (0x8223A4F8, 0x82238020).
    #[test]
    fn a_custom_pursuit_keeps_its_level_and_ends_with_its_seconds() {
        let mut c = PursuitClock::default();
        c.start_custom(Some(7), Some(3));
        assert_eq!((c.level, c.seconds, c.locked), (1, 3, false));
        c.level_up();
        c.add_seconds(600);
        assert_eq!(c.level, 1);
        assert!(!c.set(7, 2, true));
        c.take_seconds(600);
        c.step(1.0);
        assert!(!c.active && !c.custom);
        c.start_custom(Some(7), None);
        assert_eq!((c.seconds, c.locked), (100, true));
        c.step(200.0);
        assert!(c.active);
        c.clear_custom();
        assert!(!c.active);
    }

    // A custom pursuit's table as the 360 reads it (0x8233A458,
    // 0x8233A320, 0x8233A118, 0x8223A4F8): lists by her state and kind,
    // counts replacing one another, unknown states and kinds skipped, and
    // nothing started without a count or a template.
    #[test]
    fn a_custom_pursuit_keeps_its_own_lists_by_her_state_and_kind() {
        let (host, world) = setup();
        let run = |code: &str| host.lua().load(code).exec().unwrap();
        let vz = world.borrow_mut().template("VZ");
        host.lua().globals().set("vz", vz).unwrap();
        run("Pg.SetCustomPursuit(vz, -1, {\
               {'Driving', {{'Car', 'M151', 1}, {'Plane', 'X', 4}}, {{'Car', 2}, {'Car', 3}}},\
               {'offroad', {{'Car', 'M151', 2}, {'Tank', 'T', 1}}, {{'Car', 2}, {'Tank', 0}}},\
               {'Swimming', {{'Car', 'M151', 9}}, {{'Car', 9}}}})");
        {
            let w = world.borrow();
            let c = w.pursuit.custom.as_ref().expect("started");
            let (driving, offroad) = (5, 3);
            assert_eq!(c.wanted(driving, 1), 3);
            assert_eq!(c.wanted(offroad, 1), 2);
            assert_eq!(c.wanted(offroad, 2), 0);
            assert_eq!(c.lists[driving][1], ["M151"]);
            assert_eq!(c.lists[offroad][1], ["M151", "M151"]);
            assert_eq!(c.lists[offroad][2], ["T"]);
            assert!(c.lists.iter().flatten().map(Vec::len).sum::<usize>() == 4);
            assert!(w.pursuit.clock.custom && w.pursuit.clock.locked);
            assert_eq!(w.pursuit.custom_serial, 1);
        }
        // No count: nothing starts, and the one under way has ended.
        run("Pg.SetCustomPursuit(vz, -1, {{'Driving', {{'Car', 'M151', 1}}, {}}})");
        {
            let w = world.borrow();
            assert!(w.pursuit.custom.is_none() && !w.pursuit.clock.active);
        }
        // No template: nothing starts either.
        run("Pg.SetCustomPursuit(vz, -1, {{'Driving', {}, {{'Car', 1}}}})");
        assert!(world.borrow().pursuit.custom.is_none());
        run("Pg.SetCustomPursuit(vz, 30, {{'Stopped', {{'Boat', 'B', 1}}, {{'Boat', 1}}}})");
        assert_eq!(world.borrow().pursuit.custom_serial, 2);
        run("Pg.ClearCustomPursuit()");
        let w = world.borrow();
        assert!(w.pursuit.custom.is_none() && !w.pursuit.clock.active);
    }

    // The restrictions' three groups (0x82339B88, 0x82339BF8,
    // 0x82339D18, 0x82239F58) as the send reads them (0x822371F8).
    #[test]
    fn restrictions_hold_back_what_a_pursuit_sends() {
        let mut r = PursuitRestrictions::default();
        let vz = pursuit_faction("VZ");
        assert_eq!(vz, Some(5));
        assert!(r.sends(vz, pursuit_kind("Heli").unwrap()));
        r.kind(pursuit_kind("Tank").unwrap(), 1);
        assert!(!r.sends(vz, 2) && r.sends(vz, 1));
        r.faction(3, -1);
        assert!(!r.sends(vz, 1) && r.sends(Some(3), 1));
        r.clear(false, true, false);
        assert!(r.sends(vz, 1) && !r.sends(vz, 2));
        r.all = true;
        assert!(!r.sends(None, 0));
        r.clear(true, true, true);
        assert_eq!(r, PursuitRestrictions::default());
    }

    // The faction manager's `IncrementPursuit`: a level, then 5 s, which
    // leave level 1 (`Threat1`) for 5 s; the clock as the 360's.
    #[test]
    fn the_engines_pursuit_runs_by_its_seconds_as_the_360s() {
        let (host, world) = setup();
        let run = |code: &str| host.lua().load(code).exec().unwrap();
        run("Pg.SetPursuitLevelTimes(120, 300)\n\
             local oc = Pg.GetGuidByName('OC')\n\
             Pg.SetPursuit(oc, 2, true)\n\
             __two = Pg.GetPursuitState().Level\n\
             Pg.SetPursuitSeconds(oc, 5, true)\n\
             local s = Pg.GetPursuitState()\n\
             __one, __left, __active = s.Level, s.SecondsLeft, s.Active");
        let g = host.lua().globals();
        assert_eq!(g.get::<i64>("__two").unwrap(), 2);
        assert_eq!(g.get::<i64>("__one").unwrap(), 1);
        assert_eq!(g.get::<i64>("__left").unwrap(), 5);
        assert!(g.get::<bool>("__active").unwrap());
        let mut c = world.borrow().pursuit.clock;
        c.step(4.5);
        assert!(c.active && c.seconds == 1);
        c.step(1.0);
        assert!(!c.active);
        assert_eq!(c.shown_level(), 0);
        // Level 3 starts at the second time plus 100 at most, and drops a
        // level as its seconds fall under the second time.
        let oc = 1;
        assert!(c.set(oc, 3, false));
        assert_eq!((c.level, c.seconds), (2, 400));
        assert!(!c.set(oc, 1, false), "kept unless forced");
        c.step(101.0);
        assert_eq!((c.level, c.seconds), (1, 210));
        c.lock(oc, 1);
        c.step(1000.0);
        assert!(c.active && c.level == 0);
    }

    #[test]
    fn the_scripts_turn_the_grapple_on_and_hear_whether_she_grapples() {
        let (host, world) = setup();
        let lua = host.lua();
        // As the mechanic's joining does (01a266d2), then the HQ's checks.
        lua.load("Player.SetGrappleEnabled(Player.GetAnyCharacter(), true)")
            .exec()
            .unwrap();
        assert!(world.borrow().grapple_enabled);
        let ask = "return Human.IsGrappling(Player.GetLocalCharacter())";
        assert!(!lua.load(ask).eval::<bool>().unwrap());
        world.borrow_mut().grappling = true;
        assert!(lua.load(ask).eval::<bool>().unwrap());
        lua.load("Player.SetGrappleEnabled(Player.GetAnyCharacter(), false)")
            .exec()
            .unwrap();
        assert!(!world.borrow().grapple_enabled);
    }

    #[test]
    fn the_wardrobe_dresses_her_and_briefing_clips_reach_the_game() {
        let (host, world) = setup();
        let lua = host.lua();
        // WifPmcInterior._CompleteChangeOutfit's calls, then a briefing
        // frame's clip for the player.
        let before: f64 = lua
            .load("return Player.GetProfileCostume()")
            .eval()
            .unwrap();
        lua.load(
            "Player.SetProfileCostume(3)\n\
             Player.SetOutfit(Player.GetLocalCharacter(), 'pmc_hum_jen_v2')\n\
             Human.PlayRawAnimation(Player.GetLocalCharacter(), \
                'ALL01_Contract_Briefing_Jennifer', false, false, -1, true, true)",
        )
        .exec()
        .unwrap();
        let after: f64 = lua
            .load("return Player.GetProfileCostume()")
            .eval()
            .unwrap();
        assert_eq!((before, after), (0.0, 3.0));
        assert_eq!(
            world.borrow_mut().take_commands(),
            [
                Command::Outfit {
                    guid: 1,
                    model: "pmc_hum_jen_v2".into()
                },
                Command::RawClip {
                    guid: 1,
                    clip: "ALL01_Contract_Briefing_Jennifer".into(),
                    driven: true
                },
            ]
        );
    }

    /// The scripts' own calls: only a briefing's frame has the clip's root
    /// drive its actor. An argument left out doesn't hold up the rest
    /// (0x82324C60).
    #[test]
    fn only_a_briefings_frames_drive_their_actor_by_the_clips_root() {
        let (host, world) = setup();
        for (rest, want) in [
            (", false, false, -1, true, true", true),
            (", true, true, 0.5, false, true", false),
            (", true", false),
            ("", false),
            (", false, false, true", true),
            // A nil is taken as a boolean, false (0x82308230).
            (", nil, nil, -1, true", true),
            (", nil, nil, -1, nil, true", false),
        ] {
            host.lua()
                .load(format!(
                    "Human.PlayRawAnimation(Player.GetLocalCharacter(), 'clip'{rest})"
                ))
                .exec()
                .unwrap();
            let told = world.borrow_mut().take_commands();
            assert!(
                matches!(told[..], [Command::RawClip { driven, .. }] if driven == want),
                "{rest}: {told:?}"
            );
        }
    }

    #[test]
    fn set_transform_to_object_puts_one_where_another_stands() {
        // The HQ's briefing: the hero to `..._BriefingLoc_Hero1`, by guid
        // or by name; a hardpoint the game reported goes over the origin.
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            let mut spot = Object::new(
                "PmcInterior_StarterFiona_BriefingLoc_Hero1",
                [3.0, 4.0, 5.0],
            );
            spot.yaw = 1.5;
            w.insert(60, spot);
            w.hijack
                .set_hardpoint(50, m2_assets::name_hash("hp_seat"), [7.0, 8.0, 9.0]);
        }
        host.lua()
            .load(
                "Object.SetTransformToObject(Player.GetLocalCharacter(), \
                 'PmcInterior_StarterFiona_BriefingLoc_Hero1')",
            )
            .exec()
            .unwrap();
        {
            let mut w = world.borrow_mut();
            assert_eq!(w.objects[&1].position, [3.0, 4.0, 5.0]);
            assert_eq!(w.objects[&1].yaw, 1.5);
            assert_eq!(
                w.take_commands(),
                [
                    Command::Move {
                        guid: 1,
                        position: [3.0, 4.0, 5.0]
                    },
                    Command::Turn { guid: 1, yaw: 1.5 }
                ]
            );
        }
        host.lua()
            .load(
                "Object.SetTransformToObject(Player.GetLocalCharacter(), \
                 Pg.GetGuidByName('_global_veh_jeep 0x0001'), 'hp_seat')",
            )
            .exec()
            .unwrap();
        assert_eq!(world.borrow().objects[&1].position, [7.0, 8.0, 9.0]);
    }

    /// An HQ briefing puts its two actors on hardpoints of the set, each
    /// turned its own way. Before, both faced as the set did.
    #[test]
    fn one_put_on_a_hardpoint_faces_as_the_hardpoint_does() {
        let (host, world) = setup();
        let (player, seat) = (
            m2_assets::name_hash("hp_oc02_player"),
            m2_assets::name_hash("hp_seat"),
        );
        {
            let mut w = world.borrow_mut();
            w.objects.get_mut(&50).unwrap().yaw = 0.25;
            w.hijack.set_hardpoint(50, player, [7.0, 8.0, 9.0]);
            w.hijack.set_hardpoint_yaw(50, player, Some(1.75));
            w.hijack.set_hardpoint(50, seat, [1.0, 2.0, 3.0]);
        }
        let put =
            |name: &str| {
                host.lua()
                    .load(format!("Object.SetTransformToObject(1, 50, '{name}')"))
                    .exec()
                    .unwrap();
                let mut w = world.borrow_mut();
                assert!(w.take_commands().iter().any(
                    |c| matches!(c, Command::Turn { guid: 1, yaw } if *yaw == w.objects[&1].yaw)
                ));
                (*w.objects[&1].position, w.objects[&1].yaw)
            };
        assert_eq!(put("hp_oc02_player"), ([7.0, 8.0, 9.0], 1.75));
        // A hardpoint whose heading the game has not said, and none.
        assert_eq!(put("hp_seat"), ([1.0, 2.0, 3.0], 0.25));
        assert_eq!(put("hp_nowhere").1, 0.25);
    }

    /// A contract's cancel is logged with the scripts' frames above it,
    /// so the log says which mission rule cancelled it.
    #[test]
    fn a_cancel_records_where_the_scripts_called_it() {
        let (host, world) = setup();
        host.lua()
            .load(
                r#"
                function Contract_Cancel() Pg.ContractCancelled() end
                function TimerRanOut() Contract_Cancel() end
                TimerRanOut()
                "#,
            )
            .exec()
            .unwrap();
        let w = world.borrow();
        assert_eq!(w.cancelled_from.len(), 1);
        let frames: Vec<&str> = w.cancelled_from[0].lines().collect();
        assert!(frames[0].starts_with("Contract_Cancel ("), "{frames:?}");
        assert!(frames[1].starts_with("TimerRanOut ("), "{frames:?}");
        assert!(
            w.commands
                .contains(&Command::Notify("Pg.ContractCancelled".into()))
        );
    }

    #[test]
    fn scripts_read_and_change_the_world() {
        let (host, world) = setup();
        let (x, name, alive): (f64, String, bool) = host
            .lua()
            .load(
                r#"
                local hero = Player.GetLocalCharacter()
                local x, y, z = Object.GetPosition(hero)
                local jeep = Pg.GetGuidByName("_global_veh_jeep 0x0001")
                Object.SetPosition(jeep, x + 1, y, z)
                Debug.Printf("jeep ", "moved")
                return x, __m2_object_name(jeep), Object.IsAlive(jeep) and Object.HasLabel(jeep, "Vehicle")
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(
            (x, name.as_str(), alive),
            (10.0, "_global_veh_jeep 0x0001", true)
        );
        let mut w = world.borrow_mut();
        assert_eq!(
            w.take_commands(),
            [Command::Move {
                guid: 50,
                position: [11.0, 0.0, 5.0]
            }]
        );
        assert_eq!(w.printed, ["jeep moved"]);
    }

    #[test]
    fn the_shell_and_post_processing_calls_answer_as_the_360_ones() {
        let (host, world) = setup();
        let (name, set, bad, a, b): (String, bool, usize, f64, f64) = host
            .lua()
            .load(
                r#"
                local before = Sys.GetLevelName()
                local set = Sys.SetLevelName("vz_island")
                Graphics.Bloom.SetThreshold(0.8)
                local bad = select('#', Graphics.Contrast.SetLimit())
                local a, b = Sys.GetVersion()
                return before .. " " .. Sys.GetLevelName(), set, bad, a, b
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(
            (name.as_str(), set, bad, a, b),
            ("vz vz_island", true, 1, 100000.0, 100000.0)
        );
        assert_eq!(world.borrow().shell.bloom_threshold, Some(0.8));
    }

    #[test]
    fn the_sound_settings_and_vo_calls_answer_as_the_360_ones() {
        let (host, world) = setup();
        let (vol, unset, bad, cancelled, paused, profile, sku): (
            f32,
            f32,
            usize,
            bool,
            bool,
            bool,
            bool,
        ) = host
            .lua()
            .load(
                r#"
                Sound.SetCategoryVolume("music", 0.5)
                return Sound.GetCategoryVolume("music"), Sound.GetCategoryPitch("music"),
                    select('#', Sound.SetCategoryVolume("music")),
                    VO.CancelAll(), VO.Unpause(), Sys.HaveActiveProfile(), Sys.IsGermanSKU()
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(
            (vol, unset, bad, cancelled, paused, profile, sku),
            (0.5, 1.0, 1, true, true, true, false)
        );
        host.lua()
            .load(r#"Sound.TestCueSound("sfx_test")"#)
            .exec()
            .unwrap();
        assert_eq!(
            world.borrow_mut().take_commands(),
            [Command::CueSound {
                at: Some(1),
                cue: "sfx_test".into()
            }]
        );
    }

    #[test]
    fn object_get_name_answers_the_names_hash_as_on_the_360() {
        let (host, _world) = setup();
        let (same, kind, renamed, none): (bool, String, bool, bool) = host
            .lua()
            .load(
                r#"
                local jeep = Pg.GetGuidByName("_global_veh_jeep 0x0001")
                local name = Object.GetName(jeep)
                local same = name == String.GetHash("_global_veh_jeep 0x0001")
                Object.SetName(jeep, "HqInterior")
                local renamed = Object.GetName(jeep) == String.GetHash("HqInterior")
                    and __m2_object_name(jeep) == "HqInterior"
                return same, type(name), renamed, Object.GetName(Sys.StringToGuid("0x7ffe")) == nil
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(
            (same, kind.as_str(), renamed, none),
            (true, "userdata", true, true)
        );
    }

    #[test]
    fn a_loadout_of_one_weapon_alone_is_given_too() {
        let (host, world) = setup();
        let name: String = host
            .lua()
            .load(
                r#"
                local hero = Player.GetLocalCharacter()
                Human.Inventory.SetAllWeapons(hero, Pg.GetGuidByName("Carbine"))
                return __m2_object_name(Human.Inventory.GetPrimaryWeapon(hero))
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(name, "Carbine");
        assert!(matches!(
            &world.borrow_mut().take_commands()[..],
            [Command::Loadout { weapons, .. }] if weapons == &["Carbine".to_owned()]
        ));
        // And it doesn't run dry when the scripts say so.
        host.lua()
            .load("Object.SetInfiniteAmmo(Player.GetLocalCharacter(), true)")
            .exec()
            .unwrap();
        assert!(matches!(
            &world.borrow_mut().take_commands()[..],
            [Command::Reserve {
                rounds: INFINITE_RESERVE,
                ..
            }]
        ));
    }

    #[test]
    fn a_loadout_of_templates_becomes_weapons_with_reserves() {
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            w.inventory.max_reserve.insert("carbine".into(), 9);
            w.inventory.max_reserve.insert("grenade".into(), 9);
            w.inventory.thrown.insert("grenade".into());
            w.template_labels
                .insert("grenade".into(), vec![m2_assets::name_hash("Grenade")]);
        }
        let (primary, grenades, max, same, thrown, count): (String, i64, i64, bool, bool, i64) =
            host.lua()
                .load(
                    r#"
                    local hero = Player.GetLocalCharacter()
                    Human.Inventory.SetAllWeapons(hero, {
                        Pg.GetGuidByName("Carbine"), Pg.GetGuidByName("Grenade") })
                    local gun = Human.Inventory.GetPrimaryWeapon(hero)
                    Weapon.SetReserveAmmo(gun, Weapon.GetMaxReserveAmmo(gun))
                    local all = Human.Inventory.GetAllWeapons(hero)
                    return __m2_object_name(gun), Weapon.GetReserveAmmo(all[2]),
                        Weapon.GetReserveAmmo(gun),
                        Object.GetParent(all[1]) == Pg.GetGuidByName("Carbine"),
                        Object.HasLabel(all[2], "Grenade"), #all
                    "#,
                )
                .eval()
                .unwrap();
        assert_eq!(
            (primary.as_str(), grenades, max, same, thrown, count),
            ("Carbine", 0, 9, true, true, 2)
        );
        let mut w = world.borrow_mut();
        assert_eq!(
            w.take_commands(),
            [
                Command::Loadout {
                    who: 1,
                    weapons: vec!["Carbine".into(), "Grenade".into()]
                },
                Command::Reserve {
                    who: 1,
                    weapon: "Carbine".into(),
                    rounds: 9
                }
            ]
        );
        let all = w.inventory.of(1).to_vec();
        w.carries(1, &[("Carbine".into(), 9), ("grenade".into(), 4)]);
        assert_eq!(w.inventory.of(1), all, "the same weapons");
        assert_eq!(w.inventory.carried[&all[1]].reserve, 4);
    }

    /// The scripts see the weapons the game says she carries: her own
    /// guns too, which no script handed her.
    #[test]
    fn the_scripts_see_what_the_game_says_she_carries() {
        let (host, world) = setup();
        let held = |list: &[(&str, u32)]| -> Vec<(String, u32)> {
            list.iter().map(|&(n, r)| (n.to_owned(), r)).collect()
        };
        let list = |args: &str| -> String {
            host.lua()
                .load(format!(
                    r#"local s = ""
                    for _, w in ipairs(Human.Inventory.GetAllWeapons({args})) do
                        s = s .. __m2_object_name(Object.GetParent(w)) .. " "
                            .. Weapon.GetReserveAmmo(w) .. ", "
                    end
                    return s"#
                ))
                .eval()
                .unwrap()
        };
        let mut w = world.borrow_mut();
        w.take_commands();
        w.carries(1, &held(&[("Carbine", 7), ("RPG", 3)]));
        let was = w.inventory.of(1).to_vec();
        w.carries(1, &held(&[("RPG", 2), ("Carbine", 7)]));
        assert_eq!(w.inventory.of(1), [was[1], was[0]], "the same weapons");
        assert!(w.take_commands().is_empty(), "nothing asked of the game");
        // The carbine left for another gun: its object goes.
        w.carries(1, &held(&[("Shotgun", 1), ("RPG", 2)]));
        assert_eq!(w.inventory.of(1)[1], was[1]);
        assert!(!w.objects.contains_key(&was[0]));
        assert!(!w.inventory.carried.contains_key(&was[0]));
        drop(w);
        assert_eq!(list("1"), "Shotgun 1, RPG 2, ");
        // A designator is the scripts' own: it stays, and her save, which
        // asks for the lasting ones, leaves it out.
        host.lua()
            .load(r#"Airstrike.EquipDesignator(1, "Smoke Designator")"#)
            .exec()
            .unwrap();
        let mut w = world.borrow_mut();
        w.take_commands();
        w.carries(1, &held(&[("Shotgun", 1), ("RPG", 1)]));
        drop(w);
        assert_eq!(list("1"), "Shotgun 1, RPG 1, Smoke Designator 1, ");
        assert_eq!(list("1, true"), "Shotgun 1, RPG 1, ");
        // A loadout on its way to the game is not undone by what she
        // still has there.
        host.lua()
            .load(r#"Human.Inventory.SetAllWeapons(1, Pg.GetGuidByName("Carbine"))"#)
            .exec()
            .unwrap();
        world.borrow_mut().carries(1, &held(&[("Shotgun", 1)]));
        assert_eq!(list("1"), "Carbine 0, ");
    }

    /// The shooting ranges take her weapons away, hand her theirs, and
    /// hand the same ones back at the end: with the reserves they had.
    #[test]
    fn weapons_taken_and_handed_back_keep_their_reserves() {
        let (host, world) = setup();
        world
            .borrow_mut()
            .carries(1, &[("Carbine".into(), 7), ("RPG".into(), 3)]);
        let was = world.borrow().inventory.of(1).to_vec();
        host.lua()
            .load(
                r#"local hers = Human.Inventory.GetAllWeapons(1)
                for _, w in ipairs(hers) do Human.Inventory.DropWeapon(1, w) end
                Human.Inventory.SetAllWeapons(1, Pg.GetGuidByName("Shotgun"))
                Human.Inventory.SetAllWeapons(1, hers)"#,
            )
            .exec()
            .unwrap();
        let mut w = world.borrow_mut();
        assert_eq!(w.inventory.of(1), was);
        let reserve = |weapon: &str, rounds| Command::Reserve {
            who: 1,
            weapon: weapon.into(),
            rounds,
        };
        assert!(w.take_commands().ends_with(&[
            Command::Loadout {
                who: 1,
                weapons: vec!["Carbine".into(), "RPG".into()]
            },
            reserve("Carbine", 7),
            reserve("RPG", 3),
        ]));
    }

    /// A save keeps each weapon's template by its guid: the next session,
    /// which has made other templates first or none, finds the same one.
    #[test]
    fn a_templates_guid_means_the_same_in_the_next_session() {
        let (_, first) = setup();
        let guid = {
            let mut w = first.borrow_mut();
            w.template("Crate");
            w.template("RPG")
        };
        assert!(is_template_guid(guid));
        let (_, next) = setup();
        let mut w = next.borrow_mut();
        w.template_names.insert("rpg".into());
        w.template("Shotgun");
        w.arm(1, &[guid]);
        let names: Vec<_> = w
            .inventory
            .of(1)
            .iter()
            .map(|&g| w.weapon_name(g))
            .collect();
        assert_eq!(names, [Some("rpg".to_owned())]);
    }

    /// Makes `name`'s template as builds up to bf71552c did: numbered in
    /// the order of first use.
    fn counted_template(w: &mut ScriptWorld, name: &str) -> u32 {
        let g = FIRST_TEMPLATE + w.templates.len() as u32;
        w.templates.insert(name.to_ascii_lowercase(), g);
        let mut o = Object::new(name, [0.0; 3]);
        *o.awake = false;
        w.insert(g, o);
        g
    }

    /// Builds up to bf71552c numbered templates in the order of first use:
    /// such a number, in an old save, says nothing of which template it
    /// was. It finds none, never another.
    #[test]
    fn an_old_saves_template_number_is_never_another_template() {
        let (host, world) = setup();
        let mut w = world.borrow_mut();
        for i in 0..2000 {
            let g = w.template(&format!("Template {i}"));
            assert!((FIRST_NAMED_TEMPLATE..FIRST_SPAWNED).contains(&g));
        }
        for n in [0, 1, 0x9e, 1999, FIRST_NAMED_TEMPLATE - FIRST_TEMPLATE - 1] {
            assert_eq!(w.given_template(FIRST_TEMPLATE + n), None);
        }
        drop(w);
        // Nor does a vehicle or a cargo of another template come of one.
        let nothing: bool = host
            .lua()
            .load("return Pg.Spawn(Sys.StringToGuid('0x3000009E'), 0, 0, 0, 0) == nil")
            .eval()
            .unwrap();
        assert!(nothing);
    }

    /// Two names of one number: the later gets another.
    #[test]
    fn templates_of_one_number_get_two() {
        let mut w = ScriptWorld::default();
        let first = named_template("rpg");
        w.insert(first, Object::new("In the way", [0.0; 3]));
        let g = w.template("RPG");
        assert_ne!(g, first);
        assert!((FIRST_NAMED_TEMPLATE..FIRST_SPAWNED).contains(&g));
    }

    /// The build before this one (bf71552c) loads a save written with it.
    /// That build is imitated here only in how it numbers templates; the
    /// rest is this build's code. The weapons are saved by name, which it looks up, so its own
    /// numbers, counted in the order of first use, don't matter. The
    /// number alone would have found nothing there.
    #[test]
    fn a_build_that_counts_its_templates_finds_the_weapons_of_a_new_save() {
        let (host, world) = setup();
        world.borrow_mut().template_names.insert("rpg".into());
        world
            .borrow_mut()
            .carries(1, &[("RPG".into(), 3), ("Carbine".into(), 7)]);
        host.lua()
            .load(
                r#"Scripts = { ["00000001"] = { GenerateSaveData = function()
                    local kept = {}
                    for i, w in ipairs(Human.Inventory.GetAllWeapons(1, true)) do
                        kept[i] = { Object.GetParent(w), Weapon.GetReserveAmmo(w) }
                    end
                    return kept
                end } }"#,
            )
            .exec()
            .unwrap();
        let text = crate::savedata::generate(host.lua(), 1).unwrap();
        assert!(text.contains(r#"Pg.GetGuidByName( "RPG" )"#), "{text}");
        assert!(!text.contains("0x3"), "no template's number: {text}");
        let new_number = world.borrow_mut().template("RPG");

        let (old, world) = setup();
        {
            let mut w = world.borrow_mut();
            w.template_names.insert("rpg".into());
            for name in ["Crate", "Carbine", "OC", "RPG"] {
                counted_template(&mut w, name);
            }
            assert!(!w.objects.contains_key(&new_number));
        }
        old.lua().globals().set("__text", text).unwrap();
        let got: Vec<String> = old
            .lua()
            .load(
                r#"local list = {}
                for i, e in ipairs(loadstring("return " .. __text)()) do list[i] = e[1] end
                Human.Inventory.SetAllWeapons(1, list)
                local names = {}
                for i, w in ipairs(Human.Inventory.GetAllWeapons(1)) do
                    names[i] = __m2_object_name(Object.GetParent(w))
                end
                return names"#,
            )
            .eval()
            .unwrap();
        assert_eq!(got, ["RPG", "Carbine"]);
    }

    #[test]
    fn event_callbacks_change_the_world() {
        let (host, world) = setup();
        let events = crate::events::Events::default();
        events.install(host.lua()).unwrap();
        host.lua()
            .load(
                r#"
                local hero = Player.GetLocalCharacter()
                Event.Create(Event.ObjectProximity, {hero, 50, "<", 5}, function()
                    Object.Kill(50)
                end)
                "#,
            )
            .exec()
            .unwrap();
        assert!(events.update_shared(0.1, &world).is_empty());
        assert!(world.borrow().objects[&50].alive);
        *world.borrow_mut().objects.get_mut(&1).unwrap().position = [1.0, 0.0, 1.0];
        assert!(events.update_shared(0.1, &world).is_empty());
        assert!(!world.borrow().objects[&50].alive);
    }

    /// The events keep their label index between updates while the labels
    /// stay; a label added, a newcomer and a removal are each seen at the
    /// next update.
    #[test]
    fn the_label_index_is_kept_until_the_labels_change() {
        use crate::events::World as _;
        let (host, world) = setup();
        let events = crate::events::Events::default();
        events.install(host.lua()).unwrap();
        world
            .borrow_mut()
            .insert(60, Object::new("VZ Soldier", [0.0; 3]));
        world
            .borrow_mut()
            .insert(61, Object::new("VZ Soldier", [0.0; 3]));
        host.lua()
            .load(
                r#"
                seen = {}
                Event.CreatePersistent(Event.ObjectDeath, { "Marked" },
                    function(g) seen[#seen + 1] = "dead" end)
                Object.AddLabel(60, "Marked")
                "#,
            )
            .exec()
            .unwrap();
        let g = world.borrow().labels_generation();
        events.update_shared(0.1, &world);
        assert_eq!(world.borrow().labels_generation(), g, "nothing changed");
        // 61 is labelled later; its death is still seen.
        host.lua()
            .load("Object.AddLabel(61, 'Marked') Object.Kill(61)")
            .exec()
            .unwrap();
        assert_ne!(world.borrow().labels_generation(), g, "a label added");
        events.update_shared(0.1, &world);
        let n = |host: &crate::script::ScriptHost| {
            host.lua().globals().get::<Table>("seen").unwrap().raw_len()
        };
        assert_eq!(n(&host), 1);
        // A newcomer with the label from its template is seen too.
        let mut o = Object::new("VZ Soldier", [0.0; 3]);
        o = o.with_labels(["Marked"]);
        world.borrow_mut().insert(62, o);
        host.lua().load("Object.Kill(62)").exec().unwrap();
        events.update_shared(0.1, &world);
        assert_eq!(n(&host), 2);
    }

    // As each vehicle's script waits on `{ "Human", self, "Driver", ... }`:
    // only the seated are looked at, and they fire as before.
    #[test]
    fn a_seat_event_over_a_label_of_riders_fires_for_those_getting_in_and_out() {
        let (host, world) = setup();
        let events = crate::events::Events::default();
        events.install(host.lua()).unwrap();
        {
            let mut w = world.borrow_mut();
            for g in 100..400 {
                w.insert(g, Object::new("Soldier", [0.0; 3]).with_labels(["Human"]));
            }
            w.insert(250, Object::new("Rider", [0.0; 3]).with_labels(["Human"]));
            w.insert(90, Object::new("Crate", [0.0; 3]));
        }
        host.lua()
            .load(
                r#"
                seen = {}
                Event.CreatePersistent(Event.ObjectInSeat, { "Human", 50, "Driver", "enter" },
                    function() seen[#seen + 1] = "in" end)
                Event.CreatePersistent(Event.ObjectInSeat, { "Human", 50, "Driver", "exit" },
                    function() seen[#seen + 1] = "out" end)
                "#,
            )
            .exec()
            .unwrap();
        let seen = |host: &crate::script::ScriptHost| -> Vec<String> {
            let t = host.lua().globals().get::<Table>("seen").unwrap();
            t.sequence_values::<String>().map(Result::unwrap).collect()
        };
        events.update_shared(0.1, &world);
        assert!(seen(&host).is_empty());
        // Not of the label: nothing.
        world.borrow_mut().seat(90, 50, false);
        events.update_shared(0.1, &world);
        assert!(seen(&host).is_empty());
        world.borrow_mut().seat(250, 50, false);
        let errors = events.update_shared(0.1, &world);
        assert!(
            errors.is_empty(),
            "{:?}",
            errors
                .iter()
                .map(|e| e.error.to_string())
                .collect::<Vec<_>>()
        );
        // "exit" names `e` too, so it hears the getting in (0x82351A80).
        assert_eq!(seen(&host), ["out", "in"]);
        // Out again, and the list made afresh by the next hibernation pass.
        world.borrow_mut().set_aboard(250, None);
        world.borrow_mut().update_hibernation_by(STILL);
        events.update_shared(0.1, &world);
        assert_eq!(seen(&host), ["out", "in", "out"]);
    }

    #[test]
    fn a_seat_event_names_its_vehicle_by_label_class_or_name() {
        let (host, world) = setup();
        let events = crate::events::Events::default();
        events.install(host.lua()).unwrap();
        {
            let mut w = world.borrow_mut();
            w.insert(70, Object::new("Car A", [0.0; 3]).with_labels(["Car"]));
            w.insert(
                71,
                Object::new("Tank B", [0.0; 3]).with_labels(["Tank", "APC"]),
            );
            w.insert(72, Object::new("Lone Truck", [0.0; 3]));
        }
        host.lua()
            .load(
                r#"
                seen = {}
                local function note(what) return function() seen[#seen + 1] = what end end
                Event.CreatePersistent(Event.ObjectInSeat, { 1, "Car", "D", "E" }, note("car"))
                Event.CreatePersistent(Event.ObjectInSeat, { 1, "Tank && !APC", "D", "E" }, note("tank"))
                Event.CreatePersistent(Event.ObjectInSeat, { 1, "APC", "D", "E" }, note("apc"))
                Event.CreatePersistent(Event.ObjectInSeat, { 1, "Lone Truck", "D", "E" }, note("truck"))
                "#,
            )
            .exec()
            .unwrap();
        let seen = |host: &crate::script::ScriptHost| -> Vec<String> {
            let t = host.lua().globals().get::<Table>("seen").unwrap();
            t.sequence_values::<String>().map(Result::unwrap).collect()
        };
        for (vehicle, want) in [(70, "car"), (71, "apc"), (72, "truck")] {
            host.lua().load("seen = {}").exec().unwrap();
            world.borrow_mut().put_aboard(1, vehicle);
            events.update_shared(0.1, &world);
            assert_eq!(seen(&host), [want], "in {vehicle}");
            *world.borrow_mut().objects.get_mut(&1).unwrap().vehicle = None;
            events.update_shared(0.1, &world);
        }
    }

    #[test]
    fn the_wildcard_characters_stand_for_her_in_events_only() {
        // From the 360 code: GetAnyCharacter and GetAllCharacters answer
        // light userdata 0xf0000000 and 0xf0000001. Event subjects take
        // them as her; Human natives look the guid up and find nothing;
        // Player.SetGrappleEnabled falls back to the local player.
        let (host, world) = setup();
        let events = crate::events::Events::default();
        events.install(host.lua()).unwrap();
        world.borrow_mut().grappling = true;
        let lua = host.lua();
        let (same, wild, grappling): (bool, bool, Value) = lua
            .load(
                r#"
                local any, all = Player.GetAnyCharacter(), Player.GetAllCharacters()
                near = {}
                Event.Create(Event.ObjectProximity, {any, 50, "<", 5},
                    function() near[#near + 1] = "any" end)
                Event.Create(Event.ObjectProximity, {all, 50, "<", 5},
                    function() near[#near + 1] = "all" end)
                Player.SetGrappleEnabled(any, true)
                return any == Player.GetAnyCharacter(),
                    type(any) == "userdata" and any ~= Player.GetLocalCharacter()
                        and any ~= all,
                    Human.IsGrappling(any)
                "#,
            )
            .eval()
            .unwrap();
        assert!(same && wild);
        assert_eq!(grappling, Value::Nil);
        assert!(world.borrow().grapple_enabled);
        events.update_shared(0.1, &world);
        *world.borrow_mut().objects.get_mut(&1).unwrap().position = [1.0, 0.0, 1.0];
        events.update_shared(0.1, &world);
        let mut near: Vec<String> = lua
            .globals()
            .get::<Table>("near")
            .unwrap()
            .sequence_values()
            .map(|v| v.unwrap())
            .collect();
        near.sort();
        assert_eq!(near, ["all", "any"]);
    }

    #[test]
    fn asserts_log_and_switches_are_off() {
        let (host, world) = setup();
        let n: f64 = host
            .lua()
            .load(
                r#"
                ASSERT(true, "fine")
                ASSERT(false, "Unable to load layer")
                Sys.SetAssetRequestMax(Sys.GetAssetRequestMax() + 8)
                Pg.ContractActivated()
                assert(Sys.GetSkipMission() == nil and #Sys.GetIgnoreLayers() == 0)
                return Sys.GetAssetRequestMax()
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(n, 16.0);
        let mut w = world.borrow_mut();
        assert_eq!(w.printed, ["ASSERT failed: Unable to load layer"]);
        assert_eq!(
            w.take_commands(),
            [Command::Notify("Pg.ContractActivated".into())]
        );
    }

    // The 360's area search meets what overlaps a cube round the point
    // (0x82335908): a corner of it further than the radius counts, and a
    // body whose box reaches in counts though its origin is outside.
    #[test]
    fn objects_in_an_area_meet_a_cube_by_their_boxes() {
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            w.insert(10, Object::new("OilCon020gun 01", [0.9, 0.9, 0.9]));
            w.insert(11, Object::new("OilCon020gun 02", [0.0, -1.5, 0.0]));
            w.bounds.insert(11, ([-0.3, -1.8, -0.3], [0.3, -0.9, 0.3]));
            w.insert(12, Object::new("OilCon020gun 03", [0.0, -1.5, 0.0]));
        }
        let n: i64 = host
            .lua()
            .load("return table.getn(Pg.GetObjectsInArea(0, 0, 0, 1, 'OilCon020gun'))")
            .eval()
            .unwrap();
        assert_eq!(n, 2);
    }

    #[test]
    fn objects_in_an_area_are_found_by_name() {
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            w.insert(10, Object::new("RumJug 01", [1.0, 0.0, 0.0]));
            w.insert(11, Object::new("RumJug 02", [9.0, 0.0, 0.0]));
            w.insert(12, Object::new("Crate 01", [0.5, 0.0, 0.0]));
        }
        let n: i64 = host
            .lua()
            .load("return table.getn(Pg.GetObjectsInArea(0, 0, 0, 2, 'RumJug'))")
            .eval()
            .unwrap();
        assert_eq!(n, 1);
    }

    // The scripts count the players (`nPlayers == 2`, sums on it:
    // PirCon004) and go through the list of them.
    #[test]
    fn one_player_is_counted_and_listed() {
        let (host, _) = setup();
        let (n, more, listed): (i64, bool, i64) = host
            .lua()
            .load(
                "local n = Player.GetCurrentPlayers()                  return n * 2, 1 < n, table.getn(Player.GetAllPlayers())",
            )
            .eval()
            .unwrap();
        assert_eq!((n, more, listed), (2, false, 1));
    }

    #[test]
    fn a_custom_event_with_no_network_game_sends_nothing_and_gives_true() {
        let (host, _world) = setup();
        let sent: bool = host
            .lua()
            .load("return Net.SendCustomEvent('MrxTaskRace', 2, { 1 })")
            .eval()
            .unwrap();
        assert!(sent);
    }
    #[test]
    fn atmosphere_calls_reach_the_game_and_the_rest_are_stubs() {
        let (host, world) = setup();
        host.complete_libraries(&LIBRARIES).unwrap();
        host.lua()
            .load(
                r#"
                Graphics.Atmosphere.EnableImmediatelyChangeMode(true)
                Graphics.Atmosphere.SetSky("afternoon")
                Graphics.Atmosphere.ChangeLineRegionSetting(Pg.GetGuidByName("Mattias"), "night")
                Graphics.Camera.SetFocusParams(0, 0, 0.1, 4, 6, 1)
                Graphics.Effect.CameraFade(1, 0.5)
                "#,
            )
            .exec()
            .unwrap();
        assert_eq!(
            world.borrow_mut().take_commands(),
            [
                Command::AtmosphereImmediate(true),
                Command::Atmosphere {
                    region: 1,
                    setting: "night".into()
                }
            ]
        );
    }

    #[test]
    fn context_actions_are_offered_until_removed() {
        let (host, world) = setup();
        host.lua()
            .load(
                r#"
                -- WifPmcInterior's exit, its starter's talk, the wardrobe.
                Pg.AddContextAction(11, "[ContextAction.Exit]", 2, 0, 0, 255, 2, false)
                Pg.AddContextAction(12, "[ContextAction.Talk]", 4, 0, 0, 255, 4, false)
                Pg.AddContextAction(13, "[ContextAction.ChangeOutfit]", 1)
                Pg.AddContextAction(14, "[ContextAction.Enter]")
                Pg.RemoveContextAction(12)
                "#,
            )
            .exec()
            .unwrap();
        let w = world.borrow();
        let offered: Vec<(u32, &str, f32)> = w
            .context_actions
            .iter()
            .map(|(&g, a)| (g, a.text.as_str(), a.reach))
            .collect();
        assert_eq!(
            offered,
            [
                (11, "[ContextAction.Exit]", 2.0),
                (13, "[ContextAction.ChangeOutfit]", 1.0),
                (14, "[ContextAction.Enter]", CONTEXT_REACH),
            ]
        );
    }

    #[test]
    fn a_raw_clip_nearly_done_fires_its_event_drawn_or_not() {
        // WifHq's cheap cinematic plays a briefing line's named clip and
        // waits for it to have 0.1 s left before the next line.
        let (host, world) = setup();
        let events = crate::events::Events::default();
        events.install(host.lua()).unwrap();
        host.lua()
            .load(
                r#"
                done = nil
                local her = Player.GetLocalCharacter()
                Human.PlayRawAnimation(her, "all_starter03_job_briefing_spiel", true, true, 0.5, false, true)
                Event.Create(Event.HumanAnimationNearlyCompleted, { her, 0.1 },
                    function() done = true end, {})
                "#,
            )
            .exec()
            .unwrap();
        // Its length unknown yet: it waits.
        events.update_shared(0.5, &world);
        assert!(
            host.lua()
                .globals()
                .get::<Option<u32>>("done")
                .unwrap()
                .is_none()
        );
        // The game says it runs 1 s: not yet at 0.5 s, done once 0.1 s is left.
        world.borrow_mut().raw_clip_length(1, 1.0);
        world.borrow_mut().tick_raw_clips(0.5);
        events.update_shared(0.5, &world);
        assert!(
            host.lua()
                .globals()
                .get::<Option<u32>>("done")
                .unwrap()
                .is_none()
        );
        world.borrow_mut().tick_raw_clips(0.45);
        events.update_shared(0.45, &world);
        assert!(
            host.lua()
                .globals()
                .get::<Option<mlua::Value>>("done")
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn game_state_changes_fire_events() {
        let (host, world) = setup();
        let events = crate::events::Events::default();
        events.install(host.lua()).unwrap();
        host.lua()
            .load(
                r#"
                left = nil
                Sys.RequestGameState("WaitForStreaming")
                Event.Create(Event.GameStateChange, {"WaitForStreaming", "exit"},
                    function(state, extra) left = state .. " " .. tostring(extra) end,
                    {"streaming"})
                "#,
            )
            .exec()
            .unwrap();
        assert_eq!(
            world.borrow_mut().take_commands(),
            [Command::GameState("WaitForStreaming".into())]
        );
        events.update_shared(0.5, &world);
        let left: Option<String> = host.lua().globals().get("left").unwrap();
        assert_eq!(left, None);
        world.borrow_mut().enter_state("Game");
        events.update_shared(0.5, &world);
        let left: String = host.lua().globals().get("left").unwrap();
        // Nothing of the engine's own follows the data (as the 360).
        assert_eq!(left, "streaming nil");
        let r: bool = host
            .lua()
            .load(
                "local n, f = math.randi(3), Math.randf(2, 2)
                 return n >= 1 and n <= 3 and f >= 2 and f < 3",
            )
            .eval()
            .unwrap();
        assert!(r);
    }

    #[test]
    fn entering_a_named_vehicle_fires_seat_events() {
        let (host, world) = setup();
        let events = crate::events::Events::default();
        events.install(host.lua()).unwrap();
        host.lua()
            .load(
                r#"
                seated = nil
                Event.Create(Event.ObjectInSeat, {1, "_global_veh_jeep 0x0001", "d", "enter"},
                    function(tag, who, what)
                        seated = tag .. Sys.GuidToString(who) .. "/" .. Sys.GuidToString(what)
                    end, {"in:"})
                assert(Vehicle.Enter(50, 1, "d", true))
                "#,
            )
            .exec()
            .unwrap();
        assert!(events.update_shared(0.1, &world).is_empty());
        let seated: String = host.lua().globals().get("seated").unwrap();
        assert_eq!(seated, "in:0x00000001/0x00000032");
    }

    /// From the 360 code: an instant `Vehicle.Enter` posts the seat message
    /// an "e" wait answers (MecCon001's `_SetupVehicles2`: an instant
    /// Enter, then `ObjectInSeat {hero, uCar, "d", "e"}`), not one an "i"
    /// wait does.
    #[test]
    fn an_instant_enter_answers_an_e_seat_wait() {
        let (host, world) = setup();
        let events = crate::events::Events::default();
        events.install(host.lua()).unwrap();
        host.lua()
            .load(
                r#"
                log = ""
                assert(Vehicle.Enter(50, 1, "d", true))
                local function note(t) return function() log = log .. t end end
                Event.Create(Event.ObjectInSeat, {1, 50, "d", "e"}, note("e "))
                Event.Create(Event.ObjectInSeat, {1, 50, "d", "i"}, note("i "))
                "#,
            )
            .exec()
            .unwrap();
        assert!(events.update_shared(0.1, &world).is_empty());
        assert!(events.update_shared(0.1, &world).is_empty());
        let log: String = host.lua().globals().get("log").unwrap();
        assert_eq!(log, "e ");
    }

    #[test]
    fn seat_events_read_mode_letters_and_classes() {
        let (host, world) = setup();
        world
            .borrow_mut()
            .objects
            .get_mut(&50)
            .unwrap()
            .labels
            .push("Car".into());
        let events = crate::events::Events::default();
        events.install(host.lua()).unwrap();
        host.lua()
            .load(
                r#"
                log = ""
                assert(Vehicle.Enter(50, 1, "d", false))
                local function note(t) return function() log = log .. t end end
                Event.Create(Event.ObjectInSeat, {1, "Car", "D", "E"}, note("car "))
                Event.Create(Event.ObjectInSeat, {1, "Car", "D", "I"}, note("put in "))
                Event.Create(Event.ObjectInSeat, {1, "Boat", "D", "E"}, note("boat "))
                Event.Create(Event.ObjectInSeat, {1, "Car && !APC", "D", "X"}, note("out "))
                "#,
            )
            .exec()
            .unwrap();
        assert!(events.update_shared(0.1, &world).is_empty());
        assert!(events.update_shared(0.1, &world).is_empty());
        let log: String = host.lua().globals().get("log").unwrap();
        assert_eq!(log, "car ");
        // The vehicle first, then its rider, as the scripts call it.
        host.lua().load("Vehicle.Exit(50, 1, true)").exec().unwrap();
        assert!(events.update_shared(0.1, &world).is_empty());
        let log: String = host.lua().globals().get("log").unwrap();
        assert_eq!(log, "car out ");
        assert_eq!(
            world.borrow().objects.get(&1).and_then(|o| *o.vehicle),
            None
        );
    }

    #[test]
    fn voice_banks_load_by_their_localised_names() {
        let (host, world) = setup();
        host.lua()
            .load(
                r#"
                log = {}
                Sound.LoadTempBank("vo_job_pmc.english", "soundbank", function(name, t, late)
                    table.insert(log, name .. " " .. t .. " " .. tostring(late))
                end, { "vo_job_pmc", "soundbank", false })
                Sound.LoadBankWithCallback("ambience_jungle", "wavebank", function() end)
                Sound.UnloadTempBank("vo_job_pmc.english", "soundbank")
                "#,
            )
            .exec()
            .unwrap();
        assert_eq!(
            world.borrow_mut().take_commands(),
            [
                Command::VoiceBank {
                    name: "vo_job_pmc.english".into(),
                    load: true
                },
                Command::VoiceBank {
                    name: "vo_job_pmc.english".into(),
                    load: false
                },
            ]
        );
        assert!(answer_asset_loads(&world).is_empty());
        let first: String = host.lua().load("return log[1]").eval().unwrap();
        assert_eq!(first, "vo_job_pmc soundbank false");
    }

    #[test]
    fn asset_loads_call_back_with_their_data_unpacked() {
        let (host, world) = setup();
        host.lua()
            .load(
                r#"
                log = {}
                Pg.LoadAsset("preload", "animation")
                Pg.LoadAsset("fx", "facefxanimationset", function(name, timed_out)
                    table.insert(log, name .. " " .. tostring(timed_out))
                end, { "fx", false })
                local counter = { n = 1 }
                Pg.LoadAsset("bank", "soundbank", function(t)
                    t.n = t.n - 1
                    table.insert(log, "counter " .. t.n)
                end, { counter })
                Pg.UnloadAsset("preload", "animation")
                "#,
            )
            .exec()
            .unwrap();
        // Nothing yet: the load answers on the next tick.
        let count = |host: &ScriptHost| host.lua().load("return #log").eval::<i64>().unwrap();
        assert_eq!(count(&host), 0);
        assert!(answer_asset_loads(&world).is_empty());
        let log: Vec<String> = host
            .lua()
            .globals()
            .get::<Table>("log")
            .unwrap()
            .sequence_values()
            .map(Result::unwrap)
            .collect();
        assert_eq!(log, ["fx false", "counter 0"]);
        // Each once.
        assert!(answer_asset_loads(&world).is_empty());
        assert_eq!(count(&host), 2);
    }

    #[test]
    fn a_landed_transport_deploys_its_passengers_then_sends_its_pilot_home() {
        // The soldier delivery's chain (`MrxSoldierDelivery`): landed, its
        // passengers are put out (`Ai.Deploy`, role Passenger) and the
        // deploy's callback sends the pilot home (`MrxSupport.GoHome`:
        // `Vehicle.GetDriver`, then a `MoveTo` for him).
        let (host, world) = setup();
        host.lua()
            .load(
                r#"
                heli = Pg.Spawn("Veyron", 0, 0, 0, 0, false, true)
                pilot = Pg.Spawn("Veyron", 0, 0, 0, 0, false, true)
                Vehicle.Enter(heli, pilot, "d", true)
                for i = 1, 2 do
                    Vehicle.Enter(heli, Pg.Spawn("Veyron", 0, 0, 0, 0, false, true), "p", true)
                end
                Ai.Deploy({ Vehicle = heli, Role = "Passenger", Force = true,
                    MaintainRotorSpeed = true,
                    Callback = function(h)
                        local d = Vehicle.GetDriver(h)
                        Ai.Goal({ AIGuid = d, Goal = "MoveTo", Location = { 0, 30, 500 } })
                    end,
                    CallbackData = { heli } })
                "#,
            )
            .exec()
            .unwrap();
        let g = |name: &str| {
            crate::events::as_guid(&host.lua().globals().get::<Value>(name).unwrap()).unwrap()
        };
        let (heli, pilot) = (g("heli"), g("pilot"));
        // The passengers get out at once, the pilot stays.
        let deployed = world.borrow_mut().take_commands();
        let exits = deployed
            .iter()
            .filter(|c| matches!(c, Command::ExitVehicle(_)))
            .count();
        assert_eq!(exits, 2, "{deployed:?}");
        // The callback answers on the next tick.
        assert!(answer_asset_loads(&world).is_empty());
        let commands = world.borrow_mut().take_commands();
        assert!(commands.contains(&Command::Goal {
            guid: pilot,
            goal: "MoveTo".into(),
            location: Some([0.0, 30.0, 500.0]),
            target: None,
            haste: None,
            path: None,
        }));
        // Still at the controls, as the alpha's send-home needs him.
        assert_eq!(world.borrow().vehicle_of(pilot), Some(heli));
    }
    #[test]
    fn spawns_get_guids_and_goals_call_back() {
        let (host, world) = setup();
        host.lua()
            .load(
                r#"
                done = nil
                local g = Pg.Spawn("Veyron", 1, 2, 3, 0.5, false, true)
                Ai.Goal({ AIGuid = g, Goal = "MoveTo", Location = { 4, 5, 6 }, Priority = "hiPri",
                          Force = true, Callback = function(a, b) done = a .. b end,
                          CallbackData = { "arrived", "!" } })
                spawned = g
                "#,
            )
            .exec()
            .unwrap();
        let g =
            crate::events::as_guid(&host.lua().globals().get::<Value>("spawned").unwrap()).unwrap();
        assert!(g > FIRST_SPAWNED);
        assert_eq!(world.borrow().objects[&g].position, [1.0, 2.0, 3.0]);
        let commands = world.borrow_mut().take_commands();
        assert_eq!(commands.len(), 2);
        assert_eq!(
            commands[1],
            Command::Goal {
                guid: g,
                goal: "MoveTo".into(),
                location: Some([4.0, 5.0, 6.0]),
                target: None,
                haste: None,
                path: None,
            }
        );
        assert!(goal_finished(&world, g).is_empty());
        let done: String = host.lua().globals().get("done").unwrap();
        assert_eq!(done, "arrived!");
    }

    #[test]
    fn inside_boundary_reads_the_region_round_an_object() {
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            w.insert(
                70,
                Object::new("mechanicHQ.rgn.inside", [100.0, 0.0, 100.0]),
            );
            w.insert(71, Object::new("Monster Truck", [103.0, 0.0, 98.0]));
            w.insert(
                72,
                Object::new("Offroad Motorcycle (GR)", [120.0, 0.0, 100.0]),
            );
            let corners = vec![[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]];
            w.regions.insert(
                70,
                m2_assets::Region {
                    flags: 0x0004_0002,
                    unk_0x04: 0,
                    corners,
                },
            );
        }
        let (truck, bike): (bool, bool) = host
            .lua()
            .load(
                "local r = Pg.GetGuidByName('mechanicHQ.rgn.inside') \
                 return Object.InsideBoundary(Pg.GetGuidByName('Monster Truck'), r), \
                 Object.InsideBoundary(Pg.GetGuidByName('Offroad Motorcycle (GR)'), r)",
            )
            .eval()
            .unwrap();
        assert_eq!((truck, bike), (true, false));
    }

    /// `Player.IsPositionOutBoundary` over the play-area boundaries, and the
    /// PDA's beacon check built on it (`MrxGuiPda.HandleBeaconCheck`: the
    /// map's spot less 35 and 40, a beacon allowed when that is in bounds).
    #[test]
    fn a_spot_is_out_of_bounds_outside_every_play_area_boundary() {
        let (host, world) = setup();
        let lua = host.lua();
        let out = |x: f64, z: f64| -> Option<bool> {
            lua.load(format!(
                "return Player.IsPositionOutBoundary(Player.GetLocalPlayer(), {x}, 0, {z})"
            ))
            .eval()
            .unwrap()
        };
        // No boundaries: nowhere is out.
        assert_eq!(out(5000.0, 5000.0), Some(false));
        let square = |half: f32| m2_assets::Region {
            flags: 0x0004_0002,
            unk_0x04: 0,
            corners: vec![[-half, -half], [half, -half], [half, half], [-half, half]],
        };
        {
            let mut w = world.borrow_mut();
            // A play area round OilCon020's tutorial box, and an HQ
            // exclusion far off (not part of this test).
            w.insert(80, Object::new("BoundaryVZ", [2750.0, 0.0, -425.0]));
            w.regions.insert(80, square(500.0));
            w.insert(81, Object::new("Boundary_ALHQ_Exclusion", [0.0, 0.0, 0.0]));
            w.regions.insert(81, square(100.0));
        }
        lua.load(
            "local p = Player.GetLocalPlayer() \
             Player.AddBoundary(p, Pg.GetGuidByName('BoundaryVZ')) \
             Player.AddBoundary(p, Pg.GetGuidByName('Boundary_ALHQ_Exclusion'))",
        )
        .exec()
        .unwrap();
        assert_eq!(out(2750.0, -425.0), Some(false));
        assert_eq!(out(3500.0, -425.0), Some(true));
        // Inside only the exclusion: the exclusion list isn't tested.
        assert_eq!(out(0.0, 0.0), Some(true));
        // Bad arguments: nil.
        let bad: Option<bool> = lua
            .load("return Player.IsPositionOutBoundary(nil, 1, 2, 3)")
            .eval()
            .unwrap();
        assert_eq!(bad, None);
        // The beacon check's answer for a map spot "x,z".
        let check = |spot: &str| -> bool {
            lua.load(format!(
                "local n = {{}} \
                 for v in string.gmatch('{spot}', '-*%d+') do n[#n + 1] = tonumber(v) end \
                 local f = Player.IsPositionOutBoundary \
                 return f ~= nil and not f(Player.GetLocalPlayer(), n[1] - 35, 0, n[2] - 40)"
            ))
            .eval()
            .unwrap()
        };
        assert!(check("2785,-385"));
        assert!(!check("3600,-385"));
    }

    /// What the game calls a thing is its `LocalizedName`, its own ahead
    /// of its template's, as mark-up the HUD looks up; a placed thing
    /// without one has no name to show, never the data's internal one
    /// (issue 1535: `poi_PMCHQ` over the radar).
    #[test]
    fn a_things_shown_name_is_never_its_internal_one() {
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            w.template_names.extend(["carbine".into(), "crate".into()]);
            w.template_localized.insert("carbine".into(), 0x0000_beef);
            for (g, name) in [
                (70, "poi_PMCHQ"),
                (71, "poi_unnamed"),
                (72, "some carbine"),
                (FIRST_SPAWNED + 0x100, "Carbine"),
                (FIRST_SPAWNED + 0x101, "Crate"),
                (FIRST_SPAWNED + 0x102, "Port's Own Gun"),
            ] {
                w.insert(g, Object::new(name, [0.0; 3]));
            }
            w.localized.insert(70, 0x9f57_f5e4);
            w.placed_as.insert(72, "Carbine".into());
        }
        let shown = |g: u32| -> Option<String> {
            host.lua()
                .load(format!(
                    r#"return (Object.GetLocalizedName(Sys.StringToGuid("{g:#x}")))"#
                ))
                .eval()
                .unwrap()
        };
        assert_eq!(shown(70).as_deref(), Some("[0x9f57f5e4]"));
        assert_eq!(shown(71), None);
        assert_eq!(shown(72).as_deref(), Some("[0x0000beef]"));
        assert_eq!(
            shown(FIRST_SPAWNED + 0x100).as_deref(),
            Some("[0x0000beef]")
        );
        assert_eq!(shown(FIRST_SPAWNED + 0x101), None);
        assert_eq!(
            shown(FIRST_SPAWNED + 0x102).as_deref(),
            Some("Port's Own Gun")
        );
    }

    #[test]
    fn entering_a_named_region_fires_boundary_events() {
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            w.insert(70, Object::new("region_vza_beach", [100.0, 0.0, 100.0]));
            let corners = vec![[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]];
            w.regions.insert(
                70,
                m2_assets::Region {
                    flags: 0x0004_0002,
                    unk_0x04: 0,
                    corners,
                },
            );
        }
        let events = crate::events::Events::default();
        events.install(host.lua()).unwrap();
        host.lua()
            .load(
                r#"
                arrived = nil
                local f = ObjectFilter.Create()
                ObjectFilter.UsePlayers(f, true)
                Event.Create(Event.Boundary, {f, "region_vza_beach", "enter", true},
                    function(who, where)
                        arrived = Sys.GuidToString(who) .. "@" .. Sys.GuidToString(where)
                    end)
                "#,
            )
            .exec()
            .unwrap();
        assert!(events.update_shared(0.1, &world).is_empty());
        let arrived: Option<String> = host.lua().globals().get("arrived").unwrap();
        assert_eq!(arrived, None);
        *world.borrow_mut().objects.get_mut(&1).unwrap().position = [103.0, 9.0, 98.0];
        assert!(events.update_shared(0.1, &world).is_empty());
        let arrived: String = host.lua().globals().get("arrived").unwrap();
        assert_eq!(arrived, "0x00000001@0x00000046");
    }

    // PmcCon034's out-of-bounds: the region an "exit" waits on is watched,
    // one an "enter" waits on is not.
    #[test]
    fn regions_waited_on_for_an_exit_are_watched() {
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            let corners = vec![[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]];
            for (g, name) in [(70, "OutOfBounds"), (71, "Checkpoint")] {
                w.insert(g, Object::new(name, [100.0, 0.0, 100.0]));
                w.regions.insert(
                    g,
                    m2_assets::Region {
                        flags: 0x0004_0002,
                        unk_0x04: 0,
                        corners: corners.clone(),
                    },
                );
            }
        }
        let events = crate::events::Events::default();
        events.install(host.lua()).unwrap();
        host.lua()
            .load(
                r#"
                local f = ObjectFilter.Create()
                ObjectFilter.UsePlayers(f, true)
                Event.Create(Event.Boundary, {f, "OutOfBounds", "exit", true}, function() end)
                Event.Create(Event.Boundary, {f, "Checkpoint", "enter", true}, function() end)
                "#,
            )
            .exec()
            .unwrap();
        assert_eq!(events.exits_watched(&*world.borrow()), vec![70]);
        assert_eq!(events.entries_watched(&*world.borrow()), vec![71]);
    }

    #[test]
    fn an_any_boundary_tells_its_callback_each_way_she_crosses() {
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            let mut zone = Object::new("RGN_Zone", [100.0, 0.0, 100.0]);
            zone.faction = Some(m2_assets::name_hash("VZ"));
            w.insert(70, zone);
            let corners = vec![[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]];
            w.regions.insert(
                70,
                m2_assets::Region {
                    flags: 0x0004_0002,
                    unk_0x04: 0,
                    corners,
                },
            );
        }
        let events = crate::events::Events::default();
        events.install(host.lua()).unwrap();
        host.lua()
            .load(
                r#"
                crossed = {}
                local zone = Pg.GetGuidByName("RGN_Zone")
                faction = Object.GetName(Ai.GetFactionGuid(zone))
                Event.CreatePersistent(Event.Boundary,
                    {Player.GetLocalCharacter(), zone, "any", false},
                    function(tag, who, where, how)
                        crossed[#crossed + 1] = tag .. " " .. how
                    end, {"zone"})
                "#,
            )
            .exec()
            .unwrap();
        let faction: Value = host.lua().globals().get("faction").unwrap();
        assert_eq!(
            faction,
            crate::script_hash::hash_value(m2_assets::name_hash("VZ"))
        );
        // A faction's guid is the hash of its name, and both are userdata.
        let same: bool = host
            .lua()
            .load(r#"return String.GetHash("VZ") == faction and type(faction) == "userdata""#)
            .eval()
            .unwrap();
        assert!(same);
        let crossed = || -> Vec<String> { host.lua().globals().get("crossed").unwrap() };
        assert!(events.update_shared(0.1, &world).is_empty());
        assert!(crossed().is_empty());
        let walk = |at: [f32; 3]| {
            *world.borrow_mut().objects.get_mut(&1).unwrap().position = at;
            assert!(events.update_shared(0.1, &world).is_empty());
        };
        walk([103.0, 0.0, 98.0]);
        walk([104.0, 0.0, 99.0]);
        walk([120.0, 0.0, 99.0]);
        walk([101.0, 0.0, 101.0]);
        assert_eq!(crossed(), ["zone enter", "zone exit", "zone enter"]);
    }

    // MC-16: WifVzAtmosphere's { char, region, "enter" | "exit", false }
    // boundaries read the direction after the boundary (its line 79).
    #[test]
    fn an_enter_or_exit_boundary_tells_its_callback_the_direction() {
        for mode in ["enter", "exit"] {
            let (host, world) = setup();
            {
                let mut w = world.borrow_mut();
                w.insert(70, Object::new("rgn_atmo_Caracas", [100.0, 0.0, 100.0]));
                let corners = vec![[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]];
                w.regions.insert(
                    70,
                    m2_assets::Region {
                        flags: 0x0004_0002,
                        unk_0x04: 0,
                        corners,
                    },
                );
                if mode == "exit" {
                    *w.objects.get_mut(&1).unwrap().position = [101.0, 0.0, 101.0];
                }
            }
            let events = crate::events::Events::default();
            events.install(host.lua()).unwrap();
            host.lua().globals().set("mode", mode).unwrap();
            host.lua()
                .load(
                    r#"
                    crossed = nil
                    local region = Pg.GetGuidByName("rgn_atmo_Caracas")
                    Event.Create(Event.Boundary,
                        {Player.GetLocalCharacter(), region, mode, false},
                        function(tag, who, where, how)
                            crossed = tag .. " " .. Sys.GuidToString(who) .. "@"
                                .. Sys.GuidToString(where) .. " " .. how
                        end, {"zone"})
                    "#,
                )
                .exec()
                .unwrap();
            assert!(events.update_shared(0.1, &world).is_empty());
            let crossed: Option<String> = host.lua().globals().get("crossed").unwrap();
            assert_eq!(crossed, None, "{mode}");
            let to = if mode == "enter" {
                [103.0, 0.0, 98.0]
            } else {
                [120.0, 0.0, 99.0]
            };
            *world.borrow_mut().objects.get_mut(&1).unwrap().position = to;
            assert!(events.update_shared(0.1, &world).is_empty());
            let crossed: String = host.lua().globals().get("crossed").unwrap();
            assert_eq!(crossed, format!("zone 0x00000001@0x00000046 {mode}"));
        }
    }

    #[test]
    fn vehicle_disguises_work_once_a_script_turns_them_on() {
        let (host, world) = setup();
        let ask = |code: &str| -> Value { host.lua().load(code).eval().unwrap() };
        assert_eq!(
            ask("return Player.GetVehicleDisguise()"),
            Value::Boolean(false)
        );
        assert_eq!(ask("return Player.GetVehicleDisguiseState({})"), Value::Nil);
        ask("Player.SetVehicleDisguise(true)");
        assert_eq!(
            ask("return Player.GetVehicleDisguise()"),
            Value::Boolean(true)
        );
        world.borrow_mut().disguise = Some((80.0, true));
        assert_eq!(
            ask("return Object.IsDisguised(Player.GetLocalCharacter())"),
            Value::Boolean(true)
        );
        // Disguise.Init keeps the investigator callback (0x82340B20).
        let ok: bool = host
            .lua()
            .load(
                "seen = {} return Disguise.Init({InvestigatorCallback =                  function(p, ai, came) table.insert(seen, came) end})",
            )
            .eval()
            .unwrap();
        assert!(ok);
        investigator(host.lua(), Some(1), 9, true).unwrap();
        let seen: Vec<bool> = host.lua().load("return seen").eval().unwrap();
        assert_eq!(seen, [true]);
        // Two answers (0x82340438): disguised, and who she is seen as.
        world.borrow_mut().disguise_seen_as = Some(42);
        let (held, seen): (bool, f64) = host
            .lua()
            .load("return Player.GetVehicleDisguiseState({})")
            .eval()
            .unwrap();
        assert_eq!((held, seen), (true, 42.0));
        ask("Player.SetVehicleDisguise(false)");
        assert_eq!(world.borrow().disguise, None);
        assert_eq!(ask("return Player.GetVehicleDisguiseState({})"), Value::Nil);
    }

    #[test]
    fn a_label_filter_lists_nothing_but_matches_what_carries_it() {
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            let mut statue = Object::new("_pmcoutpost_column", [0.0; 3]);
            statue = statue.with_labels(["PMCCon031StatueGL"]);
            w.insert(70, statue);
            w.insert(71, Object::new("_pmcoutpost_column", [0.0; 3]));
        }
        let n: i64 = host
            .lua()
            .load(
                "local f = ObjectFilter.Create() ObjectFilter.SetFilter(f, 'PMCCon031StatueGL') \
                 local n = #ObjectFilter.GetObjects(f) \
                 if ObjectFilter.Eval(f, Sys.StringToGuid('0x46')) then n = n + 10 end \
                 if ObjectFilter.Eval(f, Sys.StringToGuid('0x47')) then n = n + 100 end \
                 return n",
            )
            .eval()
            .unwrap();
        // None listed; the statue (70) matches, the plain column (71) not.
        assert_eq!(n, 10);
    }

    #[test]
    fn a_label_expression_takes_alternatives_in_brackets() {
        let (_host, world) = setup();
        let mut w = world.borrow_mut();
        w.edit_labels(1, |labels, _| labels.push("Hero".into()));
        let mut allied = Object::new("al_veh_m151", [0.0; 3]);
        allied = allied.with_labels(["Allied", "Vehicle"]);
        w.insert(60, allied);
        let mut soldier = Object::new("al_soldier", [0.0; 3]);
        soldier = soldier.with_labels(["Allied"]);
        w.insert(61, soldier);
        // The friendly gates' filter: the hero, or an Allied vehicle.
        assert_eq!(w.labelled("Hero||(Allied&&Vehicle)"), vec![1, 60]);
        assert_eq!(w.labelled("Allied && !Vehicle"), vec![61]);
    }

    #[test]
    fn friendly_gates_know_her_in_a_vehicle_only_as_she_honks() {
        let (_host, world) = setup();
        let mut w = world.borrow_mut();
        w.gates.insert(70);
        *w.objects.get_mut(&1).unwrap().vehicle = Some(50);
        // She and her jeep go unheard by the gate, not by anything else;
        // others are seen as ever.
        assert!(w.unheard_at_gate(1, 70) && w.unheard_at_gate(50, 70));
        assert!(!w.unheard_at_gate(1, 71) && !w.unheard_at_gate(99, 70));
        w.honk_heard = HONK_HEARD;
        assert!(!w.unheard_at_gate(1, 70) && !w.unheard_at_gate(50, 70));
    }

    /// The gate's script watches for the hero with `ObjectProximity`; on
    /// foot she has no horn to sound, so the port must not hide her from it.
    #[test]
    fn a_friendly_gates_proximity_sees_her_on_foot_without_a_honk() {
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            w.edit_labels(1, |labels, _| labels.push("Hero".into()));
            w.insert(70, Object::new("_ocoutpost_wallgate", [15.0, 0.0, 5.0]));
            w.gates.insert(70);
        }
        let events = crate::events::Events::default();
        events.install(host.lua()).unwrap();
        host.lua()
            .load(
                r#"
                local gate = Sys.StringToGuid('70')
                Event.Create(Event.ObjectProximity, { "Hero", gate, "<", 20 },
                    function() Object.OpenGate(gate) end)
                "#,
            )
            .exec()
            .unwrap();
        events.update_shared(0.1, &world);
        let commands = world.borrow_mut().take_commands();
        assert!(commands.contains(&Command::OpenGate(70)), "{commands:?}");
    }

    /// The honk is asked for the gate to know her as she comes, not to see
    /// her go: opened on foot, it shuts as she drives off without one.
    #[test]
    fn a_friendly_gate_sees_her_drive_off_without_a_honk() {
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            w.edit_labels(1, |labels, _| labels.push("Hero".into()));
            w.insert(70, Object::new("_ocoutpost_wallgate", [15.0, 0.0, 5.0]));
            w.gates.insert(70);
        }
        let events = crate::events::Events::default();
        events.install(host.lua()).unwrap();
        host.lua()
            .load(
                r#"
                local gate = Sys.StringToGuid('70')
                Event.Create(Event.ObjectProximity, { "Hero", gate, "<", 20 }, function()
                    Object.OpenGate(gate)
                    Event.Create(Event.ObjectProximity, { "Hero", gate, ">", 40 },
                        function() Object.CloseGate(gate) end)
                end)
                "#,
            )
            .exec()
            .unwrap();
        events.update_shared(0.1, &world);
        let commands = world.borrow_mut().take_commands();
        assert!(commands.contains(&Command::OpenGate(70)), "{commands:?}");
        {
            let mut w = world.borrow_mut();
            let hero = w.objects.get_mut(&1).unwrap();
            *hero.vehicle = Some(50);
            *hero.position = [100.0, 0.0, 5.0];
        }
        events.update_shared(0.1, &world);
        let commands = world.borrow_mut().take_commands();
        assert!(commands.contains(&Command::CloseGate(70)), "{commands:?}");
    }

    /// She comes to a Venezuelan gate in a jeep of faction `jeep`, her
    /// disguise and the horn as each of `steps` has them in turn: after
    /// each, how often the gate's script has judged her, and whether it
    /// opened. The script is a stand-in for `friendlygate`, which is the
    /// game's: it takes her for her vehicle's faction while
    /// `Object.IsDisguised`, else for the PMC's, opens to its own (and to
    /// the PMC if `friendly`), and having judged her does not again.
    fn at_vz_gate(
        jeep: &str,
        friendly: bool,
        steps: &[(Option<(f32, bool)>, bool)],
    ) -> Vec<(u32, bool)> {
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            w.edit_labels(1, |labels, _| labels.push("Hero".into()));
            w.edit_labels(50, |labels, _| labels.push(jeep.into()));
            *w.objects.get_mut(&1).unwrap().vehicle = Some(50);
            let gate = Object::new("_vzoutpost_wallgate", [15.0, 0.0, 5.0]);
            w.insert(70, gate.with_labels(["VZ"]));
            w.gates.insert(70);
        }
        let events = crate::events::Events::default();
        events.install(host.lua()).unwrap();
        host.lua().globals().set("friendly", friendly).unwrap();
        host.lua()
            .load(
                r#"
                local gate = Sys.StringToGuid('70')
                judged = 0
                Event.Create(Event.ObjectProximity, { "Hero", gate, "<", 20 }, function(near)
                    judged = judged + 1
                    local opens = friendly
                    if Object.IsDisguised(near[1]) then
                        opens = Object.HasLabel(Vehicle.GetFromRider(near[1]), "VZ")
                    end
                    if opens then Object.OpenGate(gate) end
                end)
                "#,
            )
            .exec()
            .unwrap();
        let mut opened = false;
        (steps.iter())
            .map(|&(disguise, honked)| {
                {
                    let mut w = world.borrow_mut();
                    w.disguise = disguise;
                    w.honk_heard = if honked { HONK_HEARD } else { 0.0 };
                }
                events.update_shared(0.1, &world);
                opened |= (world.borrow_mut().take_commands()).contains(&Command::OpenGate(70));
                (host.lua().globals().get("judged").unwrap(), opened)
            })
            .collect()
    }

    #[test]
    fn a_hostile_gate_opens_to_her_disguised_without_the_horn() {
        let at = |d| at_vz_gate("VZ", false, &[(Some(d), false)]);
        assert_eq!(at((100.0, true)), [(1, true)]);
        // Draining, but it still holds.
        assert_eq!(at((40.0, true)), [(1, true)]);
    }

    #[test]
    fn a_hostile_gate_stays_shut_to_her_undisguised_with_or_without_the_horn() {
        let at = |d, honked| at_vz_gate("VZ", false, &[(d, honked)]);
        // Not in disguise yet, or in none: no honk, not seen.
        assert_eq!(at(Some((60.0, false)), false), [(0, false)]);
        assert_eq!(at(None, false), [(0, false)]);
        // The honk that lets it see her has dropped her disguise
        // (0x824457F8), so it judges her as the PMC.
        assert_eq!(at(Some((0.0, false)), true), [(1, false)]);
    }

    /// Disguised as another faction, she is not shown to a gate that would
    /// open to the PMC until her honk has dropped the disguise: refused as
    /// that faction first, she might not be judged again.
    #[test]
    fn a_friendly_gate_waits_for_the_honk_of_her_disguised_as_another_faction() {
        let steps = [(Some((100.0, true)), false), (Some((0.0, false)), true)];
        assert_eq!(at_vz_gate("China", true, &steps), [(0, false), (1, true)]);
    }

    #[test]
    fn destroy_targets_each_report_their_death() {
        let (host, world) = setup();
        for g in [60, 61] {
            world
                .borrow_mut()
                .insert(g, Object::new(&format!("vza_beachguard_{g}"), [0.0; 3]));
        }
        let events = crate::events::Events::default();
        events.install(host.lua()).unwrap();
        host.lua()
            .load(
                r#"
                dead = {}
                local f = ObjectFilter.Create()
                ObjectFilter.AddObject(f, Pg.GetGuidByName("vza_beachguard_60"))
                ObjectFilter.AddObject(f, Pg.GetGuidByName("vza_beachguard_61"))
                Event.CreatePersistent(Event.ObjectDeath, {f}, function(g)
                    dead[#dead + 1] = Sys.GuidToString(g)
                end)
                Object.Kill(StringToGuid("60"))
                "#,
            )
            .exec()
            .unwrap();
        events.update_shared(0.1, &world);
        host.lua()
            .load("Object.Kill(Sys.StringToGuid('61'))")
            .exec()
            .unwrap();
        events.update_shared(0.1, &world);
        events.update_shared(0.1, &world);
        let dead: Vec<String> = host.lua().globals().get("dead").unwrap();
        assert_eq!(dead, ["0x0000003C", "0x0000003D"]);
    }

    // Only the template database's names are templates: `HqInterior`
    // looks like one but is the name the HQ scripts give the interiors
    // they spawn, and with none about it is nil, so `MrxUtil.SpawnActor`
    // spawns one.
    #[test]
    fn only_the_databases_names_are_templates() {
        let (host, world) = setup();
        assert!(world.borrow().is_template("Supply Drop (GL)"));
        assert!(world.borrow().is_template("oc"));
        assert!(!world.borrow().is_template("HqInterior"));
        let (interior, drop): (bool, bool) = host
            .lua()
            .load(
                r#"return Pg.GetGuidByName("HqInterior") == nil,
                    Pg.GetGuidByName("Supply Drop (GL)") ~= nil"#,
            )
            .eval()
            .unwrap();
        assert!(interior && drop);
        assert!(world.borrow().by_name("HqInterior").is_none());
    }

    #[test]
    fn supply_drops_spawn_templates_in_front_of_the_player() {
        let (host, world) = setup();
        let (x, y, z, same, name, gate): (f64, f64, f64, bool, String, bool) = host
            .lua()
            .load(
                r#"
                local crate = Pg.GetGuidByName("Supply Drop (GL)")
                local cargo = Pg.SpawnFromCamera(crate, 4, 1, true, Player.GetLocalCharacter(), false, true)
                local x, y, z = Pg.FindPointFromCamera(10, 50, 10)
                return x, y, z, crate == Pg.GetGuidByName("Supply Drop (GL)"),
                    __m2_object_name(cargo), Pg.GetGuidByName("vza001_gate") == nil
                "#,
            )
            .eval()
            .unwrap();
        // The hero faces +z (yaw 0) from (10, 0, 5).
        assert_eq!((x, y, z), (10.0, 50.0, 15.0));
        assert!(same && gate);
        assert_eq!(name, "Supply Drop (GL)");
        let commands = world.borrow_mut().take_commands();
        assert!(matches!(
            &commands[..],
            [Command::Spawn { what, position, .. }]
                if what == "Supply Drop (GL)" && *position == [10.0, 1.0, 9.0]
        ));
    }

    #[test]
    fn copters_deliver_winched_cargo() {
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            w.insert(80, Object::new("copter", [0.0, 100.0, 0.0]));
            let mut pilot = Object::new("pilot", [0.0, 100.0, 0.0]);
            *pilot.vehicle = Some(80);
            w.insert(81, pilot);
            w.insert(82, Object::new("crate", [0.0, 95.0, 0.0]));
        }
        let events = crate::events::Events::default();
        events.install(host.lua()).unwrap();
        host.lua()
            .load(
                r#"
                dropped = nil
                local copter, crate = Sys.StringToGuid("80"), Sys.StringToGuid("82")
                Object.AttachCargoToWinch(crate, copter)
                Ai.Deliver(Vehicle.GetDriver(copter) or Sys.StringToGuid("81"), 50, 0, 60, 0.5)
                Event.Create(Event.ObjectWinched, {crate, copter, "Detach"}, function(c)
                    dropped = Sys.GuidToString(c)
                    Object.DetachCargoFromWinch(c, copter)
                end)
                "#,
            )
            .exec()
            .unwrap();
        events.update_shared(0.1, &world);
        let dropped: Option<String> = host.lua().globals().get("dropped").unwrap();
        assert_eq!(dropped, None);
        let commands = world.borrow_mut().take_commands();
        assert!(matches!(
            commands.last(),
            Some(Command::Goal { guid: 81, location: Some(at), .. }) if *at == [50.0, 0.0, 60.0]
        ));
        let winched = |host: &ScriptHost| -> bool {
            host.lua()
                .load(r#"return Object.IsWinched(Sys.StringToGuid("82")) ~= nil"#)
                .eval()
                .unwrap()
        };
        // Hanging until it is let go over the place.
        assert!(winched(&host));
        assert!(arrived(&world, 81, [50.0, 0.0, 60.0]).is_empty());
        assert!(!winched(&host));
        assert_eq!(world.borrow().objects[&82].position, [50.0, 0.0, 60.0]);
        // Moved in play too, where the game may have put it down already.
        let commands = world.borrow_mut().take_commands();
        assert!(commands.iter().any(|c| matches!(
            c,
            Command::Move { guid: 82, position } if *position == [50.0, 0.0, 60.0]
        )));
        events.update_shared(0.1, &world);
        let dropped: String = host.lua().globals().get("dropped").unwrap();
        assert_eq!(dropped, "0x00000052");
    }

    // `lua_Ai_Squad` (0x82310428) tells its actions apart by these
    // hashes of their names.
    #[test]
    fn squad_actions_are_told_by_their_names_hash() {
        use super::squad_action::*;
        for (name, hash) in [
            ("AddUnit", ADD_UNIT),
            ("AddUnits", ADD_UNITS),
            ("RemoveUnit", REMOVE_UNIT),
            ("RemoveSquad", REMOVE_SQUAD),
            ("GetUnits", GET_UNITS),
            ("GetActiveUnits", GET_ACTIVE_UNITS),
            ("GetUnitCount", GET_UNIT_COUNT),
            ("GetActiveUnitCount", GET_ACTIVE_UNIT_COUNT),
            ("AddCommand", ADD_COMMAND),
        ] {
            assert_eq!(m2_assets::name_hash(name), hash, "{name}");
        }
    }

    // A squad's units are the links naming it (`SquadUnitLink`, values
    // from OilCon001's layer: the VZ Officer 0x10001d77 is in
    // `oc001.obj1.vzsquad1`, though not named for it); the active ones
    // are those alive; `AddUnit` moves a unit from its old squad
    // (0x82313C30), `RemoveUnit` and `RemoveSquad` drop links.
    #[test]
    fn a_squad_is_the_units_linked_to_it() {
        let (host, world) = setup();
        let (squad, other) = (0x1000_1d95, 0x1000_1d94);
        {
            let mut w = world.borrow_mut();
            w.insert(squad, Object::new("oc001.obj1.vzsquad1", [0.0; 3]));
            w.insert(other, Object::new("oc001.obj1.ocsquad1", [0.0; 3]));
            for (g, n) in [
                (0x1000_1d77, "VZ Officer 0x10001d77"),
                (0x1000_1d9b, "oc001.obj1.vz1 0x10001d9b"),
                (0x1000_1d9e, "oc001.obj1.vz1 0x10001d9e"),
                (0x1000_1d96, "oc001.obj1.oc1 0x10001d96"),
            ] {
                w.insert(g, Object::new(n, [0.0; 3]));
            }
            w.objects.get_mut(&0x1000_1d9e).unwrap().alive = false;
            w.squad_units = HashMap::from([
                (0x1000_1d77, squad),
                (0x1000_1d9b, squad),
                (0x1000_1d9e, squad),
                (0x1000_1d96, other),
            ]);
        }
        let run = |code: &str| -> Vec<i64> { host.lua().load(code).eval::<Vec<i64>>().unwrap() };
        let pre = "local s = Pg.GetGuidByName('oc001.obj1.vzsquad1')                    local o = Pg.GetGuidByName('oc001.obj1.ocsquad1') ";
        assert_eq!(
            run(&format!(
                "{pre} return {{ #Ai.Squad{{SquadGuid = s, Action = 'GetUnits'}},                  #Ai.Squad{{SquadGuid = s, Action = 'GetActiveUnits'}},                  Ai.Squad{{SquadGuid = s, Action = 'GetUnitCount'}},                  Ai.Squad{{Squad = 'oc001.obj1.vzsquad1', Action = 'GetActiveUnitCount'}} }}"
            )),
            [3, 2, 3, 2]
        );
        // The officer moves to the other squad; one leaves; then the squad
        // goes.
        assert_eq!(
            run(&format!(
                "{pre} Ai.Squad{{SquadGuid = o, Action = 'AddUnit', Guid = Pg.GetGuidByName('VZ Officer 0x10001d77')}}                  Ai.Squad{{SquadGuid = s, Action = 'RemoveUnit', Guid = Pg.GetGuidByName('oc001.obj1.vz1 0x10001d9b')}}                  local a = Ai.Squad{{SquadGuid = s, Action = 'GetUnitCount'}}                  local b = Ai.Squad{{SquadGuid = o, Action = 'GetUnitCount'}}                  Ai.Squad{{SquadGuid = o, Action = 'RemoveSquad'}}                  return {{ a, b, Ai.Squad{{SquadGuid = o, Action = 'GetUnitCount'}} }}"
            )),
            [1, 2, 0]
        );
        let none: bool = host
            .lua()
            .load("return Ai.Squad{ Action = 'GetUnits' } == false")
            .eval()
            .unwrap();
        assert!(none);
    }

    /// OilCon020's survivor sent to the jeep, and a goal without its
    /// target, which is not built: nil, and the first one stands.
    #[test]
    fn an_enter_goal_is_an_order_and_one_without_a_target_is_none() {
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            w.insert(50, Object::new("survivor", [0.0; 3]));
            w.insert(60, Object::new("jeep", [9.0, 0.0, 0.0]));
            w.take_commands();
        }
        let (some, none): (bool, bool) = host
            .lua()
            .load(
                r#"local a = Ai.Goal{ AIGuid = 50, Goal = 'Enter', Target = 60,
                    Callback = function(_, ok) heard = ok end }
                return a ~= nil, Ai.Goal{ AIGuid = 50, Goal = 'Enter', Role = 'driver' } == nil"#,
            )
            .eval()
            .unwrap();
        assert!(some && none);
        let order = crate::ai_order::Order::Enter {
            target: 60,
            role: -1,
        };
        let given = world.borrow_mut().take_commands();
        assert_eq!(given, [Command::Order { guid: 50, order }]);
        assert!(goal_ended(&world, 50, true).is_empty());
        assert_eq!(host.lua().globals().get::<i64>("heard").unwrap(), 1);
    }

    /// Runs `code` with `go(x, fields)` giving 50 a `MoveTo` to x whose
    /// callback adds "x:result" to `heard`, and what came of it.
    fn goals(host: &ScriptHost, code: &str) -> Value {
        host.lua()
            .load(format!(
                r#"heard = heard or ""
                function go(x, more)
                    local t = {{ AIGuid = 50, Goal = "MoveTo", Location = {{ x, 0, 0 }},
                        Callback = function(_, ok) heard = heard .. x .. ":" .. ok .. " " end }}
                    for k, v in pairs(more or {{}}) do t[k] = v end
                    return Ai.Goal(t)
                end
                {code}"#
            ))
            .eval()
            .unwrap()
    }

    /// Where the `MoveTo`s among the commands waiting go, by x; a clear is
    /// -1.
    fn sent(world: &Shared) -> Vec<f32> {
        let commands = world.borrow_mut().take_commands();
        commands
            .iter()
            .filter_map(|c| match c {
                Command::Goal { location, .. } => location.map(|l| l[0]),
                Command::ClearGoals { .. } => Some(-1.0),
                _ => None,
            })
            .collect()
    }

    /// 0x822CEF18, 0x822CF1A0: goals are carried out in the order given,
    /// and one that fails doesn't take the next with it.
    #[test]
    fn goals_wait_their_turn_and_a_failure_starts_the_next() {
        let (host, world) = setup();
        world.borrow_mut().take_commands();
        goals(&host, "go(1) go(2) go(3)");
        assert_eq!(sent(&world), [1.0]);
        assert!(goal_ended(&world, 50, false).is_empty());
        assert_eq!(sent(&world), [2.0]);
        assert!(goal_ended(&world, 50, true).is_empty());
        assert_eq!(sent(&world), [3.0]);
        assert!(goal_ended(&world, 50, true).is_empty());
        assert!(goal_ended(&world, 50, true).is_empty());
        assert!(sent(&world).is_empty());
        let heard: String = host.lua().globals().get("heard").unwrap();
        assert_eq!(heard, "1:0 2:1 3:1 ");
    }

    /// The 17th is not taken (0x822CEF18: more than 15 there already).
    #[test]
    fn a_queue_holds_16_goals() {
        let (host, _) = setup();
        let last = goals(
            &host,
            "for i = 1, 15 do go(i) end return go(16) * 100 + go(17)",
        );
        assert_eq!(num(Some(&last)), Some(1599.0));
    }

    /// `Force` empties the queue with nobody told, ids from 1 again
    /// (0x822CEE48), also from the callback of the one that just ended.
    #[test]
    fn a_forced_goal_takes_the_place_of_all_of_them() {
        let (host, world) = setup();
        world.borrow_mut().take_commands();
        let id = goals(
            &host,
            "go(1) go(2) return go(3, { Force = true, Callback = function()
                heard = heard .. 'x' go(5, { Force = true }) end }) * 10 + go(4)",
        );
        assert_eq!(num(Some(&id)), Some(12.0));
        assert_eq!(sent(&world), [1.0, -1.0, 3.0]);
        assert!(goal_ended(&world, 50, true).is_empty());
        assert_eq!(sent(&world), [4.0, -1.0, 5.0]);
        let heard: String = host.lua().globals().get("heard").unwrap();
        assert_eq!(heard, "x");
    }

    /// `MrxTransit` waits its helicopter on an `Idle` and takes that back
    /// by its handle before the landing (0x822CF020).
    #[test]
    fn a_goal_is_taken_back_by_its_handle() {
        let (host, world) = setup();
        world.borrow_mut().take_commands();
        let found = goals(
            &host,
            "local idle = Ai.Goal{ AIGuid = 50, Goal = 'Idle' }
             go(1) local second = go(2)
             assert(Ai.RemoveGoal{ AIGuid = 50, Handle = second })
             assert(not Ai.RemoveGoal{ AIGuid = 50, Handle = second })
             return Ai.RemoveGoal{ AIGuid = 50, Handle = idle }",
        );
        assert_eq!(found, Value::Boolean(true));
        assert_eq!(sent(&world), [-1.0, 1.0]);
        assert!(goal_ended(&world, 50, true).is_empty());
        assert!(sent(&world).is_empty());
        let heard: String = host.lua().globals().get("heard").unwrap();
        assert_eq!(heard, "1:1 ");
    }

    /// 0x822D0258: anchored to its spot, it is sent nowhere.
    #[test]
    fn one_anchored_to_its_spot_takes_no_goal_to_move() {
        let (host, world) = setup();
        world.borrow_mut().take_commands();
        let refused = goals(
            &host,
            "Ai.Anchor{ AIGuid = 50, AnchorRadius = 0 } return go(1)",
        );
        assert_eq!(num(Some(&refused)), Some(0.0));
        assert!(sent(&world).is_empty());
        assert!(answer_asset_loads(&world).is_empty());
        let heard: String = host.lua().globals().get("heard").unwrap();
        assert_eq!(heard, "1:0 ");
        let taken = goals(
            &host,
            "Ai.Anchor{ AIGuid = 50, AnchorRadius = 30 } return go(2)",
        );
        assert_eq!(num(Some(&taken)), Some(1.0));
        assert_eq!(sent(&world), [2.0]);
    }

    /// 0x822AF0E0: a helicopter's `Idle` is done once those aboard are
    /// out, and what its driver was given meanwhile starts.
    #[test]
    fn an_idle_is_done_once_a_deployment_is_over() {
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            let mut pilot = Object::new("pilot", [0.0; 3]);
            *pilot.vehicle = Some(50);
            w.insert(51, pilot);
            w.take_commands();
        }
        goals(
            &host,
            "Ai.Goal{ AIGuid = 51, Goal = 'Idle' }
             go(7, { AIGuid = 51 })
             Ai.Deploy{ Vehicle = 50, Role = 'Passenger' }",
        );
        assert_eq!(sent(&world), [7.0]);
    }

    /// OilCon001's squads are told to keep within a boundary: an order
    /// for each member, each with the callback.
    #[test]
    fn a_squads_command_goes_to_each_member() {
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            for g in [50, 60, 70] {
                w.insert(g, Object::new("vz", [0.0; 3]));
            }
            w.squad_units = HashMap::from([(50, 70), (60, 70)]);
            w.take_commands();
        }
        host.lua()
            .load(
                r#"failed = 0
                Ai.Squad{ SquadGuid = 70, Action = 'AddCommand', Goal = 'MoveWithinBoundary',
                    Target = 70, Callback = function(_, ok)
                        if ok == 0 then failed = failed + 1 end end }"#,
            )
            .exec()
            .unwrap();
        let order = crate::ai_order::Order::MoveWithinBoundary;
        let given = world.borrow_mut().take_commands();
        assert_eq!(
            given,
            [
                Command::Order { guid: 50, order },
                Command::Order { guid: 60, order }
            ]
        );
        assert!(goal_ended(&world, 50, false).is_empty());
        assert!(goal_ended(&world, 60, false).is_empty());
        assert_eq!(host.lua().globals().get::<i64>("failed").unwrap(), 2);
    }

    #[test]
    fn a_delivery_hears_its_cargo_let_go_by_any_carrier() {
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            w.insert(80, Object::new("copter", [0.0, 100.0, 0.0]));
            let mut pilot = Object::new("pilot", [0.0, 100.0, 0.0]);
            *pilot.vehicle = Some(80);
            w.insert(81, pilot);
            w.insert(82, Object::new("post", [0.0, 95.0, 0.0]));
        }
        let events = crate::events::Events::default();
        events.install(host.lua()).unwrap();
        // As `MrxTaskObjectiveDeliver` waits for cargo that reached its
        // place still hanging (OilCon002's listening posts).
        host.lua()
            .load(
                r#"
                heard = nil
                local copter, post = Sys.StringToGuid("80"), Sys.StringToGuid("82")
                Object.AttachCargoToWinch(post, copter)
                "#,
            )
            .exec()
            .unwrap();
        // It was hooked on a while ago.
        events.update_shared(0.1, &world);
        host.lua()
            .load(
                r#"
                local post = Sys.StringToGuid("82")
                Event.Create(Event.ObjectWinched, {post, 0, "any"}, function(c)
                    heard = Object.IsWinched(c) == nil and "free" or "held"
                end)
                "#,
            )
            .exec()
            .unwrap();
        events.update_shared(0.1, &world);
        let heard =
            |host: &ScriptHost| -> Option<String> { host.lua().globals().get("heard").unwrap() };
        assert_eq!(heard(&host), None);
        assert!(arrived(&world, 81, [50.0, 0.0, 60.0]).is_empty());
        events.update_shared(0.1, &world);
        assert_eq!(heard(&host).as_deref(), Some("free"));
    }

    /// `Event.ObjectWinched` as the 360 reads it: the mode by its first
    /// letters (not "a" detach, "an" any, else attach), fired on the hook
    /// or the release, passing cargo, carrier and "attach"/"detach".
    #[test]
    fn winch_events_fire_on_hook_and_release_by_mode() {
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            w.insert(80, Object::new("copter", [0.0, 100.0, 0.0]));
            w.insert(82, Object::new("crate", [0.0, 95.0, 0.0]));
        }
        let events = crate::events::Events::default();
        events.install(host.lua()).unwrap();
        host.lua()
            .load(
                r#"
                log = {}
                local copter, box = Sys.StringToGuid("80"), Sys.StringToGuid("82")
                local names = { [copter] = "80", [box] = "82" }
                local function note(t) return function(cargo, carrier, how)
                    log[#log + 1] = t .. " " .. names[cargo] .. " "
                        .. names[carrier] .. " " .. how
                end end
                Event.CreatePersistent(Event.ObjectWinched, {box, copter, "Attach"}, note("att"))
                Event.CreatePersistent(Event.ObjectWinched, {box, 0, "Detach"}, note("det"))
                Event.CreatePersistent(Event.ObjectWinched, {box, 0, "any"}, note("any"))
                "#,
            )
            .exec()
            .unwrap();
        // The first look records it unhooked: nothing fires.
        events.update_shared(0.1, &world);
        let log = |host: &ScriptHost| -> Vec<String> { host.lua().globals().get("log").unwrap() };
        assert!(log(&host).is_empty());
        host.lua()
            .load("Object.AttachCargoToWinch(Sys.StringToGuid('82'), Sys.StringToGuid('80'))")
            .exec()
            .unwrap();
        events.update_shared(0.1, &world);
        let mut got = log(&host);
        got.sort();
        assert_eq!(got, ["any 82 80 attach", "att 82 80 attach"]);
        host.lua()
            .load("Object.DetachCargoFromWinch(Sys.StringToGuid('82'))")
            .exec()
            .unwrap();
        events.update_shared(0.1, &world);
        let mut got = log(&host);
        got.sort();
        assert_eq!(
            got,
            [
                "any 82 80 attach",
                "any 82 80 detach",
                "att 82 80 attach",
                "det 82 80 detach"
            ]
        );
    }
    #[test]
    fn menus_build_widgets_and_math_has_the_basics() {
        let (host, _) = setup();
        let (a, b, w, m, kids, left, guid): (i64, i64, f64, f64, i64, i64, String) = host
            .lua()
            .load(
                r#"
                local a = _GuiInternal.CreateWidget("x")
                local b = _GuiInternal.CreateFlashWidget("y")
                _GuiInternal.SetWidgetVisible(a, true)
                local w = _GuiInternal.GetWidgetViewport(a)
                _GuiInternal.AddWidgetChild(a, b)
                _GuiInternal.AddWidgetChild(a, _GuiInternal.CreateWidget("z"))
                local list, count = _GuiInternal.GetWidgetChildren(a)
                assert(list[1] == b and #list == count)
                local t = Table.Create(count, 0)
                for k, id in ipairs(list) do Table.InsertI(t, id * 10, k) end
                assert(t[1] == 20 and #t == 2)
                _GuiInternal.RemoveWidgetChild(a, b)
                local _, left = _GuiInternal.GetWidgetChildren(a)
                return a, b, w, Math.min(3, 2), count, left,
                    Sys.GuidToString(Sys.StringToGuid("0x10"))
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!((a, b, w, m, kids, left), (1, 2, 0.0, 2.0, 2, 1));
        assert_eq!(guid, "0x00000010");
    }

    #[test]
    fn crewed_vehicles_spawn_with_a_pilot_and_the_player_has_fuel() {
        let (host, _) = setup();
        let (pilot, riders, fuel, slots, version): (String, i64, f64, i64, i64) = host
            .lua()
            .load(
                r#"
                local copter = Pg.Spawn("Mi26 (VZA Intro) (Driver)", 0, 50, 0, 0)
                local jeep = Pg.Spawn("M151 Softtop (VZ)", 5, 0, 0, 0)
                assert(Vehicle.GetDriver(jeep) == nil)
                assert(Sound.GetAudioDir() .. "\\vo_x." .. Gui.GetLanguageName() == "data\\Audios\\vo_x.english")
                Player.SetFuel(40)
                return __m2_object_name(Vehicle.GetDriver(copter)), #Vehicle.GetRiders(copter),
                    Player.GetFuel(), Player.GetMaximumPlayers(), Sound._GetLibVersion()
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(
            (pilot.as_str(), riders, fuel, slots, version),
            (PILOT, 1, 40.0, 1, 10)
        );
    }

    #[test]
    fn a_passenger_is_never_the_driver() {
        // PmcCon003's taxi: she (guid 1, the lowest) boards Ewan's
        // helicopter as a passenger; the scripts send its driver home, and
        // that must be its pilot, not her (360: 0x8229C958 takes only the
        // driver's seat).
        let (host, world) = setup();
        let (copter, pilot): (u32, String) = {
            let v = host
                .lua()
                .load(
                    r#"local c = Pg.Spawn("Mi26 (VZA Intro) (Driver)", 0, 50, 0, 0)
                    return c, __m2_object_name(Vehicle.GetDriver(c))"#,
                )
                .eval::<(Value, String)>()
                .unwrap();
            (id(Some(&v.0)).unwrap(), v.1)
        };
        assert_eq!(pilot, PILOT);
        world.borrow_mut().seat(1, copter, true);
        let (driver, passengers, others): (String, i64, i64) = host
            .lua()
            .load(
                r#"local c = ...
                return __m2_object_name(Vehicle.GetDriver(c)), #Vehicle.GetRiders(c, "p"),
                    #Vehicle.GetRiders(c)"#,
            )
            .call(crate::events::guid_value(copter))
            .unwrap();
        assert_eq!((driver.as_str(), passengers, others), (PILOT, 1, 2));
        // Seated by the scripts with a seat letter: `"p"` rides, `"d"`
        // drives; out again, the seat no longer counts.
        let jeep: Value = host
            .lua()
            .load(
                r#"local j = Pg.Spawn("M151 Softtop (VZ)", 5, 0, 0, 0)
                Vehicle.Enter(j, Sys.StringToGuid("1"), "p", true)
                assert(Vehicle.GetDriver(j) == nil)
                Vehicle.Exit(j, Sys.StringToGuid("1"))
                Vehicle.Enter(j, Sys.StringToGuid("1"), "D", true)
                return j"#,
            )
            .eval()
            .unwrap();
        let j = id(Some(&jeep)).unwrap();
        assert_eq!(world.borrow().driver_of(j), Some(1));
        assert!(seat_not_driving(b'p') && seat_not_driving(b'G') && !seat_not_driving(b'd'));
    }

    #[test]
    fn a_support_helicopter_comes_with_the_driver_its_template_seats() {
        let (host, world) = setup();
        world
            .borrow_mut()
            .template_drivers
            .insert("ah1z (ewan)".into(), "Recruit Ewen Garret".into());
        let pilot: String = host
            .lua()
            .load(
                r#"local copter = Pg.Spawn("AH1Z (Ewan)", 0, 50, 0, 0)
                return __m2_object_name(Vehicle.GetDriver(copter))"#,
            )
            .eval()
            .unwrap();
        assert_eq!(pilot, "Recruit Ewen Garret");
    }

    #[test]
    fn the_current_players_are_a_count_and_all_players_a_list() {
        let (host, _world) = setup();
        let (more, n): (bool, usize) = host
            .lua()
            .load("return 1 < Player.GetCurrentPlayers(), #Player.GetAllPlayers()")
            .eval()
            .unwrap();
        assert_eq!((more, n), (false, 1));
    }

    #[test]
    fn an_object_removed_alive_is_gone_not_dead() {
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            w.insert(80, Object::new("JetCon001_BunkerBuster03", [0.0; 3]));
            w.insert(81, Object::new("VZ Soldier", [0.0; 3]));
        }
        host.lua()
            .load("Object.Remove(Pg.GetGuidByName('JetCon001_BunkerBuster03')) Object.Kill(Pg.GetGuidByName('VZ Soldier'))")
            .exec()
            .unwrap();
        let w = world.borrow();
        assert_eq!((w.died(80), w.died(81)), (false, true));
    }

    // From the 360 code: one death message a life, with the damage that
    // did it; taken out of the world is told apart from that.
    #[test]
    fn a_death_and_a_removal_are_each_told_once() {
        let (host, world) = setup();
        let told = || {
            let mut w = world.borrow_mut();
            [0, 1, 2].map(|c| w.queues.take(c, 9))
        };
        told();
        host.lua()
            .load("Object.SetHealth(50, 1) Object.Kill(50) Object.Kill(50)")
            .exec()
            .unwrap();
        // Setting the health is no damage.
        assert_eq!(
            told(),
            [
                vec![Message::Hurt(50)],
                vec![],
                vec![Message::Died(Death::of(50, None))]
            ]
        );
        host.lua()
            .load("Object.Remove(50) Object.Remove(50)")
            .exec()
            .unwrap();
        assert_eq!(told(), [vec![], vec![Message::Removed(50)], vec![]]);
    }

    #[test]
    fn a_gate_the_scripts_shut_is_told_fully_closed() {
        let (host, world) = setup();
        host.lua().load("Object.CloseGate(7)").exec().unwrap();
        host.lua().load("Object.OpenGate(7)").exec().unwrap();
        assert_eq!(
            world.borrow_mut().queues.take(15, 9),
            [Message::Physics(7, "gatefullyclosed")]
        );
    }

    #[test]
    fn the_scripts_save_requests_reach_the_game_with_their_slots() {
        let (host, world) = setup();
        host.lua()
            .load(r#"Pg.SaveGame("retry") Sys.RequestAutosave(true, "VzaCon001", 600, 2)"#)
            .exec()
            .unwrap();
        let saves: Vec<Command> = world
            .borrow_mut()
            .take_commands()
            .into_iter()
            .filter(|c| matches!(c, Command::Save { .. }))
            .collect();
        assert_eq!(
            saves,
            [
                Command::Save {
                    slot: "retry".into()
                },
                Command::Save {
                    slot: AUTOSAVE.into()
                }
            ]
        );
        // What the record will be stamped with (0x82345D70).
        assert_eq!(
            world.borrow().autosave_info,
            crate::save_record::AutosaveInfo {
                mission_on: true,
                contract: "VzaCon001".into(),
                played: 600.0,
                percent: 100,
            }
        );
    }

    // From the 360 code (0x8230C880): every `Pg.LoadGame` sets the flag
    // `Pg.LoadIsRetry` answers to whether its slot was "retry", and the
    // retry slot loads only the save kept in memory.
    #[test]
    fn load_game_retry_loads_only_a_kept_retry_save_and_sets_load_is_retry() {
        let (host, world) = setup();
        let eval = |code: &str| -> bool { host.lua().load(code).eval().unwrap() };
        assert!(!eval("return Pg.LoadIsRetry()"));
        assert!(!eval(r#"return Pg.LoadGame("retry")"#), "nothing kept yet");
        assert!(eval("return Pg.LoadIsRetry()"));
        assert!(!world.borrow().retry_load);
        world.borrow_mut().retry_save = Some("{}".into());
        assert!(eval(r#"return Pg.LoadGame("retry")"#));
        assert!(world.borrow().retry_load, "the game is asked to load it");
        assert!(eval("return Pg.LoadIsRetry()"));
        assert!(!eval(r#"return Pg.LoadGame("InitialSaveData")"#));
        assert!(!eval("return Pg.LoadIsRetry()"), "another slot clears it");
    }

    #[test]
    fn load_game_says_a_save_loads_only_while_one_is_pending() {
        let (host, world) = setup();
        let ask = || -> bool {
            host.lua()
                .load(r#"return Pg.LoadGame("InitialSaveData")"#)
                .eval()
                .unwrap()
        };
        assert!(!ask(), "a new game");
        world.borrow_mut().saved = Some("{}".into());
        assert!(ask(), "a save to load");
    }

    // `pursuitcopter`'s `FindLZ` test: its sizes reach the game's search
    // (by the 360's field names, 0x82312540), and its callback hears the
    // search's outcome, `(found, x, y, z)`, only once the game answers.
    #[test]
    fn a_drop_zone_test_waits_for_the_games_search_and_hears_its_outcome() {
        let (host, world) = setup();
        world.borrow_mut().search_drop_zones();
        host.lua()
            .load(
                r#"heard = nil
                ok = Ai.TestDropZone({ Callback = function(found, x, y, z)
                        heard = { found, x, y, z } end,
                    Location = { 1, 2, 3 }, InnerRadius = 6,
                    InnerHeightTolerance = 1, OuterRadius = 19,
                    OuterHeightTolerance = 2.5, HeightMax = 20,
                    SearchRadius = 40, Water = false })"#,
            )
            .exec()
            .unwrap();
        let tests = world.borrow().drop_tests();
        assert_eq!(tests.len(), 1);
        let (id, at, zone) = tests[0];
        assert_eq!(at, [1.0, 2.0, 3.0]);
        assert_eq!(
            zone,
            DropZone {
                search_radius: 40.0,
                inner_radius: 6.0,
                outer_radius: 19.0,
                inner_height: 1.0,
                outer_height: 2.5,
                height_max: 20.0,
                water: false,
                no_height_restriction: false,
            }
        );
        let heard = || -> Value { host.lua().load("return heard").eval().unwrap() };
        assert!(answer_drop_tests(&world).is_empty());
        assert!(matches!(heard(), Value::Nil), "not yet searched");
        world
            .borrow_mut()
            .answer_drop_test(id, false, [4.0, 5.0, 6.0]);
        assert!(answer_drop_tests(&world).is_empty());
        let got: (bool, f32, f32, f32) = host
            .lua()
            .load("return heard[1], heard[2], heard[3], heard[4]")
            .eval()
            .unwrap();
        assert_eq!(got, (false, 4.0, 5.0, 6.0));
        assert!(world.borrow().drop_tests().is_empty());
    }

    #[test]
    fn a_landing_on_a_target_lands_where_the_target_is() {
        let (host, world) = setup();
        world
            .borrow_mut()
            .insert(60, Object::new("TransitHeli_Landing", [7.0, 8.0, 9.0]));
        host.lua()
            .load(
                r#"Ai.Goal({ AIGuid = Sys.StringToGuid("0x1"), Goal = "HeliLand",
                    Target = Pg.GetGuidByName("TransitHeli_Landing"), Haste = 0.3 })"#,
            )
            .exec()
            .unwrap();
        assert!(matches!(
            world.borrow_mut().take_commands().last(),
            Some(Command::Goal { location: Some(at), target: Some(60), .. }) if *at == [7.0, 8.0, 9.0]
        ));
    }

    #[test]
    fn a_goal_callback_hears_who_had_the_goal_and_that_it_was_done() {
        let (host, world) = setup();
        host.lua()
            .load(
                r#"Ai.Goal({ AIGuid = Sys.StringToGuid("0x1"), Goal = "HeliLand",
                    Location = { 1, 2, 3 }, Callback = function(me, pilot, result)
                        heard = { me, __m2_object_name(pilot), result } end,
                    CallbackData = { "copter" } })"#,
            )
            .exec()
            .unwrap();
        assert!(goal_finished(&world, 1).is_empty());
        let (me, pilot, result): (String, String, i64) = host
            .lua()
            .load("return heard[1], heard[2], heard[3]")
            .eval()
            .unwrap();
        assert_eq!(
            (me.as_str(), pilot.as_str(), result),
            ("copter", "Mattias", 1)
        );
    }

    // From the 360 code (0x822D94D8): a `PathMove` that fails (its task
    // gives 4, stuck past its `Timeout`) calls back with 0.
    #[test]
    fn a_failed_path_move_calls_back_with_0() {
        let (host, world) = setup();
        world
            .borrow_mut()
            .insert(60, Object::new("Path_Test", [0.0, 0.0, 0.0]));
        host.lua()
            .load(
                r#"Ai.Goal({ AIGuid = Sys.StringToGuid("0x1"), Goal = "PathMove",
                    Target = Pg.GetGuidByName("Path_Test"), Timeout = 5,
                    Callback = function(me, who, result) heard = result end,
                    CallbackData = { "tank" } })"#,
            )
            .exec()
            .unwrap();
        assert!(matches!(
            world.borrow_mut().take_commands().last(),
            Some(Command::Goal { path: Some(p), .. }) if p.timeout == 5.0
        ));
        assert!(goal_ended(&world, 1, false).is_empty());
        let result: i64 = host.lua().load("return heard").eval().unwrap();
        assert_eq!(result, 0);
    }

    #[test]
    fn strikes_collect_what_is_near_by_kind_and_measure_to_points() {
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            let mut tank = Object::new("Tank", [20.0, 0.0, 0.0]);
            tank = tank.with_labels(["Vehicle", "Tank"]);
            w.insert(60, tank);
            let mut far = Object::new("Tank", [500.0, 0.0, 0.0]);
            far = far.with_labels(["Tank"]);
            w.insert(61, far);
        }
        let (tanks, ground, flying, d): (i64, i64, i64, f64) = host
            .lua()
            .load(
                r#"return #Pg.FastCollectTanks(0, 0, 0, 200),
                    #Pg.FastCollectGroundVehicles(0, 0, 0, 200),
                    #Pg.FastCollectFlying(0, 0, 0, 200),
                    Object.GetDistanceFrom(Sys.StringToGuid("0x1"), 10, 0, 8)"#,
            )
            .eval()
            .unwrap();
        // The tank and the jeep are ground vehicles; the far tank is out.
        assert_eq!((tanks, ground, flying), (1, 2, 0));
        assert!((d - 3.0).abs() < 1e-5);
    }

    #[test]
    fn an_outpost_tells_its_attackers_from_its_defenders() {
        // `Outpost.CallForRushers` collects one side's people by the
        // capture point; `RusherGoalFulfilled` then compares each one's
        // faction with the outpost's `sAttackers` and `sDefenders`.
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            for (g, name) in [(70, "Chinese Soldier"), (71, "VZ Heavy (Light MG)")] {
                let mut o = Object::new(name, [5.0, 0.0, 0.0]);
                o = o.with_labels(["Soldier"]);
                w.insert(g, o);
            }
        }
        let (china, all, same, other): (i64, i64, bool, bool) = host
            .lua()
            .load(
                r#"local china = Pg.FastCollectHumans(0, 0, 0, 50, "China")
                local all = Pg.FastCollectHumans(0, 0, 0, 50, "China||VZ")
                local c = Ai.GetFactionGuid(china[1])
                return #china, #all, c == Pg.GetGuidByName("China"),
                    c == Pg.GetGuidByName("VZ")"#,
            )
            .eval()
            .unwrap();
        assert_eq!((china, all, same, other), (1, 2, true, false));
    }

    // AllCon053: the outpost sent for soldiers killed beside it, one after
    // another, 20 s each, while the living stood by.
    #[test]
    fn the_dead_are_not_among_the_humans_collected() {
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            for g in [70, 71] {
                let o = Object::new("Allied Airborne", [5.0, 0.0, 0.0]);
                w.insert(g, o.with_labels(["Soldier"]));
            }
            w.objects.get_mut(&70).unwrap().alive = false;
        }
        let (n, living): (i64, bool) = host
            .lua()
            .load(
                r#"local all = Pg.FastCollectHumans(0, 0, 0, 50, "Allied")
                return #all, Object.IsAlive(all[1])"#,
            )
            .eval()
            .unwrap();
        assert_eq!((n, living), (1, true));
    }

    // From the 360 code (0x822D12A8): a follow role's callback hears its
    // data, the follower, and why the role ended.
    #[test]
    fn a_follow_role_callback_hears_why_it_ended() {
        let (host, world) = setup();
        host.lua()
            .load(
                r#"Ai.Role({ AIGuid = Sys.StringToGuid("0x1"), Role = "Follow",
                    Target = Sys.StringToGuid("0x1"), Callback = function(me, who, why)
                        heard = { me, why } end, CallbackData = { "escort" } })"#,
            )
            .exec()
            .unwrap();
        assert!(role_ended(&world, host.lua(), 1, "targettoofar").is_empty());
        let (me, why): (String, String) =
            host.lua().load("return heard[1], heard[2]").eval().unwrap();
        assert_eq!((me.as_str(), why.as_str()), ("escort", "targettoofar"));
        // Heard once: the role is over.
        host.lua().load("heard = nil").exec().unwrap();
        assert!(role_ended(&world, host.lua(), 1, "targettoofar").is_empty());
        assert!(
            host.lua()
                .load("return heard")
                .eval::<Value>()
                .unwrap()
                .is_nil()
        );
    }

    #[test]
    fn a_follow_role_reaches_the_game_and_another_role_ends_it() {
        // `MrxFollow` gives a released VIP `Follow` on her, and `Idle`
        // when it lets him go.
        let (host, world) = setup();
        host.lua()
            .load(
                r#"Ai.Role({ AIGuid = Sys.StringToGuid("0x70"), Role = "Follow",
                    Target = Sys.StringToGuid("0x1"), MinDistance = 2, MoveDistance = 4,
                    MaxDistance = 30 })
                Ai.Role({ AIGuid = Sys.StringToGuid("0x70"), Role = "Idle" })"#,
            )
            .exec()
            .unwrap();
        let commands = world.borrow_mut().take_commands();
        assert!(matches!(
            commands.as_slice(),
            [
                Command::Follow {
                    guid: 0x70,
                    target: Some(1),
                    near: 4.0,
                    role: Some(r),
                },
                Command::Follow {
                    guid: 0x70,
                    target: None,
                    near: 7.0,
                    role: None,
                }
            ] if r.max_distance == 30.0 && r.min_distance == 2.0
        ));
    }

    // `Object.FadeOut(object, seconds, true)` (OilCon001's executive): it
    // goes once faded, as `Object.Remove` has it go; without the flag it
    // stays (0x821B8630).
    #[test]
    fn an_object_faded_out_with_the_flag_goes_once_faded() {
        let (host, world) = setup();
        world
            .borrow_mut()
            .insert(51, Object::new("_global_veh_jeep 0x0002", [5.0, 0.0, 0.0]));
        host.lua()
            .load(
                "Object.FadeOut(Sys.StringToGuid('0x32'), 2, true)                  Object.FadeOut(Sys.StringToGuid('0x33'), 2)",
            )
            .exec()
            .unwrap();
        world.borrow_mut().tick_fades(1.0);
        assert!(world.borrow().objects.contains_key(&50), "fading");
        world.borrow_mut().tick_fades(1.5);
        let w = world.borrow();
        assert!(!w.objects.contains_key(&50), "gone");
        assert!(w.commands.contains(&Command::Remove(50)));
        assert!(w.objects.contains_key(&51), "no flag: it stays");
        assert!(!w.commands.contains(&Command::Remove(51)));
        assert!(w.fades.is_empty());
    }

    #[test]
    fn a_copied_object_filter_changes_on_its_own() {
        // `MrxTaskObjectiveRelease` copies its targets' filter, takes the
        // players out of the copy (a list of them), and drops each target
        // from it as she comes near.
        let (host, _) = setup();
        let (orig, copy, players): (i64, i64, bool) = host
            .lua()
            .load(
                r#"local f = ObjectFilter.Create()
                ObjectFilter.AddObject(f, Sys.StringToGuid("0x70"))
                ObjectFilter.AddObject(f, Sys.StringToGuid("0x71"))
                ObjectFilter.UsePlayers(f, true)
                local c = ObjectFilter.Copy(f)
                ObjectFilter.RemoveObject(c, { Sys.StringToGuid("0x70") })
                return #f.objs, #c.objs,
                    ObjectFilter.GetCoopPlayerGuid(c) == Player.GetAnyCharacter()"#,
            )
            .eval()
            .unwrap();
        // The players are the any-player wildcard, an entry of its own.
        assert_eq!((orig, copy, players), (3, 2, true));
    }

    // From the 360 code (ObjectFilter natives 0x823587B0..0x82358ED8):
    // the player wildcards (#507) are entries of a filter. Each objective
    // module builds its target filter from `vTgtInclude`; VzaCon001's
    // "Land on the beach" gives `Player.GetAllCharacters()`.
    #[test]
    fn a_filter_of_the_player_wildcards_finds_her_for_every_objective() {
        let (host, _) = setup();
        let r: Vec<bool> = host
            .lua()
            .load(
                r#"local her = Player.GetLocalCharacter()
                local all, any = Player.GetAllCharacters(), Player.GetAnyCharacter()
                local f = ObjectFilter.Create()
                ObjectFilter.AddObject(f, all)
                -- Deliver: the player delivery (`GetCoopPlayerGuid` is the
                -- wildcard itself, compared with GetAllCharacters).
                local coop = ObjectFilter.GetCoopPlayerGuid(f)
                -- Destroy, Action, EnterVehicle: the target list, the
                -- wildcard first, then her.
                local objs = ObjectFilter.GetObjects(f, false)
                -- Verify and the death events: the filter test.
                local u = ObjectFilter.Create()
                ObjectFilter.UsePlayers(u)
                local g = ObjectFilter.Create()
                ObjectFilter.AddObject(g, Sys.StringToGuid("0x70"))
                return {
                    coop == all, coop ~= any,
                    #objs == 2, objs[1] == all, objs[2] == her,
                    #ObjectFilter.GetObjects(f, true) == 0,
                    ObjectFilter.Eval(f, her), ObjectFilter.Eval(u, her),
                    ObjectFilter.GetCoopPlayerGuid(u) == any,
                    -- No wildcard: no co-op player, and her own guid is not one.
                    ObjectFilter.GetCoopPlayerGuid(g) == nil,
                    not ObjectFilter.Eval(g, her),
                    #ObjectFilter.GetObjects(g) == 1,
                }"#,
            )
            .eval()
            .unwrap();
        assert!(r.iter().all(|&b| b), "{r:?}");
    }

    // `MrxTaskObjective.Activated` calls `UsePlayers(f, cfg.bTgtPlayers)`,
    // nil for most objectives. The 360 reads the flag with 0x82308230,
    // which takes nil as false: no players. Treated as true, MecCon001's
    // "Enter vehicle" found her among its vehicles and its script failed
    // ("attempt to index field '?'").
    #[test]
    fn use_players_with_nil_adds_no_players() {
        let (host, _) = setup();
        let r: (i64, i64, i64, i64) = host
            .lua()
            .load(
                r#"local a, b, c, d = ObjectFilter.Create(), ObjectFilter.Create(),
                    ObjectFilter.Create(), ObjectFilter.Create()
                ObjectFilter.UsePlayers(a, nil)
                ObjectFilter.UsePlayers(b, false)
                ObjectFilter.UsePlayers(c)
                ObjectFilter.UsePlayers(d, true)
                return #a.objs, #b.objs, #c.objs, #d.objs"#,
            )
            .eval()
            .unwrap();
        assert_eq!(r, (0, 0, 1, 1));
    }

    // From the 360 code (0x82359A58, 0x82359D58, 0x82359F80): an entry
    // added again only changes its mark; `GetObjects` lists all, the
    // included or the excluded by its flag; `Eval` holds for an included
    // entry, not an excluded one; `UsePlayers(f, false)` adds nothing.
    #[test]
    fn filter_entries_keep_their_order_and_their_exclusion_mark() {
        let (host, _) = setup();
        let r: (i64, i64, i64, bool, bool, i64) = host
            .lua()
            .load(
                r#"local a, b = Sys.StringToGuid("0x70"), Sys.StringToGuid("0x71")
                local f = ObjectFilter.Create()
                ObjectFilter.AddObject(f, a)
                ObjectFilter.AddObject(f, b, true)
                ObjectFilter.AddObject(f, a, true)
                ObjectFilter.AddObject(f, b)
                ObjectFilter.UsePlayers(f, false)
                return #ObjectFilter.GetObjects(f), #ObjectFilter.GetObjects(f, false),
                    #ObjectFilter.GetObjects(f, true), ObjectFilter.Eval(f, b),
                    ObjectFilter.Eval(f, a), #f.objs"#,
            )
            .eval()
            .unwrap();
        assert_eq!(r, (2, 1, 1, true, false, 2));
    }

    #[test]
    fn relations_are_kept_in_order_clamped_and_read_through_the_templates() {
        // PmcCon018 reads OC's regard for the PMC, sets its own, and puts
        // the old one back at the end.
        let (host, world) = setup();
        world
            .borrow_mut()
            .relations
            .insert(("oc".into(), "pmc".into()), 25.0);
        let (authored, set, clamped, reverse, same, by_name): (f64, bool, f64, f64, f64, f64) =
            host.lua()
                .load(
                    "local oc, pmc = Pg.GetGuidByName('OC'), Pg.GetGuidByName('PMC')
                     local authored = Ai.GetRelation(oc, pmc)
                     local set = Ai.SetRelation(oc, pmc, -250)
                     return authored, set, Ai.GetRelation(oc, pmc),
                       Ai.GetRelation(pmc, oc), Ai.GetRelation(oc, oc),
                       Ai.GetRelation('OC', 'PMC')",
                )
                .eval()
                .unwrap();
        // The templates' value where no script has set the pair.
        assert_eq!(authored, 25.0);
        assert!(set);
        assert_eq!(clamped, -100.0);
        // Only the pair in that order.
        assert_eq!(reverse, 0.0);
        // A side regards itself fully.
        assert_eq!(same, 100.0);
        assert_eq!(by_name, -100.0);
    }

    #[test]
    fn a_persons_relation_is_their_factions() {
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            w.relations.insert(("vz".into(), "allied".into()), -100.0);
            w.insert(60, Object::new("VZ Soldier (AK)", [0.0; 3]));
        }
        let r: f64 = host
            .lua()
            .load("return Ai.GetRelation(60, Pg.GetGuidByName('Allied'))")
            .eval()
            .unwrap();
        assert_eq!(r, -100.0);
    }

    /// `MrxTaskObjectiveRelease` sets a guard's army at 0 to the prisoner
    /// they hold, and OilCon002 the Venezuelans to their hostage: that
    /// person alone, the armies' war going on (0x822F0600 keys the pair
    /// as given, 0x822F02C0 looks for the person before their faction).
    #[test]
    fn a_relation_set_to_one_person_is_theirs_alone() {
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            w.relations.insert(("vz".into(), "oc".into()), -100.0);
            w.insert(60, Object::new("OC Executive", [0.0; 3]));
            w.insert(61, Object::new("OC Soldier", [0.0; 3]));
            w.insert(62, Object::new("VZ Soldier (AK)", [0.0; 3]));
        }
        let ask = |code: &str| host.lua().load(code).eval::<f64>().unwrap();
        host.lua()
            .load("Ai.SetRelation('VZ', 60, 0)")
            .exec()
            .unwrap();
        assert_eq!(ask("return Ai.GetRelation('VZ', 60)"), 0.0);
        assert_eq!(ask("return Ai.GetRelation(62, 60)"), 0.0);
        assert_eq!(ask("return Ai.GetRelation('VZ', 61)"), -100.0);
        assert_eq!(ask("return Ai.GetRelation('VZ', 'OC')"), -100.0);
        // It goes with them.
        let mut w = world.borrow_mut();
        w.take_object(60);
        w.insert(60, Object::new("OC Executive", [0.0; 3]));
        drop(w);
        assert_eq!(ask("return Ai.GetRelation('VZ', 60)"), -100.0);
    }

    #[test]
    fn vehicle_doors_open_and_close_on_request() {
        // PmcCon033 hands `Vehicle.OpenDoor` to a timer as its callback.
        let (host, world) = setup();
        world.borrow_mut().take_commands();
        let (kind, n): (String, i64) = host
            .lua()
            .load(
                "local f = Vehicle.OpenDoor
                 local n = select('#', f(50, 'pivot'))
                 Vehicle.CloseDoor(50, 'pivot')
                 return type(f), n",
            )
            .eval()
            .unwrap();
        assert_eq!((kind.as_str(), n), ("function", 0));
        let pivot = m2_assets::name_hash("pivot");
        let mut w = world.borrow_mut();
        assert_eq!(
            w.take_commands(),
            [
                Command::Door {
                    guid: 50,
                    door: pivot,
                    open: true
                },
                Command::Door {
                    guid: 50,
                    door: pivot,
                    open: false
                },
            ]
        );
        assert_eq!(w.doors.get(&(50, pivot)), Some(&false));
        assert!(host.take_calls().is_empty());
    }

    #[test]
    fn remove_goal_clears_a_persons_goals_and_set_state_is_kept() {
        let (host, world) = setup();
        world.borrow_mut().take_commands();
        let (cleared, other, nobody, state, gone): (bool, bool, bool, bool, bool) = host
            .lua()
            .load(
                "return Ai.RemoveGoal{ AIGuid = 50, Handle = 0 },
                   Ai.RemoveGoal{ AIGuid = 50, Handle = 7 },
                   Ai.RemoveGoal{ AIGuid = 999, Handle = 0 },
                   Ai.SetState{ AIGuid = 50, State = 'Vip' },
                   Ai.SetState{ AIGuid = 999, State = 'Vip', Value = false }",
            )
            .eval()
            .unwrap();
        assert!(cleared && !other && !nobody && state && !gone);
        let mut w = world.borrow_mut();
        assert_eq!(
            w.take_commands(),
            [
                Command::ClearGoals { guid: 50 },
                Command::AiState {
                    guid: 50,
                    state: "Vip".into(),
                    on: true
                },
            ]
        );
        assert_eq!(w.ai_states.get(&(50, "vip".into())), Some(&true));
    }

    // The retry load's reset (0x8230C740): the helicopter waves stop
    // (0x8223B390) and the AI's pending goals go with the freed agents
    // (0x822F8868), so their callbacks never reach the reloaded scripts.
    #[test]
    fn a_retry_reset_stops_the_waves_and_drops_pending_goals() {
        let (host, world) = setup();
        host.lua()
            .load(
                r#"
                done = nil
                local alouette = Pg.GetGuidByName('Carbine')
                Pg.StartHeliWaveSpawner({ { WaveDelay = 5, units = { { alouette, 1 } } } })
                local g = Pg.Spawn("Veyron", 1, 2, 3, 0.5, false, true)
                Ai.Goal({ AIGuid = g, Goal = "MoveTo", Location = { 4, 5, 6 },
                          Callback = function() done = true end })
                spawned = g
                "#,
            )
            .exec()
            .unwrap();
        let g =
            crate::events::as_guid(&host.lua().globals().get::<Value>("spawned").unwrap()).unwrap();
        assert!(world.borrow().heli_waves.running());
        world.borrow_mut().reset_for_load();
        assert!(!world.borrow().heli_waves.running());
        assert!(goal_finished(&world, g).is_empty());
        let done: Value = host.lua().globals().get("done").unwrap();
        assert!(done.is_nil(), "the callback was dropped");
    }

    // `MaintainRotorSpeed` on a goal or a deploy keeps an idle
    // helicopter's rotor turning (0x822AF0E0); the next goal without it
    // lets it spin down; goals that never had it tell the game nothing.
    #[test]
    fn maintain_rotor_speed_is_told_to_the_game() {
        let (host, world) = setup();
        host.lua()
            .load(
                r#"
                local pilot = Pg.Spawn("Veyron", 1, 2, 3, 0.5, false, true)
                local soldier = Pg.Spawn("Veyron", 5, 2, 3, 0.5, false, true)
                Ai.Goal({ AIGuid = soldier, Goal = "MoveTo", Location = { 4, 5, 6 } })
                Ai.Goal({ AIGuid = pilot, Goal = "Idle", Priority = "hiPri", MaintainRotorSpeed = true })
                Ai.Goal({ AIGuid = pilot, Goal = "Idle", Force = true, MaintainRotorSpeed = true })
                Ai.Goal({ AIGuid = pilot, Goal = "MoveTo", Force = true, Location = { 4, 5, 6 } })
                Ai.Goal({ AIGuid = soldier, Goal = "MoveTo", Location = { 4, 5, 7 } })
                spawned = pilot
                "#,
            )
            .exec()
            .unwrap();
        let pilot =
            crate::events::as_guid(&host.lua().globals().get::<Value>("spawned").unwrap()).unwrap();
        let keeps: Vec<Command> = world
            .borrow_mut()
            .take_commands()
            .into_iter()
            .filter(|c| matches!(c, Command::KeepRotor { .. }))
            .collect();
        assert_eq!(
            keeps,
            [
                Command::KeepRotor {
                    guid: pilot,
                    keep: true
                },
                Command::KeepRotor {
                    guid: pilot,
                    keep: true
                },
                Command::KeepRotor {
                    guid: pilot,
                    keep: false
                },
            ]
        );
    }

    // `World_RemoveTransients` (0x82211670): what was spawned goes by the
    // removal queue; she and what is linked under her stay.
    #[test]
    fn a_retry_reset_takes_the_spawned_but_not_her_or_what_she_holds() {
        let (host, world) = setup();
        crate::hijack::install(&host, &world).unwrap();
        world.borrow_mut().player = Some(1);
        let (car, pistol): (Value, Value) = host
            .lua()
            .load(
                "local car = Pg.Spawn('Veyron', 1, 2, 3, 0.5, false, true)
                 local _, p = Object.Attach(1, 'bone_attach_rhand', Pg.GetGuidByName('Carbine'))
                 return car, p",
            )
            .eval()
            .unwrap();
        let car = crate::events::as_guid(&car).unwrap();
        let pistol = crate::events::as_guid(&pistol).unwrap();
        world.borrow_mut().take_commands();
        world.borrow_mut().reset_for_load();
        let w = world.borrow();
        assert!(!w.objects.contains_key(&car), "the spawned car went");
        assert!(w.commands.contains(&Command::Remove(car)));
        assert!(w.objects.contains_key(&pistol), "what she holds stays");
        assert!(w.objects.contains_key(&1), "she stays");
        assert!(!w.commands.contains(&Command::Remove(pistol)));
    }
    #[test]
    fn the_scripts_start_and_stop_helicopter_waves() {
        // PmcCon003's first wave: one Alouette at once, 200 m off.
        let (host, world) = setup();
        let n: i64 = host
            .lua()
            .load(
                "local alouette = Pg.GetGuidByName('Carbine')
                 return select('#', Pg.StartHeliWaveSpawner({
                   { NumToSpawn = 1, WaveDelay = 0, SpawnDist = 200, units = { { alouette, 1 } } },
                   { WaveDelay = 8, units = { { alouette } } },
                 }))",
            )
            .eval()
            .unwrap();
        assert_eq!(n, 0);
        world.borrow_mut().take_commands();
        {
            let mut w = world.borrow_mut();
            let mut waves = std::mem::take(&mut w.heli_waves);
            waves.update(0.1, &mut *w);
            w.heli_waves = waves;
            assert_eq!(w.heli_waves.following().len(), 1);
            assert!(w.take_commands().iter().any(
                |c| matches!(c, Command::Spawn { what, .. } if what.eq_ignore_ascii_case("carbine"))
            ));
        }
        host.lua().load("Pg.StopHeliWaveSpawner()").exec().unwrap();
        assert!(!world.borrow().heli_waves.running());
    }

    // A script fills the skirmish tables (none of the shipped scripts
    // does); two hostile points then spawn their squads and send each
    // person to their place.
    #[test]
    fn script_filled_skirmish_tables_spawn_squads_at_paired_points() {
        let (host, world) = setup();
        let (vz, china) = (m2_assets::name_hash("VZ"), m2_assets::name_hash("China"));
        let n: i64 = host
            .lua()
            .load(format!(
                "local c = Pg.GetGuidByName('Carbine')
                 Pg.SetSkirmishTable({{ Faction = {vz}, Type = 1, list = {{ c, 1 }} }})
                 Pg.SetSkirmishTable({{ Faction = {china}, Type = 2, list = {{ c, 1, 'nothing', 2 }} }})
                 Pg.AddSkirmishTemplate({{ name = 'VzLine', Faction = {vz}, setup = {{ {{ {{ 1, 0, 1 }} }} }} }})
                 Pg.AddSkirmishTemplate({{ name = 'ChinaPair', Faction = {china},
                   setup = {{ {{ {{ 2 }} }}, {{ {{ -2 }}, 1.5, 2 }} }} }})
                 return select('#', Pg.SetGlobalSkirmishState(true))"
            ))
            .eval()
            .unwrap();
        assert_eq!(n, 0);
        let mut w = world.borrow_mut();
        assert_eq!(w.skirmishes.formations.len(), 2);
        assert_eq!(w.skirmishes.formations[1].rows[1].floats, [1.5, 2.0]);
        assert_eq!(w.skirmishes.tables[&china][2].templates.len(), 1);
        w.relations.insert(("vz".into(), "china".into()), -80.0);
        w.insert(80, Object::new("SkirmishPointA", [0.0, 0.0, 0.0]));
        w.insert(81, Object::new("SkirmishPointB", [0.0, 0.0, 60.0]));
        w.take_commands();
        let mut s = std::mem::take(&mut w.skirmishes);
        assert!(s.register(80, m2_assets::name_hash("VzLine"), [0.0; 3], &*w));
        assert!(s.register(81, m2_assets::name_hash("ChinaPair"), [0.0, 0.0, 60.0], &*w));
        assert_eq!(s.fighting.len(), 2);
        s.tick(&mut *w);
        w.skirmishes = s;
        let commands = w.take_commands();
        let spawns = commands
            .iter()
            .filter(|c| matches!(c, Command::Spawn { what, .. } if what.eq_ignore_ascii_case("carbine")))
            .count();
        let moves = commands
            .iter()
            .filter(|c| matches!(c, Command::Goal { goal, .. } if goal == "MoveTo"))
            .count();
        assert_eq!((spawns, moves), (4, 4));
    }

    #[test]
    fn a_point_is_tested_against_a_boundarys_region() {
        // GurCon001: Pg.IsPointInBoundary(nX, nY, nZ, LR_TowerBase).
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            w.insert(70, Object::new("LR_TowerBase", [100.0, 0.0, 100.0]));
            w.regions.insert(
                70,
                m2_assets::Region {
                    flags: 0x0004_0002,
                    unk_0x04: 0,
                    corners: vec![[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]],
                },
            );
        }
        let (inside, outside, no_region, bad): (bool, bool, bool, Value) = host
            .lua()
            .load(
                "return Pg.IsPointInBoundary(103, 0, 98, 70), Pg.IsPointInBoundary(120, 0, 100, 70),
                   Pg.IsPointInBoundary(103, 0, 98, 50), Pg.IsPointInBoundary(103, 0, 98)",
            )
            .eval()
            .unwrap();
        assert!(inside && !outside && !no_region);
        assert!(bad.is_nil());
    }

    #[test]
    fn feelings_are_nil_until_set_and_need_a_person() {
        // OilCon021: Ai.GetFeeling(mailman, her) <= -33 means hostile.
        let (host, _) = setup();
        let (before, set, after, nobody, unset): (Value, bool, f64, bool, Value) = host
            .lua()
            .load(
                "local before = Ai.GetFeeling(50, 1)
                 local set = Ai.SetFeeling(50, 1, -40)
                 return before, set, Ai.GetFeeling(50, 1), Ai.SetFeeling(999, 1, 5),
                   Ai.GetFeeling(1, 50)",
            )
            .eval()
            .unwrap();
        assert!(before.is_nil() && unset.is_nil());
        assert!(set && !nobody);
        assert_eq!(after, -40.0);
    }

    #[test]
    fn an_infraction_goes_to_the_game_for_its_witnesses() {
        // AllCon003: Ai.AddInfraction(her, China, 100).
        let (host, world) = setup();
        world.borrow_mut().take_commands();
        let (given, one, bad): (bool, bool, Value) = host
            .lua()
            .load(
                "local china = Pg.GetGuidByName('Allied')
                 return Ai.AddInfraction(1, china, 100), Ai.AddInfraction(1, china),
                   Ai.AddInfraction(1)",
            )
            .eval()
            .unwrap();
        assert!(given && one && bad.is_nil());
        let commands = world.borrow_mut().take_commands();
        let amounts: Vec<f32> = commands
            .iter()
            .filter_map(|c| match c {
                Command::Infraction { who: 1, amount, .. } => Some(*amount),
                _ => None,
            })
            .collect();
        assert_eq!(amounts, [100.0, 1.0]);
    }

    #[test]
    fn angles_cross_the_script_boundary_in_degrees() {
        // Scripts spawn turned 90 and read yaws back in degrees; objects
        // keep radians.
        let (host, world) = setup();
        let (spawned, set, bad, turned, camera): (f64, bool, Value, f64, f64) = host
            .lua()
            .load(
                "local g = Pg.Spawn('Veyron', 0, 0, 0, 90)
                 local spawned = Object.GetYaw(g)
                 local set = Object.SetYaw(50, 180)
                 return spawned, set, Object.SetYaw(999, 10), Object.GetYaw(50),
                   Camera.GetYaw(Player.GetCamera())",
            )
            .eval()
            .unwrap();
        assert!((spawned - 90.0).abs() < 1e-3);
        assert!(set && bad.is_nil());
        assert!((turned - 180.0).abs() < 1e-3);
        let w = world.borrow();
        assert!((w.objects[&50].yaw - std::f32::consts::PI).abs() < 1e-5);
        let her = f64::from(w.objects[&1].yaw.to_degrees());
        assert!((camera - her).abs() < 1e-3);
    }

    #[test]
    fn natives_answer_as_the_360_ones_do() {
        let (host, _) = setup();
        let lua = host.lua();
        let ask = |code: &str| -> Value { lua.load(code).eval().unwrap() };
        let handle = |v: Value| v.as_number().or(v.as_integer().map(|i| i as f64));
        // Ai.Goal: a handle per goal, from 1 again once `Force` has cleared
        // them; nil for no AI.
        let a = handle(ask("return Ai.Goal{ AIGuid = 50, Goal = 'MoveTo' }")).unwrap();
        let b = handle(ask("return Ai.Goal{ AIGuid = 50, Goal = 'MoveTo' }")).unwrap();
        let c = handle(ask(
            "return Ai.Goal{ AIGuid = 50, Goal = 'MoveTo', Force = true }",
        ))
        .unwrap();
        assert_eq!((a, b, c), (1.0, 2.0, 1.0));
        assert!(ask("return Ai.Goal{ AIGuid = 999, Goal = 'MoveTo' }").is_nil());
        // Sys.GuidToString: "0x%08X".
        let s: String = lua
            .load("return Sys.GuidToString(Sys.StringToGuid('0x2a'))")
            .eval()
            .unwrap();
        assert_eq!(s, "0x0000002A");
        assert!(ask("return Sys.GuidToString(nil)").is_nil());
        // Object.IsPlayerControlled: her player, not a number.
        assert_eq!(
            ask("return Object.IsPlayerControlled(1) == Player.GetLocalPlayer()"),
            Value::Boolean(true)
        );
        assert!(ask("return Object.IsPlayerControlled(50)").is_nil());
        // True from these.
        for code in [
            "return Sys.RequestGameState('Game')",
            "return Object.SetInvincible(50, true, 'test')",
            "return Player.IsLocal(0)",
            "return Player.IsLocal(Player.GetLocalPlayer())",
        ] {
            assert_eq!(ask(code), Value::Boolean(true), "{code}");
        }
        assert_eq!(ask("return Player.IsLocal(1)"), Value::Boolean(false));
        // Object.GetPosition: one nil for no object.
        let n: i64 = lua
            .load("return select('#', Object.GetPosition(999))")
            .eval()
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn find_point_from_camera_defaults_and_turns_in_degrees() {
        // A support delivery: Pg.FindPointFromCamera(300, 200, -1, owner).
        let (host, world) = setup();
        let (at, yaw) = {
            let w = world.borrow();
            (w.objects[&1].position, w.objects[&1].yaw)
        };
        let point = |code: &str| -> [f32; 3] {
            let (x, y, z): (f32, f32, f32) = host.lua().load(code).eval().unwrap();
            [x, y, z]
        };
        let ahead = |d: f32, up: f32, turn: f32| {
            let (s, c) = (yaw + turn).sin_cos();
            [at[0] + s * d, at[1] + up, at[2] + c * d]
        };
        let near = |p: [f32; 3], q: [f32; 3]| p.iter().zip(q).all(|(a, b)| (a - b).abs() < 1e-3);
        assert!(near(
            point("return Pg.FindPointFromCamera()"),
            ahead(10.0, 1.0, 0.0)
        ));
        assert!(near(
            point("return Pg.FindPointFromCamera(300, 200, -1, Player.GetLocalPlayer())"),
            ahead(300.0, 200.0, 0.0)
        ));
        assert!(near(
            point("return Pg.FindPointFromCamera(20, 0, -1, nil, 90)"),
            ahead(20.0, 0.0, std::f32::consts::FRAC_PI_2)
        ));
    }

    #[test]
    fn points_from_the_camera_follow_where_it_looks_not_how_she_stands() {
        let (host, world) = setup();
        let her = {
            let mut w = world.borrow_mut();
            w.objects.get_mut(&1).unwrap().yaw = 0.0;
            // Behind her shoulder, looking along -x and down.
            let her = *w.objects[&1].position;
            w.camera = Some(Camera {
                eye: [her[0] + 4.0, her[1] + 2.0, her[2] + 1.0],
                forward: [-0.8, -0.6, 0.0],
                fov_y: 1.0,
                aspect: 16.0 / 9.0,
                range: VISIBLE_RANGE,
            });
            her
        };
        // The laser guided bomb's jet (`MrxLaserGuidedBomb`): from 300 m
        // behind the view, so it flies in over her.
        let (x, y, z): (f32, f32, f32) = host
            .lua()
            .load("return Pg.FindPointFromCamera(-300, 100, -1, Player.GetLocalPlayer())")
            .eval()
            .unwrap();
        let want = [her[0] + 304.0, her[1] + 100.0, her[2] + 1.0];
        for (got, want) in [x, y, z].into_iter().zip(want) {
            assert!((got - want).abs() < 1e-2, "{x} {y} {z}");
        }
        let yaw: f32 = host
            .lua()
            .load("return Camera.GetYaw(Player.GetCamera())")
            .eval()
            .unwrap();
        assert!((yaw + 90.0).abs() < 1e-3, "{yaw}");
    }

    #[test]
    fn more_natives_answer_as_the_360_ones_do() {
        let (host, world) = setup();
        crate::hijack::install(&host, &world).unwrap();
        let lua = host.lua();
        let ask = |code: &str| -> Value { lua.load(code).eval().unwrap() };
        for code in [
            "return Object.SetInfiniteAmmo(1)",
            "return Object.SetTransformToObject(1, 50)",
            "return Player.SetAimMode(Player.GetLocalPlayer(), true)",
            "return Net.SetLoadingScreen(false)",
            "return Object.Detach(50, 1)",
            "return Ai.Enable(50, true)",
            "return Vehicle.EnableTurret(50, 'main_turret', true)",
        ] {
            assert_eq!(ask(code), Value::Boolean(true), "{code}");
        }
        assert_eq!(ask("return Object.Detach(50)"), Value::Boolean(false));
        assert_eq!(ask("return Ai.Enable(999, true)"), Value::Boolean(false));
        assert!(ask("return Pg.AddContextAction(50)").is_nil());
        assert_eq!(
            ask("return Ai.Role{ AIGuid = 50, Role = 'Follow', Target = 1 }"),
            Value::Integer(1)
        );
        assert_eq!(
            ask("return Ai.Role{ AIGuid = 999, Role = 'Follow' }"),
            Value::Integer(0)
        );
    }

    #[test]
    fn infinite_ammo_defaults_on_and_comes_off_again() {
        let (host, world) = setup();
        {
            let mut w = world.borrow_mut();
            w.inventory.max_reserve.insert("carbine".into(), 90);
        }
        host.lua()
            .load("Human.Inventory.SetAllWeapons(Player.GetLocalCharacter(), { Pg.GetGuidByName('Carbine') })")
            .exec()
            .unwrap();
        let weapons = world.borrow().inventory.of(1).to_vec();
        assert_eq!(weapons.len(), 1);
        let reserve = |world: &Shared| world.borrow().inventory.carried[&weapons[0]].reserve;
        host.lua().load("Object.SetInfiniteAmmo(1)").exec().unwrap();
        assert_eq!(reserve(&world), INFINITE_RESERVE);
        host.lua()
            .load("Object.SetInfiniteAmmo(1, false)")
            .exec()
            .unwrap();
        assert_eq!(reserve(&world), 90);
    }

    #[test]
    fn attach_copies_a_template_and_attaches_an_object_itself() {
        let (host, world) = setup();
        crate::hijack::install(&host, &world).unwrap();
        world.borrow_mut().take_commands();
        // A hijack's pistol: a template, made new at her hand.
        let (ok, pistol, template): (bool, Value, Value) = host
            .lua()
            .load(
                "local t = Pg.GetGuidByName('Carbine')
                 local ok, g = Object.Attach(1, 'bone_attach_rhand', t)
                 return ok, g, t",
            )
            .eval()
            .unwrap();
        assert!(ok);
        let (pistol, template) = (
            crate::events::as_guid(&pistol).unwrap(),
            crate::events::as_guid(&template).unwrap(),
        );
        assert!(pistol >= FIRST_SPAWNED && pistol != template);
        // MrxTaskObjectiveVerify: an object in play goes to her left hand
        // itself.
        let (ok, same): (bool, bool) = host
            .lua()
            .load(
                "local ok, g = Object.Attach(1, 'bone_attach_lhand', 50)
                 return ok, g == Sys.StringToGuid('50')",
            )
            .eval()
            .unwrap();
        assert!(ok && same);
        let props: Vec<u32> = world
            .borrow_mut()
            .take_commands()
            .iter()
            .filter_map(|c| match c {
                Command::Hijack(crate::hijack::HijackCommand::Attach { prop, .. }) => Some(*prop),
                _ => None,
            })
            .collect();
        assert_eq!(props, [pistol, 50]);
    }

    #[test]
    fn natives_past_100_answer_as_the_360_ones_do() {
        let (host, world) = setup();
        crate::hijack::install(&host, &world).unwrap();
        let lua = host.lua();
        let ask = |code: &str| -> Value { lua.load(code).eval().unwrap() };
        for code in [
            "return Object.SetHealth(50, 40)",
            "return Object.AddLabel(50, 'Target')",
            "return Object.SetName(50, 'Renamed')",
            "return Ai.SetInfractionMultiplier(Pg.GetGuidByName('OC'), 0.2)",
            "return Player.SetCinematicMode(Player.GetLocalPlayer(), true)",
            "return Player.SetInputEnabled(Player.GetLocalPlayer(), false)",
            "return Object.SetVisible(50, false)",
            "return Camera.Shake(Player.GetCamera(), 'small', 50, 1, 2)",
            "return VO.Cancel(nil, 'line')",
            "return Ai.Deploy{ Vehicle = 50 }",
        ] {
            assert_eq!(ask(code), Value::Boolean(true), "{code}");
        }
        assert!(ask("return Object.SetHealth(999, 40)").is_nil());
        assert_eq!(
            ask("return Object.AddLabel(999, 'Target')"),
            Value::Boolean(false)
        );
        assert!(ask("return Object.SetName(999, 'x')").is_nil());
        assert_eq!(
            ask("return Object.SetVisible(999, true)"),
            Value::Boolean(false)
        );
        // Health never goes below 0, and hers never above her most.
        lua.load("Object.SetHealth(50, -5) Object.SetHealth(Player.GetLocalCharacter(), 1e6)")
            .exec()
            .unwrap();
        let w = world.borrow();
        assert_eq!(w.objects[&50].health, 0.0);
        assert_eq!(w.objects[&1].health, w.objects[&1].max_health);
        // A multiplier of 1 takes the faction off the list.
        drop(w);
        lua.load("Ai.SetInfractionMultiplier(Pg.GetGuidByName('OC'), 1)")
            .exec()
            .unwrap();
        assert!(!world.borrow().reports.multipliers.contains_key("oc"));
    }

    #[test]
    fn natives_past_160_answer_as_the_360_ones_do() {
        let (host, world) = setup();
        crate::hijack::install(&host, &world).unwrap();
        let lua = host.lua();
        let ask = |code: &str| -> Value { lua.load(code).eval().unwrap() };
        for code in [
            "Object.AddLabel(50, 'Target') return Object.RemoveLabel(50, 'Target')",
            "return Player.SetOutBoundary(Player.GetLocalPlayer(), false)",
            "return Pg.SaveGame('slot')",
            "return Human.Knockdown(50, 2)",
            "return Object.PlayAnimation(50, 'open', false)",
        ] {
            assert_eq!(ask(code), Value::Boolean(true), "{code}");
        }
        assert_eq!(
            ask("return Object.RemoveLabel(999, 'Target')"),
            Value::Boolean(false)
        );
        assert_eq!(ask("return Human.Drop(50)"), Value::Boolean(false));
        assert_eq!(
            ask("return Ai.Deliver(50, 1, 2, 3, 10)"),
            Value::Boolean(false)
        );
        assert!(ask("return Weapon.SetReserveAmmo(999, 3)").is_nil());
        assert!(ask("return Human.Knockdown(nil, 2)").is_nil());
    }

    #[test]
    fn player_and_pursuit_natives_answer_as_the_360_ones_do() {
        let (host, world) = setup();
        world.borrow_mut().regions.insert(
            50,
            m2_assets::Region {
                flags: 0x0004_0002,
                unk_0x04: 0,
                corners: vec![[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]],
            },
        );
        let lua = host.lua();
        let ask = |code: &str| -> Value { lua.load(code).eval().unwrap() };
        let me = "Player.GetLocalPlayer()";
        for code in [
            format!("return Player.AddBoundary({me}, 50)"),
            format!("return Player.RemoveBoundary({me}, 50)"),
            format!("return Player.RemoveAllBoundary({me})"),
            format!("return Player.SetHealthClamp({me}, true)"),
            format!("return Player.SetSurvivalMode({me}, true)"),
            format!("return Player.SetBoundaryCallback({me}, function() end)"),
            "return Player.SetOutfit(1, 'outfit')".to_owned(),
            format!("return Player.SetGrappleEnabled({me}, true)"),
            "return Player.SetVehicleDisguise(true)".to_owned(),
            "return Pg.SetPursuit(Pg.GetGuidByName('OC'), 2)".to_owned(),
            "return Pg.LockPursuit(Pg.GetGuidByName('OC'), 1)".to_owned(),
        ] {
            assert_eq!(ask(&code), Value::Boolean(true), "{code}");
        }
        assert_eq!(
            ask(&format!("return Player.AddBoundary({me}, 999)")),
            Value::Boolean(false)
        );
        assert_eq!(
            ask(&format!("return Player.RemoveBoundary({me}, 998)")),
            Value::Boolean(false)
        );
        // Locked: a new pursuit doesn't start.
        assert_eq!(
            ask("return Pg.SetPursuit(Pg.GetGuidByName('OC'), 2)"),
            Value::Boolean(false)
        );
        assert_eq!(
            ask("return Pg.SetPursuitSeconds(Pg.GetGuidByName('OC'), 30)"),
            Value::Boolean(false)
        );
        assert!(ask("return Pg.SetPursuit(nil, 2)").is_nil());
    }

    /// Every `Player.SetSurvivalMode` reaches the game, off too: the
    /// engine turns it on by itself when the clamp catches a hit.
    #[test]
    fn survival_mode_calls_reach_the_game() {
        let (host, world) = setup();
        let lua = host.lua();
        lua.load("Player.SetSurvivalMode(1, false) Player.SetSurvivalMode(1, true) Player.SetSurvivalMode(1, true, false)")
            .exec()
            .unwrap();
        let got: Vec<_> = world
            .borrow_mut()
            .commands
            .drain(..)
            .filter(|c| matches!(c, Command::SurvivalMode { .. }))
            .collect();
        assert_eq!(
            got,
            [
                Command::SurvivalMode {
                    on: false,
                    beat: true
                },
                Command::SurvivalMode {
                    on: true,
                    beat: true
                },
                Command::SurvivalMode {
                    on: true,
                    beat: false
                }
            ]
        );
    }

    #[test]
    fn camera_shot_and_asset_slots_answer_as_the_360_ones_do() {
        let (host, _) = setup();
        let lua = host.lua();
        let ask = |code: &str| -> Value { lua.load(code).eval().unwrap() };
        assert_eq!(
            ask("return Camera.SetShot(Player.GetCamera(), 'OverShoulder', 1, 50)"),
            Value::Boolean(true)
        );
        assert!(ask("return Camera.SetShot(Player.GetCamera(), 'OverShoulder', 1)").is_nil());
        assert_eq!(
            ask("return Sys.SetAssetRequestMax(8)"),
            Value::Boolean(true)
        );
        assert!(ask("return Sys.SetAssetRequestMax()").is_nil());
    }

    // Her regeneration runs on past her death: it doesn't heal her
    // (invented), and it does again once she is revived.
    #[test]
    fn set_health_does_not_heal_the_dead_player() {
        let (host, world) = setup();
        let lua = host.lua();
        let her = world.borrow().player.unwrap();
        lua.load("local h = Player.GetLocalCharacter() Object.Kill(h) Object.SetHealth(h, 40)")
            .exec()
            .unwrap();
        assert_eq!(world.borrow().objects[&her].health, 0.0);
        lua.load("local h = Player.GetLocalCharacter() Object.Revive(h) Object.SetHealth(h, 40)")
            .exec()
            .unwrap();
        assert_eq!(world.borrow().objects[&her].health, 40.0);
    }

    #[test]
    fn ported_natives_follow_the_360_code() {
        let (host, world) = setup();
        world.borrow_mut().take_commands();
        let lua = host.lua();
        let ask = |code: &str| -> Value { lua.load(code).eval().unwrap() };
        // Revive: half her most health, back alive.
        lua.load("Object.Kill(50)").exec().unwrap();
        assert_eq!(ask("return Object.Revive(50, 0.5)"), Value::Boolean(true));
        {
            let w = world.borrow();
            assert!(w.objects[&50].alive);
            assert_eq!(w.objects[&50].health, w.objects[&50].max_health * 0.5);
        }
        assert!(ask("return Object.Revive(999)").is_nil());
        // ApplyImpulse: world space, or its own space for the game to turn.
        assert_eq!(
            ask("return Object.ApplyImpulse(50, 0, 0, 10, true)"),
            Value::Boolean(true)
        );
        assert!(ask("return Object.ApplyImpulse(999, 0, 0, 10)").is_nil());
        // ApplyPointImpulse: push, then point, then local; true.
        assert_eq!(
            ask("return Object.ApplyPointImpulse(50, 0, 0, 50000, 0, -0.5, -1.5, true)"),
            Value::Boolean(true)
        );
        assert!(ask("return Object.ApplyPointImpulse(999, 0, 0, 1, 0, 0, 0)").is_nil());
        assert!(ask("return Object.ApplyPointImpulse(50, 0, 0, 1)").is_nil());
        // GetMass: what the game said, nil before it says.
        assert!(ask("return Object.GetMass(50)").is_nil());
        world.borrow_mut().masses.insert(50, 1500.0);
        assert_eq!(ask("return Object.GetMass(50)"), Value::Number(1500.0));
        // Players: one, in slot 0, never remote.
        assert_eq!(
            ask("return Player.GetPlayer(0) == Player.GetLocalPlayer()"),
            Value::Boolean(true)
        );
        assert!(ask("return Player.GetPlayer(1)").is_nil());
        assert_eq!(ask("return Player.IsRemote(0)"), Value::Boolean(false));
        // The scope: off twice, on once, still off; on again, on.
        lua.load(
            "local p = Player.GetLocalPlayer()
             Player.SetScopeEnabled(p, false) Player.SetScopeEnabled(p, false)
             Player.SetScopeEnabled(p, true)",
        )
        .exec()
        .unwrap();
        assert_eq!(world.borrow().scope_off, 1);
        assert_eq!(
            ask("return Player.SetScopeEnabled(Player.GetLocalPlayer(), true)"),
            Value::Boolean(true)
        );
        assert_eq!(world.borrow().scope_off, 0);
        assert_eq!(
            ask("return Human.SetFireLock(50, true)"),
            Value::Boolean(true)
        );
        assert_eq!(
            ask("return select('#', Sound.SetMasterVolume(0.5, 2))"),
            Value::Integer(0)
        );
        assert_eq!(
            ask("return Camera.SetYaw(Player.GetCamera(), 90)"),
            Value::Boolean(true)
        );
        assert_eq!(
            ask("return select('#', ObjectState.StartEmitter(50, 'Burning', 'fire'))"),
            Value::Integer(0)
        );
        let commands = world.borrow_mut().take_commands();
        assert!(commands.contains(&Command::Impulse {
            guid: 50,
            impulse: [0.0, 0.0, 10.0],
            local: true,
        }));
        assert!(commands.contains(&Command::PointImpulse {
            guid: 50,
            impulse: [0.0, 0.0, 50000.0],
            point: [0.0, -0.5, -1.5],
            local: true,
        }));
        assert_eq!(
            commands
                .iter()
                .filter(|c| matches!(c, Command::PointImpulse { .. }))
                .count(),
            1
        );
        assert!(commands.contains(&Command::ScopeEnabled(false)));
        assert!(commands.contains(&Command::ScopeEnabled(true)));
        assert!(commands.iter().any(|c| matches!(c, Command::CameraYaw(y) if (*y - std::f32::consts::FRAC_PI_2).abs() < 1e-5)));
        assert!(commands.iter().any(|c| matches!(
            c,
            Command::Emitter {
                guid: 50,
                on: true,
                ..
            }
        )));
    }

    /// The scripts name an emitter's hardpoint and effect by their hashes
    /// as light userdata (0x823089B8), from `Sys.StringToGuid` (the smoke
    /// designator's colours) or `String.GetHash`.
    #[test]
    fn an_emitter_is_named_by_its_hashes_as_userdata() {
        let (host, world) = setup();
        let started = |code: &str| {
            host.lua().load(code).exec().unwrap();
            let commands = world.borrow_mut().take_commands();
            commands.into_iter().find_map(|c| match c {
                Command::Emitter {
                    guid,
                    hardpoint,
                    effect,
                    on,
                } => Some((guid, hardpoint, effect, on)),
                _ => None,
            })
        };
        assert_eq!(
            started(
                "ObjectState.StartEmitter(50, StringToGuid('0x16516bb1'), \
                 StringToGuid('0x41675d0b'))"
            ),
            Some((
                50,
                0x1651_6bb1,
                m2_assets::name_hash("global_particle_flaresmoke_green"),
                true
            ))
        );
        assert_eq!(
            started("ObjectState.StopEmitter(50, String.GetHash('hp_a'), String.GetHash('smoke'))"),
            Some((
                50,
                m2_assets::name_hash("hp_a"),
                m2_assets::name_hash("smoke"),
                false
            ))
        );
    }

    #[test]
    fn vo_sequences_are_kept_as_the_360_keeps_them() {
        let (host, world) = setup();
        let lua = host.lua();
        let ask = |code: &str| -> Value { lua.load(code).eval().unwrap() };
        assert_eq!(ask("return VO.AddSequence(50, 5)"), Value::Boolean(true));
        // The speaker holds one numbered higher than 3: refused.
        assert_eq!(ask("return VO.AddSequence(50, 3)"), Value::Boolean(false));
        assert_eq!(ask("return VO.AddSequence(50, 7)"), Value::Boolean(true));
        assert_eq!(ask("return VO.RemoveSequence(50, 5)"), Value::Boolean(true));
        assert_eq!(
            ask("return VO.RemoveSequence(50, 5)"),
            Value::Boolean(false)
        );
        assert!(ask("return VO.AddSequence(50)").is_nil());
        assert_eq!(world.borrow().vo_sequences, [(50, 7)]);
        // At most 32.
        world.borrow_mut().vo_sequences = (0..32).map(|i| (100 + i, 1)).collect();
        assert_eq!(ask("return VO.AddSequence(1, 1)"), Value::Boolean(false));
    }

    #[test]
    fn is_winched_answers_the_helicopter_or_nil() {
        // MrxTaskObjectiveDeliver: `bWinched = Object.IsWinched(o) ~= nil`.
        let (host, _) = setup();
        let (before, carrier, after, unknown): (bool, bool, bool, bool) = host
            .lua()
            .load(
                "local before = Object.IsWinched(50) == nil
                 Object.AttachCargoToWinch(50, 1)
                 local carrier = Object.IsWinched(50) == Sys.StringToGuid('1')
                 Object.DetachCargoFromWinch(50)
                 return before, carrier, Object.IsWinched(50) == nil,
                   Object.IsWinched(999) == nil",
            )
            .eval()
            .unwrap();
        assert!(before && carrier && after && unknown);
    }

    #[test]
    fn a_winch_says_its_state_and_its_cargo() {
        let (host, world) = setup();
        world.borrow_mut().winches.insert(1, 0);
        let (has, none, state, hooked, after, set): (bool, bool, String, bool, bool, String) = host
            .lua()
            .load(
                "local has, none = Object.HasWinch(1), not Object.HasWinch(50)
                 local state = Object.GetWinchState(1)
                 Object.AttachCargoToWinch(50, 1)
                 local hooked = Object.IsWinching(1) == Sys.StringToGuid('50')
                 Object.DetachCargoFromWinch(50)
                 local after = Object.IsWinching(1) == nil
                 Object.SetWinchState(1, 'Deploying')
                 return has, none, state, hooked, after, Object.GetWinchState(1)",
            )
            .eval()
            .unwrap();
        assert!(has && none && hooked && after);
        assert_eq!((state.as_str(), set.as_str()), ("retracted", "deploying"));
        // The names' hashes are the ones 0x823337E8 compares.
        let h: Vec<u32> = WINCH_STATES
            .iter()
            .map(|n| m2_assets::name_hash(n))
            .collect();
        assert_eq!(h, [0xA62D_3A27, 0x07D7_44CF, 0x0A76_5168, 0xBB52_2D10]);
        // No winch: nil from both, as the 360's natives answer (0x823336E8,
        // 0x823337E8 fall to 0x82206F20), and the state is let be.
        let (get, set, bad, kept): (Value, Value, Value, String) = host
            .lua()
            .load(
                "return Object.GetWinchState(50), Object.SetWinchState(50, 'deployed'),
                   Object.SetWinchState(1, 'sideways'), Object.GetWinchState(1)",
            )
            .eval()
            .unwrap();
        assert!(get.is_nil() && set.is_nil() && bad.is_nil());
        assert_eq!(kept, "deploying");
        assert!(!world.borrow().winches.contains_key(&50));
    }

    #[test]
    fn single_player_answers() {
        let (host, _) = setup();
        let (server, client, second): (bool, bool, Value) = host
            .lua()
            .load("return Net.IsServer(), Net.IsClient(), Player.GetSecondaryCharacter()")
            .eval()
            .unwrap();
        assert!(server && !client && second.is_nil());
    }

    #[test]
    fn the_scripts_put_the_loading_screen_up() {
        let (host, world) = setup();
        world.borrow_mut().take_commands();
        host.lua()
            .load("Net.SetLoadingScreen(true) Net.SetLoadingScreen(false)")
            .exec()
            .unwrap();
        assert_eq!(
            world.borrow_mut().take_commands(),
            [Command::LoadingScreen(true), Command::LoadingScreen(false)]
        );
    }

    #[test]
    fn a_camera_nobody_here_holds_faces_north() {
        // The HUD's world places no one: the PDA's map still gets a yaw.
        let (host, _) = setup();
        let yaw: f64 = host
            .lua()
            .load("return Camera.GetYaw(Player.GetCamera(Sys.StringToGuid('0x7fff')))")
            .eval()
            .unwrap();
        assert_eq!(yaw, 0.0);
    }
}

#[cfg(test)]
mod distance_tests {
    use super::distance_from;

    #[test]
    fn get_distance_from_measures_flat_and_squared_as_its_flags_say() {
        // PmcCon004's nuke bursts on the bunker's roof, 53 m over its
        // origin and 17 m off it flat: within the script's 20 m only flat.
        let (bunker, burst) = ([-2721.4, 159.5, -3096.5], [-2737.0, 212.5, -3104.4]);
        let full = distance_from(bunker, burst, false, false);
        let flat = distance_from(bunker, burst, true, false);
        assert!(full > 50.0, "{full}");
        assert!(flat < 20.0, "{flat}");
        let squared = distance_from(bunker, burst, true, true);
        assert!((squared - flat * flat).abs() < 1e-2);
    }
}
