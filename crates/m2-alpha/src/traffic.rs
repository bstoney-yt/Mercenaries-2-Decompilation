//! The island's traffic, as its layers place it: each vehicle spawner
//! ([`TrafficPoint`]) in a layer that is in (a state layer, or a static
//! sub-layer the game loaded: `layers_static` holds many, and the game
//! loads only some) spawns a vehicle from its list while the player is
//! within its radius, again `SecondsPerCycle` after the last one
//! is wrecked, unless it sends one only. A vehicle with a patrol path drives it; one without stands
//! where its spawner is (the roadblocks' gun trucks). The player can take
//! any of them over.
//!
//! **How many.** From the 360 code (docs/fidelity/spawners.md): no limit
//! on the vehicles out was found, only on the *live spawners*. One is live
//! while its owner is awake (1.2 x its `Distance`, 7 m more to sleep;
//! `Spawners_FrameStep` 0x82243BB0), and the people's and the vehicles'
//! share one pool of 256 in four lists (`Spawner_PoolInit` 0x82241D60,
//! [`SPAWNER_CAPS`]), 33 at most of `SpawnerType` 6
//! (`Spawner_StartRoadVehicle` 0x82244D40; inferred: counted in the
//! free-standing list too). So what stands far off never holds the place of
//! what is near. A spawner starts only by the start test the people's do
//! (`Spawner_StartTest` 0x82241C38, [`crate::npc::spawner_starts`]).
//!
//! **Invented** (the port's own): spawners start nearest first (the 360
//! takes them as their owners wake); at most [`MOST_LOADING`] vehicles
//! are read from disc at once, nearest first; and one left alone past
//! [`TAKEN_BEYOND`] with its spawner's owner asleep is taken away, so
//! they don't pile up over a session (the 360 takes those that joined
//! traffic, field 108, at 160 m, `Population_KeepTest` 0x82263318 kind 1;
//! what becomes of the rest isn't traced).
//!
//! A patrol drives as the 360's `MindPathMove` (0x822B4538) has its
//! drivers do: a car by 0x822AC008, a tank by 0x822B5B98, a boat by
//! 0x822A7C30, toward the point the path follower looks ahead to
//! (0x822E2770), at their speeds for its speed factor
//! ([`m2_engine::path_move`]); nothing makes it stop for what is ahead
//! (`CarMove`, 0x822AC458, has no such check). Inferred: `Haste` is that
//! factor. Invented: a waypoint is passed within [`ARRIVE`]; at an open
//! path's end it parks (the 360 ends the move by the request's flags, not
//! traced for patrols).
//!
//! A car or a tank a layer places with a patrol of its own
//! ([`m2_engine::world::VehiclePatrol`]) drives that path the same way
//! while it has a driver aboard. It is put out by the layers or the
//! scripts, never here. Once the scripts order its driver to go somewhere,
//! to stop or to idle, or clear their goals, its patrol is over for good
//! ([`Traffic::take_orders`]; the port's own rule: whether the 360's goes
//! back to it isn't traced). What each of the scripts' vehicles is ordered
//! to do is logged as it comes into play, and again when a driver comes or
//! goes or the scripts take it over ([`Traffic::order`]). Asleep to the
//! scripts it stands ([`Traffic::asleep`]).
//!
//! Each spawner has one vehicle out at a time. A vehicle the player takes
//! over is still that one, from the 360 code (`Spawner_OccupantGone`
//! 0x82243320, [`m2_engine::spawner_look`]): nothing more is sent while it
//! is out, until it is as far as the leash (field 56) from the spawner,
//! which lets it go, and then `SecondsPerCycle` on. One a `TrafficSpawner`
//! (field 108) sent is never let go. `SpawnerType` 2 and 5 send once: used
//! up with their first vehicle (`Spawner_DeactivateRoll` 0x82241F10), they
//! send no other, whatever becomes of it (`SpawnerB_Update` 0x82240FC8),
//! until they start afresh ([`Traffic::wake`]). A wreck frees the others.
//! Inferred: the leash's distance is taken in three dimensions. The port's
//! own: the leash is only run on a vehicle the player has driven.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use m2_engine::car_driver::{CarDriver, CarInputs, CarState};
use m2_engine::path_follower::{self, Follower};
use m2_engine::path_move::Mover;
use m2_engine::population::hibernation_awake;
use m2_engine::spawner_look::{NO_LEASH, in_radius};
use m2_engine::world::{TrafficPoint, VehiclePatrol};
use m2_engine::{Catalogue, Driver, Physics, VehicleControls, VehicleId, WorldIndex};
use m2_engine::{path_search, tank_attack};
use m2_math::glam::{Vec2, Vec3};

use crate::npc::{SPAWNER_CAPS, SPAWNER_POOL, spawner_list};
use crate::roads::{CREEP, STOOD};
use crate::scene::{ParkedVehicle, Scene};
use crate::spawn_log::SpawnLog;

/// The most vehicles being read for the spawners at once (invented: a
/// place's spawners all start together, each read on a thread of its own).
const MOST_LOADING: usize = 8;
/// The most live spawners of `SpawnerType` 6 (0x82244D40).
const MOST_ROAD_SPAWNERS: usize = 33;
/// A spawner's vehicle left alone goes this far from her, metres, once
/// its spawner's owner sleeps (invented for these; the 360's own distance
/// for road traffic, 0x82263318 kind 3).
const TAKEN_BEYOND: f32 = m2_engine::road_population::KEEP_FAR;
/// A waypoint is reached this near, metres.
const ARRIVE: f32 = 7.0;
/// A path whose ends are this near is driven round and round.
const CLOSED: f32 = 20.0;
/// A boat on its patrol: the speed its path move asks, m/s a unit of its
/// speed factor (40 x the AI's +0x7EC, [`BOAT_SPEED_FACTOR`]), and the
/// least reference speed its controller slows into turns by, m/s (the 360
/// code, 0x822A7C30, research notes section 27).
const BOAT_PATROL_SPEED: f32 = 40.0;
/// The AI's path-move speed factor when its move asks none (the 360 AI's
/// +0x7EC, 0.4 from its set-up 0x822BDAD0; a move's own speed above 0
/// replaces it: the patrol's `Haste`, from the 360 code,
/// [`m2_engine::path_move`]).
const BOAT_SPEED_FACTOR: f32 = 0.4;
const BOAT_REFERENCE_SPEED: f32 = 25.0;
/// A vehicle not loaded after this many seconds never will be.
const GIVE_UP: f32 = 30.0;

/// How many spawners [`Traffic::nearest_road`] turned away, by why: no
/// route (it stands), nothing on its list, its layer not in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RoadRejects {
    pub standing: usize,
    pub nothing_listed: usize,
    pub layer_out: usize,
}

#[derive(Debug, Default)]
pub struct Traffic {
    /// Spawners by entity, once the island is indexed.
    points: HashMap<u32, TrafficPoint>,
    /// The patrols of the cars and tanks the layers place, by entity.
    patrols: HashMap<u32, VehiclePatrol>,
    /// The body each of those last drove with: another one (its layer
    /// loaded again) sets out afresh.
    bodies: HashMap<u32, VehicleId>,
    /// The placed vehicles whose driver the scripts have given orders: off
    /// their patrol.
    scripted: HashSet<u32>,
    /// Those of [`scripted`](Self::scripted) that have driven their patrol:
    /// to be parked unless a move of the scripts' drives them this tick
    /// ([`park_ordered`](Self::park_ordered)).
    to_park: Vec<VehicleId>,
    /// The scripts' vehicles asleep to them ([`sleep`](Self::sleep)).
    sleeping: HashSet<u32>,
    /// The scripts' vehicles whose order has been logged: whether each then
    /// had a driver and was under the scripts' orders.
    told: HashMap<VehicleId, (bool, bool)>,
    indexed: bool,
    /// Per spawner: seconds before it may spawn again.
    wait: HashMap<u32, f32>,
    /// Spawners whose vehicle is loading, with the seconds it has taken
    /// and how many had arrived for it when it asked.
    loading: HashMap<u32, (f32, u32)>,
    /// Spawners whose vehicle never loaded: they are left be.
    failed: HashSet<u32>,
    /// Spawners that send once and have sent (the 360's state 5): they send
    /// no other until they start afresh.
    used_up: HashSet<u32>,
    /// Per spawner: the waypoint its vehicle drives to, and whether it
    /// has finished an open path.
    next: HashMap<u32, (usize, bool)>,
    /// The vehicles the player has driven: hers now, not driven for her.
    /// By body, so the spawner's next one is not taken for hers.
    taken: HashSet<VehicleId>,
    /// Those of hers past their spawner's leash: no longer its own.
    let_go: HashSet<VehicleId>,
    /// Per spawner: its car's driver and what its input holds
    /// ([`m2_engine::car_driver`]).
    drivers: HashMap<u32, (CarDriver, CarInputs)>,
    /// Each patrol's path follower, with the point it was started for.
    followers: HashMap<u32, (usize, Follower)>,
    /// For how long each patrol's car has stood, seconds, and where, for the
    /// log ([`Self::stood`]).
    standing: HashMap<u32, (f32, Vec3)>,
    /// What [`Self::stood`] said.
    #[cfg(test)]
    told_stood: Vec<String>,
    /// The spawners whose owner is awake and whose layer is in.
    awake: HashSet<u32>,
    /// The live ones of those, each with its list of the pool.
    live: HashMap<u32, usize>,
    /// Those that stopped since last asked
    /// ([`People::forget_rolls`](crate::npc::People::forget_rolls)).
    slept: Vec<u32>,
    /// Spawners whose vehicle was taken away: its slot waits for the next.
    resting: HashSet<u32>,
    /// What each asked for, had made, and why nothing is out.
    log: SpawnLog,
    rng: u32,
}

/// What a look at the spawners goes by besides the vehicles.
struct Around<'a> {
    /// Whether a layer (a state layer, or a static sub-layer) is in.
    layer_in: &'a dyn Fn(Option<u32>) -> bool,
    /// Whether the data or the scripts hold a spawner off.
    held: &'a dyn Fn(u32) -> bool,
    /// The people's live spawners in each list of the pool.
    others: [usize; 4],
    /// Whether vehicle `i` is in use: not to be taken away.
    busy: &'a dyn Fn(usize) -> bool,
}

impl Traffic {
    /// A load begins ([`crate::game::Game::reset_for_load`]): the log says
    /// again where each spawner stands ([`SpawnLog::tell_again`]).
    pub fn tell_again(&mut self) {
        self.log.tell_again();
    }

    /// Whether a vehicle placed for `entity` is traffic.
    pub fn owns(&self, entity: u32) -> bool {
        self.points.contains_key(&entity)
    }

    /// Whether the vehicles for `entity` are sent by a live spawner, not a
    /// layer's own boat standing on its patrol.
    pub fn sends(&self, entity: u32) -> bool {
        self.points.get(&entity).is_some_and(|t| !t.placed)
    }

    fn index(&mut self, index: &WorldIndex) {
        if self.indexed {
            return;
        }
        self.indexed = true;
        self.points = index
            .traffic
            .iter()
            .map(|t| (t.entity, t.clone()))
            .collect();
        self.patrols = index.vehicle_patrols.clone();
        self.rng = 0x9e37_79b9;
        eprintln!(
            "traffic: {} spawners ({} with a path); {} placed cars and tanks with a patrol of \
             their own ({} with a path)",
            self.points.len(),
            self.points.values().filter(|t| t.route.len() >= 2).count(),
            self.patrols.len(),
            self.patrols.values().filter(|p| p.route.len() >= 2).count()
        );
    }

    fn roll(&mut self) -> f32 {
        // xorshift32
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        (x >> 8) as f32 / (1u32 << 24) as f32
    }

