//! The island's placed objects worn down by blasts until they come down,
//! as the template database and their models say: a template's `Health`
//! is how much it takes; its model's state machine says what it becomes
//! (pristine, collapsing with its pieces thrown, its lasting wreck).
//!
//! One whose model breaks apart ([`Breakup`](m2_engine::Breakup): a
//! building, a tower, a wall) is taken off the island and put up as a
//! prop, to come down as a mission's gates do ([`Props::wreck`]); one with
//! only a wreck is drawn as it. Props that come loose (fences, lamps,
//! signs) are knocked loose as before, not worn down here.
//!
//! A state layer's building whose template gives its parts health of their
//! own (`NodeHealth`) is worn part by part ([`crate::part_wear`]): what it
//! is hit on falls first, its neighbours after it, and the whole with
//! them.
//!
//! Vehicles break what they run into as its template's
//! `PhysicsPropertyCrashable` says ([`Destruction::crash`]), the island's
//! objects and the state layers' props alike: plants and bushes flatten,
//! lampposts go over, fences break under a heavy enough vehicle; loose
//! props (crates) are shoved. What a vehicle breaks comes apart as the
//! vehicle knocks it on, not as a blast throws it: no building's rumble,
//! no smoke.
//!
//! Only what has a building's collapse (its template's
//! `BuildingCollapseAnim`) is heard coming down as a building, with the
//! rumble; anything else (a fence, a sign) is heard as its template's own
//! `SoundKey` says (`_global_fencewoodpanel`'s `prop_sheetmetal_sml`), as
//! a blast brings it down or a vehicle does ([`break_sound`]).

use m2_engine::destroy_route as route;
use m2_engine::node_health::NodeTable;
use std::collections::{HashMap, HashSet};

use m2_engine::durability::{BlastPush, Crash, CrashHow};
use m2_engine::{Install, StaticKey, World};
use m2_math::glam::{Mat4, Vec3};

use crate::combat::Combat;
use crate::part_wear::{self, Standing, Worn};
use crate::props::Props;

/// Keys the props put up for placed objects go under: entity ids of the
/// state layers stay well below.
const ADOPTED: u32 = 0xa000_0000;

/// The key placed object `i` is put up under as a prop.
pub fn key(i: usize) -> u32 {
    ADOPTED | i as u32
}

/// Whether a prop's key is one of the island's placed objects put up to
/// come down, rather than a state layer's entity.
pub fn adopted(key: u32) -> bool {
    key & ADOPTED == ADOPTED
}

/// The placed object put up under `key` ([`key`]), if one is.
fn object_of(key: u32) -> Option<usize> {
    adopted(key).then_some((key & !ADOPTED) as usize)
}

/// A blast that wears things down: where, how far it reaches (metres),
/// and the damage at its heart, falling off to `least` at its edge
/// (`Explosive`'s `radius`, `Damage` and `minDamage`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blast {
    pub at: Vec3,
    pub radius: f32,
    pub damage: f32,
    pub least: f32,
    /// Its `DamageKey` (name hash; 0 for none, taken in full).
    pub kind: u32,
    /// What it pushes what it breaks with: its own `MaxForce` over its
    /// reach, or the strongest of the blasts going off with it (an RPG's
    /// explosion pushes nothing, its frag 500 over 15 m): the 360 code
    /// adds a push only where it is the stronger, axis by axis
    /// (0x8215CBC8), so the strongest is what shows.
    pub push: BlastPush,
}

/// `blasts` going off together, each pushing what it breaks with the
/// strongest of their pushes ([`Blast::push`]).
pub fn together(mut blasts: Vec<Blast>) -> Vec<Blast> {
    if let Some(strongest) = blasts
        .iter()
        .map(|b| b.push)
        .max_by(|a, b| a.force.total_cmp(&b.force))
    {
        for b in &mut blasts {
            b.push = strongest;
        }
    }
    blasts
}

impl Blast {
    /// The damage at `d` metres from its heart: none past its reach
    /// ([`m2_engine::durability::blast_damage`]).
    pub fn at_distance(&self, d: f32) -> f32 {
        m2_engine::durability::blast_damage(self.damage, self.least, self.radius, d)
    }
}

/// A ram's kind of damage: the vehicles' own `DamageKey` (`Car` on 520
/// vehicle templates, none on 259, nothing else; survey `runover`).
use m2_engine::durability::RAM_KIND;
/// A vehicle rams nothing slower than this, m/s (invented, as fast as it
/// must go to knock anything loose).
const RAM_SPEED: f32 = 1.0;

/// A vehicle as it runs into things: where it is (its model's place),
/// its model's box, how fast it was going before the step just taken
/// stopped it against whatever it hit, and its mass (kg).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crasher {
    pub place: Mat4,
    pub bounds: (Vec3, Vec3),
    pub velocity: Vec3,
    pub mass: f32,
    /// Its template's `SoundKey` (0: none known): what it brings down is
    /// heard by the sound table's cue for the two
    /// ([`m2_engine::tuning::KeyTable::either`]).
    pub sound: u32,
}

/// One place a vehicle's body touched something in the step just taken.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Touch {
    pub key: StaticKey,
    /// Where, world space; `None` if only that it did is known.
    pub at: Option<Vec3>,
    /// How fast the vehicle was closing on it there, along the contact
    /// (m/s).
    pub closing: f32,
}

/// Whether the vehicle touched what is under `key`.
fn touches(touched: &[Touch], key: StaticKey) -> bool {
    touched.iter().any(|t| t.key == key)
}

/// The `ParticleKey` every vehicle's template names (`Vehicle`): the
/// particle table's column for what a vehicle runs into. From samples
/// (the M151, the AMX30 and the rest checked name it).
const VEHICLE_PARTICLES: &str = "Vehicle";

/// Whether a vehicle runs into what is under `key`: its body touched it,
/// else its box overlaps its collision (`boxed`), or, for what has no
/// collision (a bush), its drawn box (`drawn_meets`, [`Crasher::meets`]).
fn runs_into(
    world: &World,
    boxed: &[StaticKey],
    touched: &[Touch],
    key: StaticKey,
    drawn_meets: impl FnOnce() -> bool,
) -> bool {
    met(
        touches(touched, key),
        world.physics.has_static(key).then(|| boxed.contains(&key)),
        drawn_meets,
    )
}

/// [`runs_into`]'s rule: `collision` is whether the box overlaps its
/// collision, `None` for what has none.
fn met(touched: bool, collision: Option<bool>, drawn_meets: impl FnOnce() -> bool) -> bool {
    touched || collision.unwrap_or_else(drawn_meets)
}

impl Crasher {
    /// Whether its box meets a model's box (`bounds`, model space) placed
    /// at `at`, for one its body hasn't touched (a bush with no
    /// collision, or something low its hull rides over): the two boxes,
    /// each turned as placed, overlap ([`boxes_meet`]: a long hedge hit
    /// at its end is met, a fence it drives along a few metres off is
    /// not), and so do their heights (a helicopter or a vehicle on a
    /// bridge flattens nothing under it, as nothing over it).
    fn meets(&self, at: Mat4, (olo, ohi): (Vec3, Vec3)) -> bool {
        let (lo, hi) = self.bounds;
        let centre = at.transform_point3((olo + ohi) * 0.5);
        let half = (ohi - olo) * 0.5;
        let (low, high) = (centre.y - half.y, centre.y + half.y);
        let height = |y: f32| self.place.transform_point3(Vec3::new(0.0, y, 0.0)).y;
        low <= height(hi.y)
            && high >= height(lo.y)
            && boxes_meet((self.place, self.bounds), (at, (olo, ohi)))
    }

    /// How fast it closes on what is under `key`, m/s: the hardest of the
    /// places it `touched` it; its whole speed at what only its box meets
    /// (inferred: a bush with no collision has no contact).
    fn closing(&self, touched: &[Touch], key: StaticKey) -> f32 {
        touched
            .iter()
            .filter(|t| t.key == key)
            .map(|t| t.closing)
            .max_by(f32::total_cmp)
            .unwrap_or(self.velocity.length())
    }

    /// What it does to what it runs into (under `key`), whose template
    /// has `crash` (if any), that comes `loose` or not: plants and bushes
    /// flatten, lampposts go over (knocked loose if they come loose),
    /// fences and the like break apart, loose or not (round D10's tank
    /// shoved a whole fence section aside instead), each under a hit hard
    /// enough for it ([`Crash::gives_to`], the vehicle `closing` at that
    /// many m/s); a loose one with no such property (a crate), or hit too
    /// gently, is shoved.
    fn does(
        &self,
        key: StaticKey,
        crash: Option<Crash>,
        loose: bool,
        closing: f32,
    ) -> Option<Crashed> {
        let down = crash.is_some_and(|c| {
            c.gives_to(self.mass, closing) && !(c.how == CrashHow::KnockedOver && loose)
        });
        if down {
            Some(Crashed::Down(key))
        } else if loose && crash.is_none_or(|c| self.mass >= c.takes) {
            Some(Crashed::Loose(key))
        } else {
            None
        }
    }
}

/// The parts of a model placed at `at` ([`m2_engine::ModelParts`]) that
/// `vehicle` breaks running into it, for a template whose
/// `PhysicsPropertyCrashable` records name nodes (`named`,
/// [`m2_engine::Templates::crash_parts`]): each standing part (not
/// `down`) it ran into, if the hit is hard enough for its record
/// ([`Crash::gives_to`]). `None` if no record names one of the model's
/// parts.
///
/// From the 360 code: each part is a body of its own with its own
/// record's numbers (0x82183CC0), and a contact breaks the body it is with
/// (0x821622E0). So the places the vehicle touched it (`touched`) each
/// tell a part ([`m2_engine::ModelParts::body_at`]); one on a shape with
/// no record (a terrace's ground, its planters and rails on it) breaks
/// nothing. A part with no shapes of its own, or any part where only that
/// the vehicle touched it is known (the props check's), goes by its box
/// meeting the vehicle's, at the vehicle's whole speed (inferred).
fn parts_hit(
    vehicle: &Crasher,
    at: Mat4,
    parts: &m2_engine::ModelParts,
    named: &[(u32, Crash)],
    down: impl Fn(usize) -> bool,
    touched: &[Touch],
) -> Option<Vec<usize>> {
    let mine: Vec<(usize, Crash)> = named
        .iter()
        .filter_map(|&(node, crash)| Some((parts.part_named(node)?, crash)))
        .collect();
    if mine.is_empty() {
        return None;
    }
    let speed = vehicle.velocity.length();
    let back = at.inverse();
    // Each part met, and how fast.
    let mut met: Vec<(usize, f32)> = touched
        .iter()
        .filter_map(|t| {
            let part = parts.body_at(back.transform_point3(t.at?), &down)??;
            Some((part, t.closing))
        })
        .collect();
    let placeless = touched.iter().any(|t| t.at.is_none());
    let by_box: Vec<(usize, f32)> = mine
        .iter()
        .filter(|(k, _)| !down(*k) && !met.iter().any(|m| m.0 == *k))
        .filter_map(|&(k, _)| match parts.body_box(k) {
            Some(b) => placeless.then_some((k, b)),
            None => Some((k, parts.part_box(k)?)),
        })
        .filter(|(_, b)| vehicle.meets(at, *b))
        .map(|(k, _)| (k, speed))
        .collect();
    met.extend(by_box);
    let mut out: Vec<usize> = met
        .into_iter()
        .filter(|&(k, closing)| {
            mine.iter()
                .any(|(j, c)| *j == k && c.gives_to(vehicle.mass, closing))
        })
        .map(|(k, _)| k)
        .collect();
    out.sort_unstable();
    out.dedup();
    Some(out)
}

/// Whether two boxes (each its model-space corners, placed by its
/// matrix) overlap, turned as they are: no line separates them, tried
/// along each box's three edges and every pair of one's edge with the
/// other's (the separating-axis test for two boxes).
fn boxes_meet(
    (a, (alo, ahi)): (Mat4, (Vec3, Vec3)),
    (b, (blo, bhi)): (Mat4, (Vec3, Vec3)),
) -> bool {
    // Each box's middle, its edges' directions, and how far it reaches
    // along each (scaled as its matrix has it).
    let turned = |m: Mat4, lo: Vec3, hi: Vec3| {
        let half = (hi - lo) * 0.5;
        let axes = [m.x_axis, m.y_axis, m.z_axis].map(|c| c.truncate());
        let reach = Vec3::new(
            half.x * axes[0].length(),
            half.y * axes[1].length(),
            half.z * axes[2].length(),
        );
        let axes = axes.map(|v| v.normalize_or_zero());
        (m.transform_point3((lo + hi) * 0.5), axes, reach)
    };
    let (ac, aa, ar) = turned(a, alo, ahi);
    let (bc, ba, br) = turned(b, blo, bhi);
    let apart = bc - ac;
    let parted = |l: Vec3| {
        // Edges near parallel give no direction to try.
        if l.length_squared() < 1e-8 {
            return false;
        }
        let along = |axes: &[Vec3; 3], reach: Vec3| {
            (0..3).map(|i| axes[i].dot(l).abs() * reach[i]).sum::<f32>()
        };
        apart.dot(l).abs() > along(&aa, ar) + along(&ba, br)
    };
    let edges = aa.iter().chain(&ba).copied();
    let crossed = aa.iter().flat_map(|&u| ba.iter().map(move |&v| u.cross(v)));
    !edges.chain(crossed).any(parted)
}

/// What [`Destruction::crash`] did to one of the island's placed objects
/// ([`StaticKey::Object`]) or a state layer's prop ([`StaticKey::Entity`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Crashed {
    /// Brought down (flattened, broken).
    Down(StaticKey),
    /// Comes loose: to be knocked loose (the vehicle's own rule).
    Loose(StaticKey),
}

/// What brought a placed object down, for how it comes down once its prop
/// has loaded.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Cause {
    /// A blast, or a hit with no push (a round, a `DestructionLink`
    /// fall): its pieces pushed as it pushes them, heard and seen coming
    /// down.
    Blast(BlastPush),
    /// A vehicle of `mass` (kg) running into it at `velocity` (m/s): its
    /// pieces knocked on as the vehicle knocks loose what it hits.
    /// `sound` is the vehicle's `SoundKey` (0: none known), what it
    /// brings down is heard by ([`crash_cue`]), even when that comes down
    /// later (a prop put up to fall, [`Destruction::update`]).
    Crash {
        velocity: Vec3,
        mass: f32,
        sound: u32,
    },
}

impl Cause {
    /// How what it brought down of `mass` (kg), standing at `at`, flies
    /// when it has no wreck to show but comes loose: on with the vehicle
    /// ([`crate::game::flung`]), or as the blast pushes it (taken as a
    /// point: the loose props are all under the 2 m³ the push is full up
    /// to).
    fn flings(&self, at: Vec3, mass: f32) -> (Vec3, Vec3) {
        match *self {
            Cause::Crash {
                velocity, mass: by, ..
            } => crate::game::flung(velocity, by, mass),
            Cause::Blast(push) => push.throw(at, at, 1.0),
        }
    }

    /// What a break by it of something whose `SoundKey` is `key` is heard
    /// as: by a vehicle, the sound table's cue for the two
    /// ([`crash_cue`]); by a blast or a round, the table's cue for it and
    /// the ground ([`GROUND_SOUND`]: its pieces coming down on it).
    fn heard(&self, table: Option<&m2_engine::tuning::KeyTable>, key: u32) -> u32 {
        match *self {
            Cause::Crash { sound, .. } => crash_cue(table, sound, key),
            Cause::Blast(_) => crash_cue(table, m2_assets::name_hash(GROUND_SOUND), key),
        }
    }
}

/// The sound table's key for the ground (`Terrain`, the key the 360's
/// collision code gives the island's ground, 0x19FC10AC): what something
/// broken by a blast or a round is heard against. From the 360 code: a
/// template's `SoundKey` (component 0x83654A5C, by part 0x82399040) is
/// read only to look up the sound table for two things meeting, a
/// contact (0x8235E3A8) or a hit (0x8235E190), through 0x8235E600 ->
/// 0x8235E850 -> 0x82398958; nothing plays it as a cue of its own, so
/// a break is heard as its pieces meeting what they come down on.
/// Inferred: that is the ground, and heard as it breaks rather than as
/// each piece lands.
const GROUND_SOUND: &str = "Terrain";

/// What something whose `SoundKey` is `key` run into by a vehicle whose
/// `SoundKey` is `vehicle` is heard as: the sound table's cell for the
/// two, one way round else the other, a key it lacks finding its first
/// row or column (0x8235E850 -> 0x82398958; a vehicle whose key isn't
/// known, 0, so finds the first row); its own key only where there is no
/// table or the cell is empty.
fn crash_cue(table: Option<&m2_engine::tuning::KeyTable>, vehicle: u32, key: u32) -> u32 {
    table.and_then(|t| t.either(vehicle, key)).unwrap_or(key)
}

/// What a model's part state starts: effect template name hash, and
/// where ([`Props::state_effects`]).
pub type Shows = Vec<(u32, Vec3)>;

