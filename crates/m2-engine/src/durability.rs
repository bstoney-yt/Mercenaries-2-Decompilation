//! What the template database says about how much a placed object takes
//! before it is destroyed, and how a building comes down.
//!
//! Every placed object names its template through its `Transform`'s
//! parent (81,857 of 81,865 placed models, survey `destruct`, round D1).
//! A building's template carries `Health`, `NodeHealth` (per part),
//! `_BuildingPhysics` and `BuildingCollapseAnim`; its model's state
//! machine does the rest (pristine, collapse, debris, the lasting wreck).
//!
//! Field keys without a known name are used as they are; the comments say
//! what each holds, read off the values.

use std::collections::{HashMap, HashSet};

use m2_assets::{Layer, name_hash};
use m2_math::glam::{Quat, Vec3};

use crate::tuning::Table;

/// `Health`'s amount (name unknown): 100 on 1,006 templates, 300, 25, 50.
const AMOUNT: u32 = 0xd122_919d;
/// `BuildingCollapseAnim`'s fields: how fast it sinks (`SinkAccel`, m/s²,
/// 2.5 on 875 of 880), its fastest sinking (-1: no limit; name unknown),
/// and the least and most it leans as it goes (degrees, 8 and 10 on
/// most; names unknown, read as the gate's 8 to 10).
const SINK_MOST_SPEED: u32 = 0xbdd8_d049;
const LEAN_LEAST: u32 = 0xea7f_5612;
const LEAN_MOST: u32 = 0x23e3_5adc;

/// How much a template's objects take, and how they come down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Durability {
    /// Damage it takes before it is destroyed (`Health`).
    pub health: f32,
    /// Nothing destroys it (`Health`'s `Invincible`).
    pub invincible: bool,
    /// A building's collapse, if it has one.
    pub collapse: Option<Collapse>,
    /// How it burns down once worn low (`TickDamage`), if it does.
    pub burn: Option<BurnDown>,
}

/// How an object worn below a health burns itself down (`TickDamage`:
/// `DamageThresh`, `Damage`, `TickLength`). From the 360 code: damage
/// that carries its health from above `below` to under it starts a timer
/// (0x822889F8) that adds each frame's time and, each time it reaches
/// `every`, has it take `damage` and starts again less `every`
/// (0x8240ADF8), until it is destroyed. `below` is a whole number
/// (`DamageThresh` is read as one, 0x823F4300), and the burning is armed
/// only when both `damage` and `every` are above 0 (0x823FCB98). The fuel
/// tanks': below 465 of their 500, 50 every half second.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BurnDown {
    pub below: f32,
    pub damage: f32,
    pub every: f32,
}

impl BurnDown {
    /// Seconds it burns with `health` left until it is destroyed, with
    /// nothing else hurting it: a tick of `damage` each `every`, the first
    /// `every` after it caught.
    pub fn seconds_to_burn_out(&self, health: f32) -> f32 {
        (health / self.damage).ceil() * self.every
    }
}

/// What a blast does `d` metres from its heart: `damage` falling off with
/// the distance to none at `radius`, but never less than `least` (the 360
/// code's 0x82291640: `max(least, damage * clamp(1 - d / radius, 0, 1))`,
/// before the damage table's cell). What lies past `radius` it does not
/// reach.
pub fn blast_damage(damage: f32, least: f32, radius: f32, d: f32) -> f32 {
    if d > radius {
        return 0.0;
    }
    let falloff = (1.0 - d / radius.max(0.01)).clamp(0.0, 1.0);
    (damage * falloff).max(least)
}

/// How far a blast at `at` is from something standing at `position`,
/// turned by `rotation`, whose model's box is `lo` to `hi`: to the
/// nearest point of the box in its own frame, 0 inside it. From the 360
/// code: 0x82291640 turns the blast's place into the object's frame
/// (0x82856220) and measures to its model's box (0x82291578), whatever it
/// is, a person apart.
pub fn blast_distance(at: Vec3, position: Vec3, rotation: Quat, lo: Vec3, hi: Vec3) -> f32 {
    let local = rotation.inverse() * (at - position);
    local.distance(local.clamp(lo, hi))
}

/// How hard a blast pushes, by the size (m³) of what it pushes: up to
/// each size, of its push (the 360 code's table at 0x82DE88F0, read by
/// 0x8215CBC8): all of it up to 2 m³, half up to 60, 0.3 up to 200, a
/// tenth beyond.
const PUSH_BY_SIZE: [(f32, f32); 12] = [
    (0.02, 1.0),
    (0.05, 1.0),
    (0.5, 1.0),
    (1.5, 1.0),
    (2.0, 1.0),
    (5.0, 0.5),
    (10.0, 0.5),
    (25.0, 0.5),
    (40.0, 0.5),
    (60.0, 0.5),
    (200.0, 0.3),
    (f32::MAX, 0.1),
];

/// The least of its push a blast gives what it reaches, however far
/// (`MinForceFalloff`: 0.3 on every `Explosive` in the data, as the
/// schema's default, 0x823EF9F0).
pub const LEAST_PUSH: f32 = 0.3;

/// The level speed (m/s) a blast's push leaves a debris point at most
/// (0x820BAEEC in `PhysAttach_UpdateAll` 0x8215C840).
pub const POINT_LEVEL_CAP: f32 = 10.0;

/// How long (s) a blast pushes bodies that come within its reach after it
/// goes off (`Function_8215C110` sets +0x238 to 1.0; 0x8215C560 pushes
/// while its age is under it, each body once): what it breaks off flies
/// from it.
pub const PUSH_LIFE: f32 = 1.0;

/// A wrecked vehicle's launch, its speed along its random mostly-up way
/// (m/s, 0x820BAEEC; the 360 adds `rand x [0x8380EB38]`, 0 in every
/// Xenia read).
pub const DEATH_LAUNCH: f32 = 10.0;
/// The launch way's height before it is made a unit (its level part is
/// random, each axis in [-1, 1): 0x820B7B6C).
pub const DEATH_LAUNCH_UP: f32 = 4.0;
/// A wrecked vehicle's sideways kick, level and square to the launch
/// (m/s, 0x820C77A4; plus `rand x [0x8380EB3C]`, read 0).
pub const DEATH_KICK: f32 = 2.0;

/// The speed a vehicle's death adds to each of its bodies, as the 360's
/// one-step death action gives it (0x8215D978, made by PgHavokManager's
/// slot +0x18, 0x82155040, from the car death handler 0x82205BE0): along
/// `(rx, 4, rz)` made a unit, [`DEATH_LAUNCH`]; and along that way crossed
/// with up, made a unit (level, square to it), [`DEATH_KICK`]; both times
/// `scale` (1 for a car, 0.5 for its other kind). `rx` and `rz` are its
/// random level part, each in [-1, 1) (0x8215E160: `(u - 1.5) x 2`).
/// Each is a linear impulse of that times the body's mass, no turn
/// (0x8216DCC8), so a speed change of exactly this.
pub fn death_launch(rx: f32, rz: f32, scale: f32) -> Vec3 {
    let way = Vec3::new(rx, DEATH_LAUNCH_UP, rz).normalize();
    // cross(way, up) = (-way.z, 0, way.x) as 0x8215D978 lays it out with
    // up (0, 1, 0) (0x82B5E578): (up.y way.z, 0, -up.y way.x).
    let side = Vec3::new(way.z, 0.0, -way.x).normalize_or_zero();
    (way * DEATH_LAUNCH + side * DEATH_KICK) * scale
}

/// What a blast pushes broken pieces with: where it went off, its reach
/// (`Radius`, metres) and its push (`MaxForce`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlastPush {
    pub at: Vec3,
    pub radius: f32,
    pub force: f32,
}

impl BlastPush {
    /// No push at all, from `at`: what breaks with no blast (a round, a
    /// `DestructionLink` fall) comes down where it stood.
    pub fn none(at: Vec3) -> Self {
        Self {
            at,
            radius: 1.0,
            force: 0.0,
        }
    }