    /// Whether `entity`'s vehicle was taken away and its next hasn't come
    /// (not to be put back where it stood).
    pub fn resting(&self, entity: u32) -> bool {
        self.resting.contains(&entity)
    }

    /// The live spawners in each list of the 360's pool.
    fn pool(&self) -> [usize; 4] {
        let mut n = [0; 4];
        for &k in self.live.values() {
            n[k] += 1;
        }
        n
    }

    /// Spawns what is due near `focus`, and takes away what was left
    /// behind; `busy` says whether vehicle `i` is in use.
    pub fn spawn(&mut self, scene: &mut Scene, focus: Vec3, busy: impl Fn(usize) -> bool, dt: f32) {
        let (Some(world), Some(catalogue)) = (&scene.world, &scene.catalogue) else {
            return;
        };
        self.index(&world.index);
        let people = &scene.people;
        let mut sent = Vec::new();
        let gone = self.pass(
            &scene.vehicles,
            |e| scene.world_loads.get(&e).copied().unwrap_or(0),
            |id| {
                world
                    .physics
                    .vehicle_transform(id)
                    .map(|m| m.w_axis.truncate())
            },
            focus,
            &Around {
                layer_in: &|l| people.layer_in(l),
                held: &|e| people.spawner_held(e),
                others: people.spawner_pool(),
                busy: &busy,
            },
            dt,
            |entity, t, name| {
                let models = models(name, world, catalogue);
                if models.is_empty() {
                    return false;
                }
                let (at, forward) = start_of(t);
                let crew = world.index.template_db.crew(name);
                eprintln!(
                    "traffic {entity:#x} ({}): {name} as {} at ({:.0}, {:.0}, {:.0}), crew {crew:?}",
                    t.name, models[0].label, at.x, at.y, at.z
                );
                scene.load_world_vehicle(entity, at, forward.x.atan2(forward.z), crew, models);
                sent.push(entity);
                true
            },
        );
        // A live spawner's come up over their time (`Spawner_SpawnOne`
        // 0x82243CA0 asks for it); a layer's own boat stands there whole.
        for e in sent.into_iter().filter(|&e| self.sends(e)) {
            scene.spawn_fades.ask(e);
        }
        for line in self.log.report("vehicle", dt) {
            eprintln!("{line}");
        }
        if let Some(world) = &mut scene.world {
            take_away(&mut scene.vehicles, &mut world.physics, gone);
        }
        scene.people.vehicle_pool = self.pool();
        scene.people.forget_rolls(&std::mem::take(&mut self.slept));
    }