/// The damage done to the island's placed objects, and those coming down.
#[derive(Debug, Default)]
pub struct Destruction {
    /// Meetings of vehicles and prop bodies the crash rules took
    /// ([`crash_body`](Self::crash_body)): how many, and how many broke.
    pub bodies_met: (u32, u32),
    /// Damage taken so far, by placed object.
    taken: HashMap<usize, f32>,
    /// Destroyed, put up as props, waiting for their models to load to
    /// come down: (object, what did it).
    /// The island's objects destroyed whose props have yet to load:
    /// what destroyed them, and whether it burns them
    /// ([`m2_engine::destroy_route::blast_burns`]).
    falling: Vec<(usize, Cause, bool)>,
    /// Destroyed, by placed object.
    pub destroyed: HashSet<usize>,
    /// What a vehicle's body touched and left standing, logged once each
    /// ([`held`]).
    held: HashSet<StaticKey>,
    /// Breaks to be heard at the next [`update`](Self::update): where, and
    /// the template's `SoundKey`.
    heard: Vec<(Vec3, u32)>,
    /// Effects (template name hashes) to start at the next
    /// [`update`](Self::update), and where.
    thrown: Vec<(Vec3, u32)>,
    /// The `SoundKey` of the vehicle whose crash is being worked out
    /// ([`Crasher::sound`]; 0 outside [`crash`](Self::crash)).
    crashing: u32,
    in_crash: bool,
    /// Damage the physics props have taken so far ([`wear`](Self::wear)).
    worn: HashMap<StaticKey, f32>,
    /// The parts' health of the buildings hit so far, by entity, the
    /// island's by their prop's [`key`] ([`by_part`](Self::by_part)).
    nodes: HashMap<u32, NodeTable>,
    /// Messages for parts of the island's objects (object, node, message),
    /// waiting for the props put up for them to load.
    part_messages: Vec<(usize, u32, u32)>,
    /// The island's objects standing as props since a part of theirs was
    /// worn down: hits go on wearing them as they did.
    stood: HashSet<usize>,
    /// The state layers' props that blow up, worn under their template's
    /// `TickDamage` health and burning down ([`burn`](Self::burn)): the
    /// seconds into the current tick.
    burning: HashMap<StaticKey, f32>,
    /// What those that caught alight show, for the fight to start
    /// ([`update`](Self::update)): their model's `DamageState`'s effects.
    /// By prop, and whether another's strike lit it.
    alight: Vec<(u32, Shows, bool)>,
    /// Worn down and blowing up, to be set off by the fight
    /// ([`crate::combat::Combat::set_off`]): where, its template, and
    /// what its model's `CollapseState` starts (effect name hash, where).
    /// And whether it is held against her.
    pub set_off: Vec<(Vec3, u32, Shows, bool)>,
    /// The blast worn by now is another's strike's
    /// ([`crate::strikes::Strikes::hers`]).
    pub others_strike: bool,
    /// The props, and the island's objects by their entity too, whose last
    /// hurt was such a strike's, or came of it: a burning one's ticks, a
    /// falling part's on its neighbours, a link's. What they set off and
    /// light, however late, is not hers ([`hurt_now`](Self::hurt_now)).
    ///
    /// Inferred: the 360 keeps no such tie, but picks who did each hit
    /// anew from the suspects (0x822F1FB0).
    struck_by_others: HashSet<u32>,
    /// Those of [`brought_down`](Self::brought_down) such a strike wore
    /// through (emptied with it).
    pub brought_down_by_others: HashSet<u32>,
    /// The state layers' props worn through that blew up as their
    /// template's blast and were taken away (a placed water mine: its
    /// script hears of its death, [`crate::mines::report`]).
    pub blew_up: HashSet<u32>,
    /// The state layers' props worn through, for the scripts whose target
    /// one is, whether it left a wreck or not (emptied each step of
    /// theirs, [`crate::mission::MissionLink`]).
    pub brought_down: HashSet<u32>,
    /// Part states the props destroyed went to, for the scripts'
    /// `OnStateChange` ([`take_state_changes`](Self::take_state_changes)):
    /// (entity, machine, state), in order.
    state_changes: Vec<(u32, u32, u32)>,
    /// The island's objects among those (the trees), for the scripts to
    /// make objects of first: (entity, template, where).
    adoptions: Vec<(u32, u32, Vec3)>,
    /// The island's objects destroyed whose links were followed
    /// ([`fall_linked`](Self::fall_linked)).
    linked: HashSet<usize>,
    /// The island's objects a vehicle broke some parts of, put up as
    /// props, waiting for their models to break those parts: (object,
    /// parts, the vehicle's velocity and mass).
    parting: Vec<(usize, Vec<usize>, Vec3, f32)>,
}

/// Whether template `t`'s objects blow up when destroyed: what it leaves
/// on dying (`SpawnOnDeath`) is a blast (`Explosive`).
pub fn explodes(db: &m2_engine::Templates, t: u32) -> bool {
    db.leavings
        .spawns
        .get(&t)
        .is_some_and(|s| s.iter().any(|s| db.explosions.contains_key(s)))
}

impl Destruction {
    /// The damage placed object `i` has taken.
    pub fn damage(&self, i: usize) -> f32 {
        self.taken.get(&i).copied().unwrap_or(0.0)
    }

    /// A placed object's or state layer prop's health, its most and what
    /// is left: (1, 0) once destroyed; `None` where it takes no wear here
    /// (invincible, or a kind of its own).
    pub fn health_of(&self, world: &World, props: &Props, key: StaticKey) -> Option<(f32, f32)> {
        let key = match key {
            StaticKey::Object(i) if self.stood.contains(&i) => StaticKey::Entity(self::key(i)),
            _ => key,
        };
        let gone = match key {
            StaticKey::Entity(e) if object_of(e).is_some_and(|i| self.destroyed.contains(&i)) => {
                true
            }
            StaticKey::Object(i) => self.destroyed.contains(&i) || world.destroyed.contains(&i),
            StaticKey::Entity(e) => props.get(e).is_some_and(|(p, _)| p.wrecked),
            _ => false,
        };
        if gone {
            return Some((1.0, 0.0));
        }
        let (_, durability) = self.wearable(world, props, key)?;
        let taken = match key {
            StaticKey::Object(i) => self.damage(i),
            StaticKey::Entity(e) if props.was_taken_down(e) => 0.0,
            StaticKey::Entity(e) if adopted(e) => object_of(e).map_or(0.0, |i| self.damage(i)),
            _ => self.worn.get(&key).copied().unwrap_or(0.0),
        };
        Some((durability.health, (durability.health - taken).max(0.0)))
    }

    /// What is left of the health of placed object `i`'s part on node
    /// `node`; `None` until a hit has worn the object by its parts.
    pub fn part_health(&self, i: usize, node: u32) -> Option<f32> {
        Some(self.nodes.get(&key(i))?.health(node))
    }

    /// Forgets the damage to the props taken down since last time, before
    /// any more is dealt: one shown again (its layer reloaded) stands as
    /// new. From the 360 code: an object placed gets its template's
    /// `Health` in full and a new node table (0x8222D850). Inferred: nor
    /// does it burn on.
    fn forget_taken_down(&mut self, props: &mut Props) {
        for e in props.take_taken_down() {
            let key = StaticKey::Entity(e);
            self.nodes.remove(&e);
            self.worn.remove(&key);
            self.burning.remove(&key);
            self.struck_by_others.remove(&e);
        }
    }

    /// Object `guid` is taken out of the world by the scripts: if it caught
    /// alight since the last [`update`](Self::update), what it was to show
    /// for it is not started ([`Combat::object_gone`] ends what was).
    pub fn object_gone(&mut self, guid: u32) {
        self.alight.retain(|a| a.0 != guid);
    }

    /// Prop `e` is hurt now: whether by another's strike is kept with it,
    /// the last hurt's word standing, as with the island's explosives
    /// ([`crate::combat::Explosive::by_another`]).
    fn hurt_now(&mut self, e: u32) {
        if self.others_strike {
            self.struck_by_others.insert(e);
        } else {
            self.struck_by_others.remove(&e);
        }
    }

    /// Whether a script's target `e`, brought down now, is another's
    /// strike's doing: such a strike wore it through, or it isn't worn
    /// through (`wrecked`) but was caught by blasts or a ram none of which
    /// was hers (`hers`). The fires its wreck lights are then not hers.
    pub fn felled_by_others(&mut self, e: u32, wrecked: bool, hers: bool) -> bool {
        let others = self.brought_down_by_others.contains(&e) || !wrecked && !hers;
        if others {
            self.struck_by_others.insert(e);
        }
        others
    }

    /// Whether prop `e`'s last hurt was another's strike's.
    pub fn struck_by_others(&self, e: u32) -> bool {
        self.struck_by_others.contains(&e)
    }

    /// Burns the state layers' props alight on by `dt` seconds: each
    /// `TickDamage` `TickLength` one takes its `Damage` in full (the
    /// tick's damage carries no kind, as the island's explosives' does),
    /// until it is destroyed and blows up (0x8240ADF8).
    pub fn burn(
        &mut self,
        world: &mut World,
        props: &mut Props,
        install: Option<&Install>,
        dt: f32,
    ) {
        self.forget_taken_down(props);
        let keys: Vec<StaticKey> = self.burning.keys().copied().collect();
        for key in keys {
            let StaticKey::Entity(e) = key else {
                continue;
            };
            let burn = props
                .get(e)
                .and_then(|(p, _)| world.index.template_db.durability.get(&p.template))
                .and_then(|d| d.burn);
            let (Some(b), Some(t)) = (burn, self.burning.get_mut(&key)) else {
                self.burning.remove(&key);
                continue;
            };
            *t += dt;
            let mut ticks = 0;
            while *t >= b.every {
                *t -= b.every;
                ticks += 1;
            }
            let at = props.centre(e).unwrap_or(Vec3::ZERO);
            // Its ticks are whoever's hurt it last.
            self.others_strike = self.struck_by_others(e);
            for _ in 0..ticks {
                let cause = Cause::Blast(BlastPush::none(at));
                let (hit, by) = ((b.damage, 1.0), (b.damage, 0, 1.0));
                if !self.burning.contains_key(&key)
                    || self.take(world, props, install, key, hit, by, cause)
                {
                    break;
                }
            }
            self.others_strike = false;
        }
    }

    /// Wears down what `key` is (the island's placed object or a state
    /// layer's) by `damage` of kind `kind` (a `DamageKey`'s name hash; 0
    /// for none) landing at `at`: as much as the `ModifierKey` row of the
    /// part struck, else of the whole, takes of that kind in the damage
    /// table (a `PropFragile` chair all of a `Bullet`, half of an
    /// `Explosion`; a `Prop` box and a `Building` wall nothing of either;
    /// [`cell`](Self::cell)), or `unrowed` of it without a table. At its
    /// `Health` it breaks: its wreck if its model has one, else it comes loose where it stood (a hit pushes
    /// nothing; a blast pushes, [`blast`](Self::blast)). Only what has
    /// something to show broken (a wreck, or a model that comes loose)
    /// is worn, and not what the scripts or the pickups bring down (a
    /// mission's gates, crates). True if it broke.
    pub fn wear(
        &mut self,
        world: &mut World,
        props: &mut Props,
        install: Option<&Install>,
        key: StaticKey,
        hit: (f32, u32, f32),
        at: Vec3,
    ) -> bool {
        let cause = Cause::Blast(BlastPush::none(at));
        let struck = self.by_part(world, props, key, (hit.1, hit.2), |b, table, to_model| {
            b.struck(table, to_model.transform_point3(at), hit.0, hit.1)
        });
        match struck {
            Some(worn) => self.deal(world, props, install, key, hit, worn, cause),
            None => self.wear_by(world, props, install, key, hit, cause),
        }
    }

    /// Whether a round of kind `kind` landing at `at` on `key` (`template`'s)
    /// does any harm there: the damage table's cell for the part struck, by
    /// its own `ModifierKey` or one above it, else the whole's, is over 0.
    /// Its `Health`, or none, doesn't come into it. From the 360 code
    /// (`Projectile_HitTest` 0x82296940 by 0x82398D48 and 0x823987D0, which
    /// picks the round's mark by it).
    pub fn harms(
        world: &World,
        props: &Props,
        (key, template): (StaticKey, u32),
        kind: u32,
        at: Vec3,
    ) -> bool {
        let db = &world.index.template_db;
        let keys = db.part_healths.get(&template).map_or(&[][..], |p| &p.keys);
        let own = || {
            let (e, parts, place) = match key {
                StaticKey::Entity(e) => (e, props.model_parts(e)?, props.placed_bounds(e)?.0),
                StaticKey::Object(i) => {
                    let o = world.index.objects.get(i)?;
                    let place = Mat4::from_rotation_translation(o.rotation, o.position);
                    (self::key(i), world.object_model(i)?.parts.as_ref()?, place)
                }
                _ => return None,
            };
            let part = parts.part_at(place.inverse().transform_point3(at), |k| {
                props.part_down(e, k)
            })?;
            part_wear::names(parts, part)
                .iter()
                .find_map(|n| keys.iter().find(|k| k.0 == *n))
                .map(|k| k.1)
        };
        let own = if keys.is_empty() { None } else { own() };
        let row = own.or_else(|| db.modifiers.get(&template).copied());
        Self::cell(world, row, kind, 0.0) > 0.0
    }

