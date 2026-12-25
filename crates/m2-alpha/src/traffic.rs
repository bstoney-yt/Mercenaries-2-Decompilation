//! The island's traffic, as its layers place it: each vehicle spawner
//! ([`TrafficPoint`]) in a layer that is in (a state layer, or a static
//! sub-layer the game loaded: `layers_static` holds many, and the game
//! loads only some) spawns a vehicle from its list while the player is
//! within its `ActiveRadius`, again `SecondsPerCycle` after the last one
//! is wrecked. A vehicle with a patrol path drives it; one without stands
//! where its spawner is (the roadblocks' gun trucks). The player can take
//! any of them over.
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
//! Each spawner has one vehicle out at a time. A vehicle the player takes
//! over is still that one, from the 360 code (`Spawner_OccupantGone`
//! 0x82243320, [`m2_engine::spawner_look`]): nothing more is sent while it
//! is out, until it is as far as the leash (field 56) from the spawner,
//! which lets it go, and then `SecondsPerCycle` on. One a `TrafficSpawner`
//! (field 108) sent is never let go, and `SpawnerType` 2 and 5 send once.
//! Inferred: the leash's distance is taken in three dimensions. The port's
//! own: the leash is only run on a vehicle the player has driven; what she
//! holds doesn't count against [`MOST_OUT`] and [`MOST_STANDING`]; and a
//! wreck frees its spawner whatever its type.

use std::collections::{HashMap, HashSet};

use m2_engine::car_driver::{CarDriver, CarInputs, CarState};
use m2_engine::path_follower::{self, Follower};
use m2_engine::path_move::Mover;
use m2_engine::spawner_look::NO_LEASH;
use m2_engine::world::TrafficPoint;
use m2_engine::{Catalogue, Driver, Physics, VehicleControls, VehicleId, WorldIndex};
use m2_engine::{path_search, tank_attack};
use m2_math::glam::{Vec2, Vec3};

use crate::scene::{ParkedVehicle, Scene};

/// Traffic vehicles out at once, at most, of those that drive a path and
/// of those that stand (the alpha's limits, for the frame rate; the
/// game's own aren't known). Apart, so a place full of standing vehicles
/// (the guerrilla HQ) doesn't keep its driving traffic in.
const MOST_OUT: usize = 8;
const MOST_STANDING: usize = 8;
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
/// A spawner still without room says so again each time this many seconds
/// pass (the nightly's `traffic-no-room` alarm counts the lines).
const NO_ROOM_LOG: f32 = 60.0;

/// Why a spawner sends nothing out: its share of the limits is taken.
const NO_ROOM: &str = "no room";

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
    indexed: bool,
    /// Per spawner: seconds before it may spawn again.
    wait: HashMap<u32, f32>,
    /// Spawners whose vehicle is loading, with the seconds it has taken
    /// and how many had arrived for it when it asked.
    loading: HashMap<u32, (f32, u32)>,
    /// Spawners whose vehicle never loaded: they are left be.
    failed: HashSet<u32>,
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
    /// Why a spawner in reach sent nothing out, said once each.
    skipped: HashMap<u32, &'static str>,
    /// Per spawner in reach with no room: for how long, seconds, for the
    /// log ([`Self::tell_no_room`]).
    no_room: HashMap<u32, f32>,
    rng: u32,
}

