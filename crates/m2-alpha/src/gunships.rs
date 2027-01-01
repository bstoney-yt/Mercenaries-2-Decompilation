//! A pursuit's gunships: the helicopters other than its transport that a
//! faction's pursuit sends after her, flown by the 360's AI pilot
//! ([`m2_engine::heli_pilot::HeliPilot::attack`]) and firing their guns
//! at her.
//!
//! From the 360 code:
//! - Each faction's pursuit table (0x82B7C6F8: the Allies' `114f350c`,
//!   the Chinese `b7e84db6`, the Guerrillas' `a9401062`, the UP's
//!   `fc3059d8`, the Pirates' `171b2ca7`, the Venezuelans' `4d5bf92a`;
//!   columns `When`, `SpawnType`, `Template`, `Threat1..3`) becomes, for
//!   each of her states and kinds of unit, one list a pursuit level: each
//!   row's template its count of times, in the table's order, then
//!   shuffled (0x82237968, 0x82235E70); a unit of that kind takes the
//!   next of its list, round and round (0x82235E08).
//! - An air unit (0x82239DA0, 0x8223ADD0) comes in 350 m from her about
//!   the way she faces (her heading + (0.5 - a random number) x 0.8
//!   rad), 70 m over the ground there (or 5 m over her, if higher),
//!   raised 5 m at a time (up to ten) until a box 15 m about it is clear,
//!   facing her and moving at her at 40 m/s.
//!
//! The alpha's: the shuffle's and the spawn's random numbers are its own
//! (the 360's from its generator, 0x8215E260); its gunships stay till
//! wrecked or the pursuit is over, then fly off (inferred: the 360 keeps
//! its units while its pursuit counts them).

use std::collections::{HashMap, HashSet};

use m2_assets::animation_table::AnimationTable;
use m2_assets::name_hash;
use m2_engine::Physics;
use m2_engine::heli_path::{HeliPath, Progress};
use m2_engine::heli_pilot::{AttackTarget, Gun, HeliPilot, Sight};
use m2_engine::tuning::{FlightTuning, PilotTuning};
use m2_math::glam::{Quat, Vec3};

use crate::scene::ParkedVehicle;

/// The faction tables, by the alpha's faction abbreviations
/// ([`crate::npc::faction_of`]), in the 360's order.
pub const FACTION_TABLES: [(&str, u32); 6] = [
    ("All", 0x114f_350c),
    ("Chi", 0xb7e8_4db6),
    ("Gur", 0xa940_1062),
    ("Oil", 0xfc30_59d8),
    ("Pir", 0x171b_2ca7),
    ("Vza", 0x4d5b_f92a),
];

/// The entities the gunships are placed as (their own range).
pub const FIRST_ENTITY: u32 = 0xfd00_0000;

/// How far from her an air unit comes in, how high over the ground and
/// over her, the step it is raised by and the box kept clear about it,
/// and how fast it comes in, m and m/s (0x8223ADD0, 0x82239DA0).
const FROM: f32 = 350.0;
const OVER_GROUND: f32 = 70.0;
const OVER_HER: f32 = 5.0;
const RAISE: f32 = 5.0;
pub const CLEAR: f32 = 15.0;
const COMING: f32 = 40.0;
/// The 360 lifts the velocity it starts with by this (0x82239DA0).
const COMING_UP: f32 = 8.0;