    /// What `hit` does to the parts of `key`, given the building as it
    /// stands, its parts' health and the way from the world to its model:
    /// `None` for what is worn whole: all but buildings, and what else has
    /// parts with a damage table row of their own, whose template gives
    /// parts health and leaves no blast ([`crate::part_wear`]). `kind` and
    /// `unrowed` are the hit's, as [`wear`](Self::wear)'s.
    fn by_part(
        &mut self,
        world: &World,
        props: &mut Props,
        key: StaticKey,
        (kind, unrowed): (u32, f32),
        hit: impl FnOnce(&Standing<'_>, &mut NodeTable, Mat4) -> Option<Worn>,
    ) -> Option<Worn> {
        self.forget_taken_down(props);
        let props = &*props;
        let (template, _) = self.wearable(world, props, key)?;
        let db = &world.index.template_db;
        let records = db.node_health.get(&template)?;
        let keys = db.part_healths.get(&template).map_or(&[][..], |p| &p.keys);
        let labels = db.leavings.labels.get(&template);
        let building = labels.is_some_and(|l| l.contains(&part_wear::BUILDING));
        if !(building || !keys.is_empty()) || explodes(db, template) {
            return None;
        }
        let (e, parts, at) = match key {
            StaticKey::Entity(e) => (e, props.model_parts(e)?, props.placed_bounds(e)?.0),
            StaticKey::Object(i) => {
                let o = world.index.objects.get(i)?;
                let at = Mat4::from_rotation_translation(o.rotation, o.position);
                (self::key(i), world.object_model(i)?.parts.as_ref()?, at)
            }
            _ => return None,
        };
        let table = self
            .nodes
            .entry(e)
            .or_insert_with(|| NodeTable::new(records));
        if !Standing::worn_by_part(parts, table) {
            return None;
        }
        let standing = Standing {
            parts,
            down: &|k| props.part_down(e, k),
            cell: &|names| {
                let own = names
                    .iter()
                    .find_map(|n| keys.iter().find(|k| k.0 == *n))
                    .map(|k| k.1);
                let row = own.or_else(|| db.modifiers.get(&template).copied());
                Self::cell(world, row, kind, unrowed)
            },
        };
        hit(&standing, table, at.inverse())
    }

    /// Deals building `key` what a hit did to its parts (`worn`): each
    /// part damaged or destroyed takes its message, its state machine
    /// going on from there ([`Props::send_part`]), and the whole its
    /// share. `hit` is the hit's own, as [`wear`](Self::wear)'s. True if
    /// the whole broke.
    #[allow(clippy::too_many_arguments)]
    fn deal(
        &mut self,
        world: &mut World,
        props: &mut Props,
        install: Option<&Install>,
        key: StaticKey,
        hit: (f32, u32, f32),
        worn: Worn,
        cause: Cause,
    ) -> bool {
        let e = match key {
            StaticKey::Entity(e) => e,
            StaticKey::Object(i) => self::key(i),
            _ => return false,
        };
        let (most, whole) = self.health_of(world, props, key).unwrap_or_default();
        if worn.nodes.iter().any(|n| n.2.before > 0) {
            self.hurt_now(e);
        }
        for &(node, damage, did) in &worn.nodes {
            if did.before == 0 {
                continue;
            }
            crate::spans::say!(
                "destruct: {key:?} part {node:08x} takes {damage:.0} ({:.0} of kind {:08x}): {} \
                 of its {} health left{}, the whole had {whole:.0}",
                hit.0,
                hit.1,
                did.health,
                did.before,
                if did.health == 0 { ", it falls" } else { "" },
            );
            let Some(message) = did.message else {
                continue;
            };
            match key {
                // Its parts are drawn and stood in the way as one until it
                // is put up as a prop, as when a vehicle breaks some.
                StaticKey::Object(i) => {
                    let o = world.index.objects[i];
                    if props.get(e).is_some() || install.is_some_and(|x| props.adopt(x, e, &o)) {
                        self.part_messages.push((i, node, message));
                    }
                }
                _ => self.send_part(world, props, e, node, message),
            }
        }
        if worn.dies {
            self.take(world, props, install, key, (most, 1.0), hit, cause)
        } else if worn.whole {
            self.wear_by(world, props, install, key, hit, cause)
        } else if worn.passed > 0.0 {
            self.take(world, props, install, key, (worn.passed, 1.0), hit, cause)
        } else {
            false
        }
    }

    /// Part `node` of building `e` takes `message`; the states it goes to
    /// at once are the scripts' to hear of.
    fn send_part(&mut self, world: &World, props: &mut Props, e: u32, node: u32, message: u32) {
        for c in props.send_part(e, node, message) {
            crate::spans::say!(
                "destruct: {e:#x}'s part {:08x} goes to {:08x}",
                c.machine,
                c.state
            );
            if !c.sent_off {
                self.tell_state(world, e, c.machine, c.state);
            }
        }
    }

    /// Prop `k`'s part `machine` went to `state`, for the scripts: one of
    /// the island's by its entity (made the scripts' object first). Gives
    /// the entity; `None` if there is none.
    fn tell_state(&mut self, world: &World, k: u32, machine: u32, state: u32) -> Option<u32> {
        let entity = match object_of(k) {
            Some(i) => {
                let o = world.index.objects.get(i)?;
                if !self.adoptions.iter().any(|a| a.0 == o.entity) {
                    self.adoptions.push((o.entity, o.template, o.position));
                }
                o.entity
            }
            None => k,
        };
        self.state_changes.push((entity, machine, state));
        Some(entity)
    }

    /// The parts of prop `e` with health left take `DestroyMsg` as the
    /// whole dies (0x82289F40), their machines running already. False if it
    /// isn't worn by its parts.
    fn destroy_standing(&mut self, world: &World, props: &mut Props, e: u32) -> bool {
        if !props.parts_by_state(e) {
            return false;
        }
        let Some(left) = self.nodes.get_mut(&e).map(NodeTable::destroy_all) else {
            return false;
        };
        for node in left {
            self.send_part(world, props, e, node, route::DESTROY_MSG);
        }
        true
    }

    /// The island's objects with a part worn down whose props have loaded
    /// stand as those from here on, and the parts take their messages.
    fn stand_as_props(&mut self, world: &mut World, props: &mut Props) {
        for (i, node, message) in std::mem::take(&mut self.part_messages) {
            let e = key(i);
            match props.get(e) {
                Some((_, true)) => {}
                Some((_, false)) => {
                    self.part_messages.push((i, node, message));
                    continue;
                }
                None => continue,
            }
            if self.stood.insert(i) {
                world.take(i);
                world.take_static(i);
                props.stand_whole(&mut world.physics, e);
            }
            self.send_part(world, props, e, node, message);
        }
    }

    /// What `key` is, if hits can wear it down: its template and
    /// durability (not broken, taken, knocked loose or already a wreck, not
    /// an explosive the fight counts, not a placed supply or cash, and with
    /// a `Health` above 0 that isn't invincible).
    fn wearable(
        &self,
        world: &World,
        props: &Props,
        key: StaticKey,
    ) -> Option<(u32, m2_engine::durability::Durability)> {
        let template = match key {
            StaticKey::Object(i) => {
                if self.destroyed.contains(&i)
                    || world.destroyed.contains(&i)
                    || world.is_taken(i)
                    || world.knocked_loose(i).is_some()
                    || explodes(&world.index.template_db, world.index.objects[i].template)
                    || !world
                        .object_model(i)
                        .is_some_and(|m| m.has_wreck() || world.loose_mass(i).is_some())
                {
                    return None;
                }
                world.index.objects[i].template
            }
            StaticKey::Entity(e) => match props.get(e) {
                Some((p, _))
                    if !p.wrecked
                        && object_of(e).is_none_or(|i| {
                            self.stood.contains(&i) && !self.destroyed.contains(&i)
                        })
                        && props.knocked_loose(e).is_none() =>
                {
                    p.template
                }
                _ => return None,
            },
            _ => return None,
        };
        let db = &world.index.template_db;
        if crate::placed::kind(db, template).is_some()
            || db.names.get(&template).is_some_and(|n| n.contains("Cash"))
        {
            return None;
        }
        let durability = *db.durability.get(&template).filter(|d| !d.invincible)?;
        (durability.health > 0.0).then_some((template, durability))
    }

    /// The damage table's cell for `row` and damage `kind` (0 for none).
    ///
    /// From the 360 code: what has no `ModifierKey` looks up row 0
    /// (0x82398B18), a hit with no `DamageKey` the column
    /// [`NO_DAMAGE_KEY`](m2_engine::durability::NO_DAMAGE_KEY)
    /// (0x82398FC0), and a key the table lacks finds its first row or
    /// column (0x823987D0). In the game's table that row and that column
    /// give a structure nothing of any weapon.
    ///
    /// Without a table (none read, not the original's case): `unrowed`,
    /// or all of a hit of no kind.
    fn cell(world: &World, row: Option<u32>, kind: u32, unrowed: f32) -> f32 {
        match (world.index.template_db.damage.as_ref(), kind) {
            (Some(table), 0) => table.cell(row.unwrap_or(0), m2_engine::durability::NO_DAMAGE_KEY),
            (Some(table), _) => table.cell(row.unwrap_or(0), kind),
            (None, 0) => 1.0,
            (None, _) => unrowed,
        }
    }

    /// [`cell`](Self::cell) of `template`'s row for its whole.
    fn whole_cell(world: &World, template: u32, kind: u32, unrowed: f32) -> f32 {
        let row = world.index.template_db.modifiers.get(&template).copied();
        Self::cell(world, row, kind, unrowed)
    }

    /// Whether a soldier may shoot at `key` to clear his line of fire
    /// with rounds of `damage` and kind `kind`, as the 360's blocker test
    /// does (0x822EFE48, research thread, 360 notes s23): it must be
    /// something hits wear down, and one round's damage times its row's
    /// cell over its `Health` must be above 0 and no more than 3. (The
    /// faction test, relation to its owner at most 20, passes: the island's
    /// props have no owner, which the 360 rates 0.)
    pub fn shootable_blocker(
        &self,
        world: &World,
        props: &Props,
        key: StaticKey,
        damage: f32,
        kind: u32,
    ) -> bool {
        let Some((template, durability)) = self.wearable(world, props, key) else {
            return false;
        };
        let ratio = damage * Self::whole_cell(world, template, kind, 0.0) / durability.health;
        ratio > 0.0 && ratio <= 3.0
    }

    /// [`wear`](Self::wear) by `cause`: what breaks with nothing to show
    /// broken flies as it says (on with a vehicle that ran into it, away
    /// from a blast).
    fn wear_by(
        &mut self,
        world: &mut World,
        props: &mut Props,
        install: Option<&Install>,
        key: StaticKey,
        (damage, kind, unrowed): (f32, u32, f32),
        cause: Cause,
    ) -> bool {
        self.forget_taken_down(props);
        let Some((template, _)) = self.wearable(world, props, key) else {
            return false;
        };
        let scale = Self::whole_cell(world, template, kind, unrowed);
        let hit = damage * scale;
        // One the disposer refused stands fixed whatever runs into it.
        if let (StaticKey::Entity(e), Cause::Crash { .. }) = (key, cause)
            && props.stands_refused(e)
        {
            return false;
        }
        // A crash counts only past 1 once the cell has scaled it (the 360's
        // 0x82287CF8, as [`m2_engine::durability::crash_damage`]).
        let least = match cause {
            Cause::Crash { .. } => 1.0,
            Cause::Blast(_) => 0.0,
        };
        if hit <= least {
            return false;
        }
        let by = (damage, kind, unrowed);
        self.take(world, props, install, key, (hit, scale), by, cause)
    }

    /// `key` takes `hit` off its health, of `damage` of kind `kind` times
    /// its cell `scale`, and breaks at none by `cause`. True if it broke.
    #[allow(clippy::too_many_arguments)]
    fn take(
        &mut self,
        world: &mut World,
        props: &mut Props,
        install: Option<&Install>,
        key: StaticKey,
        (hit, scale): (f32, f32),
        (damage, kind, _): (f32, u32, f32),
        cause: Cause,
    ) -> bool {
        let at = match cause {
            Cause::Blast(push) => push.at,
            Cause::Crash { .. } => match key {
                StaticKey::Object(i) => world
                    .index
                    .objects
                    .get(i)
                    .map_or(Vec3::ZERO, |o| o.position),
                StaticKey::Entity(e) => props.centre(e).unwrap_or(Vec3::ZERO),
                _ => Vec3::ZERO,
            },
        };
        // The island's object it is, standing as itself or as a prop.
        let island = match key {
            StaticKey::Object(i) => Some(i),
            StaticKey::Entity(e) => object_of(e),
            _ => None,
        };
        let Some((template, durability)) = self.wearable(world, props, key) else {
            return false;
        };
        if let StaticKey::Entity(e) = key {
            self.hurt_now(e);
        }
        let db = &world.index.template_db;
        let health = durability.health;
        let taken = match island {
            Some(i) => self.taken.entry(i).or_default(),
            None => self.worn.entry(key).or_default(),
        };
        let before = *taken;
        *taken += hit;
        let taken = *taken;
        if taken < health {
            // A state layer's prop that blows up, carried from above its
            // `TickDamage` health to under it, catches alight and burns
            // down (0x822889F8, 0x8240ADF8; as the island's explosives,
            // [`crate::combat::Explosive`]): a `_global_explosivebarrel`
            // (50 health, alight under 49) after seven carbine rounds.
            if let (StaticKey::Entity(e), Some(b)) = (key, durability.burn)
                && explodes(db, template)
                && health - before > b.below
                && health - taken < b.below
                && !self.burning.contains_key(&key)
            {
                crate::spans::say!(
                    "destruct: {key:?} caught alight at {:.0} of {health:.0} health, burns out \
                     in {:.1} s",
                    health - taken,
                    b.seconds_to_burn_out(health - taken)
                );
                self.burning.insert(key, 0.0);
                let shows = props.state_effects(e, m2_engine::StateFx::DAMAGE);
                self.alight.push((e, shows, self.others_strike));
            }
            return false;
        }
        self.burning.remove(&key);
        if let (StaticKey::Entity(e), None) = (key, island) {
            self.brought_down.insert(e);
            if self.others_strike {
                self.brought_down_by_others.insert(e);
            }
        }
        let name = db.names.get(&template).map_or("?", String::as_str);
        crate::spans::say!(
            "destruct: {key:?} ({name}) broken at {at:.1}: {taken:.0} of {health:.0} health, last \
             {hit:.0} ({damage:.0} of kind {kind:08x} x {scale}); {}",
            break_sound(world, template, self.in_crash.then_some(self.crashing))
        );
        let sound = db.sound_keys.get(&template).copied();
        // A state layer's prop whose template leaves a blast on dying
        // (`SpawnOnDeath` an `Explosive`: `_global_explosivebarrel`) blows
        // up where it stood, leaving nothing (the island's explosives go
        // off as they always have, by the fight's own count).
        if let StaticKey::Entity(e) = key
            && explodes(db, template)
        {
            let centre = props.centre(e).unwrap_or(at);
            let shows = props.state_effects(e, m2_engine::StateFx::COLLAPSE);
            crate::spans::say!("destruct: {key:?} blows up at {centre:.1}");
            props.hide(&mut world.physics, [e]);
            let hers = !self.others_strike;
            self.set_off.push((centre, template, shows, hers));
            self.blew_up.insert(e);
            return true;
        }
        if let Some(i) = island {
            if install.is_none() && props.get(self::key(i)).is_none() {
                return false;
            }
            let burns = matches!(cause, Cause::Blast(_)) && route::blast_burns(kind);
            self.bring_down(world, props, install, i, cause, burns);
            return true;
        }
        if let StaticKey::Entity(e) = key {
            match cause {
                Cause::Blast(at) => {
                    // Its part machines take the destroying message:
                    // the fire-destroy one from an explosion (from the
                    // 360 code, 0x82289020: [`m2_engine::destroy_route`]).
                    let broke = props.wreck(&mut world.physics, e, Some(at));
                    if broke && !self.destroy_standing(world, props, e) {
                        props.destroy_parts(e, route::destroy_message(1, kind));
                    }
                }
                Cause::Crash { velocity, mass, .. } => {
                    let broke = props.wreck_crashed(&mut world.physics, e, |shifted| {
                        crate::game::flung(velocity, mass, shifted)
                    });
                    if !broke {
                        // The disposer had no place for it: it stands.
                        self.brought_down.remove(&e);
                        return false;
                    }
                    props.destroy_parts(e, route::DESTROY_MSG);
                }
            }
            if let (Some(k), Some(c)) = (sound, props.centre(e)) {
                let k = cause.heard(world.index.template_db.sound_table.as_ref(), k);
                self.heard.push((c, k));
            }
        }
        true
    }

    /// What `vehicle` does ramming what its body touched and its
    /// template says no vehicle breaks running into it, nor comes loose
    /// (a shack, a large jungle tree): it wears it down by the crash
    /// ([`m2_engine::durability::crash_size`] of its mass against a fixed
    /// body's, at its speed, and a hundredth of that), of the vehicles'
    /// kind, `Car`, as its row of the damage table takes of that (a shack
    /// twice it, a big tree's `Vegetation` ten times, a building or a
    /// canopy tree none), counting only past 1. From the 360 code: the
    /// same crash path as vehicle against vehicle (0x82162BB8,
    /// 0x82163758, 0x8228B5F0, 0x82287CF8; props and fixed bodies take
    /// part with a factor of 1, as vehicles). Inferred: its whole speed
    /// as the closing speed (the contact normal isn't kept here). Only
    /// going at [`RAM_SPEED`] or faster. True if it broke.
    fn rammed(
        &mut self,
        world: &mut World,
        props: &mut Props,
        install: &Install,
        key: StaticKey,
        vehicle: &Crasher,
    ) -> bool {
        let speed = vehicle.velocity.length();
        if speed < RAM_SPEED {
            return false;
        }
        let cause = Cause::Crash {
            velocity: vehicle.velocity,
            mass: vehicle.mass,
            sound: vehicle.sound,
        };
        let size = m2_engine::durability::crash_size(vehicle.mass, 0.0, speed);
        let hit = (
            m2_engine::durability::crash_base(size),
            m2_assets::name_hash(RAM_KIND),
            0.0,
        );
        self.wear_by(world, props, Some(install), key, hit, cause)
    }

    /// `vehicle` met prop `e`, a body of its own of `prop_mass` kg, closing
    /// at `closing` m/s along the contact: the crash rules on that real
    /// contact. Its size is [`m2_engine::durability::crash_size`] of both
    /// masses (0x82163758, 0x82162BB8); a hundredth of it, nothing under
    /// [`m2_engine::durability::CRASH_FLOOR`] (0x8228B5F0), wears the prop
    /// by its row of the damage table for a vehicle's ram (0x82287CF8,
    /// [`RAM_KIND`]). True if it broke.
    #[allow(clippy::too_many_arguments)]
    pub fn crash_body(
        &mut self,
        world: &mut World,
        props: &mut Props,
        install: &Install,
        vehicle: &Crasher,
        key: StaticKey,
        closing: f32,
        prop_mass: f32,
    ) -> bool {
        let size = m2_engine::durability::crash_size(vehicle.mass, prop_mass, closing);
        let base = m2_engine::durability::crash_base(size);
        self.bodies_met.0 += 1;
        if base <= 0.0 {
            return false;
        }
        let cause = Cause::Crash {
            velocity: vehicle.velocity,
            mass: vehicle.mass,
            sound: vehicle.sound,
        };
        let hit = (base, m2_assets::name_hash(RAM_KIND), 0.0);
        let broke = self.wear_by(world, props, Some(install), key, hit, cause);
        eprintln!(
            "destruct: a {:.0} kg vehicle met prop {key:?} ({prop_mass:.0} kg) closing at \
             {closing:.1} m/s: size {size:.1}, {base:.2} before its cell{}",
            vehicle.mass,
            if broke { ", it breaks" } else { "" }
        );
        self.bodies_met.1 += u32::from(broke);
        broke
    }

    /// A person walking at `velocity` (their `mass` kg) bumped into prop
    /// `key`, a body of its own, with an impact of `size`
    /// ([`m2_engine::physics::PersonBump`], 0x82178AD8): the crash rules
    /// on it, as the 360 posts it to the same collision queue as a
    /// vehicle's (0x821639B8, queue 0x8320C6F0). A hundredth of it, nothing
    /// under [`m2_engine::durability::CRASH_FLOOR`] (0x8228B5F0), wears the
    /// prop by its row of the damage table for the person's `DamageKey`
    /// (`kind`, 0x82287CF8). True if it broke.
    #[allow(clippy::too_many_arguments)]
    pub fn crash_person(
        &mut self,
        world: &mut World,
        props: &mut Props,
        install: &Install,
        key: StaticKey,
        size: f32,
        kind: u32,
        (velocity, mass): (Vec3, f32),
    ) -> bool {
        let base = m2_engine::durability::crash_base(size);
        if base <= 0.0 || kind == 0 {
            return false;
        }
        let cause = Cause::Crash {
            velocity,
            mass,
            sound: 0,
        };
        let broke = self.wear_by(world, props, Some(install), key, (base, kind, 0.0), cause);
        eprintln!(
            "destruct: a person bumped prop {key:?}: size {size:.1}, {base:.2} before its cell{}",
            if broke { ", it breaks" } else { "" }
        );
        broke
    }

    /// Wears down what `blast` reaches ([`wear`](Self::wear)), the
    /// island's placed objects and the state layers' props (the contracts'
    /// buildings among them), by its damage where it reaches each (as far
    /// as its model's box, [`m2_engine::durability::blast_distance`]), of
    /// its kind; those it breaks come down.
    pub fn blast(
        &mut self,
        world: &mut World,
        props: &mut Props,
        install: Option<&Install>,
        blast: Blast,
    ) {
        let mut reached: Vec<(StaticKey, f32)> = world
            .reached(blast.at, blast.radius)
            .into_iter()
            .map(|(i, d)| (StaticKey::Object(i), d))
            .collect();
        reached.extend(
            props
                .reached(blast.at, blast.radius)
                .into_iter()
                .map(|(e, d)| (StaticKey::Entity(e), d)),
        );
        for (key, d) in reached {
            let damage = blast.at_distance(d);
            let hit = (damage, blast.kind, 1.0);
            let cause = Cause::Blast(blast.push);
            let reached = self.by_part(world, props, key, (hit.1, hit.2), |b, table, to_model| {
                let at = to_model.transform_point3(blast.at);
                Some(b.blasted(table, (at, blast.radius), damage, blast.kind))
            });
            match reached {
                Some(worn) => self.deal(world, props, install, key, hit, worn, cause),
                None => self.wear_by(world, props, install, key, hit, cause),
            };
        }
    }

    /// Destroys placed object `i` by `cause`: put up as a prop to come
    /// down, else drawn as its wreck.
    fn bring_down(
        &mut self,
        world: &mut World,
        props: &mut Props,
        install: Option<&Install>,
        i: usize,
        cause: Cause,
        burns: bool,
    ) {
        self.destroyed.insert(i);
        let o = world.index.objects[i];
        self.hurt_now(key(i));
        self.hurt_now(o.entity);
        let loose = world.loose_mass(i);
        // One with a part broken is put up, or being put up, already.
        let up = props.get(key(i)).is_some();
        if (up || world.object_model(i).is_some_and(|m| m.has_wreck()))
            && (up || install.is_some_and(|x| props.adopt(x, key(i), &o)))
        {
            self.falling.push((i, cause, burns));
        } else if let Some(m) = loose {
            // No wreck to show, but it comes loose (a café chair, a
            // planter): it goes flying, as what is knocked loose does,
            // rather than vanish.
            let (velocity, spin) = cause.flings(o.position, m);
            world.knock(i, velocity, spin);
            if let Some(&k) = world.index.template_db.sound_keys.get(&o.template) {
                let k = self.heard_as(world, k);
                self.heard.push((o.position, k));
            }
        } else {
            // Drawn as its wreck at once: heard now, as one coming down
            // would be ([`update`](Self::update)), if it is no building.
            world.destroyed.insert(i);
            let db = &world.index.template_db;
            let building = db
                .durability
                .get(&o.template)
                .is_some_and(|d| d.collapse.is_some());
            if let Some(&k) = db.sound_keys.get(&o.template).filter(|_| !building) {
                let k = self.heard_as(world, k);
                self.heard.push((o.position, k));
            }
        }
        self.throws_up(world, o.template, o.position);
        world.take_static(i);
    }

    /// What `vehicle` runs into, the island's placed objects and the
    /// state layers' props alike, as each one's template's
    /// `PhysicsPropertyCrashable` has it ([`Crasher::does`]). Those
    /// brought down go at once; those that come loose are handed back for
    /// the vehicle to knock loose. What it runs into is what its body
    /// touched in the step just taken (`touched`: a long fence hit near
    /// its end post counts, as one hit in its middle does), and what its
    /// box meets ([`Crasher::meets`]: a bush with no collision). What its
    /// body touched and still stands is logged once ([`held`]).
    pub fn crash(
        &mut self,
        world: &mut World,
        props: &mut Props,
        install: &Install,
        vehicle: &Crasher,
        touched: &[Touch],
    ) -> Vec<Crashed> {
        self.in_crash = true;
        self.crashing = vehicle.sound;
        let out = self.crash_within(world, props, install, vehicle, touched);
        self.in_crash = false;
        self.crashing = 0;
        out
    }

    fn crash_within(
        &mut self,
        world: &mut World,
        props: &mut Props,
        install: &Install,
        vehicle: &Crasher,
        touched: &[Touch],
    ) -> Vec<Crashed> {
        let (lo, hi) = vehicle.bounds;
        let middle = vehicle.place.transform_point3((lo + hi) * 0.5);
        let radius = (hi - lo).length() * 0.5;
        // The collision its box overlaps: for what has collision (a
        // tree's trunk), that, not its drawn box (a tree's canopy reaches
        // over the road: playtest 4).
        let boxed = world.physics.statics_in_box(vehicle.place, vehicle.bounds);
        let mut out = Vec::new();
        for (i, _) in world.near(middle, radius) {
            if self.destroyed.contains(&i) || world.destroyed.contains(&i) {
                continue;
            }
            let o = world.index.objects[i];
            let Some(m) = world.object_model(i) else {
                continue;
            };
            let key = StaticKey::Object(i);
            let at = Mat4::from_rotation_translation(o.rotation, o.position);
            if !runs_into(world, &boxed, touched, key, || vehicle.meets(at, m.bounds)) {
                continue;
            }
            // Broken a part at a time: put up as a prop, its parts break
            // as it loads; nothing more while it does.
            if self.parting.iter().any(|p| p.0 == i) {
                continue;
            }
            if let Some(hit) = self.crash_object_parts(world, props, install, i, vehicle, touched) {
                out.extend(hit);
                continue;
            }
            let crash = world.index.template_db.crashable.get(&o.template).copied();
            let loose = world.loose_mass(i).is_some();
            match vehicle.does(key, crash, loose, vehicle.closing(touched, key)) {
                Some(Crashed::Down(_)) => {
                    eprintln!(
                        "destruct: object {i} ({:08x}) at {:.1} run into ({:?}) by a {:.0} kg \
                         vehicle at {:.1} m/s; {}",
                        o.model,
                        o.position,
                        crash.map(|c| c.how),
                        vehicle.mass,
                        vehicle.velocity.length(),
                        break_sound(world, o.template, self.in_crash.then_some(self.crashing))
                    );
                    let cause = Cause::Crash {
                        velocity: vehicle.velocity,
                        mass: vehicle.mass,
                        sound: vehicle.sound,
                    };
                    self.bring_down(world, props, Some(install), i, cause, false);
                    out.push(Crashed::Down(key));
                }
                Some(c) => out.push(c),
                None if touches(touched, key)
                    && self.rammed(world, props, install, key, vehicle) =>
                {
                    out.push(Crashed::Down(key));
                }
                None if touches(touched, key) && self.held.insert(key) => {
                    eprintln!("{}", held(world, key, o.model, o.template, crash, vehicle));
                }
                None => {}
            }
        }
        for e in props.standing_near(middle, radius) {
            let (Some((at, bounds)), Some((p, _))) = (props.placed_bounds(e), props.get(e)) else {
                continue;
            };
            // A gate the scripts opened stands where its leaves swung
            // (its collision is theirs, [`Props::open_gate`]): its parts
            // aren't where its model's rest has them, so none is run into.
            if props.gate_open(e).is_some() {
                continue;
            }
            let (template, model, position) = (p.template, p.model, p.position);
            let key = StaticKey::Entity(e);
            if !runs_into(world, &boxed, touched, key, || vehicle.meets(at, bounds)) {
                continue;
            }
            // What breaks a part at a time (a hedge's sections, a gate's
            // leaves): the parts it runs into, each as its own record says.
            if let Some(hit) = self.crash_parts(world, props, e, at, vehicle, touched) {
                out.extend(hit);
                continue;
            }
            let crash = world.index.template_db.crashable.get(&template).copied();
            let loose = props.loose_mass(&world.physics, e).is_some();
            match vehicle.does(key, crash, loose, vehicle.closing(touched, key)) {
                Some(Crashed::Down(_)) => {
                    // One the disposer has no place for stays up and holds
                    // the vehicle as a wall does. Told as down, it gave the
                    // vehicle its speed back every tick it was touched, into
                    // whatever stood behind it, until the overlap threw it
                    // (#1528).
                    let layer = props.layer(e).unwrap_or("a layer not noted").to_owned();
                    if !props.wreck_crashed(&mut world.physics, e, |shifted| {
                        crate::game::flung(vehicle.velocity, vehicle.mass, shifted)
                    }) {
                        if touches(touched, key) && self.held.insert(key) {
                            eprintln!("{}", held(world, key, model, template, crash, vehicle));
                        }
                        continue;
                    }
                    eprintln!(
                        "destruct: prop {e:#x} ({model:08x}, of {}) at {position:.1} run into \
                         ({:?}) by a {:.0} kg vehicle at {:.1} m/s; {}",
                        layer,
                        crash.map(|c| c.how),
                        vehicle.mass,
                        vehicle.velocity.length(),
                        break_sound(world, template, self.in_crash.then_some(self.crashing))
                    );
                    if let Some(&k) = world.index.template_db.sound_keys.get(&template) {
                        let k = self.heard_as(world, k);
                        self.heard.push((position, k));
                    }
                    self.throws_up(world, template, position);
                    out.push(Crashed::Down(key));
                }
                Some(c) => out.push(c),
                None if touches(touched, key)
                    && self.rammed(world, props, install, key, vehicle) =>
                {
                    out.push(Crashed::Down(key));
                }
                None if touches(touched, key) && self.held.insert(key) => {
                    eprintln!("{}", held(world, key, model, template, crash, vehicle));
                }
                None => {}
            }
        }
        out
    }

    /// What `vehicle` does to state layer prop `e` (placed at `at`) if its
    /// template breaks a part at a time ([`parts_hit`]): the parts it runs
    /// into break, the rest standing. `None` for any other prop (left to
    /// the whole-prop rule), else what it brought down (nothing, or the
    /// prop).
    fn crash_parts(
        &mut self,
        world: &mut World,
        props: &mut Props,
        e: u32,
        at: Mat4,
        vehicle: &Crasher,
        touched: &[Touch],
    ) -> Option<Vec<Crashed>> {
        let template = props.get(e)?.0.template;
        let named = world.index.template_db.crash_parts.get(&template)?.clone();
        let parts = props.model_parts(e)?.clone();
        let key = StaticKey::Entity(e);
        let mine: Vec<Touch> = touched.iter().filter(|t| t.key == key).copied().collect();
        let hit = parts_hit(
            vehicle,
            at,
            &parts,
            &named,
            |k| props.part_down(e, k),
            &mine,
        )?;
        let mut out = Vec::new();
        for k in hit {
            let position = props.get(e).map_or(Vec3::ZERO, |(p, _)| p.position);
            self.part_heard(world, template, &parts, at, k, position);
            eprintln!(
                "destruct: prop {e:#x} (of {}) part {k} of {} at {position:.1} run into by a {:.0} \
                 kg vehicle at {:.1} m/s; {}",
                props.layer(e).unwrap_or("a layer not noted"),
                parts.count(),
                vehicle.mass,
                vehicle.velocity.length(),
                break_sound(world, template, self.in_crash.then_some(self.crashing))
            );
            let broke = props.wreck_part(&mut world.physics, e, k, |shifted| {
                crate::game::flung(vehicle.velocity, vehicle.mass, shifted)
            });
            if broke && !out.contains(&Crashed::Down(key)) {
                out.push(Crashed::Down(key));
            }
        }
        Some(out)
    }

    /// The same for the island's placed object `i`: the
    /// parts it runs into break once the object is put up as a prop
    /// ([`update`](Self::update)), the island's copy and its collision
    /// going then. `None` for any other object, else what it brought
    /// down.
    fn crash_object_parts(
        &mut self,
        world: &World,
        props: &mut Props,
        install: &Install,
        i: usize,
        vehicle: &Crasher,
        touched: &[Touch],
    ) -> Option<Vec<Crashed>> {
        let o = world.index.objects[i];
        let at = Mat4::from_rotation_translation(o.rotation, o.position);
        let named = world.index.template_db.crash_parts.get(&o.template)?;
        let parts = world.object_model(i)?.parts.as_ref()?;
        let key = StaticKey::Object(i);
        let mine: Vec<Touch> = touched.iter().filter(|t| t.key == key).copied().collect();
        let hit = parts_hit(vehicle, at, parts, named, |_| false, &mine)?;
        if hit.is_empty() {
            return Some(Vec::new());
        }
        if !props.adopt(install, crate::destruct::key(i), &o) {
            return Some(Vec::new());
        }
        eprintln!(
            "destruct: object {i} ({:08x}) at {:.1}: parts {hit:?} of {} run into by a {:.0} kg \
             vehicle at {:.1} m/s; {}",
            o.model,
            o.position,
            parts.count(),
            vehicle.mass,
            vehicle.velocity.length(),
            break_sound(world, o.template, self.in_crash.then_some(self.crashing))
        );
        for &k in &hit {
            self.part_heard(world, o.template, parts, at, k, o.position);
        }
        self.parting.push((i, hit, vehicle.velocity, vehicle.mass));
        Some(vec![Crashed::Down(key)])
    }

    /// What a break of something whose `SoundKey` is `key` is heard as:
    /// run into by a vehicle, the sound table's cue for the vehicle's key
    /// and its, either way round (0x8235E850 -> 0x82398958: OilCon020's
    /// hedges, `prop_foliage_sml`, against the M151's `veh_armored_light`
    /// give cue 1d0a87e6); broken by a blast or a round, the table's cue
    /// for it and the ground ([`GROUND_SOUND`]); its own key only where
    /// the table has none.
    fn heard_as(&self, world: &World, key: u32) -> u32 {
        let against = if self.in_crash {
            self.crashing
        } else {
            m2_assets::name_hash(GROUND_SOUND)
        };
        crash_cue(world.index.template_db.sound_table.as_ref(), against, key)
    }

    /// What a vehicle bringing down `template` at `at` throws up: the
    /// particle table's effect for its `ParticleKey` (row) struck by a
    /// vehicle (column `Vehicle`): `Vegetation`'s
    /// `global_particle_impact_bullet_leaves`. From the 360 code: a hit's
    /// effect is the table's cell for the struck part's key and the hit's
    /// (0x8218B410 -> 0x82398890). Only while a crash is worked out.
    fn throws_up(&mut self, world: &World, template: u32, at: Vec3) {
        if !self.in_crash {
            return;
        }
        let db = &world.index.template_db;
        let Some(&row) = db.particle_keys.get(&template) else {
            return;
        };
        let column = m2_assets::name_hash(VEHICLE_PARTICLES);
        if let Some(effect) = db.particle_table.as_ref().and_then(|t| t.get(row, column)) {
            self.thrown.push((at, effect));
        }
    }

    /// A part breaking is heard where it stood, as its template's
    /// `SoundKey` says.
    fn part_heard(
        &mut self,
        world: &World,
        template: u32,
        parts: &m2_engine::ModelParts,
        at: Mat4,
        k: usize,
        or: Vec3,
    ) {
        let c = parts
            .part_box(k)
            .map_or(or, |(lo, hi)| at.transform_point3((lo + hi) * 0.5));
        if let Some(&s) = world.index.template_db.sound_keys.get(&template) {
            let s = self.heard_as(world, s);
            self.heard.push((c, s));
        }
        self.throws_up(world, template, c);
    }

    /// Brings down what falls with what was brought down
    /// (`DestructionLink`, [`m2_engine::WorldIndex::falls_with`]): a state
    /// layer's prop wrecked takes those linked to it down (props wrecked
    /// where they stand; the island's objects as a blast there would), and
    /// so on down the links.
    fn fall_linked(&mut self, world: &mut World, props: &mut Props, install: Option<&Install>) {
        let mut fallen = props.take_fallen();
        // The island's objects destroyed since, by entity.
        fallen.extend(
            self.destroyed
                .iter()
                .filter(|i| !self.linked.contains(i))
                .filter_map(|&i| world.index.objects.get(i).map(|o| o.entity))
                .collect::<Vec<_>>(),
        );
        self.linked.extend(self.destroyed.iter().copied());
        let mut seen: HashSet<u32> = HashSet::new();
        while let Some(e) = fallen.pop() {
            if !seen.insert(e) {
                continue;
            }
            let Some(targets) = world.index.falls_with.get(&e).cloned() else {
                continue;
            };
            // Whoever's brought that down brings these down.
            self.others_strike = self.struck_by_others(e);
            for t in targets {
                if props.get(t).is_some_and(|(p, _)| !p.wrecked) {
                    crate::spans::say!("destruct: {t:#x} falls with {e:#x} (DestructionLink)");
                    let at = props.centre(t);
                    self.hurt_now(t);
                    if self.others_strike {
                        self.brought_down_by_others.insert(t);
                    }
                    props.wreck(&mut world.physics, t, at.map(BlastPush::none));
                    fallen.extend(props.take_fallen());
                } else if let Some(i) = world.index.objects.iter().position(|o| o.entity == t)
                    && !self.destroyed.contains(&i)
                    && install.is_some()
                {
                    crate::spans::say!(
                        "destruct: object {i} ({t:#x}) falls with {e:#x} (DestructionLink)"
                    );
                    let at = world.index.objects[i].position;
                    self.bring_down(
                        world,
                        props,
                        install,
                        i,
                        Cause::Blast(BlastPush::none(at)),
                        false,
                    );
                    self.linked.insert(i);
                    fallen.push(t);
                }
            }
            self.others_strike = false;
        }
    }

    /// Brings down those destroyed whose props have loaded: the island's
    /// copy goes, the prop breaks apart (or shows its wreck). One a blast
    /// destroyed is heard coming down, dust rising where its break-up
    /// names points, if it has a building's collapse; one a vehicle ran
    /// into is knocked on by it. Either, with no building's collapse, is
    /// heard as its template's `SoundKey` says ([`break_sound`]).
    /// The part states the props destroyed since the last call went to:
    /// (entity, machine, state), in order.
    pub fn take_state_changes(&mut self) -> Vec<(u32, u32, u32)> {
        std::mem::take(&mut self.state_changes)
    }

    /// The island's objects among those (the trees: no layer makes them
    /// objects of the scripts'), to make so before their states are told:
    /// (entity, template, where).
    pub fn take_adoptions(&mut self) -> Vec<(u32, u32, Vec3)> {
        std::mem::take(&mut self.adoptions)
    }

    pub fn update(
        &mut self,
        world: &mut World,
        props: &mut Props,
        combat: &mut Combat,
        install: Option<&Install>,
    ) {
        self.forget_taken_down(props);
        // What a falling slice's states send its neighbours; only the
        // buildings worn by part here (the scripts keep their own nodes'
        // health, [`m2_game::node_damage`]).
        for (e, share, node) in props.take_part_hurts() {
            if !self.nodes.contains_key(&e) {
                continue;
            }
            let key = StaticKey::Entity(e);
            let most = self.health_of(world, props, key).map_or(0.0, |h| h.0);
            let sent = self.by_part(world, props, key, (0, 1.0), |b, table, _| {
                Some(b.sent(table, node, share, most))
            });
            if let Some(worn) = sent {
                let damage = worn.nodes.first().map_or(worn.passed, |n| n.1);
                crate::spans::say!(
                    "destruct: {key:?}'s falling part sends {node:08x} {share} of its most health"
                );
                let cause = Cause::Blast(BlastPush::none(props.centre(e).unwrap_or(Vec3::ZERO)));
                self.others_strike = self.struck_by_others(e);
                self.deal(world, props, install, key, (damage, 0, 1.0), worn, cause);
                self.others_strike = false;
            }
        }
        self.fall_linked(world, props, install);
        for (at, key) in self.heard.drain(..) {
            combat.broke(at, key);
        }
        for (at, effect) in self.thrown.drain(..) {
            combat.game_fx.push(crate::combat::GameFx {
                template: crate::combat::FxTemplate::Hash(effect),
                at,
                hold: None,
                turn: None,
                owner: None,
                surface: None,
            });
        }
        self.stand_as_props(world, props);
        for (e, shows, others) in self.alight.drain(..) {
            combat.state_shows_of(Some(e), shows, others);
        }
        // The parts' states changed a step ago, applied: what of each
        // shows, its collision, and the effects of those a message
        // entered ([`Props::apply_states`]).
        for (e, shows) in props.apply_states(&mut world.physics) {
            combat.state_shows_of(Some(e), shows, self.struck_by_others.contains(&e));
        }
        // Their part machines' changes (from [`Props::destroy_parts`] on):
        // what each state starts (but the collapse's, which the bring-down
        // below shows), and for the scripts, the island's by their entity
        // (made the scripts' objects first).
        for (k, c) in props.take_part_changes() {
            if c.state != route::COLLAPSE {
                let shows = props.part_effects(k, c.machine, c.state);
                // On a part sent off, not on what it left (whether the
                // 360 ends it with that is not read).
                let on = (!c.sent_off).then_some(k);
                combat.state_shows_of(on, shows, self.struck_by_others.contains(&k));
            }
            // A part sent off as an object of its own (a burning palm's
            // leaves): the change is that object's, whose effects show, but
            // not the object's it left, whose script is not told.
            if c.sent_off {
                crate::spans::say!(
                    "destruct: {k:#x}'s part {:08x} goes off in {:08x}",
                    c.machine,
                    c.state
                );
                continue;
            }
            if let Some(entity) = self.tell_state(world, k, c.machine, c.state) {
                crate::spans::say!(
                    "destruct: {entity:#x}'s part {:08x} goes to {:08x}",
                    c.machine,
                    c.state
                );
            }
        }
        // The island's objects broken a part at a time whose props have
        // loaded: the island's copy and its collision go, the prop stands
        // with those parts broken (and its others in the way).
        self.parting.retain(|(i, parts, velocity, mass)| {
            let key = key(*i);
            match props.get(key) {
                Some((_, true)) => {}
                Some((_, false)) => return true,
                None => return false,
            }
            world.take(*i);
            world.take_static(*i);
            for &k in parts.iter() {
                props.wreck_part(&mut world.physics, key, k, |shifted| {
                    crate::game::flung(*velocity, *mass, shifted)
                });
            }
            false
        });
        for (i, cause, burns) in std::mem::take(&mut self.falling) {
            let key = key(i);
            let others = self.struck_by_others.contains(&key);
            match props.get(key) {
                Some((_, true)) => {}
                Some((_, false)) => {
                    self.falling.push((i, cause, burns));
                    continue;
                }
                // Taken down (should not be): drawn as its wreck instead.
                None => {
                    world.destroyed.insert(i);
                    continue;
                }
            }
            world.take(i);
            let template = world.index.objects[i].template;
            let db = &world.index.template_db;
            let building = db
                .durability
                .get(&template)
                .is_some_and(|d| d.collapse.is_some());
            let sound_key = db
                .sound_keys
                .get(&template)
                .map(|&k| cause.heard(db.sound_table.as_ref(), k));
            match cause {
                Cause::Blast(from) => {
                    props.wreck(&mut world.physics, key, Some(from));
                    // Its part machines take the destroying message, as a
                    // state layer's prop's do ([`Self::wear_by`]).
                    if !self.destroy_standing(world, props, key) {
                        props.destroy_parts(
                            key,
                            if burns {
                                route::FIRE_DESTROY_MSG
                            } else {
                                route::DESTROY_MSG
                            },
                        );
                    }
                    if props.broke_apart(key) && building {
                        if let Some(at) = props.centre(key) {
                            let sent =
                                props.state_messages(key, m2_engine::StateFx::COLLAPSE, false);
                            crate::spans::say!(
                                "collapse: {} ({template:08x}) sends {sent:08x?}, set {:08x}",
                                db.names.get(&template).map_or("?", String::as_str),
                                db.spawn_sounds.get(&template).map_or(0, |s| s.set)
                            );
                            combat.collapse(at, template, &sent);
                            props.heard_collapse(key);
                            // Who the coming-down catches (0x823977C8).
                            if let (Some(b), Some(m)) = (props.world_box(key), props.model_box(key))
                            {
                                let caught = crate::combat::CollapseBox {
                                    world: b,
                                    model: m,
                                    shape: props.collision_of(key),
                                };
                                combat.collapse_catches(caught, others);
                            }
                        }
                        // What its model's `CollapseState` starts (a gate's
                        // smoke, the collapse's bits).
                        let shows = props.state_effects(key, m2_engine::StateFx::COLLAPSE);
                        combat.state_shows_of(Some(key), shows, others);
                    }
                }
                Cause::Crash { velocity, mass, .. } => {
                    props.wreck_crashed(&mut world.physics, key, |shifted| {
                        crate::game::flung(velocity, mass, shifted)
                    });
                    props.destroy_parts(key, route::DESTROY_MSG);
                }
            }
            if !building && let Some(k) = sound_key {
                let at = props.centre(key).unwrap_or(world.index.objects[i].position);
                combat.broke(at, k);
            }
        }
    }
}

/// What is heard as one of `template`'s breaks, for the log: a building
/// (it has `BuildingCollapseAnim`) comes down to a blast with the
/// collapse's rumble; anything else is heard as its `SoundKey` says
/// (`sound: key ... plays ...` logs what that is), or not at all if it
/// has none (no other sound stands in).
fn break_sound(world: &World, template: u32, crashing: Option<u32>) -> String {
    let db = &world.index.template_db;
    let name = db.names.get(&template).map_or("?", String::as_str);
    let building = db
        .durability
        .get(&template)
        .is_some_and(|d| d.collapse.is_some());
    match db.sound_keys.get(&template) {
        _ if building => {
            format!("template {template:08x} {name:?} has a building's collapse: no break sound")
        }
        Some(&k) if crashing.is_some() => {
            let v = crashing.unwrap_or(0);
            format!(
                "template {template:08x} {name:?} (SoundKey {k:08x}) heard as cue {:08x} of the \
                 sound table (vehicle key {v:08x})",
                crash_cue(db.sound_table.as_ref(), v, k)
            )
        }
        Some(&k) => format!(
            "template {template:08x} {name:?} (SoundKey {k:08x}) heard as cue {:08x} of the sound \
             table (against the ground)",
            crash_cue(
                db.sound_table.as_ref(),
                m2_assets::name_hash(GROUND_SOUND),
                k
            )
        ),
        None => format!("template {template:08x} {name:?} has no SoundKey: none played"),
    }
}

/// The line logged for what a vehicle's body touched and left standing
/// (`key`, of `model` and `template`, whose template has `crash`, if
/// any): which template holds it, by name, and what its
/// `PhysicsPropertyCrashable` reads, for a run to tell a wall the data
/// keeps standing from one it should break.
fn held(
    world: &World,
    key: StaticKey,
    model: u32,
    template: u32,
    crash: Option<Crash>,
    vehicle: &Crasher,
) -> String {
    format!(
        "destruct: a {:.0} kg vehicle at {:.1} m/s held by {key:?} ({model:08x}), template \
         {template:08x} {:?}, crashable {crash:?}",
        vehicle.mass,
        vehicle.velocity.length(),
        world
            .index
            .template_db
            .names
            .get(&template)
            .map_or("?", String::as_str),
    )
}

#[cfg(test)]
mod tests {
    use m2_math::glam::Quat;