    /// The velocity (m/s) and spin (radians a second) it gives a broken
    /// piece whose world box is `lo` to `hi`, `fudge` its template's
    /// `ExplosionFudge` (1 without one). From the 360 code (0x8215CBC8):
    /// the push falls off with the distance from the blast to the box, as
    /// `max(1 - d / radius, LEAST_PUSH)`, and is [`PUSH_BY_SIZE`] of
    /// `force` for the box's size, times 0.004 and the fudge; it is given
    /// five times, at the bottom of the box, a quarter, half and three
    /// quarters up and at its top, 1, 1.25, 1.5, 1.75 and 2 times as hard,
    /// each away from the blast across the ground and as much up, and
    /// each times the piece's mass, so the piece goes as fast whatever it
    /// weighs: 7.5 times the push out and as much up, its top pushed
    /// hardest, tipping it away from the blast. The spin is that of a
    /// solid box (inferred: the 360 leaves it to its physics), about the
    /// level axis across the way it is pushed.
    /// The five impulses it gives a moving rigid body (a vehicle, a
    /// loose prop, debris) whose world box is `lo` to `hi`, each per kg of
    /// the body's mass, and where each lands. `fudge` is the body's
    /// `ExplosionFudge` (1 without one).
    ///
    /// From the 360 code (0x8215CBC8, read from its disassembly: VMX128
    /// the decompiler can't follow), for each body not fixed (mass not
    /// 0):
    /// - Falloff: `max(1 - d / radius, LEAST_PUSH)`, `d` from the blast to
    ///   the body (+0x228 radius, +0x230 least).
    /// - Size share: [`PUSH_BY_SIZE`] for its box's volume, times
    ///   `MaxForce` (+0x22C), the falloff, 0.004 (0x820F962C) and the fudge.
    /// - Five impulses, `i` from 0 to 4, each `(1 + 0.25 i)` times that
    ///   (0x820DABDC), times the body's mass (0x8262C120), along
    ///   `(away.x, 1, away.z)`. `away` is the level unit from the blast to
    ///   the body, or none if the blast is right under or over it.
    /// - Each lands at the body's place across the ground, and at
    ///   `0.5` (0x820D9EDC) of the box's height under it plus `0.25 i` of
    ///   the height: bottom to top, the top pushed hardest, so it tips
    ///   away (0x8216DD38, an impulse at a point).
    ///
    /// Inferred: the body's place is its box's middle.
    pub fn rigid_pushes(&self, lo: Vec3, hi: Vec3, fudge: f32) -> [(Vec3, Vec3); 5] {
        let centre = (lo + hi) * 0.5;
        let d = self.at.clamp(lo, hi).distance(self.at);
        let falloff = (1.0 - d / self.radius.max(0.01)).max(LEAST_PUSH);
        let extent = hi - lo;
        let size = extent.x * extent.y * extent.z;
        let by_size = PUSH_BY_SIZE
            .iter()
            .find(|&&(most, _)| size < most)
            .map_or(0.0, |&(_, k)| k);
        let push = self.force * by_size * falloff * 0.004 * fudge;
        let away = (centre - self.at).with_y(0.0).normalize_or_zero();
        let bottom = centre.y - 0.5 * extent.y;
        std::array::from_fn(|i| {
            let step = 0.25 * i as f32;
            let at = Vec3::new(centre.x, bottom + step * extent.y, centre.z);
            ((away + Vec3::Y) * (push * (1.0 + step)), at)
        })
    }

    /// A debris point at `at` moving at `velocity` (m/s), pushed: its new
    /// velocity.
    ///
    /// From the 360 code (`PhysAttach_UpdateAll` 0x8215C840, on every
    /// point of the list 0x83174FD0 in the blast's first step,
    /// 0x8215C560): the falloff is `1 - d / radius` with `d` the distance
    /// from the blast's centre, held at least [`LEAST_PUSH`] (+0x230);
    /// the point gains `MaxForce` (+0x22C) times it, with no size share or
    /// 0.004, along the unit of `(away.x, 1, away.z)`, `away` the level
    /// unit from the blast (none right over it). Then if it goes faster
    /// than [`POINT_LEVEL_CAP`] across the ground, the whole velocity is
    /// cut to that speed.
    pub fn point(&self, at: Vec3, velocity: Vec3) -> Vec3 {
        let d = at.distance(self.at);
        let falloff = (1.0 - d / self.radius.max(0.01)).max(LEAST_PUSH);
        let away = (at - self.at).with_y(0.0).normalize_or_zero();
        let v = velocity + (away + Vec3::Y).normalize() * (self.force * falloff);
        if v.with_y(0.0).length() > POINT_LEVEL_CAP {
            v.normalize_or_zero() * POINT_LEVEL_CAP
        } else {
            v
        }
    }

    pub fn throw(&self, lo: Vec3, hi: Vec3, fudge: f32) -> (Vec3, Vec3) {
        let centre = (lo + hi) * 0.5;
        let d = self.at.clamp(lo, hi).distance(self.at);
        let falloff = (1.0 - d / self.radius.max(0.01)).max(LEAST_PUSH);
        let extent = hi - lo;
        let size = extent.x * extent.y * extent.z;
        let by_size = PUSH_BY_SIZE
            .iter()
            .find(|&&(most, _)| size < most)
            .map_or(0.0, |&(_, k)| k);
        let push = self.force * by_size * falloff * 0.004 * fudge;
        let away = (centre - self.at).with_y(0.0).normalize_or_zero();
        let velocity = (away + Vec3::Y) * (7.5 * push);
        // Its height, and its depth the way it is pushed.
        let height = extent.y;
        let depth = (extent.x * away.x).abs() + (extent.z * away.z).abs();
        let spin = Vec3::new(away.z, 0.0, -away.x)
            * (7.5 * push * height / (height * height + depth * depth).max(0.01));
        (velocity, spin)
    }
}

/// How a building sinks and leans as it comes down
/// (`BuildingCollapseAnim`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Collapse {
    /// `Type` (0 on 742, 1 on 138; meaning unknown).
    pub kind: u32,
    /// m/s².
    pub sink_accel: f32,
    /// m/s, negative: no limit.
    pub sink_most_speed: f32,
    /// Degrees.
    pub lean: (f32, f32),
}

/// Each template's durability, by id: those with `Health`.
pub fn read(db: &Layer<'_>) -> HashMap<u32, Durability> {
    let health = Table::new(db, "Health");
    let anim = Table::new(db, "BuildingCollapseAnim");
    let tick = Table::new(db, "TickDamage");
    let (below, damage, every) = (
        name_hash("DamageThresh"),
        name_hash("Damage"),
        name_hash("TickLength"),
    );
    let invincible = name_hash("Invincible");
    let (kind, sink) = (name_hash("Type"), name_hash("SinkAccel"));
    health
        .templates()
        .filter_map(|id| {
            let r = health.of_template(id).first()?;
            let collapse = anim.of_template(id).first().map(|a| Collapse {
                kind: anim.word(a, kind).unwrap_or(0),
                sink_accel: anim.float(a, sink).unwrap_or(2.5),
                sink_most_speed: anim.float(a, SINK_MOST_SPEED).unwrap_or(-1.0),
                lean: (
                    anim.float(a, LEAN_LEAST).unwrap_or(8.0),
                    anim.float(a, LEAN_MOST).unwrap_or(10.0),
                ),
            });
            Some((
                id,
                Durability {
                    health: health.float(r, AMOUNT).unwrap_or(0.0),
                    invincible: health.word(r, invincible) == Some(1),
                    collapse,
                    burn: tick.of_template(id).first().and_then(|t| {
                        let b = BurnDown {
                            below: tick.word(t, below)? as f32,
                            damage: tick.float(t, damage)?,
                            every: tick.float(t, every)?,
                        };
                        (b.damage > 0.0 && b.every > 0.0).then_some(b)
                    }),
                },
            ))
        })
        .collect()
}

