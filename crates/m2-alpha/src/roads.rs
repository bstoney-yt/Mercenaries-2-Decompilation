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
//!   `LaneData` strips.
//! - Inferred from samples: that a zone's first count is how many
//!   vehicles are out, and that the zone of highest priority rules; that
//!   a `LaneData` strip of kind 0 is a lane of traffic, its width a share
//!   of the road's ([`m2_engine::population::RoadLanes`]): they drive the
//!   middle of one of the lanes on the right, and only on roads with one
//!   (not the sidewalks, curbs, walls and driveways placed as roads).
//! - From the 360 code ([`m2_engine::road_driver`], 0x822AAD80): each
//!   drives by 0x822AC008 toward its lane's next point at 20 m/s, 10 near
//!   its road's end, stopping short of an end that leads nowhere; it eases off and
//!   stops behind a car (or her) ahead in its lane, stops while a box
//!   just ahead of it meets something, and brakes and holds under
//!   0.5 m/s.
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
//! - At a junction ([`m2_engine::flow_control`]): the junction pieces'
//!   and the light props' flow controls hold the cars bound for them
//!   (0x822B81A0, 0x822B9210), and a car picks its way on as it nears the
//!   junction (0x822FF590): a 0.2 chance of a turn, else the other order
//!   of turns, the first arm that fits taken, else back the way it came.
//!   Not ported: the 360's density grid for rings that ask it; the upkeep
//!   of states 7 and 8 (0x8226AE98).

use std::collections::{HashMap, HashSet};

use m2_engine::car_ahead::{self, Order, ReactState};
use m2_engine::car_driver::{CarDriver, CarInputs, CarState};
use m2_engine::dynamic_road::Piece;
use m2_engine::flow_control::{self, Arms, FlowControls, Spot};
use m2_engine::physics::StaticKey;
use m2_engine::population::{DensityZone, zone_at};
use m2_engine::road_population::{self, Mode, Spawner, Viewer};
use m2_engine::road_ring::{self, Flood, RingPoint, RoadNet};
use m2_engine::world::{Junction, Road};
use m2_engine::{Physics, VehicleControls, road_driver};
use m2_math::glam::{Quat, Vec2, Vec3};

use crate::scene::{ParkedVehicle, Scene};

/// A ring point's road must be longer than this, and the point is kept
/// this far off its ends, metres (0x8226A438).
const SHORTEST: f32 = 12.0;
const END_GAP: f32 = 6.0;
/// A point of the way is reached this near, metres.
const ARRIVE: f32 = 6.0;
/// Or once gone past it, this near (Invented: wide enough for a car that
/// ran a lane's width or two wide of it).
const PASSED: f32 = 20.0;
/// A road's end meets a junction's port this near, metres.
const PORT: f32 = 8.0;
/// Top speed when the template gives none, m/s.
const DEFAULT_TOP: f32 = 20.0;
/// A vehicle not loaded after this many seconds never will be.
const GIVE_UP: f32 = 30.0;
/// Road vehicles' entities, which no layer uses.
const BASE: u32 = 0xf200_0000;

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
}

/// Where a road vehicle is, by its road, way and lane, for those behind
/// it (the 360's road registry, store 0x8365739C).
#[derive(Clone, Copy, Debug)]
struct OnRoad {
    entity: u32,
    road: usize,
    forward: bool,
    lane: usize,
    at: Vec3,
    heading: Vec3,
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
    /// Per road entity: the junctions it meets and the port where.
    ends: HashMap<u32, Vec<(usize, Vec3)>>,
    cars: HashMap<u32, Car>,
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
    /// Her place last frame, for her speed.
    last_focus: Option<Vec3>,
    /// The junctions' flow controls ([`flow_control`]), the junctions
    /// with their arms, each road's end junctions, and the way each car
    /// will take at the end of its road (picked as it nears the
    /// junction, which a T-junction's arms ask).
    flow: FlowControls,
    arms: Vec<Arms>,
    road_ends: HashMap<u32, [u32; 2]>,
    plans: HashMap<u32, Option<(usize, bool)>>,
    /// Whether a car held at a junction has been logged.
    held_logged: bool,
    /// What the junction check reads ([`JunctionStats`]).
    pub stats: JunctionStats,
    /// The bridge and elevated-freeway pieces whose going closes roads
    /// ([`m2_engine::dynamic_road`]), by entity, and those gone.
    dynamic: HashMap<u32, Piece>,
    gone: HashSet<u32>,
    /// Each one's wanted lane (the one it came out in) and its
    /// lane-change flag ([`road_driver::choose_lane`]).
    lane_wanted: HashMap<u32, (usize, bool)>,
    /// The people timers (0x8380ECD4, 0x8380ECE0), the placer's turn
    /// counter (0x8380ECD0) and the passers-by made so far.
    people_timers: m2_engine::population::PeopleTimers,
    people_turn: u32,
    walkers_made: u32,
}