    use super::*;

    /// A sound table of rows Car, Plant (keys 1, 2) and column Plant (2):
    /// Car x Plant cue 0xc0e, Plant x Plant empty.
    fn plant_table() -> m2_engine::tuning::KeyTable {
        // The asset's layout: rows and columns at 0x48 and 0x4c, their
        // keys from 0x50, then 8-byte cells.
        let mut d = vec![0u8; 0x50];
        d[0x48..0x4c].copy_from_slice(&2u32.to_le_bytes());
        d[0x4c..0x50].copy_from_slice(&1u32.to_le_bytes());
        for w in [1u32, 2, 2, 0xc0e, 0, 0, 0] {
            d.extend_from_slice(&w.to_le_bytes());
        }
        m2_engine::tuning::KeyTable::parse(&d).expect("a table")
    }

    #[test]
    fn what_a_vehicle_runs_into_is_heard_by_the_sound_tables_cue() {
        let t = plant_table();
        // The plant's own key (2) has no sound of its own: the car's row
        // decides (bring_down's loose and wreck branches, the parts of a
        // part-breaking object, all by `heard_as` in a crash).
        assert_eq!(crash_cue(Some(&t), 1, 2), 0xc0e);
        // A vehicle whose key isn't known finds the first row.
        assert_eq!(crash_cue(Some(&t), 0, 2), 0xc0e);
        // No table, or an empty cell both ways: its own key.
        assert_eq!(crash_cue(None, 1, 2), 2);
        assert_eq!(crash_cue(Some(&t), 2, 2), 2);
    }