/// `PhysicsPropertyCrashable`'s fields (names unknown, read off the
/// values, round D8): how a vehicle running into it breaks it (0 on 238
/// templates, fences among them; 1 on 48, lampposts; 2 on 136, the
/// plants and bushes), and what it takes to (950 on 84, the fences;
/// 29,900 on 26, emplaced guns; 15,000, 3,900; 0 on the rest).
const CRASH_HOW: u32 = 0xaf54_061b;
const CRASH_TAKES: u32 = 0x6b54_d7a7;

/// How a vehicle running into a template's objects breaks them
/// (`PhysicsPropertyCrashable`, on 366 templates and 39,327 placed
/// objects; shacks and other buildings have none and come down only to
/// damage).
///
/// From the 360 code: the record (`CrashResistivity`, `Name`,
/// `MinMassForCrashing`, schema 0x823EA438) puts two numbers on the body it
/// names (0x82183CC0), and a contact breaks the body by them (0x821622E0,
/// [`Crash::gives_to`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crash {
    /// Its `CrashResistivity`.
    pub how: CrashHow,
    /// `MinMassForCrashing`: no vehicle of this mass (kg) or less breaks
    /// it, however fast (a jeep's 1,000 and a Humvee's 3,400 pass a
    /// fence's 950; only a tank's 32,000 passes 29,900).
    pub takes: f32,
}

impl Crash {
    /// The energy, joules, a hit takes to break it: its resistivity's
    /// (0x82183CC0: 1 is 30,000 at 0x820F9620, 2 is 1,000 at 0x82DE8C2C,
    /// any other 20,000 at 0x820BB63C).
    pub fn energy(&self) -> f32 {
        match self.how {
            CrashHow::Breaks => 20_000.0,
            CrashHow::KnockedOver => 30_000.0,
            CrashHow::Flattened => 1_000.0,
        }
    }

    /// Whether a vehicle of `mass` kg closing on it at `closing` m/s along
    /// the contact breaks it (0x821622E0): heavier than it takes, and half
    /// its mass times that speed squared no less than [what
    /// it takes](Self::energy).
    pub fn gives_to(&self, mass: f32, closing: f32) -> bool {
        closing > 0.0 && mass > self.takes && 0.5 * mass * closing * closing >= self.energy()
    }
}

/// How [`Crash`] breaks it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrashHow {
    /// Broken by a vehicle heavy enough ([`Crash::takes`]): fences.
    Breaks,
    /// Knocked over: lampposts.
    KnockedOver,
    /// Flattened by any vehicle: plants and bushes.
    Flattened,
}

/// Each template that vehicles break running into, by id.
pub fn crashable(db: &Layer<'_>) -> HashMap<u32, Crash> {
    let crash = Table::new(db, "PhysicsPropertyCrashable");
    crash
        .templates()
        .filter_map(|id| {
            let r = crash.of_template(id).first()?;
            let how = match crash.word(r, CRASH_HOW).unwrap_or(0) {
                1 => CrashHow::KnockedOver,
                2 => CrashHow::Flattened,
                _ => CrashHow::Breaks,
            };
            let takes = crash.float(r, CRASH_TAKES).unwrap_or(0.0).max(0.0);
            Some((id, Crash { how, takes }))
        })
        .collect()
}

/// Each template whose `PhysicsPropertyCrashable` records name nodes of
/// its model (their `Name`, a node's name hash): the parts a vehicle
/// breaks one at a time, by id, each named node with how it breaks. A
/// long hedge's sections each have one (`_global_env_hedgelong`: four,
/// flattened); so do a gate's two leaves (`_pmcoutpost_gate`: broken by
/// a vehicle of 950 kg or more). A record naming no node, beside named
/// ones, is left to [`crashable`]. PC data; that a vehicle breaks only
/// the parts it runs into is from the footage (the real game's jeep
/// leaves a hedge's other sections standing, playtest 3, 11:40-12:14).
pub fn crash_parts(db: &Layer<'_>) -> HashMap<u32, Vec<(u32, Crash)>> {
    let crash = Table::new(db, "PhysicsPropertyCrashable");
    let name = name_hash("Name");
    crash
        .templates()
        .filter_map(|id| {
            let parts: Vec<(u32, Crash)> = crash
                .of_template(id)
                .iter()
                .filter_map(|r| {
                    let node = crash.word(r, name).filter(|&n| n != 0)?;
                    let how = match crash.word(r, CRASH_HOW).unwrap_or(0) {
                        1 => CrashHow::KnockedOver,
                        2 => CrashHow::Flattened,
                        _ => CrashHow::Breaks,
                    };
                    let takes = crash.float(r, CRASH_TAKES).unwrap_or(0.0).max(0.0);
                    Some((node, Crash { how, takes }))
                })
                .collect();
            (!parts.is_empty()).then_some((id, parts))
        })
        .collect()
}

/// Each template's `SoundKey`, by id, where it isn't zero: the sound its
/// objects make as they break (`_global_fencewoodpanel`'s `286115a2`,
/// `prop_sheetmetal_sml`; the chain-link fences' `16117a0b`,
/// `prop_metal_chainlinkfence`; PC survey `soundkeys`, 2026-10-09). A
/// template with no `BuildingCollapseAnim` ([`Durability::collapse`])
/// doesn't come down as a building does, with its rumble: it is heard as
/// its own key says.
pub fn sound_keys(db: &Layer<'_>) -> HashMap<u32, u32> {
    let t = Table::new(db, "SoundKey");
    let field = name_hash("SoundKey");
    t.templates()
        .filter_map(|id| {
            let key = t.word(t.of_template(id).first()?, field)?;
            (key != 0).then_some((id, key))
        })
        .collect()
}

/// The templates a round of a `DamageKey` leaves no decal on, each with
/// that key: their `DisableDamageEffect` record for it (`Name`) says
/// `DisableDecal` and not `Strict`. From the 360 code (`Decal_Project`
/// 0x821E59A8 gives up there, store 0x83655A88; fields 0x823F71E0). A
/// `Strict` one refuses only the surfaces its object's
/// `DisableMaterialEffect` names; the data has none.
pub fn undecaled(db: &Layer<'_>) -> HashSet<(u32, u32)> {
    let t = Table::new(db, "DisableDamageEffect");
    let [name, decal, strict] = ["Name", "DisableDecal", "Strict"].map(name_hash);
    t.templates()
        .flat_map(|id| t.of_template(id).iter().map(move |r| (id, *r)))
        .filter(|(_, r)| t.word(r, decal) == Some(1) && t.word(r, strict) != Some(1))
        .filter_map(|(id, r)| Some((id, t.word(r, name)?)))
        .collect()
}

/// Each template's `ParticleKey`, by id: the whole object's (its record
/// with no `Name`), else its first: what a hit on it throws up by the
/// particle table ([`crate::tuning::KeyTable`]; `Vegetation` on the
/// bushes and plants, `Vehicle` on every vehicle checked).
pub fn particle_keys(db: &Layer<'_>) -> HashMap<u32, u32> {
    let t = Table::new(db, "ParticleKey");
    let (field, name) = (name_hash("ParticleKey"), name_hash("Name"));
    t.templates()
        .filter_map(|id| {
            let records = t.of_template(id);
            let r = records
                .iter()
                .find(|r| t.word(r, name).unwrap_or(0) == 0)
                .or_else(|| records.first())?;
            let key = t.word(r, field)?;
            (key != 0).then_some((id, key))
        })
        .collect()
}

/// `OSMParameter`'s value field (name unknown): with `Name` `PropTemplate`
/// or `DebrisTemplate`, the name hash of a template.
pub(crate) const OSM_VALUE: u32 = 0x255f_12c0;