/// One faction's lists: by her state and kind of unit (their names'
/// hashes), a list a level.
#[derive(Debug, Default)]
pub struct Lists {
    lists: HashMap<(&'static str, u32, u32), [Vec<String>; 3]>,
    next: HashMap<(&'static str, u32, u32, usize), usize>,
}

impl Lists {
    /// The lists from the faction tables (`table(hash)`), each template
    /// named through `names` (a template name's hash to it), shuffled by
    /// `rand` (0..1).
    pub fn build(
        mut table: impl FnMut(u32) -> Option<AnimationTable>,
        names: &HashMap<u32, String>,
        mut rand: impl FnMut() -> f32,
    ) -> Self {
        let mut lists: HashMap<(&'static str, u32, u32), [Vec<String>; 3]> = HashMap::new();
        for (faction, hash) in FACTION_TABLES {
            let Some(t) = table(hash) else {
                continue;
            };
            let col = |n: &str| t.column(n);
            let (Some(when), Some(kind), Some(template)) =
                (col("When"), col("SpawnType"), col("Template"))
            else {
                continue;
            };
            let threat = [col("Threat1"), col("Threat2"), col("Threat3")];
            for r in 0..t.rows() {
                let (Some(w), Some(k), Some(name)) = (
                    t.cell(r, when),
                    t.cell(r, kind),
                    t.cell(r, template).and_then(|h| names.get(&h)),
                ) else {
                    continue;
                };
                let entry = lists.entry((faction, w, k)).or_default();
                for (level, c) in threat.iter().enumerate() {
                    let n = c.and_then(|c| t.cell(r, c)).unwrap_or(0).min(64);
                    for _ in 0..n {
                        entry[level].push(name.clone());
                    }
                }
            }
        }
        // Shuffled: a random key each, sorted by it (0x82235E70).
        for set in lists.values_mut() {
            for list in set.iter_mut() {
                let mut keyed: Vec<(f32, String)> = list.drain(..).map(|n| (rand(), n)).collect();
                keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
                *list = keyed.into_iter().map(|(_, n)| n).collect();
            }
        }
        Self {
            lists,
            next: HashMap::new(),
        }
    }

    /// Whether any were built.
    pub fn is_empty(&self) -> bool {
        self.lists.is_empty()
    }

    /// The next template of `faction`'s list for her state `when` and
    /// kind `kind` (their table names) at `level` (0 to 2), round and
    /// round (0x82235E08).
    pub fn next(
        &mut self,
        faction: &'static str,
        when: &str,
        kind: &str,
        level: usize,
    ) -> Option<String> {
        let key = (faction, name_hash(when), name_hash(kind));
        let list = self.lists.get(&key)?.get(level.min(2))?;
        if list.is_empty() {
            return None;
        }
        let at = self.next.entry((faction, key.1, key.2, level)).or_insert(0);
        let name = list[*at % list.len()].clone();
        *at = (*at + 1) % list.len();
        Some(name)
    }
}

/// Where an air unit comes in for her at `her`, facing `heading`, `r` a
/// random number (0x8223ADD0): `ground` the ground's height at a point,
/// `clear` whether a box `CLEAR` m about a point is clear. `None` if no
/// clear place within ten raises.
pub fn coming_in(
    her: Vec3,
    heading: f32,
    r: f32,
    ground: impl Fn(Vec3) -> Option<f32>,
    clear: impl Fn(Vec3) -> bool,
) -> Option<Vec3> {
    let a = heading + (0.5 - r) * 0.8;
    let at = her + Vec3::new(a.sin(), 0.0, a.cos()) * FROM;
    let mut height = OVER_GROUND;
    let floor = ground(at).unwrap_or(her.y);
    for _ in 0..10 {
        let y = (her.y + OVER_HER).max(floor + height);
        let p = Vec3::new(at.x, y, at.z);
        if clear(p) {
            return Some(p);
        }
        height += RAISE;
    }
    None
}

/// A gunship out.
#[derive(Debug)]
struct Gunship {
    entity: u32,
    faction: &'static str,
    template: String,
    pilot: Option<HeliPilot>,
    /// Where it comes in, moving at her (until its body is put there).
    at: Vec3,
    velocity: Vec3,
    /// Leaving: the pursuit over.
    leaving: bool,
    /// Its watch on her: her record's +0x8C.
    watch: Watch,
    /// Where it last saw her: its idle goal once it has lost her.
    last_seen: Option<Vec3>,
    /// One of the scripts' own, flown for an order ([`crate::orders`]):
    /// by whom, and what they do.
    ordered: Option<(u32, Duty)>,
    /// It has taken off.
    up: bool,
    /// The path its pilot is sent along ([`Duty::Along`]).
    path: Option<HeliPath>,
    /// It stood on the ground when it was taken over.
    grounded: bool,
}

/// A helicopter this near the ground as its pilot takes it over stands on
/// it, metres (invented: the 360 has it stand half a second, 0x822BCDC8,
/// which one the port has just loaded has not).
const STANDS: f32 = 0.5;

/// What an ordered pilot does.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Duty {
    /// Goes at her, as a pursuit's does.
    AtHer,
    /// Goes up to take off.
    Up,
    /// Flies its path ([`m2_engine::heli_path`]).
    Along,
    /// Holds where it is.
    Hold,
    /// Holds this height, metres in the world.
    At(f32),
}

/// How long a pilot has gone without sensing her: her record's +0x8C,
/// which `HeliAttack` reads (0x822B0338 into [`AttackTarget::unseen`]).
/// The record's tick (0x822DE240) adds the think's length; a sensing of
/// her (0x822D5468, 0x822D6030) sets it to 0. Inferred, as for the
/// pursuers' drivers and gunners: sensed is a sight line to her clear,
/// tried once a second (0x822C9250's rate for gunners).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Watch {
    wait: f32,
    sees: bool,
    pub unseen: f32,
}

impl Watch {
    /// One think of `dt`; `look` tries the sight lines when they are due.
    pub fn tick(&mut self, dt: f32, look: impl FnOnce() -> bool) -> f32 {
        self.wait -= dt;
        if self.wait <= 0.0 {
            self.wait = 1.0;
            self.sees = look();
        }
        self.unseen = if self.sees { 0.0 } else { self.unseen + dt };
        self.unseen
    }
}

/// What a gunner aims by ([`Shot::lead`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lead {
    pub velocity: Vec3,
    pub watched: Vec3,
    pub speed: f32,
    pub gravity: f32,
}

/// A pilot's ask of its gun this frame (`HeliAttack`'s fire, 0x822B0578).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shot {
    /// The vehicle (in the scene's) and where it aims.
    pub vehicle: usize,
    pub at: Vec3,
    /// How far its target is.
    pub dist: f32,
    /// On an attack run (its mind's +0x8C timer running): its pauses are
    /// a fifth as long.
    pub run: bool,
    /// The seat whose gun fires (of [`crate::combat::armed_seats`]: 0 the
    /// driver's) and the gun's priority there.
    pub seat: usize,
    pub priority: usize,
    /// A gunner's lead and drop ([`m2_engine::gunner_aim`]), when it aims
    /// so: its target's velocity, what it has seen of it, its round's
    /// speed and gravity scale.
    pub lead: Option<Lead>,
}