    #[test]
    fn what_comes_down_later_is_heard_as_its_cause_has_it() {
        // A prop put up to fall (`falling`) or a state layer's prop
        // wrecked at once: run into, the table's cue; blown up, its own.
        let t = plant_table();
        let crash = Cause::Crash {
            velocity: Vec3::X,
            mass: 3000.0,
            sound: 1,
        };
        assert_eq!(crash.heard(Some(&t), 2), 0xc0e);
        assert_eq!(crash.heard(None, 2), 2);
        // Blown up or shot down: the table's cue for it against the
        // ground (`Terrain`: a key this table lacks, so its first row).
        let blast = Cause::Blast(BlastPush::none(Vec3::ZERO));
        assert_eq!(blast.heard(Some(&t), 2), 0xc0e);
        assert_eq!(blast.heard(None, 2), 2);
        assert_eq!(m2_assets::name_hash(GROUND_SOUND), 0x19fc_10ac);
    }

    const SLAB: [u32; 2] = [0x11, 0x12];
    const SIGN: u32 = 0x13;
    const SHELL: u32 = 0x5e11;
    const HOTEL: StaticKey = StaticKey::Entity(9);

    /// A building as the contracts' hotel is made, stood 100 m out: two
    /// slabs of 100 health passing all on, a sign of 50 passing none, 250
    /// for the whole. A slab struck down collapses, and a while on brings
    /// the other down; the sign just falls.
    fn hotel() -> (World, Props, Destruction, Combat) {
        let (index, parts, states) = hotel_data();
        let mut props = Props::default();
        props.show_parts_for_test(9, HOTEL_AT, HOTEL_TEMPLATE, parts, states);
        let world = World::by_hand(index).expect("a world");
        (world, props, Destruction::default(), Combat::default())
    }

    const HOTEL_AT: Vec3 = Vec3::new(100.0, 0.0, 0.0);
    const HOTEL_TEMPLATE: u32 = 0x7e;

    /// Parts' shapes and pictures: an upright plate each, facing -z, of
    /// its box's width and height.
    fn plates(nodes: &[u32], boxes: &[(Vec3, Vec3)]) -> m2_engine::ModelParts {
        let mesh = |(k, &(lo, hi)): (usize, &(Vec3, Vec3))| {
            let v = vec![
                lo,
                Vec3::new(hi.x, lo.y, lo.z),
                Vec3::new(hi.x, hi.y, lo.z),
                Vec3::new(lo.x, hi.y, lo.z),
            ];
            (Some(k), v, vec![[0, 1, 2], [0, 2, 3]], true)
        };
        let meshes = boxes.iter().enumerate().map(mesh).collect();
        m2_engine::ModelParts::by_hand(nodes, boxes, meshes)
    }

    /// The hotel's template data, its parts and their states.
    fn hotel_data() -> (
        m2_engine::WorldIndex,
        m2_engine::ModelParts,
        (m2_assets::model::PartStates, Vec<u32>),
    ) {
        use m2_assets::model::{PartMachine, PartStates, STATE_INTACT, StateActs};
        use m2_engine::durability::Durability;
        use m2_engine::node_health::NodeRecord;
        const TEMPLATE: u32 = HOTEL_TEMPLATE;
        const SENDS: u32 = 0x3cc4_e770;
        let [left, right] = SLAB;
        let (whole, sign) = (0x21, 0x22);
        let mut index = m2_engine::WorldIndex::default();
        let db = &mut index.template_db;
        with_fire(db);
        db.durability.insert(
            TEMPLATE,
            Durability {
                health: 250.0,
                invincible: false,
                collapse: None,
                burn: None,
            },
        );
        let rec = |node, health, pass_through| NodeRecord {
            node,
            health,
            pass_through,
            threshold: 0.0,
        };
        db.node_health.insert(
            TEMPLATE,
            vec![
                rec(left, 100.0, 1.0),
                rec(right, 100.0, 1.0),
                rec(SIGN, 50.0, 0.0),
            ],
        );
        let labels = &mut db.leavings.labels;
        labels.insert(TEMPLATE, vec![part_wear::BUILDING]);
        db.modifiers.insert(TEMPLATE, whole);
        let keys = &mut db.part_healths.entry(TEMPLATE).or_default().keys;
        keys.push((SIGN, sign));
        db.damage = Some(m2_engine::tuning::DamageTable::from_cells(
            vec![whole, sign],
            vec![SHELL, route::EXPLOSION],
            vec![0.4, 0.0, 1.0, 0.5],
        ));
        let boxes = [
            (Vec3::new(-10.0, 0.0, 0.0), Vec3::new(0.0, 20.0, 0.0)),
            (Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 0.0)),
            (Vec3::new(-6.0, 4.0, -1.0), Vec3::new(-4.0, 6.0, -1.0)),
        ];
        let parts = plates(&[left, right, SIGN], &boxes);
        let machine = |node: u16, sends: Vec<(f32, u32)>| {
            let down = vec![
                (route::DESTROY_MSG, route::COLLAPSE),
                (route::FIRE_DESTROY_MSG, route::COLLAPSE),
            ];
            let acts = vec![
                StateActs {
                    on: down,
                    ..Default::default()
                },
                StateActs {
                    delayed: vec![(SENDS, node, 0.75, 1.5)],
                    ..Default::default()
                },
                StateActs {
                    sends,
                    ..Default::default()
                },
            ];
            PartMachine {
                node: Some(node),
                states: [STATE_INTACT, route::COLLAPSE, SENDS]
                    .map(|s| (s, Vec::new()))
                    .to_vec(),
                starts: [Some(STATE_INTACT), None],
                acts,
            }
        };
        let states = PartStates {
            machines: vec![
                machine(1, vec![(1.0, right)]),
                machine(2, vec![(1.0, left)]),
                machine(3, Vec::new()),
            ],
            ..Default::default()
        };
        (index, parts, (states, vec![0, left, right, SIGN]))
    }

    /// The hotel as one of the island's own objects: its slabs come down
    /// one at a time as a state layer's do, the object standing as a prop
    /// from the first on, and it dies with its last part.
    #[test]
    fn one_of_the_islands_buildings_comes_down_a_part_at_a_time() {
        const ENTITY: u32 = 0x900;
        const MODEL: u32 = 1;
        let (mut index, parts, states) = hotel_data();
        index
            .objects
            .push(placed_at(ENTITY, MODEL, HOTEL_TEMPLATE, HOTEL_AT));
        let mut world = World::by_hand(index).expect("a world");
        let bounds = (Vec3::new(-10.0, 0.0, -1.0), Vec3::new(10.0, 20.0, 0.0));
        let gpu = crate::npc::model_of(Some(parts.clone()), bounds, true);
        world.load_by_hand(MODEL, gpu);
        let (mut props, mut d) = (Props::default(), Destruction::default());
        let mut combat = Combat::default();
        let slab = Vec3::new(105.0, 10.0, 0.0);
        let shell = |d: &mut Destruction, w: &mut World, p: &mut Props, key, at| {
            d.wear(w, p, None, key, (100.0, SHELL, 0.0), at)
        };
        let object = StaticKey::Object(0);
        for _ in 0..2 {
            assert!(!shell(&mut d, &mut world, &mut props, object, slab));
        }
        assert_eq!(d.nodes[&key(0)].health(SLAB[1]), 20.0);
        // No game files, so its prop is put up by hand before the third.
        props.show_parts_for_test(key(0), HOTEL_AT, HOTEL_TEMPLATE, parts, states);
        let wrote = crate::spans::WRITES.get();
        assert!(!shell(&mut d, &mut world, &mut props, object, slab));
        assert!(!world.is_taken(0), "until its prop takes its place");
        d.update(&mut world, &mut props, &mut combat, None);
        assert!(world.is_taken(0));
        // What the slab took and where it goes: a write each (#1759).
        assert_eq!(crate::spans::WRITES.get() - wrote, 2);
        assert_eq!(
            d.take_state_changes(),
            [(ENTITY, SLAB[1], route::COLLAPSE)],
            "told as the object's"
        );
        let stands = StaticKey::Entity(key(0));
        assert!(world.physics.has_static(stands), "in the way as before");
        let (most, left) = d.health_of(&world, &props, stands).unwrap();
        assert!(most == 250.0 && (left - 127.6).abs() < 0.1, "{left}");
        assert_eq!(d.health_of(&world, &props, object), Some((most, left)));
        // The other slab, then the sign, on the prop: it is down.
        for _ in 0..20 {
            d.update(&mut world, &mut props, &mut combat, None);
            props.advance(0.1);
        }
        assert!(!d.destroyed.contains(&0));
        let sign = Vec3::new(95.0, 5.0, -1.0);
        assert!(shell(&mut d, &mut world, &mut props, stands, sign));
        assert!(d.destroyed.contains(&0));
        assert!(d.brought_down.is_empty(), "no state layer's entity");
        d.update(&mut world, &mut props, &mut combat, None);
        assert!(d.falling.is_empty());
        assert!(!shell(&mut d, &mut world, &mut props, stands, slab));
    }