/// Counts for the junction check (`--junctions`): the cars a junction's
/// control slowed or stopped, by kind; the ways a car could not take for
/// a closed road; and the cars that drove onto a closed road (which must
/// stay none).
#[derive(Debug, Default)]
pub struct JunctionStats {
    pub held_by_light: HashSet<u32>,
    /// (junction index, car).
    pub stopped_by_light: HashSet<(usize, u32)>,
    pub held_by_yield: HashSet<u32>,
    /// By closed road (entity): the ways not taken for it.
    pub turned_from_closed: HashMap<u32, u32>,
    pub onto_closed: Vec<(u32, u32)>,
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

    fn index(
        &mut self,
        roads: &[Road],
        junctions: &[Junction],
        controls: &[Spot],
        dynamic: &[Piece],
    ) {
        if self.indexed {
            return;
        }
        self.indexed = true;
        self.flow = FlowControls::new(controls);
        self.arms = junctions
            .iter()
            .map(|j| Arms {
                entity: j.entity,
                at: j.position,
                arms: j.ports.clone(),
            })
            .collect();
        self.road_ends = roads.iter().map(|r| (r.entity, r.ends)).collect();
        // The dynamic roads' builds close the roads in their slots off
        // the road's two ends (0x82268DB0).
        self.dynamic = dynamic.iter().map(|p| (p.entity, p.clone())).collect();
        let shut: Vec<u32> = dynamic
            .iter()
            .flat_map(|p| p.built.closed.iter().copied())
            .collect();
        for &r in &shut {
            self.flow.close_road(r, &self.arms);
        }
        eprintln!(
            "dynamic roads: {} pieces, {} roads closed by their builds",
            dynamic.len(),
            shut.len()
        );
        let count = |k| controls.iter().filter(|c| c.kind == k).count();
        eprintln!(
            "flow controls: {} ({} lights, {} yields, {} T-junctions, {} stop signs)",
            controls.len(),
            count(flow_control::Kind::TrafficLight),
            count(flow_control::Kind::Yield),
            count(flow_control::Kind::YieldT),
            count(flow_control::Kind::StopSign)
        );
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

    /// The dynamic-road pieces among `gone` (entities of objects that
    /// died) close their roads, once each: the piece's own and the road or
    /// piece each of its ends joins (`RoadMgr_OnObjectGone` 0x82263058).
    /// Returns the roads closed.
    pub fn objects_gone(&mut self, gone: impl IntoIterator<Item = u32>) -> Vec<u32> {
        let mut closed = Vec::new();
        for e in gone {
            let Some(piece) = self.dynamic.get(&e) else {
                continue;
            };
            if !self.gone.insert(e) {
                continue;
            }
            let roads = piece.closes();
            for &r in &roads {
                self.flow.close_road(r, &self.arms);
            }
            // The ways picked are picked again at their junctions.
            self.plans.clear();
            eprintln!("dynamic road: {e:#x} gone, roads closed {roads:x?}");
            closed.extend(roads);
        }
        closed
    }

    /// The dynamic-road pieces, by entity.
    pub fn dynamic_pieces(&self) -> impl Iterator<Item = u32> + '_ {
        self.dynamic.keys().copied()
    }

    /// Each dynamic-road piece not yet gone: its entity, where it stands
    /// and the roads its going would close.
    pub fn standing_pieces(&self) -> Vec<(u32, Vec3, Vec<u32>)> {
        let mut v: Vec<_> = self
            .dynamic
            .values()
            .filter(|p| !self.gone.contains(&p.entity))
            .map(|p| (p.entity, p.at, p.closes()))
            .collect();
        v.sort_by_key(|p| p.0);
        v
    }