/// The gunships out, and where to put each as it loads.
#[derive(Debug, Default)]
pub struct Gunships {
    out: Vec<Gunship>,
    next: u32,
    /// Shots their pilots ask of their guns this frame
    /// ([`crate::combat::Combat::pilot_shots`]).
    pub shots: Vec<Shot>,
    /// Sent so far, for the log's tally.
    pub sent: usize,
    gone: HashSet<u32>,
    /// Those [`leave`](Self::leave) let go, their AI flying still on.
    left: Vec<u32>,
    /// Paths ended since they were last taken: whose goal, and whether it
    /// was done (else it failed).
    ended: Vec<(u32, bool)>,
    /// The faction she passes for in its vehicle
    /// ([`crate::npc::People::disguised_as`]): its pursuit's gunships let her
    /// be while she does. A mind keeps no target the disguise forbids
    /// (0x822E0D68), so `HeliAttack` gives way to `HeliIdle` as when she is
    /// lost ([`lost_her`]). Those flown for the scripts' orders are not
    /// touched: whether an order outranks the disguise is not traced.
    pub disguised_as: Option<&'static str>,
    rng: u32,
}

impl Gunships {
    /// The alpha's random number for a spawn, 0..1.
    pub fn random(&mut self) -> f32 {
        self.rng = self.rng.wrapping_mul(0x0019_660d).wrapping_add(0x3c6e_f35f);
        (self.rng >> 8) as f32 / (1u32 << 24) as f32
    }

    /// Whether the scene's vehicle placed for `entity` is a gunship.
    pub fn owns(&self, entity: u32) -> bool {
        self.out.iter().any(|g| g.entity == entity)
    }

    /// How many `faction` has out.
    pub fn out(&self, faction: &str) -> usize {
        self.out
            .iter()
            .filter(|g| g.faction == faction && !g.leaving)
            .count()
    }

    /// Sends one: `template` of `faction`, coming in at `at` moving at
    /// her; returns the entity it is to be placed as (the caller asks the
    /// scene for it).
    pub fn send(&mut self, faction: &'static str, template: String, at: Vec3, her: Vec3) -> u32 {
        let entity = FIRST_ENTITY + self.next;
        self.next += 1;
        let toward = (her - at).normalize_or_zero();
        self.out.push(Gunship {
            entity,
            faction,
            template,
            pilot: None,
            at,
            velocity: toward * COMING + Vec3::Y * COMING_UP,
            leaving: false,
            watch: Watch::default(),
            last_seen: None,
            ordered: None,
            up: true,
            path: None,
            grounded: false,
        });
        self.sent += 1;
        entity
    }

    /// The scripts' helicopter `guid` is flown by its `pilot` from now on:
    /// `at_her`, or up off the ground to take off. Whether it has taken off.
    pub fn order(&mut self, guid: u32, pilot: u32, label: &str, at_her: bool) -> bool {
        let duty = if at_her { Duty::AtHer } else { Duty::Up };
        if let Some(g) = self.out.iter_mut().find(|g| g.entity == guid) {
            let set_out = matches!((at_her, g.ordered), (false, Some((_, Duty::At(_)))));
            if g.ordered.is_some() && !set_out {
                g.ordered = Some((pilot, duty));
            }
            return g.up;
        }
        eprintln!("gunships: {guid:#x} ({label}) is flown for its pilot's order");
        self.gone.remove(&guid);
        self.out.push(Gunship {
            entity: guid,
            faction: "",
            template: label.to_owned(),
            pilot: None,
            at: Vec3::ZERO,
            velocity: Vec3::ZERO,
            leaving: false,
            watch: Watch::default(),
            last_seen: None,
            ordered: Some((pilot, duty)),
            up: false,
            path: None,
            grounded: false,
        });
        false
    }

    /// `pilot` is sent along `path` in the scripts' helicopter `guid`
    /// (`Ai.Goal` `PathMove`); how it ends: [`take_ended`](Self::take_ended).
    pub fn send_along(&mut self, guid: u32, pilot: u32, label: &str, path: HeliPath) {
        self.order(guid, pilot, label, true);
        // An end of their last one nobody heard of is not this one's.
        self.ended.retain(|e| e.0 != pilot);
        if let Some(g) = self.out.iter_mut().find(|g| g.entity == guid) {
            g.ordered = Some((pilot, Duty::Along));
            g.path = Some(path);
        }
    }

    /// `pilot` has another goal, or none: any path of theirs is left,
    /// nobody told, and their helicopter holds where it is. Whether they
    /// were on one.
    pub fn quit_path(&mut self, pilot: u32) -> bool {
        let mut quit = false;
        for g in &mut self.out {
            if let Some((p, duty)) = &mut g.ordered
                && *p == pilot
                && *duty == Duty::Along
            {
                *duty = Duty::Hold;
                g.path = None;
                quit = true;
            }
        }
        quit
    }

    /// The paths ended since the last call: whose goal each was, and
    /// whether it was done (else it failed).
    pub fn take_ended(&mut self) -> Vec<(u32, bool)> {
        std::mem::take(&mut self.ended)
    }

    /// The order of `pilot` is over: their helicopter holds where it is.
    pub fn hold(&mut self, pilot: u32) {
        for g in &mut self.out {
            if let Some((p, duty)) = &mut g.ordered
                && *p == pilot
                && *duty == Duty::AtHer
            {
                *duty = Duty::Hold;
            }
        }
    }