    /// One of the island's buildings standing as a prop since a part of it
    /// was worn down is reached by a blast at its edge, far from its own
    /// place, and worn as if every prop were looked up; those far off are
    /// not looked up (#1759).
    #[test]
    fn a_blast_finds_an_island_building_that_stands_as_a_prop() {
        let blasted = |everything: bool| {
            let (mut index, parts, states) = hotel_data();
            (index.objects).push(placed_at(0x900, 1, HOTEL_TEMPLATE, HOTEL_AT));
            let mut world = World::by_hand(index).expect("a world");
            let (mut props, mut d) = (Props::default(), Destruction::default());
            let e = key(0);
            props.show_parts_for_test(e, HOTEL_AT, HOTEL_TEMPLATE, parts, states);
            for far in 1..=300 {
                props.show_for_test(far, HOTEL_AT + Vec3::X * (100.0 + far as f32));
            }
            d.stood.insert(0);
            world.take(0);
            if everything {
                props.look_up_all_for_test();
            }
            // Its model loaded, but not stood up yet: not the prop's to take.
            assert_eq!(props.reached(HOTEL_AT, 5.0), []);
            props.stand_whole(&mut world.physics, e);
            let before = props.looked_up_for_test();
            // Its far corner is 22.4 m from its place, 2 m from the blast.
            let at = HOTEL_AT + Vec3::new(12.0, 20.0, 0.0);
            assert_eq!(props.reached(at, 5.0), [(e, 2.0)]);
            let looked_up = props.looked_up_for_test() - before;
            let blast = Blast {
                at,
                radius: 5.0,
                damage: 60.0,
                least: 60.0,
                kind: SHELL,
                push: BlastPush::none(at),
            };
            d.blast(&mut world, &mut props, None, blast);
            let parts = [SLAB[0], SLAB[1], SIGN].map(|n| d.part_health(0, n));
            assert!(parts[1] < parts[0], "the slab it is at: {parts:?}");
            let whole = d.health_of(&world, &props, StaticKey::Entity(e));
            (looked_up, parts, whole)
        };
        let (near, all) = (blasted(false), blasted(true));
        assert_eq!((near.0, all.0), (1, 301));
        assert_eq!((near.1, near.2), (all.1, all.2));
    }

    fn placed_at(
        entity: u32,
        model: u32,
        template: u32,
        position: Vec3,
    ) -> m2_engine::world::ObjectPlacement {
        m2_engine::world::ObjectPlacement {
            entity,
            model,
            position,
            rotation: Quat::IDENTITY,
            named: false,
            fade: None,
            template,
        }
    }

    /// The weapon classes' damage keys, a vehicle's last.
    const WEAPONS: [&str; 9] = [
        "Bullet",
        "BulletLarge",
        "Explosion",
        "ExplosionLarge",
        "Rocket",
        "RocketLarge",
        "Airstrike",
        "BunkerBuster",
        "Car",
    ];