    /// One look at every spawner: what became of the vehicles it has
    /// sent, and which spawners ask for one now. `loads` is how many
    /// vehicles have arrived for a spawner, `place` where a vehicle is,
    /// and `request` asks for one of a name (false: it has no model).
    /// Returns the vehicles to take away.
    #[allow(clippy::too_many_arguments)]
    fn pass(
        &mut self,
        vehicles: &[ParkedVehicle],
        loads: impl Fn(u32) -> u32,
        place: impl Fn(VehicleId) -> Option<Vec3>,
        focus: Vec3,
        around: &Around<'_>,
        dt: f32,
        mut request: impl FnMut(u32, &TrafficPoint, &str) -> bool,
    ) -> Vec<usize> {
        for w in self.wait.values_mut() {
            *w -= dt;
        }
        // A load that never comes (no drivable model) gives its place up.
        for (t, _) in self.loading.values_mut() {
            *t += dt;
        }
        let stuck: Vec<u32> = self
            .loading
            .iter()
            .filter(|&(_, &(t, _))| t > GIVE_UP)
            .map(|(&e, _)| e)
            .collect();
        for e in stuck {
            self.loading.remove(&e);
            self.failed.insert(e);
            eprintln!("traffic {e:#x}: its vehicle never loaded; left be");
        }
        // What was asked for has come.
        self.loading.retain(|&e, &mut (_, before)| {
            let coming = loads(e) <= before;
            if !coming {
                self.log.made(e);
                self.resting.remove(&e);
            }
            coming
        });
        self.wake(focus, around.layer_in);
        // The spawners whose vehicle is out; a wreck frees its spawner
        // (one that sends once is used up all the same).
        let mut out: HashSet<u32> = HashSet::new();
        let mut gone = Vec::new();
        for (i, v) in vehicles.iter().enumerate() {
            // Its own, or one of the scripts' that is one of its placed
            // patrol boats (loaded for them first).
            if let Some(e) = v.spot.map(|(e, _, _)| e).or(v.guid)
                && let Some(point) = self.points.get(&e)
            {
                // Hers and let go, or a slot whose vehicle was taken away.
                if v.id
                    .map_or(self.resting.contains(&e), |id| self.let_go.contains(&id))
                {
                    continue;
                }
                let cycle = point.spawner.seconds_per_cycle;
                let hers = v.id.filter(|id| self.taken.contains(id));
                if v.wrecked {
                    self.wait.entry(e).or_insert(cycle);
                } else if let Some(id) = hers
                    && place(id).is_some_and(|at| past_leash(point, at))
                {
                    self.let_go.insert(id);
                    self.wait.insert(e, cycle);
                    eprintln!("traffic {e:#x}: hers is past its leash: let go");
                } else if let Some(id) = v.id
                    && gone.len() < m2_engine::road_population::MOST_TAKEN
                    && !point.placed
                    && !self.awake.contains(&e)
                    && v.guid.is_none()
                    && hers.is_none()
                    && !(around.busy)(i)
                    && place(id).is_some_and(|at| flat(at - focus).length() > TAKEN_BEYOND)
                {
                    gone.push(i);
                    self.resting.insert(e);
                } else {
                    out.insert(e);
                }
            }
        }
        let mut running = self.pool();
        for (n, others) in running.iter_mut().zip(around.others) {
            *n += others;
        }
        let mut road = self
            .live
            .keys()
            .filter(|e| self.points[e].spawner.kind == 6)
            .count();
        let mut near: Vec<(f32, u32)> = self
            .awake
            .iter()
            .map(|&e| (flat(self.points[&e].position - focus).length(), e))
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        for (d, entity) in near {
            let why = 'why: {
                let t = &self.points[&entity];
                let rules = &t.spawner;
                if !t.placed {
                    if (around.held)(entity) {
                        if let Some(k) = self.live.remove(&entity) {
                            running[k] -= 1;
                            road -= usize::from(rules.kind == 6);
                        }
                        break 'why "held off by its data or the scripts";
                    }
                    if let Entry::Vacant(live) = self.live.entry(entity) {
                        let k = spawner_list(&rules.rules(), rules.path_count);
                        if running[k] >= SPAWNER_CAPS[k]
                            || running.iter().sum::<usize>() >= SPAWNER_POOL
                            || (rules.kind == 6 && road >= MOST_ROAD_SPAWNERS)
                        {
                            break 'why "no room among the live spawners";
                        }
                        running[k] += 1;
                        road += usize::from(rules.kind == 6);
                        live.insert(k);
                    }
                }
                if out.contains(&entity) {
                    break 'why "its one is out";
                }
                if self.loading.contains_key(&entity) {
                    break 'why "its one is loading";
                }
                if self.failed.contains(&entity) {
                    break 'why "its one never loaded";
                }
                if self.used_up.contains(&entity) {
                    break 'why "used up";
                }
                let radius = rules.active_radius;
                if !in_radius(rules.looks.radius_type, radius, d) || (t.placed && d > radius) {
                    break 'why "she isn't in its radius";
                }
                if self.wait.get(&entity).is_some_and(|&w| w > 0.0) {
                    break 'why "its cycle";
                }
                if self.loading.len() >= MOST_LOADING {
                    break 'why "nearer ones are loading first";
                }
                let roll = self.roll();
                let t = &self.points[&entity];
                let Some(name) = pick(&t.vehicles, roll) else {
                    break 'why "nothing on its list";
                };
                if !request(entity, t, name) {
                    break 'why "no model for what it picked";
                }
                if matches!(t.spawner.kind, 2 | 5) {
                    self.used_up.insert(entity);
                }
                self.loading.insert(entity, (0.0, loads(entity)));
                self.log.asked(entity, 1);
                self.wait.remove(&entity);
                self.next.remove(&entity);
                self.drivers.remove(&entity);
                self.followers.remove(&entity);
                self.standing.remove(&entity);
                "its one is loading"
            };
            self.log.stands(entity, &self.points[&entity].name, 1, why);
        }
        gone
    }

    /// Which spawners' owners are awake with her at `focus`
    /// ([`hibernation_awake`]) and their layers in. One whose owner goes
    /// to sleep, or whose layer goes, stops, to start afresh.
    fn wake(&mut self, focus: Vec3, layer_in: &dyn Fn(Option<u32>) -> bool) {
        for (&e, t) in &self.points {
            let d = flat(t.position - focus).length();
            let was = self.awake.contains(&e);
            let near = hibernation_awake(was, d, t.owner_distance);
            if near && layer_in(t.layer) {
                self.awake.insert(e);
                continue;
            }
            if near {
                self.log.stands(e, &t.name, 1, "its layer isn't in");
            }
            if was {
                self.awake.remove(&e);
                self.live.remove(&e);
                self.failed.remove(&e);
                self.used_up.remove(&e);
                self.slept.push(e);
                if !near {
                    self.log.stands(e, &t.name, 1, "its owner is asleep");
                }
            }
        }
    }

    /// The scripts have given the driver of `vehicle` orders of their own:
    /// a placed car or tank leaves its patrol, and stays off it when they
    /// are done.
    pub fn take_orders(&mut self, vehicle: u32) {
        self.scripted.insert(vehicle);
    }

    /// `vehicles` went out with their layer: loaded again, they are under
    /// nobody's orders.
    pub fn release(&mut self, vehicles: &[u32]) {
        for v in vehicles {
            self.scripted.remove(v);
        }
    }

    /// Which of the scripts' vehicles are asleep to them, she being past
    /// their `HibernationControl` `Distance`
    /// ([`m2_game::api::Object::awake`]).
    pub fn sleep(&mut self, asleep: HashSet<u32>) {
        for g in asleep.symmetric_difference(&self.sleeping) {
            if self.patrols.contains_key(g) {
                let now = if asleep.contains(g) {
                    "falls asleep: it stands where it is"
                } else {
                    "is awake"
                };
                eprintln!("mission vehicle {g:#x} {now}");
            }
        }
        self.sleeping = asleep;
    }

    /// Whether `v` is a placed car or tank on its own patrol that is asleep:
    /// it stands until she is near again. From the 360 code: an object past
    /// 1.2 x its `Distance` and 7 m hibernates, its components taken down
    /// (`Hib_HibernateObject` 0x82259B78; docs/fidelity/hibernation.md).
    pub fn asleep(&self, v: &ParkedVehicle) -> bool {
        v.guid.is_some_and(|g| self.sleeping.contains(&g))
            && v.spot
                .map(|(e, _, _)| e)
                .or(v.guid)
                .is_some_and(|e| !self.points.contains_key(&e))
            && self.patrols(v)
    }

    /// Whether vehicle `v` drives a path here.
    pub fn patrols(&self, v: &ParkedVehicle) -> bool {
        let Some(e) = v.spot.map(|(e, _, _)| e).or(v.guid) else {
            return false;
        };
        match self.points.get(&e) {
            Some(p) => p.route.len() >= 2,
            None => {
                v.exhausting(false)
                    && !self.scripted.contains(&v.guid.unwrap_or(e))
                    && (self.patrols.get(&e)).is_some_and(|p| p.route.len() >= 2)
            }
        }
    }

    /// What the layers order the scripts' vehicle `v` (at `here`) to do,
    /// for the log: its patrol's path, or that it has none and stands.
    fn order(&self, v: &ParkedVehicle, guid: u32, here: Vec3) -> String {
        let driver = if v.exhausting(false) {
            "a driver aboard"
        } else {
            "no driver aboard"
        };
        // Looked up as [`drive`](Self::drive) does.
        let entity = v.spot.map_or(guid, |(e, _, _)| e);
        let patrol = match (self.points.get(&entity), self.patrols.get(&entity)) {
            (Some(p), _) => Some((None, &p.route, p.haste)),
            (None, Some(p)) => Some((Some(p.path), &p.route, Some(p.haste))),
            (None, None) => None,
        };
        let order = match patrol {
            Some((Some(_), ..)) if self.scripted.contains(&guid) => {
                "the scripts have given its driver orders: off its patrol".into()
            }
            None => "no patrol of its own in its layer: it stands until the scripts send it".into(),
            Some((path, route, _)) if route.len() < 2 => format!(
                "a patrol with no path to drive (path entity {:#x}, {} points): it stands",
                path.unwrap_or(0),
                route.len()
            ),
            Some((path, route, haste)) => {
                let first = route[nearest_ahead(route, here)];
                format!(
                    "a patrol along {} points (path entity {:#x}, {}), haste {haste:?}, first to \
                     {first:.1}, {:.0} m off",
                    route.len(),
                    path.unwrap_or(0),
                    if closed(route) { "round" } else { "one way" },
                    flat(first - here).length()
                )
            }
        };
        format!(
            "mission vehicle {guid:#x} ({}) at {here:.1}, {driver}: {order}",
            v.spec.label
        )
    }

    /// Parks the vehicles the scripts' orders took off their patrol, once
    /// the scripts' own moves ([`crate::paths`]) have had their turn: one a
    /// move drove this tick is left to it. Parked first, its front wheels
    /// would go straight each tick and the move could hardly turn it
    /// ([`Physics::driven_now`]).
    pub fn park_ordered(&mut self, physics: &mut Physics) {
        for id in std::mem::take(&mut self.to_park) {
            if !physics.driven_now(id) {
                let parked = VehicleControls {
                    parked: true,
                    ..VehicleControls::default()
                };
                drive_ai(physics, id, parked);
            }
        }
    }

    /// Says once of a car or tank on its patrol that it has stood for
    /// [`STOOD`], and what is just before it: it drives on whatever is in
    /// its way, so it stands only when held. It only tells.
    fn stood(&mut self, physics: &Physics, entity: u32, v: &ParkedVehicle, id: VehicleId, dt: f32) {
        let Some(at) = physics.vehicle_transform(id) else {
            return;
        };
        let here = at.w_axis.truncate();
        let (stood, from) = self.standing.entry(entity).or_insert((0.0, here));
        if here.distance(*from) >= CREEP {
            (*stood, *from) = (0.0, here);
            return;
        }
        let before = *stood;
        *stood += dt;
        if before >= STOOD || *stood < STOOD {
            return;
        }
        let way = at
            .transform_vector3(Vec3::Z)
            .with_y(0.0)
            .normalize_or(Vec3::Z);
        // Its whole width, from its nose on.
        let (from, turn, half) = crate::roads::probe(at, way);
        let (lo, hi) = v.spec.bounds;
        let nose = (hi.z - m2_engine::road_driver::PROBE_OUT).max(0.0);
        let half = half.with_x((hi.x - lo.x) / 2.0);
        let what = physics
            .cast_box_met(
                from + way * nose,
                turn,
                half,
                way,
                m2_engine::road_driver::PROBE_LENGTH,
                Some(id),
            )
            .map_or("nothing just before it".into(), |met| {
                format!("{met} before it")
            });
        let what = if physics.vehicle_held(id) {
            "held, asleep or with no ground under it yet".into()
        } else {
            what
        };
        let line = format!(
            "traffic {entity:#x}: has stood {STOOD} s on its patrol at ({:.1}, {:.1}, {:.1}): {what}",
            here.x, here.y, here.z,
        );
        eprintln!("{line}");
        #[cfg(test)]
        self.told_stood.push(line);
    }

    /// Drives the traffic that has a path; `driven` is the vehicle the
    /// player is in.
    pub fn drive(
        &mut self,
        physics: &mut Physics,
        vehicles: &[ParkedVehicle],
        driven: Option<usize>,
        assaults: &crate::pursuers::Assaults,
        dt: f32,
    ) {
        self.to_park.clear();
        for (i, v) in vehicles.iter().enumerate() {
            let (Some(entity), Some(id)) = (v.spot.map(|(e, _, _)| e).or(v.guid), v.id) else {
                continue;
            };
            if self.indexed
                && let Some(guid) = v.guid
                && !v.spec.is_helicopter()
                && let now = (v.exhausting(false), self.scripted.contains(&guid))
                && self.told.get(&id) != Some(&now)
                && let Some(at) = physics.vehicle_transform(id)
            {
                self.told.insert(id, now);
                eprintln!("{}", self.order(v, guid, at.w_axis.truncate()));
            }
            // Its spawner's (or its boat's) patrol, else its own, which
            // takes a driver.
            let (route, own_haste) = match (self.points.get(&entity), self.patrols.get(&entity)) {
                (Some(p), _) => (&p.route, p.haste),
                (None, Some(p)) => (&p.route, Some(p.haste)),
                (None, None) => continue,
            };
            if driven == Some(i) {
                self.taken.insert(id);
            }
            if v.wrecked || self.taken.contains(&id) || route.len() < 2 || assaults.holds(i) {
                continue;
            }
            if !self.points.contains_key(&entity) {
                if !v.exhausting(false) {
                    continue;
                }
                // The scripts' now: it parks, unless a move of theirs
                // drives it after this ([`Self::park_ordered`]).
                if self.scripted.contains(&v.guid.unwrap_or(entity)) {
                    if self.bodies.get(&entity) == Some(&id) {
                        self.to_park.push(id);
                    }
                    continue;
                }
                if self.bodies.insert(entity, id) != Some(id) {
                    self.next.remove(&entity);
                    self.drivers.remove(&entity);
                    self.followers.remove(&entity);
                    self.standing.remove(&entity);
                }
            }
            let Some(at) = physics.vehicle_transform(id) else {
                continue;
            };
            let here = at.w_axis.truncate();
            let closed = closed(route);
            let (mut next, mut done) = *self
                .next
                .entry(entity)
                .or_insert_with(|| (nearest_ahead(route, here), false));
            // A boat's own controller (0x822A7C30) looks ahead by its
            // length x (its speed over its reference speed + 1.5, 1.5 to 2).
            let boat = v.spec.is_boat();
            // Its `Haste`, 0.5 without an `AiPatrol` of its own
            // ([`m2_engine::path_move::patrol_factor`]).
            let haste = m2_engine::path_move::patrol_factor(own_haste);
            let task = BOAT_PATROL_SPEED * haste.filter(|&h| h > 0.0).unwrap_or(BOAT_SPEED_FACTOR);
            let reference = task.max(BOAT_REFERENCE_SPEED);
            let arrive = if boat {
                let length = v.spec.hull.1.z - v.spec.hull.0.z;
                let speed = physics.vehicle_speed(id);
                length * (speed / reference + 1.5).clamp(1.5, 2.0)
            } else {
                ARRIVE
            };
            while !done && flat(route[next] - here).length() < arrive {
                if next + 1 < route.len() {
                    next += 1;
                } else if closed {
                    next = 0;
                } else {
                    done = true;
                }
            }
            self.next.insert(entity, (next, done));
            if done {
                // At its path's end a boat lets go of its helm and throttle
                // (0x822A7C30); a car parks.
                drive_ai(
                    physics,
                    id,
                    VehicleControls {
                        parked: !boat,
                        ..VehicleControls::default()
                    },
                );
                continue;
            }
            let forward = flat(at.transform_vector3(Vec3::Z)).normalize_or_zero();
            let to = flat(route[next] - here).normalize_or_zero();
            // A boat steers round what is in its way (0x822A7858): toward
            // its point plus the mean of the pushes from what it will pass
            // too near.
            let to = if boat {
                let length = v.spec.hull.1.z - v.spec.hull.0.z;
                let size = (v.spec.hull.1 - v.spec.hull.0).with_y(0.0).max_element();
                let velocity = flat(physics.vehicle_velocity(id));
                let velocity = if velocity.length() < 0.5 {
                    forward * length
                } else {
                    velocity
                };
                let others: Vec<(Vec2, Vec2, f32)> = vehicles
                    .iter()
                    .enumerate()
                    .filter(|&(k, o)| k != i && !o.wrecked && o.spec.is_boat())
                    .filter_map(|(_, o)| {
                        let oid = o.id?;
                        let m = physics.vehicle_transform(oid)?;
                        let (lo, hi) = o.spec.hull;
                        let radius = (hi - lo).with_y(0.0).max_element() * 0.5;
                        Some((
                            flat(m.w_axis.truncate()),
                            flat(physics.vehicle_velocity(oid)),
                            radius,
                        ))
                    })
                    .collect();
                let push = avoidance(flat(here), velocity, forward, size, &others);
                (to + push).normalize_or(to)
            } else {
                to
            };
            if boat {
                // Positive: the waypoint is to the left (+x of a vehicle
                // facing +z), and wheels turned the positive way steer left.
                let off = -forward.perp_dot(to).atan2(forward.dot(to));
                // The 360 boat controller (0x822A7C30): helm 10/pi a radian
                // off, held to full; it asks its task speed, less into a
                // turn (its reference speed x 0.1309 / (|off| + 0.1309)), and
                // opens its throttle 0.1 a m/s short of that.
                let want = task.min(reference * 0.1309 / (off.abs() + 0.1309));
                let speed = physics.vehicle_speed(id);
                drive_ai(
                    physics,
                    id,
                    VehicleControls {
                        throttle: ((want - speed) * 0.1).clamp(-1.0, 1.0),
                        steer: (off * 10.0 / std::f32::consts::PI).clamp(-1.0, 1.0),
                        brake: false,
                        foot_brake: 0.0,
                        parked: false,
                    },
                );
                continue;
            }
            // A car or a tank: `MindPathMove`'s drivers (0x822B4538),
            // toward the point the path follower looks ahead to
            // (0x822E2770), at their speed for the patrol's haste
            // ([`m2_engine::path_move`]).
            let car = CarState {
                at: here,
                forward: Vec3::new(forward.x, 0.0, forward.y).normalize_or(Vec3::Z),
                velocity: physics.vehicle_velocity(id),
            };
            // Its path follower over the way on from the stretch into
            // `next`, started again when that moves on.
            let (lo, hi) = v.spec.bounds;
            let side = (hi - lo).max_element();
            let window = path_follower::window(side, car.velocity.length(), dt);
            let reach = crate::pursuers::follow_reach(&v.spec, &car);
            let (from, follower) = self
                .followers
                .entry(entity)
                .or_insert((usize::MAX, Follower::default()));
            if *from != next {
                if *from == usize::MAX {
                    eprintln!(
                        "traffic {entity:#x}: follows its path, reach {reach:.1} m, window \
                         {window:.1} m"
                    );
                }
                *from = next;
                follower.reset();
            }
            let point_to = follower
                .update(&way_on(route, next, closed, here), here, reach, window, dt)
                .unwrap_or(route[next]);
            let controls = if v.spec.tracked {
                let cap = Mover::Tank.speed(haste);
                let t = tank_attack::drive_to(&car, point_to, cap, false);
                VehicleControls {
                    throttle: t.throttle,
                    steer: t.steer,
                    ..VehicleControls::default()
                }
            } else {
                let cap = Mover::Car.speed(haste);
                let (driver, held) = self.drivers.entry(entity).or_default();
                let input = driver.drive_to(&car, point_to, cap, false, dt);
                let ahead_gear = physics.vehicle_gear(id).is_none_or(|(g, _)| g != 0);
                held.take(&input, ahead_gear);
                held.controls()
            };
            self.stood(physics, entity, v, id, dt);
            drive_ai(physics, id, controls);
        }
    }
}

