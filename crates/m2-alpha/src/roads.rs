//! Traffic on the island's road network: as many cars, vans and bikes as
//! the area's traffic zone says ([`DensityZone`]), from its vehicle list,
//! driving the roads ([`Road`]) and turning off at the junctions onto the
//! others that meet there ([`Junction`]), the way the PC footage shows
//! them on the Maracaibo Coast Highway. The player can take any of them
//! over.
//!
//! What decides it, and how sure it is:
//! - From the data: the roads' paths and junctions, the zones' outlines,
//!   lists and priorities, the lists' weights, who rides in each vehicle
//!   (`Rider`), each road's width (its record's box) and its kind's
//!   `LaneData` strips and, for some, the one way their traffic goes.
//! - Inferred from samples: that a zone's first count is how many
//!   vehicles are out, and that the zone of highest priority rules; that
//!   a `LaneData` strip of kind 0 is a lane of traffic
//!   ([`m2_engine::population::RoadLanes`]): they drive the
//!   middle of one of the lanes on the right, and only on roads with one
//!   (not the sidewalks, curbs, walls and driveways placed as roads).
//! - From the 360 code ([`m2_engine::road_driver`], 0x822AAD80): each
//!   drives by 0x822AC008 toward the point its path follower gives, along
//!   its lane ([`m2_engine::path_follower`]), at 20 m/s, 10 near
//!   its road's end, stopping short of an end that leads nowhere; it eases off and
//!   stops behind a car (or her) further along its road in its lane
//!   (0x822B8710), stops while a box
//!   just ahead of it meets something, and brakes and holds under
//!   0.5 m/s.
//! - From the 360 code (0x8223DC58, 0x8226C618, 0x8223E508): a one-way
//!   road is entered from one end only, a car comes out on it that way,
//!   and its lane is on its line. A junction all of whose other roads are
//!   closed so lets a car on against the way (Invented, [`keep_right`]).
//! - From the 360 code (0x822BAB20, 0x822C0FD8): off a junction it is at
//!   its new road's near end, turning left in its lowest lane, turning
//!   right in its highest, else in its own lane's number or the highest
//!   ([`road_driver::lane_after`]).
//! - From the 360 code ([`m2_engine::road_population`], 0x822639A0):
//!   how many are out (the zone at her, 2 outside every zone), where new
//!   ones come out (on the upkeep's timed rings along the road network,
//!   ahead of her or behind, each with what may be seen there, by her
//!   camera's real frustum) and when they go (beyond 200 m out of sight,
//!   beyond 250 m always). Nothing takes one away for being stuck.
//! - Each one put out takes its template afresh from the vehicle list of
//!   the zone where it comes out (0x8226C618); one taken away comes again
//!   under its entity with its new model.
//! - One comes out only where its box (0x8226BD10,
//!   [`road_population::spawn_box`]) meets no vehicle or prop, fixed or
//!   loose: 0x82153B30 lets buildings, the ground, debris, winches and AI
//!   occluders by ([`m2_engine::Physics::box_clear`]). Invented: off the roads the
//!   rings are laid from the road she was last on.
//!   Not ported: junctions' stop lines and flow control (no layer read
//!   holds an `RtFlowControl`); the 360's density grid for rings that
//!   ask it; the upkeep of states 7 and 8 (0x8226AE98).

use std::collections::{HashMap, HashSet};

use m2_engine::car_ahead::{self, Order, ReactState};
use m2_engine::car_driver::{CarDriver, CarInputs, CarState};
use m2_engine::path_follower::{self, Follower};
use m2_engine::path_search::Way;
use m2_engine::physics::StaticKey;
use m2_engine::population::{DensityZone, zone_at};
use m2_engine::road_driver::{self, Turn};
use m2_engine::road_population::{self, Mode, Spawner, Viewer};
use m2_engine::road_ring::{self, Flood, RingPoint, RoadNet};
use m2_engine::world::{Junction, Road};
use m2_engine::{Physics, VehicleControls};
use m2_math::glam::{Mat4, Quat, Vec2, Vec3};

use crate::scene::{ParkedVehicle, Scene};
use crate::traffic_log::{self, Held, TrafficLog};

/// A ring point's road must be longer than this, and the point is kept
/// this far off its ends, metres (0x8226A438).
const SHORTEST: f32 = 12.0;
const END_GAP: f32 = 6.0;
/// A point of the way is reached this near, metres.
const ARRIVE: f32 = 6.0;
/// A road's end meets a junction's port this near, metres.
const PORT: f32 = 8.0;
/// Top speed when the template gives none, m/s.
const DEFAULT_TOP: f32 = 20.0;
/// A vehicle not loaded after this many seconds never will be.
const GIVE_UP: f32 = 30.0;
/// Road vehicles' entities, which no layer uses.
pub(crate) const BASE: u32 = 0xf200_0000;

/// One road vehicle: the road it is on, which way, and the point of the
/// road it heads for.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Car {
    road: usize,
    forward: bool,
    next: usize,
    /// Which of the road's lanes on its right it keeps to, inner first
    /// (the outermost there is, where a road has fewer).
    lane: usize,
}

/// A road vehicle's look just ahead of it (0x822B8C68): seconds to the
/// next, whether the last met something, and for how long it has.
#[derive(Clone, Copy, Debug, Default)]
struct Look {
    next: f32,
    blocked: bool,
    blocked_for: f32,
    /// For how long it has stood, seconds, and where, for the log.
    stood: f32,
    stood_at: Vec3,
}

/// A road vehicle's turn through a junction: its points
/// ([`road_driver::turn_path`]), from its last road's end, and the follower
/// that takes it along them.
#[derive(Clone, Debug, Default)]
struct Turning {
    points: Vec<Vec3>,
    /// Half the width of its way from each of them on.
    halves: Vec<f32>,
    follower: Follower,
}

impl Turning {
    /// Lets go of the stretches behind it: the next point is reached, or
    /// passed beside. The follower starts again on what is left, as a
    /// patrol's does (the port's own; it looks for its nearest place only
    /// [`path_follower::window`] on, and would stay on a stretch whose corner
    /// the car has cut).
    fn pass(&mut self, here: Vec3) {
        while let [a, b, ..] = self.points[..] {
            let (at, ab) = (flat(here - a), flat(b - a));
            if flat(b - here).length() >= ARRIVE && at.dot(ab) < ab.length_squared() {
                break;
            }
            self.points.remove(0);
            self.halves.remove(0);
            self.follower.reset();
        }
    }

    /// The one list the 360 lays out for it (0x822C0958, 0x822C1240): what is
    /// left of the turn, then its lane from [`road_driver::ROUTE_IN`] into
    /// its next road, `car`'s. The turn's points count as at the road's start.
    fn way(&self, car: Car, road: &Road) -> (Vec<f32>, Vec<Vec3>, Vec<f32>) {
        let from = road_driver::ROUTE_IN.min(flat_length(&road.points) * 0.1);
        let (on, lane) = laid(road, car, from);
        let mut places = vec![0.0; self.points.len()];
        places.extend(on);
        let mut points = self.points.clone();
        points.extend(lane);
        let mut halves = self.halves.clone();
        halves.resize(points.len(), lane_half(road, car.lane));
        (places, points, halves)
    }
}

/// A road vehicle's way along its road, in its lane: what its turn left it
/// ([`Turning::way`]), or laid from where it is ([`laid`]), and the follower
/// that keeps it there.
#[derive(Clone, Debug)]
struct Along {
    /// The road, which way along it and the lane it is laid for.
    of: (usize, bool, usize),
    /// How far along the road each point lies the way it goes, metres.
    places: Vec<f32>,
    points: Vec<Vec3>,
    /// Half the width of its way from each of them on.
    halves: Vec<f32>,
    follower: Follower,
}

impl Along {
    fn new(car: Car, road: &Road, here: Vec3) -> Self {
        let (places, points) = laid(road, car, gone(road, car.forward, here));
        Self {
            of: (car.road, car.forward, car.lane),
            halves: vec![lane_half(road, car.lane); points.len()],
            places,
            points,
            follower: Follower::default(),
        }
    }

    /// Its turn done, on along the same list with the same follower.
    fn after(turning: Turning, car: Car, road: &Road) -> Self {
        let (places, points, halves) = turning.way(car, road);
        Self {
            of: (car.road, car.forward, car.lane),
            places,
            points,
            halves,
            follower: turning.follower,
        }
    }

    /// Out of the lane it wants into another (0x822C0958, while the mind's
    /// +0x70F bit 0x20 is set): from where it is and a metre on the way it
    /// heads, then in its new lane only from its `speed` and
    /// [`road_driver::LANE_LEAD`] further along the road.
    fn leaving(car: Car, road: &Road, here: Vec3, heading: Vec3, speed: f32) -> Self {
        let at = gone(road, car.forward, here);
        let from = (at + speed + road_driver::LANE_LEAD).clamp(0.0, flat_length(&road.points));
        let (mut places, mut points) = laid(road, car, from);
        let mut halves = vec![lane_half(road, car.lane); points.len()];
        places.splice(0..0, [at, at + 1.0]);
        points.splice(0..0, [here, here + heading]);
        halves.splice(0..0, [road_driver::LANE_LEAD_HALF; 2]);
        Self {
            of: (car.road, car.forward, car.lane),
            places,
            points,
            halves,
            follower: Follower::default(),
        }
    }

    /// How far along its road its follower last had it the way it goes,
    /// metres.
    fn place(&self) -> Option<f32> {
        let at = self.follower.nearest()?;
        let (from, to) = (self.places[at.seg], *self.places.get(at.seg + 1)?);
        Some(from + (to - from) * at.t)
    }
}

/// How far along its road `here` is, going `forward` or not, metres.
fn gone(road: &Road, forward: bool, here: Vec3) -> f32 {
    let along = place_along(&road.points, here);
    if forward {
        along
    } else {
        flat_length(&road.points) - along
    }
}

/// The points of a car's lane from `from` metres along its road the way it
/// goes: one where each whole [`road_driver::ROUTE_STEP`] begins, or
/// [`road_driver::ROUTE_LEAST`] equal steps where that makes fewer, all
/// [`road_driver::ROUTE_RIGHT`] right of its middle (0x822E55A0). Then the
/// lane's end (the port's, which turns off there), where the turn's own
/// points begin, so without that. With how far along each lies.
fn laid(road: &Road, car: Car, from: f32) -> (Vec<f32>, Vec<Vec3>) {
    let length = flat_length(&road.points);
    let sloped = road
        .points
        .windows(2)
        .map(|w| w[0].distance(w[1]))
        .sum::<f32>()
        / length.max(1e-3);
    let rest = (length - from).max(0.0);
    // Rounded down (0x8285D5F0).
    let steps = (rest / road_driver::ROUTE_STEP) as usize;
    let (steps, step) = if steps < road_driver::ROUTE_LEAST {
        let n = road_driver::ROUTE_LEAST;
        (n, rest / n as f32)
    } else {
        (steps, road_driver::ROUTE_STEP)
    };
    let mut places = Vec::with_capacity(steps + 1);
    let mut points: Vec<Vec3> = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let (at, right) = if i < steps {
            (from + i as f32 * step, road_driver::ROUTE_RIGHT)
        } else {
            (length, 0.0)
        };
        let s = if car.forward { at } else { length - at };
        // `lane` counts the slope in.
        let (p, dir) = lane(road, s * sloped, car.forward, car.lane);
        let p = p + right_of(dir) * right;
        // Not one on top of the last (`PathList_Append` 0x822E4BF8).
        if points.last().is_none_or(|l| l.distance_squared(p) >= 0.3) {
            places.push(at);
            points.push(p);
        }
    }
    (places, points)
}

/// How long a road vehicle (or a truck on its patrol) has stood when the
/// log says what for, seconds, and how far it may creep meanwhile, metres.
pub(crate) const STOOD: f32 = 5.0;
pub(crate) const CREEP: f32 = 1.0;

/// Where a road vehicle is, by its road, way and lane, for those behind
/// it (the 360's road registry, store 0x8365739C).
#[derive(Clone, Copy, Debug)]
struct OnRoad {
    entity: u32,
    road: usize,
    forward: bool,
    lane: usize,
    at: Vec3,
    /// How far along its road it is, metres ([`place_along`]).
    along: f32,
    velocity: Vec3,
}

#[derive(Debug, Default)]
pub struct RoadTraffic {
    indexed: bool,
    /// The vehicle lists asked for so far, by id: the vehicles that
    /// drive on roads (template names and weights).
    lists: HashMap<u32, Vec<(String, f32)>>,
    /// Road index by entity.
    by_entity: HashMap<u32, usize>,
    /// Each junction's middle.
    middles: Vec<Vec3>,
    /// Per road entity: the junctions it meets and the port where.
    ends: HashMap<u32, Vec<(usize, Vec3)>>,
    cars: HashMap<u32, Car>,
    /// The turn each is making, till it is on its next road.
    turns: HashMap<u32, Turning>,
    /// Its way along its road, once it is on it.
    along: HashMap<u32, Along>,
    /// Each one's look ahead ([`Look`]) and its driver and what its
    /// input holds ([`m2_engine::car_driver`]).
    looks: HashMap<u32, Look>,
    drivers: HashMap<u32, (CarDriver, CarInputs)>,
    /// Each one's reaction to a car close ahead
    /// ([`m2_engine::car_ahead`]) and the controls it last sent.
    reactions: HashMap<u32, (ReactState, VehicleControls)>,
    /// Ones asked for, with the seconds they have taken to load.
    loading: HashMap<u32, f32>,
    /// Ones she has driven: hers now.
    taken: HashSet<u32>,
    /// Templates that won't load, left out.
    refused: HashSet<String>,
    made: u32,
    rng: u32,
    /// The network as the 360's traffic manager floods it, and each of
    /// its roads' index among the roads.
    net: Option<RoadNet>,
    net_roads: Vec<usize>,
    /// The road she was last on or by, how far along and which way she
    /// faced along it.
    on_road: Option<(usize, f32, i32)>,
    spawner: Spawner,
    /// Where the rotating look at those out starts next.
    cursor: usize,
    /// Those taken away, to come again, and those of them coming again
    /// with where (their new model loading).
    resting: HashSet<u32>,
    reloading: HashMap<u32, Vec3>,
    /// How many were wanted out when last looked at.
    wanted: usize,
    /// Her place last frame, for her speed.
    last_focus: Option<Vec3>,
    /// Each one's wanted lane (the one it came out in) and its
    /// lane-change flag ([`road_driver::choose_lane`]).
    lane_wanted: HashMap<u32, (usize, bool)>,
    /// What the log said of those that stood.
    #[cfg(test)]
    told: Vec<String>,
    /// The people timers (0x8380ECD4, 0x8380ECE0), the placer's turn
    /// counter (0x8380ECD0) and the passers-by made so far.
    people_timers: m2_engine::population::PeopleTimers,
    people_turn: u32,
    walkers_made: u32,
    /// `--traffic-log`: none unless asked for ([`Self::log_to`]).
    log: Option<Box<TrafficLog>>,
}

/// A place for one to come out ([`RoadTraffic::places_on`]): the road,
/// its way, metres along, the zone's vehicle list, the lane, the place
/// and the way it faces.
type Place = (usize, bool, f32, u32, usize, Vec3, Vec3);

impl RoadTraffic {
    /// Whether vehicle `v` is road traffic.
    pub fn owns(&self, v: &ParkedVehicle) -> bool {
        v.spot.is_some_and(|(e, _, _)| self.cars.contains_key(&e))
    }

    /// Logs each road car to a file from now on ([`TrafficLog`]), or no
    /// longer; one it already logs to goes on.
    pub fn log_to(&mut self, path: Option<&std::path::Path>) -> anyhow::Result<()> {
        self.log = match (self.log.take(), path) {
            (Some(log), Some(path)) if log.is_at(path) => Some(log),
            (_, Some(path)) => Some(Box::new(TrafficLog::create(path)?)),
            (_, None) => None,
        };
        Ok(())
    }

    /// Its log, to go on in the next world ([`Self::keep_log`]).
    pub fn take_log(&mut self) -> Option<Box<TrafficLog>> {
        self.log.take()
    }

    /// Goes on with the log of the world before this one, if it had one:
    /// [`Self::log_to`] then leaves what it wrote.
    pub fn keep_log(&mut self, log: Option<Box<TrafficLog>>) {
        self.log = log;
        if let Some(log) = &mut self.log {
            log.new_world();
        }
    }

    /// How many are out, but for those she took.
    fn live(&self) -> usize {
        self.cars.keys().filter(|e| !self.taken.contains(e)).count()
    }

    /// How many are out and how many were last wanted, for the log.
    pub fn tally(&self) -> (usize, usize) {
        (self.live(), self.wanted)
    }

    fn index(&mut self, roads: &[Road], junctions: &[Junction]) {
        if self.indexed {
            return;
        }
        self.indexed = true;
        self.rng = 0x2545_f491;
        self.net = Some(RoadNet::new(roads, junctions));
        self.net_roads = roads
            .iter()
            .enumerate()
            .filter(|(_, r)| r.drivable() && r.points.len() >= 2)
            .map(|(i, _)| i)
            .collect();
        self.by_entity = roads
            .iter()
            .enumerate()
            .map(|(i, r)| (r.entity, i))
            .collect();
        self.middles = junctions.iter().map(|j| j.position).collect();
        for (j, junction) in junctions.iter().enumerate() {
            for &(road, port) in &junction.ports {
                self.ends.entry(road).or_default().push((j, port));
            }
        }
        eprintln!(
            "road traffic: {} roads, {} junctions",
            roads.len(),
            junctions.len()
        );
    }