    /// The junctions a traffic light has entered: each one's index, where
    /// it stands and its light timer's phase.
    pub fn lit_junctions(&self) -> Vec<(usize, Vec3, usize)> {
        let mut out: Vec<(usize, Vec3, usize)> = self
            .flow
            .timers
            .iter()
            .filter_map(|(&j, t)| Some((j, self.arms.get(j)?.at, t.phase)))
            .collect();
        out.sort_by_key(|a| a.0);
        out
    }

    /// Where the junctions that any of `roads` (entities) meet stand,
    /// leaving out those where only they and other dynamic-road pieces
    /// meet (the joints along a bridge).
    pub fn junctions_of(&self, roads: &[u32]) -> Vec<Vec3> {
        self.arms
            .iter()
            .filter(|j| j.arms.iter().any(|(r, _)| roads.contains(r)))
            .filter(|j| {
                j.arms
                    .iter()
                    .any(|(r, _)| !roads.contains(r) && !self.dynamic.contains_key(r))
            })
            .map(|j| j.at)
            .collect()
    }

    /// Whether road `road` (entity) is one traffic drives, met by a
    /// junction.
    pub fn drives(&self, road: u32, roads: &[Road]) -> bool {
        self.by_entity
            .get(&road)
            .is_some_and(|&i| roads[i].drivable() && roads[i].points.len() >= 2)
            && self
                .arms
                .iter()
                .any(|j| j.arms.iter().any(|&(r, _)| r == road))
    }

    /// Whether road `road` (entity) is closed.
    pub fn is_closed(&self, road: u32) -> bool {
        self.flow.closed.contains(&road)
    }