/// Takes the vehicles `gone` away for good. A spawner's next one takes
/// any empty slot ([`ParkedVehicle::leave`]): kept for it, there was one
/// for each spawner she ever met.
fn take_away(vehicles: &mut [ParkedVehicle], physics: &mut Physics, gone: Vec<usize>) {
    for i in gone {
        if let Some(id) = vehicles[i].leave() {
            physics.remove_vehicle(id);
        }
    }
}

/// Whether `route` is driven round and round: its ends are near.
fn closed(route: &[Vec3]) -> bool {
    flat(route[0] - route[route.len() - 1]).length() < CLOSED
}

/// Drives a vehicle an AI has the wheel of: a car goes on the 360's AI
/// handling first, as `CarPhys_PostStep` (0x8218A6F0) puts it
/// ([`Physics::set_driver`]).
pub(crate) fn drive_ai(physics: &mut Physics, id: VehicleId, controls: VehicleControls) {
    if physics.set_driver(id, Some(Driver::Ai)) {
        eprintln!("ai handling: {id:?} on the AI handling");
    }
    physics.drive(id, controls);
}

/// The way on along `route`: the stretch into point `next` and those
/// after it (round to the start again when `closed`), for the path
/// follower (0x822E2770).
fn way_on(route: &[Vec3], next: usize, closed: bool, here: Vec3) -> path_search::Way {
    let mut points = Vec::with_capacity(route.len() + 1);
    if next > 0 {
        points.push(route[next - 1]);
    } else if closed {
        points.push(route[route.len() - 1]);
    } else {
        points.push(here);
    }
    points.extend_from_slice(&route[next..]);
    if closed {
        points.extend_from_slice(&route[..next]);
    }
    path_search::Way { points }
}

impl Traffic {
    /// Whether layer entity `e` is one of the traffic spawners'.
    pub fn is_traffic(&self, e: u32) -> bool {
        self.points.contains_key(&e)
    }

    /// The traffic spawner nearest `focus` that sends a car along a road
    /// (a route of two or more waypoints, something on its list) and whose
    /// layer is in (`layer_in`, as [`spawn`](Self::spawn) asks it), for
    /// `--traffic` to stand her by: its entity, its name, where its car
    /// starts and which way, and its reach; and how many spawners each
    /// filter turned away. `None` before the spawners are read
    /// ([`spawn`](Self::spawn) reads them).
    #[allow(clippy::type_complexity)]
    pub fn nearest_road(
        &self,
        focus: Vec3,
        layer_in: impl Fn(Option<u32>) -> bool,
    ) -> (Option<(u32, String, Vec3, Vec3, f32)>, RoadRejects) {
        let mut rejects = RoadRejects::default();
        let best = self
            .points
            .values()
            .filter(|t| {
                if t.route.len() < 2 {
                    rejects.standing += 1;
                    false
                } else if t.vehicles.is_empty() {
                    rejects.nothing_listed += 1;
                    false
                } else if !layer_in(t.layer) {
                    rejects.layer_out += 1;
                    false
                } else {
                    true
                }
            })
            .min_by(|a, b| {
                flat(a.position - focus)
                    .length()
                    .total_cmp(&flat(b.position - focus).length())
            })
            .map(|t| {
                let (at, forward) = start_of(t);
                (t.entity, t.name.clone(), at, forward, t.reach())
            });
        (best, rejects)
    }

    /// The standing spawners that send one vehicle only (`SpawnerType` 2
    /// and 5) whose layer is in, nearest `focus` first: entity, name, place,
    /// `SecondsPerCycle` and whether `focus` is in its radius, for `--used-spawner-check`.
    pub fn once(
        &self,
        focus: Vec3,
        layer_in: impl Fn(Option<u32>) -> bool,
    ) -> Vec<(u32, String, Vec3, f32, bool)> {
        let mut once: Vec<_> = self
            .points
            .values()
            .filter(|t| {
                matches!(t.spawner.kind, 2 | 5)
                    && t.route.len() < 2
                    && !t.vehicles.is_empty()
                    && layer_in(t.layer)
            })
            .map(|t| {
                let s = &t.spawner;
                let d = flat(t.position - focus).length();
                let near = in_radius(s.looks.radius_type, s.active_radius, d);
                (
                    t.entity,
                    t.name.clone(),
                    t.position,
                    s.seconds_per_cycle,
                    near,
                )
            })
            .collect();
        once.sort_by(|a, b| {
            let d = |p: Vec3| flat(p - focus).length();
            d(a.2).total_cmp(&d(b.2)).then(a.0.cmp(&b.0))
        });
        once
    }

    /// How many vehicles spawner `entity` has asked for, and where it
    /// stands, for `--used-spawner-check`.
    pub fn asked(&self, entity: u32) -> Option<(u32, &'static str)> {
        self.log.of(entity).map(|(asked, _, why)| (asked, why))
    }

    /// A line per traffic vehicle out: what, where, how fast, which
    /// waypoint; and the spawners nearest `focus`, for checking.
    pub fn report(
        &self,
        physics: &Physics,
        vehicles: &[ParkedVehicle],
        focus: Vec3,
    ) -> Vec<String> {
        let mut lines = Vec::new();
        for v in vehicles {
            let (Some((e, _, _)), Some(id)) = (v.spot, v.id) else {
                continue;
            };
            let Some(point) = self.points.get(&e) else {
                continue;
            };
            let m = physics.vehicle_transform(id);
            let at = m.map_or(Vec3::NAN, |m| m.w_axis.truncate());
            // How upright (1 level, 0 on its side, below 0 upside down).
            let up = m.map_or(f32::NAN, |m| m.transform_vector3(Vec3::Y).normalize().y);
            lines.push(format!(
                "  {} from {e:#x} {}: at ({:.0}, {:.0}, {:.0}), up {up:.2}, {:.1} m/s, waypoint {:?} of {}{}{}",
                v.spec.label,
                point.name,
                at.x,
                at.y,
                at.z,
                physics.vehicle_speed(id),
                self.next.get(&e),
                point.route.len(),
                if v.wrecked { ", wrecked" } else { "" },
                if self.taken.contains(&id) {
                    ", hers"
                } else {
                    ""
                },
            ));
            if !v.crew.is_empty() {
                lines.push(format!("    crew {:?}", v.crew));
            }
        }
        let mut near: Vec<&TrafficPoint> = self.points.values().collect();
        near.sort_by(|a, b| {
            flat(a.position - focus)
                .length()
                .total_cmp(&flat(b.position - focus).length())
        });
        // The five nearest, and the five nearest with a path.
        let pathed = near.iter().filter(|t| t.route.len() >= 2).take(5);
        let mut shown: Vec<&TrafficPoint> = near.iter().take(5).copied().collect();
        for t in pathed {
            if !shown.iter().any(|s| s.entity == t.entity) {
                shown.push(t);
            }
        }
        for t in shown {
            lines.push(format!(
                "  spawner {:#x} {} {:.0} m away at ({:.0}, {:.0}, {:.0}), layer {}, radius {:.0}, every {:.0} s, {} route points, haste {:?}, {:?}",
                t.entity,
                t.name,
                flat(t.position - focus).length(),
                t.position.x,
                t.position.y,
                t.position.z,
                match (t.layer, t.static_layer) {
                    (Some(l), true) => format!("static {l:08x}"),
                    (Some(l), false) => format!("{l:08x}"),
                    (None, _) => "none".to_owned(),
                },
                t.reach(),
                t.spawner.seconds_per_cycle,
                t.route.len(),
                t.haste,
                t.vehicles,
            ));
            if let Some(why) = self.log.why(t.entity) {
                lines.push(format!("    {why}"));
            }
        }
        lines
    }
}

/// Whether a vehicle at `at` is far enough from `t`'s spawner to be let go
/// (`Spawner_OccupantGone` 0x82243320; the module doc).
fn past_leash(t: &TrafficPoint, at: Vec3) -> bool {
    let s = &t.spawner;
    !s.looks.traffic
        && !matches!(s.kind, 2 | 5)
        && s.far
            .is_some_and(|l| l > NO_LEASH && at.distance(t.position) >= l)
}

fn flat(v: Vec3) -> Vec2 {
    Vec2::new(v.x, v.z)
}

/// Where a spawner's vehicle starts, and facing which way: on its route
/// where it has one (the guerrilla HQ's path spawners stand 40 m off
/// their path, up a 36 degree slope), at the route point nearest the
/// spawner, facing along it; else at the spawner, as it faces. Where the
/// game puts them isn't known.
fn start_of(t: &TrafficPoint) -> (Vec3, Vec3) {
    let route = &t.route;
    if route.len() < 2 {
        return (t.position, t.rotation * Vec3::Z);
    }
    let i = (0..route.len())
        .min_by(|&a, &b| {
            (route[a] - t.position)
                .length()
                .total_cmp(&(route[b] - t.position).length())
        })
        .unwrap_or(0);
    let (from, to) = if i + 1 < route.len() {
        (route[i], route[i + 1])
    } else {
        (route[i - 1], route[i])
    };
    let along = Vec3::new(to.x - from.x, 0.0, to.z - from.z).normalize_or(Vec3::Z);
    (route[i], along)
}

/// The waypoint to head for first: the nearest, or the one after it when
/// that is behind on the way.
fn nearest_ahead(route: &[Vec3], here: Vec3) -> usize {
    let near = (0..route.len())
        .min_by(|&a, &b| {
            flat(route[a] - here)
                .length()
                .total_cmp(&flat(route[b] - here).length())
        })
        .unwrap_or(0);
    if near + 1 < route.len() {
        let along = flat(route[near + 1] - route[near]);
        if along.dot(flat(here - route[near])) > 0.0 {
            return near + 1;
        }
    }
    near
}

/// How a patrol boat steers round what is in its way, as the 360 boat
/// controller does (0x822A7858, research notes section 27): of the other
/// boats (0x822ED248's kinds are boats and buildings; buildings are not
/// given here; each place, velocity and radius, flat) within 50 m of a point 50 m
/// ahead of it, each ahead of it whose closest approach, by both their
/// velocities, comes within R (its radius plus half the boat's larger
/// side) pushes it away along their separation then, by |2R - d| / R
/// (at most 1); the mean of the pushes. `velocity` is the boat's (its
/// heading x its length when it is all but still).
fn avoidance(
    at: Vec2,
    velocity: Vec2,
    forward: Vec2,
    size: f32,
    others: &[(Vec2, Vec2, f32)],
) -> Vec2 {
    let probe = at + forward * 50.0;
    let mut sum = Vec2::ZERO;
    let mut n = 0.0;
    for &(p, v, radius) in others {
        if p.distance(probe) > 50.0 || (p - at).dot(forward) <= 0.0 {
            continue;
        }
        let rel_p = p - at;
        let rel_v = v - velocity;
        let t = if rel_v.length_squared() > 1e-6 {
            (-rel_p.dot(rel_v) / rel_v.length_squared()).max(0.0)
        } else {
            0.0
        };
        let apart = -(rel_p + rel_v * t);
        let d = apart.length();
        let r = radius + size * 0.5;
        if d < r {
            sum += apart.normalize_or_zero() * ((2.0 * r - d).abs() / r).clamp(0.0, 1.0);
            n += 1.0;
        }
    }
    if n > 0.0 { sum / n } else { Vec2::ZERO }
}

fn pick(entries: &[(String, f32)], roll: f32) -> Option<&str> {
    let weights: Vec<(u32, f32)> = entries
        .iter()
        .enumerate()
        .map(|(i, (_, w))| (i as u32, *w))
        .collect();
    m2_engine::population::pick(&weights, roll).map(|i| entries[i as usize].0.as_str())
}