/// Each template's `ExplosionFudge` (field 6bcc541e, name unknown), by
/// id: how hard blasts push its objects, of their push (322 templates,
/// all vehicles but the port's containers, 0.8, and the large fuel
/// pickup; the 360 code takes 1 for the rest, 0x8215CBC8).
pub fn explosion_fudges(db: &Layer<'_>) -> HashMap<u32, f32> {
    let t = Table::new(db, "ExplosionFudge");
    t.templates()
        .filter_map(|id| Some((id, t.float(t.of_template(id).first()?, 0x6bcc_541e)?)))
        .collect()
}

/// What each piece of a template's objects weighs once broken off (kg),
/// by id: the `_DebrisPhysics` `Mass` of the template its `OSMParameter`
/// `PropTemplate` names, the object its pieces become as its model's
/// collapse state `CreateObject`s them. Solano's villa gate
/// (`_pmcoutpost_gate`) names `prop_metal_lrg`, 40 kg: a leaf a car
/// throws aside, not the 19 t a stone block its size would weigh. From
/// the template database; that the leaves become such objects is read
/// from the state machine's verbs (not the executable).
pub fn piece_masses(db: &Layer<'_>, names: &HashMap<u32, &str>) -> HashMap<u32, f32> {
    let osm = Table::new(db, "OSMParameter");
    let debris = Table::new(db, "_DebrisPhysics");
    let (name, prop, mass) = (
        name_hash("Name"),
        name_hash("PropTemplate"),
        name_hash("Mass"),
    );
    let by_hash: HashMap<u32, u32> = names.iter().map(|(&id, n)| (name_hash(n), id)).collect();
    osm.templates()
        .filter_map(|id| {
            let named = osm
                .of_template(id)
                .iter()
                .find(|r| osm.word(r, name) == Some(prop))
                .and_then(|r| osm.word(r, OSM_VALUE))?;
            let t = *by_hash.get(&named)?;
            let kg = debris.float(debris.of_template(t).first()?, mass)?;
            (kg > 0.0).then_some((id, kg))
        })
        .collect()
}

/// `_PropPhysics`'s `HasRealPhysics` (named by the 360's reader,
/// 0x823EA6B0; read here as a heavy flag: 1 on 102
/// templates' records only for the heavy ones: shipping containers
/// (20,000 kg), dumpsters, fuel and propane tanks (10,000 kg), the
/// explosive barrel, car ruins (1,000 to 2,000 kg), the large cash case;
/// 0 on chairs, benches, planters, boxes, barrels, barricades). PC
/// survey `breakables`, round 6; from samples.
const PROP_HEAVY: u32 = 0xeca7_c282;

/// A template whose objects are loose physics props (`_PropPhysics`,
/// against `_BuildingPhysics` for what stands fixed): chairs, benches,
/// café tables, planters, boxes, barrels, barricades, trash, dumpsters,
/// containers. They move when hit, as their `ModifierKey` row of the
/// damage table says what breaks them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PropPhysics {
    /// Kilograms (`Mass`), where it gives one: 0 or -1 on most (the
    /// game's own default then, which the data doesn't give).
    pub mass: Option<f32>,
    /// [`PROP_HEAVY`] set: one of the heavy props.
    pub heavy: bool,
}

/// What a physics prop weighs when its `Mass` doesn't say (0 or -1, on
/// most), kg: the game's own default isn't in the data. Invented: a light
/// prop's 50 (a chair, a crate; the data's own masses run 20 to 200 for
/// such), a heavy one's 2,000 (as the car ruins').
const PROP_KG: f32 = 50.0;
const HEAVY_KG: f32 = 2000.0;

impl PropPhysics {
    /// Its mass, kg: its own, else [`PROP_KG`] or [`HEAVY_KG`].
    pub fn kg(&self) -> f32 {
        self.mass
            .unwrap_or(if self.heavy { HEAVY_KG } else { PROP_KG })
    }
}

/// How much of a "fake physics" prop a real body feels when they meet:
/// its `_PropPhysics` record's `FakeToRealMassRatio` and
/// `FakeToHumanMassRatio`, and whether the prop is fake at all.
///
/// From the 360 code:
/// - The record is read by 0x823EA6B0: `Mass`, `HasRealPhysics` (the
///   field [`PROP_HEAVY`] reads), `FakeToHumanMassRatio`,
///   `FakeToRealMassRatio`, each -1 where it gives none. A prop is fake
///   (0x8218EDA0 answers 1) where its `Mass` isn't 0 and `HasRealPhysics`
///   is false.
/// - Its bodies carry the two ratios as properties 0x2008 and 0x2009
///   (0x82186498), a ratio under 0 reading 0.02 and 4.
/// - Where a fake prop's body meets a real one that moves, the contact
///   gets a mass changer (0x82163308 -> 0x821620F0, Havok's
///   `hkpMassChangerModifierConstraintAtom`): the real body's side is
///   scaled by `min(1, m_real / m_prop * FakeToRealMassRatio)` (none for
///   a prop of 1e-4 kg or less; a ratio of 0 drops the contact,
///   0x82163568). That is the prop felt as
///   `min(m_prop, ratio * m_real)` ([`FakeMass::felt`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FakeMass {
    pub fake: bool,
    pub to_real: f32,
    pub to_human: f32,
}

/// [`FakeMass::to_real`] where the record gives none (0x820D9F1C).
pub const FAKE_TO_REAL: f32 = 0.02;
/// [`FakeMass::to_human`] where the record gives none (0x820B7B6C).
pub const FAKE_TO_HUMAN: f32 = 4.0;
const FAKE_TO_HUMAN_FIELD: u32 = 0x720a_c101;
const FAKE_TO_REAL_FIELD: u32 = 0xddaf_b8b6;

impl FakeMass {
    /// The mass, kg, a real body of `real` kg feels a prop of `prop` kg
    /// as: all of a real prop, at most `to_real` of the body's for a fake
    /// one.
    pub fn felt(&self, prop: f32, real: f32) -> f32 {
        if self.fake && prop > 1e-4 {
            prop.min(self.to_real.max(0.0) * real)
        } else {
            prop
        }
    }
}

/// Each `_PropPhysics` template's [`FakeMass`], by id.
pub fn fake_masses(db: &Layer<'_>) -> HashMap<u32, FakeMass> {
    let t = Table::new(db, "_PropPhysics");
    let mass = name_hash("Mass");
    t.templates()
        .filter_map(|id| {
            let r = t.of_template(id).first()?;
            let m = t.float(r, mass).unwrap_or(-1.0);
            let real = t.word(r, PROP_HEAVY) == Some(1);
            let or = |field: u32, d: f32| t.float(r, field).filter(|v| *v >= 0.0).unwrap_or(d);
            Some((
                id,
                FakeMass {
                    fake: m != 0.0 && !real,
                    to_real: or(FAKE_TO_REAL_FIELD, FAKE_TO_REAL),
                    to_human: or(FAKE_TO_HUMAN_FIELD, FAKE_TO_HUMAN),
                },
            ))
        })
        .collect()
}

/// The template-database components that give an object a physics body:
/// the kinds in the 360's physics-component creator table (0x820EABE0,
/// each entry's name at its third word: `PropPhysics` 0x820EA774 through
/// `BuildingPhysics` 0x820EA7E8), as the PC data names their tables.
/// From the 360 code: an object's bodies are made only by one of these
/// creators (0x82408C30, each calling 0x821831B0).
pub const PHYSICS_COMPONENTS: [&str; 9] = [
    "_PropPhysics",
    "_DebrisPhysics",
    "_BoatPhysics",
    "_CarPhysicsV2",
    "_TankPhysics",
    "_HelicopterPhysics",
    "_JetPhysics",
    "_HumanPhysics",
    "_BuildingPhysics",
];

/// The templates with any of the [`PHYSICS_COMPONENTS`], by id: those
/// whose objects have a body. One with none (the paradrop plane
/// `Support Vehicle (Paradrop_AL)`: a model, a script and a sound) has
/// no collision on the 360.
pub fn physical(db: &Layer<'_>) -> HashSet<u32> {
    PHYSICS_COMPONENTS
        .iter()
        .flat_map(|name| Table::new(db, name).templates().collect::<Vec<_>>())
        .collect()
}