    /// What each row takes of each of [`WEAPONS`]. The table sorts by kind
    /// of target, not by material.
    const TAKES: [(&str, [f32; 9]); 7] = [
        ("Building", [0.0, 0.0, 0.0, 1.5, 0.17, 0.4, 1.5, 10.0, 0.0]),
        ("Bunker", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]),
        ("Fence", [0.0, 0.0, 0.25, 2.0, 0.17, 0.4, 5.0, 10.0, 1.0]),
        ("Prop", [0.0; 9]),
        ("PropFragile", [1.0, 1.0, 0.5, 1.0, 1.0, 1.0, 5.0, 1.0, 2.0]),
        ("Car", [0.025, 0.1, 0.5, 1.0, 1.0, 2.0, 5.0, 1.0, 2.0]),
        ("Shack", [0.0, 0.25, 0.5, 2.0, 2.0, 1.0, 1.0, 1.0, 2.0]),
    ];

    /// The structures the check hits, what each is made of, and the row
    /// its template carries (the game's own examples: the VZ outposts'
    /// guard and alarm towers and walls, the oil company's wall gate, the
    /// shanty towns' sheds, chain link fences).
    const STRUCTURES: [(&str, &str); 9] = [
        ("a concrete tower", "Building"),
        ("a concrete wall", "Building"),
        ("a steel wall gate", "Building"),
        ("a building", "Building"),
        ("a concrete bunker", "Bunker"),
        ("a steel fuel tank", "Car"),
        ("a steel container", "Prop"),
        ("a wooden shed", "Shack"),
        ("a chain link fence", "Fence"),
    ];

    const BODY: u32 = 0x31;
    const LAMP: u32 = 0x32;
    const OTHER_LAMP: u32 = 0x33;

    /// The table of [`TAKES`], its first row and column those of no key,
    /// as the game's has them.
    fn takes_table() -> m2_engine::tuning::DamageTable {
        use m2_assets::name_hash;
        let none = m2_engine::durability::NO_DAMAGE_KEY;
        let rows = std::iter::once(none).chain(TAKES.iter().map(|r| name_hash(r.0)));
        let columns = std::iter::once(none).chain(WEAPONS.map(name_hash));
        let mut cells = vec![0.0; WEAPONS.len() + 1];
        for (_, takes) in TAKES {
            cells.push(0.0);
            cells.extend(takes);
        }
        m2_engine::tuning::DamageTable::from_cells(rows.collect(), columns.collect(), cells)
    }

    /// A structure of row `kind`, 10 m wide and 20 high, of 1000 health,
    /// as an island object (0) and as a state layer's prop (9), with two
    /// lamps on its face of 50 health: `PropFragile` parts passing
    /// nothing on, whose records come before the whole's, as in the
    /// game's buildings. The rows are read from template records.
    fn structure(kind: &str) -> (World, Props) {
        structure_named("a structure", kind, 1000.0)
    }

    /// [`structure`]: its template's name, and the health of its whole and
    /// its body.
    fn structure_named(name: &str, kind: &str, health: f32) -> (World, Props) {
        use m2_assets::layer::{Component, Field, Layer};
        use m2_assets::name_hash;
        use m2_engine::durability::{self, Durability};
        use m2_engine::node_health::NodeRecord;
        const TEMPLATE: u32 = 0x51;
        const MODEL: u32 = 1;
        let words = [
            [1, TEMPLATE, LAMP, name_hash("PropFragile")],
            [1, TEMPLATE, OTHER_LAMP, name_hash("PropFragile")],
            [1, TEMPLATE, 0, name_hash(kind)],
        ];
        let data: Vec<u8> = words
            .concat()
            .iter()
            .flat_map(|w| w.to_le_bytes())
            .collect();
        let named: Vec<u8> = ([1, TEMPLATE].iter().flat_map(|w| w.to_le_bytes()))
            .chain(name.bytes())
            .chain([0, 0])
            .collect();
        let field = |(name, offset)| Field {
            ty: 5,
            name_hash: name_hash(name),
            unk_0x08: 0,
            offset,
            bit_shift: 0,
            bit_width: 0,
        };
        let records = Layer {
            header: [0, 0],
            enums: &[],
            components: vec![
                Component {
                    name: "ModifierKey",
                    hash: name_hash("ModifierKey"),
                    version: 1,
                    count: 3,
                    flags: 0,
                    record_size: 8,
                    fields: [("Name", 0), ("ModifierKey", 4)].map(field).to_vec(),
                    data: &data,
                    grouped: true,
                },
                Component {
                    name: "Name",
                    hash: name_hash("Name"),
                    version: 1,
                    count: 1,
                    flags: 0,
                    record_size: 0,
                    fields: Vec::new(),
                    data: &named,
                    grouped: true,
                },
            ],
            flgt: 0,
            flags: &[],
            uniq: &[],
        };
        let mut index = m2_engine::WorldIndex::default();
        let db = &mut index.template_db;
        db.names.insert(TEMPLATE, name.to_owned());
        db.modifiers = durability::modifier_keys(&records);
        db.part_healths = m2_engine::vehicle_damage::read(&records);
        db.damage = Some(takes_table());
        let whole = Durability {
            health,
            invincible: false,
            collapse: None,
            burn: None,
        };
        db.durability.insert(TEMPLATE, whole);
        let node = |node, health, pass_through| NodeRecord {
            node,
            health,
            pass_through,
            threshold: 0.0,
        };
        let lamps = [LAMP, OTHER_LAMP].map(|n| node(n, 50.0, 0.0));
        let nodes = [vec![node(BODY, health, 1.0)], lamps.to_vec()].concat();
        db.node_health.insert(TEMPLATE, nodes);
        if kind == "Building" {
            let labels = &mut db.leavings.labels;
            labels.insert(TEMPLATE, vec![part_wear::BUILDING]);
        }
        index
            .objects
            .push(placed_at(0x900, MODEL, TEMPLATE, Vec3::ZERO));
        let boxes = [
            (Vec3::ZERO, Vec3::new(10.0, 20.0, 0.0)),
            (Vec3::new(4.0, 15.0, -0.01), Vec3::new(4.5, 15.5, -0.01)),
            (Vec3::new(6.0, 15.0, -0.01), Vec3::new(6.5, 15.5, -0.01)),
        ];
        let parts = plates(&[BODY, LAMP, OTHER_LAMP], &boxes);
        let mut world = World::by_hand(index).expect("a world");
        let bounds = (Vec3::new(0.0, 0.0, -0.01), Vec3::new(10.0, 20.0, 0.0));
        let gpu = crate::npc::model_of(Some(parts.clone()), bounds, true);
        world.load_by_hand(MODEL, gpu);
        let mut props = Props::default();
        props.show_parts_for_test(9, Vec3::ZERO, TEMPLATE, parts, Default::default());
        (world, props)
    }

    const ON_BODY: Vec3 = Vec3::new(2.0, 3.0, 0.0);
    const ON_LAMP: Vec3 = Vec3::new(4.2, 15.2, -0.01);
    const ON_OTHER_LAMP: Vec3 = Vec3::new(6.2, 15.2, -0.01);
    /// What a part that passes all on passes of each point (255 parts of
    /// 0.004).
    const ALL: f32 = 1.02;

    /// From the 360 code (0x82296940 by 0x82398D48): whether a round does
    /// harm goes by the part struck, a lamp on a building by the lamp's
    /// own row; one of the island's or a state layer's.
    #[test]
    fn a_round_harms_by_the_part_it_strikes() {
        let (world, props) = structure("Building");
        let bullet = m2_assets::name_hash("Bullet");
        for key in [StaticKey::Object(0), StaticKey::Entity(9)] {
            let harms = |at| Destruction::harms(&world, &props, (key, 0x51), bullet, at);
            assert!(!harms(ON_BODY), "{key:?}");
            assert!(harms(ON_LAMP), "{key:?}");
        }
    }

    /// Every kind of structure hit by every weapon class loses what its
    /// row of the damage table gives, on its body by its own row, on its
    /// lamp by the lamp's (and then nothing of the whole's), whether one
    /// of the island's or a state layer's. A tower takes nothing of any
    /// number of rifle rounds.
    #[test]
    fn each_kind_of_structure_loses_what_the_table_gives_each_weapon() {
        const HIT: f32 = 10.0;
        let takes = |row: &str| TAKES.iter().find(|r| r.0 == row).expect("a row").1;
        let near = |a: f32, b: f32| (a - b).abs() < 0.01;
        for (what, row) in STRUCTURES {
            for (w, weapon) in WEAPONS.into_iter().enumerate() {
                for key in [StaticKey::Object(0), StaticKey::Entity(9)] {
                    let kind = m2_assets::name_hash(weapon);
                    let cell = takes(row)[w];
                    let (mut world, mut props) = structure(row);
                    let mut d = Destruction::default();
                    let mut lost = |d: &mut Destruction, props: &mut Props, at| {
                        d.wear(&mut world, props, None, key, (HIT, kind, 0.0), at);
                        let (most, left) = d.health_of(&world, props, key).unwrap();
                        most - left
                    };
                    let on_body = lost(&mut d, &mut props, ON_BODY);
                    let said = format!("{weapon} on {what} ({row}, {key:?})");
                    assert!(near(on_body, HIT * cell * ALL), "{said}: {on_body}");
                    // Its lamp takes the lamp's, the whole no more.
                    let all = lost(&mut d, &mut props, ON_LAMP);
                    assert!(near(all, on_body), "{said}, its lamp: {all}");
                    let e = if key == StaticKey::Object(0) {
                        self::key(0)
                    } else {
                        9
                    };
                    let lamp = (50.0 - HIT * takes("PropFragile")[w]).max(0.0);
                    assert_eq!(d.nodes[&e].health(LAMP), lamp, "{said}, its lamp");

                    // As a blast over all of it: its own cell, once.
                    let mut d = Destruction::default();
                    let blast = Blast {
                        at: ON_BODY,
                        radius: 30.0,
                        damage: HIT,
                        least: HIT,
                        kind,
                        push: BlastPush::none(ON_BODY),
                    };
                    d.blast(&mut world, &mut props, None, blast);
                    let (most, left) = d.health_of(&world, &props, key).unwrap();
                    assert!(near(most - left, HIT * cell), "a blast of {said}: {left}");
                }
            }
        }
        // Whole clips at a tower: it stands, unhurt.
        let (mut world, mut props) = structure("Building");
        let mut d = Destruction::default();
        for key in [StaticKey::Object(0), StaticKey::Entity(9)] {
            for _ in 0..500 {
                let round = (60.0, m2_assets::name_hash("Bullet"), 0.0);
                assert!(!d.wear(&mut world, &mut props, None, key, round, ON_BODY));
            }
            assert_eq!(d.health_of(&world, &props, key), Some((1000.0, 1000.0)));
        }
    }

    /// The Allied and Chinese guard towers, as the 360's template records
    /// have them: `Building` with 50 health, the body 50 passing all on,
    /// two small parts `PropFragile` with 50 each, passing nothing on. No
    /// number of rifle rounds takes anything off the tower, two of 25 each
    /// break the small parts, and it still stands with both down.
    #[test]
    fn the_guard_towers_stand_rifle_rounds_that_break_their_small_parts() {
        let round = (25.0, m2_assets::name_hash("Bullet"), 0.0);
        for name in [
            "_aloutpost_bld_guardtowershort",
            "_aloutpost_bld_guardtowertall",
            "_chinaoutpost_bld_guardtowershort",
            "_chinaoutpost_bld_guardtowertall",
        ] {
            for (key, e) in [
                (StaticKey::Object(0), self::key(0)),
                (StaticKey::Entity(9), 9),
            ] {
                let (mut world, mut props) = structure_named(name, "Building", 50.0);
                let mut d = Destruction::default();
                let mut shoot = |d: &mut Destruction, rounds, at| {
                    for _ in 0..rounds {
                        let fell = d.wear(&mut world, &mut props, None, key, round, at);
                        assert!(!fell, "{name} {key:?}");
                    }
                    let health = d.health_of(&world, &props, key);
                    assert_eq!(health, Some((50.0, 50.0)), "{name} {key:?}");
                };
                shoot(&mut d, 100, ON_BODY);
                for (at, part) in [(ON_LAMP, LAMP), (ON_OTHER_LAMP, OTHER_LAMP)] {
                    shoot(&mut d, 1, at);
                    assert_eq!(d.nodes[&e].health(part), 25.0, "{name} {key:?}");
                    shoot(&mut d, 1, at);
                    assert_eq!(d.nodes[&e].health(part), 0.0, "{name} {key:?}");
                }
                shoot(&mut d, 100, ON_BODY);
                assert!(d.destroyed.is_empty() && d.brought_down.is_empty());
            }
        }
    }

    /// Damage with no key of its own, a key the table lacks, and anything
    /// that lands on what has no row: the table's first column and row,
    /// nothing.
    #[test]
    fn what_the_table_does_not_know_does_a_structure_nothing() {
        let key = StaticKey::Entity(9);
        let bomb = m2_assets::name_hash("BunkerBuster");
        for (row, kind) in [("Building", 0), ("Fence", 0xbad), ("NoSuchRow", bomb)] {
            let (mut world, mut props) = structure(row);
            let mut d = Destruction::default();
            for unrowed in [0.0, 1.0] {
                d.wear(
                    &mut world,
                    &mut props,
                    None,
                    key,
                    (90.0, kind, unrowed),
                    ON_BODY,
                );
            }
            let blast = Blast {
                at: ON_BODY,
                radius: 30.0,
                damage: 90.0,
                least: 90.0,
                kind,
                push: BlastPush::none(ON_BODY),
            };
            d.blast(&mut world, &mut props, None, blast);
            let health = d.health_of(&world, &props, key);
            assert_eq!(health, Some((1000.0, 1000.0)), "{row}, {kind:#x}");
        }
    }

    /// A lamp a centimetre proud of a wall, far out on the island: the
    /// place a round lands tells the lamp from the wall beside it, from
    /// whichever side it comes.
    #[test]
    fn a_round_wears_the_shape_it_struck_beside_another() {
        let at = Vec3::new(-2700.3, 41.7, 2911.9);
        let round = m2_assets::name_hash("Bullet");
        for turn in [0.0, 0.7, 2.3] {
            let turn = Quat::from_rotation_y(turn);
            for (x, y, lamp) in [
                (4.02, 15.02, true),
                (4.48, 15.25, true),
                (4.25, 15.48, true),
                (3.9, 15.2, false),
                (4.6, 15.2, false),
                (4.2, 14.9, false),
            ] {
                for from in [
                    Vec3::new(0.0, 0.0, -30.0),
                    Vec3::new(2.0, -15.0, -30.0),
                    Vec3::new(-9.0, 4.0, -30.0),
                ] {
                    let (world, props) = structure("Building");
                    let parts = props.model_parts(9).expect("its parts").clone();
                    let shape = parts.collision(&[false; 2]).expect("its shapes");
                    let mut world = world;
                    let key = StaticKey::Entity(9);
                    world.physics.add_static(key, &shape, at, turn);
                    world.physics.step(1.0 / 60.0);
                    let to = Vec3::new(x, y, 0.0);
                    let (from, way) = (at + turn * (to + from), turn * -from.normalize());
                    let (d, _, struck) = world.physics.cast_ray_keyed(from, way, 60.0).unwrap();
                    assert_eq!(struck, Some(key));
                    let place = Mat4::from_rotation_translation(turn, at).inverse();
                    let landed = place.transform_point3(from + way * d);
                    let mut table = NodeTable::new(&world.index.template_db.node_health[&0x51]);
                    let standing = Standing {
                        parts: &parts,
                        down: &|_| false,
                        cell: &|_| 1.0,
                    };
                    let worn = standing.struck(&mut table, landed, 5.0, round).unwrap();
                    let node = if lamp { LAMP } else { BODY };
                    assert_eq!(worn.nodes[0].0, node, "at {x}, {y}: {landed}");
                }
            }
        }
    }

    /// A barrel with a row, set alight: its burning is its own, whatever
    /// the table gives a hit with no key.
    #[test]
    fn a_barrel_with_a_row_burns_down_all_the_same() {
        const BARREL: u32 = 0xba;
        let key = StaticKey::Entity(1);
        let mut index = m2_engine::WorldIndex::default();
        let db = &mut index.template_db;
        let durability = m2_engine::durability::Durability {
            health: 50.0,
            invincible: false,
            collapse: None,
            burn: Some(m2_engine::durability::BurnDown {
                below: 49.0,
                damage: 10.0,
                every: 1.0,
            }),
        };
        db.durability.insert(BARREL, durability);
        db.modifiers
            .insert(BARREL, m2_assets::name_hash("PropFragile"));
        db.damage = Some(takes_table());
        db.leavings.spawns.insert(BARREL, vec![10]);
        let explosion = m2_engine::durability::Explosion {
            radius: 6.0,
            damage: 300.0,
            least: 0.0,
            force: 500.0,
            kind: 0,
        };
        db.explosions.insert(10, explosion);
        let mut world = World::by_hand(index).expect("a world");
        let mut props = Props::default();
        let parts = m2_engine::ModelParts::by_hand(&[], &[], Vec::new());
        props.show_parts_for_test(1, Vec3::ZERO, BARREL, parts, Default::default());
        let mut d = Destruction::default();
        let round = (20.0, m2_assets::name_hash("Bullet"), 0.0);
        assert!(!d.wear(&mut world, &mut props, None, key, round, Vec3::ZERO));
        for left in [20.0, 10.0] {
            d.burn(&mut world, &mut props, None, 1.0);
            assert_eq!(d.health_of(&world, &props, key), Some((50.0, left)));
        }
        d.burn(&mut world, &mut props, None, 1.0);
        assert_eq!(d.set_off.len(), 1, "burnt down");
    }

    #[test]
    fn shells_on_one_slab_of_the_hotel_bring_it_all_down() {
        let (mut world, mut props, mut d, mut combat) = hotel();
        // On the right slab, 5 m along from the middle.
        let at = Vec3::new(105.0, 10.0, 0.0);
        let mut shell = |d: &mut Destruction, props: &mut Props| {
            d.wear(&mut world, props, None, HOTEL, (100.0, SHELL, 0.0), at)
        };
        for _ in 0..2 {
            assert!(!shell(&mut d, &mut props));
            assert!(d.take_state_changes().is_empty());
        }
        // The third takes the last of its 100: it falls, alone.
        assert!(!shell(&mut d, &mut props));
        assert_eq!(d.take_state_changes(), [(9, SLAB[1], route::COLLAPSE)]);
        let tick = |d: &mut Destruction, props: &mut Props, world: &mut World, c: &mut Combat| {
            d.update(world, props, c, None);
            props.advance(0.1);
        };
        for _ in 0..7 {
            tick(&mut d, &mut props, &mut world, &mut combat);
        }
        assert_eq!(d.nodes[&9].health(SLAB[0]), 100.0);
        assert!(d.brought_down.is_empty());
        // Its later state brings the other down; the two and the shells'
        // share (1.02 of 120 and of 100) leave the whole 26.
        d.take_state_changes();
        let wrote = crate::spans::WRITES.get();
        for _ in 0..10 {
            tick(&mut d, &mut props, &mut world, &mut combat);
        }
        let changes = d.take_state_changes();
        // Each change logged in one write, with the falling part's sending
        // and what the other takes of it (#1759).
        assert_eq!(crate::spans::WRITES.get() - wrote, changes.len() + 2);
        assert!(
            changes.contains(&(9, SLAB[0], route::COLLAPSE)),
            "{changes:?}"
        );
        let (_, left) = d.health_of(&world, &props, HOTEL).unwrap();
        assert!((left - 25.6).abs() < 0.1, "{left}");
        assert_eq!(d.nodes[&9].health(SIGN), 50.0);
        // The sign, the last with health, goes: the whole dies.
        let sign = Vec3::new(95.0, 5.0, -1.0);
        assert!(d.wear(
            &mut world,
            &mut props,
            None,
            HOTEL,
            (100.0, SHELL, 0.0),
            sign
        ));
        assert!(d.brought_down.contains(&9));
    }

    const FIRE: &str = "test_fire";

    /// What `state` of part `part` starts: a fire.
    fn lights(part: u32, state: u32) -> m2_engine::StateFx {
        m2_engine::StateFx {
            part,
            state,
            effect: m2_assets::name_hash(FIRE),
            at: Some(Vec3::ZERO),
        }
    }

    /// Makes `FIRE` one that burns.
    fn with_fire(db: &mut m2_engine::Templates) {
        let ignitor = m2_engine::fire::Ignitor {
            radius: 2.0,
            least: 10.0,
            most: 50.0,
        };
        let fire = m2_engine::fire::FireTemplate {
            ignitor,
            life: None,
        };
        db.names.insert(0xf1e, FIRE.into());
        db.fires.insert(0xf1e, fire);
    }

    /// The fires lit in all, of the effects asked since: whether each is
    /// another's strike's.
    fn lit(world: &World, combat: &mut Combat) -> Vec<bool> {
        let asked = std::mem::take(&mut combat.game_fx);
        combat.start_fires(&asked, &world.index.template_db);
        combat.fires_of_others()
    }

    /// A barrel (entity 1) a strike sets alight keeps whose strike it was
    /// while it burns down: neither the fire its burning lights nor its
    /// blast at the end is hers if the strike was another's. The last hurt
    /// has the word.
    #[test]
    fn a_barrel_burning_down_keeps_whose_strike_lit_it() {
        const BARREL: u32 = 0xba;
        let key = StaticKey::Entity(1);
        // Whose the strike is, whether she then hits it herself, and
        // whether its blast is hers.
        for (others, then_hers, blast_hers) in [
            (true, false, false),
            (false, false, true),
            (true, true, true),
        ] {
            let mut index = m2_engine::WorldIndex::default();
            let db = &mut index.template_db;
            with_fire(db);
            let durability = m2_engine::durability::Durability {
                health: 50.0,
                invincible: false,
                collapse: None,
                burn: Some(m2_engine::durability::BurnDown {
                    below: 49.0,
                    damage: 10.0,
                    every: 1.0,
                }),
            };
            db.durability.insert(BARREL, durability);
            db.leavings.spawns.insert(BARREL, vec![10]);
            let explosion = m2_engine::durability::Explosion {
                radius: 6.0,
                damage: 300.0,
                least: 0.0,
                force: 500.0,
                kind: 0,
            };
            db.explosions.insert(10, explosion);
            let mut world = World::by_hand(index).expect("a world");
            let mut props = Props::default();
            let parts = m2_engine::ModelParts::by_hand(&[], &[], Vec::new());
            props.show_parts_for_test(1, Vec3::ZERO, BARREL, parts, Default::default());
            props.state_fx_for_test(1, vec![lights(0, m2_engine::StateFx::DAMAGE)]);
            let (mut d, mut combat) = (Destruction::default(), Combat::default());
            d.others_strike = others;
            let hit = (20.0, 0, 1.0);
            let wrote = crate::spans::WRITES.get();
            assert!(!d.wear(&mut world, &mut props, None, key, hit, Vec3::ZERO));
            // That it caught alight, in one write (#1759).
            assert_eq!(crate::spans::WRITES.get() - wrote, 1);
            d.others_strike = false;
            d.update(&mut world, &mut props, &mut combat, None);
            assert_eq!(lit(&world, &mut combat), [others], "its burning's fire");
            if then_hers {
                let hit = (1.0, 0, 1.0);
                assert!(!d.wear(&mut world, &mut props, None, key, hit, Vec3::ZERO));
            }
            let wrote = crate::spans::WRITES.get();
            for _ in 0..3 {
                assert!(d.set_off.is_empty(), "it burns on");
                d.burn(&mut world, &mut props, None, 1.0);
            }
            assert_eq!(d.set_off.len(), 1, "burnt down");
            // That it broke and that it blows up, a write each.
            assert_eq!(crate::spans::WRITES.get() - wrote, 2);
            assert_eq!(d.set_off[0].3, blast_hers, "{others} {then_hers}");
            assert_eq!(d.brought_down_by_others.contains(&1), !blast_hers);
            assert!(!d.others_strike, "only while it ticks");
            // Shown again it stands as new.
            d.burn(&mut world, &mut props, None, 1.0);
            assert!(!d.struck_by_others(1));
        }
    }

    /// The hotel's slab struck down by another's shells: the fire its
    /// fall lights, the one its later state lights, and those of the slab
    /// it takes with it are none of hers; by her shells, all are.
    #[test]
    fn a_buildings_parts_changing_keep_whose_strike_it_was() {
        const SENDS: u32 = 0x3cc4_e770;
        for others in [true, false] {
            let (mut world, mut props, mut d, mut combat) = hotel();
            let fires = vec![
                lights(SLAB[1], route::COLLAPSE),
                lights(SLAB[1], SENDS),
                lights(SLAB[0], route::COLLAPSE),
            ];
            props.state_fx_for_test(9, fires);
            let at = Vec3::new(105.0, 10.0, 0.0);
            d.others_strike = others;
            for _ in 0..3 {
                d.wear(&mut world, &mut props, None, HOTEL, (100.0, SHELL, 0.0), at);
            }
            d.others_strike = false;
            let mut seen = Vec::new();
            for _ in 0..25 {
                d.update(&mut world, &mut props, &mut combat, None);
                let now = lit(&world, &mut combat);
                if seen.len() < now.len() {
                    seen = now;
                }
                props.advance(0.1);
            }
            assert_eq!(seen, [others; 3]);
            assert!(!d.others_strike);
        }
    }

    /// A contract's target is another's to have brought down when their
    /// strike wore it through, or when no blast that caught it was hers.
    #[test]
    fn a_target_another_brought_down_is_not_her_deed() {
        for (worn_by_others, wrecked, hers, others) in [
            (true, true, false, true),
            (true, true, true, true),
            (false, false, false, true),
            (false, false, true, false),
            (false, true, false, false),
        ] {
            let mut d = Destruction::default();
            if worn_by_others {
                d.brought_down_by_others.insert(7);
            }
            assert_eq!(d.felled_by_others(7, wrecked, hers), others);
            assert_eq!(d.struck_by_others(7), others, "its wreck's fires");
        }
    }

    /// One of the island's buildings another's strike brings down: whom it
    /// comes down on and the fire its collapse lights are none of hers.
    #[test]
    fn a_falling_building_keeps_whose_strike_it_was() {
        const HOUSE: u32 = 0x40;
        for others in [true, false] {
            let mut index = m2_engine::WorldIndex::default();
            let db = &mut index.template_db;
            with_fire(db);
            let durability = m2_engine::durability::Durability {
                health: 50.0,
                invincible: false,
                collapse: Some(m2_engine::durability::Collapse {
                    kind: 0,
                    sink_accel: 1.0,
                    sink_most_speed: -1.0,
                    lean: (0.0, 0.0),
                }),
                burn: None,
            };
            db.durability.insert(HOUSE, durability);
            index.objects.push(m2_engine::world::ObjectPlacement {
                entity: 0x900,
                model: 1,
                position: Vec3::ZERO,
                rotation: Quat::IDENTITY,
                named: false,
                fade: None,
                template: HOUSE,
            });
            // Another of the island's, that falls with it.
            index.objects.push(m2_engine::world::ObjectPlacement {
                entity: 0x901,
                model: 2,
                position: Vec3::X * 50.0,
                rotation: Quat::IDENTITY,
                named: false,
                fade: None,
                template: 0,
            });
            index.falls_with.insert(0x900, vec![2, 0x901]);
            let mut world = World::by_hand(index).expect("a world");
            let (mut props, mut d) = (Props::default(), Destruction::default());
            let mut combat = Combat::default();
            let nowhere = std::env::temp_dir().join("m2-alpha-no-install");
            let install = Install {
                root: nowhere.clone(),
                data: nowhere,
            };
            let cause = Cause::Blast(BlastPush::none(Vec3::ZERO));
            d.others_strike = others;
            d.bring_down(&mut world, &mut props, Some(&install), 0, cause, false);
            d.others_strike = false;
            // No game files, so its model with a wreck is put up by hand.
            props.show_breaking_for_test(key(0), Vec3::ZERO, HOUSE);
            props.state_fx_for_test(key(0), vec![lights(0, m2_engine::StateFx::COLLAPSE)]);
            d.falling.push((0, cause, false));
            // And what falls with it (`DestructionLink`).
            props.show_loose_for_test(&mut world.physics, 2, Vec3::X * 5.0);
            let wrote = crate::spans::WRITES.get();
            d.update(&mut world, &mut props, &mut combat, Some(&install));
            // The two that fall with it, its breaking apart and its
            // collapse: a write each (#1759).
            assert_eq!(crate::spans::WRITES.get() - wrote, 4);
            assert!(d.destroyed.contains(&1), "the other falls");
            assert!(props.broke_apart(key(0)) && d.falling.is_empty());
            assert_eq!(lit(&world, &mut combat), [others]);
            assert_eq!(combat.collapses_of_others(), [others]);
            assert!(props.knocked_loose(2).is_some(), "it falls too");
            assert_eq!(d.struck_by_others(2), others);
        }
    }

    /// What falls with a prop another's strike brought down
    /// (`DestructionLink`) is that strike's doing too.
    #[test]
    fn what_falls_with_it_keeps_whose_strike_it_was() {
        for others in [true, false] {
            let mut index = m2_engine::WorldIndex::default();
            index.falls_with.insert(1, vec![2]);
            let db = &mut index.template_db;
            let durability = m2_engine::durability::Durability {
                health: 50.0,
                invincible: false,
                collapse: None,
                burn: None,
            };
            db.durability.insert(0xba, durability);
            let mut world = World::by_hand(index).expect("a world");
            let mut props = Props::default();
            let parts = m2_engine::ModelParts::by_hand(&[], &[], Vec::new());
            props.show_parts_for_test(1, Vec3::ZERO, 0xba, parts, Default::default());
            props.show_loose_for_test(&mut world.physics, 2, Vec3::X * 5.0);
            let (mut d, mut combat) = (Destruction::default(), Combat::default());
            d.others_strike = others;
            let key = StaticKey::Entity(1);
            assert!(d.wear(
                &mut world,
                &mut props,
                None,
                key,
                (60.0, 0, 1.0),
                Vec3::ZERO
            ));
            d.others_strike = false;
            d.update(&mut world, &mut props, &mut combat, None);
            assert!(props.knocked_loose(2).is_some(), "it falls");
            assert_eq!(d.struck_by_others(2), others);
            assert_eq!(d.brought_down_by_others.contains(&2), others);
        }
    }

    /// The change of a part gone off as an object of its own is that
    /// object's: logged in one write (#1759), not told to the scripts.
    #[test]
    fn a_part_gone_offs_change_is_said_in_one_write() {
        let (mut world, mut props, mut d, mut combat) = hotel();
        let change = m2_engine::part_runner::Change {
            machine: SLAB[0],
            state: 0x5e4d,
            sent_off: true,
        };
        props.change_part_for_test(9, change);
        let wrote = crate::spans::WRITES.get();
        d.update(&mut world, &mut props, &mut combat, None);
        assert_eq!(crate::spans::WRITES.get() - wrote, 1);
        assert_eq!(d.take_state_changes(), []);
    }

    fn show_again(world: &mut World, props: &mut Props) {
        let db = &world.index.template_db;
        props.reload_for_test(&mut world.physics, db, 9);
    }

    /// The contract's layer taken out and put back in one go
    /// (`Pg.ReloadLayer`): the hotel stands whole again, and the same
    /// quarter takes as many shells as the first time.
    #[test]
    fn the_hotel_shown_again_takes_its_shells_from_the_start() {
        let (mut world, mut props, mut d, mut combat) = hotel();
        let at = Vec3::new(105.0, 10.0, 0.0);
        let hit = (100.0, SHELL, 0.0);
        let falls = |world: &mut World, props: &mut Props, d: &mut Destruction| {
            for _ in 0..2 {
                assert!(!d.wear(world, props, None, HOTEL, hit, at));
                assert_eq!(d.take_state_changes(), []);
            }
            assert!(!d.wear(world, props, None, HOTEL, hit, at));
            assert_eq!(d.take_state_changes(), [(9, SLAB[1], route::COLLAPSE)]);
            let (_, left) = d.health_of(world, props, HOTEL).unwrap();
            assert!((left - 127.6).abs() < 0.1, "{left}");
        };
        falls(&mut world, &mut props, &mut d);
        // Its later state is due to bring the other slab down, but the
        // layer goes first.
        d.update(&mut world, &mut props, &mut combat, None);
        props.advance(0.1);
        show_again(&mut world, &mut props);
        assert_eq!(d.health_of(&world, &props, HOTEL), Some((250.0, 250.0)));
        falls(&mut world, &mut props, &mut d);
        assert_eq!(d.nodes[&9].health(SLAB[0]), 100.0);
    }

    /// A slab fallen before the layer went brings nothing of the hotel
    /// shown again down: neither its later state nor damage it had sent.
    #[test]
    fn a_slab_fallen_before_the_reload_hurts_no_new_one() {
        // The layer goes before the damage is sent, and after.
        for before in [0.1, 2.0] {
            let (mut world, mut props, mut d, mut combat) = hotel();
            let at = Vec3::new(105.0, 10.0, 0.0);
            let hit = (100.0, SHELL, 0.0);
            for _ in 0..3 {
                d.wear(&mut world, &mut props, None, HOTEL, hit, at);
            }
            d.take_state_changes();
            props.advance(before);
            show_again(&mut world, &mut props);
            // One hit: a building worn by part again.
            d.wear(&mut world, &mut props, None, HOTEL, hit, at);
            for _ in 0..20 {
                d.update(&mut world, &mut props, &mut combat, None);
                props.advance(0.1);
            }
            assert_eq!(d.take_state_changes(), [], "{before}");
            assert!(!props.part_down(9, 1), "{before}");
            let left = SLAB.map(|n| d.nodes[&9].health(n));
            assert_eq!(left, [100.0, 60.0], "{before}");
        }
    }

    #[test]
    fn the_hotels_death_takes_its_standing_parts() {
        let (mut world, mut props, mut d, _) = hotel();
        let at = Vec3::new(105.0, 10.0, 0.0);
        let hit = (100.0, SHELL, 0.0);
        for _ in 0..3 {
            d.wear(&mut world, &mut props, None, HOTEL, hit, at);
        }
        d.take_state_changes();
        // The last of the whole's health goes with a hit on the other.
        d.worn.insert(HOTEL, 240.0);
        let left = Vec3::new(98.0, 15.0, 0.0);
        let wrote = crate::spans::WRITES.get();
        assert!(d.wear(&mut world, &mut props, None, HOTEL, hit, left));
        let fell = [SLAB[0], SIGN].map(|n| (9, n, route::COLLAPSE));
        assert_eq!(d.take_state_changes(), fell);
        // The hit part's line, the hotel's own and one for each change, in one
        // write each (#1759: a strike breaks many).
        assert_eq!(crate::spans::WRITES.get() - wrote, 2 + fell.len());
    }

    #[test]
    fn a_shells_blast_at_the_hotel_breaks_its_sign_alone() {
        let (mut world, mut props, mut d, _) = hotel();
        let at = Vec3::new(95.0, 5.0, -2.0);
        let blast = Blast {
            at,
            radius: 5.0,
            damage: 200.0,
            least: 0.0,
            kind: route::EXPLOSION,
            push: BlastPush::none(at),
        };
        let wrote = crate::spans::WRITES.get();
        d.blast(&mut world, &mut props, None, blast);
        assert_eq!(d.take_state_changes(), [(9, SIGN, route::COLLAPSE)]);
        // What the part took and where it goes: a write each (#1759).
        assert_eq!(crate::spans::WRITES.get() - wrote, 2);
        assert_eq!(d.health_of(&world, &props, HOTEL), Some((250.0, 250.0)));
    }

    /// A jeep: 4.4 m long along z, 2 m wide, 1.6 m high, standing at
    /// `at` facing +z.
    fn jeep(at: Vec3) -> Crasher {
        Crasher {
            place: Mat4::from_translation(at),
            bounds: (Vec3::new(-1.0, 0.0, -2.2), Vec3::new(1.0, 1.6, 2.2)),
            velocity: Vec3::new(0.0, 0.0, 8.0),
            mass: 1000.0,
            sound: 0,
        }
    }

    #[test]
    fn a_tree_with_collision_goes_over_only_when_its_trunk_is_met() {
        // A jeep 2 m from a trunk, inside the tree's 8 m canopy box: the
        // canopy's box meets it, the trunk's collision doesn't.
        let tree = (Vec3::new(-4.0, 0.0, -4.0), Vec3::new(4.0, 10.0, 4.0));
        let at = Mat4::from_translation(Vec3::new(3.0, 0.0, 0.0));
        let canopy = || jeep(Vec3::ZERO).meets(at, tree);
        assert!(canopy());
        assert!(!met(false, Some(false), canopy));
        assert!(met(false, Some(true), canopy));
        assert!(met(true, Some(false), canopy));
        // A bush with no collision: its drawn box decides.
        assert!(met(false, None, canopy));
        assert!(!met(false, None, || false));
    }

    #[test]
    fn a_vehicle_meets_only_what_it_overlaps_in_height() {
        // A bush a metre across and high, just ahead of the jeep's nose.
        let bush = (Vec3::new(-0.5, 0.0, -0.5), Vec3::new(0.5, 1.0, 0.5));
        let ahead = Mat4::from_translation(Vec3::new(0.0, 0.0, 2.5));
        assert!(jeep(Vec3::ZERO).meets(ahead, bush));
        // Off to its side, out of reach.
        let aside = Mat4::from_translation(Vec3::new(3.0, 0.0, 0.0));
        assert!(!jeep(Vec3::ZERO).meets(aside, bush));
        // The jeep on a bridge 5 m over it, or flown over it: nothing.
        assert!(!jeep(Vec3::Y * 5.0).meets(ahead, bush));
        // A sign hung 5 m over the road: driven under.
        let sign = Mat4::from_translation(Vec3::new(0.0, 5.0, 2.5));
        assert!(!jeep(Vec3::ZERO).meets(sign, bush));
    }

    #[test]
    fn a_vehicle_meets_what_its_box_overlaps_not_what_is_near() {
        // A fence 20 m long along x, 2 m high, 0.2 m thick.
        let fence = (Vec3::new(-10.0, 0.0, -0.1), Vec3::new(10.0, 2.0, 0.1));
        let at = Mat4::IDENTITY;
        // The jeep driving along it, facing +x, its side 3 m and then
        // 4 m off: it passes the fence by.
        let along = |z: f32| Crasher {
            place: Mat4::from_rotation_translation(
                Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
                Vec3::new(0.0, 0.0, z),
            ),
            ..jeep(Vec3::ZERO)
        };
        assert!(!along(4.0).meets(at, fence));
        assert!(!along(5.0).meets(at, fence));
        // A 4 m panel a metre beside it: passed by too.
        let panel = (Vec3::new(-2.0, 0.0, -0.1), Vec3::new(2.0, 2.0, 0.1));
        assert!(!along(2.0).meets(at, panel));
        // Scraping it: met.
        assert!(along(1.05).meets(at, fence));
        // A hedge 20 m long, its end run into by the jeep's nose: met,
        // though its middle is 9 m off.
        let hedge = (Vec3::new(-10.0, 0.0, -0.5), Vec3::new(10.0, 1.5, 0.5));
        assert!(jeep(Vec3::new(9.5, 0.0, -2.5)).meets(at, hedge));
        // Turned across the jeep's way at 45 degrees, its end in front of
        // the nose: met; the jeep 2.5 m further along it, past its end:
        // not.
        let turned = Mat4::from_rotation_y(std::f32::consts::FRAC_PI_4);
        let end = turned.transform_point3(Vec3::X * 9.5);
        assert!(jeep(end - Vec3::Z * 2.5).meets(turned, hedge));
        let past = turned.transform_point3(Vec3::X * 12.0);
        assert!(!jeep(past - Vec3::Z * 2.5).meets(turned, hedge));
    }

    #[test]
    fn what_a_vehicle_does_follows_the_template() {
        let car = jeep(Vec3::ZERO);
        let key = StaticKey::Object(7);
        let crash = |how, takes| Some(Crash { how, takes });
        // A fence breaks under a vehicle as heavy as it takes, loose or
        // not; a lighter one leaves it standing.
        let fence = crash(CrashHow::Breaks, 950.0);
        assert_eq!(car.does(key, fence, false, 8.0), Some(Crashed::Down(key)));
        assert_eq!(car.does(key, fence, true, 8.0), Some(Crashed::Down(key)));
        let light = Crasher { mass: 900.0, ..car };
        assert_eq!(light.does(key, fence, false, 30.0), None);
        // Nudged, it holds: 20,000 J is 6.3 m/s at a jeep's 1,000 kg,
        // 1.1 m/s at a tank's 32,000 (0x821622E0).
        assert_eq!(car.does(key, fence, false, 6.3), None);
        assert_eq!(car.does(key, fence, false, 6.4), Some(Crashed::Down(key)));
        let tank = Crasher {
            mass: 32_000.0,
            ..car
        };
        assert_eq!(tank.does(key, fence, false, 1.1), None);
        assert_eq!(tank.does(key, fence, false, 1.2), Some(Crashed::Down(key)));
        // A lamppost that comes loose is knocked loose, else it goes over.
        let lamp = crash(CrashHow::KnockedOver, 0.0);
        assert_eq!(car.does(key, lamp, true, 8.0), Some(Crashed::Loose(key)));
        assert_eq!(car.does(key, lamp, false, 8.0), Some(Crashed::Down(key)));
        // A crate (no such property) is shoved; a rock stands.
        assert_eq!(car.does(key, None, true, 8.0), Some(Crashed::Loose(key)));
        assert_eq!(car.does(key, None, false, 8.0), None);
    }

    /// A terrace as `_pmcoutpost_planter01` is built: a base 20 m long and
    /// 1 m high with no record, and on its front edge three planters, each
    /// its own part breaking under 950 kg.
    fn terrace() -> (m2_engine::ModelParts, Vec<(u32, Crash)>) {
        let slab = |part, lo: Vec3, hi: Vec3| -> m2_engine::model::PartMesh {
            // Its front face (toward -z).
            let v = vec![
                lo,
                Vec3::new(hi.x, lo.y, lo.z),
                Vec3::new(hi.x, hi.y, lo.z),
                Vec3::new(lo.x, hi.y, lo.z),
            ];
            (part, v, vec![[0, 1, 2], [0, 2, 3]], true)
        };
        let planter = |k: usize| {
            let x = -8.0 + 8.0 * k as f32;
            (Vec3::new(x - 1.0, 1.0, 0.0), Vec3::new(x + 1.0, 2.0, 1.0))
        };
        let meshes = std::iter::once(slab(
            None,
            Vec3::new(-10.0, 0.0, 0.0),
            Vec3::new(10.0, 1.0, 1.0),
        ))
        .chain((0..3).map(|k| slab(Some(k), planter(k).0, planter(k).1)))
        .collect();
        let parts = m2_engine::ModelParts::by_hand(
            &[0x101, 0x102, 0x103],
            &[planter(0), planter(1), planter(2)],
            meshes,
        );
        let takes = Crash {
            how: CrashHow::Breaks,
            takes: 950.0,
        };
        (parts, (1..=3).map(|n| (0x100 + n, takes)).collect())
    }

    // #1542: a car resting against the terrace's base broke the nearest
    // planter each step until all 18 were gone, up to 20 m off.
    #[test]
    fn only_the_part_a_vehicle_runs_into_breaks() {
        let (parts, named) = terrace();
        // The terrace 100 m out, turned about: places come in world space.
        let at = Mat4::from_rotation_translation(
            Quat::from_rotation_y(1.0),
            Vec3::new(100.0, 5.0, -40.0),
        );
        let car = Crasher {
            place: at * Mat4::from_translation(Vec3::new(0.0, 0.0, -2.2)),
            ..jeep(Vec3::ZERO)
        };
        let touch = |p: Vec3, closing: f32| Touch {
            key: StaticKey::Entity(1),
            at: Some(at.transform_point3(p)),
            closing,
        };
        let hit = |down: &[usize], t: &[Touch]| {
            parts_hit(&car, at, &parts, &named, |k| down.contains(&k), t)
        };
        // Its base, however hard, right under a planter: nothing.
        assert_eq!(
            hit(&[], &[touch(Vec3::new(0.0, 0.5, 0.0), 30.0)]),
            Some(vec![])
        );
        // The middle planter: it alone, if hit hard enough.
        let middle = Vec3::new(0.3, 1.5, 0.0);
        assert_eq!(hit(&[], &[touch(middle, 8.0)]), Some(vec![1]));
        assert_eq!(hit(&[], &[touch(middle, 6.0)]), Some(vec![]));
        // Two at once; one down already isn't hit again.
        let last = Vec3::new(8.0, 1.5, 0.0);
        let both = [touch(middle, 8.0), touch(last, 8.0)];
        assert_eq!(hit(&[], &both), Some(vec![1, 2]));
        assert_eq!(hit(&[2], &[touch(last, 8.0)]), Some(vec![]));
        // No record names a part of it: left to the whole-prop rule.
        assert_eq!(
            parts_hit(&car, at, &parts, &[(0x999, named[0].1)], |_| false, &both),
            None
        );
    }

    /// A planter whose shape is on a node of its own, but carried by the
    /// middle one's body: a round strikes it, a vehicle there breaks the
    /// one the body is of (0x821622E0), by touch and by box.
    #[test]
    fn a_vehicle_breaks_the_part_whose_body_it_runs_into() {
        let (parts, named) = terrace();
        let parts = parts.carried_by(vec![None, Some(0), Some(1), Some(1)]);
        let last = Vec3::new(8.0, 1.5, 0.0);
        assert_eq!(parts.part_at(last, |_| false), Some(Some(2)));
        let touch = |at| Touch {
            key: StaticKey::Entity(1),
            at,
            closing: 8.0,
        };
        let hit = |x: f32, at| {
            let car = Crasher {
                place: Mat4::from_translation(Vec3::new(x, 0.0, -2.2)),
                ..jeep(Vec3::Z * 8.0)
            };
            let mine = &named[..2];
            let up = |_| false;
            parts_hit(&car, Mat4::IDENTITY, &parts, mine, up, &[touch(at)])
        };
        assert_eq!(hit(8.0, Some(last)), Some(vec![1]));
        assert_eq!(hit(8.0, None), Some(vec![1]));
        assert_eq!(hit(-30.0, None), Some(vec![]));
    }

    #[test]
    fn a_placed_mine_goes_under_any_vehicle_that_meets_it() {
        // `Mine (Vehicle)`'s record: flattened, taking 0 kg.
        let mine = Some(Crash {
            how: CrashHow::Flattened,
            takes: 0.0,
        });
        let key = StaticKey::Entity(0x40);
        let bike = Crasher {
            mass: 150.0,
            ..jeep(Vec3::ZERO)
        };
        assert_eq!(bike.does(key, mine, true, 8.0), Some(Crashed::Down(key)));
        assert_eq!(bike.does(key, mine, false, 8.0), Some(Crashed::Down(key)));
        // A 40 cm mine, 10 cm high: under the nose it is met; 1.5 m to
        // the jeep's side, or under a helicopter 10 m up, it is not.
        let disc = (Vec3::new(-0.2, 0.0, -0.2), Vec3::new(0.2, 0.1, 0.2));
        let under = Mat4::from_translation(Vec3::new(0.0, 0.0, 2.0));
        assert!(jeep(Vec3::ZERO).meets(under, disc));
        let aside = Mat4::from_translation(Vec3::new(1.5, 0.0, 0.0));
        assert!(!jeep(Vec3::ZERO).meets(aside, disc));
        assert!(!jeep(Vec3::Y * 10.0).meets(under, disc));
    }

    #[test]
    fn a_ram_into_something_fixed_is_the_360s_crash() {
        use m2_engine::durability::{crash_base, crash_size};
        // A jeep at 10 m/s, a tank at 8, against a fixed body (15 t).
        let jeep = crash_base(crash_size(1000.0, 0.0, 10.0));
        let tank = crash_base(crash_size(32_000.0, 0.0, 8.0));
        assert!((jeep - 1.541).abs() < 1e-3, "{jeep}");
        assert!((tank - 2.411).abs() < 1e-3, "{tank}");
        // Twice the speed, twice the crash; nothing at a crawl.
        let fast = crash_base(crash_size(32_000.0, 0.0, 16.0));
        assert!((fast - 2.0 * tank).abs() < 1e-3);
        assert_eq!(crash_base(crash_size(1000.0, 0.0, 0.3)), 0.0);
    }

    #[test]
    fn what_a_blast_breaks_with_no_wreck_flies_away_and_up() {
        let push = BlastPush {
            at: Vec3::ZERO,
            radius: 5.0,
            force: 500.0,
        };
        let cause = Cause::Blast(push);
        let (velocity, spin) = cause.flings(Vec3::new(3.0, 0.5, 0.0), 50.0);
        // 3.04 m off of 5: 0.39 of its push; out as much as up.
        let d = Vec3::new(3.0, 0.5, 0.0).length();
        let each = 7.5 * 500.0 * (1.0 - d / 5.0) * 0.004;
        assert!((velocity.x - each).abs() < 1e-3 && (velocity.y - each).abs() < 1e-3);
        assert!(
            velocity.z.abs() < 1e-5 && spin == Vec3::ZERO,
            "a point has no height"
        );
        // Right on top of it: straight up.
        let (velocity, _) = Cause::Blast(BlastPush {
            at: Vec3::ONE,
            ..push
        })
        .flings(Vec3::ONE, 1.0);
        assert!(velocity.x == 0.0 && velocity.z == 0.0 && velocity.y > 0.0);
        // A round's hit pushes nothing.
        let (velocity, _) = Cause::Blast(BlastPush::none(Vec3::ZERO)).flings(Vec3::X, 1.0);
        assert_eq!(velocity, Vec3::ZERO);
    }

    #[test]
    fn what_leaves_a_blast_on_dying_blows_up() {
        let mut db = m2_engine::Templates::default();
        // A barrel that leaves an explosion; a crate that leaves a pickup.
        db.leavings.spawns.insert(1, vec![10]);
        db.leavings.spawns.insert(2, vec![20]);
        db.explosions.insert(
            10,
            m2_engine::durability::Explosion {
                radius: 6.0,
                damage: 300.0,
                least: 0.0,
                force: 500.0,
                kind: 0,
            },
        );
        assert!(explodes(&db, 1));
        assert!(!explodes(&db, 2));
        assert!(!explodes(&db, 3));
    }
}