    /// `guid` is no longer flown for an order.
    pub fn leave(&mut self, guid: u32) {
        let its = |g: &Gunship| g.ordered.is_some() && g.entity == guid;
        for g in self.out.iter().filter(|g| its(g)) {
            if let Some((pilot, Duty::Along)) = g.ordered {
                self.ended.push((pilot, false));
            }
        }
        if self.out.iter().any(its) {
            self.left.push(guid);
            self.out.retain(|g| !its(g));
        }
    }

    /// Those flown for an order whose pilot isn't at the controls any
    /// more (`flies`: pilot, helicopter) fly no further.
    pub fn check_pilots(&mut self, flies: impl Fn(u32, u32) -> bool) {
        let out: Vec<u32> = (self.out.iter())
            .filter(|g| g.ordered.is_some_and(|(p, _)| !flies(p, g.entity)))
            .map(|g| g.entity)
            .collect();
        for g in out {
            self.leave(g);
        }
    }

    /// The pursuit of `faction` is over (or there is none): its gunships
    /// fly off.
    pub fn call_off(&mut self, faction: Option<&str>) {
        for g in &mut self.out {
            if faction.is_none_or(|f| f != g.faction) {
                g.leaving = true;
            }
        }
    }

    /// Flies the gunships for a step of `dt`: each placed in the air
    /// where it comes in as soon as its vehicle has loaded, its pilot then
    /// attacking her (at `her`, moving `her_velocity`) and asking its gun
    /// to fire ([`shots`](Self::shots)); leaving, it flies on 1000 m the
    /// way it heads. With its pilot shot nobody steers it or fires, but for
    /// her if she is in it: it drifts ahead and sinks ([`let_go`]).
    /// Leaving or not, one past the pursuit's leash for a
    /// helicopter (400 m from her, `Pursuer_CheckRange` 0x82236588, run
    /// each pursuit tick whether a pursuit is under way or not) is taken
    /// off the pursuit and removed, but for its slot if she sits in it (body
    /// `hers`; [`crate::pursuers::take_dropped`]).
    #[allow(clippy::too_many_arguments)]
    pub fn fly(
        &mut self,
        physics: &mut Physics,
        vehicles: &mut [ParkedVehicle],
        her: Vec3,
        her_velocity: Vec3,
        hers: Option<m2_engine::VehicleId>,
        mut rand: impl FnMut() -> f32,
        dt: f32,
    ) {
        self.shots.clear();
        let mut drop = Vec::new();
        for g in std::mem::take(&mut self.left) {
            let v = crate::orders::vehicle_index(vehicles, g);
            if let Some(id) = v.and_then(|i| vehicles[i].id) {
                physics.set_ai_pilot(id, false);
            }
        }
        for g in &mut self.out {
            let Some(i) = crate::orders::vehicle_index(vehicles, g.entity) else {
                continue;
            };
            let v = &mut vehicles[i];
            if v.wrecked {
                if let Some((pilot, Duty::Along)) = g.ordered {
                    self.ended.push((pilot, false));
                }
                self.gone.insert(g.entity);
                continue;
            }
            let id = match v.id {
                Some(id) => {
                    if g.pilot.is_none() && g.ordered.is_some() {
                        // One just loaded has not stood its half second.
                        let place = physics.vehicle_transform(id).unwrap_or_default();
                        let at = place.w_axis.truncate();
                        let under = physics.ground_under(id, at);
                        let low = at.y + v.spec.hull.0.y - STANDS;
                        g.grounded = physics.helicopter_airborne(id) == Some(false)
                            || under.is_some_and(|h| low < h);
                        physics.set_ai_pilot(id, true);
                        physics.start_rotor(id);
                        g.pilot = Some(pilot_of(&v.spec));
                    }
                    id
                }
                None if g.ordered.is_some() => continue,
                None => {
                    let toward = (her - g.at).with_y(0.0);
                    let yaw = toward.x.atan2(toward.z);
                    let id = physics.add_vehicle_turned(&v.spec, g.at, Quat::from_rotation_y(yaw));
                    physics.set_ai_pilot(id, true);
                    physics.start_rotor(id);
                    physics.set_vehicle_velocity(id, g.velocity);
                    v.id = Some(id);
                    g.pilot = Some(pilot_of(&v.spec));
                    eprintln!(
                        "gunships: {}'s {} in at {:.0}, {:.0} m from her",
                        g.faction,
                        g.template,
                        g.at,
                        g.at.distance(her)
                    );
                    id
                }
            };
            let Some(pilot) = g.pilot.as_mut() else {
                continue;
            };
            let Some(m) = physics.vehicle_transform(id) else {
                continue;
            };
            let (_, turn, at) = m.to_scale_rotation_translation();
            let d = at.distance(her);
            if g.ordered.is_none()
                && m2_engine::pursuit_units::off_leash(m2_engine::pursuit_units::Kind::Heli, d)
            {
                eprintln!(
                    "gunships: {} {d:.0} m from her, past the helicopter leash: removed",
                    g.template
                );
                drop.push(i);
                continue;
            }
            // Its pilot shot: his mind alone steered it and fired his guns.
            // Ours keeps its leash and its place in the pursuit's count. The
            // 360 does while anyone is aboard; one with nobody in it goes to
            // the waiting list and frees its place (0x82236588, 0x82236F80;
            // `docs/fidelity/gaps/helicopter-pilot-shot.md`). Those flown for
            // an order have their own check
            // ([`check_pilots`](Self::check_pilots)).
            if g.ordered.is_none() && !crate::combat::manned(v, name_hash("seat_driver")) {
                let aboard = hers == Some(id);
                physics.set_ai_pilot(id, !aboard);
                if !aboard {
                    let_go(physics, id);
                }
                continue;
            }
            let velocity = physics.vehicle_velocity(id);
            let ground = physics.ground_under(id, at);
            pilot.airborne = physics.helicopter_airborne(id).unwrap_or(true);
            pilot.sense(at, turn, velocity, ground, dt);
            let grounded = std::mem::take(&mut g.grounded);
            if let Some((who, duty)) = &mut g.ordered
                && *duty != Duty::AtHer
            {
                let stick = match (*duty, g.path.as_mut()) {
                    (Duty::Along, Some(path)) => {
                        let mut sight = Sight {
                            physics,
                            own: id,
                            trees: None,
                        };
                        let leg = path.leg();
                        let (stick, now) = path.think(pilot, v.spec.hull, grounded, &mut sight, dt);
                        if path.leg() != leg {
                            eprintln!(
                                "gunships: {:#x} on its path: {:?}, at {at:.1}",
                                g.entity,
                                path.leg()
                            );
                        }
                        g.up |= pilot.airborne && pilot.clearance >= 10.0;
                        if now != Progress::Flying {
                            eprintln!("gunships: {:#x}'s path: {now:?}, at {at:.1}", g.entity);
                            self.ended.push((*who, now == Progress::Done));
                            *duty = Duty::Hold;
                            g.path = None;
                        }
                        stick
                    }
                    (Duty::Up, _) => {
                        let (stick, up) = pilot.take_off();
                        g.up = up;
                        if up {
                            *duty = Duty::At(at.y);
                        }
                        stick
                    }
                    (Duty::At(height), _) => pilot.hover(height, false),
                    _ => {
                        *duty = Duty::At(at.y);
                        pilot.hover(at.y, false)
                    }
                };
                physics.pilot_helicopter(id, stick);
                continue;
            }
            let size = {
                let (lo, hi) = v.spec.hull;
                (hi.y - lo.y, (hi.x - lo.x).max(hi.z - lo.z))
            };
            // Its sight lines to her, as the pursuers' (0x822C9250):
            // stopping 1 m short, she or her vehicle no block.
            let unseen = g.watch.tick(dt, || {
                let (lo, hi) = v.spec.hull;
                let eye = at + Vec3::Y * ((lo.y + hi.y) * 0.5);
                let half = (hi.x - lo.x).min(hi.z - lo.z) * 0.5;
                m2_engine::gunner_aim::sight_lines(eye, her + Vec3::Y, half, 0.25)
                    .iter()
                    .any(|&(a, b)| {
                        let end = b - (b - a).normalize_or_zero();
                        physics.line_clear(a, end, Some(id))
                    })
            });
            let fooled = g.ordered.is_none() && self.disguised_as == Some(g.faction);
            if unseen == 0.0 && !fooled {
                g.last_seen = Some(her);
            }
            let round_speed = v
                .spec
                .armed
                .iter()
                .find(|m| m.priority == 0)
                .map(|m| m.weapon.ammo.velocity)
                .filter(|s| *s > 0.0);
            let stick = {
                let mut sight = Sight {
                    physics,
                    own: id,
                    trees: None,
                };
                if g.leaving {
                    let ahead = Vec3::new(pilot.heading.sin(), 0.0, pilot.heading.cos());
                    pilot.fly_round_to(at + ahead * 1000.0, 1.0, true, true, size, &mut sight, dt)
                } else if fooled || lost_her(unseen) {
                    // No target: the planner's one task left for a pilot
                    // at the controls is `HeliIdle` (goal 54); it goes to
                    // where it last saw her and hovers there.
                    // Fooled by her disguise, to where it last had her as its
                    // target (inferred).
                    let goal = g.last_seen.unwrap_or(at);
                    pilot.idle(goal, None, None, &mut rand, dt)
                } else {
                    let target = AttackTarget {
                        at: her,
                        velocity: her_velocity,
                        unseen,
                        round_speed,
                    };
                    let (stick, gun) = pilot.attack(&target, size, &mut sight, rand(), dt);
                    if let Gun::Fire(p) = gun {
                        self.shots.push(Shot {
                            vehicle: i,
                            at: p,
                            dist: (her - pilot.at).length(),
                            run: pilot.run_fire > 0.0,
                            seat: 0,
                            priority: 0,
                            lead: None,
                        });
                    }
                    stick
                }
            };
            physics.pilot_helicopter(id, stick);
        }
        let gone = &self.gone;
        self.out.retain(|g| !gone.contains(&g.entity));
        let dropped: HashSet<u32> = drop
            .iter()
            .filter_map(|&i| vehicles[i].spot.map(|(e, _, _)| e))
            .collect();
        self.out.retain(|g| !dropped.contains(&g.entity));
        crate::pursuers::take_dropped(physics, vehicles, &drop, hers);
    }
}