/// Each template's `_PropPhysics`, by id.
pub fn prop_physics(db: &Layer<'_>) -> HashMap<u32, PropPhysics> {
    let t = Table::new(db, "_PropPhysics");
    let mass = name_hash("Mass");
    t.templates()
        .filter_map(|id| {
            let r = t.of_template(id).first()?;
            Some((
                id,
                PropPhysics {
                    mass: t.float(r, mass).filter(|m| m.is_finite() && *m > 0.0),
                    heavy: t.word(r, PROP_HEAVY) == Some(1),
                },
            ))
        })
        .collect()
}

/// The collision preset of each template whose objects aren't buildings,
/// by id ([`Preset`](crate::collision_layers::Preset)): a `_PropPhysics`
/// one's by its record's `Mass` and heavy flag
/// ([`Preset::of_prop`](crate::collision_layers::Preset::of_prop); a `Mass`
/// it doesn't give reads 0), a `_DebrisPhysics` one's the prop preset
/// (whether 0x82155328 makes one loose is not traced: it has no
/// `_PropPhysics` record, so its answer then rests on the object's own
/// state, 0x82187CA0). The rest are buildings.
pub fn presets(db: &Layer<'_>) -> HashMap<u32, crate::collision_layers::Preset> {
    use crate::collision_layers::Preset;
    let mut out = HashMap::new();
    let debris = Table::new(db, "_DebrisPhysics");
    for id in debris.templates() {
        out.insert(id, Preset::Prop);
    }
    let t = Table::new(db, "_PropPhysics");
    let mass = name_hash("Mass");
    for id in t.templates() {
        let Some(r) = t.of_template(id).first() else {
            continue;
        };
        let m = t.float(r, mass).unwrap_or(0.0);
        let heavy = t.word(r, PROP_HEAVY) == Some(1);
        out.insert(id, Preset::of_prop(m, heavy));
    }
    out
}

/// Each template's `PhysicsPropertyGravityScaler` `Scale`, by id: how
/// many times gravity pulls its objects (1.5 on the weapons and grenades
/// that lie to be taken: the `Assault Rifle`, the `Grenade`; PC data,
/// 2026-10-29; from samples).
pub fn gravity_scales(db: &Layer<'_>) -> HashMap<u32, f32> {
    let t = Table::new(db, "PhysicsPropertyGravityScaler");
    let scale = name_hash("Scale");
    t.templates()
        .filter_map(|id| {
            let s = t.float(t.of_template(id).first()?, scale)?;
            (s.is_finite() && s > 0.0).then_some((id, s))
        })
        .collect()
}

/// Each template's `ModifierKey` for its whole (its field of that name, a
/// name hash: `PropFragile`, `Prop`, `Fence`, `Shack`, `Car`, `Tank`,
/// ...), by id: the damage table's row for what its objects take of each
/// kind of damage.
///
/// A template may have several records: one naming no node, the whole's,
/// and one for each part with a row of its own (a building's lamps,
/// [`crate::vehicle_damage::PartHealths::keys`]), in any order. From the
/// 360 code: 0x82398BF8 sorts an object's records by node, the one naming
/// none kept as the whole's, and 0x82398B18 gives that one for a part with
/// none of its own or above it. A template with only its parts' records has
/// no row, and is not here.
pub fn modifier_keys(db: &Layer<'_>) -> HashMap<u32, u32> {
    let t = Table::new(db, "ModifierKey");
    t.templates()
        .filter_map(|id| Some((id, crate::tuning::whole_key(&t, id)?)))
        .collect()
}

/// A template's `Buoyancy` record: how an object in the water floats,
/// and how long it floats before it sinks.
///
/// From the 360 code: the water body an object gets (0x821A6878) reads
/// the record's five floats; with none it takes 1, 1, 5, 2 and 1 (the
/// constants at 0x820BAEE8, 0x820BAF84 and 0x820C77A4). Each tick
/// (0x821A7608) that a quarter or more of its box is under the water
/// (0x821A7ED0, against 0x820DABDC) its time in the water grows
/// (0x821A7A90, never shrinking); once that reaches [`Self::sink_after`]
/// its floats lose their lift, and a vehicle (an object of kind 2, 3, 4,
/// 8 or 10: a car, a tank, a helicopter, a jet or a boat) sends its
/// `VehicleSinking` physics event once (0x82161C80 on 0x8322DA60, kind
/// 0, which the scripts' `ObjectPhysicsEvent` reads by that name,
/// 0x82354D28).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Buoyancy {
    /// Its lift (`Buoyancy`).
    pub lift: f32,
    /// Its drag in the water (`Drag`).
    pub drag: f32,
    /// Seconds in the water before it sinks (field `ecef5b40`, name
    /// unknown).
    pub sink_after: f32,
    /// How fast its floats lose their lift once it sinks (field
    /// `92848892`, name unknown).
    pub sink_rate: f32,
    /// Field `567bc21e` (name unknown; it slows the loss float by float).
    pub unk_567bc21e: f32,
}

impl Default for Buoyancy {
    fn default() -> Self {
        Self {
            lift: 1.0,
            drag: 1.0,
            sink_after: 5.0,
            sink_rate: 2.0,
            unk_567bc21e: 1.0,
        }
    }
}

/// The share of an object's box under the water from which its time in
/// the water counts ([`Buoyancy`]; 0x820DABDC).
pub const SINK_SHARE: f32 = 0.25;

/// How much of a box from height `bottom` to `top` is under water at
/// height `water`, 0 to 1 (0x821A7ED0's share).
pub fn submerged_share(bottom: f32, top: f32, water: f32) -> f32 {
    if top <= bottom {
        return if water > bottom { 1.0 } else { 0.0 };
    }
    ((water - bottom) / (top - bottom)).clamp(0.0, 1.0)
}

/// A car left on its roof, which burns out.
///
/// From the 360 code: after each physics step a car (0x8218A560, its
/// vtable's +0xC8) that is flipped (its up axis under 0.5 high, no wheel
/// touching: [`crate::Physics::vehicle_flipped`]), its up axis pointing
/// down, slower than 0.2 m/s (0.04 squared, 0x820F9600), posts physics
/// event 5 once, and event 6 once it is flipped no more; neither while
/// over a tenth of it is under water (0x820BB468, the share 0x821A7608
/// keeps). Event 5 sets the car a 5 s timer (0x82281FA8, 0x820BAF84) and
/// event 6 takes it off. The timer run out, the car takes
/// [`roof_damage`] (0x822807E8). Its riders get nothing of it: the
/// event's other readers (0x82206128, 0x8235EFA0) only take event 0, the
/// sinking. They are in it until it goes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OnRoof {
    /// Event 5 is posted, and event 6 not since.
    pub over: bool,
    /// What is left of its time, seconds.
    pub left: Option<f32>,
}

/// How long a car lies on its roof before it catches fire, seconds.
pub const ROOF_TIME: f32 = 5.0;
/// Slower than this a car on its roof lies still, m/s.
pub const ROOF_STILL: f32 = 0.2;
/// The share under water over which a car's roof test is not made.
pub const ROOF_WATER: f32 = 0.1;

impl OnRoof {
    /// `dt` seconds on, the car `flipped`, its up axis `up` high, going
    /// `speed` m/s with `under` of it under water: whether its time just
    /// ran out.
    pub fn step(&mut self, flipped: bool, up: f32, speed: f32, under: f32, dt: f32) -> bool {
        if under <= ROOF_WATER {
            if self.over && !flipped {
                *self = Self::default();
            } else if !self.over && flipped && up < 0.0 && speed < ROOF_STILL {
                *self = Self {
                    over: true,
                    left: Some(ROOF_TIME),
                };
                return false;
            }
        }
        let Some(left) = self.left.as_mut() else {
            return false;
        };
        *left -= dt;
        if *left > 0.0 {
            return false;
        }
        self.left = None;
        true
    }
}