    /// The road (entity) each road car is on now.
    pub fn car_roads<'a>(&'a self, roads: &'a [Road]) -> impl Iterator<Item = (u32, u32)> + 'a {
        self.cars
            .iter()
            .filter_map(|(&e, c)| Some((e, roads.get(c.road)?.entity)))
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
        self.index(
            &index.roads,
            &index.junctions,
            &index.flow_controls,
            &index.dynamic_roads,
        );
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
        let live = self.cars.keys().filter(|e| !self.taken.contains(e)).count();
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
                index,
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
        self.looks.clear();
        self.drivers.clear();
        self.reactions.clear();
        self.loading.clear();
        self.reloading.clear();
        self.taken.clear();
        self.plans.clear();
        self.lane_wanted.clear();
        self.flow.forget_cars();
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
        index: &m2_engine::world::WorldIndex,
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
                    let Some(w) = index.walker_at(road, along + gap * k as f32, side, entity)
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
            let forward = (p.dir == 1) != ask.toward;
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
                // A wrecked one, or hers, no longer drives the roads: it
                // keeps no place in a junction's line.
                if v.wrecked || self.taken.contains(&e) {
                    return None;
                }
                let m = physics.vehicle_transform(v.id?)?;
                Some(OnRoad {
                    entity: e,
                    road: car.road,
                    forward: car.forward,
                    lane: car.lane,
                    at: m.w_axis.truncate(),
                    heading: m.transform_vector3(Vec3::Z).with_y(0.0),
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
                    Some(m.transform_vector3(Vec3::Z).with_y(0.0)),
                    id.map_or(Vec3::ZERO, |id| physics.vehicle_velocity(id)),
                )
            })
            .or(player.map(|p| (p, None, Vec3::ZERO)));
        // The junctions' controls, each frame (0x8240ADF8): the light
        // timers on, the queues let go of the cars past them.
        self.flow.update(dt, &self.arms, &self.road_ends, |e| {
            mine.iter()
                .find(|o| o.entity == e)
                .map(|o| (o.at, o.heading.normalize_or_zero()))
        });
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
                continue;
            }
            let Some(at) = physics.vehicle_transform(id) else {
                continue;
            };
            let here = at.w_axis.truncate();
            // Along the road to its end, then on at the junction there.
            for _ in 0..4 {
                let r = &roads[car.road];
                let target = lane_point(r, car.next, car.forward, car.lane);
                if !reached(r, car, target, here) {
                    break;
                }
                let last = r.points.len() - 1;
                match (car.forward, car.next) {
                    (true, n) if n < last => car.next += 1,
                    (false, n) if n > 0 => car.next -= 1,
                    // A road that leads nowhere: it stays, stopped short
                    // of its end (0x822B9440), not turned back.
                    _ if self.ways_out(car, roads).is_empty() => break,
                    // Held at the line by the junction's control: it does
                    // not go on to the next road until let go.
                    _ if self.held_at_line(entity, car, roads) => break,
                    _ => {
                        // A way picked before a road closed is picked again.
                        let way = match self.plans.remove(&entity) {
                            Some(w)
                                if w.is_none_or(|(k, _)| {
                                    !self.flow.closed.contains(&roads[k].entity)
                                }) =>
                            {
                                w
                            }
                            _ => self.plan(car, roads),
                        };
                        car = self.take(car, way, roads);
                        let now = roads[car.road].entity;
                        if self.flow.closed.contains(&now) {
                            eprintln!(
                                "junction check: car {entity:#x} drove onto closed road {now:#x}"
                            );
                            self.stats.onto_closed.push((entity, now));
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
            let same_way =
                |o: &&OnRoad| o.entity != entity && o.road == car.road && o.forward == car.forward;
            let ahead_in = |n: usize| {
                mine.iter()
                    .filter(same_way)
                    .filter(|o| o.lane == n && flat(o.at - here).dot(forward) > 0.0)
                    .map(|o| {
                        (
                            flat(o.at - here).length(),
                            flat(o.velocity).dot(forward).max(0.0),
                        )
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0))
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
            let target = lane_point(r, car.next, car.forward, car.lane);
            self.cars.insert(entity, car);
            // The 360's road driver (0x822AAD80, [`road_driver`]): 20 m/s,
            // 10 near its road's end, none short of an end that leads
            // nowhere, less for a car ahead in its lane, and none while a
            // box just ahead of it meets something. (No faster than its
            // template's top speed.)
            let (remaining, length) = along(r, car, here);
            let mut want =
                road_driver::base_speed(remaining, length, off_ends(&r.points, here)).min(top);
            if road_driver::near_end(remaining, length, road_driver::DEAD_END)
                && self.ways_out(car, roads).is_empty()
            {
                want = 0.0;
            }
            // The junction ahead's flow control (0x822B81A0, 0x822B9210):
            // the first claiming its road whose junction that is.
            if let Some(j) = self.junction_ahead(car, roads)
                && let Some(c) = self.flow.holding(r.entity, j)
            {
                let way = match self.plans.get(&entity) {
                    Some(&w) => w,
                    None => {
                        let w = self.plan(car, roads);
                        self.plans.insert(entity, w);
                        w
                    }
                };
                let to = way.map_or(r.entity, |(k, _)| roads[k].entity);
                let held = self.flow.speed(c, entity, r.entity, Some(to), want, |m| {
                    road_driver::near_end(remaining, length, m)
                });
                if held < want {
                    let stats = &mut self.stats;
                    match self.flow.controls[c].kind {
                        flow_control::Kind::TrafficLight => {
                            stats.held_by_light.insert(entity);
                            // Under the driver's hold (the stop codes are
                            // negative): it brakes to a stop.
                            if held < road_driver::HOLD {
                                stats.stopped_by_light.insert((j, entity));
                            }
                        }
                        flow_control::Kind::Yield | flow_control::Kind::YieldT => {
                            stats.held_by_yield.insert(entity);
                        }
                        flow_control::Kind::StopSign => {}
                    }
                }
                if held < want && !self.held_logged {
                    self.held_logged = true;
                    eprintln!(
                        "flow control: a car held at a junction ({:?}, {held:.1} m/s asked of {want:.1})",
                        self.flow.controls[c].kind
                    );
                }
                want = want.min(held);
            }
            let ahead = mine
                .iter()
                .filter(|o| o.entity != entity && o.road == car.road && o.forward == car.forward)
                .filter(|o| o.lane == car.lane)
                .map(|o| (o.at, o.heading, o.velocity, true))
                .chain(
                    her_car
                        // On foot she has no vehicle class (0x82255118).
                        .map(|(p, h, v)| (p, h.unwrap_or(heading), v, h.is_some()))
                        // Her, on foot or in her vehicle, in its lane: the
                        // 360 puts her on a lane of the road she is on when
                        // how far she is from its line falls in that lane's
                        // strip (0x822644E0, 0x82263C98, the strips laid
                        // out by 0x8223E508).
                        .filter(|&(p, ..)| in_lane(r, car, p)),
                )
                .filter(|&(p, ..)| flat(p - here).dot(forward) > 0.0)
                .min_by(|a, b| {
                    here.distance_squared(a.0)
                        .total_cmp(&here.distance_squared(b.0))
                });
            if let Some((p, h, ..)) = ahead {
                let aligned = flat(h).normalize_or_zero().dot(forward) >= road_driver::AHEAD_COS;
                if let Some(s) =
                    road_driver::follow(here.distance(p), speed.max(0.0), want, aligned)
                {
                    want = want.min(s);
                }
            }
            let look = self.looks.entry(entity).or_default();
            look.next -= dt;
            if look.next <= 0.0 {
                let last = r.points.len().saturating_sub(1).max(1);
                let t = car.next as f32 / last as f32;
                look.next = road_driver::probe_every(t, self.rng as f32 / u32::MAX as f32);
                // Ahead, or behind when its point is behind it.
                let way = if flat(target - here).dot(forward) > 0.1 {
                    heading
                } else {
                    -heading
                };
                let up = at.transform_vector3(Vec3::Y).normalize_or(Vec3::Y);
                let from = here + up * road_driver::PROBE_UP + way * road_driver::PROBE_OUT;
                let [w, h] = road_driver::PROBE_HALF;
                look.blocked = physics
                    .cast_box(
                        from + Vec3::Y * h,
                        Quat::from_rotation_y(way.x.atan2(way.z)),
                        Vec3::new(w, h, 0.05),
                        way,
                        road_driver::PROBE_LENGTH,
                        Some(id),
                    )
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
                    .and_then(|(p, _, v, class)| {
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
                    ..VehicleControls::default()
                }
            } else if want < road_driver::HOLD {
                VehicleControls {
                    brake: true,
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
        let end = if car.forward {
            r.points[r.points.len() - 1]
        } else {
            r.points[0]
        };
        let junction = self.ends.get(&r.entity).and_then(|ends| {
            ends.iter()
                .filter(|(_, port)| flat(*port - end).length() < PORT)
                .map(|&(j, _)| j)
                .next()
        });
        let mut ways: Vec<(usize, bool)> = Vec::new();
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
                    if !other.drivable() || self.flow.closed.contains(&road) {
                        continue;
                    }
                    let first = flat(other.points[0] - port).length();
                    let last = flat(other.points[other.points.len() - 1] - port).length();
                    ways.push((k, first <= last));
                }
            }
        }
        ways.sort_unstable();
        ways.dedup();
        ways
    }

    /// The junction at the end of its road ahead, by index.
    /// Whether the control of the junction ahead holds `entity` at the
    /// line ([`FlowControls::holds_at_line`]).
    fn held_at_line(&self, entity: u32, car: Car, roads: &[Road]) -> bool {
        let r = &roads[car.road];
        let Some(j) = self.junction_ahead(car, roads) else {
            return false;
        };
        let Some(c) = self.flow.holding(r.entity, j) else {
            return false;
        };
        let to = self
            .plans
            .get(&entity)
            .copied()
            .flatten()
            .map(|(k, _)| roads[k].entity);
        self.flow.holds_at_line(c, entity, r.entity, to)
    }

    fn junction_ahead(&self, car: Car, roads: &[Road]) -> Option<usize> {
        let r = &roads[car.road];
        let end = if car.forward {
            r.points[r.points.len() - 1]
        } else {
            r.points[0]
        };
        self.ends.get(&r.entity).and_then(|ends| {
            ends.iter()
                .filter(|(_, port)| flat(*port - end).length() < PORT)
                .map(|&(j, _)| j)
                .next()
        })
    }

    /// The way it takes at the end of its road (0x822FF590): when the
    /// controls on its road let it ([`FlowControls::may_turn`]) a 0.2
    /// chance turns it; that chooses the order of turns it tries
    /// ([`flow_control::turn_order`]; Inferred: its lane is always on its
    /// way's side, as the alpha's traffic keeps right); the first arm of
    /// the junction a turn of that code away ([`flow_control::turn_code`])
    /// whose road traffic drives is taken. `None`: back the way it came.
    fn plan(&mut self, car: Car, roads: &[Road]) -> Option<(usize, bool)> {
        let r = &roads[car.road];
        let j = self.junction_ahead(car, roads)?;
        let end = if car.forward {
            r.points[r.points.len() - 1]
        } else {
            r.points[0]
        };
        let arms = &self.arms[j];
        let entry = arms
            .arms
            .iter()
            .position(|&(road, port)| road == r.entity && flat(port - end).length() < PORT)
            .or_else(|| arms.arms.iter().position(|&(road, _)| road == r.entity))?;
        let may = self.flow.may_turn(r.entity, car.forward);
        let turn = may && self.roll() < flow_control::TURN_CHANCE;
        let arms = &self.arms[j];
        let mut passed_closed = Vec::new();
        let mut way = None;
        'codes: for code in flow_control::turn_order(turn, true) {
            for (k, &(road, port)) in arms.arms.iter().enumerate() {
                if k == entry
                    || flow_control::turn_code(arms.heading(entry), arms.heading(k)) != code
                {
                    continue;
                }
                if self.flow.closed.contains(&road) {
                    passed_closed.push(road);
                    continue;
                }
                let Some(&i) = self.by_entity.get(&road) else {
                    continue;
                };
                let other = &roads[i];
                if !other.drivable() || other.points.len() < 2 {
                    continue;
                }
                let first = flat(other.points[0] - port).length();
                let last = flat(other.points[other.points.len() - 1] - port).length();
                way = Some((i, first <= last));
                break 'codes;
            }
        }
        for r in passed_closed {
            *self.stats.turned_from_closed.entry(r).or_default() += 1;
        }
        way
    }

    /// Onto the way picked ([`RoadTraffic::plan`]), or back the way it
    /// came.
    fn take(&self, car: Car, way: Option<(usize, bool)>, roads: &[Road]) -> Car {
        let Some((road, forward)) = way else {
            let last = roads[car.road].points.len() - 1;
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
        };
        let last = roads[road].points.len() - 1;
        Car {
            road,
            forward,
            next: if forward {
                1.min(last)
            } else {
                last.saturating_sub(1)
            },
            lane: car.lane,
        }
    }

    #[cfg(test)]
    fn turn_off(&mut self, car: Car, roads: &[Road]) -> Car {
        let way = self.plan(car, roads);
        self.take(car, way, roads)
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
    let Some(&(from, to)) = strips.get(car.lane).or(strips.last()) else {
        return false;
    };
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

fn right_of(dir: Vec3) -> Vec3 {
    Vec3::new(-dir.z, 0.0, dir.x)
}

/// How far right of a road's middle its traffic in lane `lane` keeps
/// ([`Road::lane_offsets`]; the outermost where it has fewer).
fn keep_right(road: &Road, lane: usize) -> f32 {
    let lanes = road.lane_offsets();
    lanes
        .get(lane)
        .or(lanes.last())
        .copied()
        .unwrap_or(road.width / 4.0)
}

/// Where on road `road`, `s` metres along, a vehicle going `forward` in
/// lane `n` drives, and its way there.
fn lane(road: &Road, s: f32, forward: bool, n: usize) -> (Vec3, Vec3) {
    let (at, dir) = m2_engine::world::point_along(&road.points, s);
    let dir = if forward { dir } else { -dir };
    (at + right_of(dir) * keep_right(road, n), dir)
}

/// Point `i` of a road, moved to lane `n` of traffic going `forward`.
/// Whether a car at `here` has reached `target`, its way's point `car.next`
/// on `road`: within [`ARRIVE`], or gone past it along the way within
/// [`PASSED`] of it. Inferred: the 360's cursor is a fraction along the
/// road (0x822FF9E8, clamped to 0..1), so a car that runs wide of a point
/// still comes to it; the alpha's points needed it within 6 m, and a car
/// that ran wide drove on away from its way.
fn reached(road: &Road, car: Car, target: Vec3, here: Vec3) -> bool {
    let off = flat(here - target);
    if off.length() < ARRIVE {
        return true;
    }
    let p = &road.points;
    let last = p.len() - 1;
    // The way it goes at the point: along the piece arriving there.
    let from = if car.forward {
        car.next.checked_sub(1)
    } else {
        (car.next < last).then_some(car.next + 1)
    };
    let Some(from) = from else {
        return false;
    };
    let dir = flat(p[car.next] - p[from]).normalize_or_zero();
    off.length() < PASSED && off.dot(dir) > 0.0
}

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
    p[i] + right_of(dir) * keep_right(road, n)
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

    // A point is reached within 6 m, or once run past it (within 20 m)
    // along the piece arriving there; not when short of it or far off.
    #[test]
    fn a_car_that_runs_wide_of_a_point_still_comes_to_it() {
        let r = road(1, &[(0.0, 0.0), (0.0, 40.0), (40.0, 40.0)]);
        let fwd = Car {
            road: 0,
            forward: true,
            next: 1,
            lane: 0,
        };
        let p = Vec3::new(0.0, 0.0, 40.0);
        assert!(reached(&r, fwd, p, Vec3::new(1.0, 0.0, 36.0)));
        assert!(
            reached(&r, fwd, p, Vec3::new(-8.0, 0.0, 44.0)),
            "ran past it, wide"
        );
        assert!(
            !reached(&r, fwd, p, Vec3::new(-8.0, 0.0, 30.0)),
            "short of it"
        );
        assert!(!reached(&r, fwd, p, Vec3::new(0.0, 0.0, 70.0)), "far past");
        // Backwards along the road, the way arriving at point 1 is from 2.
        let back = Car {
            forward: false,
            ..fwd
        };
        assert!(reached(&r, back, p, Vec3::new(-7.0, 0.0, 42.0)));
        assert!(!reached(&r, back, p, Vec3::new(9.0, 0.0, 42.0)));
        // The first point has no way arriving at it going forward.
        let start = Car { next: 0, ..fwd };
        assert!(!reached(&r, start, Vec3::ZERO, Vec3::new(0.0, 0.0, -8.0)));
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
        use m2_math::glam::Mat4;
        let mut r0 = road(10, &[(0.0, 0.0), (0.0, 400.0)]);
        r0.ends = [0, 0];
        let roads = [r0];
        let mut t = RoadTraffic::default();
        t.index(&roads, &[], &[], &[]);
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
        // two lanes of 7.5, walkway 4 (shares of the 22).
        let mut r = road(1, &[(0.0, 0.0), (0.0, 100.0)]);
        r.width = 44.0;
        r.named_road = false;
        r.lanes = Some(RoadLanes {
            strips: [(2, 4.0), (0, 7.5), (0, 7.5), (1, 4.0)],
            direction: None,
        });
        let x = |n| lane(&r, 50.0, true, n).0.x;
        assert!((x(0) + 22.0 * 7.75 / 23.0).abs() < 1e-4, "{}", x(0));
        assert!((x(1) + 22.0 * 15.25 / 23.0).abs() < 1e-4, "{}", x(1));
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
        t.index(&roads, &junctions, &[], &[]);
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
        // Up road 11 from its start (straight on, code 1, when it doesn't
        // turn), or along road 12 from its end (the turn, code 2, a 0.2
        // chance).
        assert_eq!(seen, HashSet::from([(1, true, 1), (2, false, 0)]));
        let straight = (0..200)
            .filter(|_| t.turn_off(at_end, &roads).road == 1)
            .count();
        assert!(
            (140..=180).contains(&straight),
            "{straight} of 200 straight on"
        );
        // Road 11 destroyed: it only turns.
        t.flow.closed.insert(11);
        assert!((0..20).all(|_| t.turn_off(at_end, &roads).road == 2));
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

    #[test]
    fn a_bridge_going_closes_the_roads_its_ends_join() {
        use m2_engine::dynamic_road::{Built, Piece};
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
        let piece = |entity, ends, closed| Piece {
            entity,
            at: Vec3::ZERO,
            built: Built { ends, closed },
        };
        // A bridge joining road 11 and a neighbouring piece, and an on-off
        // ramp whose build closed road 12.
        let mut t = RoadTraffic::default();
        t.index(
            &roads,
            &junctions,
            &[],
            &[piece(500, [11, 501], vec![]), piece(502, [0, 0], vec![12])],
        );
        assert!(t.flow.closed.contains(&12));
        assert!(!t.flow.closed.contains(&11));
        let at_end = Car {
            road: 0,
            forward: true,
            next: 1,
            lane: 0,
        };
        // Neither the bridge nor road 12: straight on, or round.
        assert!((0..20).all(|_| t.turn_off(at_end, &roads).road != 2));
        // Something else dying closes nothing; the bridge closes itself,
        // road 11 and its neighbour, once.
        assert!(t.objects_gone([7]).is_empty());
        assert_eq!(t.objects_gone([500, 500]), vec![500, 11, 501]);
        assert!(t.objects_gone([500]).is_empty());
        assert!(t.flow.closed.contains(&11));
        let back = t.turn_off(at_end, &roads);
        assert_eq!((back.road, back.forward, back.next), (0, false, 0));
    }
}