/// Leaves the gunship `id` with nobody at its stick. From the 360 code:
/// the tasks that steer a helicopter and fire its pilot's guns go on only
/// for a mind in his kind of seat (0x822B1250, 0x822AF0E0, 0x822AEDB8); his
/// way out of it zeroes the climb, turn, ahead and sideways inputs
/// (0x8229EA68, 0x8218C018); and with no driver (0x8218C370) the physics
/// pushes the stick ahead, sideways and down (0x821A1DC0, which
/// [`Physics::set_driver`] turns on). Its handling stays the AI's: a
/// player aboard alone changes that (0x8218BF90, 0x8218C1F0). Inferred:
/// that this starts at the shot, where the 360's pilot holds the seat until
/// his death's clip is over.
fn let_go(physics: &mut Physics, id: m2_engine::VehicleId) {
    physics.set_driver(id, None);
    physics.drive(id, crate::game::driverless_controls());
    physics.strafe(id, 0.0);
    physics.fly(id, 0.0);
}

/// A pilot for `spec`, by its own tuning.
fn pilot_of(spec: &m2_engine::VehicleSpec) -> HeliPilot {
    let t = &spec.tuning;
    let flight = t.flight_ai.or(t.flight).unwrap_or(FlightTuning::DEFAULT);
    HeliPilot::new(t.pilot.unwrap_or(PilotTuning::DEFAULT), &flight)
}