/// What a car whose time on its roof ran out takes, its health `health`:
/// down to half a point under its `TickDamage` threshold `below`, so that
/// it catches fire and burns out (0x822807E8, 0x820D9EDC).
pub fn roof_damage(health: f32, below: f32) -> f32 {
    health - below + 0.5
}

/// Each template's `Buoyancy` record, by id.
pub fn buoyancy(db: &Layer<'_>) -> HashMap<u32, Buoyancy> {
    let t = Table::new(db, "Buoyancy");
    let d = Buoyancy::default();
    t.templates()
        .filter_map(|id| {
            let r = t.of_template(id).first()?;
            let f = |field: u32, or: f32| t.float(r, field).unwrap_or(or);
            Some((
                id,
                Buoyancy {
                    lift: f(name_hash("Buoyancy"), d.lift),
                    drag: f(name_hash("Drag"), d.drag),
                    sink_after: f(0xecef_5b40, d.sink_after),
                    sink_rate: f(0x9284_8892, d.sink_rate),
                    unk_567bc21e: f(0x567b_c21e, d.unk_567bc21e),
                },
            ))
        })
        .collect()
}

/// How hard two bodies of `mass_a` and `mass_b` (kg) meet when they close
/// at `closing` (m/s, along the contact normal): a tenth of the closing
/// speed times the sum of the masses' square roots, so a 2,000 kg car
/// meeting a 6,000 kg truck at 2.6 m/s makes 31.8. Each side's factor
/// for the other (1 for vehicles) multiplies it; a body with no mass (a
/// fixed one) counts as [`FIXED_MASS`]. From the 360 code: the collision
/// event's size, 0x82163758 (masses and factors) and 0x82162BB8 (the
/// contacts' mean closing speed times it).
pub fn crash_size(mass_a: f32, mass_b: f32, closing: f32) -> f32 {
    let root = |m: f32| if m > 0.0 { m.sqrt() } else { FIXED_MASS.sqrt() };
    closing.abs() * (root(mass_a) + root(mass_b)) * 0.1
}

/// The mass a fixed body counts as in [`crash_size`]. From the 360 code
/// (0x82163758).
pub const FIXED_MASS: f32 = 15_000.0;

/// A crash smaller than this hurts neither side. From the 360 code
/// (0x8228B5F0).
pub const CRASH_FLOOR: f32 = 5.0;

/// What a crash of `size` ([`crash_size`]) does to one side, whose
/// `ModifierKey` row gives `cell` for the other side's `DamageKey`: a
/// hundredth of the size times the cell, and nothing unless that is
/// over 1. From the 360 code: 0x8228B5F0 (the floor and the hundredth),
/// 0x82287CF8 (each side's cell, and the 1).
pub fn crash_damage(size: f32, cell: f32) -> f32 {
    let damage = crash_base(size) * cell;
    if damage > 1.0 { damage } else { 0.0 }
}

/// A crash's damage before the damage table's cell: a hundredth of its
/// `size` ([`crash_size`]), none under [`CRASH_FLOOR`]. From the 360 code
/// (0x8228B5F0). What the cell makes of it counts only past 1
/// ([`crash_damage`]).
pub fn crash_base(size: f32) -> f32 {
    if size < CRASH_FLOOR { 0.0 } else { size * 0.01 }
}

/// The key the ground's side of a crash has (the damage table's
/// `Terrain` column). From the 360 code: the collision event takes
/// 0x19FC10AC, `name_hash("Terrain")`, for a body of kind 13 (0x82162BB8).
pub const TERRAIN_KEY: &str = "Terrain";

/// A ram's kind of damage where its vehicle's template names none: `Car`,
/// the damage table's column every vehicle template that names a
/// `DamageKey` of its own names (survey `runover`).
pub const RAM_KIND: &str = "Car";

/// A living person hit by a vehicle for at least this much is knocked
/// down, for about [`KNOCKDOWN_SECONDS`]
/// ([`crate::melee::knockdown_seconds`] spreads it a fifth either way).
///
/// From the 360 code: the animation driver's damage handler (0x824203F0)
/// tries the knockdown (0x82422480) before any stagger when the damage
/// event's amount is at least the float at 0x82DE887C, 2.0 in the image.
/// The knockdown happens when the attacker is an object of kind 2, 3, 4,
/// 8 or 10 (2 is `_CarPhysicsV2`, 10 the boats) and the person is not
/// disguised (table 0x83657FA8, the disguise records) nor in a list at
/// 0x82F13B80; it posts `KnockDown` (0x9C9F3F13) and sets the time down
/// by 0x82423848 from 5.0 (the float at 0x820BAF84).
///
/// **Inferred**: kinds 3, 4 and 8 read as the other vehicles (not
/// established); the amount as the damage after the table's cell. The
/// float at 0x82DE887C is a variable: what may change it was not looked
/// for.
pub const KNOCKDOWN_DAMAGE: f32 = 2.0;
pub const KNOCKDOWN_SECONDS: f32 = 5.0;

/// A blast's reach and damage (`Explosive`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Explosion {
    /// Metres (`radius`).
    pub radius: f32,
    /// At its heart (`Damage`).
    pub damage: f32,
    /// At its edge (`minDamage`).
    pub least: f32,
    /// Its push at its heart (`MaxForce`; 500 where the template gives
    /// none, the schema's default, 0x823EF9F0).
    pub force: f32,
    /// Its template's `DamageKey` (name hash; 0 for none): the damage
    /// table's column for what each thing it reaches takes of it (the
    /// RPG's blast `Explosion`, its frag `Bullet`, the air strike's bomb
    /// `ExplosionLarge`).
    pub kind: u32,
}

/// The `DamageKey` most person templates (those with `_HumanPhysics`)
/// give: from samples, all 297 give the same key (0x7A313866), the
/// column a prop a person bumps into takes its crash by. 0 with none.
pub fn person_key(db: &Layer<'_>) -> u32 {
    let keys = damage_keys(db);
    let mut count: HashMap<u32, usize> = HashMap::new();
    for id in crate::tuning::human_physics(db).keys() {
        if let Some(&k) = keys.get(id) {
            *count.entry(k).or_default() += 1;
        }
    }
    count
        .into_iter()
        .max_by_key(|&(k, n)| (n, k))
        .map_or(0, |(k, _)| k)
}

/// The `DamageKey` an object whose template names none has. From the 360
/// code: `Object_DamageKey` 0x82398FC0 gives 0xED057225 then.
pub const NO_DAMAGE_KEY: u32 = 0xED05_7225;

/// Each template's `DamageKey` (name hash), by id, where it isn't 0.
pub fn damage_keys(db: &Layer<'_>) -> HashMap<u32, u32> {
    let t = Table::new(db, "DamageKey");
    let field = name_hash("DamageKey");
    t.templates()
        .filter_map(|id| {
            let k = t.word(t.of_template(id).first()?, field)?;
            (k != 0).then_some((id, k))
        })
        .collect()
}

/// What a projectile does where it lands (`ProjectilePhysics`'s `Damage`)
/// and of which kind (its `DamageKey`): the `RPG Rocket`'s 100 `Rocket`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Projectile {
    pub damage: f32,
    pub kind: u32,
}

/// Each template's projectile, by id: those with `ProjectilePhysics`.
pub fn projectiles(db: &Layer<'_>) -> HashMap<u32, Projectile> {
    let t = Table::new(db, "ProjectilePhysics");
    let damage = name_hash("Damage");
    let keys = damage_keys(db);
    t.templates()
        .filter_map(|id| {
            let r = t.of_template(id).first()?;
            Some((
                id,
                Projectile {
                    damage: t.float(r, damage).unwrap_or(0.0),
                    kind: keys.get(&id).copied().unwrap_or(0),
                },
            ))
        })
        .collect()
}