    /// What vehicle list `id` sends onto the roads: its entries that are
    /// cars, vans or bikes.
    fn list(&mut self, id: u32, templates: &m2_engine::Templates) -> &[(String, f32)] {
        self.lists.entry(id).or_insert_with(|| {
            templates
                .list_of(id)
                .into_iter()
                .filter(|(name, _)| {
                    templates
                        .get(name)
                        .is_some_and(|t| matches!(t.vehicle, Some(m2_engine::VehicleKind::Car)))
                })
                .collect()
        })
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

    /// Keeps the road traffic round her as the 360's upkeep does
    /// ([`road_population`]): takes away those the band and her view say
    /// go, then puts out the rings due while fewer are out than the zone
    /// at `focus` wants (of the zones whose layer is in: `layer_in`).
    /// `viewer` is her camera this frame; without it nothing comes or
    /// goes.
    pub fn spawn(
        &mut self,
        scene: &mut Scene,
        focus: Vec3,
        viewer: Option<Viewer>,
        layer_in: impl Fn(u32) -> bool,
        dt: f32,
    ) {
        let (Some(world), Some(catalogue)) = (&mut scene.world, &scene.catalogue) else {
            return;
        };
        let index = &world.index;
        self.index(&index.roads, &index.junctions);
        for t in self.loading.values_mut() {
            *t += dt;
        }
        self.loading.retain(|_, t| *t < GIVE_UP);
        // One coming again is out once its new model stands where it was
        // put; one whose model never came stays taken away.
        let vehicles = &scene.vehicles;
        let loading = &self.loading;
        let mut back = Vec::new();
        self.reloading.retain(|&e, &mut at| {
            let here = vehicles
                .iter()
                .any(|v| v.spot.is_some_and(|(x, p, _)| x == e && p == at));
            if here || !loading.contains_key(&e) {
                back.push((e, here));
                false
            } else {
                true
            }
        });
        for (e, here) in back {
            if here {
                self.resting.remove(&e);
            } else {
                self.cars.remove(&e);
                self.turns.remove(&e);
                self.along.remove(&e);
            }
        }
        let her_speed = self
            .last_focus
            .filter(|_| dt > 0.0)
            .map_or(0.0, |p| flat(focus - p).length() / dt);
        self.last_focus = Some(focus);
        let Some(viewer) = viewer else {
            return;
        };
        let her_car = scene
            .player
            .as_ref()
            .and_then(|p| p.driving)
            .and_then(|i| scene.vehicles.get(i));
        let in_vehicle = her_car.is_some();
        let afloat_or_flying = her_car.is_some_and(|v| v.spec.is_boat() || v.spec.is_helicopter());
        let height = world
            .physics
            .cast_ray(focus + Vec3::Y * 0.5, Vec3::NEG_Y, 100.0)
            .map_or(100.0, |(d, _)| (d - 0.5).max(0.0));
        let zones: Vec<&DensityZone> = index.zones.iter().filter(|z| layer_in(z.layer)).collect();
        let zone = zone_at(zones.iter().copied(), focus.x, focus.z);
        let (zv, zp) = zone.map_or(
            (
                road_population::DEFAULT_WANTED,
                road_population::DEFAULT_WANTED,
            ),
            |z| (z.vehicles, z.people),
        );
        let mode = Mode::of(zv, zp, height, afloat_or_flying);
        // A pursuit on (a faction after her, [`crate::npc::People::pursuit`];
        // inferred to be the 360's pursuit flag 0x82F0BF08): no doubling.
        let pursuit = !scene.people.pursuit.is_empty();
        let wanted = road_population::wanted(zone.map(|z| z.vehicles), mode, in_vehicle, pursuit);
        self.wanted = wanted;

        // Those that go (0x82263590): a rotating few looked at a frame,
        // at most two taken.
        let ours: Vec<usize> = scene
            .vehicles
            .iter()
            .enumerate()
            .filter(|(_, v)| {
                v.id.is_some()
                    && v.spot.is_some_and(|(e, _, _)| {
                        self.cars.contains_key(&e) && !self.taken.contains(&e)
                    })
            })
            .map(|(i, _)| i)
            .collect();
        let mut taken = 0;
        for k in 0..ours.len().min(road_population::LOOK_AT) {
            if taken >= road_population::MOST_TAKEN {
                break;
            }
            let i = ours[(self.cursor + k) % ours.len()];
            let v = &mut scene.vehicles[i];
            let Some((e, at, _)) = v.spot else {
                continue;
            };
            let here =
                v.id.and_then(|id| world.physics.vehicle_transform(id))
                    .map_or(at, |m| m.w_axis.truncate());
            let d = viewer.distance(here, in_vehicle);
            if road_population::despawns(d, viewer.sees(here)) {
                if let Some(id) = v.id.take() {
                    world.physics.remove_vehicle(id);
                }
                self.cars.remove(&e);
                self.turns.remove(&e);
                self.along.remove(&e);
                self.looks.remove(&e);
                self.drivers.remove(&e);
                self.resting.insert(e);
                taken += 1;
            }
        }
        self.cursor = if ours.is_empty() {
            0
        } else {
            (self.cursor + road_population::LOOK_AT) % ours.len()
        };

        // Those that come (0x8226ADB0).
        let live = self.live();
        let room = road_population::MOST_A_FRAME.min(wanted.saturating_sub(live));
        let Some(flood) = self.flood(focus, viewer.look) else {
            return;
        };
        let coin = self.roll();
        // Those put out and not yet in the world (loading, or coming
        // again), by their boxes: the world's box test can't see them.
        let mut stands: Vec<(Vec3, Vec3)> = scene
            .vehicles
            .iter()
            .filter(|v| v.id.is_none())
            .filter_map(|v| v.spot)
            .filter(|(e, _, _)| self.cars.contains_key(e))
            .map(|(_, at, yaw)| {
                road_population::spawn_box(at, Vec3::new(yaw.sin(), 0.0, yaw.cos()))
            })
            .collect();
        // Which statics keep one from coming out: the props
        // (`_PropPhysics`, fixed or loose), not the buildings.
        let props = &scene.props;
        let db = &index.template_db;
        let blocks = |k: StaticKey| {
            let template = match k {
                StaticKey::Object(i) => index.objects.get(i).map(|o| o.template),
                StaticKey::Entity(e) => props.get(e).map(|(p, _)| p.template),
                StaticKey::Cell(_) | StaticKey::Member(..) => None,
            };
            template.is_some_and(|t| db.prop_physics.contains_key(&t))
        };
        let mut places = Vec::new();
        let mut spawner = self.spawner;
        spawner.step(dt, mode, !in_vehicle, her_speed, coin, room, &mut |ask| {
            let found = self.places_on(
                &index.roads,
                &zones,
                &flood,
                ask,
                mode,
                &viewer,
                in_vehicle,
                &world.physics,
                &blocks,
                &mut stands,
            );
            let n = found.len();
            places.extend(found);
            n
        });
        self.spawner = spawner;
        // Passers-by, while fewer are about than the zone wants (outside
        // every zone, 2: 0x82233B88), unless she is afloat or flying high
        // (0x82266090).
        let walkers = if afloat_or_flying && height >= m2_engine::population::PEOPLE_LIFTED {
            Vec::new()
        } else {
            let wanted = zone.map_or(road_population::DEFAULT_WANTED, |z| z.people) as usize;
            let short = wanted.saturating_sub(scene.people.walkers_out());
            let clear = (
                &world.physics,
                &blocks as &dyn Fn(StaticKey) -> bool,
                &stands[..],
            );
            self.place_people(
                (index, &zones),
                &flood,
                &viewer,
                (in_vehicle, focus),
                clear,
                short,
                mode,
                dt,
            )
        };
        let mut loads = Vec::new();
        for (road, forward, s, list, pick, at, dir) in places {
            let r = &index.roads[road];
            let yaw = dir.x.atan2(dir.z);
            let car = Car {
                road,
                forward,
                next: next_point(&r.points, s, forward),
                lane: pick,
            };
            let roll = self.roll();
            let list = self.list(list, &index.template_db).to_vec();
            let weights: Vec<(u32, f32)> = list
                .iter()
                .enumerate()
                .filter(|(_, (n, _))| !self.refused.contains(n))
                .map(|(i, (_, w))| (i as u32, *w))
                .collect();
            let Some(pick) = m2_engine::population::pick(&weights, roll) else {
                continue;
            };
            let name = list[pick as usize].0.clone();
            let models =
                crate::mission::template_models(&name, &index.template_db, &catalogue.vehicles);
            if models.is_empty() {
                eprintln!("road traffic: no model for {name}; left out");
                self.refused.insert(name);
                continue;
            }
            // Each one out takes its template afresh from the zone's list
            // where it comes out (0x8226C618 through 0x82233A30 and
            // 0x82249B90), one taken away coming again under its entity.
            let rest = self
                .resting
                .iter()
                .copied()
                .find(|e| !self.reloading.contains_key(e));
            let entity = match rest {
                Some(e) => {
                    self.reloading.insert(e, at);
                    e
                }
                None => {
                    self.made += 1;
                    BASE + self.made - 1
                }
            };
            let crew = index.template_db.crew(&name);
            eprintln!(
                "road traffic {entity:#x}: {name} as {} at ({:.0}, {:.0}, {:.0}) on road {:#x} ({mode:?}, wants {wanted}), crew {crew:?}",
                models[0].label, at.x, at.y, at.z, r.entity,
            );
            loads.push((entity, at, yaw, crew, models));
            self.cars.insert(entity, car);
            self.loading.insert(entity, 0.0);
        }
        for (entity, at, yaw, crew, models) in loads {
            // It comes up over its time (`SpawnRequest_Create` 0x8226C2F0).
            scene.spawn_fades.ask(entity);
            scene.load_world_vehicle(entity, at, yaw, crew, models);
        }
        for w in walkers {
            scene.people.place_walker(w);
        }
    }

    /// A retry load's transients (`World_RemoveTransients`, 0x82211670):
    /// every road vehicle goes, as the 360 removes every object its
    /// traffic manager made (flag 0x40, set at 0x82265810), the ones she
    /// has driven too (inferred: only she and what hangs under her keep
    /// theirs, 0x82211598, and she is out of her seat by then here). They
    /// rest under their entities to come again, as those taken away do.
    /// Returns how many went.
    pub fn remove_for_load(
        &mut self,
        vehicles: &mut [ParkedVehicle],
        mut physics: Option<&mut Physics>,
    ) -> usize {
        let mut gone = 0;
        for v in vehicles {
            let Some((e, _, _)) = v.spot else {
                continue;
            };
            if !self.cars.contains_key(&e) {
                continue;
            }
            if let Some(id) = v.id.take()
                && let Some(physics) = physics.as_deref_mut()
            {
                physics.remove_vehicle(id);
            }
            self.resting.insert(e);
            gone += 1;
        }
        self.cars.clear();
        self.turns.clear();
        self.looks.clear();
        self.along.clear();
        self.drivers.clear();
        self.reactions.clear();
        self.loading.clear();
        self.reloading.clear();
        self.taken.clear();
        gone
    }

    /// Whether `entity` is a road vehicle taken away, waiting to come
    /// again (not to be put back where it stood).
    pub fn resting(&self, entity: u32) -> bool {
        self.resting.contains(&entity)
    }

    /// The road network flooded out from her at `focus`, looking `look`
    /// (0x822644E0): from the road she is on or by, else the last she was
    /// (inferred: what the 360 does off the roads isn't traced).
    fn flood(&mut self, focus: Vec3, look: Vec3) -> Option<Flood> {
        let net = self.net.as_ref()?;
        if let Some((road, frac, _)) = net.nearest(focus) {
            let frac = frac.clamp(0.001, 0.999);
            let dir = road_ring::facing_along(&net.roads[road], frac, focus, look, road_ring::NEAR);
            self.on_road = Some((road, frac, dir));
        }
        let (road, frac, dir) = self.on_road?;
        Flood::new(net, road, frac, dir, road_ring::REACH)
    }

    /// Passers-by put out as the 360's people timers do
    /// ([`m2_engine::population::PeopleTimers`]): the far ring is 62 to 70
    /// m out along the roads from her (the flood the vehicles use, 0x8362C000
    /// built by 0x822644E0), the near ring 8 m along the road nearest a
    /// probe 50 m ahead of her look within 40 m (`ViewProbe_Near`
    /// 0x822659F0). Each spot the ring meets (0x8226A438) takes a group of 1
    /// or 2 on the road's walkway, on the side a counter turned each spot
    /// picks (0x8380ECD0's bit 2), the second 1.5 to 3.5 m on along it; a
    /// spot must pass [`m2_engine::population::person_spot`]. Inferred: the
    /// near probe looks straight ahead (its angle argument isn't read).
    /// `zones` are those whose layer is in, as for the vehicles.
    /// A group's first spot must also find its box clear (0x8226BD10, the
    /// vehicles' box: [`road_population::spawn_box`] along the walkway)
    /// of vehicles and props, and of vehicles put out and not yet in the
    /// world (`clear`: the physics, which statics block, and those
    /// boxes). From the 360 code: the placer hands 0x8226C618 its request
    /// with +0x4B clear at each ring point (0x8226A438), so the box test
    /// runs once, at the spot, before the group is spread round it; once
    /// a person is made, +0x4B is set and no later test of that request
    /// runs it.
    #[allow(clippy::too_many_arguments)]
    fn place_people(
        &mut self,
        (index, zones): (&m2_engine::world::WorldIndex, &[&DensityZone]),
        flood: &Flood,
        viewer: &Viewer,
        (in_vehicle, focus): (bool, Vec3),
        (physics, blocks, stands): ClearTest<'_>,
        short: usize,
        mode: Mode,
        dt: f32,
    ) -> Vec<m2_engine::world::SpawnPoint> {
        use m2_engine::population as pop;
        let mut out = Vec::new();
        // Random numbers for the timers and for the groups.
        let rolls: Vec<f32> = (0..16).map(|_| self.roll()).collect();
        let (timer_rolls, group_rolls) = rolls.split_at(8);
        let mut timer_roll = timer_rolls.iter().copied().cycle();
        let mut group_roll = group_rolls.iter().copied().cycle();
        let mut roll = || timer_roll.next().unwrap_or(0.5);
        let Some(net) = self.net.as_ref() else {
            return out;
        };
        let look = viewer.look.with_y(0.0).normalize_or(Vec3::Z);
        let near = net
            .nearest_within(focus + look * pop::NEAR_PROBE, pop::PROBE_ROAD)
            .and_then(|(road, frac, _)| {
                Flood::new(net, road, frac.clamp(0.001, 0.999), 1, road_ring::REACH)
            });
        let mut timers = self.people_timers;
        let (mut turn, mut made) = (self.people_turn, self.walkers_made);
        let net_roads = &self.net_roads;
        let mut put = |ring: pop::PeopleRing| {
            let from = if ring.near {
                near.as_ref()
            } else {
                Some(flood)
            };
            let Some(from) = from else {
                return 0;
            };
            let mut placed = 0;
            for p in from.ring(ring.radius) {
                if placed >= ring.count {
                    break;
                }
                let Some(&road) = net_roads.get(p.road) else {
                    continue;
                };
                let length = net.roads[p.road].length;
                let side = if turn & 2 != 0 { -1.0 } else { 1.0 };
                turn = (turn + 1) % 4;
                let along = p.frac * length;
                let group = pop::people_group(group_roll.next().unwrap_or(0.0));
                let gap = pop::group_gap(group_roll.next().unwrap_or(0.0));
                let mut members = Vec::new();
                for k in 0..group {
                    let entity = m2_engine::world::WALKER_BASE + made + k as u32;
                    let Some(w) =
                        index.walker_at(zones, road, along + gap * k as f32, side, entity)
                    else {
                        break;
                    };
                    let at = w.position;
                    let flat = Vec2::new(at.x - focus.x, at.z - focus.z).length();
                    let seen = viewer.sees(at + Vec3::Y * 0.9);
                    let from_viewer = viewer.distance(at, in_vehicle);
                    if !pop::person_spot(flat, at.y - focus.y, seen, from_viewer) {
                        break;
                    }
                    if k == 0
                        && !people_box_clear(at, w.rotation * Vec3::Z, physics, blocks, stands)
                    {
                        break;
                    }
                    members.push(w);
                }
                if members.len() == group {
                    made += group as u32;
                    placed += group;
                    out.extend(members);
                }
            }
            placed
        };
        let n = timers.step(dt, mode == Mode::Sparse, short, &mut roll, &mut put);
        self.people_timers = timers;
        self.people_turn = turn;
        self.walkers_made = made;
        if n > 0 {
            eprintln!(
                "passers-by: {n} put out on the rings ({mode:?}, {short} wanted): {:?}",
                out.iter()
                    .map(|w| (w.position.x.round(), w.position.z.round()))
                    .collect::<Vec<_>>()
            );
        }
        out
    }

    /// Up to `ask.count` places on its ring (0x8226A438): on her side the    /// ask says, on a road over [`SHORTEST`] long, kept [`END_GAP`] off
    /// its ends; far enough from her and no farther than
    /// [`road_population::FARTHEST`], seen or not as the ask says, passing
    /// the vehicles' keep test, clear of the others, and in a zone that
    /// sends vehicles.
    #[allow(clippy::too_many_arguments)]
    fn places_on(
        &mut self,
        roads: &[Road],
        zones: &[&DensityZone],
        flood: &Flood,
        ask: road_population::Ask,
        mode: Mode,
        viewer: &Viewer,
        in_vehicle: bool,
        physics: &Physics,
        blocks: &dyn Fn(StaticKey) -> bool,
        stands: &mut Vec<(Vec3, Vec3)>,
    ) -> Vec<Place> {
        let mut out = Vec::new();
        let side = if ask.behind { -1 } else { 1 };
        let points: Vec<RingPoint> = flood
            .ring(ask.radius)
            .into_iter()
            .filter(|p| p.side == side)
            .collect();
        for p in points {
            if out.len() >= ask.count {
                break;
            }
            let Some(length) = self.net.as_ref().map(|n| n.roads[p.road].length) else {
                break;
            };
            if length <= SHORTEST {
                continue;
            }
            let gap = END_GAP / length;
            let s = p.frac.clamp(gap, 1.0 - gap) * length;
            let road = self.net_roads[p.road];
            let r = &roads[road];
            // The one way of a one-way road (0x8226C618).
            let forward = r.one_way().unwrap_or((p.dir == 1) != ask.toward);
            let lanes = r.lane_offsets().len().max(1);
            let pick = ((self.roll() * lanes as f32) as usize).min(lanes - 1);
            let (at, dir) = lane(r, s, forward, pick);
            let d = viewer.distance(at, in_vehicle);
            if d < ask.least || d > road_population::FARTHEST {
                continue;
            }
            let seen = viewer.sees(at);
            if !ask.seen.allows(seen) || !road_population::spawn_keeps(d, seen, mode) {
                continue;
            }
            // Its box clear of vehicles and props (0x8226BD10, 0x82153B30), and
            // of those put out this frame, not yet in it.
            let (lo, hi) = road_population::spawn_box(at, dir);
            let meets = |o: &(Vec3, Vec3)| lo.cmple(o.1).all() && hi.cmpge(o.0).all();
            if !physics.box_clear(lo, hi, blocks) || stands.iter().any(meets) {
                continue;
            }
            let Some(zone) = zone_at(zones.iter().copied(), at.x, at.z)
                .filter(|z| z.vehicles > 0 && z.vehicle_list != 0)
            else {
                continue;
            };
            stands.push((lo, hi));
            out.push((road, forward, s, zone.vehicle_list, pick, at, dir));
        }
        out
    }

    /// Drives the road traffic; `driven` is the vehicle she is in.
    pub fn drive(
        &mut self,
        physics: &mut Physics,
        vehicles: &[ParkedVehicle],
        roads: &[Road],
        driven: Option<usize>,
        player: Option<Vec3>,
        dt: f32,
    ) {
        let mut log = self.log.take();
        if let Some(log) = &mut log {
            log.begin();
        }
        self.drive_logged(
            physics,
            vehicles,
            roads,
            driven,
            player,
            dt,
            log.as_deref_mut(),
        );
        if let Some(log) = &mut log {
            log.end(dt);
        }
        self.log = log;
    }

    /// [`Self::drive`], telling `log` of each one as it stands. The log is
    /// only told: nothing here reads it.
    #[allow(clippy::too_many_arguments)]
    fn drive_logged(
        &mut self,
        physics: &mut Physics,
        vehicles: &[ParkedVehicle],
        roads: &[Road],
        driven: Option<usize>,
        player: Option<Vec3>,
        dt: f32,
        mut log: Option<&mut TrafficLog>,
    ) {
        if !self.indexed {
            return;
        }
        // Each road vehicle's road, way and lane, and her vehicle (the
        // 360's road registry, 0x82265540).
        let mine: Vec<OnRoad> = vehicles
            .iter()
            .filter_map(|v| {
                let (e, _, _) = v.spot?;
                let car = self.cars.get(&e)?;
                let m = physics.vehicle_transform(v.id?)?;
                Some(OnRoad {
                    entity: e,
                    road: car.road,
                    forward: car.forward,
                    lane: car.lane,
                    at: m.w_axis.truncate(),
                    along: place_along(&roads[car.road].points, m.w_axis.truncate()),
                    velocity: physics.vehicle_velocity(v.id?),
                })
            })
            .collect();
        let her_car = driven
            .and_then(|i| vehicles.get(i)?.id)
            .and_then(|id| physics.vehicle_transform(id))
            .map(|m| {
                let id = driven.and_then(|i| vehicles.get(i)?.id);
                (
                    m.w_axis.truncate(),
                    id.map_or(Vec3::ZERO, |id| physics.vehicle_velocity(id)),
                    true,
                )
            })
            // On foot she has no vehicle class (0x82255118).
            .or(player.map(|p| (p, Vec3::ZERO, false)));
        for (i, v) in vehicles.iter().enumerate() {
            let (Some((entity, _, _)), Some(id)) = (v.spot, v.id) else {
                continue;
            };
            let Some(mut car) = self.cars.get(&entity).copied() else {
                continue;
            };
            if driven == Some(i) {
                self.taken.insert(entity);
            }
            if v.wrecked || self.taken.contains(&entity) {
                if let Some(log) = log.as_deref_mut()
                    && let Some(at) = physics.vehicle_transform(id)
                {
                    log.car(&traffic_log::Car {
                        entity,
                        road: roads[car.road].entity,
                        forward: car.forward,
                        lane: car.lane,
                        at: at.w_axis.truncate(),
                        heading: at.transform_vector3(Vec3::Z).with_y(0.0),
                        speed: physics.vehicle_speed(id),
                        want: Some(0.0),
                        held: if v.wrecked {
                            Held::Wrecked
                        } else {
                            Held::Taken
                        },
                    });
                }
                continue;
            }
            let Some(at) = physics.vehicle_transform(id) else {
                continue;
            };
            let here = at.w_axis.truncate();
            if let Some(turning) = self.turns.get_mut(&entity) {
                turning.pass(here);
            }
            // Along the road to its end, then on at the junction there.
            for _ in 0..4 {
                let r = &roads[car.road];
                let target = lane_point(r, car.next, car.forward, car.lane);
                // The port's own (invented): one that comes out of its turn
                // wide of its lane, more than `ARRIVE` from its road's first
                // point, is on its road all the same. Else it would back up
                // to that point first. Not before its turn's points are
                // behind it: where two roads meet sharply, the end of the one
                // can lie on the other.
                let on_it = self.turns.get(&entity).is_some_and(|t| t.points.len() < 2)
                    && !off_ends(&r.points, here)
                    && off_line(&r.points, here) < r.width / 2.0;
                // Or its follower has it past that point, however far to the
                // side. The port's own (inferred): the 360 ticks off no
                // points. It goes by how far along its road it is (+0x18),
                // and is on its next road from 1.5 m before the end
                // (0x822BA6D8, 0x822BAB20), its side of the lane not asked.
                let past = self
                    .along
                    .get(&entity)
                    .filter(|a| (a.of.0, a.of.1) == (car.road, car.forward))
                    .and_then(Along::place)
                    .is_some_and(|at| at >= gone(r, car.forward, r.points[car.next]));
                if flat(target - here).length() >= ARRIVE && !on_it && !past {
                    break;
                }
                // On its road now, its turn done.
                if let Some(turning) = self.turns.remove(&entity) {
                    self.along.insert(entity, Along::after(turning, car, r));
                }
                let last = r.points.len() - 1;
                match (car.forward, car.next) {
                    (true, n) if n < last => car.next += 1,
                    (false, n) if n > 0 => car.next -= 1,
                    // A road that leads nowhere: it stays, stopped short
                    // of its end (0x822B9440), not turned back.
                    _ if self.ways_out(car, roads).is_empty() => break,
                    _ => {
                        let last = car;
                        car = self.turn_off(last, roads);
                        if let Some(points) = self.turn_points(last, car, roads) {
                            let (points, halves) = points.into_iter().unzip();
                            self.turns.insert(
                                entity,
                                Turning {
                                    points,
                                    halves,
                                    follower: Follower::default(),
                                },
                            );
                        }
                        // The lane it wants from there on (0x822BAB20).
                        if let Some((wanted, _)) = self.lane_wanted.get_mut(&entity) {
                            *wanted = car.lane;
                        }
                    }
                }
            }
            let r = &roads[car.road];
            let heading = at
                .transform_vector3(Vec3::Z)
                .with_y(0.0)
                .normalize_or(Vec3::Z);
            let forward = flat(heading).normalize_or_zero();
            let top = v.spec.tuning.max_speed.unwrap_or(DEFAULT_TOP);
            let speed = physics.vehicle_speed(id);
            // Its lane (`RoadDriver_ChooseLane` 0x822AA748): the gap to
            // the car ahead in each lane its way, the lanes beside it open
            // when no car of theirs is near the point 8 m back
            // (0x822BA250); out round a slow car, back to its own lane.
            let lanes = r.lane_offsets().len().clamp(1, road_driver::LANES);
            let (wanted, changing) = *self
                .lane_wanted
                .entry(entity)
                .or_insert((car.lane.min(lanes - 1), false));
            // One this road has.
            let wanted = wanted.min(lanes - 1);
            let same_way =
                |o: &&OnRoad| o.entity != entity && o.road == car.road && o.forward == car.forward;
            // How much further along the road another is than it, metres.
            let my_place = place_along(&r.points, here);
            let further = |place: f32| {
                if car.forward {
                    place - my_place
                } else {
                    my_place - place
                }
            };
            let ahead_in = |n: usize| {
                mine.iter()
                    .filter(same_way)
                    .filter(|o| o.lane == n && further(o.along) > 0.0)
                    .min_by(|a, b| further(a.along).total_cmp(&further(b.along)))
                    .map(|o| {
                        (
                            flat(o.at - here).length(),
                            flat(o.velocity).dot(forward).max(0.0),
                        )
                    })
            };
            let merge = here - heading * road_driver::LANE_MERGE_BACK;
            let mut open = [false; road_driver::LANES];
            for n in [car.lane.wrapping_sub(1), car.lane + 1] {
                if n < lanes {
                    open[n] = !mine.iter().filter(same_way).any(|o| {
                        o.lane == n && flat(o.at - merge).length() < road_driver::LANE_MERGE_NEAR
                    });
                }
            }
            let (remaining, length) = along(r, car, here);
            let progress = 1.0 - remaining / length.max(1e-3);
            let near = road_driver::near_end(remaining, length, road_driver::LANE_END);
            if let Some((lane, flag)) =
                road_driver::choose_lane(car.lane, wanted, changing, open, ahead_in, progress, near)
            {
                car.lane = lane;
                self.lane_wanted.insert(entity, (wanted, flag));
            }
            let mut target = lane_point(r, car.next, car.forward, car.lane);
            self.cars.insert(entity, car);
            // Its path follower (0x822E2770) takes it along the turn through
            // a junction and on along its lane to its road's end: the 360
            // lays both out in one list of points (0x822C0958, 0x822E55A0).
            // Heading for the road's next point instead, a car that came out
            // of its turn wide would cross the other lanes slantwise all the
            // way there.
            let (points, halves, follower) = if let Some(turning) = self.turns.get_mut(&entity) {
                self.along.remove(&entity);
                let (_, points, halves) = turning.way(car, r);
                (points, halves, &mut turning.follower)
            } else {
                let on = self
                    .along
                    .entry(entity)
                    .or_insert_with(|| Along::new(car, r, here));
                if (on.of.0, on.of.1) != (car.road, car.forward) {
                    *on = Along::new(car, r, here);
                } else if on.of.2 != car.lane {
                    // Back into the lane it wants, straight from beside it.
                    let leaving = self.lane_wanted.get(&entity).is_some_and(|w| w.1);
                    *on = if leaving {
                        Along::leaving(car, r, here, heading, speed)
                    } else {
                        Along::new(car, r, here)
                    };
                }
                (on.points.clone(), on.halves.clone(), &mut on.follower)
            };
            let state = CarState {
                at: here,
                forward: heading,
                velocity: physics.vehicle_velocity(id),
            };
            let (lo, hi) = v.spec.bounds;
            let window =
                path_follower::window((hi - lo).max_element(), state.velocity.length(), dt);
            let reach = crate::pursuers::follow_reach(&v.spec, &state);
            target = follower
                .update_in_lane(&Way { points }, &halves, here, reach, window, dt)
                .unwrap_or(target);
            // The 360's road driver (0x822AAD80, [`road_driver`]): 20 m/s,
            // 10 near its road's end, none short of an end that leads
            // nowhere, less for a car ahead in its lane, and none while a
            // box just ahead of it meets something. (No faster than its
            // template's top speed.)
            let (remaining, length) = along(r, car, here);
            let mut want =
                road_driver::base_speed(remaining, length, off_ends(&r.points, here)).min(top);
            let base = want;
            let dead_end = road_driver::near_end(remaining, length, road_driver::DEAD_END)
                && self.ways_out(car, roads).is_empty();
            if dead_end {
                want = 0.0;
            }
            // The nearest of those further along its road (0x822B8710), not
            // of those before its nose: of two side by side, each before the
            // other's, both would wait for good.
            let ahead = mine
                .iter()
                .filter(same_way)
                .filter(|o| o.lane == car.lane)
                .map(|o| (o.at, o.velocity, true, further(o.along)))
                .chain(
                    her_car
                        .map(|(p, v, class)| (p, v, class, further(place_along(&r.points, p))))
                        // Her, on foot or in her vehicle, in its lane: the
                        // 360 puts her on a lane of the road she is on when
                        // how far she is from its line falls in that lane's
                        // strip (0x822644E0, 0x82263C98, the strips laid
                        // out by 0x8223E508).
                        .filter(|&(p, ..)| in_lane(r, car, p)),
                )
                .filter(|&(.., further)| further > 0.0)
                .min_by(|a, b| a.3.total_cmp(&b.3))
                // Whether it lies straight ahead (0x822B90A0).
                .map(|(p, v, class, _)| {
                    let to = flat(p - here).normalize_or_zero();
                    (p, v, class, to.dot(forward) >= road_driver::AHEAD_COS)
                });
            if let Some((p, _, _, aligned)) = ahead
                && let Some(s) =
                    road_driver::follow(here.distance(p), speed.max(0.0), want, aligned)
            {
                want = want.min(s);
            }
            // It looks ahead, or behind when its point is behind it.
            let way = if flat(target - here).dot(forward) > 0.1 {
                heading
            } else {
                -heading
            };
            let look = self.looks.entry(entity).or_default();
            look.next -= dt;
            if look.next <= 0.0 {
                let last = r.points.len().saturating_sub(1).max(1);
                let t = car.next as f32 / last as f32;
                look.next = road_driver::probe_every(t, self.rng as f32 / u32::MAX as f32);
                let (from, turn, half) = probe(at, way);
                look.blocked = physics
                    .cast_box(from, turn, half, way, road_driver::PROBE_LENGTH, Some(id))
                    .is_some();
            }
            look.blocked_for = if look.blocked {
                look.blocked_for + dt
            } else {
                0.0
            };
            if look.blocked {
                want = 0.0;
            }
            // A driver who is not a soldier (all road traffic: the
            // population's drivers have no soldier record) reacts to a
            // car close ahead (the 360's 0x822AB820), and while it does
            // the reaction drives instead.
            let measured =
                ahead
                    .filter(|_| car_ahead::reacts(false))
                    .and_then(|(p, v, class, _)| {
                        let to = p - here;
                        let dir = to.normalize_or_zero();
                        car_ahead::measure(
                            to.length(),
                            to.y,
                            speed.max(0.0),
                            v.dot(-dir),
                            dir.dot(heading),
                            road_side(r, car, here).unwrap_or(0.0),
                            !class,
                        )
                    });
            let (roll, pick) = (self.roll(), self.rng);
            let (mut react, last) = self.reactions.get(&entity).copied().unwrap_or_default();
            let order = react.step(measured.as_ref(), roll, pick);
            if react == ReactState::default() {
                self.reactions.remove(&entity);
            } else {
                self.reactions.insert(entity, (react, last));
            }
            let (target, want) = match order {
                Some(Order::Drive { speed: s, side }) => (
                    target + right_of(heading) * side,
                    s.unwrap_or(want).min(top),
                ),
                _ => (target, want),
            };
            let gap = ahead.map(|(p, _, _, aligned)| (here.distance(p), aligned));
            let look = self.looks.entry(entity).or_default();
            let held = traffic_log::held_under(
                order,
                react.reaction,
                traffic_log::held_by(look.blocked, gap, speed.max(0.0), base, dead_end),
            );
            let stood = look.stood;
            if here.distance(look.stood_at) < CREEP {
                look.stood += dt;
            } else {
                (look.stood, look.stood_at) = (0.0, here);
            }
            if stood < STOOD && look.stood >= STOOD {
                let what = match (held, ahead) {
                    (Held::InTheWay, _) => {
                        let (from, turn, half) = probe(at, way);
                        physics
                            .cast_box_met(
                                from,
                                turn,
                                half,
                                way,
                                road_driver::PROBE_LENGTH,
                                Some(id),
                            )
                            .map_or("something now gone".into(), |met| {
                                format!("{met} in the way")
                            })
                    }
                    (Held::CarAhead | Held::Reaction(_), Some((p, _, class, _))) => format!(
                        "{} {:.1} m off at ({:.1}, {:.1}) ({held})",
                        if class {
                            "a car ahead"
                        } else {
                            "the player on foot"
                        },
                        here.distance(p),
                        p.x,
                        p.z,
                    ),
                    (Held::DeadEnd, _) => "its road leads nowhere".into(),
                    (Held::Nothing, _) => format!("nothing: it wants {want:.1} m/s"),
                    _ => held.to_string(),
                };
                let line = format!(
                    "road traffic {entity:#x}: has stood {STOOD} s on road {:#x} at ({:.1}, {:.1}, {:.1}): {what}",
                    r.entity, here.x, here.y, here.z,
                );
                eprintln!("{line}");
                #[cfg(test)]
                self.told.push(line);
            }
            if let Some(log) = log.as_deref_mut() {
                log.car(&traffic_log::Car {
                    entity,
                    road: r.entity,
                    forward: car.forward,
                    lane: car.lane,
                    at: here,
                    heading,
                    speed,
                    want: match order {
                        Some(Order::Keep) => None,
                        Some(Order::Hold { speed, .. }) => Some(speed),
                        Some(Order::Drive { .. }) | None => Some(want),
                    },
                    held,
                });
            }
            let controls = if let Some(Order::Keep) = order {
                last
            } else if let Some(Order::Hold {
                speed: s,
                steer,
                brake,
                handbrake,
            }) = order
            {
                VehicleControls {
                    throttle: if s > speed { 1.0 } else { 0.0 },
                    steer,
                    brake: brake > 0.0 || handbrake,
                    foot_brake: brake,
                    ..VehicleControls::default()
                }
            } else if want < road_driver::HOLD {
                // The 360 posts throttle 0, then brake 1 (0x822AB04C,
                // 0x822AB058). Invented: the handbrake, which it lets go.
                VehicleControls {
                    brake: true,
                    foot_brake: 1.0,
                    ..VehicleControls::default()
                }
            } else {
                let state = CarState {
                    at: here,
                    forward: heading,
                    velocity: physics.vehicle_velocity(id),
                };
                let (driver, held) = self.drivers.entry(entity).or_default();
                let input = driver.drive_to(&state, target, want, false, dt);
                let ahead_gear = physics.vehicle_gear(id).is_none_or(|(g, _)| g != 0);
                held.take(&input, ahead_gear);
                held.controls()
            };
            if let Some((_, last)) = self.reactions.get_mut(&entity) {
                *last = controls;
            }
            crate::traffic::drive_ai(physics, id, controls);
        }
    }
    /// At the end of its road: onto another road that meets the junction
    /// there (at random), else back the way it came.
    /// The roads out of the junction at the end of its road ahead, and
    /// which way each goes from there (0x8223D270 finds none at a road
    /// that leads nowhere).
    fn ways_out(&self, car: Car, roads: &[Road]) -> Vec<(usize, bool)> {
        let r = &roads[car.road];
        let junction = self.junction_ahead(car, roads).map(|(j, _)| j);
        let mut ways: Vec<(usize, bool)> = Vec::new();
        let mut closed: Vec<(usize, bool)> = Vec::new();
        if let Some(j) = junction {
            for (&road, ends) in &self.ends {
                if road == r.entity {
                    continue;
                }
                let Some(&k) = self.by_entity.get(&road) else {
                    continue;
                };
                for &(jj, port) in ends {
                    if jj != j {
                        continue;
                    }
                    let other = &roads[k];
                    if !other.drivable() {
                        continue;
                    }
                    let first = flat(other.points[0] - port).length();
                    let last = flat(other.points[other.points.len() - 1] - port).length();
                    // Not up a one-way road (0x8223DC58).
                    let forward = first <= last;
                    if other.entered() == Some(!forward) {
                        closed.push((k, forward));
                        continue;
                    }
                    ways.push((k, forward));
                }
            }
        }
        // Roads there, but none it may enter (at 9 of the 360 disc's
        // junctions, in loops with one road the wrong way round): on along
        // them all the same, keeping right ([`keep_right`]). Invented: the
        // 360 gives such a car its own road again (0x822C0FD8); where it
        // then drives isn't traced.
        if ways.is_empty() {
            ways = closed;
        }
        ways.sort_unstable();
        ways.dedup();
        ways
    }

    /// The junction at the end of its road ahead, and the port there.
    fn junction_ahead(&self, car: Car, roads: &[Road]) -> Option<(usize, Vec3)> {
        let r = &roads[car.road];
        let end = if car.forward {
            r.points[r.points.len() - 1]
        } else {
            r.points[0]
        };
        self.ends
            .get(&r.entity)?
            .iter()
            .find(|(_, port)| flat(*port - end).length() < PORT)
            .copied()
    }

    /// The turn from its road onto one that starts at `start`, by where
    /// both meet the junction, from its middle.
    fn turn_onto(&self, car: Car, roads: &[Road], start: Vec3) -> Turn {
        let Some((j, port)) = self.junction_ahead(car, roads) else {
            return Turn::On;
        };
        let from = flat(port - self.middles[j]);
        let to = flat(start - self.middles[j]);
        road_driver::turn(from.to_array(), to.to_array())
    }

    /// The way through the junction from `from`'s end of its road to `to`'s
    /// start of its own ([`road_driver::turn_path`]), its last lane's end
    /// first, each point with half its way's width; none where it only turns
    /// round on its road.
    fn turn_points(&self, from: Car, to: Car, roads: &[Road]) -> Option<Vec<(Vec3, f32)>> {
        if from.road == to.road {
            return None;
        }
        let (j, port) = self.junction_ahead(from, roads)?;
        let (old, new) = (&roads[from.road], &roads[to.road]);
        let start = new.points[to.next];
        let (_, on) = self
            .ends
            .get(&new.entity)?
            .iter()
            .filter(|(jj, _)| *jj == j)
            .min_by(|a, b| {
                flat(a.1 - start)
                    .length()
                    .total_cmp(&flat(b.1 - start).length())
            })?;
        let turn = road_driver::turn_path(
            port,
            (
                keep_right(old, from.forward, from.lane),
                lane_half(old, from.lane),
            ),
            self.middles[j],
            *on,
            (
                keep_right(new, to.forward, to.lane),
                lane_half(new, to.lane),
            ),
        );
        let end = lane_point(old, from.next, from.forward, from.lane);
        let mut points = vec![(end, lane_half(old, from.lane))];
        for (p, half) in turn {
            // Not one on top of the last (`PathList_Append` 0x822E4BF8).
            if points[points.len() - 1].0.distance_squared(p) >= 0.3 {
                points.push((p, half));
            }
        }
        Some(points)
    }

    fn turn_off(&mut self, car: Car, roads: &[Road]) -> Car {
        let r = &roads[car.road];
        let ways = self.ways_out(car, roads);
        if ways.is_empty() {
            let last = r.points.len() - 1;
            return Car {
                road: car.road,
                forward: !car.forward,
                next: if car.forward {
                    last.saturating_sub(1)
                } else {
                    1.min(last)
                },
                lane: car.lane,
            };
        }
        let k = ((self.roll() * ways.len() as f32) as usize).min(ways.len() - 1);
        let (road, forward) = ways[k];
        let on = &roads[road];
        // Its end at the junction first: the 360 puts it on its new road at
        // fraction 0 or 1 (0x822BAB20).
        let next = if forward { 0 } else { on.points.len() - 1 };
        // The only road there is counts as straight on (0x822B7DB8).
        let turn = if ways.len() > 1 {
            self.turn_onto(car, roads, on.points[next])
        } else {
            Turn::On
        };
        let numbers = r.lane_numbers();
        let own = numbers.get(car.lane).or(numbers.last()).copied();
        Car {
            road,
            forward,
            next,
            lane: road_driver::lane_after(turn, own.unwrap_or(0), &on.lane_numbers()),
        }
    }

    /// A line per road vehicle out, for checking.
    pub fn report(
        &self,
        physics: &Physics,
        vehicles: &[ParkedVehicle],
        roads: &[Road],
    ) -> Vec<String> {
        vehicles
            .iter()
            .filter_map(|v| {
                let (e, _, _) = v.spot?;
                let car = self.cars.get(&e)?;
                let at =
                    v.id.and_then(|id| physics.vehicle_transform(id))
                        .map(|m| m.w_axis.truncate())?;
                let road = roads.get(car.road)?;
                Some(format!(
                    "  {} {e:#x} on road {:#x} ({:.0} m wide): at ({:.0}, {:.0}, {:.0}), {:.1} m off its line, {:.1} m/s{}{}",
                    v.spec.label,
                    road.entity,
                    road.width,
                    at.x,
                    at.y,
                    at.z,
                    off_line(&road.points, at),
                    v.id.map_or(0.0, |id| physics.vehicle_speed(id)),
                    if v.wrecked { ", wrecked" } else { "" },
                    if self.taken.contains(&e) {
                        ", hers"
                    } else {
                        ""
                    },
                ))
            })
            .collect()
    }
}

fn flat(v: Vec3) -> Vec2 {
    Vec2::new(v.x, v.z)
}

/// How far `at` is from a road's line, on the ground, metres.
fn off_line(points: &[Vec3], at: Vec3) -> f32 {
    points
        .windows(2)
        .map(|w| {
            let (a, b, p) = (flat(w[0]), flat(w[1]), flat(at));
            let ab = b - a;
            let t = ((p - a).dot(ab) / ab.length_squared().max(1e-6)).clamp(0.0, 1.0);
            (p - (a + ab * t)).length()
        })
        .fold(f32::MAX, f32::min)
}

/// The right-hand side of a road going `dir` (level, unit): for a vehicle
/// facing +z, +x is its left.
/// Whether `p` is in lane `car.lane` of `road` the way `car` goes: how
/// far right of the road's line it is (on the stretch nearest it) falls in
/// that lane's strip ([`Road::lane_strips`]; the outermost where it has
/// fewer).
fn in_lane(road: &Road, car: Car, p: Vec3) -> bool {
    let strips = road.lane_strips();
    let Some(&(mut from, mut to)) = strips.get(car.lane).or(strips.last()) else {
        return false;
    };
    // One going against a one-way road is off its lane ([`keep_right`]).
    if road.one_way() == Some(!car.forward) {
        let off = keep_right(road, car.forward, car.lane);
        (from, to) = (from + off, to + off);
    }
    road_side(road, car, p).is_some_and(|off| (from..=to).contains(&off))
}

/// How far `p` is to the right of its road's line, the way it drives,
/// metres (the 360's side offset from the road point, 0x82261630).
fn road_side(road: &Road, car: Car, p: Vec3) -> Option<f32> {
    let at = flat(p);
    let best = road
        .points
        .windows(2)
        .map(|w| {
            let (a, b) = (flat(w[0]), flat(w[1]));
            let ab = b - a;
            let t = ((at - a).dot(ab) / ab.length_squared().max(1e-6)).clamp(0.0, 1.0);
            let near = a + ab * t;
            (at.distance_squared(near), near, ab.normalize_or_zero())
        })
        .min_by(|x, y| x.0.total_cmp(&y.0));
    let (_, near, dir) = best?;
    let dir = if car.forward { dir } else { -dir };
    // Right of the way it goes (+x of a vehicle facing +z is its left).
    let right = Vec2::new(-dir.y, dir.x);
    Some((at - near).dot(right))
}

/// A road's length, metres.
fn flat_length(points: &[Vec3]) -> f32 {
    points.windows(2).map(|w| flat(w[1] - w[0]).length()).sum()
}

/// How far along a road's path `at` is, metres: its nearest place on it
/// (the road registry's, 0x82261630).
fn place_along(points: &[Vec3], at: Vec3) -> f32 {
    let p = flat(at);
    let (mut best, mut place, mut from) = (f32::MAX, 0.0, 0.0);
    for w in points.windows(2) {
        let (a, ab) = (flat(w[0]), flat(w[1] - w[0]));
        let t = ((p - a).dot(ab) / ab.length_squared().max(1e-6)).clamp(0.0, 1.0);
        let d = p.distance_squared(a + ab * t);
        if d < best {
            (best, place) = (d, from + t * ab.length());
        }
        from += ab.length();
    }
    place
}

/// Whether `at` lies off a road's ends: its nearest place on the road's
/// line, as a fraction along it, would be below 0 or above 1 were it not
/// clamped (the 360's follower fraction at exactly 0 or 1).
fn off_ends(points: &[Vec3], at: Vec3) -> bool {
    let n = points.len();
    if n < 2 {
        return false;
    }
    let p = flat(at);
    let (mut best, mut off) = (f32::MAX, false);
    for (k, w) in points.windows(2).enumerate() {
        let (a, b) = (flat(w[0]), flat(w[1]));
        let ab = b - a;
        let raw = (p - a).dot(ab) / ab.length_squared().max(1e-6);
        let t = raw.clamp(0.0, 1.0);
        let d = (p - (a + ab * t)).length_squared();
        if d < best {
            best = d;
            off = (k == 0 && raw < 0.0) || (k == n - 2 && raw > 1.0);
        }
    }
    off
}

/// How much of its road is left ahead of a vehicle at `here` heading for
/// point `car.next` the way it goes, and the road's length, metres.
fn along(road: &Road, car: Car, here: Vec3) -> (f32, f32) {
    let p = &road.points;
    let length: f32 = p.windows(2).map(|w| flat(w[1] - w[0]).length()).sum();
    let next = car.next.min(p.len() - 1);
    let mut left = flat(p[next] - here).length();
    if car.forward {
        left += p[next..]
            .windows(2)
            .map(|w| flat(w[1] - w[0]).length())
            .sum::<f32>();
    } else {
        left += p[..=next]
            .windows(2)
            .map(|w| flat(w[1] - w[0]).length())
            .sum::<f32>();
    }
    (left, length)
}

/// The box a road vehicle at `at` looks `way` with (0x822B8C68): its
/// middle, turn and half size.
pub(crate) fn probe(at: Mat4, way: Vec3) -> (Vec3, Quat, Vec3) {
    let up = at.transform_vector3(Vec3::Y).normalize_or(Vec3::Y);
    let [w, h] = road_driver::PROBE_HALF;
    (
        at.w_axis.truncate()
            + up * road_driver::PROBE_UP
            + way * road_driver::PROBE_OUT
            + Vec3::Y * h,
        Quat::from_rotation_y(way.x.atan2(way.z)),
        Vec3::new(w, h, 0.05),
    )
}

fn right_of(dir: Vec3) -> Vec3 {
    Vec3::new(-dir.z, 0.0, dir.x)
}

/// How far right of a road's middle its traffic in lane `lane` keeps
/// ([`Road::lane_offsets`]; the outermost where it has fewer). One
/// going up a one-way road keeps halfway to its edge, clear of the lane on
/// its line (Invented).
fn keep_right(road: &Road, forward: bool, lane: usize) -> f32 {
    if road.one_way() == Some(!forward) {
        return road.width / 4.0;
    }
    let lanes = road.lane_offsets();
    lanes
        .get(lane)
        .or(lanes.last())
        .copied()
        .unwrap_or(road.width / 4.0)
}

/// Half the width of lane `lane`'s strip of a road, metres (0x822E5308; the
/// outermost's where it has fewer).
fn lane_half(road: &Road, lane: usize) -> f32 {
    let strips = road.lane_strips();
    strips
        .get(lane)
        .or(strips.last())
        .map_or(0.0, |(from, to)| (to - from) / 2.0)
}

/// Where on road `road`, `s` metres along, a vehicle going `forward` in
/// lane `n` drives, and its way there.
fn lane(road: &Road, s: f32, forward: bool, n: usize) -> (Vec3, Vec3) {
    let (at, dir) = m2_engine::world::point_along(&road.points, s);
    let dir = if forward { dir } else { -dir };
    (at + right_of(dir) * keep_right(road, forward, n), dir)
}

/// Point `i` of a road, moved to lane `n` of traffic going `forward`.
fn lane_point(road: &Road, i: usize, forward: bool, n: usize) -> Vec3 {
    let p = &road.points;
    let last = p.len() - 1;
    let (a, b) = if i < last {
        (p[i], p[i + 1])
    } else {
        (p[last - 1], p[last])
    };
    let mut dir = Vec3::new(b.x - a.x, 0.0, b.z - a.z).normalize_or(Vec3::Z);
    if !forward {
        dir = -dir;
    }
    p[i] + right_of(dir) * keep_right(road, forward, n)
}

/// The first point of a road past `s` metres along it going `forward`.
fn next_point(points: &[Vec3], s: f32, forward: bool) -> usize {
    let mut along = 0.0;
    let mut passed = 0;
    for (i, w) in points.windows(2).enumerate() {
        if along <= s {
            passed = i;
        }
        along += w[0].distance(w[1]);
    }
    if forward {
        (passed + 1).min(points.len() - 1)
    } else {
        passed
    }
}

/// What a new passer-by's box is tested against: the physics, which
/// statics block, and the boxes of vehicles put out and not yet in it.
type ClearTest<'a> = (
    &'a Physics,
    &'a dyn Fn(StaticKey) -> bool,
    &'a [(Vec3, Vec3)],
);