/// Whether a pilot has lost her: her record, unrefreshed for its lifetime
/// ([`m2_engine::ai_sense::RECORD_LIFETIME`], 30 s), is gone, so its mind
/// has no target and `HeliAttack` (which needs one, condition 44) gives
/// way to `HeliIdle` (conditions 6, 7, 10; goal 54; `ai-planner.md`).
/// Inferred: the pilot's record of her lasts as a soldier's does.
pub fn lost_her(unseen: f32) -> bool {
    unseen >= m2_engine::ai_sense::RECORD_LIFETIME
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_math::glam::Mat4;

    /// A pursuit's gunship past its leash leaves its slot and the world.
    #[test]
    fn a_pursuits_gunship_off_its_leash_leaves_its_slot() {
        let entity = crate::pursuers::FIRST_ENTITY + 1;
        let after = |far: f32| {
            let mut g = Gunships::default();
            g.order(entity, 1, "Mi-35", true);
            // A pursuit's, not flown for an order.
            g.out[0].ordered = None;
            let mut physics = Physics::new();
            let mut v = crate::scene::tests::parked(Some(entity), None);
            let id = physics.add_vehicle(&v.spec, Vec3::ZERO, 0.0);
            v.id = Some(id);
            g.out[0].pilot = Some(pilot_of(&v.spec));
            let mut vehicles = [v];
            let her = Vec3::X * far;
            g.fly(
                &mut physics,
                &mut vehicles,
                her,
                Vec3::ZERO,
                None,
                || 0.5,
                0.1,
            );
            (vehicles[0].gone, physics.vehicle_transform(id).is_some())
        };
        assert_eq!(after(100.0), (false, true));
        assert_eq!(after(5000.0), (true, false));
    }

    /// A pursuit's gunship lets her be while she passes for its faction, as
    /// if it had lost her, and attacks again after; one of another faction,
    /// or flown for the scripts' order, is not fooled.
    #[test]
    fn a_pursuits_gunship_lets_her_be_while_she_passes_for_its_faction() {
        let entity = FIRST_ENTITY;
        let mut physics = Physics::new();
        let mut g = Gunships::default();
        let from = Vec3::new(0.0, 40.0, 0.0);
        assert_eq!(g.send("Vza", "x".into(), from, Vec3::Z), entity);
        let mut v = crate::scene::tests::parked(Some(entity), None);
        v.crew = vec![("seat_driver".into(), "VZ Soldier".into())];
        let id = physics.add_vehicle(&v.spec, from, 0.0);
        v.id = Some(id);
        g.out[0].pilot = Some(pilot_of(&v.spec));
        let mut vehicles = [v];
        // Shots asked for in 20 s, and where it has her after.
        let mut run = |g: &mut Gunships, disguised_as, her: Vec3| {
            g.disguised_as = disguised_as;
            let mut shots = 0;
            for _ in 0..200 {
                let still = Vec3::ZERO;
                g.fly(&mut physics, &mut vehicles, her, still, None, || 0.5, 0.1);
                shots += g.shots.len();
            }
            (shots, g.out[0].last_seen)
        };
        let (a, b) = (Vec3::new(0.0, 0.0, 100.0), Vec3::new(5.0, 0.0, 100.0));
        let (shots, last) = run(&mut g, None, a);
        assert!(shots > 0 && last == Some(a), "{shots}");
        assert_eq!(run(&mut g, Some("Vza"), b), (0, Some(a)));
        assert!(!g.out[0].leaving && g.out("Vza") == 1);
        let (shots, last) = run(&mut g, None, b);
        assert!(shots > 0 && last == Some(b), "{shots}");
        assert!(run(&mut g, Some("Chi"), a).0 > 0);
        g.out[0].ordered = Some((1, Duty::AtHer));
        assert!(run(&mut g, Some("Vza"), a).0 > 0);
    }

    const DT: f32 = 1.0 / 60.0;

    /// A pursuit's helicopter sent at her (at the origin) over a flat
    /// field, its pilot and its gunner aboard.
    struct Chase {
        g: Gunships,
        physics: Physics,
        vehicles: [ParkedVehicle; 1],
        /// Whether she is in it.
        hers: bool,
    }

    impl Chase {
        fn new() -> Self {
            let mut g = Gunships::default();
            let from = Vec3::new(0.0, 60.0, 150.0);
            let entity = g.send("Vza", "Alouette3".into(), from, Vec3::ZERO);
            let mut v = crate::combat::tests::gunship(0.0);
            v.spot = Some((entity, from, 0.0));
            // Slower with an AI's handling than with its own.
            let slow = FlightTuning {
                climb: FlightTuning::DEFAULT.climb * 0.5,
                forward: FlightTuning::DEFAULT.forward * 0.5,
                ..FlightTuning::DEFAULT
            };
            v.spec.tuning.flight = Some(FlightTuning::DEFAULT);
            v.spec.tuning.flight_ai = Some(slow);
            v.crew = ["seat_driver", "seat_gunner"]
                .map(|s| (s.to_owned(), "VZ Soldier".to_owned()))
                .to_vec();
            Self {
                g,
                physics: crate::npc::tests::ground(),
                vehicles: [v],
                hers: false,
            }
        }

        /// One step of its pilot, the shots he asks for.
        fn fly(&mut self) -> usize {
            let hers = self.vehicles[0].id.filter(|_| self.hers);
            let (her, still) = (Vec3::ZERO, Vec3::ZERO);
            let all = &mut self.vehicles;
            (self.g).fly(&mut self.physics, all, her, still, hers, || 0.5, DT);
            self.g.shots.len()
        }

        /// Flies it for `ticks`; the shots asked for.
        fn run(&mut self, ticks: usize) -> usize {
            let mut shots = 0;
            for _ in 0..ticks {
                shots += self.fly();
                self.physics.step(DT);
            }
            shots
        }

        fn empty(&mut self, seat: &str) {
            self.vehicles[0].crew.retain(|(s, _)| s != seat);
        }

        fn id(&self) -> m2_engine::VehicleId {
            self.vehicles[0].id.unwrap()
        }

        fn place(&self) -> Mat4 {
            self.physics.vehicle_transform(self.id()).unwrap()
        }
    }

    // From the 360 code: a pursuit's helicopter is steered and its pilot's
    // guns fired by his mind alone (0x822B1250, 0x822AF0E0, 0x822AEDB8: only
    // in his kind of seat); his way out of it zeroes the four inputs
    // (0x8229EA68, 0x8218C018), and with no driver the stick is pushed
    // ahead, sideways and down (0x821A1DC0, 0x8218C370). It keeps the AI's
    // handling, no player being aboard (0x8218BF90, 0x8218C1F0).
    #[test]
    fn a_gunship_whose_pilot_is_shot_falls_silent_and_sinks() {
        let (mut ours, mut free) = (Chase::new(), Chase::new());
        assert!(ours.run(900) > 0, "its pilot never fired");
        free.run(900);
        assert_eq!(ours.place(), free.place(), "the same flight so far");
        ours.empty("seat_driver");
        let from = ours.place().w_axis.y;
        for tick in 0..240 {
            assert_eq!(ours.fly(), 0, "nobody fires, tick {tick}");
            ours.physics.step(DT);
            // The same one with its stick let go and nobody at it.
            let id = free.id();
            free.physics.set_driver(id, None);
            free.physics.drive(id, Default::default());
            free.physics.strafe(id, 0.0);
            free.physics.fly(id, 0.0);
            free.physics.step(DT);
            assert_eq!(ours.place(), free.place(), "tick {tick}");
        }
        let (m, v) = (ours.place(), ours.physics.vehicle_velocity(ours.id()));
        assert!(m.w_axis.y < from - 2.0, "from {from} m to {}", m.w_axis.y);
        assert!(v.y < -0.5 && v.with_y(0.0).length() > 0.5, "{v}");
        // Still one of the pursuit's, its gunner being aboard (0x82236588).
        assert_eq!(ours.g.out("Vza"), 1);
    }

    /// Nothing changes with its pilot alive: shot, the gunner beside him
    /// neither stops its guns nor moves it.
    #[test]
    fn a_gunship_flies_and_fires_on_without_its_gunner() {
        let (mut whole, mut short) = (Chase::new(), Chase::new());
        whole.run(300);
        short.run(300);
        short.empty("seat_gunner");
        let (a, b) = (whole.run(900), short.run(900));
        assert!(a > 0 && a == b, "{a} shots with him, {b} without");
        assert_eq!(whole.place(), short.place());
        assert!(short.place().w_axis.y > 10.0, "it stays up");
    }

    /// With her at its controls they are hers: it climbs as she asks, on its
    /// own handling, as with a player aboard (0x8218BF90, 0x8218C1F0).
    #[test]
    fn a_gunship_she_flies_is_left_to_her() {
        let (mut ours, mut free) = (Chase::new(), Chase::new());
        ours.run(300);
        free.run(300);
        ours.vehicles[0].crew.clear();
        ours.hers = true;
        let from = ours.place().w_axis.y;
        for tick in 0..120 {
            for c in [&mut ours, &mut free] {
                let (id, p) = (c.id(), &mut c.physics);
                p.set_driver(id, Some(m2_engine::Driver::Player));
                p.drive(id, Default::default());
                p.strafe(id, 0.0);
                p.fly(id, 1.0);
            }
            assert_eq!(ours.fly(), 0);
            let id = free.id();
            free.physics.set_ai_pilot(id, false);
            ours.physics.step(DT);
            free.physics.step(DT);
            assert_eq!(ours.place(), free.place(), "tick {tick}");
        }
        assert!(ours.place().w_axis.y > from + 2.0);
        // Out of it again, nobody has it: an empty one's AI handling.
        ours.hers = false;
        for _ in 0..240 {
            assert_eq!(ours.fly(), 0);
            ours.physics.step(DT);
        }
        assert!(ours.physics.vehicle_velocity(ours.id()).y < -0.5);
    }

    /// JetCon001's attack helicopter: the scripts' own, flown at her for
    /// its pilot's order, holding once that is over, and nobody's once he
    /// is out of it. It counts as none of a faction's gunships.
    #[test]
    fn the_scripts_helicopter_is_flown_for_its_pilots_order() {
        let mut g = Gunships::default();
        assert!(!g.order(9, 1, "Mi-35", true));
        assert!(g.owns(9));
        assert_eq!(g.out[0].ordered, Some((1, Duty::AtHer)));
        assert_eq!((g.out.len(), g.sent), (1, 0));
        g.hold(1);
        assert_eq!(g.out[0].ordered, Some((1, Duty::Hold)));
        g.check_pilots(|pilot, copter| (pilot, copter) == (1, 9));
        assert!(g.owns(9));
        g.check_pilots(|_, _| false);
        assert!(!g.owns(9));
        assert_eq!(g.left, [9]);
        // Up once for a take-off, then held: told again, it stays up.
        g.order(9, 1, "Mi-35", false);
        assert_eq!(g.out[0].ordered, Some((1, Duty::Up)));
        g.out[0].ordered = Some((1, Duty::At(30.0)));
        g.order(9, 1, "Mi-35", false);
        assert_eq!(g.out[0].ordered, Some((1, Duty::At(30.0))));
    }

    /// A pilot out of the helicopter whose path they flew has failed it,
    /// once; one given her as a goal instead has not.
    #[test]
    fn a_pilot_who_leaves_their_helicopter_fails_its_path() {
        let ends = [Vec3::ZERO, Vec3::Z * 50.0];
        let path = || HeliPath::new(&ends, &ends, Default::default(), None, 0.0).unwrap();
        let mut g = Gunships::default();
        g.send_along(9, 1, "Mi-35", path());
        assert_eq!(g.out[0].ordered, Some((1, Duty::Along)));
        g.check_pilots(|_, _| false);
        assert_eq!(g.take_ended(), [(1, false)]);
        assert!(g.take_ended().is_empty() && !g.owns(9));
        g.send_along(9, 1, "Mi-35", path());
        assert!(g.quit_path(1));
        g.order(9, 1, "Mi-35", true);
        assert_eq!(g.out[0].ordered, Some((1, Duty::AtHer)));
        assert!(g.out[0].path.is_none() && g.take_ended().is_empty());
    }

    #[test]
    fn a_pilot_that_has_not_seen_her_for_30_s_idles() {
        assert!(!lost_her(29.9));
        assert!(lost_her(30.0));
        let mut w = Watch::default();
        let mut t = 0.0;
        for _ in 0..301 {
            t = w.tick(0.1, || false);
        }
        assert!(lost_her(t));
        // Seen again at its next look: back on her.
        let mut back = t;
        for _ in 0..11 {
            back = w.tick(0.1, || true);
        }
        assert!(!lost_her(back));
    }

    // Her record's +0x8C: looked for once a second, 0 while a look found
    // her, counting up by the think while none has.
    #[test]
    fn a_pilot_counts_the_time_since_it_last_saw_her() {
        let mut w = Watch::default();
        let see = |seen: bool| move || seen;
        assert_eq!(w.tick(0.1, see(true)), 0.0);
        // Not due again for a second: still seen, though she has gone.
        for _ in 0..9 {
            assert_eq!(w.tick(0.1, || panic!("looked early")), 0.0);
        }
        let mut t = w.tick(0.1, see(false));
        assert!((t - 0.1).abs() < 1e-6);
        for _ in 0..9 {
            t = w.tick(0.1, || panic!("looked early"));
        }
        assert!((t - 1.0).abs() < 1e-5);
        assert_eq!(w.tick(0.1, see(true)), 0.0);
    }

    // A list is taken round and round (0x82235E08), by level.
    #[test]
    fn a_list_is_taken_round_and_round() {
        let mut l = Lists::default();
        l.lists.insert(
            ("Vza", name_hash("OffRoad"), name_hash("Helicopter")),
            [vec!["A".into()], vec!["B".into(), "C".into()], vec![]],
        );
        let mut next = || l.next("Vza", "OffRoad", "Helicopter", 1);
        assert_eq!(
            [next(), next(), next()],
            [Some("B".into()), Some("C".into()), Some("B".into())]
        );
        assert_eq!(l.next("Vza", "OffRoad", "Helicopter", 2), None);
        assert_eq!(l.next("Vza", "OffRoad", "Helicopter", 0), Some("A".into()));
    }

    // An air unit comes in 350 m off about the way she faces, 70 m over
    // the ground there, raised till clear.
    #[test]
    fn it_comes_in_ahead_of_her_70_m_up() {
        let her = Vec3::new(0.0, 10.0, 0.0);
        let p = coming_in(her, 0.0, 0.5, |_| Some(0.0), |_| true).unwrap();
        assert!((p - Vec3::new(0.0, 70.0, 350.0)).length() < 1e-3, "{p}");
        let p = coming_in(her, 0.0, 0.5, |_| Some(0.0), |p| p.y > 80.0).unwrap();
        assert!((p.y - 85.0).abs() < 1e-3, "{p}");
        assert!(coming_in(her, 0.0, 0.5, |_| Some(0.0), |_| false).is_none());
    }
}