fn models(
    name: &str,
    world: &m2_engine::World,
    catalogue: &Catalogue,
) -> Vec<m2_engine::CatalogueEntry> {
    crate::mission::template_models(name, &world.index.template_db, &catalogue.vehicles)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A small vehicle of `kind`, for the tests.
    fn spec(kind: &str) -> m2_engine::VehicleSpec {
        use m2_engine::{VehicleSpec, VehicleTuning};
        let hull = (Vec3::new(-1.2, -0.7, -3.0), Vec3::new(1.2, 1.0, 3.0));
        VehicleSpec {
            model: 1,
            kind: kind.into(),
            label: "test".into(),
            node_names: Vec::new(),
            armed: Vec::new(),
            wheels: Vec::new(),
            bounds: hull,
            seat: None,
            door: None,
            seating: None,
            entrances: Vec::new(),
            tracked: false,
            road_wheels: Vec::new(),
            rest: Vec::new(),
            node_wheel: Vec::new(),
            node_rolls: Vec::new(),
            mass: 2_000.0,
            turret: Vec::new(),
            pivot: None,
            muzzle: None,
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
            tuning: VehicleTuning::default(),
        }
    }

    /// `spec` standing as `id`, the scripts' or a spawner's `entity`.
    pub(crate) fn parked(
        spec: m2_engine::VehicleSpec,
        id: VehicleId,
        entity: u32,
    ) -> ParkedVehicle {
        ParkedVehicle {
            spec,
            model: crate::npc::tests::empty_model(),
            id: Some(id),
            wrecked: false,
            guid: Some(entity),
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

    /// A standing `PointTraffic_*` spawner at the origin, its vehicles
    /// arriving `LOAD` looks after it asks: the island's traffic as the
    /// game runs it, a look and a drive a tick.
    struct Roadblock {
        traffic: Traffic,
        physics: Physics,
        vehicles: Vec<ParkedVehicle>,
        /// Where each vehicle is (the test's own: she drives them away).
        places: HashMap<VehicleId, Vec3>,
        loads: u32,
        /// Ticks each asked-for vehicle has left to load.
        coming: Vec<u32>,
        asked: u32,
    }

    const LOAD: u32 = 30;
    const TICK: f32 = 1.0 / 60.0;

    impl Roadblock {
        fn new(kind: u32, leash: Option<f32>, traffic_flag: bool) -> Self {
            let mut traffic = Traffic {
                indexed: true,
                rng: 1,
                ..Traffic::default()
            };
            traffic.points.insert(
                7,
                TrafficPoint {
                    entity: 7,
                    name: "PointTraffic_Test".into(),
                    position: Vec3::ZERO,
                    rotation: m2_math::glam::Quat::IDENTITY,
                    layer: None,
                    static_layer: false,
                    spawner: m2_engine::population::Spawner {
                        list: 0,
                        seconds_per_cycle: 5.0,
                        active_radius: 120.0,
                        kind,
                        far: leash,
                        path_count: 0,
                        path_spacing: 0.0,
                        looks: m2_engine::population::Looks {
                            traffic: traffic_flag,
                            ..Default::default()
                        },
                    },
                    vehicles: vec![("EXT".into(), 1.0)],
                    route: Vec::new(),
                    haste: None,
                    owner_distance: 200.0,
                    placed: false,
                },
            );
            let mut r = Self {
                traffic,
                physics: Physics::new(),
                vehicles: Vec::new(),
                places: HashMap::new(),
                loads: 0,
                coming: Vec::new(),
                asked: 0,
            };
            r.run(1.0, None);
            assert_eq!((r.asked, r.vehicles.len()), (1, 1), "its first");
            r
        }

        /// `seconds` of play, her within reach, driving vehicle `driven`.
        fn run(&mut self, seconds: f32, driven: Option<usize>) {
            for _ in 0..(seconds / TICK) as u32 {
                for left in &mut self.coming {
                    *left -= 1;
                }
                while self.coming.first() == Some(&0) {
                    self.coming.remove(0);
                    let spec = spec("car");
                    let id = self.physics.add_vehicle(&spec, Vec3::ZERO, 0.0);
                    self.vehicles.push(parked(spec, id, 7));
                    self.places.insert(id, Vec3::ZERO);
                    self.loads += 1;
                }
                let (loads, places) = (self.loads, &self.places);
                let (coming, asked) = (&mut self.coming, &mut self.asked);
                self.traffic.pass(
                    &self.vehicles,
                    |_| loads,
                    |id| places.get(&id).copied(),
                    Vec3::ZERO,
                    &Around {
                        layer_in: &|_| true,
                        held: &|_| false,
                        others: [0; 4],
                        busy: &|_| false,
                    },
                    TICK,
                    |_, _, _| {
                        coming.push(LOAD);
                        *asked += 1;
                        true
                    },
                );
                self.traffic.drive(
                    &mut self.physics,
                    &self.vehicles,
                    driven,
                    &crate::pursuers::Assaults::default(),
                    TICK,
                );
            }
        }

        fn drive_away(&mut self, i: usize, to: f32) {
            let id = self.vehicles[i].id.unwrap();
            self.places.insert(id, Vec3::new(to, 0.0, 0.0));
        }
    }

    /// A standing gun truck's spawner at `x`, its owner waking within 1.2
    /// x 100 m.
    fn gun_truck(entity: u32, x: f32) -> TrafficPoint {
        TrafficPoint {
            entity,
            name: "Roadblock".into(),
            position: Vec3::new(x, 0.0, 0.0),
            rotation: m2_math::glam::Quat::IDENTITY,
            layer: None,
            static_layer: false,
            spawner: m2_engine::population::Spawner {
                list: 0,
                seconds_per_cycle: 5.0,
                active_radius: 0.0,
                kind: 2,
                far: Some(1500.0),
                path_count: 0,
                path_spacing: 0.0,
                looks: m2_engine::population::Looks {
                    free_standing: true,
                    ..Default::default()
                },
            },
            owner_distance: 100.0,
            placed: false,
            vehicles: vec![("Guntruck".into(), 1.0)],
            route: Vec::new(),
            haste: None,
        }
    }

    /// The spawners `points` and what they have out, loads coming at the
    /// next look.
    struct Town {
        traffic: Traffic,
        physics: Physics,
        vehicles: Vec<ParkedVehicle>,
        loads: HashMap<u32, u32>,
        /// Whether the spawners' layer is in.
        layer_in: bool,
    }

    impl Town {
        fn new(points: impl IntoIterator<Item = TrafficPoint>) -> Self {
            let mut traffic = Traffic {
                indexed: true,
                rng: 1,
                ..Traffic::default()
            };
            traffic
                .points
                .extend(points.into_iter().map(|p| (p.entity, p)));
            Self {
                traffic,
                physics: Physics::new(),
                vehicles: Vec::new(),
                loads: HashMap::new(),
                layer_in: true,
            }
        }

        /// `looks` looks with her at `x`; `held` spawners held off, `others`
        /// people's spawners live.
        fn look(&mut self, x: f32, looks: usize, held: &[u32], others: [usize; 4]) {
            for _ in 0..looks {
                let mut asked: Vec<(u32, Vec3)> = Vec::new();
                let gone = self.traffic.pass(
                    &self.vehicles,
                    |e| self.loads.get(&e).copied().unwrap_or(0),
                    |id| {
                        self.physics
                            .vehicle_transform(id)
                            .map(|m| m.w_axis.truncate())
                    },
                    Vec3::new(x, 0.0, 0.0),
                    &Around {
                        layer_in: &|_| self.layer_in,
                        held: &|e| held.contains(&e),
                        others,
                        busy: &|_| false,
                    },
                    TICK,
                    |e, t, _| {
                        asked.push((e, t.position));
                        true
                    },
                );
                super::take_away(&mut self.vehicles, &mut self.physics, gone);
                // As the scene does: into an empty slot.
                for (e, at) in asked {
                    let spec = spec("car");
                    let id = self.physics.add_vehicle(&spec, at, 0.0);
                    let mut v = parked(spec, id, e);
                    (v.guid, v.spot) = (None, Some((e, at, 0.0)));
                    *self.loads.entry(e).or_default() += 1;
                    match self.vehicles.iter().position(|v| v.gone) {
                        Some(i) => self.vehicles[i] = v,
                        None => self.vehicles.push(v),
                    }
                }
            }
        }

        fn out(&self) -> Vec<u32> {
            let mut out: Vec<u32> = self
                .vehicles
                .iter()
                .filter(|v| v.id.is_some())
                .filter_map(|v| v.spot.map(|s| s.0))
                .collect();
            out.sort_unstable();
            out
        }
    }

    // The play test of 2026-12-24: eight roadblock gun trucks left standing
    // across the city held every place, and none of the pickups by the UP
    // HQ came out. What stands far off holds no place now, and a place of
    // more than eight standing vehicles fills.
    #[test]
    fn far_vehicles_do_not_keep_the_near_ones_in() {
        let far = (0..10).map(|i| gun_truck(100 + i, i as f32));
        let near = (0..12).map(|i| gun_truck(200 + i, 200.0 + i as f32));
        let mut town = Town::new(far.chain(near));
        town.look(0.0, 10, &[], [0; 4]);
        assert_eq!(town.out(), (100..110).collect::<Vec<u32>>());
        town.look(205.0, 10, &[], [0; 4]);
        let near: Vec<u32> = town.out().into_iter().filter(|&e| e >= 200).collect();
        assert_eq!(near, (200..212).collect::<Vec<u32>>());
        assert_eq!(town.traffic.log.of(200), Some((1, 1, "its one is out")));
    }

    // `Spawner_SpawnOne` 0x82243CA0 asks for the fade; a layer's own boat on
    // its patrol is made by the layer reader (0x823E6AB8), which does not.
    #[test]
    fn a_live_spawners_vehicle_comes_up_and_a_layers_boat_stands_whole() {
        let (sent, boat) = (100, 101);
        let mut index = WorldIndex {
            traffic: vec![gun_truck(sent, 0.0), gun_truck(boat, 0.0)],
            ..Default::default()
        };
        index.traffic[1].placed = true;
        let info = m2_engine::world::TemplateInfo {
            model: Some(1),
            vehicle: Some(m2_engine::world::VehicleKind::Car),
            engine: None,
            person: false,
            human: false,
        };
        index.template_db.by_name.insert("guntruck".into(), info);
        let mut scene = Scene::new(&mut m2_render::NullBackend::new()).unwrap();
        scene.world = Some(m2_engine::World::by_hand(index).unwrap());
        scene.catalogue = Some(Default::default());
        let mut t = Traffic::default();
        for _ in 0..10 {
            t.spawn(&mut scene, Vec3::ZERO, |_| false, TICK);
        }
        for (slot, (e, opacity)) in [(sent, 0.0), (boat, 1.0)].into_iter().enumerate() {
            assert!(t.loading.contains_key(&e), "{e} is not asked for");
            scene.spawn_fades.model_up(slot, Some(e));
            assert_eq!(scene.spawn_fades.vehicle(slot), opacity, "{e}");
        }
    }

    // Left alone far behind, they are taken away, and stand there again
    // when she comes back, each in its own slot.
    #[test]
    fn what_is_left_far_behind_goes_and_comes_again() {
        let mut town = Town::new((0..5).map(|i| gun_truck(100 + i, i as f32)));
        town.look(0.0, 5, &[], [0; 4]);
        town.look(200.0, 10, &[], [0; 4]);
        assert_eq!(town.out().len(), 5, "asleep, not gone");
        town.look(1000.0, 10, &[], [0; 4]);
        assert!(town.out().is_empty());
        assert!(town.traffic.resting(100));
        town.look(0.0, 10, &[], [0; 4]);
        assert_eq!(town.out(), (100..105).collect::<Vec<u32>>());
        assert_eq!(town.vehicles.len(), 5);
        assert!(!town.traffic.resting(100));
    }

    // Those taken away leave their slots to the next, whichever spawner
    // sends it: a list kept a slot a spawner grew with every place she
    // came by (OilCon052 on 2026-12-28).
    #[test]
    fn traffic_elsewhere_takes_the_slots_of_what_was_left_behind() {
        let at =
            |town: u32| (0..5).map(move |i| gun_truck(town * 100 + i, (town * 2000 + i) as f32));
        let mut town = Town::new((1..5).flat_map(at));
        for t in 1..5 {
            town.look((t * 2000) as f32, 10, &[], [0; 4]);
            let five: Vec<u32> = (0..5).map(|i| t * 100 + i).collect();
            assert!(five.iter().all(|e| town.out().contains(e)), "town {t}");
        }
        // Two towns' at most: the last one's go as this one's come.
        assert!(town.vehicles.len() <= 10, "{}", town.vehicles.len());
    }

    // The 360's pool: 100 free-standing spawners live at most, the
    // people's counted, the nearest first; and one held off by its data or
    // the scripts sends nothing.
    #[test]
    fn the_pool_and_the_start_test_hold_vehicles_as_they_do_people() {
        let mut town = Town::new((0..6).map(|i| gun_truck(100 + i, i as f32)));
        town.look(0.0, 5, &[101], [97, 0, 0, 0]);
        assert_eq!(town.out(), [100, 102, 103]);
        let why = |e| town.traffic.log.of(e).unwrap().2;
        assert_eq!(why(101), "held off by its data or the scripts");
        assert_eq!(why(105), "no room among the live spawners");
    }

    // The nightly's `traffic-no-room` alarm reads this very line
    // (crates/m2-nightly/src/alarms.rs, `spawner_stands`) and starts its
    // time afresh at a load: one still starved after it says so again.
    #[test]
    fn a_starved_spawner_is_told_of_again_after_a_load() {
        let mut town = Town::new([gun_truck(0x1a, 0.0)]);
        town.look(0.0, 2, &[], [100, 0, 0, 0]);
        let starved = "spawner vehicle 0x1a (Roadblock): keeps 1, asked for 0, made 0: \
                       no room among the live spawners";
        assert_eq!(town.traffic.log.report("vehicle", 10.0)[0], starved);
        town.look(0.0, 2, &[], [100, 0, 0, 0]);
        assert!(town.traffic.log.report("vehicle", 10.0).is_empty());

        let mut backend = m2_render::NullBackend::new();
        let scene = crate::scene::Scene::new(&mut backend).unwrap();
        let camera = crate::camera::FlyCamera::looking_at(Vec3::Y, Vec3::ZERO);
        let mut game = crate::game::Game::new(scene, camera);
        std::mem::swap(&mut game.traffic, &mut town.traffic);
        game.reset_for_load();
        std::mem::swap(&mut game.traffic, &mut town.traffic);
        town.look(0.0, 2, &[], [100, 0, 0, 0]);
        assert_eq!(town.traffic.log.report("vehicle", 10.0)[0], starved);
    }

    // She boards a spawner's vehicle and stays by it: at most one more is
    // asked for, however long (on 2026-12-24 one a tick was, 1,341 in
    // all).
    #[test]
    fn boarding_a_spawners_vehicle_asks_for_no_stream_of_others() {
        for (kind, leash, flag) in [
            (0, None, false),
            (0, Some(150.0), false),
            (0, Some(150.0), true),
            (2, Some(150.0), false),
        ] {
            let mut r = Roadblock::new(kind, leash, flag);
            r.run(60.0, Some(0));
            assert!(r.asked == 1, "kind {kind}: asked {}", r.asked);
            // Out of its seat again, the truck still there.
            r.run(60.0, None);
            assert!(r.asked == 1, "kind {kind}: asked {}", r.asked);
        }
    }

    #[test]
    fn path_traffic_starts_on_its_path() {
        let mut t = TrafficPoint {
            entity: 1,
            name: String::new(),
            position: Vec3::new(40.0, 20.0, 0.0),
            rotation: m2_math::glam::Quat::IDENTITY,
            layer: None,
            static_layer: false,
            spawner: m2_engine::population::Spawner {
                list: 0,
                seconds_per_cycle: 10.0,
                active_radius: 0.0,
                kind: 0,
                far: None,
                path_count: 0,
                path_spacing: 0.0,
                looks: Default::default(),
            },
            vehicles: Vec::new(),
            route: vec![
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(0.0, 0.0, 50.0),
                Vec3::new(50.0, 0.0, 50.0),
            ],
            haste: None,
            owner_distance: 100.0,
            placed: false,
        };
        let (at, forward) = start_of(&t);
        assert_eq!(at, Vec3::new(0.0, 0.0, 0.0));
        assert_eq!(forward, Vec3::Z);
        t.position = Vec3::new(60.0, 5.0, 60.0);
        assert_eq!(start_of(&t), (Vec3::new(50.0, 0.0, 50.0), Vec3::X));
        t.route.clear();
        assert_eq!(start_of(&t).0, t.position);
    }

    // `--traffic` stands her by the nearest spawner that sends a car along
    // a road with its layer always in: not a standing one, not one with
    // nothing to send, not one in a mission's state layer.
    #[test]
    fn the_nearest_road_spawner_sends_a_car_along_a_road() {
        let point =
            |entity: u32, x: f32, route: usize, list: bool, layer: Option<u32>| TrafficPoint {
                entity,
                name: format!("p{entity}"),
                position: Vec3::new(x, 0.0, 0.0),
                rotation: m2_math::glam::Quat::IDENTITY,
                layer,
                static_layer: false,
                spawner: m2_engine::population::Spawner {
                    list: 0,
                    seconds_per_cycle: 10.0,
                    active_radius: 120.0,
                    kind: 0,
                    far: None,
                    path_count: 0,
                    path_spacing: 0.0,
                    looks: m2_engine::population::Looks {
                        radius_type: 1,
                        ..Default::default()
                    },
                },
                vehicles: if list {
                    vec![("Taxi".to_owned(), 1.0)]
                } else {
                    Vec::new()
                },
                route: (0..route)
                    .map(|k| Vec3::new(x, 0.0, k as f32 * 30.0))
                    .collect(),
                haste: None,
                owner_distance: 200.0,
                placed: false,
            };
        let mut t = Traffic::default();
        assert!(t.nearest_road(Vec3::ZERO, |_| true).0.is_none());
        for p in [
            point(1, 10.0, 0, true, None),
            point(2, 20.0, 3, false, None),
            point(3, 30.0, 3, true, Some(7)),
            point(4, 400.0, 3, true, None),
            point(5, 900.0, 2, true, None),
        ] {
            t.points.insert(p.entity, p);
        }
        // Layer 7 not in: the state layer's one is turned away.
        let (best, rejects) = t.nearest_road(Vec3::ZERO, |l| l.is_none());
        let (e, _, at, forward, reach) = best.unwrap();
        assert_eq!((e, reach), (4, 120.0));
        assert_eq!(at, Vec3::new(400.0, 0.0, 0.0));
        assert_eq!(forward, Vec3::Z);
        assert_eq!(
            rejects,
            RoadRejects {
                standing: 1,
                nothing_listed: 1,
                layer_out: 1
            }
        );
        // Its layer in, it is the nearest.
        assert_eq!(t.nearest_road(Vec3::ZERO, |_| true).0.unwrap().0, 3);
    }

    #[test]
    fn heads_for_the_waypoint_ahead() {
        let route = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 50.0),
            Vec3::new(0.0, 0.0, 100.0),
        ];
        assert_eq!(nearest_ahead(&route, Vec3::new(1.0, 0.0, 55.0)), 2);
        assert_eq!(nearest_ahead(&route, Vec3::new(1.0, 0.0, 45.0)), 1);
        assert_eq!(nearest_ahead(&route, Vec3::new(0.0, 0.0, -10.0)), 0);
    }

    // Hers is its one until it is past the leash; then `SecondsPerCycle`
    // on it sends one more, which is its own: driven for, and hers in turn
    // once she boards it.
    #[test]
    fn the_leash_lets_hers_go_and_one_comes_after_the_cycle() {
        let mut r = Roadblock::new(0, Some(150.0), false);
        r.run(1.0, Some(0));
        r.drive_away(0, 149.0);
        r.run(20.0, Some(0));
        assert_eq!(r.asked, 1, "within its leash");
        r.drive_away(0, 151.0);
        r.run(4.5, Some(0));
        assert_eq!(r.asked, 1, "its cycle still running");
        r.run(1.0, Some(0));
        assert_eq!(r.asked, 2);
        r.run(30.0, None);
        assert_eq!((r.asked, r.vehicles.len()), (2, 2), "the new one is out");
        let id = r.vehicles[1].id.unwrap();
        assert!(!r.traffic.taken.contains(&id));
        r.run(30.0, Some(1));
        assert_eq!(r.asked, 2);
    }

    // A `TrafficSpawner`'s one is never let go, nor is `SpawnerType` 2's.
    #[test]
    fn what_is_never_let_go_holds_its_spawner_at_any_distance() {
        for (kind, flag) in [(0, true), (2, false), (5, false)] {
            let mut r = Roadblock::new(kind, Some(150.0), flag);
            r.run(1.0, Some(0));
            r.drive_away(0, 5_000.0);
            r.run(60.0, Some(0));
            assert_eq!(r.asked, 1, "kind {kind}");
        }
    }

    // A spawner of `SpawnerType` 2 or 5 is used up with its first vehicle
    // (0x82241F10) and sends no other once that is destroyed (0x82240FC8),
    // hers or not.
    #[test]
    fn a_wreck_of_a_spawner_that_sends_once_is_not_replaced() {
        for (kind, hers) in [(2, false), (2, true), (5, false), (5, true)] {
            let mut r = Roadblock::new(kind, None, false);
            if hers {
                r.run(1.0, Some(0));
            }
            r.vehicles[0].wrecked = true;
            r.run(60.0, None);
            assert_eq!((r.asked, r.vehicles.len()), (1, 1), "kind {kind}");
            assert_eq!(r.traffic.log.of(7), Some((1, 1, "used up")));
        }
    }

    // It starts afresh from its record, and sends its one again, once its
    // owner has slept and woken (0x822457B8 from 0x82243BB0), or its layer
    // has gone and come.
    #[test]
    fn a_used_up_spawner_sends_again_once_it_starts_afresh() {
        for layer in [false, true] {
            let mut town = Town::new([gun_truck(100, 0.0)]);
            town.look(0.0, 5, &[], [0; 4]);
            town.vehicles[0].wrecked = true;
            // Past its cycle of 5 s, she by it, then as far as it stays
            // awake (1.2 x 100 m, and 7 m).
            town.look(0.0, 600, &[], [0; 4]);
            town.look(126.0, 60, &[], [0; 4]);
            assert_eq!(town.loads[&100], 1, "she never left");
            if layer {
                town.layer_in = false;
                town.look(0.0, 5, &[], [0; 4]);
                town.layer_in = true;
            } else {
                town.look(128.0, 5, &[], [0; 4]);
            }
            assert_eq!(town.loads[&100], 1, "stopped");
            town.look(0.0, 600, &[], [0; 4]);
            assert_eq!(town.loads[&100], 2, "started afresh, once");
        }
    }

    // A wreck frees any other spawner (type 0, the patrols') after its
    // cycle, hers or not (state 5 is not set, 0x82241F10; the cycle,
    // 0x82240780), and the old wreck doesn't ask again while the next one
    // loads.
    #[test]
    fn a_wreck_is_replaced_once_after_the_cycle() {
        for hers in [false, true] {
            let mut r = Roadblock::new(0, None, false);
            if hers {
                r.run(1.0, Some(0));
            }
            r.vehicles[0].wrecked = true;
            r.run(4.5, None);
            assert_eq!(r.asked, 1);
            r.run(60.0, None);
            assert_eq!((r.asked, r.vehicles.len()), (2, 2));
        }
    }

    // A boat on its own patrol, loaded for the scripts (its guid the
    // patrol's entity), drives its path round on the water.
    #[test]
    fn a_patrol_boat_drives_its_path() {
        let spec = spec(m2_engine::vehicle::BOAT);
        let mut physics = Physics::new();
        physics.set_water(0.0);
        let id = physics.add_vehicle(&spec, Vec3::new(0.0, -0.5, 0.0), 0.0);
        let route = vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 60.0),
            Vec3::new(60.0, 0.0, 60.0),
            Vec3::new(60.0, 0.0, 0.0),
        ];
        let mut traffic = Traffic::default();
        traffic.points.insert(
            7,
            TrafficPoint {
                entity: 7,
                name: "MarkV (Full) (Allied)".into(),
                position: Vec3::ZERO,
                rotation: m2_math::glam::Quat::IDENTITY,
                layer: None,
                static_layer: false,
                spawner: m2_engine::population::Spawner {
                    list: 0,
                    seconds_per_cycle: f32::INFINITY,
                    active_radius: 120.0,
                    kind: 0,
                    far: None,
                    path_count: 0,
                    path_spacing: 0.0,
                    looks: Default::default(),
                },
                vehicles: vec![("MarkV (Full) (Allied)".into(), 1.0)],
                route,
                owner_distance: 100.0,
                placed: true,
                haste: Some(0.5),
            },
        );
        let vehicles = vec![parked(spec, id, 7)];
        let dt = 1.0 / 60.0;
        let mut passed = 0;
        let mut last = 0;
        for _ in 0..(90.0 / dt) as usize {
            traffic.drive(
                &mut physics,
                &vehicles,
                None,
                &crate::pursuers::Assaults::default(),
                dt,
            );
            physics.step(dt);
            let next = traffic.next.get(&7).map_or(0, |n| n.0);
            if next != last {
                passed += 1;
                last = next;
            }
        }
        assert!(passed >= 3, "passed {passed} waypoints");
    }

    /// A placed truck, the scripts' (its guid `entity`), on flat ground
    /// at the origin, with a patrol of its own and `crew`.
    pub(crate) fn truck_on_patrol(
        entity: u32,
        crew: &[&str],
    ) -> (Traffic, Physics, Vec<ParkedVehicle>) {
        let mut spec = crate::npc::tests::tank(m2_engine::VehicleTuning::default());
        spec.kind = "car".into();
        spec.tracked = false;
        spec.mass = 5_000.0;
        for w in &mut spec.wheels {
            w.steers = w.centre.z > 0.0;
        }
        let mut physics = crate::npc::tests::ground();
        let id = physics.add_vehicle(&spec, Vec3::new(0.0, 0.1, 0.0), 0.0);
        let mut v = parked(spec, id, entity);
        let seat = |s: &&str| ((*s).to_owned(), "A Soldier".to_owned());
        v.crew = crew.iter().map(seat).collect();
        let mut traffic = Traffic {
            indexed: true,
            ..Traffic::default()
        };
        traffic.patrols.insert(
            entity,
            VehiclePatrol {
                path: 0x200,
                route: (0..5)
                    .map(|k| Vec3::new(0.0, 0.0, 45.0 * k as f32))
                    .collect(),
                haste: 0.3,
            },
        );
        (traffic, physics, vec![v])
    }

    /// How far `vehicles[0]` goes in `seconds` of patrol, in the order the
    /// game's tick has it: the step, its AI driver, then the inputs of those
    /// nobody drove cleared.
    fn goes(
        traffic: &mut Traffic,
        physics: &mut Physics,
        vehicles: &[ParkedVehicle],
        driven: Option<usize>,
        seconds: f32,
    ) -> f32 {
        let id = vehicles[0].id.unwrap();
        let at = |p: &Physics| p.vehicle_transform(id).unwrap().w_axis.truncate();
        let from = at(physics);
        for _ in 0..(seconds / TICK) as u32 {
            physics.step(TICK);
            traffic.drive(
                physics,
                vehicles,
                driven,
                &crate::pursuers::Assaults::default(),
                TICK,
            );
            crate::game::settle_undriven(physics, traffic, &[id]);
        }
        flat(at(physics) - from).length()
    }

    // One held on its patrol is told of once, with what holds it; one that
    // drives is not.
    #[test]
    fn the_log_names_what_a_truck_on_its_patrol_stands_against() {
        let (mut traffic, mut physics, vehicles) = truck_on_patrol(7, &["Driver"]);
        goes(&mut traffic, &mut physics, &vehicles, None, 8.0);
        assert!(traffic.told_stood.is_empty(), "{:?}", traffic.told_stood);
        let (mut traffic, mut physics, vehicles) = truck_on_patrol(7, &["Driver"]);
        physics.add_static(
            m2_engine::physics::StaticKey::Object(9),
            &m2_engine::CollisionShape::cuboid(Vec3::new(8.0, 3.0, 0.5)),
            Vec3::new(0.0, 3.0, 20.0),
            m2_math::glam::Quat::IDENTITY,
        );
        goes(&mut traffic, &mut physics, &vehicles, None, 25.0);
        let told = &traffic.told_stood;
        assert_eq!(told.len(), 1, "{told:?}");
        assert!(
            told[0].starts_with("traffic 0x7: has stood 5 s on its patrol at (")
                && told[0].ends_with("Object(9) before it"),
            "{told:?}"
        );
    }

    // A truck a contract's layer places with a patrol of its own drives
    // it; without a driver, without an order, or once she has driven it,
    // it stands.
    #[test]
    fn a_placed_truck_drives_its_own_patrol_while_it_has_a_driver() {
        let crew = ["seat_driver", "47c8bcd3"];
        let (mut t, mut p, v) = truck_on_patrol(7, &crew);
        assert!(t.patrols(&v[0]));
        let far = goes(&mut t, &mut p, &v, None, 10.0);
        assert!(far > 50.0, "went {far:.1} m");

        let (mut t, mut p, v) = truck_on_patrol(7, &["47c8bcd3"]);
        assert!(!t.patrols(&v[0]));
        let far = goes(&mut t, &mut p, &v, None, 5.0);
        assert!(far < 1.0, "with no driver went {far:.1} m");

        let (mut t, mut p, v) = truck_on_patrol(7, &crew);
        t.patrols.clear();
        let far = goes(&mut t, &mut p, &v, None, 5.0);
        assert!(far < 1.0, "with no order went {far:.1} m");

        let (mut t, mut p, v) = truck_on_patrol(7, &crew);
        goes(&mut t, &mut p, &v, Some(0), 1.0);
        let far = goes(&mut t, &mut p, &v, None, 5.0);
        assert!(far < 1.0, "hers, went {far:.1} m");
    }

    // Its engine pushes it as the 360's does a car no player is in
    // (0x8219C518, 0.025 m/s² a newton-metre), not by its wheels as hers:
    // five tonnes and all, it is soon at the speed its patrol asks.
    #[test]
    fn a_truck_on_its_patrol_gathers_speed_by_its_engines_own_push() {
        let sped = |aboard: bool| {
            let (mut t, mut p, v) = truck_on_patrol(7, &["seat_driver"]);
            t.patrols.get_mut(&7).unwrap().haste = 0.175;
            let id = v[0].id.unwrap();
            p.set_player_aboard(id, aboard);
            goes(&mut t, &mut p, &v, None, 3.0);
            p.vehicle_speed(id)
        };
        let (alone, aboard) = (sped(false), sped(true));
        assert!(alone > 6.0, "{alone:.2} m/s after 3 s");
        assert!(
            alone > aboard * 1.2,
            "{alone:.2} m/s, {aboard:.2} by its wheels"
        );
    }

    // Its path turns off square, as OilCon002's trucks' do from where they
    // stand: it goes round the corner and on along it. With its inputs
    // cleared before its driver each tick it ran on straight, its front
    // wheels a few degrees off.
    #[test]
    fn a_placed_truck_gets_round_a_corner_of_its_patrol() {
        let (mut t, mut p, v) = truck_on_patrol(7, &["seat_driver"]);
        t.patrols.get_mut(&7).unwrap().route =
            [(0.0, 0.0), (0.0, 12.0), (30.0, 12.0), (90.0, 12.0)]
                .map(|(x, z)| Vec3::new(x, 0.0, z))
                .to_vec();
        let id = v[0].id.unwrap();
        let mut wide = 0.0f32;
        for _ in 0..15 {
            goes(&mut t, &mut p, &v, None, 1.0);
            wide = wide.max(p.vehicle_transform(id).unwrap().w_axis.z);
        }
        let at = p.vehicle_transform(id).unwrap().w_axis.truncate();
        assert!(wide < 20.0, "ran {wide:.1} m on before it turned");
        assert!(at.x > 40.0, "after 15 s at {at:.1}");
    }

    // One that has driven its patrol and is then sent round a corner by the
    // scripts gets round it too: it isn't parked before its move drives it.
    #[test]
    fn a_truck_sent_off_its_patrol_gets_round_a_corner() {
        let (mut t, mut p, v) = truck_on_patrol(7, &["seat_driver"]);
        assert!(goes(&mut t, &mut p, &v, None, 3.0) > 5.0);
        let id = v[0].id.unwrap();
        let at = |p: &Physics| p.vehicle_transform(id).unwrap().w_axis.truncate();
        let z = at(&p).z + 15.0;
        let to = vec![Vec3::new(0.0, 0.0, z), Vec3::new(90.0, 0.0, z)];
        let mut paths = crate::paths::PathMoves::default();
        let mode = m2_game::path_order::PathMode::Oneway;
        paths.start(7, 1, to.clone(), to, mode, Some(0.2), 0.0);
        t.take_orders(7);
        let mut wide = 0.0f32;
        for _ in 0..(15.0 / TICK) as u32 {
            p.step(TICK);
            let none = crate::pursuers::Assaults::default();
            t.drive(&mut p, &v, None, &none, TICK);
            paths.drive(&mut p, &v, None, &|_| Vec::new(), TICK);
            crate::game::settle_undriven(&mut p, &mut t, &[id]);
            wide = wide.max(at(&p).z - z);
        }
        assert!(wide < 12.0, "ran {wide:.1} m past the corner");
        assert!(at(&p).x > 40.0, "after 15 s at {:.1}", at(&p));
    }

    /// Sends the test truck along `route` at `haste` for at most `seconds`: when its
    /// goal ended and how, the nearest it came to each point, and where it
    /// is then.
    fn sent_along(
        route: &[Vec3],
        haste: f32,
        seconds: f32,
    ) -> (Option<(f32, bool)>, Vec<f32>, Vec3) {
        let (_, mut p, v) = truck_on_patrol(7, &["seat_driver"]);
        let id = v[0].id.unwrap();
        let mut paths = crate::paths::PathMoves::default();
        let mode = m2_game::path_order::PathMode::Oneway;
        let r = route.to_vec();
        paths.start(7, 1, r.clone(), r, mode, Some(haste), 0.0);
        let mut near = vec![f32::MAX; route.len()];
        let mut at = Vec3::ZERO;
        for k in 0..(seconds / TICK) as u32 {
            p.step(TICK);
            paths.drive(&mut p, &v, None, &|_| Vec::new(), TICK);
            at = p.vehicle_transform(id).unwrap().w_axis.truncate();
            for (n, to) in near.iter_mut().zip(route) {
                *n = n.min(flat(at - *to).length());
            }
            if let Some(&(by, done)) = paths.take_ended().first() {
                assert_eq!(by, 1);
                return (Some((k as f32 * TICK, done)), near, at);
            }
        }
        (None, near, at)
    }

    // A point the truck passes wide does not hold its path up: the 360 asks
    // only how much of the path is left (0x822BECB0). The second point here
    // juts out to the side, sharper than the truck turns.
    #[test]
    fn a_path_with_a_point_passed_wide_is_driven_to_its_end() {
        let route =
            [(0.0, 5.0), (6.0, 30.0), (0.0, 34.0), (0.0, 90.0)].map(|(x, z)| Vec3::new(x, 0.0, z));
        let (ended, near, at) = sent_along(&route, 0.2, 40.0);
        assert!(near[1] > 3.0, "not passed wide: {near:.1?}");
        assert!(
            ended.is_some_and(|e| e.1),
            "{ended:?} at {at:.1}, {near:.1?}"
        );
        assert!(at.z > 80.0, "done at {at:.1}");
    }

    // As ChiCon009's ambulance is sent off: 4.1 m beside the path's first
    // point, a quarter turn off it, slowly, by points a few metres apart
    // and round square corners, to either side.
    #[test]
    fn sent_off_beside_its_first_point_it_drives_round_corners_to_the_end() {
        for (side, first) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
            let corners = [(4.1, 0.0), (4.1, 48.0), (52.1, 48.0), (52.1, 96.0)]
                .map(|(x, z)| Vec3::new(x * side, 0.0, z * first));
            let mut route = vec![corners[0]];
            for c in corners.windows(2) {
                route.extend((1..=8).map(|k| c[0].lerp(c[1], k as f32 / 8.0)));
            }
            let (ended, near, at) = sent_along(&route, 0.1, 90.0);
            let what = format!("{side} {first}: {ended:?} at {at:.1}, {near:.1?}");
            assert!(ended.is_some_and(|e| e.1), "{what}");
            assert!(flat(at - corners[3]).length() < 8.0, "{what}");
        }
    }

    // A path is not over before it has been driven: beside its far end, the
    // truck goes to its start first (`CarMove` before `MindPathMove`).
    #[test]
    fn a_path_whose_end_is_beside_the_truck_is_still_driven_from_its_start() {
        let route = [Vec3::new(14.0, 0.0, 70.0), Vec3::new(14.0, 0.0, 0.0)];
        let (ended, near, at) = sent_along(&route, 0.2, 60.0);
        assert!(near[0] < 5.0, "never at its start: {near:.1?}");
        assert!(
            ended.is_some_and(|e| e.1 && e.0 > 5.0),
            "{ended:?} at {at:.1}"
        );
        assert!(at.z < 10.0, "done at {at:.1}");
    }

    // Asleep to the scripts a truck on its patrol is one to hold; awake, or
    // off its patrol, or with none, it is not.
    #[test]
    fn a_placed_truck_past_its_distance_is_asleep() {
        let (mut t, _, v) = truck_on_patrol(7, &["seat_driver"]);
        assert!(!t.asleep(&v[0]));
        t.sleep([7].into());
        assert!(t.asleep(&v[0]));
        t.sleep(HashSet::new());
        assert!(!t.asleep(&v[0]));
        t.sleep([7].into());
        t.take_orders(7);
        assert!(!t.asleep(&v[0]));
        t.release(&[7]);
        t.patrols.clear();
        assert!(!t.asleep(&v[0]));
    }

    // The game holds a truck on its patrol still while it is asleep, and
    // lets it go on once awake.
    #[test]
    fn a_truck_asleep_is_held_and_goes_on_awake() {
        let (mut t, mut p, v) = truck_on_patrol(7, &["seat_driver"]);
        let id = v[0].id.unwrap();
        let run = |t: &mut Traffic, p: &mut Physics| {
            crate::game::hold_far(p, t, &v[0], id, Vec3::ZERO, 1000.0);
            goes(t, p, &v, None, 3.0)
        };
        assert!(run(&mut t, &mut p) > 5.0);
        t.sleep([7].into());
        assert!(run(&mut t, &mut p) < 0.01);
        assert!(p.vehicle_held(id));
        t.sleep(HashSet::new());
        assert!(run(&mut t, &mut p) > 5.0);
        assert!(!p.vehicle_held(id));
    }

    // A truck on its patrol told by the scripts to stop, sent somewhere, or
    // its driver's goals cleared, comes to rest and stays: its patrol does
    // not take it up again. Its layer loaded afresh, it drives it.
    #[test]
    fn the_scripts_orders_end_a_placed_trucks_patrol() {
        use crate::paths::PathMoves;
        use m2_game::path_order::PathMode;
        fn stopped(paths: &mut PathMoves) {
            paths.brake(7, 1);
        }
        fn sent(paths: &mut PathMoves) {
            let to = vec![Vec3::new(0.0, 0.0, 45.0)];
            paths.start(7, 1, to.clone(), to, PathMode::Oneway, Some(0.2), 0.0);
        }
        fn cleared(paths: &mut PathMoves) {
            assert!(!paths.stop(7), "on no path of the scripts'");
        }
        fn cleared_on_the_way(paths: &mut PathMoves) {
            sent(paths);
            assert!(paths.stop(7));
        }
        type Told = fn(&mut PathMoves);
        let orders: [(&str, Told); 4] = [
            ("stopped", stopped),
            ("sent", sent),
            ("cleared", cleared),
            ("cleared on the way", cleared_on_the_way),
        ];
        for (what, order) in orders {
            let (mut t, mut p, v) = truck_on_patrol(7, &["seat_driver"]);
            let far = goes(&mut t, &mut p, &v, None, 3.0);
            assert!(far > 5.0, "{what}: on patrol went {far:.1} m");
            let mut paths = PathMoves::default();
            order(&mut paths);
            t.take_orders(7);
            assert!(!t.patrols(&v[0]), "{what}");
            let id = v[0].id.unwrap();
            let at = |p: &Physics| p.vehicle_transform(id).unwrap().w_axis.truncate();
            let mut run = |p: &mut Physics, seconds: f32| {
                let from = at(p);
                for _ in 0..(seconds / TICK) as u32 {
                    p.step(TICK);
                    let none = crate::pursuers::Assaults::default();
                    t.drive(p, &v, None, &none, TICK);
                    paths.drive(p, &v, None, &|_| Vec::new(), TICK);
                    crate::game::settle_undriven(p, &mut t, &[id]);
                }
                flat(at(p) - from).length()
            };
            // The patrol's end is at 180 m; the stand-in brakes at some 0.5 m/s2.
            run(&mut p, 25.0);
            let z = at(&p).z;
            assert!(z < 150.0, "{what}: came to {z:.1}");
            assert!(what != "sent" || z > 40.0, "came to {z:.1}");
            let far = run(&mut p, 5.0);
            assert!(far < 0.5, "{what}: then went {far:.1} m");
            t.release(&[7]);
            assert!(t.patrols(&v[0]), "{what}");
        }
    }

    // The spawners don't take a placed truck for theirs: nothing is sent
    // for it, and it isn't theirs to take away.
    #[test]
    fn a_placed_trucks_patrol_is_no_spawner() {
        let (t, _, v) = truck_on_patrol(7, &["seat_driver"]);
        assert!(!t.owns(7) && !t.is_traffic(7));
        assert!(t.points.is_empty() && t.patrols(&v[0]));
    }

    // Its layer loaded again (a Retry), a truck sets out from where it
    // stands, not for the waypoint its last body had come to.
    #[test]
    fn a_truck_put_out_again_starts_its_patrol_afresh() {
        let (mut t, mut p, mut v) = truck_on_patrol(7, &["seat_driver"]);
        goes(&mut t, &mut p, &v, None, 1.0);
        t.next.insert(7, (4, true));
        goes(&mut t, &mut p, &v, None, 0.1);
        assert_eq!(t.next[&7], (4, true));
        p.remove_vehicle(v[0].id.unwrap());
        v[0].id = Some(p.add_vehicle(&v[0].spec, Vec3::new(0.0, 0.1, 0.0), 0.0));
        goes(&mut t, &mut p, &v, None, 0.1);
        assert!(!t.next[&7].1 && t.next[&7].0 <= 1, "{:?}", t.next[&7]);
    }

    // A driver seated once it is in play: its order is logged again.
    #[test]
    fn a_trucks_order_is_logged_again_when_its_driver_comes() {
        let (mut t, mut p, mut v) = truck_on_patrol(7, &[]);
        let id = v[0].id.unwrap();
        goes(&mut t, &mut p, &v, None, 0.1);
        assert_eq!(t.told[&id], (false, false));
        v[0].crew = vec![("seat_driver".to_owned(), "A Soldier".to_owned())];
        goes(&mut t, &mut p, &v, None, 0.1);
        assert_eq!(t.told[&id], (true, false));
        t.take_orders(7);
        goes(&mut t, &mut p, &v, None, 0.1);
        assert_eq!(t.told[&id], (true, true));
    }

    // What the log says of each of the scripts' vehicles' orders.
    #[test]
    fn the_log_names_each_trucks_order() {
        let (mut t, _, mut v) = truck_on_patrol(7, &["seat_driver"]);
        let said = |t: &Traffic, v: &ParkedVehicle| t.order(v, 7, Vec3::ZERO);
        let line = said(&t, &v[0]);
        assert!(
            line.contains("0x7") && line.contains("a driver aboard"),
            "{line}"
        );
        assert!(
            line.contains("5 points (path entity 0x200, one way)"),
            "{line}"
        );
        t.take_orders(7);
        assert!(said(&t, &v[0]).contains("off its patrol"));
        t.release(&[7]);
        // Under the scripts' guid, one of the layers' own by its entity.
        v[0].spot = Some((7, Vec3::ZERO, 0.0));
        let line = t.order(&v[0], 9, Vec3::ZERO);
        assert!(line.contains("0x9") && line.contains("5 points"), "{line}");
        v[0].spot = None;
        t.patrols.get_mut(&7).unwrap().route.clear();
        assert!(said(&t, &v[0]).contains("no path to drive (path entity 0x200, 0 points)"));
        t.patrols.clear();
        v[0].crew.clear();
        let line = said(&t, &v[0]);
        assert!(
            line.contains("no driver aboard: no patrol of its own"),
            "{line}"
        );
    }

    // The follower's point (0x822E2770) runs on along the patrol from
    // where the vehicle is, round the corner, and back to the start on a
    // closed path.
    #[test]
    fn a_patrol_looks_ahead_along_its_path() {
        let route = [
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, 20.0),
            Vec3::new(20.0, 0.0, 20.0),
            Vec3::new(20.0, 0.0, 0.0),
        ];
        let follow = |next, closed, here| {
            Follower::default()
                .update(
                    &way_on(&route, next, closed, here),
                    here,
                    if closed { 15.0 } else { 10.0 },
                    3.0,
                    0.1,
                )
                .unwrap()
        };
        let p = follow(1, false, Vec3::new(0.0, 0.0, 15.0));
        assert!(p.distance(Vec3::new(5.0, 0.0, 20.0)) < 1e-3, "{p}");
        // Closed: from the last stretch on round to the first point.
        let p = follow(0, true, Vec3::new(10.0, 0.0, 0.0));
        assert!(p.distance(Vec3::new(0.0, 0.0, 5.0)) < 1e-3, "{p}");
    }

    // A boat heading for another just off its line steers away from it;
    // one behind it, or clear of its way, pushes nothing (0x822A7858).
    #[test]
    fn a_boat_steers_round_what_is_in_its_way() {
        let (at, v, ahead) = (Vec2::ZERO, Vec2::new(0.0, 10.0), Vec2::Y);
        let still = |x: f32, y: f32| (Vec2::new(x, y), Vec2::ZERO, 3.0);
        let push = avoidance(at, v, ahead, 6.0, &[still(1.0, 30.0)]);
        assert!(push.x < -0.3, "{push}");
        assert_eq!(
            avoidance(at, v, ahead, 6.0, &[still(0.0, -20.0)]),
            Vec2::ZERO
        );
        assert_eq!(
            avoidance(at, v, ahead, 6.0, &[still(30.0, 30.0)]),
            Vec2::ZERO
        );
    }
}