/// Whether a passer-by's spot `at`, facing `forward` along the walkway,
/// finds its box clear (0x8226BD10, 0x82153B30): the vehicles' box
/// ([`road_population::spawn_box`]), meeting no static `blocks` names
/// and no vehicle body in `physics`, nor any of `stands` (vehicles put
/// out and not yet in the world).
fn people_box_clear(
    at: Vec3,
    forward: Vec3,
    physics: &Physics,
    blocks: &dyn Fn(StaticKey) -> bool,
    stands: &[(Vec3, Vec3)],
) -> bool {
    let forward = forward.with_y(0.0).normalize_or(Vec3::Z);
    let (lo, hi) = road_population::spawn_box(at, forward);
    let meets = |o: &(Vec3, Vec3)| lo.cmple(o.1).all() && hi.cmpge(o.0).all();
    physics.box_clear(lo, hi, blocks) && !stands.iter().any(meets)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn road(entity: u32, points: &[(f32, f32)]) -> Road {
        Road {
            entity,
            layer: 0,
            points: points.iter().map(|&(x, z)| Vec3::new(x, 0.0, z)).collect(),
            width: 8.0,
            kind: 0,
            lanes: None,
            named_road: true,
            ends: [0, 0],
        }
    }

    /// A one-way road, its first strip its only lane.
    fn one_way(entity: u32, points: &[(f32, f32)], direction: u32) -> Road {
        let mut r = road(entity, points);
        r.width = 18.0;
        r.named_road = false;
        r.lanes = Some(m2_engine::population::RoadLanes {
            strips: [(0, 7.5), (1, 4.0), (3, 5.0), (3, 5.0)],
            direction: Some(direction),
        });
        r
    }

    // What is left of its road ahead, the way it goes (for 0x822B8138's
    // "near the end").
    #[test]
    fn it_knows_how_much_road_is_left() {
        let r = road(1, &[(0.0, 0.0), (0.0, 10.0), (0.0, 30.0)]);
        let car = |forward, next| Car {
            road: 0,
            forward,
            next,
            lane: 0,
        };
        assert_eq!(
            along(&r, car(true, 1), Vec3::new(0.0, 0.0, 5.0)),
            (25.0, 30.0)
        );
        assert_eq!(
            along(&r, car(false, 1), Vec3::new(0.0, 0.0, 20.0)),
            (20.0, 30.0)
        );
    }

    // She is in a road vehicle's lane when how far right of the line she
    // is falls in its strip (0x82263C98): on the near half going +z, the
    // far half going back; not off the road.
    #[test]
    fn she_is_in_its_lane_by_the_lanes_strip() {
        let r = road(1, &[(0.0, 0.0), (0.0, 100.0)]);
        let car = |forward| Car {
            road: 0,
            forward,
            next: 1,
            lane: 0,
        };
        assert!(in_lane(&r, car(true), Vec3::new(-2.0, 0.0, 50.0)));
        assert!(!in_lane(&r, car(true), Vec3::new(2.0, 0.0, 50.0)));
        assert!(in_lane(&r, car(false), Vec3::new(2.0, 0.0, 50.0)));
        assert!(!in_lane(&r, car(true), Vec3::new(-6.0, 0.0, 50.0)));
    }

    // 0x8226BD10 for a passer-by: the vehicles' box at the spot, so a
    // prop inside it, or a vehicle put out there and not yet in the
    // world, keeps them from coming out; a building does not.
    #[test]
    fn a_passer_by_needs_a_clear_box() {
        let mut physics = Physics::new();
        let at = Vec3::new(0.0, 0.0, 0.0);
        let none = |_: StaticKey| false;
        let props = |k: StaticKey| matches!(k, StaticKey::Object(9));
        assert!(people_box_clear(at, Vec3::Z, &physics, &props, &[]));
        physics.add_static(
            StaticKey::Object(9),
            &m2_engine::CollisionShape::cuboid(Vec3::new(0.5, 0.5, 0.5)),
            Vec3::new(0.0, 1.0, 1.5),
            m2_math::glam::Quat::IDENTITY,
        );
        physics.step(1.0 / 60.0);
        assert!(!people_box_clear(at, Vec3::Z, &physics, &props, &[]));
        assert!(
            people_box_clear(at, Vec3::Z, &physics, &none, &[]),
            "not a blocker"
        );
        // 2 m along: a crate 3.5 m on along the walkway is past the box.
        assert!(people_box_clear(
            at - Vec3::Z * 2.0,
            Vec3::Z,
            &physics,
            &props,
            &[]
        ));
        let stand = road_population::spawn_box(Vec3::new(1.5, 0.0, 0.0), Vec3::Z);
        assert!(!people_box_clear(
            Vec3::new(10.0, 0.0, 0.0) - Vec3::X * 8.0,
            Vec3::Z,
            &Physics::new(),
            &none,
            &[stand]
        ));
    }

    // The side offset the car-ahead reactions read: right of the line,
    // the way it drives, positive.
    #[test]
    fn its_side_offset_is_right_of_its_way() {
        let r = road(1, &[(0.0, 0.0), (0.0, 100.0)]);
        let car = |forward| Car {
            road: 0,
            forward,
            next: 1,
            lane: 0,
        };
        let right = right_of(Vec3::Z);
        let off = road_side(&r, car(true), right * 2.0 + Vec3::Z * 50.0).unwrap();
        assert!((off - 2.0).abs() < 1e-4);
        let back = road_side(&r, car(false), right * 2.0 + Vec3::Z * 50.0).unwrap();
        assert!((back + 2.0).abs() < 1e-4);
    }

    // 0x8226A438 on her road: the 110 m ring's point ahead of her, in
    // view (flag 8), heading away (no flag 2); none behind her for it; one
    // nearer her than the ring's least distance is refused.
    #[test]
    fn they_come_out_on_the_rings_ahead_in_view() {
        let mut r0 = road(10, &[(0.0, 0.0), (0.0, 400.0)]);
        r0.ends = [0, 0];
        let roads = [r0];
        let mut t = RoadTraffic::default();
        t.index(&roads, &[]);
        let her = Vec3::new(0.0, 0.0, 20.0);
        let viewer = Viewer {
            at: her,
            look: Vec3::Z,
            view_proj: Mat4::perspective_rh(1.0, 1.5, 0.1, 1000.0)
                * Mat4::look_at_rh(her, her + Vec3::Z, Vec3::Y),
        };
        let zone = DensityZone {
            entity: 1,
            name: String::new(),
            layer: 0,
            static_layer: true,
            outline: vec![
                Vec2::new(-50.0, -50.0),
                Vec2::new(50.0, -50.0),
                Vec2::new(50.0, 450.0),
                Vec2::new(-50.0, 450.0),
            ],
            vehicles: 12,
            people: 8,
            vehicle_list: 7,
            people_list: 0,
            priority: 0,
            faction: 0,
        };
        let flood = t.flood(her, Vec3::Z).unwrap();
        let ask = |radius, flags| {
            let mut got = None;
            let mut s = road_population::Spawner::default();
            // Find the ask by running the dense timers until it is due.
            s.step(3.0, Mode::Dense, true, 0.0, 0.0, 10, &mut |a| {
                if a.radius == radius
                    && got.is_none()
                    && (flags & 8 != 0) == (a.seen == road_population::Seen::InView)
                {
                    got = Some(a);
                }
                0
            });
            got.unwrap()
        };
        let in_view = ask(110.0, 0xa);
        let physics = Physics::new();
        let mut stands = Vec::new();
        let got = t.places_on(
            &roads,
            &[&zone],
            &flood,
            in_view,
            Mode::Dense,
            &viewer,
            false,
            &physics,
            &|_| false,
            &mut stands,
        );
        assert_eq!(got.len(), 1);
        let (road, forward, s, list, _, at, _) = got[0];
        assert_eq!((road, list), (0, 7));
        // Flag 2: it heads toward her, back down the road.
        assert!(!forward);
        // On her own road, her fraction plus 110 m over what is left of
        // it (0x8223F3F8, kept as the 360 works it).
        let want = 400.0 * (0.05 + 110.0 / 380.0);
        assert!((s - want).abs() < 1e-2, "{s}");
        assert!(viewer.sees(at));
        // That place is now taken by its box: none comes out on it again.
        assert_eq!(stands.len(), 1);
        let again = t.places_on(
            &roads,
            &[&zone],
            &flood,
            in_view,
            Mode::Dense,
            &viewer,
            false,
            &physics,
            &|_| false,
            &mut stands,
        );
        assert!(again.is_empty());
        // Turned round, she doesn't see it: an in-view ring puts none out.
        let away = Viewer {
            look: Vec3::NEG_Z,
            view_proj: Mat4::perspective_rh(1.0, 1.5, 0.1, 1000.0)
                * Mat4::look_at_rh(her, her - Vec3::Z, Vec3::Y),
            ..viewer
        };
        let mut stands = Vec::new();
        let got = t.places_on(
            &roads,
            &[&zone],
            &flood,
            in_view,
            Mode::Dense,
            &away,
            false,
            &physics,
            &|_| false,
            &mut stands,
        );
        assert!(got.is_empty());
        // On a one-way road it heads the one way there is (0x8226C618), on
        // the road's line.
        for (direction, way) in [(0, true), (1, false)] {
            let roads = [one_way(10, &[(0.0, 0.0), (0.0, 400.0)], direction)];
            let got = t.places_on(
                &roads,
                &[&zone],
                &flood,
                in_view,
                Mode::Dense,
                &viewer,
                false,
                &physics,
                &|_| false,
                &mut Vec::new(),
            );
            assert_eq!(got.len(), 1);
            assert_eq!((got[0].1, got[0].5.x), (way, 0.0), "direction {direction}");
        }
    }

    /// How many passers-by are about her after ten seconds on a street of a
    /// city, by the placer and the people both: `inn` are the layers in. A
    /// contract's zone lies over the city's own, its layer 0xc0 and the
    /// city's 0xc1, both wanting 6, as OilCon002's does over Maracaibo's
    /// centre (each priority 32, the contract's entity the lower).
    fn passers_by_with(inn: &[u32]) -> usize {
        use crate::npc::{People, tests::ground, tests::kind};
        const LIST: u32 = 0x8000_0008;
        const CIV: u32 = 0x8000_0005;
        let name = "Civ Casual (male)";
        let mut street = road(10, &[(0.0, -150.0), (0.0, 150.0)]);
        street.width = 26.0;
        street.lanes = Some(m2_engine::population::RoadLanes {
            strips: [(3, 5.0), (0, 8.0), (1, 4.0), (3, 5.0)],
            direction: None,
        });
        let zone = |entity, layer| DensityZone {
            entity,
            name: String::new(),
            layer,
            static_layer: false,
            outline: [
                (-190.0, -190.0),
                (190.0, -190.0),
                (190.0, 190.0),
                (-190.0, 190.0),
            ]
            .map(|(x, z)| Vec2::new(x, z))
            .to_vec(),
            vehicles: 6,
            people: 6,
            vehicle_list: 7,
            people_list: LIST,
            priority: 32,
            faction: 0,
        };
        let mut index = m2_engine::world::WorldIndex {
            roads: vec![street],
            zones: vec![zone(1, 0xc0), zone(2, 0xc1)],
            ..Default::default()
        };
        let db = &mut index.template_db;
        db.population.lists.insert(LIST, vec![(CIV, 1.0)]);
        db.names.insert(CIV, name.into());
        db.by_name.insert(
            name.to_ascii_lowercase(),
            m2_engine::world::TemplateInfo {
                model: Some(0x6e44),
                vehicle: None,
                engine: None,
                person: true,
                human: true,
            },
        );
        let mut people = People::default();
        people.state_layers = Some(inn.iter().copied().collect());
        people.walker_cap = 6;
        people.add_kind(kind(name, true));
        let mut physics = ground();
        let mut t = RoadTraffic::default();
        t.index(&index.roads, &[]);
        let her = Vec3::ZERO;
        let eye = Vec3::Y * 1.6;
        let viewer = Viewer {
            at: eye,
            look: Vec3::Z,
            view_proj: Mat4::perspective_rh(1.0, 1.5, 0.1, 1000.0)
                * Mat4::look_at_rh(eye, eye + Vec3::Z, Vec3::Y),
        };
        let zones: Vec<&DensityZone> = (index.zones.iter())
            .filter(|z| inn.contains(&z.layer))
            .collect();
        let dt = 1.0 / 60.0;
        for _ in 0..600 {
            let flood = t.flood(her, viewer.look).unwrap();
            let short = 6usize.saturating_sub(people.walkers_out());
            let out = t.place_people(
                (&index, &zones),
                &flood,
                &viewer,
                (false, her),
                (&physics, &|_| false, &[]),
                short,
                Mode::Dense,
                dt,
            );
            out.into_iter().for_each(|w| people.place_walker(w));
            people.update(&mut physics, &[], her, None, dt);
        }
        let near = |p: Vec3| flat(p - her).length() <= m2_engine::population::PERSON_TAKE;
        (people.npcs.iter())
            .filter(|n| n.alive && n.spawn.is_some_and(m2_engine::world::is_walker))
            .filter(|n| near(n.character.position))
            .count()
    }

    // Play test of 2026-12-29: nobody walked a city street, though cars
    // drove it. The placer took the zone of a contract not on, and those
    // it put out waited for a layer that never came.
    #[test]
    fn a_contracts_zone_that_is_not_loaded_keeps_no_passers_by_away() {
        assert_eq!(passers_by_with(&[0xc1]), 6, "the city's layer alone");
        assert_eq!(passers_by_with(&[0xc0, 0xc1]), 6, "the contract's too");
        assert_eq!(passers_by_with(&[]), 0, "no zone sends anyone");
    }

    // `SpawnRequest_Create` 0x8226C2F0 asks for the fade of each vehicle
    // road traffic puts out.
    #[test]
    fn each_vehicle_put_on_the_roads_comes_up() {
        const LIST: u32 = 0x8000_0007;
        const TAXI: u32 = 0x8000_0006;
        let mut street = road(10, &[(0.0, -300.0), (0.0, 300.0)]);
        street.width = 26.0;
        street.lanes = Some(m2_engine::population::RoadLanes {
            strips: [(3, 5.0), (0, 8.0), (1, 4.0), (3, 5.0)],
            direction: None,
        });
        let corner = |x: f32, z: f32| Vec2::new(x * 400.0, z * 400.0);
        let zone = DensityZone {
            entity: 1,
            name: String::new(),
            layer: 0xc0,
            static_layer: false,
            outline: vec![
                corner(-1.0, -1.0),
                corner(1.0, -1.0),
                corner(1.0, 1.0),
                corner(-1.0, 1.0),
            ],
            vehicles: 6,
            people: 0,
            vehicle_list: LIST,
            people_list: 0,
            priority: 32,
            faction: 0,
        };
        let mut index = m2_engine::world::WorldIndex {
            roads: vec![street],
            zones: vec![zone],
            ..Default::default()
        };
        let db = &mut index.template_db;
        db.population.lists.insert(LIST, vec![(TAXI, 1.0)]);
        db.names.insert(TAXI, "A Taxi".into());
        let info = m2_engine::world::TemplateInfo {
            model: Some(1),
            vehicle: Some(m2_engine::world::VehicleKind::Car),
            engine: None,
            person: false,
            human: false,
        };
        db.by_name.insert("a taxi".into(), info);
        let mut scene = Scene::new(&mut m2_render::NullBackend::new()).unwrap();
        let mut world = m2_engine::World::by_hand(index).unwrap();
        world.physics = crate::npc::tests::ground();
        scene.world = Some(world);
        scene.catalogue = Some(Default::default());
        let mut t = RoadTraffic::default();
        let eye = Vec3::Y * 1.6;
        for _ in 0..600 {
            let viewer = Viewer {
                at: eye,
                look: Vec3::Z,
                view_proj: Mat4::perspective_rh(1.0, 1.5, 0.1, 1000.0)
                    * Mat4::look_at_rh(eye, eye + Vec3::Z, Vec3::Y),
            };
            t.spawn(&mut scene, Vec3::ZERO, Some(viewer), |_| true, 1.0 / 60.0);
        }
        assert!(!t.cars.is_empty(), "none put out");
        for (slot, &e) in t.cars.keys().enumerate() {
            scene.spawn_fades.model_up(slot, Some(e));
            assert_eq!(scene.spawn_fades.vehicle(slot), 0.0, "{e:#x}");
        }
        scene.spawn_fades.model_up(0, Some(0x55));
        assert_eq!(scene.spawn_fades.vehicle(0), 1.0, "a layer's");
    }

    // 0x822B9A30's clamp: before the first point or past the last.
    // A retry load takes every road vehicle, the one she drove too, and
    // leaves the rest; they rest under their entities to come again
    // (`World_RemoveTransients` 0x82211670 removes what the traffic
    // manager marked, 0x82265810).
    #[test]
    fn a_retry_load_takes_the_road_traffic_and_leaves_the_rest() {
        use crate::scene::tests::parked;
        let car = |road| Car {
            road,
            forward: true,
            next: 1,
            lane: 0,
        };
        let mut t = RoadTraffic::default();
        let (out, hers, coming) = (BASE, BASE + 1, BASE + 2);
        for e in [out, hers, coming] {
            t.cars.insert(e, car(0));
        }
        t.taken.insert(hers);
        t.loading.insert(coming, 1.0);
        let mut vehicles = vec![
            parked(Some(out), None),
            parked(Some(0x55), None),
            parked(Some(hers), None),
            parked(Some(coming), None),
        ];
        assert_eq!(t.remove_for_load(&mut vehicles, None), 3);
        assert!(t.cars.is_empty() && t.taken.is_empty() && t.loading.is_empty());
        assert!(t.resting(out) && t.resting(hers) && t.resting(coming));
        assert!(!t.resting(0x55), "a layer's vehicle is no transient");
        assert!(!t.owns(&vehicles[0]));
    }

    #[test]
    fn it_knows_when_it_is_off_its_roads_ends() {
        let p: Vec<Vec3> = [(0.0, 0.0), (0.0, 50.0), (10.0, 100.0)]
            .iter()
            .map(|&(x, z)| Vec3::new(x, 0.0, z))
            .collect();
        assert!(off_ends(&p, Vec3::new(0.0, 0.0, -3.0)));
        assert!(!off_ends(&p, Vec3::new(1.0, 0.0, 20.0)));
        assert!(off_ends(&p, Vec3::new(12.0, 0.0, 105.0)));
    }

    // A road with no junction at its end leads nowhere: no way out.
    #[test]
    fn a_road_without_a_junction_leads_nowhere() {
        let roads = [road(1, &[(0.0, 0.0), (0.0, 30.0)])];
        let t = RoadTraffic::default();
        let car = Car {
            road: 0,
            forward: true,
            next: 1,
            lane: 0,
        };
        assert!(t.ways_out(car, &roads).is_empty());
    }

    #[test]
    fn traffic_keeps_to_the_right() {
        // Going +z, the right is -x; going back, +x.
        let r = road(1, &[(0.0, 0.0), (0.0, 100.0)]);
        let (at, dir) = lane(&r, 50.0, true, 0);
        assert_eq!((at, dir), (Vec3::new(-2.0, 0.0, 50.0), Vec3::Z));
        let (at, dir) = lane(&r, 50.0, false, 0);
        assert_eq!((at, dir), (Vec3::new(2.0, 0.0, 50.0), Vec3::NEG_Z));
        assert_eq!(lane_point(&r, 1, true, 0), Vec3::new(-2.0, 0.0, 100.0));
    }

    #[test]
    fn traffic_drives_the_lanes_the_data_gives_and_not_the_sidewalks() {
        use m2_engine::population::RoadLanes;
        // A `commercial_road20`: 22 m each side by its box; median 4,
        // two lanes of 7.5 from its edge out (0x8223E508), walkway 4.
        let mut r = road(1, &[(0.0, 0.0), (0.0, 100.0)]);
        r.width = 44.0;
        r.named_road = false;
        r.lanes = Some(RoadLanes {
            strips: [(2, 4.0), (0, 7.5), (0, 7.5), (1, 4.0)],
            direction: None,
        });
        let x = |n| lane(&r, 50.0, true, n).0.x;
        assert_eq!([x(0), x(1)], [-5.75, -13.25]);
        // A lane it hasn't: the outermost.
        assert_eq!(x(5), x(1));
        // A sidewalk: one walkway strip, no traffic.
        r.lanes = Some(RoadLanes {
            strips: [(1, 10.0), (3, 5.0), (3, 5.0), (3, 5.0)],
            direction: None,
        });
        assert!(!r.drivable());
        assert!(r.lane_offsets().is_empty());
        assert_eq!(r.walk_offsets(), vec![11.0]);
    }

    #[test]
    fn heads_for_the_next_point_its_way() {
        let p: Vec<Vec3> = [0.0, 10.0, 20.0, 30.0]
            .iter()
            .map(|&z| Vec3::new(0.0, 0.0, z))
            .collect();
        assert_eq!(next_point(&p, 15.0, true), 2);
        assert_eq!(next_point(&p, 15.0, false), 1);
        assert_eq!(next_point(&p, 0.0, true), 1);
        assert_eq!(next_point(&p, 99.0, true), 3);
    }

    #[test]
    fn turns_off_onto_a_road_that_meets_the_junction() {
        let roads = [
            road(10, &[(0.0, 0.0), (0.0, 100.0)]),
            road(11, &[(0.0, 120.0), (0.0, 200.0)]),
            road(12, &[(80.0, 110.0), (10.0, 110.0)]),
        ];
        let junctions = [Junction {
            entity: 99,
            position: Vec3::new(0.0, 0.0, 110.0),
            ports: vec![
                (10, Vec3::new(0.0, 0.0, 100.0)),
                (11, Vec3::new(0.0, 0.0, 120.0)),
                (12, Vec3::new(10.0, 0.0, 110.0)),
            ],
        }];
        let mut t = RoadTraffic::default();
        t.index(&roads, &junctions);
        let at_end = Car {
            road: 0,
            forward: true,
            next: 1,
            lane: 0,
        };
        let mut seen = HashSet::new();
        for _ in 0..40 {
            let c = t.turn_off(at_end, &roads);
            seen.insert((c.road, c.forward, c.next));
        }
        // Up road 11 from its start, or along road 12 from its end: by the
        // end at the junction first, not across the corner.
        assert_eq!(seen, HashSet::from([(1, true, 0), (2, false, 1)]));
        // A dead end turns it round.
        let dead = Car {
            road: 1,
            forward: true,
            next: 1,
            lane: 0,
        };
        let back = t.turn_off(dead, &roads);
        assert_eq!((back.road, back.forward, back.next), (1, false, 0));
    }

    // 0x8223DC58: a one-way road is entered from its first point with a
    // direction of 0 and from its last with another. Where all are the
    // wrong way round it goes on along one all the same (Invented).
    #[test]
    fn turns_off_up_no_one_way_road() {
        let ways = |east: u32, north: u32| {
            let roads = [
                road(10, &[(0.0, -100.0), (0.0, 0.0)]),
                one_way(11, &[(0.0, 0.0), (100.0, 0.0)], east),
                one_way(12, &[(0.0, 100.0), (0.0, 0.0)], north),
            ];
            let junctions = [Junction {
                entity: 99,
                position: Vec3::ZERO,
                ports: vec![(10, Vec3::ZERO), (11, Vec3::ZERO), (12, Vec3::ZERO)],
            }];
            let mut t = RoadTraffic::default();
            t.index(&roads, &junctions);
            let car = Car {
                road: 0,
                forward: true,
                next: 1,
                lane: 0,
            };
            t.ways_out(car, &roads)
        };
        assert_eq!(ways(0, 1), [(1, true), (2, false)]);
        assert_eq!(ways(0, 0), [(1, true)]);
        assert_eq!(ways(1, 1), [(2, false)]);
        assert_eq!(ways(1, 0), [(1, true), (2, false)]);
        // Against the way it keeps off the lane on the road's line.
        let r = one_way(11, &[(0.0, 0.0), (100.0, 0.0)], 1);
        assert_eq!(lane_point(&r, 1, false, 0).z, 0.0);
        assert_eq!(lane_point(&r, 1, true, 0).z, 4.5);
    }

    // 0x822C0FD8: turning left it takes the inmost lane, turning right the
    // outmost, straight on its own or, where the road has none of that
    // number, the outmost. The only road there is counts as straight on.
    #[test]
    fn turns_off_into_the_lane_of_its_turn() {
        let wide = |entity, points: &[(f32, f32)]| {
            let mut r = road(entity, points);
            r.width = 44.0;
            r.lanes = Some(m2_engine::population::RoadLanes {
                strips: [(2, 4.0), (0, 7.5), (0, 7.5), (1, 4.0)],
                direction: None,
            });
            r
        };
        // Up from the south; +x is the left.
        let south = [(0.0, -100.0), (0.0, -10.0)];
        let lanes = |from: Road, lane, ways: Vec<Road>| {
            let mut roads = vec![from];
            roads.extend(ways);
            let port = |r: &Road| (r.entity, r.points[usize::from(r.entity == 10)]);
            let junctions = [Junction {
                entity: 99,
                position: Vec3::ZERO,
                ports: roads.iter().map(port).collect(),
            }];
            let mut t = RoadTraffic::default();
            t.index(&roads, &junctions);
            let car = Car {
                road: 0,
                forward: true,
                next: 1,
                lane,
            };
            let mut took = vec![None; roads.len() - 1];
            for _ in 0..60 {
                let on = t.turn_off(car, &roads);
                let was = took[on.road - 1].replace(on.lane);
                assert!(was.is_none_or(|l| l == on.lane));
            }
            took.into_iter().map(Option::unwrap).collect::<Vec<_>>()
        };
        let left = || wide(11, &[(10.0, 0.0), (100.0, 0.0)]);
        let on = || wide(12, &[(0.0, 10.0), (0.0, 100.0)]);
        let right = || wide(13, &[(-10.0, 0.0), (-100.0, 0.0)]);
        for lane in [0, 1] {
            let got = lanes(wide(10, &south), lane, vec![left(), on(), right()]);
            assert_eq!(got, [0, lane, 1], "from lane {lane}");
            assert_eq!(lanes(wide(10, &south), lane, vec![left()]), [lane]);
            assert_eq!(lanes(wide(10, &south), lane, vec![right()]), [lane]);
            // Onto a road of one lane.
            let narrow = road(12, &[(0.0, 10.0), (0.0, 100.0)]);
            assert_eq!(lanes(wide(10, &south), lane, vec![narrow]), [0]);
        }
        // Off a one-way road its lane is number 0, which a wide road has not.
        assert_eq!(lanes(one_way(10, &south, 0), 0, vec![on()]), [1]);
    }

    // 0x822BAB20: put on its new road it wants the lane it is in there. One
    // that was out of its lane round a slow car, its lane-change flag set,
    // stays in the lane of its turn and does not go back to the number it
    // wanted on the road before.
    #[test]
    fn keeps_the_lane_it_turned_into() {
        let wide = |entity, points: &[(f32, f32)]| {
            let mut r = road(entity, points);
            r.width = 44.0;
            r.lanes = Some(m2_engine::population::RoadLanes {
                strips: [(2, 4.0), (0, 7.5), (0, 7.5), (1, 4.0)],
                direction: None,
            });
            r
        };
        // Up from the south to a road off to the left (+x) and one to the
        // right: the inmost lane, 0, on the left one, and 1 on the right.
        let roads = [
            wide(10, &[(0.0, -100.0), (0.0, -20.0)]),
            wide(11, &[(20.0, 0.0), (190.0, 0.0)]),
            wide(12, &[(-20.0, 0.0), (-190.0, 0.0)]),
        ];
        let junctions = [Junction {
            entity: 99,
            position: Vec3::ZERO,
            ports: vec![
                (10, Vec3::new(0.0, 0.0, -20.0)),
                (11, Vec3::new(20.0, 0.0, 0.0)),
                (12, Vec3::new(-20.0, 0.0, 0.0)),
            ],
        }];
        for (road, way) in [(1, 0.0..0.5), (2, 0.5..1.0)] {
            // A seed whose first number takes that road.
            let rng = (1..)
                .find(|&rng| {
                    let mut t = RoadTraffic {
                        rng,
                        ..RoadTraffic::default()
                    };
                    way.contains(&t.roll())
                })
                .unwrap();
            // It wants each lane in turn, and is out in the other.
            for wanted in [0, 1] {
                let mut physics = crate::npc::tests::ground();
                let mut t = RoadTraffic::default();
                t.index(&roads, &junctions);
                // After `index`, which sets its own.
                t.rng = rng;
                let car = Car {
                    road: 0,
                    forward: true,
                    next: 1,
                    lane: 1 - wanted,
                };
                let at = lane_point(&roads[0], 1, true, car.lane);
                let vehicles = cars_at(&mut t, &mut physics, &[(car, (at.x, at.z - 5.0), 0.0)]);
                t.lane_wanted.insert(BASE, (wanted, true));
                let mut far = 0.0_f32;
                for _ in 0..20 * 60 {
                    t.drive(&mut physics, &vehicles, &roads, None, None, 1.0 / 60.0);
                    physics.step(1.0 / 60.0);
                    let now = t.cars[&BASE];
                    assert_eq!(now.road, road, "it turns at once");
                    let id = vehicles[0].id.unwrap();
                    let x = physics.vehicle_transform(id).unwrap().w_axis.x;
                    far = far.max(x.abs());
                    assert_eq!(now.lane, road - 1, "wanted {wanted}, on road {road} at {x}");
                    // Well onto its road, where it chooses its lane, and
                    // short of its end.
                    if far > 60.0 {
                        break;
                    }
                }
                assert!(far > 60.0, "came to {far}");
            }
        }
    }

    /// What holds each car of a one-way road from rest, and the speed it
    /// wants, as the traffic log has them at the first tick.
    fn from_rest(cars: &[((f32, f32), f32)]) -> Vec<(String, f32)> {
        let roads = [one_way(10, &[(0.0, -190.0), (0.0, 190.0)], 0)];
        let mut physics = crate::npc::tests::ground();
        let mut t = RoadTraffic {
            log: Some(Box::default()),
            ..RoadTraffic::default()
        };
        t.index(&roads, &[]);
        let car = Car {
            road: 0,
            forward: true,
            next: 1,
            lane: 0,
        };
        let places: Vec<_> = cars.iter().map(|&(at, turned)| (car, at, turned)).collect();
        let vehicles = cars_at(&mut t, &mut physics, &places);
        physics.step(1.0 / 60.0);
        t.drive(&mut physics, &vehicles, &roads, None, None, 1.0 / 60.0);
        let log = t.log.unwrap();
        let told = |l: &str| {
            (
                field(l, "held").to_owned(),
                field(l, "want").parse().unwrap(),
            )
        };
        log.text().lines().map(told).collect()
    }

    // 0x822B8710: the car ahead is the nearest further along the road. Of
    // two side by side, each before the other's nose, only the one behind is
    // held up; and one further along is ahead even when its nose has turned
    // away from it.
    #[test]
    fn the_car_ahead_is_the_one_further_along() {
        let got = from_rest(&[((-3.5, -60.0), 5.0), ((3.5, -59.0), -30.0)]);
        assert_eq!(got[0].0, "car_ahead");
        assert_eq!(got[1], ("none".into(), 20.0));
        let got = from_rest(&[((0.0, -60.0), 100.0), ((0.0, -50.0), 0.0)]);
        assert_eq!(got[0], ("car_ahead".into(), 10.0));
    }

    // 0x822B90A0: in line by the way to it, not by how it is turned. One
    // straight ahead stops it even when across the road; one off to the side
    // only halves its speed, even when turned the same way.
    #[test]
    fn a_car_ahead_is_in_line_by_the_way_to_it() {
        let got = from_rest(&[((0.0, -60.0), 0.0), ((0.0, -52.5), 60.0)]);
        assert_eq!(got[0], ("car_ahead".into(), 0.0));
        let got = from_rest(&[((-3.0, -60.0), 0.0), ((3.0, -57.0), 0.0)]);
        assert_eq!(got[0], ("car_ahead".into(), 10.0));
    }

    // On its road but not yet come to its first point no car is ahead of
    // another, here as on the 360, which keeps a car's place within its
    // road's ends (0x822BAA28). Only the look ahead stops the one behind
    // there: at 7 m/s, late enough to nudge a car left with no driver.
    #[test]
    fn a_car_stood_in_a_junction_holds_the_one_behind() {
        let roads = [one_way(10, &[(0.0, 0.0), (0.0, 190.0)], 0)];
        let mut physics = crate::npc::tests::ground();
        let mut t = RoadTraffic::default();
        t.index(&roads, &[]);
        let car = Car {
            road: 0,
            forward: true,
            next: 0,
            lane: 0,
        };
        let places = [(car, (0.0, -60.0), 0.0), (car, (0.0, -30.0), 0.0)];
        let mut vehicles = cars_at(&mut t, &mut physics, &places);
        vehicles[1].wrecked = true;
        for _ in 0..15 * 60 {
            t.drive(&mut physics, &vehicles, &roads, None, None, 1.0 / 60.0);
            physics.step(1.0 / 60.0);
        }
        let z = |k: usize| {
            let id = vehicles[k].id.unwrap();
            physics.vehicle_transform(id).unwrap().w_axis.z
        };
        let gap = z(1) - z(0);
        assert!((-30.5..-28.0).contains(&z(1)), "run into: {}", z(1));
        assert!((4.0..12.0).contains(&gap), "{gap}");
    }

    // One let on against a one-way road drives off its lane, and she is in
    // its way where it drives, not on the road's line.
    #[test]
    fn against_the_way_she_is_in_its_way_where_it_drives() {
        let r = one_way(10, &[(0.0, 0.0), (0.0, 100.0)], 0);
        let car = |forward| Car {
            road: 0,
            forward,
            next: 0,
            lane: 0,
        };
        let on_its_way = lane_point(&r, 0, false, 0).with_z(50.0);
        assert!(in_lane(&r, car(false), on_its_way));
        assert!(!in_lane(&r, car(false), Vec3::new(0.0, 0.0, 50.0)));
        assert!(in_lane(&r, car(true), Vec3::new(0.0, 0.0, 50.0)));
    }

    /// Cars where told, with how each is turned, degrees from +z to +x.
    fn cars_at(
        t: &mut RoadTraffic,
        physics: &mut Physics,
        places: &[(Car, (f32, f32), f32)],
    ) -> Vec<ParkedVehicle> {
        cars_like(&stand_in(), t, physics, places)
    }

    /// A car with a tank's box, 3 m by 6.
    fn stand_in() -> m2_engine::VehicleSpec {
        let mut spec = crate::npc::tests::tank(m2_engine::VehicleTuning::default());
        spec.kind = "car".into();
        spec.tracked = false;
        spec.mass = 2_000.0;
        for w in &mut spec.wheels {
            w.steers = w.centre.z > 0.0;
        }
        spec
    }

    /// One a car's size, 1.9 m by 4.6.
    fn car_sized() -> m2_engine::VehicleSpec {
        let mut spec = stand_in();
        for w in &mut spec.wheels {
            w.centre.x *= 0.6;
            w.centre.z *= 0.7;
        }
        spec.hull = (Vec3::new(-0.95, 0.0, -2.3), Vec3::new(0.95, 1.5, 2.3));
        spec.bounds = spec.hull;
        spec
    }

    fn cars_like(
        spec: &m2_engine::VehicleSpec,
        t: &mut RoadTraffic,
        physics: &mut Physics,
        places: &[(Car, (f32, f32), f32)],
    ) -> Vec<ParkedVehicle> {
        let mut vehicles = Vec::new();
        for (k, &(car, (x, z), turned)) in places.iter().enumerate() {
            let entity = BASE + k as u32;
            let mut v = crate::scene::tests::parked(Some(entity), None);
            let at = Vec3::new(x, 0.1, z);
            v.id = Some(physics.add_vehicle(spec, at, turned.to_radians()));
            v.spec = spec.clone();
            vehicles.push(v);
            t.cars.insert(entity, car);
        }
        vehicles
    }

    // Its brake held at 1 for a car ahead (reactions 1, 2 and 5 post it,
    // 0x822AB358, 0x822AB488), one rolling back gets no push from its engine
    // (0x8219C648), though its throttle opens; on its handbrake alone
    // (reaction 3) it does, as 0x8219C518 doesn't read that.
    #[test]
    fn a_car_braking_for_one_ahead_gets_no_push_as_it_rolls_back() {
        let roads = [one_way(10, &[(0.0, -100.0), (0.0, 100.0)], 0)];
        let pushed = |reaction: u8| {
            let mut physics = crate::npc::tests::ground();
            let mut t = RoadTraffic::default();
            t.index(&roads, &[]);
            let car = Car {
                road: 0,
                forward: true,
                next: 1,
                lane: 0,
            };
            let places = [(car, (0.0, 0.0), 0.0), (car, (0.0, 15.0), 0.0)];
            let vehicles = cars_at(&mut t, &mut physics, &places);
            for _ in 0..60 {
                physics.step(1.0 / 60.0);
            }
            let ids = [0, 1].map(|k: usize| vehicles[k].id.unwrap());
            for _ in 0..2 {
                physics.set_vehicle_velocity(ids[0], Vec3::Z * -0.5);
                physics.set_vehicle_velocity(ids[1], Vec3::Z * -3.0);
                physics.step(1.0 / 60.0);
            }
            assert!(physics.vehicle_speed(ids[0]) < -0.1);
            let react = ReactState { reaction, count: 0 };
            t.reactions
                .insert(BASE, (react, VehicleControls::default()));
            t.drive(&mut physics, &vehicles, &roads, None, None, 1.0 / 60.0);
            assert_eq!(t.reactions[&BASE].0.reaction, reaction);
            physics.vehicle_drive_force(ids[0]).0
        };
        assert_eq!(pushed(1), 0.0, "stopping");
        assert!(pushed(3) > 1000.0, "on its handbrake {}", pushed(3));
    }

    // It holds with something in its way (it wants 0 m/s, under
    // `road_driver::HOLD`): the 360 posts brake 1 there (0x822AB058), so
    // its engine gives it no push (0x8219C648), whichever way it still
    // rolls. The same car with its way clear is pushed.
    #[test]
    fn a_car_that_holds_gets_no_push_whichever_way_it_rolls() {
        let roads = [one_way(10, &[(0.0, -100.0), (0.0, 100.0)], 0)];
        let pushed = |walled: bool, rolls: f32| {
            let mut physics = crate::npc::tests::ground();
            let mut t = RoadTraffic::default();
            t.index(&roads, &[]);
            let car = Car {
                road: 0,
                forward: true,
                next: 1,
                lane: 0,
            };
            let vehicles = cars_at(&mut t, &mut physics, &[(car, (0.0, 0.0), 0.0)]);
            if walled {
                physics.add_static(
                    StaticKey::Object(9),
                    &m2_engine::CollisionShape::cuboid(Vec3::new(4.0, 3.0, 0.5)),
                    Vec3::new(0.0, 1.5, 5.0),
                    Quat::IDENTITY,
                );
            }
            for _ in 0..60 {
                physics.step(1.0 / 60.0);
            }
            let id = vehicles[0].id.unwrap();
            for _ in 0..2 {
                physics.set_vehicle_velocity(id, Vec3::Z * rolls);
                physics.step(1.0 / 60.0);
            }
            let speed = physics.vehicle_speed(id);
            assert!(speed * rolls > 0.0, "rolls at {speed}, not {rolls}");
            t.drive(&mut physics, &vehicles, &roads, None, None, 1.0 / 60.0);
            assert_eq!(t.looks[&BASE].blocked, walled);
            assert!(t.reactions.is_empty());
            physics.vehicle_drive_force(id).0
        };
        for rolls in [1.0, -0.5] {
            assert_eq!(pushed(true, rolls), 0.0, "rolling at {rolls}");
            assert!(pushed(false, rolls) > 100.0, "way clear, at {rolls}");
        }
    }

    // Two that came to be side by side in one lane, each before the other's
    // nose: only one is further along the road (0x822B8710), so that goes
    // and the other after it. By their noses each waited for the other.
    #[test]
    fn two_side_by_side_in_a_lane_both_get_away() {
        let roads = [one_way(10, &[(0.0, -100.0), (0.0, 100.0)], 0)];
        let mut physics = crate::npc::tests::ground();
        let mut t = RoadTraffic::default();
        t.index(&roads, &[]);
        let car = Car {
            road: 0,
            forward: true,
            next: 1,
            lane: 0,
        };
        let vehicles = cars_at(
            &mut t,
            &mut physics,
            &[(car, (-3.5, -60.0), 5.0), (car, (3.5, -59.9), -20.0)],
        );
        for _ in 0..20 * 60 {
            t.drive(&mut physics, &vehicles, &roads, None, None, 1.0 / 60.0);
            physics.step(1.0 / 60.0);
        }
        for v in &vehicles {
            let z = physics.vehicle_transform(v.id.unwrap()).unwrap().w_axis.z;
            assert!(z > 0.0, "stands at {z}");
        }
    }

    /// Four cars, one on each way in, on a two-way road and two one-way ones
    /// that all join the same two junctions, so they come to a junction again
    /// and again: how far each drove in the last 30 of `seconds`, and what
    /// was said of those that stood.
    fn round_the_one_way_pair(
        seed: u32,
        seconds: u32,
        spec: &m2_engine::VehicleSpec,
    ) -> (Vec<f32>, Vec<String>) {
        let roads = [
            road(10, &[(0.0, -40.0), (0.0, 40.0)]),
            one_way(
                11,
                &[(6.0, 46.0), (45.0, 40.0), (45.0, -40.0), (6.0, -46.0)],
                0,
            ),
            one_way(
                12,
                &[(-6.0, 46.0), (-45.0, 40.0), (-45.0, -40.0), (-6.0, -46.0)],
                1,
            ),
        ];
        let port = |x, z| Vec3::new(x, 0.0, z);
        let junction = |entity, s: f32| Junction {
            entity,
            position: port(0.0, 46.0 * s),
            ports: vec![
                (10, port(0.0, 40.0 * s)),
                (11, port(6.0, 46.0 * s)),
                (12, port(-6.0, 46.0 * s)),
            ],
        };
        let mut physics = crate::npc::tests::ground();
        let mut t = RoadTraffic::default();
        t.index(&roads, &[junction(98, 1.0), junction(99, -1.0)]);
        // After `index`, which sets its own.
        t.rng = seed;
        let car = |road, forward, next| Car {
            road,
            forward,
            next,
            lane: 0,
        };
        let vehicles = cars_like(
            spec,
            &mut t,
            &mut physics,
            &[
                (car(0, true, 1), (-2.0, 0.0), 0.0),
                (car(0, false, 0), (2.0, 0.0), 180.0),
                (car(1, true, 2), (45.0, 0.0), 180.0),
                (car(2, false, 1), (-45.0, 0.0), 0.0),
            ],
        );
        let mut went = vec![0.0; vehicles.len()];
        for tick in 0..seconds * 60 {
            t.drive(&mut physics, &vehicles, &roads, None, None, 1.0 / 60.0);
            physics.step(1.0 / 60.0);
            if tick >= (seconds - 30) * 60 {
                for (went, v) in went.iter_mut().zip(&vehicles) {
                    *went += physics.vehicle_velocity(v.id.unwrap()).length() / 60.0;
                }
            }
        }
        (went, t.told)
    }

    /// One car on a road that ends 71 m short of a junction's middle and 23 m
    /// to its side, to turn sharp left onto the only other road there, `wall`
    /// standing on the straight line between the two: where it is after
    /// `seconds`.
    /// The plaza west of the junction at (2609, 1490) lies much like this.
    fn round_a_plaza(wall: Option<Vec3>, seconds: u32) -> (Vec3, RoadTraffic) {
        let mut on = road(11, &[(62.0, 0.0), (90.0, 0.0), (400.0, 0.0)]);
        on.width = 26.0;
        let roads = [one_way(10, &[(-60.0, -71.0), (23.0, -71.0)], 0), on];
        let junctions = [Junction {
            entity: 99,
            position: Vec3::ZERO,
            ports: vec![(10, roads[0].points[1]), (11, roads[1].points[0])],
        }];
        let mut physics = crate::npc::tests::ground();
        if let Some(at) = wall {
            physics.add_static(
                StaticKey::Object(9),
                &m2_engine::CollisionShape::cuboid(Vec3::new(6.0, 3.0, 6.0)),
                at,
                Quat::IDENTITY,
            );
            physics.step(1.0 / 60.0);
        }
        let mut t = RoadTraffic::default();
        t.index(&roads, &junctions);
        let car = Car {
            road: 0,
            forward: true,
            next: 1,
            lane: 0,
        };
        let vehicles = cars_at(&mut t, &mut physics, &[(car, (-20.0, -71.0), 90.0)]);
        let id = vehicles[0].id.unwrap();
        for _ in 0..seconds * 60 {
            t.drive(&mut physics, &vehicles, &roads, None, None, 1.0 / 60.0);
            physics.step(1.0 / 60.0);
        }
        let at = physics.vehicle_transform(id).unwrap().w_axis.truncate();
        (at, t)
    }

    // A sharp left goes by the junction's middle (0x822E4D48), not straight
    // across to the next road, where a plaza's island may stand.
    #[test]
    fn a_car_turns_by_the_junctions_middle() {
        let (at, t) = round_a_plaza(Some(Vec3::new(43.0, 3.0, -34.0)), 40);
        assert!(at.x > 100.0, "at {at}: {:#?}", t.told);
        // On its road, its turn is over.
        assert!(t.turns.is_empty());
    }

    // It keeps to its lane as it comes out of the turn, not to the line from
    // wherever it cut the corner to the road.
    #[test]
    fn a_car_leaves_its_turn_in_its_lane() {
        // It has turned by the middle and is not at its road yet.
        let on_the_way = (12..30)
            .map(|s| round_a_plaza(None, s).0)
            .filter(|at| (30.0..55.0).contains(&at.x))
            .collect::<Vec<_>>();
        assert!(!on_the_way.is_empty());
        for at in on_the_way {
            assert!((at.z - 6.5).abs() < 1.5, "{at}");
        }
    }

    // One that comes out of its turn 9.5 m wide of its lane, past its road's
    // first point, is on that road: it goes on, not back to that point first,
    // and turns at the next junction.
    #[test]
    fn a_car_wide_of_its_lane_after_a_turn_is_on_its_road() {
        let mut on = road(11, &[(0.0, 0.0), (120.0, 0.0)]);
        on.width = 26.0;
        let roads = [on, road(12, &[(130.0, 10.0), (130.0, 400.0)])];
        let junctions = [Junction {
            entity: 99,
            position: Vec3::new(130.0, 0.0, 0.0),
            ports: vec![(11, roads[0].points[1]), (12, roads[1].points[0])],
        }];
        let mut physics = crate::npc::tests::ground();
        let mut t = RoadTraffic::default();
        t.index(&roads, &junctions);
        let car = Car {
            road: 0,
            forward: true,
            next: 0,
            lane: 0,
        };
        let vehicles = cars_at(&mut t, &mut physics, &[(car, (8.0, -3.0), 90.0)]);
        let end_of_turn = Turning {
            points: vec![Vec3::new(-10.0, 0.0, -3.0)],
            halves: vec![lane_half(&roads[0], 0)],
            follower: Follower::default(),
        };
        t.turns.insert(BASE, end_of_turn);
        let id = vehicles[0].id.unwrap();
        let mut at = Vec3::ZERO;
        for _ in 0..30 * 60 {
            t.drive(&mut physics, &vehicles, &roads, None, None, 1.0 / 60.0);
            physics.step(1.0 / 60.0);
            at = physics.vehicle_transform(id).unwrap().w_axis.truncate();
            assert!(at.x > 7.5, "back at {at}");
        }
        assert_eq!(t.cars[&BASE].road, 1, "at {at}");
        assert!(at.z > 40.0, "at {at}");
        assert!(t.turns.is_empty());
    }

    // Where two roads meet so sharply that the one's end lies on the other,
    // a turn just laid still stands.
    #[test]
    fn a_turn_at_a_sharp_corner_is_not_dropped_as_it_is_laid() {
        // Both leave the junction at the origin along +x, 8 degrees apart.
        let mut on = road(11, &[(10.0, 0.0), (200.0, 0.0)]);
        on.width = 26.0;
        let roads = [road(10, &[(100.0, 14.0), (40.0, 5.6)]), on];
        let junctions = [Junction {
            entity: 99,
            position: Vec3::ZERO,
            ports: vec![(10, roads[0].points[1]), (11, roads[1].points[0])],
        }];
        let mut physics = crate::npc::tests::ground();
        let mut t = RoadTraffic::default();
        t.index(&roads, &junctions);
        let car = Car {
            road: 0,
            forward: true,
            next: 1,
            lane: 0,
        };
        let vehicles = cars_at(&mut t, &mut physics, &[(car, (41.0, 3.7), -98.0)]);
        t.drive(&mut physics, &vehicles, &roads, None, None, 1.0 / 60.0);
        assert_eq!((t.cars[&BASE].road, t.cars[&BASE].next), (1, 0));
        assert!(t.turns.contains_key(&BASE));
    }

    // Traffic at a junction moves on again, with a one-way road in and
    // another out: after two minutes all four still drive.
    #[test]
    fn traffic_at_a_junction_of_one_way_roads_keeps_moving() {
        // Four that meet can hold each other up by chance, in one course.
        let mut jams = Vec::new();
        for seed in 1..=8 {
            let (went, told) = round_the_one_way_pair(seed * 7919, 120, &car_sized());
            if went.iter().any(|&m| m <= 30.0) {
                jams.push(format!("seed {seed}: {went:?} {told:#?}"));
            }
        }
        assert!(jams.len() < 2, "{jams:#?}");
    }

    // One that comes out of its turn wide is back in its lane well before
    // its road's next point, not slantwise over the others' all the way.
    #[test]
    fn a_car_out_of_a_turn_wide_is_soon_back_in_its_lane() {
        let mut on = road(11, &[(0.0, 0.0), (160.0, 0.0)]);
        on.width = 26.0;
        let roads = [on];
        let mut physics = crate::npc::tests::ground();
        let mut t = RoadTraffic::default();
        t.index(&roads, &[]);
        let car = Car {
            road: 0,
            forward: true,
            next: 1,
            lane: 0,
        };
        // Its lane is 6.5 m to the right.
        let vehicles = cars_at(&mut t, &mut physics, &[(car, (8.0, -3.0), 90.0)]);
        let id = vehicles[0].id.unwrap();
        let mut looked = 0;
        for _ in 0..20 * 60 {
            t.drive(&mut physics, &vehicles, &roads, None, None, 1.0 / 60.0);
            physics.step(1.0 / 60.0);
            let at = physics.vehicle_transform(id).unwrap().w_axis;
            if (50.0..120.0).contains(&at.x) {
                // Within its lane, 13 m wide.
                assert!((at.z - 6.5).abs() < 3.0, "at {at}");
                looked += 1;
            }
        }
        assert!(looked > 0);
    }

    // Out round a slow car it goes on as it heads first, and is in the other
    // lane only its speed and 10 m further on (0x822C0958); back in the lane it
    // wants, its way starts there at once.
    #[test]
    fn a_car_leaves_its_lane_by_a_lead_in_and_comes_back_without() {
        let mut r = road(10, &[(0.0, -190.0), (0.0, 190.0)]);
        r.width = 44.0;
        r.lanes = Some(m2_engine::population::RoadLanes {
            strips: [(2, 4.0), (0, 7.5), (0, 7.5), (1, 4.0)],
            direction: None,
        });
        let roads = [r];
        let mut physics = crate::npc::tests::ground();
        let mut t = RoadTraffic::default();
        t.index(&roads, &[]);
        let car = Car {
            road: 0,
            forward: true,
            next: 1,
            lane: 0,
        };
        let x = [0, 1].map(|n| lane_point(&roads[0], 1, true, n).x);
        let mut vehicles = cars_at(
            &mut t,
            &mut physics,
            &[(car, (x[0], -170.0), 0.0), (car, (x[0], -130.0), 0.0)],
        );
        vehicles[1].spec.tuning.max_speed = Some(3.0);
        let id = vehicles[0].id.unwrap();
        let (mut lane, mut changes) = (0, Vec::new());
        for _ in 0..30 * 60 {
            let here = physics.vehicle_transform(id).unwrap().w_axis;
            let speed = physics.vehicle_speed(id);
            t.drive(&mut physics, &vehicles, &roads, None, None, 1.0 / 60.0);
            let now = t.cars[&BASE].lane;
            if now != lane {
                lane = now;
                let way = &t.along[&BASE];
                let on = way
                    .points
                    .iter()
                    .position(|p| (p.x - (x[now] - road_driver::ROUTE_RIGHT)).abs() < 0.1)
                    .unwrap();
                let ahead = way.points[on].z - here.z;
                let want = if now == 1 { speed + 10.0 } else { 0.0 };
                assert!((ahead - want).abs() < 0.1, "lane {now}: {ahead}, {want}");
                assert_eq!(on, if now == 1 { 2 } else { 0 });
                assert_eq!(way.halves.len(), way.points.len());
                changes.push((now, here.z));
            }
            physics.step(1.0 / 60.0);
            // By 40 m on it is in the lane it changed to.
            if let Some(&(n, z)) = changes.last()
                && (z + 40.0..z + 45.0).contains(&here.z)
            {
                assert!((here.x - x[n]).abs() < 3.0, "lane {n}: at {here}");
            }
        }
        let lanes: Vec<_> = changes.iter().map(|c| c.0).collect();
        assert_eq!(lanes, [1, 0], "{changes:?}");
    }

    // Out of its turn it keeps to the list it had in it: its next road from
    // 5 m in (0x822C1240), a tenth of the road if that is less, not laid anew
    // from where it is.
    #[test]
    fn a_car_keeps_the_way_its_turn_was_laid_with() {
        for (length, road_from_5_m) in [
            (95.0, [5.0, 20.0, 35.0, 50.0, 65.0, 80.0, 95.0].as_slice()),
            (40.0, &[4.0, 11.2, 18.4, 25.6, 32.8, 40.0]),
        ] {
            let roads = [
                road(10, &[(0.0, -60.0), (0.0, -10.0)]),
                road(11, &[(-10.0, 0.0), (-10.0 - length, 0.0)]),
            ];
            let junctions = [Junction {
                entity: 99,
                position: Vec3::ZERO,
                ports: vec![(10, roads[0].points[1]), (11, roads[1].points[0])],
            }];
            let mut physics = crate::npc::tests::ground();
            let mut t = RoadTraffic::default();
            t.index(&roads, &junctions);
            let car = Car {
                road: 0,
                forward: true,
                next: 1,
                lane: 0,
            };
            let vehicles = cars_at(&mut t, &mut physics, &[(car, (-2.0, -40.0), 0.0)]);
            let (mut turning, mut ways) = (None, Vec::new());
            for _ in 0..20 * 60 {
                t.drive(&mut physics, &vehicles, &roads, None, None, 1.0 / 60.0);
                physics.step(1.0 / 60.0);
                if let Some(turn) = t.turns.get(&BASE) {
                    turning = Some(turn.way(t.cars[&BASE], &roads[1]).1);
                } else if t.cars[&BASE].road == 1 {
                    let on = &t.along[&BASE];
                    ways.push((on.places.clone(), on.points.clone()));
                }
            }
            let turning = turning.expect("it turned");
            assert!(ways.len() > 60, "{}", ways.len());
            for (places, points) in ways {
                assert!(turning.ends_with(&points), "{points:?} not of {turning:?}");
                let on = &places[places.len() - road_from_5_m.len()..];
                assert!(
                    on.iter()
                        .zip(road_from_5_m)
                        .all(|(a, b)| (a - b).abs() < 1e-3),
                    "{places:?}"
                );
            }
        }
    }

    // Its way is laid every 15 m, in five steps at least, to its road's end.
    #[test]
    fn a_road_is_laid_out_every_15_m() {
        let r = road(10, &[(0.0, 0.0), (0.0, 100.0)]);
        let car = |forward| Car {
            road: 0,
            forward,
            next: 0,
            lane: 0,
        };
        assert_eq!(
            laid(&r, car(true), 10.0).0,
            [10.0, 25.0, 40.0, 55.0, 70.0, 85.0, 100.0]
        );
        let (places, points) = laid(&r, car(false), 50.0);
        assert_eq!(places, [50.0, 60.0, 70.0, 80.0, 90.0, 100.0]);
        assert!((points[1].z - 40.0).abs() < 1e-3, "{points:?}");
        assert!(points[5].z.abs() < 1e-3, "{points:?}");
        // Steps are counted down: 65 m make five of 13, 85 m five of 15.
        assert_eq!(
            laid(&r, car(true), 35.0).0,
            [35.0, 48.0, 61.0, 74.0, 87.0, 100.0]
        );
        assert_eq!(
            laid(&r, car(true), 15.0).0,
            [15.0, 30.0, 45.0, 60.0, 75.0, 100.0]
        );
    }

    // Both ways keep half a metre further right than their lane's middle, up
    // to the lane's end, where a turn begins.
    #[test]
    fn a_road_is_laid_half_a_metre_right_of_the_lanes_middle() {
        let r = road(10, &[(0.0, 0.0), (0.0, 100.0)]);
        for (forward, right) in [(true, -1.0), (false, 1.0)] {
            let car = Car {
                road: 0,
                forward,
                next: 0,
                lane: 0,
            };
            let middle = right * keep_right(&r, forward, 0);
            let (_, points) = laid(&r, car, 10.0);
            let (end, before) = points.split_last().unwrap();
            assert!((end.x - middle).abs() < 1e-3, "{points:?}");
            for p in before {
                assert!((p.x - middle - right * 0.5).abs() < 1e-3, "{points:?}");
            }
        }
    }

    // Cars as wide as a tank, on roads 8 m across. These four courses were
    // picked because they jammed for good while a car headed straight for its
    // road's next point. A few others still jam:
    // docs/fidelity/gaps/traffic-along-the-road.md.
    #[test]
    fn wide_cars_get_past_each_other_after_a_turn() {
        std::thread::scope(|s| {
            for seed in [12, 14, 23, 27] {
                s.spawn(move || {
                    let (went, told) = round_the_one_way_pair(seed * 7919, 120, &stand_in());
                    assert!(
                        went.iter().all(|&m| m > 30.0),
                        "seed {seed}: {went:?} {told:#?}"
                    );
                });
            }
        });
    }

    // Not a check: counts, for the notes, the courses on which a car went
    // under 30 m in its last 30 s, of 40 for each size and time. Run by hand:
    // docs/fidelity/gaps/traffic-along-the-road.md.
    #[test]
    #[ignore = "counts jams for the notes, minutes long"]
    fn how_many_courses_jam() {
        for (name, wide, seconds) in [
            ("tank-sized, 2 minutes", true, 120),
            ("tank-sized, 4 minutes", true, 240),
            ("car-sized, 2 minutes", false, 120),
        ] {
            let next = std::sync::atomic::AtomicU32::new(1);
            let jammed = std::sync::Mutex::new(Vec::new());
            std::thread::scope(|s| {
                for _ in 0..4 {
                    s.spawn(|| {
                        loop {
                            let seed = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if seed > 40 {
                                break;
                            }
                            let spec = if wide { stand_in() } else { car_sized() };
                            let (went, _) = round_the_one_way_pair(seed * 7919, seconds, &spec);
                            if went.iter().any(|&m| m <= 30.0) {
                                jammed.lock().unwrap().push(seed);
                            }
                        }
                    });
                }
            });
            let mut jammed = jammed.into_inner().unwrap();
            jammed.sort_unstable();
            println!("{name}: {} of 40 jam: {jammed:?}", jammed.len());
        }
    }

    // Each that stands five seconds is told of once, with what for.
    #[test]
    fn the_log_names_what_a_standing_car_waits_for() {
        let (mut t, mut physics, vehicles, roads) = a_junctions_traffic();
        // Till the next ones come up: one squeezes in beside the one at the wall
        // and nudges it aside, and then it stands anew.
        for _ in 0..18 * 60 {
            t.drive(&mut physics, &vehicles, &roads, None, None, 1.0 / 60.0);
            physics.step(1.0 / 60.0);
        }
        let told = t.told;
        let of = |k: u32| {
            let car = format!("{:#x}: has stood 5 s on road ", BASE + k);
            told.iter().filter(|l| l.contains(&car)).collect::<Vec<_>>()
        };
        println!("{told:#?}");
        // The one at the wall, and the one at its road's end.
        assert_eq!((of(2).len(), of(3).len()), (1, 1), "{told:#?}");
        assert!(of(2)[0].ends_with(" in the way"), "{told:#?}");
        assert!(of(3)[0].ends_with("its road leads nowhere"), "{told:#?}");
    }

    // By a car ahead, and by her.
    #[test]
    fn the_log_names_the_car_or_player_ahead() {
        let roads = [one_way(10, &[(0.0, -190.0), (0.0, 190.0)], 0)];
        let mut physics = crate::npc::tests::ground();
        let mut t = RoadTraffic::default();
        t.index(&roads, &[]);
        let car = Car {
            road: 0,
            forward: true,
            next: 1,
            lane: 0,
        };
        let vehicles = cars_at(
            &mut t,
            &mut physics,
            &[(car, (-2.4, -60.0), 0.0), (car, (2.4, -54.8), 0.0)],
        );
        let her = Some(Vec3::new(2.4, 0.0, -48.0));
        for _ in 0..6 * 60 {
            t.drive(&mut physics, &vehicles, &roads, None, her, 1.0 / 60.0);
            physics.step(1.0 / 60.0);
        }
        let told = t.told;
        let has = |k: u32, what: &str| {
            let car = format!("{:#x}: ", BASE + k);
            told.iter().any(|l| l.contains(&car) && l.contains(what))
        };
        assert!(
            has(0, ": a car ahead 7.1 m off at (2.4, -54.8)"),
            "{told:#?}"
        );
        assert!(has(1, ": the player on foot 6.8 m off at "), "{told:#?}");
    }

    /// Four cars on two roads that meet and one that leads nowhere: two in
    /// one lane, one nose to a wall, one near its dead end.
    fn a_junctions_traffic() -> (RoadTraffic, Physics, Vec<ParkedVehicle>, Vec<Road>) {
        let roads = vec![
            road(10, &[(0.0, -150.0), (0.0, -10.0)]),
            road(11, &[(0.0, 10.0), (0.0, 150.0)]),
            road(12, &[(60.0, 0.0), (60.0, 150.0)]),
        ];
        let junctions = [Junction {
            entity: 99,
            position: Vec3::ZERO,
            ports: vec![
                (10, Vec3::new(0.0, 0.0, -10.0)),
                (11, Vec3::new(0.0, 0.0, 10.0)),
            ],
        }];
        let mut physics = crate::npc::tests::ground();
        let mut t = RoadTraffic::default();
        t.index(&roads, &junctions);
        let on = |road| Car {
            road,
            forward: true,
            next: 1,
            lane: 0,
        };
        let vehicles = cars_at(
            &mut t,
            &mut physics,
            &[
                (on(0), (-2.0, -100.0), 0.0),
                (on(0), (-2.0, -80.0), 0.0),
                (on(1), (-2.0, 60.0), 0.0),
                (on(2), (58.0, 110.0), 0.0),
            ],
        );
        physics.add_static(
            StaticKey::Object(9),
            &m2_engine::CollisionShape::cuboid(Vec3::new(4.0, 3.0, 0.5)),
            Vec3::new(-2.0, 1.5, 90.0),
            Quat::IDENTITY,
        );
        physics.step(1.0 / 60.0);
        (t, physics, vehicles, roads)
    }

    /// `seconds` of that traffic at `fps`: where each car is each tick and
    /// how fast it goes, to the bit, and what the log wrote.
    fn drive_the_junction(fps: u32, seconds: u32, logged: bool) -> (Vec<u32>, String) {
        let (mut t, mut physics, vehicles, roads) = a_junctions_traffic();
        t.log = logged.then(Box::default);
        let dt = 1.0 / fps as f32;
        let mut went = Vec::new();
        for _ in 0..fps * seconds {
            t.drive(&mut physics, &vehicles, &roads, None, None, dt);
            physics.step(dt);
            for id in vehicles.iter().filter_map(|v| v.id) {
                let at = physics.vehicle_transform(id).unwrap();
                went.extend(at.to_cols_array().map(f32::to_bits));
                went.extend(physics.vehicle_velocity(id).to_array().map(f32::to_bits));
            }
        }
        went.push(t.rng);
        (went, t.log.map_or(String::new(), |l| l.text().to_owned()))
    }

    /// The value of `key` in a line of the traffic log.
    fn field<'a>(line: &'a str, key: &str) -> &'a str {
        line.split(' ')
            .find_map(|f| f.strip_prefix(key)?.strip_prefix('='))
            .unwrap_or_else(|| panic!("no {key} in {line}"))
    }

    // `--traffic-log` only looks: the same traffic, to the last bit and
    // the last random number, with it and without.
    #[test]
    fn traffic_drives_the_same_with_the_log_on_and_off() {
        let (with, log) = drive_the_junction(60, 15, true);
        let (without, none) = drive_the_junction(60, 15, false);
        assert!(with == without, "the log changed how they drive");
        assert!(none.is_empty());
        // And there was something to change: they drove, and were held up
        // by each thing the scene has.
        let held: HashSet<&str> = log.lines().map(|l| field(l, "held")).collect();
        for cause in ["none", "car_ahead", "in_the_way", "dead_end"] {
            assert!(held.contains(cause), "no {cause} in {held:?}");
        }
        let roads: HashSet<&str> = log.lines().map(|l| field(l, "road")).collect();
        assert_eq!(roads.len(), 3, "{roads:?}");
        let turned = log
            .lines()
            .filter(|l| field(l, "car") == "0xf2000001")
            .map(|l| field(l, "road"))
            .collect::<HashSet<_>>();
        assert_eq!(turned.len(), 2, "it crossed the junction: {turned:?}");
        let fast = |l: &str| field(l, "speed").parse::<f32>().unwrap() > 3.0;
        assert!(log.lines().any(fast));
    }

    // A line for each car in each tenth of a second, at any frame rate,
    // each within a frame of its tenth.
    #[test]
    fn the_log_writes_each_car_ten_times_a_second_at_any_frame_rate() {
        for fps in [30, 60, 144] {
            let (_, log) = drive_the_junction(fps, 5, true);
            let mut times: HashMap<&str, Vec<f64>> = HashMap::new();
            for l in log.lines() {
                let t = field(l, "t").parse().unwrap();
                times.entry(field(l, "car")).or_default().push(t);
            }
            assert_eq!(times.len(), 4, "{fps} fps");
            for (car, times) in times {
                assert_eq!(times.len(), 50, "{car} at {fps} fps");
                for (k, t) in times.iter().enumerate() {
                    let late = t - k as f64 * 0.1;
                    assert!(
                        (-0.0011..1.0 / f64::from(fps) + 0.0011).contains(&late),
                        "{car} at {fps} fps: line {k} at {t}"
                    );
                }
            }
        }
    }

    // A wreck and the car she took are still told of.
    #[test]
    fn the_log_names_a_wreck_and_the_car_she_took() {
        let (mut t, mut physics, mut vehicles, roads) = a_junctions_traffic();
        t.log = Some(Box::default());
        vehicles[0].wrecked = true;
        t.drive(&mut physics, &vehicles, &roads, Some(1), None, 0.1);
        let log = t.log.as_ref().unwrap().text();
        let held: Vec<&str> = log.lines().map(|l| field(l, "held")).collect();
        assert_eq!(held.len(), 4, "{log}");
        assert_eq!(held[..2], ["wrecked", "taken"]);
    }

    // Play started again (a save loaded, back to the menu) is a new world
    // and new traffic: the log goes on in the same file, its time with it.
    #[test]
    fn the_log_goes_on_when_play_starts_again() {
        let path = std::env::temp_dir().join(format!("m2-log-again-{}.txt", std::process::id()));
        let mut kept = None;
        for _ in 0..2 {
            let (mut t, mut physics, mut vehicles, roads) = a_junctions_traffic();
            vehicles[0].wrecked = true;
            t.keep_log(kept.take());
            t.log_to(Some(&path)).unwrap();
            for _ in 0..2 {
                t.drive(&mut physics, &vehicles, &roads, None, None, 0.1);
            }
            kept = t.take_log();
            assert!(t.log.is_none());
        }
        let text = std::fs::read_to_string(&path).unwrap();
        drop(kept);
        std::fs::remove_file(&path).unwrap();
        let wreck: Vec<(&str, &str)> = text
            .lines()
            .filter(|l| field(l, "held") == "wrecked")
            .map(|l| (field(l, "t"), field(l, "for")))
            .collect();
        // The wreck of the new world is another car.
        let want = [
            ("0.000", "0.00"),
            ("0.100", "0.10"),
            ("0.200", "0.00"),
            ("0.300", "0.10"),
        ];
        assert_eq!(wreck, want);
        assert_eq!(text.lines().count(), 16);
    }

    // Off unless asked for, and one it already writes goes on.
    #[test]
    fn the_log_is_off_unless_asked_for() {
        let mut t = RoadTraffic::default();
        assert!(t.log.is_none());
        let path = std::env::temp_dir().join(format!("m2-log-to-{}.txt", std::process::id()));
        t.log_to(Some(&path)).unwrap();
        std::fs::write(&path, "kept").unwrap();
        t.log_to(Some(&path)).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "kept");
        t.log_to(None).unwrap();
        assert!(t.log.is_none());
        std::fs::remove_file(&path).unwrap();
        assert!(t.log_to(Some(&path.join("no such folder/log"))).is_err());
    }
}