/// Each template's blast, by id: those with `Explosive`.
pub fn explosions(db: &Layer<'_>) -> HashMap<u32, Explosion> {
    let t = Table::new(db, "Explosive");
    let keys = damage_keys(db);
    let (radius, damage, least) = (
        name_hash("radius"),
        name_hash("Damage"),
        name_hash("minDamage"),
    );
    t.templates()
        .filter_map(|id| {
            let r = t.of_template(id).first()?;
            Some((
                id,
                Explosion {
                    radius: t.float(r, radius).unwrap_or(0.0),
                    damage: t.float(r, damage).unwrap_or(0.0),
                    least: t.float(r, least).unwrap_or(0.0),
                    force: t.float(r, name_hash("MaxForce")).unwrap_or(500.0),
                    kind: keys.get(&id).copied().unwrap_or(0),
                },
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Decal_Project` 0x821E59A8: a record refuses the decals of its own
    /// `DamageKey`, unless `Strict`; one that refuses other things only
    /// doesn't.
    #[test]
    fn a_record_refuses_the_decals_of_its_own_round() {
        use m2_assets::layer::{Component, Field};
        let [rocket, bullet] = ["Rocket", "Bullet"].map(name_hash);
        // Bound, template, Name, DisableDecal, Strict, DisableImpact.
        let records: [[u32; 6]; 4] = [
            [1, 10, rocket, 1, 0, 0],
            [1, 11, bullet, 0, 0, 1],
            [1, 12, rocket, 1, 1, 0],
            [1, 13, bullet, 1, 0, 1],
        ];
        let data = records.concat();
        let data: Vec<u8> = data.iter().flat_map(|w| w.to_le_bytes()).collect();
        let field = |(name, offset): (&str, u16)| Field {
            ty: 5,
            name_hash: name_hash(name),
            unk_0x08: 0,
            offset,
            bit_shift: 0,
            bit_width: 0,
        };
        let db = Layer {
            header: [0, 0],
            enums: &[],
            components: vec![Component {
                name: "DisableDamageEffect",
                hash: name_hash("DisableDamageEffect"),
                version: 1,
                count: 4,
                flags: 0,
                record_size: 16,
                fields: [
                    ("Name", 0),
                    ("DisableDecal", 4),
                    ("Strict", 8),
                    ("DisableImpact", 12),
                ]
                .map(field)
                .to_vec(),
                data: &data,
                grouped: true,
            }],
            flgt: 0,
            flags: &[],
            uniq: &[],
        };
        assert_eq!(undecaled(&db), HashSet::from([(10, rocket), (13, bullet)]));
    }

    /// A template's row is its record that names no node, wherever it
    /// stands among its parts' own; a template with only its parts' has
    /// none. An Allied or Chinese guard tower's comes after those of its
    /// two small parts, and is `Building`.
    #[test]
    fn a_templates_row_is_the_whole_ones_not_its_lamps() {
        use m2_assets::layer::{Component, Field};
        const LAMP: u32 = 0x77;
        const OTHER: u32 = 0x78;
        let [building, fragile, car] = ["Building", "PropFragile", "Car"].map(name_hash);
        let records = [
            [1, 10, LAMP, fragile],
            [1, 10, 0, building],
            [1, 11, 0, building],
            [1, 11, LAMP, fragile],
            [1, 12, LAMP, car],
            [1, 13, LAMP, fragile],
            [1, 13, OTHER, fragile],
            [1, 13, 0, building],
        ];
        let data = records.concat();
        let data: Vec<u8> = data.iter().flat_map(|w| w.to_le_bytes()).collect();
        let field = |(name, offset): (&str, u16)| Field {
            ty: 5,
            name_hash: name_hash(name),
            unk_0x08: 0,
            offset,
            bit_shift: 0,
            bit_width: 0,
        };
        let component = |name, count, fields: Vec<(&str, u16)>, data| Component {
            name,
            hash: name_hash(name),
            version: 1,
            count,
            flags: 0,
            record_size: 8,
            fields: fields.into_iter().map(field).collect(),
            data,
            grouped: true,
        };
        let keys = modifier_keys(&Layer {
            header: [0, 0],
            enums: &[],
            components: vec![component(
                "ModifierKey",
                8,
                vec![("Name", 0), ("ModifierKey", 4)],
                &data,
            )],
            flgt: 0,
            flags: &[],
            uniq: &[],
        });
        let of = |id| keys.get(&id).copied();
        assert_eq!(of(10), Some(building), "its lamp's record comes first");
        assert_eq!(of(11), Some(building));
        assert_eq!(of(12), None);
        assert_eq!(of(13), Some(building), "a guard tower");
    }

    /// A point beside a blast is pushed out and up by `MaxForce` times
    /// the falloff, held to 10 m/s across the ground (0x8215C840).
    #[test]
    fn a_car_on_its_roof_has_five_seconds() {
        let dt = 1.0 / 60.0;
        let mut r = OnRoof::default();
        // Sliding on its roof, or on its side: not yet.
        assert!(!r.step(true, -1.0, 0.3, 0.0, dt));
        assert!(!r.step(true, 0.1, 0.0, 0.0, dt));
        assert_eq!(r, OnRoof::default());
        // Still, it has 5 s, once.
        let after = |r: &mut OnRoof| (0..600).position(|_| r.step(true, -1.0, 0.0, 0.0, dt));
        let n = after(&mut r).expect("its time runs out");
        assert!((300..=302).contains(&n), "{n} steps");
        assert_eq!(after(&mut r), None);
        // Pushed on to its side its time runs on; on its wheels it stops.
        let mut r = OnRoof::default();
        r.step(true, -1.0, 0.0, 0.0, dt);
        r.step(true, 0.2, 1.0, 0.0, dt);
        assert!(r.left.is_some_and(|l| l < ROOF_TIME));
        r.step(false, 1.0, 1.0, 0.0, dt);
        assert_eq!(r, OnRoof::default());
        // In the water the test is not made.
        assert!(!r.step(true, -1.0, 0.0, 0.2, dt));
        assert_eq!(r, OnRoof::default());
        // A car of 500 that burns below 100 is left 99.5.
        assert_eq!(500.0 - roof_damage(500.0, 100.0), 99.5);
    }

    #[test]
    fn a_blast_pushes_a_debris_point_out_and_up_capped() {
        let push = BlastPush {
            at: Vec3::ZERO,
            radius: 10.0,
            force: 4.0,
        };
        // 5 m out: falloff 0.5, push 2 along (1, 1, 0) / sqrt 2.
        let v = push.point(Vec3::new(5.0, 0.0, 0.0), Vec3::ZERO);
        let k = 2.0 / 2f32.sqrt();
        assert!((v - Vec3::new(k, k, 0.0)).length() < 1e-5, "{v}");
        // Past the radius: the least push, 0.3 of it.
        let v = push.point(Vec3::new(0.0, 0.0, 20.0), Vec3::ZERO);
        assert!((v.length() - 4.0 * LEAST_PUSH).abs() < 1e-5, "{v}");
        // A hard push: the whole velocity cut to 10 m/s.
        let hard = BlastPush {
            force: 1000.0,
            ..push
        };
        let v = hard.point(Vec3::new(1.0, 0.0, 0.0), Vec3::ZERO);
        assert!((v.length() - POINT_LEVEL_CAP).abs() < 1e-4, "{v}");
    }

    // A car's death launch: 10 m/s along (rx, 4, rz) made a unit, 2 m/s
    // level and square to it; with no level part, straight up and no kick.
    #[test]
    fn a_wreck_is_launched_ten_up_its_way_and_kicked_two_aside() {
        let v = death_launch(0.6, -0.8, 1.0);
        let way = Vec3::new(0.6, 4.0, -0.8).normalize();
        let along = v.dot(way);
        assert!((along - 10.0).abs() < 1e-4, "{along}");
        let side = v - way * along;
        assert!((side.length() - 2.0).abs() < 1e-4, "{side}");
        assert!(side.y.abs() < 1e-5);
        assert!((v.length() - 104f32.sqrt()).abs() < 1e-4);
        let up = death_launch(0.0, 0.0, 1.0);
        assert!((up - Vec3::Y * 10.0).length() < 1e-5, "{up}");
        let half = death_launch(0.6, -0.8, 0.5);
        assert!((half - v * 0.5).length() < 1e-5);
    }

    // The rigid push: five impulses bottom to top, 1 to 2 times as hard,
    // adding up to the broken piece's throw; a 10 m³ car at the heart of
    // a 500 push gets 0.5 x 500 x 0.004 = 1 a kg at its bottom, 2 at its
    // top, 7.5 m/s out and 7.5 up in all.
    #[test]
    fn a_blast_pushes_a_body_five_times_up_its_height() {
        let blast = BlastPush {
            at: Vec3::new(-3.0, 0.5, 0.0),
            radius: 20.0,
            force: 500.0,
        };
        let (lo, hi) = (Vec3::new(-2.0, 0.0, -1.0), Vec3::new(2.0, 1.25, 1.0));
        let pushes = blast.rigid_pushes(lo, hi, 1.0);
        let d = 1.0f32;
        let falloff = 1.0 - d / 20.0;
        let k = 0.5 * 500.0 * 0.004 * falloff;
        assert!((pushes[0].0 - Vec3::new(k, k, 0.0)).length() < 1e-4);
        assert!((pushes[4].0 - Vec3::new(2.0 * k, 2.0 * k, 0.0)).length() < 1e-4);
        assert_eq!(pushes[0].1, Vec3::new(0.0, 0.0, 0.0));
        assert_eq!(pushes[4].1, Vec3::new(0.0, 1.25, 0.0));
        let sum: Vec3 = pushes.iter().map(|p| p.0).sum();
        assert!((sum - blast.throw(lo, hi, 1.0).0).length() < 1e-4);
        // Right under it: straight up.
        let under = BlastPush {
            at: Vec3::new(0.0, -0.5, 0.0),
            ..blast
        };
        assert_eq!(under.rigid_pushes(lo, hi, 1.0)[0].0.x, 0.0);
    }

    // A blast falls off with the distance to none at its edge, but never
    // under its least within reach (`fx_Explosion_HugeOil`'s 400, 95, 8 m).
    // ChiCon003's tower (nightly 2026-12-15): 162 m high, its box
    // [-1051, -34, 975] to [-995, 128, 1031], hit by 21 satellite bombs at
    // [-1033.3, 109.2, 977], 28.5 m flat from its middle.
    #[test]
    fn a_blast_measures_to_the_box_of_what_it_reaches() {
        let (lo, hi) = (Vec3::new(-28.0, 0.0, -28.0), Vec3::new(28.0, 162.0, 28.0));
        let tower = Vec3::new(-1023.0, -34.0, 1003.0);
        let d = |at, turn| blast_distance(at, tower, turn, lo, hi);
        assert_eq!(d(Vec3::new(-1033.3, 109.2, 977.0), Quat::IDENTITY), 0.0);
        // Beside it, and over it.
        let beside = Vec3::new(-1023.0, 50.0, 970.0);
        assert!((d(beside, Quat::IDENTITY) - 5.0).abs() < 1e-3);
        assert!((d(Vec3::new(-1023.0, 138.0, 1003.0), Quat::IDENTITY) - 10.0).abs() < 1e-3);
        // In its own frame: turned 45 degrees, its corner is over there.
        let turned = Quat::from_rotation_y(std::f32::consts::FRAC_PI_4);
        assert_eq!(d(beside, turned), 0.0);
    }

    #[test]
    fn a_blast_falls_off_to_its_least_within_reach() {
        assert_eq!(blast_damage(400.0, 95.0, 8.0, 0.0), 400.0);
        assert_eq!(blast_damage(400.0, 95.0, 8.0, 4.0), 200.0);
        assert_eq!(blast_damage(400.0, 95.0, 8.0, 7.0), 95.0);
        assert_eq!(blast_damage(400.0, 95.0, 8.0, 8.5), 0.0);
        // A fuel tank burning from just under 465 by 50 a half second
        // burns out in 10 ticks.
        let b = BurnDown {
            below: 465.0,
            damage: 50.0,
            every: 0.5,
        };
        assert_eq!(b.seconds_to_burn_out(464.5), 5.0);
    }

    // A crash's size is a tenth of the closing speed times the masses'
    // roots summed; a fixed body counts as 15 t.
    #[test]
    fn a_crash_is_the_closing_speed_times_the_masses_roots() {
        let size = crash_size(2_000.0, 6_000.0, 2.6);
        assert!((size - 2.6 * (2_000f32.sqrt() + 6_000f32.sqrt()) * 0.1).abs() < 1e-4);
        assert_eq!(crash_size(2_000.0, 6_000.0, -2.6), size, "either way round");
        let fixed = crash_size(2_000.0, 0.0, 10.0);
        assert!((fixed - 10.0 * (2_000f32.sqrt() + 15_000f32.sqrt()) * 0.1).abs() < 1e-3);
    }

    // Each side takes a hundredth of the size times its cell, only once a
    // crash reaches 5 and only past 1 damage.
    // A quarter of its box under the water is where its time counts.
    #[test]
    fn the_share_under_water_is_of_the_box_s_height() {
        assert_eq!(submerged_share(0.0, 2.0, -1.0), 0.0);
        assert_eq!(submerged_share(0.0, 2.0, 0.5), SINK_SHARE);
        assert_eq!(submerged_share(0.0, 2.0, 5.0), 1.0);
        assert_eq!(submerged_share(1.0, 1.0, 2.0), 1.0);
        let d = Buoyancy::default();
        assert_eq!(
            (d.lift, d.drag, d.sink_after, d.sink_rate),
            (1.0, 1.0, 5.0, 2.0)
        );
    }

    #[test]
    fn a_fake_prop_is_felt_as_at_most_its_share_of_the_real_body() {
        let fake = FakeMass {
            fake: true,
            to_real: FAKE_TO_REAL,
            to_human: FAKE_TO_HUMAN,
        };
        // A 200 kg planter against a 1,500 kg jeep: 30 kg; against a
        // 32 t tank all of its 200.
        assert!((fake.felt(200.0, 1500.0) - 30.0).abs() < 1e-3);
        assert_eq!(fake.felt(200.0, 32_000.0), 200.0);
        let real = FakeMass {
            fake: false,
            ..fake
        };
        assert_eq!(real.felt(10_000.0, 1500.0), 10_000.0);
        assert_eq!(
            FakeMass {
                to_real: 0.0,
                ..fake
            }
            .felt(50.0, 1500.0),
            0.0
        );
    }

    #[test]
    fn a_crash_hurts_past_the_floor_and_past_one() {
        assert_eq!(crash_damage(4.9, 100.0), 0.0, "under the floor");
        assert_eq!(crash_damage(60.0, 1.0), 0.0, "0.6 is not past 1");
        assert!((crash_damage(60.0, 2.0) - 1.2).abs() < 1e-5);
        assert!((crash_damage(300.0, 2.0) - 6.0).abs() < 1e-4);
        assert_eq!(crash_damage(300.0, 0.0), 0.0, "a cell of nothing");
        assert_eq!(crash_base(4.9), 0.0);
        assert!((crash_base(60.0) - 0.6).abs() < 1e-6);
    }

    #[test]
    fn a_prop_weighs_its_own_mass_else_a_light_or_heavy_default() {
        let planter = PropPhysics {
            mass: Some(200.0),
            heavy: false,
        };
        assert_eq!(planter.kg(), 200.0);
        let chair = PropPhysics {
            mass: None,
            heavy: false,
        };
        assert_eq!(chair.kg(), PROP_KG);
        let dumpster = PropPhysics {
            mass: None,
            heavy: true,
        };
        assert_eq!(dumpster.kg(), HEAVY_KG);
    }
}