impl Traffic {
    /// Whether a vehicle placed for `entity` is traffic.
    pub fn owns(&self, entity: u32) -> bool {
        self.points.contains_key(&entity)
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
        self.rng = 0x9e37_79b9;
        eprintln!(
            "traffic: {} spawners ({} with a path)",
            self.points.len(),
            self.points.values().filter(|t| t.route.len() >= 2).count()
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

    /// Spawns what is due near `focus`; `layer_in` says whether a layer
    /// (a state layer, or a static sub-layer) is in.
    pub fn spawn(
        &mut self,
        scene: &Scene,
        focus: Vec3,
        layer_in: impl Fn(Option<u32>) -> bool,
        dt: f32,
    ) {
        let (Some(world), Some(catalogue)) = (&scene.world, &scene.catalogue) else {
            return;
        };
        self.index(&world.index);
        self.pass(
            &scene.vehicles,
            |e| scene.world_loads.get(&e).copied().unwrap_or(0),
            |id| {
                world
                    .physics
                    .vehicle_transform(id)
                    .map(|m| m.w_axis.truncate())
            },
            focus,
            layer_in,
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
                true
            },
        );
    }

    /// One look at every spawner: what became of the vehicles it has
    /// sent, and which spawners ask for one now. `loads` is how many
    /// vehicles have arrived for a spawner, `place` where a vehicle is,
    /// and `request` asks for one of a name (false: it has no model).
    #[allow(clippy::too_many_arguments)]
    fn pass(
        &mut self,
        vehicles: &[ParkedVehicle],
        loads: impl Fn(u32) -> u32,
        place: impl Fn(VehicleId) -> Option<Vec3>,
        focus: Vec3,
        layer_in: impl Fn(Option<u32>) -> bool,
        dt: f32,
        mut request: impl FnMut(u32, &TrafficPoint, &str) -> bool,
    ) {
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
        self.loading
            .retain(|&e, &mut (_, before)| loads(e) <= before);
        // The spawners whose vehicle is out, and of those the ones still
        // the traffic's own; a wreck frees its spawner.
        let mut out: HashSet<u32> = HashSet::new();
        let mut ours: HashSet<u32> = HashSet::new();
        for v in vehicles {
            // Its own, or one of the scripts' that is one of its placed
            // patrol boats (loaded for them first).
            if let Some(e) = v.spot.map(|(e, _, _)| e).or(v.guid)
                && let Some(point) = self.points.get(&e)
            {
                if v.id.is_some_and(|id| self.let_go.contains(&id)) {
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
                } else {
                    out.insert(e);
                    if hers.is_none() {
                        ours.insert(e);
                    }
                }
            }
        }
        let moves = |e: &u32| self.points[e].route.len() >= 2;
        let busy = ours.iter().chain(self.loading.keys());
        let moving = busy.clone().filter(|e| moves(e)).count();
        let standing = busy.count() - moving;
        self.tell_no_room(focus, &out, [standing, moving], dt);
        let mut room = [
            MOST_STANDING.saturating_sub(standing),
            MOST_OUT.saturating_sub(moving),
        ];
        let mut due: Vec<(f32, u32)> = Vec::new();
        let mut skip: Vec<(u32, &'static str)> = Vec::new();
        for t in self.points.values() {
            let d = flat(t.position - focus).length();
            if d > t.spawner.reach()
                || out.contains(&t.entity)
                || self.loading.contains_key(&t.entity)
                || self.failed.contains(&t.entity)
                || self.wait.get(&t.entity).is_some_and(|&w| w > 0.0)
            {
                continue;
            }
            if layer_in(t.layer) {
                due.push((d, t.entity));
            } else {
                skip.push((t.entity, "its layer isn't in"));
            }
        }
        due.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, entity) in due {
            // With both shares taken too, each one due is told apart: the
            // log has to show who is turned away.
            let share = usize::from(self.points[&entity].route.len() >= 2);
            if room[share] == 0 {
                skip.push((entity, NO_ROOM));
                continue;
            }
            let roll = self.roll();
            let t = &self.points[&entity];
            let Some(name) = pick(&t.vehicles, roll) else {
                skip.push((entity, "nothing on its list"));
                continue;
            };
            if !request(entity, t, name) {
                skip.push((entity, "no model for what it picked"));
                continue;
            }
            self.loading.insert(entity, (0.0, loads(entity)));
            self.skipped.remove(&entity);
            self.wait.remove(&entity);
            self.next.remove(&entity);
            self.drivers.remove(&entity);
            self.followers.remove(&entity);
            room[share] -= 1;
        }
        for (entity, why) in skip {
            if self.skipped.insert(entity, why) != Some(why) {
                let t = &self.points[&entity];
                eprintln!(
                    "traffic {entity:#x} ({}) in reach but not out: {why}; list {:?}",
                    t.name, t.vehicles
                );
            }
        }
    }

    /// For the log: each spawner turned away for want of room that is still
    /// in reach (`focus`) with nothing out or loading says so again every
    /// [`NO_ROOM_LOG`]. `busy` is how many stand and drive.
    fn tell_no_room(&mut self, focus: Vec3, out: &HashSet<u32>, busy: [usize; 2], dt: f32) {
        let (points, loading, skipped) = (&self.points, &self.loading, &self.skipped);
        let waits = |e: &u32| {
            skipped.get(e) == Some(&NO_ROOM)
                && !out.contains(e)
                && !loading.contains_key(e)
                && points
                    .get(e)
                    .is_some_and(|t| flat(t.position - focus).length() <= t.spawner.reach())
        };
        self.no_room.retain(|e, _| waits(e));
        for &e in skipped.keys().filter(|e| waits(e)) {
            let t = self.no_room.entry(e).or_insert(0.0);
            let before = (*t / NO_ROOM_LOG).floor();
            *t += dt;
            if (*t / NO_ROOM_LOG).floor() > before {
                eprintln!(
                    "traffic {e:#x}: still no room after {t:.0} s: {} standing and {} moving out",
                    busy[0], busy[1]
                );
            }
        }
    }

    /// Whether vehicle `v` drives a path here.
    pub fn patrols(&self, v: &ParkedVehicle) -> bool {
        v.spot
            .map(|(e, _, _)| e)
            .or(v.guid)
            .and_then(|e| self.points.get(&e))
            .is_some_and(|p| p.route.len() >= 2)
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
        for (i, v) in vehicles.iter().enumerate() {
            let (Some(entity), Some(id)) = (v.spot.map(|(e, _, _)| e).or(v.guid), v.id) else {
                continue;
            };
            let Some(point) = self.points.get(&entity) else {
                continue;
            };
            if driven == Some(i) {
                self.taken.insert(id);
            }
            if v.wrecked || self.taken.contains(&id) || point.route.len() < 2 || assaults.holds(i) {
                continue;
            }
            let Some(at) = physics.vehicle_transform(id) else {
                continue;
            };
            let here = at.w_axis.truncate();
            let route = &point.route;
            let closed = flat(route[0] - route[route.len() - 1]).length() < CLOSED;
            let (mut next, mut done) = *self
                .next
                .entry(entity)
                .or_insert_with(|| (nearest_ahead(route, here), false));
            // A boat's own controller (0x822A7C30) looks ahead by its
            // length x (its speed over its reference speed + 1.5, 1.5 to 2).
            let boat = v.spec.is_boat();
            // Its `Haste`, 0.5 without an `AiPatrol` of its own
            // ([`m2_engine::path_move::patrol_factor`]).
            let haste = m2_engine::path_move::patrol_factor(point.haste);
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
            drive_ai(physics, id, controls);
        }
    }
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
                (t.entity, t.name.clone(), at, forward, t.spawner.reach())
            });
        (best, rejects)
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
                t.spawner.reach(),
                t.spawner.seconds_per_cycle,
                t.route.len(),
                t.haste,
                t.vehicles,
            ));
            if let Some(why) = self.skipped.get(&t.entity) {
                lines.push(format!("    not out: {why}"));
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
mod tests {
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
    fn parked(spec: m2_engine::VehicleSpec, id: VehicleId, entity: u32) -> ParkedVehicle {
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
                    |_| true,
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

    // Both limits full: every spawner due is still turned away by name, and
    // timed from then on; none asks for a vehicle.
    #[test]
    fn a_spawner_met_with_both_limits_full_is_told_it_has_no_room() {
        let mut r = Roadblock::new(0, None, false);
        let new = r.traffic.points[&7].clone();
        let route = vec![Vec3::ZERO, Vec3::new(0.0, 0.0, 50.0)];
        for i in 0..(MOST_STANDING + MOST_OUT) as u32 {
            let mut p = new.clone();
            p.entity = 100 + i;
            if i as usize >= MOST_STANDING {
                p.route = route.clone();
            }
            r.traffic.loading.insert(p.entity, (0.0, 0));
            r.traffic.points.insert(p.entity, p);
        }
        // Two she has only now come to: one standing, one with a path.
        for (entity, route) in [(200, Vec::new()), (201, route)] {
            let mut p = new.clone();
            (p.entity, p.route) = (entity, route);
            r.traffic.points.insert(entity, p);
        }
        for _ in 0..3 {
            r.traffic.pass(
                &[],
                |_| 0,
                |_| None,
                Vec3::ZERO,
                |_| true,
                1.0,
                |_, _, _| panic!("no room for any"),
            );
        }
        for entity in [200, 201] {
            assert_eq!(r.traffic.skipped.get(&entity), Some(&NO_ROOM));
            assert_eq!(r.traffic.no_room.get(&entity), Some(&2.0));
        }
    }

    // For the nightly's log: how long a spawner has gone without room is
    // kept while it waits in reach, and no longer.
    #[test]
    fn the_wait_for_room_is_timed_while_it_lasts() {
        let mut r = Roadblock::new(0, None, false);
        let none = HashSet::new();
        r.traffic.skipped.insert(7, NO_ROOM);
        for _ in 0..3 {
            r.traffic.tell_no_room(Vec3::ZERO, &none, [8, 0], 25.0);
        }
        assert_eq!(r.traffic.no_room.get(&7), Some(&75.0));
        let far = Vec3::new(5_000.0, 0.0, 0.0);
        r.traffic.tell_no_room(far, &none, [8, 0], 25.0);
        assert!(r.traffic.no_room.is_empty(), "out of reach");
        let out = HashSet::from([7]);
        r.traffic.tell_no_room(Vec3::ZERO, &out, [8, 0], 25.0);
        assert!(r.traffic.no_room.is_empty(), "its vehicle is out");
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
                    looks: Default::default(),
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

    // A wreck frees its spawner after its cycle, hers or not, and the old
    // wreck doesn't ask again while the next one loads.
    #[test]
    fn a_wreck_is_replaced_once_after_the_cycle() {
        for hers in [false, true] {
            let mut r = Roadblock::new(2, None, false);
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
