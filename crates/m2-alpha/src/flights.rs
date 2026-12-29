//! The mission scripts' deliveries by helicopter (`Ai.Deliver`): the first
//! contract's weapon crate, jeep and tank come slung under a helicopter
//! that flies in from where the scripts made it, lowers its load to a few
//! metres over the drop point, lets go and flies off, as the playthroughs
//! show (the jeep is dropped about 3 m and bounces on its wheels).
//!
//! The scripts only hear of the arrival
//! ([`Mission::arrived`](m2_game::mission::Mission::arrived)). Once its
//! helicopter's model has loaded, the flight is the 360's: its AI pilot
//! flies the task `HeliDeliver` ([`HeliPilot::deliver`]), and what it
//! carries hangs on the helicopter's own winch cable, its template's `Winch`
//! paid out ([`crate::winches`], `Game::hang_deliveries_on_cables`), let
//! go when the pilot lets go: a vehicle as its own body, a crate as a loose
//! body of its own (0x82195C30 hooks any object with a physics body), which
//! falls as one and stands once it comes to rest. Before the model loads,
//! the old invented flight and rigid hang below stand in.
//!
//! Inferred for crates: its hang point is the middle of its box's top (the
//! crate templates' own `ConnectPoint`s are not read; 0x82197C28 finds that
//! point for a box); down once near still for half a second; then fixed
//! where it lies, as the port's props are until knocked loose.

use std::collections::{HashMap, HashSet};

use m2_assets::vehicle::Rotor;
use m2_engine::heli_pilot::{HeliPilot, Landing, PickUp, PilotStick, Sight, Slung};
use m2_engine::tuning::PilotTuning;
use m2_engine::{
    CollisionShape, DebrisId, GpuModel, LoosePiece, Physics, StaticKey, VehicleId, VehicleSpec,
};
use m2_math::glam::{Mat4, Quat, Vec3};
use m2_render::DrawQueue;

use crate::combat::{Strike, Weapon};
use crate::scene::ParkedVehicle;

/// Cruising speed, m/s, and how quickly it speeds up and slows down,
/// m/s².
const CRUISE: f32 = 25.0;
const ACCEL: f32 = 4.0;
const BRAKE: f32 = 3.0;
/// Fastest it climbs or comes down, m/s.
const CLIMB: f32 = 6.0;
/// It comes down from its cruising height over this last stretch to the
/// drop point, metres.
const DESCENT: f32 = 150.0;
/// Its load's underside clears the ground ahead by at least this much on
/// the way (but over the last [`FINAL`] metres), metres.
const CLEARANCE: f32 = 12.0;
const FINAL: f32 = 40.0;
/// The ground is looked at this far ahead on its way (and where it will
/// be in two seconds), metres.
const LOOK_AHEAD: [f32; 4] = [0.0, 20.0, 40.0, 60.0];
/// The cable from the hook under it to the top of its load, and how far
/// above the ground the load is let go, metres.
const CABLE: f32 = 5.0;
const DROP: f32 = 3.0;
/// How low a flown delivery's load comes before it lets go when the order
/// gives no height, m (0x822DC468: 0.5).
const DROP_DEFAULT: f32 = 0.5;
/// Seconds it hovers over the drop point before letting go, and after.
const HOVER: f32 = 1.5;
const LINGER: f32 = 2.0;
/// One not hovering over its drop point after this many seconds on its
/// way is put there, so the scripts never wait on it for ever.
const INBOUND_LONGEST: f32 = 180.0;
/// Leaving, it climbs to this far over where it hovered (or its cruising
/// height, if higher), metres, and is gone this far from the player or
/// after this many seconds.
const LEAVE_RISE: f32 = 60.0;
const VANISH: f32 = 900.0;
const LEAVE_TIME: f32 = 60.0;
/// Turning to face where it goes, radians a second; it faces its way when
/// faster than this, m/s.
const TURN: f32 = 1.0;
const HEADING: f32 = 3.0;
/// It leans into its acceleration as a helicopter does (radians per m/s²,
/// and per m/s of speed against the air), at most this far, radians.
const LEAN: f32 = 0.06;
const LEAN_DRAG: f32 = 0.006;
const LEAN_MOST: f32 = 0.35;
/// A load whose model hasn't loaded is taken to be this tall, metres.
const LOAD_HEIGHT: f32 = 2.0;
/// The ground found under the drop point counts if within this far of
/// the scripts' height for it, metres.
const GROUND_SLACK: f32 = 15.0;
/// A falling crate looks for what it lands on from this far over where
/// it was the step before, metres: what is under it, not the helicopter
/// that let it go hovering over it (a look from high above met that
/// first, and the crate stood on it, 10 m up).
const FLOOR_REACH: f32 = 1.0;
/// Downward acceleration of a crate let go, m/s²: the world's. The
/// `Supply Drop (...)` crates are physics props in the data (`_PropPhysics`
/// 150 kg, no `PhysicsPropertyGravityScaler`; from samples), so on the 360
/// they fall as rigid bodies under the world's gravity, 9 m/s² (0x82164A58;
/// inferred from the data: the prop's body code is not traced). Here the
/// fall is kept straight down until it lands (invented: no tumble).
const GRAVITY: f32 = m2_engine::physics::WORLD_GRAVITY;
/// How near a blast breaks a delivered crate open, metres.
const CRATE_BLAST: f32 = 6.0;

/// A delivered load's health: its template's `Health` (from samples: the
/// `Supply Drop (...)` crates' 100, OilCon002's `Listening Post` 10).
/// Blows and rounds that take it to nothing break it open, as does a
/// blast within [`CRATE_BLAST`]. One whose template has no `Health` takes
/// no harm (inferred: with no health record there is nothing to wear down).
fn load_health(health: Option<f32>) -> f32 {
    health.unwrap_or(f32::INFINITY)
}
/// A crate with no `_PropPhysics` weight weighs this, kg (invented).
const CRATE_KG: f32 = 200.0;
/// A crate's body let go is down once under these speeds (m/s, rad/s)
/// for [`CRATE_SETTLE`] s (invented: the 360's object rests by its body's
/// own sleep).
const CRATE_STILL: (f32, f32) = (0.2, 0.3);
const CRATE_SETTLE: f32 = 0.5;
/// How far from a crate's body a blow or round that met a body counts as
/// on the crate, metres, when its model's box isn't known (invented: a
/// supply crate's diagonal is about this).
const CRATE_BODY_REACH: f32 = 1.5;
/// The most pickups in her reach at once (`PlayerSlot_GatherPickups`
/// 0x82440CB8: slot +0x45C, 16 entries).
pub const MOST_IN_REACH: usize = 16;

/// Whether a pickup `offset` from her (3D), of `Radius` `radius`, is in her
/// reach. From the 360 code (`PlayerSlot_GatherPickups` 0x82440CB8, the
/// test squared): on foot, under max(`Radius`, 1 m); in a vehicle whose
/// physics bounds' diagonal is `vehicle_diagonal`, measured from the
/// vehicle, under `Radius`^2 + 1/4 diagonal^2.
pub fn in_reach(offset: Vec3, radius: f32, vehicle_diagonal: Option<f32>) -> bool {
    let bound = match vehicle_diagonal {
        None => (radius * radius).max(1.0),
        Some(d) => radius * radius + 0.25 * d * d,
    };
    offset.length_squared() < bound
}
/// What a crate leaves lies this far apart across it when it leaves more
/// than one thing (the first contract's holds a grenade launcher and
/// rockets), metres: its template gives no places for them.
const LEFT_APART: f32 = 0.7;

/// A helicopter or crate model, once loaded: drawn with its rotors turning.
pub struct FlightModel {
    pub gpu: GpuModel,
    /// Each node's place in the model at rest.
    pub rest: Vec<Mat4>,
    pub rotors: Vec<Rotor>,
}

/// What hangs from a helicopter's winch.
#[derive(Clone, Debug, PartialEq)]
pub struct Load {
    /// The scripts' object.
    pub guid: u32,
    /// The model of one that isn't a vehicle (a supply crate); a vehicle
    /// is one of the scene's ([`ParkedVehicle::guid`]).
    pub model: Option<u32>,
    /// What a crate leaves when broken open.
    pub leaves: Vec<Leaves>,
    /// A crate's weight from its template's `_PropPhysics` (kilograms and
    /// gravity scale), if it has one.
    pub weight: Option<(f32, f32)>,
    /// Its template's `Health`, if it has one ([`load_health`]).
    pub health: Option<f32>,
}

/// A crate to hang on its helicopter's cable as a loose body
/// ([`Flights::uncabled_crates`]).
#[derive(Clone)]
pub struct UncabledCrate {
    pub guid: u32,
    pub piece: LoosePiece,
    /// Where it hangs now.
    pub place: Mat4,
    /// Where the hook takes it, in its own space.
    pub hook: Vec3,
}

/// A crate's body: its model's box, of its template's weight (else
/// [`CRATE_KG`], invented).
fn crate_piece(lo: Vec3, hi: Vec3, weight: Option<(f32, f32)>) -> LoosePiece {
    let kg = weight.map_or(CRATE_KG, |w| w.0);
    LoosePiece::block(
        None,
        (lo + hi) * 0.5,
        ((hi - lo) * 0.5).max(Vec3::splat(0.05)),
        kg,
    )
}

/// Where a crate hangs from: with no `ConnectPoint` of its own read, the
/// middle of its box's top, as 0x82197C28 finds it for a box (rays up and
/// down its middle, the face nearest the hook above it).
fn crate_hook(lo: Vec3, hi: Vec3) -> Vec3 {
    Vec3::new((lo.x + hi.x) * 0.5, hi.y, (lo.z + hi.z) * 0.5)
}

/// One thing a crate leaves when broken open (one of its template's
/// `SpawnOnDeath`s, a pickup), or a soldier when killed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Leaves {
    /// The pickup's template, and the model that names, if the archive
    /// has it.
    pub template: u32,
    pub model: Option<u32>,
    /// How near she comes to take it, metres (its template's `radius`).
    pub reach: f32,
    /// The weapon of hers it is, if it is one: taking it takes it up.
    pub weapon: Option<Weapon>,
    /// The gun template it is, if the templates name one with its model:
    /// that gun is what she takes up (`weapon` its place).
    pub gun: Option<u32>,
    /// The rounds a weapon comes with, and its place. What ammunition
    /// gives is worked out when she comes to it, from its template's
    /// `Pickup` records and the weapons she carries then
    /// ([`crate::mission::refill`]).
    pub gives: Option<(Weapon, u32)>,
    /// The health it gives.
    pub health: f32,
    /// The cash and fuel it gives, if money (`Cash (Small)`, `Fuel Pickup
    /// (Large)`): the scripts get them ([`m2_game::mission::Mission::
    /// give_resources`]).
    pub cash: u32,
    pub fuel: u32,
    /// The icon its marker shows over it, by name hash (its template's
    /// `TextureModel`, [`m2_engine::pickup::PickupInfo::icon`]), and
    /// whether that marker fades by the distance over the ground only
    /// ([`m2_engine::pickup::PickupInfo::marker_flat`]).
    pub icon: Option<u32>,
    pub icon_flat: bool,
}

impl Leaves {
    /// Money: cash or fuel, taken walking over it whatever she carries.
    pub fn is_money(&self) -> bool {
        self.cash > 0 || self.fuel > 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Inbound,
    Hovering,
    Leaving,
}

/// What hangs from the helicopters this frame: the cables (hook to load,
/// and the load's guid) and the vehicles (index in the scene's, model-to-world).
#[derive(Debug, Default)]
pub struct Hanging {
    pub cables: Vec<(Vec3, Vec3, u32)>,
    pub hung: Vec<(usize, Mat4)>,
    /// Every model drawn, and where: its hash, its bounds and its place
    /// (for the dark patch under it, [`m2_engine::World::blob_box`]).
    pub drawn: Vec<(u32, (Vec3, Vec3), Mat4)>,
}

/// Which seat a rider the scripts seated sits in: the driver's, or the
/// passengers' in the order they were seated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seated {
    Driver,
    Passenger(usize),
    /// The seat of this name (hashed).
    Seat(u32),
}

/// Where a rider of a vehicle placed by `place` (model to world) gets
/// out: the entrance their seat is left through
/// ([`m2_engine::seats::VehicleSeats::exit_of`], 0x8229C190; a passenger's
/// seat by [`m2_engine::seats::VehicleSeats::passenger_seat`]), at its
/// hardpoint, as the 360's `Rider_BeginExit` (0x822A1A28) sets a rider
/// out at their exit. With no such entrance in `spec`, beside the vehicle:
/// 3 m out, passengers on alternate sides a metre further back each pair
/// (invented: the 360's `Rider_PlaceAtExit` is not traced).
pub fn exit_point(spec: Option<&VehicleSpec>, place: Mat4, seated: Seated) -> Vec3 {
    let hardpoint = spec.and_then(|s| {
        let seats = s.seating.as_ref()?;
        let seat = match seated {
            Seated::Driver => seats.driver()?,
            Seated::Passenger(k) => seats.passenger_seat(k)?,
            Seated::Seat(name) => seats.seat(name)?,
        };
        s.entrance_at(seats.exit_of(seat)?.name)
    });
    let local = hardpoint.unwrap_or_else(|| {
        let k = match seated {
            Seated::Driver | Seated::Seat(_) => 0,
            Seated::Passenger(k) => k,
        };
        let side = if k % 2 == 0 { 3.0 } else { -3.0 };
        Vec3::new(side, 0.0, -((k / 2) as f32))
    });
    place.transform_point3(local)
}

/// Where the seat of `SeatLink` `Name` `name` is in the model: its
/// hardpoint.
pub fn seat_hardpoint(spec: &VehicleSpec, name: u32) -> Option<Mat4> {
    let seats = spec.seating.as_ref()?;
    let hardpoint = seats.seats[seats.seat(name)?].hardpoint?;
    let node = spec.node_names.iter().position(|&n| n == hardpoint)?;
    spec.rest.get(node).copied()
}

/// Which passenger one more rider is ([`Seated::Passenger`]) with `taken`
/// seated already and the seat named `hers` kept for her: the one of the
/// first free seat in link order, as the 360 seats them (inferred,
/// [`m2_engine::seats::VehicleSeats::passenger_seat`]). With none free, the
/// one that rule goes round to, shared, but not hers unless it is the only
/// one (invented). `None` with no passenger's seat.
pub fn next_passenger(spec: &VehicleSpec, taken: &[Seated], hers: Option<u32>) -> Option<usize> {
    let seats = spec.seating.as_ref()?;
    let index = |s: &Seated| match *s {
        Seated::Driver => seats.driver(),
        Seated::Passenger(k) => seats.passenger_seat(k),
        Seated::Seat(name) => seats.seat(name),
    };
    let taken: Vec<usize> = taken.iter().filter_map(index).collect();
    let hers = hers.and_then(|name| seats.seat(name));
    // The passengers' seats in order, once each.
    let first = seats.passenger_seat(0)?;
    let mut cabin = vec![first];
    cabin.extend(
        (1..)
            .map_while(|k| seats.passenger_seat(k))
            .take_while(|&i| i != first),
    );
    let not_hers = |k: &usize| Some(cabin[k % cabin.len()]) != hers;
    let riders = taken.iter().filter(|i| cabin.contains(i)).count();
    (0..cabin.len())
        .filter(not_hers)
        .find(|&k| !taken.contains(&cabin[k]))
        .or_else(|| (riders..riders + cabin.len()).find(not_hers))
        .or(Some(riders))
}

/// The seat (its `SeatLink` `Name`) of the [`next_passenger`], none kept.
pub fn next_passenger_seat(spec: &VehicleSpec, taken: &[Seated]) -> Option<u32> {
    let seats = spec.seating.as_ref()?;
    let seat = seats.passenger_seat(next_passenger(spec, taken, None)?)?;
    Some(seats.seats[seat].name)
}

/// Whether someone at `her` (world space) is in reach of an entrance
/// the seat named `seat` of a vehicle placed by `place` is got in through: an
/// entrance's `UseDistance` and [`m2_engine::seats::SEARCH_PAD`], as the
/// vehicles she gets into herself (0x82440F30).
pub fn at_seat_entrance(spec: &VehicleSpec, place: Mat4, seat: u32, her: Vec3) -> bool {
    let Some(seats) = spec.seating.as_ref() else {
        return false;
    };
    let Some(seat) = seats.seat(seat) else {
        return false;
    };
    seats.seats[seat]
        .rows
        .iter()
        .filter(|r| r.can_enter)
        .filter_map(|r| spec.entrances.iter().find(|(e, _)| e.name == r.link_name))
        .filter(|(e, _)| !e.params.hijack_only && e.params.use_distance > 0.0)
        .any(|(e, at)| {
            place.transform_point3(*at).distance(her)
                < e.params.use_distance + m2_engine::seats::SEARCH_PAD
        })
}

/// A delivery's helicopter: the scripts' object and its pilot, its model
/// and the sound bank its template names, if known.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Copter {
    pub guid: u32,
    pub pilot: u32,
    pub model: Option<u32>,
    pub bank: Option<u32>,
}

/// What a helicopter is sent to pick up (the scripts' `Pickup` goal).
#[derive(Debug)]
struct Taking {
    /// What will hang on its winch, not there yet.
    load: Load,
    /// Where it lies (its origin) and how it is turned.
    at: Vec3,
    turn: Quat,
    /// It is in the world, with health left.
    there: bool,
    /// The winch's magnet has it.
    held: bool,
}

/// Something a helicopter waits over for its winch's magnet to take
/// ([`Flights::reaching`]).
#[derive(Clone)]
pub struct Reaching {
    pub body: VehicleId,
    pub guid: u32,
    pub piece: LoosePiece,
    /// Where it lies, and where the hook takes it, in its own space.
    pub place: Mat4,
    pub hook: Vec3,
}

/// A helicopter on a delivery.
#[derive(Debug)]
struct Flight {
    copter: u32,
    pilot: u32,
    model: Option<u32>,
    bank: Option<u32>,
    /// Hanging from its winch; let go at the drop point.
    loads: Vec<Load>,
    /// The drop point: the ground there.
    to: Vec3,
    at: Vec3,
    yaw: f32,
    /// Horizontal, m/s.
    velocity: Vec3,
    climb: f32,
    /// Leaning into its acceleration: its up axis's tilt.
    lean: Vec3,
    /// Its cruising height.
    cruise: f32,
    /// Where it goes once it has let go (the scripts' `MoveTo`).
    home: Option<Vec3>,
    phase: Phase,
    /// Seconds in the phase.
    clock: f32,
    /// Its rotors' angle, radians ([`m2_engine::vehicle::rotor_angle`]).
    rotor: f32,
    /// Its rotor speed, of full: its body's when it flies one, else 1
    /// (inferred: a flight moved along its path is under way).
    rotor_speed: f32,
    released: bool,
    /// A landing (the scripts' `HeliLand`), not a delivery: it sets down
    /// on the drop point and stays there until sent home.
    lands: bool,
    /// Its body in the physics and its AI pilot, once its model has
    /// loaded as a helicopter ([`Flights::loaded`]): flown as the 360's
    /// pilot flies it ([`HeliPilot`]). Without them it is moved as
    /// before (invented).
    body: Option<VehicleId>,
    pilot_ai: Option<HeliPilot>,
    /// How its body is turned, when flown.
    turn: Option<Quat>,
    /// How low its load's underside comes over the drop point before it
    /// lets go, m (the order's value, 0.5 when none: 0x822DC468).
    drop: f32,
    /// The order is careless: the load is dropped on the move
    /// ([`HeliPilot::deliver`]).
    careless: bool,
    /// A landing's search for its spot ([`HeliPilot::land_near`]), and
    /// whether, sent home from it, it has taken off again.
    search: Option<m2_engine::heli_land::LandingSearch>,
    up: bool,
    /// Its goal keeps the rotor turning while it idles
    /// (`MaintainRotorSpeed`, [`Flights::keep_rotor`]).
    keep_rotor: bool,
    /// Sent to pick this up rather than to deliver
    /// ([`Flights::pick_up`]).
    taking: Option<Taking>,
}

/// A crate let go: falling, then lying where it landed, until broken
/// open.
#[derive(Debug)]
struct Crate {
    guid: u32,
    model: u32,
    at: Vec3,
    yaw: f32,
    /// How it is turned (tipped as its body came down, if it fell as one).
    turn: Quat,
    falling: Option<f32>,
    /// Its body while it falls, let go from its helicopter's cable (the
    /// 360's crate is a physics object of its own, 0x82195C30): the
    /// physics drop it and it lands where it comes to rest.
    body: Option<DebrisId>,
    /// How long its body has been near still, s.
    still: f32,
    /// It hung on the cable (its landing is logged for the game check).
    cabled: bool,
    hp: f32,
    /// Broken open: drawn wrecked (if its model has a wreck), no longer
    /// in the way.
    broken: bool,
    leaves: Vec<Leaves>,
}

/// One thing a crate broken open left, lying where the crate stood until
/// she takes it from within its reach; or a weapon she left for another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pickup {
    /// The crate it was in (the scripts' object); 0 for a weapon she
    /// left.
    pub from: u32,
    pub what: Leaves,
    /// Where it lies (on the ground) and which way it is turned.
    pub at: Vec3,
    pub yaw: f32,
}

impl Pickup {
    /// Which it is, to follow it by: the crate it was in and its
    /// template.
    pub fn key(&self) -> (u32, u32) {
        (self.from, self.what.template)
    }
}

/// A load let go, or a landing over: the pilot whose delivery it was and
/// where (for the scripts), and the vehicles put down in play there.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub pilot: u32,
    pub to: Vec3,
    pub dropped: Vec<u32>,
    /// False for a landing whose search found no spot, and for a delivery
    /// whose load came off its cable: nothing was delivered
    /// ([`Flights::slip`]).
    pub done: bool,
}

impl Release {
    /// Tells the scripts: what was done is an arrival, a landing with no
    /// spot a failed goal.
    ///
    /// From the 360 code: `TaskHeliLand_Think` (0x822AF3D8) ends as
    /// failed (4) once its search has failed (state 6, 0x822CDB60),
    /// without a second search, and a failed goal's callback gets 0
    /// (0x822CF1A0). From the scripts: on 0 a soldier delivery's callback
    /// (`MrxSoldierDelivery.AllOut`) puts up the denial message
    /// `abortnodrop` and sends the helicopter home with its soldiers
    /// aboard, giving nothing back; on anything else it has them get out.
    pub fn tell(&self, mission: &mut m2_game::mission::Mission) {
        if self.done {
            mission.arrived(self.pilot, self.to.to_array());
        } else {
            mission.goal_ended(self.pilot, false);
        }
    }
}

/// The deliveries in flight, and the crates they brought.
#[derive(Default)]
pub struct Flights {
    flights: Vec<Flight>,
    /// Each delivery helicopter's winch `Length` (its template's
    /// `Winch`), by its body: what its pilot reckons a slung load's
    /// underside by ([`m2_engine::heli_pilot::slung_below`]); with it the
    /// winch's bone in the helicopter's space. Set by the game each frame
    /// from its winches.
    pub winch_lengths: HashMap<VehicleId, (f32, Vec3)>,
    /// Where each flown helicopter's hook hangs, its cable out.
    pub hooks: HashMap<VehicleId, Vec3>,
    /// What pickups hooked, and the pickups ended
    /// ([`take_taken`](Self::take_taken), [`take_picked`](Self::take_picked)).
    taken: Vec<(u32, u32)>,
    picked: Vec<(u32, bool)>,
    /// The world's index, for which of its objects are trees: a landing
    /// (`HeliLand`) passes through them in its spot's upper clearance
    /// check ([`m2_engine::heli_land`]). Set by the mission each frame.
    pub index: Option<std::sync::Arc<m2_engine::world::WorldIndex>>,
    /// Pilots sent home (`MrxSupport.GoHome`) whose helicopter has flown
    /// out of sight, and where home is ([`Flights::take_home`]).
    home: Vec<(u32, Vec3)>,
    crates: Vec<Crate>,
    /// By hash: `None` while it loads (or if it failed to).
    models: HashMap<u32, Option<FlightModel>>,
    /// Wanted and not yet asked for.
    wanted: Vec<u32>,
    /// Crates broken open since [`take_broken`](Self::take_broken).
    broken: Vec<(u32, Vec3)>,
    /// What the crates broken open left, not yet taken.
    pickups: Vec<Pickup>,
    /// Pickups thrown loose ([`fling`](Self::fling)), by key: each one's
    /// body and its place as last stepped.
    tumbling: HashMap<(u32, u32), (DebrisId, Mat4)>,
    /// The boxes (model space) of the models loaded, by hash.
    boxes: HashMap<u32, (Vec3, Vec3)>,
    /// The helicopters' models that fly, by hash ([`Flight::body`]).
    specs: HashMap<u32, VehicleSpec>,
    /// Helicopters' bodies flown out of sight, to take out of the
    /// physics.
    gone_copters: Vec<VehicleId>,
    /// Bodies of pickups taken or gone, to take out of the physics.
    gone_bodies: Vec<DebrisId>,
    /// Vehicle loads hooked on their helicopter's own winch cable
    /// ([`crate::winches`]), by the load's guid: their body.
    cabled: HashMap<u32, VehicleId>,
    /// Where each cabled load is and how it is turned, as the physics last
    /// had it ([`set_cable_places`](Self::set_cable_places)).
    cable_at: HashMap<u32, (Vec3, Quat)>,
    /// Crates hooked on their helicopter's cable: their loose bodies, by
    /// the crate's guid.
    cabled_crates: HashMap<u32, DebrisId>,
    /// Hooked loads (guids) their winch let go of before their pilot did
    /// ([`mind_winches`](Self::mind_winches)): no cable is drawn to them.
    adrift: HashSet<u32>,
    /// Loads (guids) whose helicopter's delivery ended by that
    /// ([`tell_slipped`](Self::tell_slipped)).
    slipped: Vec<u32>,
    /// Helicopters whose winch is to let its cargo go: their pilot let go
    /// over the drop point ([`take_detaches`](Self::take_detaches)).
    detach: Vec<VehicleId>,
}

impl std::fmt::Debug for Flights {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Flights")
            .field("flights", &self.flights)
            .field("crates", &self.crates)
            .field("pickups", &self.pickups)
            .field("models", &self.models.len())
            .finish()
    }
}

impl Flights {
    /// The bytes in memory of the models read for deliveries and air
    /// strikes ([`want`](Self::want)), with what the helicopters fly by,
    /// for the memory log ([`crate::mem_log`]).
    pub fn memory(&self, seen: &mut m2_engine::memory::Seen) -> m2_engine::memory::Held {
        use m2_engine::memory::{Held, vec};
        let mut held = Held::new("deliveries and air strikes", 0, 0);
        for m in self.models.values().flatten() {
            held.count += 1;
            held.bytes += m.gpu.memory(seen) + vec(&m.rest) + vec(&m.rotors);
            let nodes = m.rotors.iter().map(|r| vec(&r.nodes) + vec(&r.blur));
            held.bytes += nodes.sum::<u64>();
        }
        held.bytes += self.specs.values().map(|s| s.memory(seen)).sum::<u64>();
        held
    }

    /// The flights' models on the GPU.
    pub fn gpu_models(&self) -> impl Iterator<Item = &GpuModel> {
        self.models.values().flatten().map(|m| &m.gpu)
    }

    /// Starts helicopter `copter` from `from` to the drop point `to` (on
    /// the ground) with `loads` on its winch.
    pub fn start(&mut self, copter: Copter, loads: Vec<Load>, from: Vec3, to: Vec3) {
        let Copter {
            guid: copter,
            pilot,
            model,
            bank,
        } = copter;
        for m in model.into_iter().chain(
            loads
                .iter()
                .flat_map(|l| std::iter::once(l.model).chain(l.leaves.iter().map(|w| w.model)))
                .flatten(),
        ) {
            if let std::collections::hash_map::Entry::Vacant(e) = self.models.entry(m) {
                e.insert(None);
                self.wanted.push(m);
            }
        }
        let flat = (to - from).with_y(0.0);
        self.flights.retain(|f| f.copter != copter);
        self.flights.push(Flight {
            copter,
            pilot,
            model,
            bank,
            loads,
            to,
            at: from,
            yaw: flat.x.atan2(flat.z),
            velocity: Vec3::ZERO,
            climb: 0.0,
            lean: Vec3::ZERO,
            cruise: from.y,
            home: None,
            phase: Phase::Inbound,
            clock: 0.0,
            rotor: 0.0,
            rotor_speed: 1.0,
            released: false,
            lands: false,
            body: None,
            pilot_ai: None,
            turn: None,
            drop: DROP_DEFAULT,
            careless: false,
            search: None,
            up: false,
            keep_rotor: false,
            taking: None,
        });
    }

    /// Sends the helicopter `copter` from `from` to pick up `load`, lying
    /// at `at` turned `turn`: the 360's pickup ([`HeliPilot::pick_up`]).
    /// One already sent for something else goes for this from where it
    /// is (the scripts pick the next munition when one is gone).
    pub fn pick_up(&mut self, copter: Copter, load: Load, from: Vec3, at: Vec3, turn: Quat) {
        let under_way = self.flights.iter().any(|f| {
            f.copter == copter.guid
                && f.phase == Phase::Inbound
                && f.taking.as_ref().is_some_and(|t| !t.held)
        });
        if under_way {
            if let Some(m) = load.model
                && let std::collections::hash_map::Entry::Vacant(e) = self.models.entry(m)
            {
                e.insert(None);
                self.wanted.push(m);
            }
        } else {
            self.start(copter, vec![load.clone()], from, at);
        }
        for f in self.flights.iter_mut().filter(|f| f.copter == copter.guid) {
            f.loads.clear();
            f.to = at;
            f.clock = 0.0;
            f.taking = Some(Taking {
                load: load.clone(),
                at,
                turn,
                there: true,
                held: false,
            });
        }
    }

    /// What the helicopters are on their way to pick up.
    pub fn sought(&self) -> Vec<u32> {
        (self.flights.iter())
            .filter(|f| f.phase == Phase::Inbound)
            .filter_map(|f| f.taking.as_ref())
            .filter(|t| !t.held)
            .map(|t| t.load.guid)
            .collect()
    }

    /// Where `guid`, on its way to be picked up, lies now; `None` once it
    /// is gone or dead.
    pub fn lies(&mut self, guid: u32, place: Option<(Vec3, Quat)>) {
        for t in (self.flights.iter_mut())
            .filter_map(|f| f.taking.as_mut())
            .filter(|t| t.load.guid == guid && !t.held)
        {
            t.there = place.is_some();
            if let Some((at, turn)) = place {
                (t.at, t.turn) = (at, turn);
            }
        }
    }

    /// What a pilot flying a pickup waits for its magnet to take, with its
    /// model loaded.
    pub fn reaching(&self) -> Vec<Reaching> {
        (self.flights.iter())
            .filter(|f| f.phase == Phase::Inbound)
            .filter_map(|f| {
                let t = f.taking.as_ref().filter(|t| t.there && !t.held)?;
                let (lo, hi) = self.models.get(&t.load.model?)?.as_ref()?.gpu.bounds;
                Some(Reaching {
                    body: f.body?,
                    guid: t.load.guid,
                    piece: crate_piece(lo, hi, t.load.weight),
                    place: Mat4::from_rotation_translation(t.turn, t.at),
                    hook: crate_hook(lo, hi),
                })
            })
            .collect()
    }

    /// The magnet of the helicopter `body` took `guid`, now the loose body
    /// `id` on its cable.
    pub fn took(&mut self, body: VehicleId, guid: u32, id: DebrisId) {
        let Some(f) = self.flights.iter_mut().find(|f| f.body == Some(body)) else {
            return;
        };
        let Some(t) = f.taking.as_mut().filter(|t| t.load.guid == guid) else {
            return;
        };
        t.held = true;
        f.loads = vec![t.load.clone()];
        self.cabled_crates.insert(guid, id);
        self.taken.push((guid, f.copter));
    }

    /// What has been hooked by a pickup since the last call: each one's
    /// guid and its helicopter's.
    pub fn take_taken(&mut self) -> Vec<(u32, u32)> {
        std::mem::take(&mut self.taken)
    }

    /// Tells the scripts which loads came off their helicopter's cable
    /// before its pilot let go: they hang on it no longer.
    ///
    /// From the 360 code: every release (0x82195FF8) posts the winch's
    /// detach message, the stretched cable's (0x82198308) as the pilot's.
    /// From the scripts: `MrxCopterDrop` and `MrxSupportDelivery` send the
    /// helicopter home on it (`Event.ObjectWinched`, "Detach").
    pub fn tell_slipped(&mut self, mission: &mut m2_game::mission::Mission) {
        for g in self.slipped.drain(..) {
            mission.set_winched(g, None);
        }
    }

    /// Ends the deliveries and pickups whose load came off its cable
    /// ([`mind_winches`](Self::mind_winches)): the load falls as the body it
    /// is, and its pilot has nothing slung.
    ///
    /// From the 360 code: `TaskHeliDeliver_Think` (0x822AFA18) looks first
    /// whether its winch holds anything (its mind's +0xD0 flag 0x40, set by
    /// 0x822BCDC8 from the winch's cargo +0x170) and with nothing flies on
    /// ahead (0x822AF900), wherever its point is. The port's pilot flew on
    /// to its point and "let go" of a tank 518 m away (VzaCon001, night of
    /// 2026-12-29). A pickup is over: `TaskHeliPickup_Think` (0x822AFF88)
    /// ends with 3, reported as done, once it has held its load (flag 8) and
    /// its winch holds nothing.
    ///
    /// Its [`Release::done`]: false for a delivery, true for that pickup. The
    /// 360's deliver task answers 2, still running, for as long as its cable
    /// is empty (0x822AF900), never 3, done, or 4, failed. So a lost delivery
    /// is told as neither ([`Release::tell`] would say failed): the scripts
    /// hear only that it came off ([`tell_slipped`](Self::tell_slipped)).
    fn slip(&mut self, physics: &mut Physics, vehicles: &mut [ParkedVehicle]) {
        let mut lost = Vec::new();
        for f in self.flights.iter_mut().filter(|f| !f.released) {
            if !(f.loads.iter()).any(|l| self.adrift.contains(&l.guid)) {
                continue;
            }
            if f.taking.is_none() {
                eprintln!(
                    "delivery: {} lost its load off its cable, itself {:.1} m across from its point",
                    f.pilot,
                    (f.to - f.at).with_y(0.0).length()
                );
            } else {
                eprintln!(
                    "pickup: {} lost its load off its cable at {:.1}",
                    f.pilot, f.at
                );
            }
            // A pickup still at its task, not done or failed already.
            let done = f.taking.is_some() && f.phase == Phase::Inbound;
            f.released = true;
            f.phase = Phase::Leaving;
            f.clock = 0.0;
            self.slipped.extend(f.loads.iter().map(|l| l.guid));
            lost.push(Release {
                pilot: f.pilot,
                to: f.to,
                dropped: Vec::new(),
                done,
            });
        }
        // Only what was done is told as a goal's end.
        (self.picked).extend(lost.iter().filter(|r| r.done).map(|r| (r.pilot, true)));
        // Its winch let go already.
        let detaches = self.detach.len();
        self.let_go(&mut lost, physics, vehicles);
        self.detach.truncate(detaches);
    }

    /// The pilots whose pickup has ended since the last call, and whether
    /// it was done or failed.
    pub fn take_picked(&mut self) -> Vec<(u32, bool)> {
        std::mem::take(&mut self.picked)
    }

    /// How low pilot `pilot`'s load comes before it lets go, m (the
    /// scripts' `Ai.Deliver`'s fifth value).
    pub fn drop_height(&mut self, pilot: u32, height: f32) {
        for f in self.flights.iter_mut().filter(|f| f.pilot == pilot) {
            f.drop = if height > 0.0 { height } else { DROP_DEFAULT };
        }
    }

    /// Pilot `pilot`'s order is careless ([`HeliPilot::deliver`]).
    pub fn careless(&mut self, pilot: u32) {
        for f in self.flights.iter_mut().filter(|f| f.pilot == pilot) {
            f.careless = true;
        }
    }

    /// Models to load ([`loaded`](Self::loaded) takes them).
    pub fn take_wanted(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.wanted)
    }

    /// Asks for model `hash` (an air strike's aircraft or bomb), unless
    /// it is loaded or asked for.
    pub fn want(&mut self, hash: u32) {
        if !self.models.contains_key(&hash) && !self.wanted.contains(&hash) {
            self.models.insert(hash, None);
            self.wanted.push(hash);
        }
    }

    /// Draws model `hash` at `place`, once it has loaded.
    pub fn draw_model(&self, queue: &mut DrawQueue, hash: u32, place: Mat4) {
        if let Some(m) = self.models.get(&hash).and_then(Option::as_ref) {
            m.gpu.draw(queue, place);
        }
    }

    /// A model asked for has loaded.
    pub fn loaded(&mut self, hash: u32, model: FlightModel, spec: Option<VehicleSpec>) {
        if let Some(spec) = spec {
            self.specs.insert(hash, spec);
        }
        self.boxes.insert(hash, model.gpu.bounds);
        self.models.insert(hash, Some(model));
    }

    /// Gives model hash the box ounds (model space) without loading
    /// it, for tests.
    #[cfg(test)]
    fn set_box(&mut self, hash: u32, bounds: (Vec3, Vec3)) {
        self.boxes.insert(hash, bounds);
    }

    /// The box (model space) of what lies under p's model, once loaded.
    fn box_of(&self, p: &Pickup) -> Option<(Vec3, Vec3)> {
        self.boxes.get(&p.what.model?).copied()
    }

    /// The pilots sent home whose helicopters are now out of sight: there,
    /// as far as the scripts know (their `MoveTo` home is done, and the
    /// support's recruit free for the next call: a soldier delivery's
    /// pilot, `MrxSupportManager.IsRecruitAvailable`). Inferred: the
    /// game flies them all the way.
    pub fn take_home(&mut self) -> Vec<(u32, Vec3)> {
        std::mem::take(&mut self.home)
    }

    /// The helicopter pilot `pilot` flies lands rather than delivers: it
    /// sets down on its drop point and waits there until sent home
    /// (Ewan's Lucky Lady on OilCon002's pad, for her to board).
    pub fn land(&mut self, pilot: u32) {
        for f in self.flights.iter_mut().filter(|f| f.pilot == pilot) {
            f.lands = true;
        }
    }

    /// Whether the helicopter of the flight whose pilot or helicopter is
    /// `guid` keeps its rotor turning as it idles (the scripts'
    /// `MaintainRotorSpeed`, on its pilot's goal or a deploy from it).
    pub fn keep_rotor(&mut self, guid: u32, keep: bool) {
        for f in self
            .flights
            .iter_mut()
            .filter(|f| f.pilot == guid || f.copter == guid)
        {
            f.keep_rotor = keep;
        }
    }

    /// The pilot of a delivery that has let go is sent `to` (home).
    pub fn send_home(&mut self, pilot: u32, to: Vec3) {
        for f in self.flights.iter_mut().filter(|f| f.pilot == pilot) {
            f.home = Some(to);
        }
    }

    /// The scripts no longer have `guid`: a crate of theirs goes, and what
    /// stood in the way with it (a helicopter flies off out of sight
    /// first).
    pub fn removed(&mut self, guid: u32, physics: Option<&mut Physics>) {
        if self.crates.iter().any(|c| c.guid == guid)
            && let Some(physics) = physics
        {
            physics.remove_static(StaticKey::Entity(guid));
        }
        self.crates.retain(|c| c.guid != guid);
    }

    /// Blows and rounds (`struck`) and blasts reach the crates down, and
    /// those that are bodies of their own still (let go off a cable, not
    /// yet settled: one floating in the shallows never does): one taken
    /// to no health or caught in a blast breaks open and no longer stands
    /// in the way. Returns those broken now (guid, where).
    ///
    /// From the 360 code: the bash's blow lands on what its box finds
    /// (0x8222A828) and deals the target's `MeleeBash` cell to its health
    /// (0x8222B2E8 -> 0x823987D0), whatever the object is doing; nothing
    /// there waits for it to come to rest. A blow or round that meets a
    /// crate's body has no world key, so it counts by where it struck:
    /// within the crate's box round where the body is.
    pub fn strike(
        &mut self,
        physics: &mut Physics,
        struck: &[Strike],
        blasts: &[Vec3],
    ) -> Vec<(u32, Vec3)> {
        let mut now = Vec::new();
        let models = &self.models;
        for c in self
            .crates
            .iter_mut()
            .filter(|c| (c.falling.is_none() || c.body.is_some()) && !c.broken)
        {
            let key = StaticKey::Entity(c.guid);
            let reach =
                models
                    .get(&c.model)
                    .and_then(Option::as_ref)
                    .map_or(CRATE_BODY_REACH, |m| {
                        // The body's place is its model's origin, which may be
                        // at a corner: the whole diagonal reaches every face.
                        let (lo, hi) = m.gpu.bounds;
                        (hi - lo).length()
                    });
            let on_body =
                |s: &Strike| c.body.is_some() && s.key.is_none() && s.at.distance(c.at) <= reach;
            c.hp -= struck
                .iter()
                .filter(|s| s.key == Some(key) || on_body(s))
                .map(|s| s.damage)
                .sum::<f32>();
            if c.hp.is_finite() && blasts.iter().any(|b| b.distance(c.at) < CRATE_BLAST) {
                c.hp = 0.0;
            }
            if c.hp <= 0.0 {
                c.broken = true;
                physics.remove_static(key);
                if let Some(id) = c.body.take() {
                    physics.remove_debris(id);
                    c.falling = None;
                }
                now.push((c.guid, c.at));
                self.broken.push((c.guid, c.at));
                // Side by side across it, the first on her left as she
                // faces its front.
                let across = Quat::from_rotation_y(c.yaw) * Vec3::X;
                let middle = (c.leaves.len() as f32 - 1.0) * 0.5;
                for (i, &what) in c.leaves.iter().enumerate() {
                    self.pickups.push(Pickup {
                        from: c.guid,
                        what,
                        at: c.at + across * ((i as f32 - middle) * LEFT_APART),
                        yaw: c.yaw,
                    });
                }
            }
        }
        now
    }

    /// The crates broken open since the last call: each one's guid and
    /// where it stood.
    pub fn take_broken(&mut self) -> Vec<(u32, Vec3)> {
        std::mem::take(&mut self.broken)
    }

    /// What lies to be taken.
    pub fn pickups(&self) -> &[Pickup] {
        &self.pickups
    }

    /// The pickups lying within `reach` of `near` whose template shows a
    /// marker, each with the point its marker hangs from: the top of its
    /// box as it lies, over its middle (from the 360 code, 82378890: the
    /// model's bounding centre in the world, raised by the bound's next
    /// word, read as its half-height, inferred). Within `reach` of the
    /// player (the 360 code's 100 m, by whole distance) before the HUD
    /// measures its own fade from the camera.
    pub fn marker_points(&self, near: Vec3, reach: f32) -> Vec<(Vec3, &Pickup)> {
        self.pickups
            .iter()
            .filter(|p| p.what.icon.is_some() && p.at.distance_squared(near) < reach * reach)
            .map(|p| {
                let top = p
                    .what
                    .model
                    .and_then(|m| self.models.get(&m)?.as_ref())
                    .map_or(p.at + Vec3::Y * MARKER_RAISE, |m| {
                        // Thrown, where its body is.
                        let place = match self.tumbling.get(&p.key()) {
                            Some(&(_, place)) => place,
                            None => lying(m.gpu.bounds, p.yaw, p.at),
                        };
                        let (lo, hi) = world_box(place, m.gpu.bounds);
                        Vec3::new((lo.x + hi.x) * 0.5, hi.y, (lo.z + hi.z) * 0.5)
                    });
                (top, p)
            })
            .collect()
    }

    /// Whether model `hash` (asked for) has loaded.
    pub fn has_model(&self, hash: u32) -> bool {
        self.models.get(&hash).is_some_and(Option::is_some)
    }

    /// The first of what lies in her reach on foot, she at `at`
    /// ([`in_reach`]), in the order the pickups were placed.
    #[cfg(test)]
    pub fn within(&self, at: Vec3) -> Option<&Pickup> {
        self.within_by(at, None, |_| 0)
    }

    /// Of what lies in her reach ([`in_reach`]; `vehicle_diagonal` in a
    /// vehicle, `at` its place), the first by `rank` (lowest first), then
    /// the first in the store's order: the 360 lists at most
    /// [`MOST_IN_REACH`] in its pickup store's order and offers the first
    /// weapon of them, not the nearest (0x82440CB8, 0x8228F450; the
    /// store's order is taken to be the order they were placed in:
    /// inferred). In play `rank` puts what she walks over first, then a gun,
    /// then (the port's own) what she would leave lying. A soldier's
    /// grenade, ammunition and gun fall together, and the grenade she has
    /// no room for hid the gun from her (playtest 5: the machine pistol
    /// could not be taken up at all).
    ///
    /// Only those within reach are ranked: ranking each of the island's
    /// placed pickups (800 once the first contract is up) every tick took
    /// most of a second, and play ran at 1 fps (playtest 7).
    pub fn within_by(
        &self,
        at: Vec3,
        vehicle_diagonal: Option<f32>,
        rank: impl Fn(&Pickup) -> u8,
    ) -> Option<&Pickup> {
        // `min_by_key` keeps the first of equal ranks: the store's order.
        self.pickups
            .iter()
            .filter(|p| in_reach(p.at - at, p.what.reach, vehicle_diagonal))
            .take(MOST_IN_REACH)
            .min_by_key(|p| rank(p))
    }

    /// Takes the nearest of what lies with `at` within its reach
    /// ([`within`](Self::within)).
    #[cfg(test)]
    pub fn take_within(&mut self, at: Vec3) -> Option<Pickup> {
        let key = self.within(at)?.key();
        self.take(key)
    }

    /// Takes what lies under `key` ([`Pickup::key`]).
    pub fn take(&mut self, key: (u32, u32)) -> Option<Pickup> {
        let i = self.pickups.iter().position(|p| p.key() == key)?;
        self.still(key);
        Some(self.pickups.remove(i))
    }

    /// Takes away what lies under `key` ([`Pickup::key`]) untaken: a
    /// placed pickup whose layer went out.
    pub fn forget(&mut self, key: (u32, u32)) {
        self.still(key);
        self.pickups.retain(|p| p.key() != key);
    }

    /// Ends the tumbling of what lies under `key`, if it was thrown: its
    /// body goes at the next step.
    fn still(&mut self, key: (u32, u32)) {
        if let Some((id, _)) = self.tumbling.remove(&key) {
            self.gone_bodies.push(id);
        }
    }

    /// Throws what lies under `key` loose at `velocity` (m/s), turning at
    /// `spin` (radians a second about each axis): a box round its model
    /// weighing `kg`, pulled by `gravity` times the world's gravity, from
    /// where it lies (one already thrown, from where it is). It lies to be
    /// taken where it comes to rest. False if its model isn't loaded.
    ///
    /// The weapons and grenades lying to be taken are physics props in
    /// the data (`_PropPhysics` 50 kg, `PhysicsPropertyGravityScaler`
    /// 1.5; from samples), as the 360's pickups are physics objects
    /// (82289F40 sends what a death leaves off with a velocity; from the
    /// 360 code).
    pub fn fling(
        &mut self,
        physics: &mut Physics,
        key: (u32, u32),
        thrown: (Vec3, Vec3),
        (kg, gravity): (f32, f32),
    ) -> bool {
        let Some(p) = self.pickups.iter().find(|p| p.key() == key) else {
            return false;
        };
        let Some(bounds) = self.box_of(p) else {
            return false;
        };
        let place = match self.tumbling.remove(&key) {
            Some((id, place)) => {
                physics.remove_debris(id);
                place
            }
            None => lying(bounds, p.yaw, p.at),
        };
        let half = ((bounds.1 - bounds.0) * 0.5).max(Vec3::splat(THINNEST));
        let piece = LoosePiece::block(None, (bounds.0 + bounds.1) * 0.5, half, kg);
        let id = physics.add_falling_debris(&piece, place, thrown, gravity);
        self.tumbling.insert(key, (id, place));
        true
    }

    /// Throws what lies within `reach` of each of `blasts` and weighs
    /// something (`weigh`: its template's mass, kg, and gravity scale; a
    /// physics prop), at the velocity and spin `thrown` gives (blast,
    /// where it lies, distance). Returns how many it threw.
    pub fn blow(
        &mut self,
        physics: &mut Physics,
        blasts: &[Vec3],
        reach: f32,
        weigh: impl Fn(u32) -> Option<(f32, f32)>,
        thrown: impl Fn(Vec3, Vec3, f32) -> (Vec3, Vec3),
    ) -> usize {
        let mut threw = 0;
        for &blast in blasts {
            let hit: Vec<_> = self
                .pickups
                .iter()
                .filter_map(|p| {
                    let d = p.at.distance(blast);
                    let w = weigh(p.what.template).filter(|_| d < reach)?;
                    Some((p.key(), p.at, d, w))
                })
                .collect();
            for (key, at, d, w) in hit {
                threw += usize::from(self.fling(physics, key, thrown(blast, at, d), w));
            }
        }
        threw
    }

    /// Throws what a moving vehicle runs into (its box, `place` and
    /// `bounds`, meets what lies there, give or take [`RUN_PAD`]), at the
    /// velocity and spin `flung` gives (its velocity, its mass, the
    /// pickup's), when it goes at [`RUN_SPEED`] or more. What weighs
    /// nothing (`weigh`), or is in flight already, stays. Returns how many
    /// it threw.
    pub fn run_over(
        &mut self,
        physics: &mut Physics,
        (place, bounds, velocity, mass): (Mat4, (Vec3, Vec3), Vec3, f32),
        weigh: impl Fn(u32) -> Option<(f32, f32)>,
        flung: impl Fn(Vec3, f32, f32) -> (Vec3, Vec3),
    ) -> usize {
        if velocity.length() < RUN_SPEED {
            return 0;
        }
        let into = place.inverse();
        let (lo, hi) = (
            bounds.0 - Vec3::splat(RUN_PAD),
            bounds.1 + Vec3::splat(RUN_PAD),
        );
        let hit: Vec<_> = self
            .pickups
            .iter()
            .filter_map(|p| {
                let w = weigh(p.what.template)?;
                let l = into.transform_point3(p.at + Vec3::Y * RUN_PAD);
                (l.cmpge(lo).all() && l.cmple(hi).all() && !self.in_flight(physics, p.key()))
                    .then_some((p.key(), w))
            })
            .collect();
        let mut threw = 0;
        for (key, w) in hit {
            threw += usize::from(self.fling(physics, key, flung(velocity, mass, w.0), w));
        }
        threw
    }

    /// Whether what lies under `key` is in flight: thrown and still
    /// moving faster than [`AT_REST`].
    pub fn in_flight(&self, physics: &Physics, key: (u32, u32)) -> bool {
        self.tumbling
            .get(&key)
            .and_then(|(id, _)| physics.debris_velocity(*id))
            .is_some_and(|(v, _)| v.length() > AT_REST)
    }

    /// Moves what was thrown with its body: where it lies (its box's
    /// lowest point, under its middle) and its heading follow it.
    fn tumble(&mut self, physics: &mut Physics) {
        for id in self.gone_bodies.drain(..) {
            physics.remove_debris(id);
        }
        for (key, (id, place)) in &mut self.tumbling {
            let Some(now) = physics.debris_place(*id) else {
                continue;
            };
            *place = now;
            let Some(p) = self.pickups.iter_mut().find(|p| p.key() == *key) else {
                continue;
            };
            let Some(&bounds) = p.what.model.and_then(|m| self.boxes.get(&m)) else {
                continue;
            };
            let (lo, hi) = world_box(now, bounds);
            p.at = Vec3::new((lo.x + hi.x) * 0.5, lo.y, (lo.z + hi.z) * 0.5);
            let ahead = now.transform_vector3(Vec3::Z);
            p.yaw = ahead.x.atan2(ahead.z);
        }
    }

    /// Lays `p` down to be taken (a weapon she left for another), its
    /// model loaded if it isn't.
    pub fn leave(&mut self, p: Pickup) {
        if let Some(m) = p.what.model
            && let std::collections::hash_map::Entry::Vacant(e) = self.models.entry(m)
        {
            e.insert(None);
            self.wanted.push(m);
        }
        self.still(p.key());
        self.pickups.retain(|q| q.key() != p.key());
        self.pickups.push(p);
    }

    /// Where crate `guid` stands, down and whole: its box's middle and
    /// how far its sides are from it across the ground (the larger),
    /// metres.
    pub fn crate_standing(&self, guid: u32) -> Option<(Vec3, f32)> {
        let c = self
            .crates
            .iter()
            .find(|c| c.guid == guid && c.falling.is_none() && !c.broken)?;
        let (lo, hi) = self
            .models
            .get(&c.model)
            .and_then(Option::as_ref)
            .map_or((Vec3::new(-0.5, 0.0, -0.5), Vec3::splat(0.5)), |m| {
                m.gpu.bounds
            });
        let half = (hi - lo) * 0.5;
        Some((c.at + c.turn * ((lo + hi) * 0.5), half.x.max(half.z)))
    }

    /// Whether crate `guid` leaves anything when broken open (its
    /// template's `SpawnOnDeath` pickups: a supply drop's).
    pub fn crate_leaves_any(&self, guid: u32) -> bool {
        self.crates
            .iter()
            .any(|c| c.guid == guid && !c.leaves.is_empty())
    }

    /// The crates down and whole: each one's guid.
    pub fn crates_standing(&self) -> impl Iterator<Item = u32> + '_ {
        self.crates
            .iter()
            .filter(|c| c.falling.is_none() && !c.broken)
            .map(|c| c.guid)
    }

    /// Where a rider the scripts seated in helicopter `copter` gets out,
    /// in the world ([`exit_point`]). `None`: no such helicopter in flight.
    pub fn passenger_exit(&self, copter: u32, seated: Seated) -> Option<Vec3> {
        let f = self.flights.iter().find(|f| f.copter == copter)?;
        let spec = f.model.and_then(|m| self.specs.get(&m));
        Some(exit_point(spec, self.body(f), seated))
    }

    /// What the delivery's helicopter `copter` is and where it is, once
    /// its model is in.
    pub fn copter(&self, copter: u32) -> Option<(&VehicleSpec, Mat4)> {
        let f = self.flights.iter().find(|f| f.copter == copter)?;
        Some((self.specs.get(&f.model?)?, self.body(f)))
    }

    /// Every helicopter on a delivery, its model in or not.
    pub fn copters(&self) -> impl Iterator<Item = u32> + '_ {
        self.flights.iter().map(|f| f.copter)
    }

    /// Whether `pilot` is flying a delivery.
    pub fn flying(&self, pilot: u32) -> bool {
        self.flights.iter().any(|f| f.pilot == pilot)
    }

    /// The vehicles the deliveries in flight are bringing (loads that
    /// leave nothing behind, unlike a supply crate), not yet let go: each
    /// one's guid and where it is to be put down.
    pub fn bringing(&self) -> Vec<(u32, Vec3)> {
        self.flights
            .iter()
            .filter(|f| !f.released)
            .flat_map(|f| {
                f.loads
                    .iter()
                    .filter(|l| l.leaves.is_empty())
                    .map(move |l| (l.guid, f.to))
            })
            .collect()
    }

    /// Whether `guid` hangs from a helicopter, not yet let go.
    pub fn carrying(&self, guid: u32) -> bool {
        self.flights
            .iter()
            .any(|f| !f.released && f.loads.iter().any(|l| l.guid == guid))
    }

    /// The helicopters hovering over their drop points: each one's guid,
    /// where it is and the drop point.
    pub fn hovering(&self) -> Vec<(u32, Vec3, Vec3)> {
        self.flights
            .iter()
            .filter(|f| f.phase == Phase::Hovering)
            .map(|f| (f.copter, f.at, f.to))
            .collect()
    }

    /// What hangs from helicopter `copter`: each load, where it hangs
    /// (its origin) and, for a vehicle, which of the scene's it is (none
    /// while its model loads, when only its cable is drawn).
    pub fn hung_from(
        &self,
        copter: u32,
        vehicles: &[ParkedVehicle],
    ) -> Vec<(&Load, Vec3, Option<usize>)> {
        self.flights
            .iter()
            .filter(|f| f.copter == copter && !f.released)
            .flat_map(|f| {
                f.loads.iter().map(move |l| {
                    let (at, _) = self.hanging(f, l, vehicles);
                    let found = vehicles.iter().position(|v| v.guid == Some(l.guid));
                    (l, at, found)
                })
            })
            .collect()
    }

    /// The deliveries flown by their AI pilot, still carrying: each one's
    /// body, and its model and label, for its template's `Winch`.
    pub fn winch_bodies(&self) -> Vec<(VehicleId, u32, String)> {
        self.flights
            .iter()
            .filter(|f| !f.released)
            .filter_map(|f| {
                let (body, model) = (f.body?, f.model?);
                let label = self.specs.get(&model)?.label.clone();
                Some((body, model, label))
            })
            .collect()
    }

    /// The vehicles helicopter `body` carries that aren't on its cable
    /// yet: each one's guid and where it hangs now (origin, turn).
    pub fn uncabled(&self, body: VehicleId, vehicles: &[ParkedVehicle]) -> Vec<(u32, Vec3, Quat)> {
        self.flights
            .iter()
            .filter(|f| f.body == Some(body) && !f.released)
            .flat_map(|f| {
                f.loads
                    .iter()
                    .filter(|l| l.model.is_none() && !self.cabled.contains_key(&l.guid))
                    .map(move |l| {
                        let (at, turn) = self.hanging(f, l, vehicles);
                        (l.guid, at, turn)
                    })
            })
            .collect()
    }

    /// Load `guid` now hangs on its helicopter's cable as body `id`.
    pub fn cabled(&mut self, guid: u32, id: VehicleId) {
        self.cabled.insert(guid, id);
    }

    /// The crates helicopter `body` carries that aren't on its cable yet
    /// and whose model has loaded: each one as a loose body to make, where
    /// it hangs now (its place) and where its cable takes it (its space).
    pub fn uncabled_crates(&self, body: VehicleId) -> Vec<UncabledCrate> {
        self.flights
            .iter()
            .filter(|f| f.body == Some(body) && !f.released)
            .flat_map(|f| {
                f.loads
                    .iter()
                    .filter(|l| !self.cabled_crates.contains_key(&l.guid))
                    .filter_map(move |l| {
                        let model = self.models.get(&l.model?)?.as_ref()?;
                        let (lo, hi) = model.gpu.bounds;
                        let (at, turn) = self.hanging(f, l, &[]);
                        Some(UncabledCrate {
                            guid: l.guid,
                            piece: crate_piece(lo, hi, l.weight),
                            place: Mat4::from_rotation_translation(turn, at),
                            hook: crate_hook(lo, hi),
                        })
                    })
            })
            .collect()
    }

    /// Crate `guid` now hangs on its helicopter's cable as loose body `id`.
    pub fn crate_cabled(&mut self, guid: u32, id: DebrisId) {
        self.cabled_crates.insert(guid, id);
    }

    /// Where the cabled loads are, from the physics: they hang, are
    /// drawn and are told to the scripts where their bodies are.
    pub fn set_cable_places(&mut self, physics: &Physics) {
        self.cable_at = self
            .cabled
            .iter()
            .filter_map(|(&g, &id)| {
                let (_, turn, at) = physics
                    .vehicle_transform(id)?
                    .to_scale_rotation_translation();
                Some((g, (at, turn)))
            })
            .collect();
        for (&g, &id) in &self.cabled_crates {
            if let Some(place) = physics.debris_place(id) {
                let (_, turn, at) = place.to_scale_rotation_translation();
                self.cable_at.insert(g, (at, turn));
            }
        }
    }

    /// Looks at which hooked loads their helicopter's winch still holds,
    /// once the winches have stepped; a log line for each newly let go.
    ///
    /// From the 360 code: a cable stretched for 0.2 s lets its cargo go
    /// (0x82198308, 0x82195FF8), and the rope is drawn through the winch's
    /// own links and its bone (0x82198770, 0x82198988), never to the cargo.
    /// So one let go has no line to its helicopter, however far apart they
    /// get (#1648).
    pub fn mind_winches(&mut self, winches: &crate::winches::Winches) -> Vec<String> {
        let mut said = Vec::new();
        let mut adrift = HashSet::new();
        for f in self.flights.iter().filter(|f| !f.released) {
            for l in &f.loads {
                let held = if let Some(&v) = self.cabled.get(&l.guid) {
                    f.body.is_some_and(|b| winches.holds_vehicle(b, v))
                } else if let Some(&c) = self.cabled_crates.get(&l.guid) {
                    f.body.is_some_and(|b| winches.holds_body(b, c))
                } else {
                    continue;
                };
                if held {
                    continue;
                }
                if !self.adrift.contains(&l.guid) {
                    said.push(format!(
                        "winch: the delivery's {:#x} came off helicopter {:#x}'s cable before its pilot let go, at {:.1}: no cable is drawn to it",
                        l.guid, f.copter, f.at
                    ));
                }
                adrift.insert(l.guid);
            }
        }
        self.adrift = adrift;
        said
    }

    /// The helicopters whose winch is to let go now (their pilot let go
    /// over the drop point), since the last call.
    pub fn take_detaches(&mut self) -> Vec<VehicleId> {
        std::mem::take(&mut self.detach)
    }
    /// The helicopters in the air, to be heard: each one's guid, where it
    /// is and its sound bank, if its template names one.
    pub fn sounding(&self) -> Vec<(u32, Vec3, Option<u32>)> {
        self.flights
            .iter()
            .map(|f| (f.copter, f.at, f.bank))
            .collect()
    }

    /// Where the scripts' objects in flight are: each helicopter and its
    /// pilot, what still hangs from it, and the crates let go (guid,
    /// position, yaw).
    pub fn places(&self, vehicles: &[ParkedVehicle]) -> Vec<(u32, Vec3, f32)> {
        let mut out = Vec::new();
        for f in self.flights.iter().filter(|f| f.phase != Phase::Leaving) {
            out.push((f.copter, f.at, f.yaw));
            out.push((f.pilot, f.at, f.yaw));
            if !f.released {
                for l in &f.loads {
                    let (at, _) = self.hanging(f, l, vehicles);
                    out.push((l.guid, at, f.yaw));
                }
            }
        }
        out.extend(self.crates.iter().map(|c| (c.guid, c.at, c.yaw)));
        out
    }

    /// Flies them on by `dt` seconds (`focus`: where the player is), and
    /// lets go of loads over their drop points: vehicles of the scene's
    /// are put down in `physics` where they hang. Returns what was let go.
    /// Flies delivery `i` by its AI pilot if its helicopter's model has
    /// loaded as one ([`Flight::body`]), as the 360 flies a delivery: put
    /// in the air where the scripts made it, then each frame its pilot
    /// thinks ([`HeliPilot::sense`]) and works the task: `HeliDeliver`
    /// ([`HeliPilot::deliver`]) until it lets its load go, then on 1000 m
    /// ahead, or (sent home) round things to home; a landing (`HeliLand`)
    /// by [`HeliPilot::land_near`], up again by [`HeliPilot::take_off`]
    /// once sent home. Returns
    /// whether it flew it. A vehicle load hangs on its winch cable once
    /// hooked ([`Flights::cabled`]), a crate as a loose body
    /// ([`Flights::crate_cabled`]);
    /// and it doesn't weigh on the pilot's sums.
    fn pilot(
        &mut self,
        i: usize,
        dt: f32,
        physics: &mut Physics,
        vehicles: &[ParkedVehicle],
        releases: &mut Vec<Release>,
    ) -> bool {
        let f = &self.flights[i];
        if f.released && f.body.is_none() {
            return false;
        }
        let Some(spec) = f.model.and_then(|m| self.specs.get(&m)) else {
            return false;
        };
        let size = {
            let (lo, hi) = spec.hull;
            (hi.y - lo.y, (hi.x - lo.x).max(hi.z - lo.z))
        };
        let half_wide = size.1 * 0.5;
        // What it carries, as its pilot's state has it: where the first
        // load hangs and how far its underside is under the helicopter.
        let slung = (!f.released).then(|| f.loads.first()).flatten().map(|l| {
            let (at, turn) = self.hanging(f, l, vehicles);
            let bounds = self.load_box(l, vehicles);
            // As its pilot reckons it (0x822BCDC8): its winch's length and
            // 0.75 of the load's largest side. With no winch known, where
            // its underside is.
            let below = match (f.body.and_then(|b| self.winch_lengths.get(&b)), bounds) {
                (Some(&(length, _)), Some((lo, hi))) => {
                    m2_engine::heli_pilot::slung_below(length, hi - lo)
                }
                _ => {
                    let low = bounds.map_or(0.0, |(lo, _)| lo.y);
                    f.at.y - (turn * Vec3::Y * low + at).y
                }
            };
            Slung {
                at,
                below,
                under: true,
                velocity: Vec3::ZERO,
                mass: self.load_mass(l, vehicles),
            }
        });
        let id = match f.body {
            Some(id) => id,
            None => {
                let id = physics.add_vehicle_turned(spec, f.at, Quat::from_rotation_y(f.yaw));
                physics.set_ai_pilot(id, true);
                physics.start_rotor(id);
                let flight = spec
                    .tuning
                    .flight_ai
                    .or(spec.tuning.flight)
                    .unwrap_or(m2_engine::tuning::FlightTuning::DEFAULT);
                let tuning = spec.tuning.pilot.unwrap_or(PilotTuning::DEFAULT);
                let f = &mut self.flights[i];
                f.body = Some(id);
                f.pilot_ai = Some(HeliPilot::new(tuning, &flight));
                eprintln!("delivery: {} flies its helicopter by its AI pilot", f.pilot);
                id
            }
        };
        let Some(m) = physics.vehicle_transform(id) else {
            return false;
        };
        let (_, turn, at) = m.to_scale_rotation_translation();
        let velocity = physics.vehicle_velocity(id);
        let ground = physics.ground_under(id, at);
        let airborne = physics.helicopter_airborne(id).unwrap_or(true);
        // The first load on the cable: where its body is and how it goes,
        // and where the winch is, for whether it hangs steady.
        let hung = slung.and_then(|_| {
            let guid = self.flights[i].loads.first()?.guid;
            let (load, going) = if let Some(&v) = self.cabled.get(&guid) {
                let load = physics.vehicle_transform(v)?.w_axis.truncate();
                (load, physics.vehicle_velocity(v))
            } else {
                let &c = self.cabled_crates.get(&guid)?;
                let load = physics.debris_place(c)?.w_axis.truncate();
                (load, physics.debris_velocity(c)?.0)
            };
            let winch = m.transform_point3(self.winch_lengths.get(&id)?.1);
            let steady = m2_engine::heli_pilot::hangs_steady(load, winch, going, velocity);
            Some((winch, steady))
        });
        let f = &mut self.flights[i];
        f.clock += dt;
        f.rotor_speed = physics.rotor_speed(id).unwrap_or(1.0);
        f.rotor = m2_engine::vehicle::rotor_angle(f.rotor, f.rotor_speed, dt);
        f.at = at;
        f.turn = Some(turn);
        let ahead = turn * Vec3::Z;
        f.yaw = ahead.x.atan2(ahead.z);
        f.velocity = velocity.with_y(0.0);
        f.climb = velocity.y;
        let Some(pilot) = f.pilot_ai.as_mut() else {
            return false;
        };
        // The careless drop reckons with the helicopter's velocity. A load
        // on no cable hangs fixed under it (invented, above): steady.
        pilot.load = slung.map(|s| Slung {
            velocity,
            under: hung.is_none_or(|(_, steady)| steady),
            ..s
        });
        pilot.winch = hung.map(|(winch, _)| winch);
        // A pickup's hook, its cable out and empty.
        let length = self.winch_lengths.get(&id).map(|w| w.0);
        pilot.cable = (f.taking.as_ref())
            .filter(|t| !t.held)
            .and_then(|_| Some((*self.hooks.get(&id)?, length?)));
        pilot.airborne = airborne;
        pilot.sense(at, turn, velocity, ground, dt);
        let mut sight = Sight {
            physics,
            own: id,
            trees: self.index.as_deref(),
        };
        let box_ = spec.hull;
        let stick = match (f.phase, f.home) {
            // Sent home from where it landed: up first (`HeliTakeoff`).
            (Phase::Leaving, Some(_)) if f.lands && !f.up => {
                let (stick, done) = pilot.take_off();
                f.up = done;
                stick
            }
            (Phase::Leaving, Some(home)) => {
                pilot.fly_round_to(home, 1.0, true, true, size, &mut sight, dt)
            }
            // A landing (`HeliLand`): down near the point, and there
            // until sent home.
            _ if f.lands => {
                let (stick, how) = pilot.land_near(f.to, &mut f.search, box_, size, &mut sight, dt);
                let late = f.clock > INBOUND_LONGEST && f.phase == Phase::Inbound;
                if !f.released && (how != Landing::Flying || late) {
                    eprintln!("delivery: {} lands ({how:?}) at {:.1}", f.pilot, f.at);
                    f.released = true;
                    f.phase = Phase::Hovering;
                    f.clock = 0.0;
                    releases.push(Release {
                        pilot: f.pilot,
                        to: f.to,
                        dropped: Vec::new(),
                        // Out of time (invented) is still told as done.
                        done: how != Landing::Failed,
                    });
                }
                if f.released && f.home.is_some() {
                    f.phase = Phase::Leaving;
                    f.clock = 0.0;
                }
                // Down and waiting: it idles (`TaskHeliIdle_Think`
                // 0x822AF0E0), its rotor spinning down unless kept.
                if how == Landing::Landed && f.released && f.home.is_none() {
                    pilot.rest(f.keep_rotor)
                } else {
                    stick
                }
            }
            // A pickup (`HeliPickup`): its hook down onto the middle of
            // what it came for, until its magnet has it; then up.
            _ if f.taking.is_some() => {
                // Done or failed: it hovers until the scripts send it home.
                let Some(t) = f.taking.as_ref().filter(|_| f.phase == Phase::Inbound) else {
                    let up = pilot.tuning.min_altitude;
                    physics.pilot_helicopter(id, pilot.hover(up, true));
                    return true;
                };
                let aim = (t.load.model)
                    .and_then(|m| self.models.get(&m)?.as_ref())
                    .map_or(t.at, |m| {
                        let (lo, hi) = m.gpu.bounds;
                        t.at + t.turn * ((lo + hi) * 0.5)
                    });
                let (stick, how) = pilot.pick_up(
                    aim,
                    length.unwrap_or(0.0),
                    t.held.then_some(true),
                    half_wide,
                    size,
                    &mut sight,
                    dt,
                );
                let gone = !t.held && !t.there;
                let late = f.clock > INBOUND_LONGEST;
                if how != PickUp::Flying || gone || late {
                    let done = how == PickUp::Done && !gone;
                    let guid = t.load.guid;
                    eprintln!(
                        "pickup {}: {} {guid:#x} at {:.1} after {:.1} s{}",
                        if done { "done" } else { "failed" },
                        f.pilot,
                        f.at,
                        f.clock,
                        if gone {
                            ", it being gone"
                        } else if late && !done {
                            ", out of time"
                        } else {
                            ""
                        }
                    );
                    f.phase = Phase::Leaving;
                    f.clock = 0.0;
                    self.picked.push((f.pilot, done));
                } else if (f.clock / 5.0).floor() != ((f.clock - dt) / 5.0).floor() {
                    eprintln!(
                        "pickup: {} at {:.1} {:.1} s in, hook {:.1?}, for {aim:.1}, clearance {:.1}, held {}",
                        f.pilot,
                        f.at,
                        f.clock,
                        pilot.cable.map(|c| c.0),
                        pilot.clearance,
                        t.held
                    );
                }
                stick
            }
            _ => {
                let (stick, gone) =
                    pilot.deliver(f.to, f.drop, f.careless, half_wide, size, &mut sight, dt);
                // Every 5 s on its way, every second within 80 m: where it
                // is against its point and what its sweep meets, for
                // reading a delivery that doesn't arrive.
                let every = if (f.to - f.at).with_y(0.0).length() < 80.0 {
                    1.0
                } else {
                    5.0
                };
                if f.phase == Phase::Inbound
                    && (f.clock / every).floor() != ((f.clock - dt) / every).floor()
                {
                    let met = pilot.swept.map(|(o, turn, half, way, max, made)| {
                        let what = physics
                            .cast_box_pilot_met(o, turn, half, way, max, Some(id))
                            .map_or("nothing".to_owned(), |(t, w)| format!("{w} at {t:.1} m"));
                        format!("swept {max:.1} m, made {made:.2}: {what}")
                    });
                    eprintln!(
                        "delivery: {} sweep {}, blocked {:.2}, steer climb {:.2}",
                        f.pilot,
                        met.as_deref().unwrap_or("none"),
                        pilot.blocked,
                        pilot.steer_climb
                    );
                    eprintln!(
                        "{}",
                        way_line(
                            f.pilot, f.at, f.clock, velocity, f.to, f.careless, pilot, stick
                        )
                    );
                }
                let late = f.clock > INBOUND_LONGEST && f.phase == Phase::Inbound;
                if (gone || late) && !f.released {
                    if late {
                        eprintln!(
                            "delivery: {} lets go late, its delivery not done in {INBOUND_LONGEST} s",
                            f.pilot
                        );
                    }
                    // How far across from its point its load is as it lets
                    // go: read by the nightly's delivery detector. A careful
                    // drop's winch, which the 360 measures its 2 m from
                    // (0x822AFA18), is printed after it.
                    let off = |at: Vec3| (f.to - at).with_y(0.0).length();
                    let across = pilot.load.map_or(f32::NAN, |l| off(l.at));
                    if f.careless {
                        let (reach, landing) = m2_engine::heli_pilot::CARELESS_REACH;
                        let lands = pilot.load.map_or(f32::NAN, |l| {
                            (f.to - m2_engine::heli_pilot::careless_landing(l, f.to))
                                .with_y(0.0)
                                .length()
                        });
                        eprintln!(
                            "delivery: {} lets go {across:.1} m across from its point (careless: helicopter {:.1} m across, limit {reach:.0}; landing reckoned {lands:.1} m across, limit {landing:.0})",
                            f.pilot,
                            (f.to - f.at).with_y(0.0).length(),
                        );
                    } else {
                        // Unsteady: let go by the invented bound, not as
                        // the 360 does (0x822BCDC8's flag 0x04).
                        let steady = pilot.load.is_some_and(|l| l.under);
                        let winch = pilot.winch.map_or(String::new(), |at| {
                            format!(
                                ", its winch {:.1} m across, its load {}",
                                off(at),
                                if steady { "steady" } else { "unsteady" }
                            )
                        });
                        eprintln!(
                            "delivery: {} lets go {across:.1} m across from its point (careful, limit 2){winch}",
                            f.pilot,
                        );
                    }
                    f.released = true;
                    f.phase = Phase::Leaving;
                    f.clock = 0.0;
                    releases.push(Release {
                        pilot: f.pilot,
                        to: f.to,
                        dropped: Vec::new(),
                        done: true,
                    });
                }
                stick
            }
        };
        physics.pilot_helicopter(id, stick);
        true
    }

    /// Puts down what each release let go of: a crate falls from where it
    /// hung, a vehicle is made a body there, one on its helicopter's cable
    /// is left to its winch ([`take_detaches`](Self::take_detaches)).
    fn let_go(
        &mut self,
        releases: &mut [Release],
        physics: &mut Physics,
        vehicles: &mut [ParkedVehicle],
    ) {
        for r in releases.iter_mut() {
            let Some(f) = self.flights.iter().find(|f| f.pilot == r.pilot) else {
                continue;
            };
            let body = f.body;
            let hung: Vec<(Load, Vec3, Quat, f32)> = f
                .loads
                .iter()
                .map(|l| {
                    let (at, turn) = self.hanging(f, l, vehicles);
                    (l.clone(), at, turn, f.yaw)
                })
                .collect();
            for (l, at, turn, yaw) in hung {
                eprintln!(
                    "delivery: {} lets go of {} ({}) at {at:.1}, {:.1} m over the drop point {:.1}",
                    r.pilot,
                    l.guid,
                    if l.model.is_some() {
                        "a crate"
                    } else {
                        "a vehicle"
                    },
                    at.y - r.to.y,
                    r.to
                );
                match l.model {
                    Some(model) => {
                        // On its helicopter's cable: its winch lets it go
                        // and it falls as the body it already is.
                        let held = self.cabled_crates.remove(&l.guid);
                        if held.is_some() {
                            self.cable_at.remove(&l.guid);
                            self.detach.extend(body);
                        }
                        self.crates.push(Crate {
                            guid: l.guid,
                            model,
                            at,
                            yaw,
                            turn: if held.is_some() {
                                turn
                            } else {
                                Quat::from_rotation_y(yaw)
                            },
                            falling: Some(0.0),
                            body: held,
                            still: 0.0,
                            cabled: held.is_some(),
                            hp: load_health(l.health),
                            broken: false,
                            leaves: l.leaves,
                        });
                    }
                    // On its helicopter's cable: its winch lets it go
                    // ([`take_detaches`](Self::take_detaches)), and it
                    // falls as the body it already is.
                    None if self.cabled.contains_key(&l.guid) => {
                        self.cabled.remove(&l.guid);
                        self.cable_at.remove(&l.guid);
                        self.detach.extend(body);
                        r.dropped.push(l.guid);
                    }
                    None => {
                        if let Some(v) = vehicles
                            .iter_mut()
                            .find(|v| v.guid == Some(l.guid) && v.id.is_none())
                        {
                            v.id = Some(physics.add_vehicle_turned(&v.spec, at, turn));
                            r.dropped.push(l.guid);
                        }
                    }
                }
            }
        }
    }

    pub fn step(
        &mut self,
        dt: f32,
        physics: &mut Physics,
        vehicles: &mut [ParkedVehicle],
        focus: Vec3,
    ) -> Vec<Release> {
        let ground = |physics: &Physics, p: Vec3| {
            let top = Vec3::new(p.x, p.y + 300.0, p.z);
            physics
                .cast_ray(top, Vec3::NEG_Y, 900.0)
                .map(|(t, _)| top.y - t)
        };
        self.tumble(physics);
        self.slip(physics, vehicles);
        let mut releases = Vec::new();
        for i in 0..self.flights.len() {
            // The drop point on the ground as it has loaded (the scripts'
            // height may be a little off), not a roof or a tree over it.
            if self.flights[i].phase == Phase::Inbound && self.flights[i].taking.is_none() {
                let to = self.flights[i].to;
                // Past its own helicopter, flown in the physics over it.
                let found = match self.flights[i].body {
                    Some(id) => {
                        let top = Vec3::new(to.x, to.y + 300.0, to.z);
                        physics
                            .cast_ray_past(top, Vec3::NEG_Y, 900.0, id)
                            .map(|(t, _)| top.y - t)
                    }
                    None => ground(physics, to),
                };
                if let Some(g) = found.filter(|g| (g - to.y).abs() < GROUND_SLACK) {
                    self.flights[i].to.y = g;
                }
            }
            if self.pilot(i, dt, physics, vehicles, &mut releases) {
                continue;
            }
            let hover = self.hover_height(&self.flights[i], vehicles);
            let f = &mut self.flights[i];
            f.clock += dt;
            f.rotor_speed = 1.0;
            f.rotor = m2_engine::vehicle::rotor_angle(f.rotor, f.rotor_speed, dt);
            let before = f.velocity;
            match f.phase {
                Phase::Inbound => {
                    let flat = (f.to - f.at).with_y(0.0);
                    let d = flat.length();
                    let speed = CRUISE.min((2.0 * BRAKE * (d - 0.3).max(0.0)).sqrt());
                    let want = flat.normalize_or_zero() * speed;
                    f.velocity += (want - f.velocity).clamp_length_max(ACCEL * dt);
                    // Down from its cruising height over the last stretch,
                    // its load clear of the ground ahead on the way.
                    let k = (d / DESCENT).clamp(0.0, 1.0);
                    let mut height =
                        hover + (f.cruise.max(hover) - hover) * (k * k * (3.0 - 2.0 * k));
                    if d > FINAL {
                        let way = flat.normalize_or_zero();
                        let highest = LOOK_AHEAD
                            .iter()
                            .map(|&m| f.at + way * m.min(d - FINAL))
                            .chain([f.at + f.velocity * 2.0])
                            .filter_map(|p| ground(physics, p))
                            .reduce(f32::max);
                        if let Some(g) = highest {
                            let hang = hover - f.to.y - DROP;
                            height = height.max(g + CLEARANCE + hang);
                        }
                    }
                    f.climb = (height - f.at.y).clamp(-CLIMB, CLIMB);
                    f.at += (f.velocity + Vec3::Y * f.climb) * dt;
                    let over = d < 0.6 && f.velocity.length() < 0.6 && (f.at.y - hover).abs() < 0.4;
                    if over || f.clock > INBOUND_LONGEST {
                        f.phase = Phase::Hovering;
                        f.clock = 0.0;
                    }
                }
                Phase::Hovering => {
                    f.velocity = Vec3::ZERO;
                    let bob = if f.lands {
                        0.0
                    } else {
                        (f.clock * 1.7).sin() * 0.12
                    };
                    f.at = Vec3::new(f.to.x, hover + bob, f.to.z);
                    if !f.released && f.clock >= HOVER {
                        f.released = true;
                        releases.push(Release {
                            pilot: f.pilot,
                            to: f.to,
                            dropped: Vec::new(),
                            done: true,
                        });
                    }
                    if f.clock >= HOVER + LINGER && (!f.lands || f.home.is_some()) {
                        f.phase = Phase::Leaving;
                        f.clock = 0.0;
                    }
                }
                Phase::Leaving => {
                    let ahead = Vec3::new(f.yaw.sin(), 0.0, f.yaw.cos());
                    let way = f
                        .home
                        .map(|h| (h - f.at).with_y(0.0))
                        .filter(|w| w.length() > 30.0)
                        .map_or(ahead, Vec3::normalize);
                    let want = way * CRUISE * 1.2;
                    f.velocity += (want - f.velocity).clamp_length_max(ACCEL * dt);
                    let height = (hover + LEAVE_RISE).max(f.cruise);
                    f.climb = (height - f.at.y).clamp(-CLIMB, CLIMB);
                    f.at += (f.velocity + Vec3::Y * f.climb) * dt;
                }
            }
            // Facing its way; leaning into its acceleration and against
            // the air.
            if f.velocity.length() > HEADING {
                let want = f.velocity.x.atan2(f.velocity.z);
                let turn = wrap(want - f.yaw).clamp(-TURN * dt, TURN * dt);
                f.yaw = wrap(f.yaw + turn);
            }
            let accel = (f.velocity - before) / dt.max(1e-3);
            let lean = (accel * LEAN + f.velocity * LEAN_DRAG).clamp_length_max(LEAN_MOST);
            f.lean += (lean - f.lean) * (3.0 * dt).min(1.0);
        }
        // Let go: they fall from where they hang.
        self.let_go(&mut releases, physics, vehicles);
        for c in &mut self.crates {
            let Some(speed) = &mut c.falling else {
                continue;
            };
            if let Some(id) = c.body {
                // A body: where the physics have it; down once near
                // still for [`CRATE_SETTLE`] s.
                let Some(place) = physics.debris_place(id) else {
                    c.body = None;
                    continue;
                };
                let (_, turn, at) = place.to_scale_rotation_translation();
                c.at = at;
                c.turn = turn;
                let forward = turn * Vec3::Z;
                c.yaw = forward.x.atan2(forward.z);
                let (v, w) = physics.debris_velocity(id).unwrap_or_default();
                let near_still = v.length() < CRATE_STILL.0 && w.length() < CRATE_STILL.1;
                c.still = if near_still { c.still + dt } else { 0.0 };
                if c.still < CRATE_SETTLE && physics.debris_asleep(id) != Some(true) {
                    continue;
                }
                physics.remove_debris(id);
                c.body = None;
                c.falling = None;
                if c.cabled {
                    eprintln!(
                        "delivery: crate {:#x} came down off its cable at {:.1}",
                        c.guid, c.at
                    );
                }
                if let Some(m) = self.models.get(&c.model).and_then(Option::as_ref) {
                    let (lo, hi) = m.gpu.bounds;
                    physics.add_static(
                        StaticKey::Entity(c.guid),
                        &CollisionShape::cuboid((hi - lo) * 0.5),
                        c.at + c.turn * ((lo + hi) * 0.5),
                        c.turn,
                    );
                }
                continue;
            }
            *speed += GRAVITY * dt;
            let was = c.at;
            c.at.y -= *speed * dt;
            let floor = floor_under(physics, was, was.y - c.at.y);
            if let Some(g) = floor
                && c.at.y <= g
            {
                c.at.y = g;
                c.falling = None;
                // Down, it stands in the way: a box round its model.
                if let Some(m) = self.models.get(&c.model).and_then(Option::as_ref) {
                    let (lo, hi) = m.gpu.bounds;
                    physics.add_static(
                        StaticKey::Entity(c.guid),
                        &CollisionShape::cuboid((hi - lo) * 0.5),
                        c.at + c.turn * ((lo + hi) * 0.5),
                        c.turn,
                    );
                }
            }
        }
        let home = &mut self.home;
        let gone = &mut self.gone_copters;
        let mut carried_off = Vec::new();
        self.flights.retain(|f| {
            let stays = f.phase != Phase::Leaving
                || (f.clock < LEAVE_TIME && f.at.with_y(0.0).distance(focus.with_y(0.0)) < VANISH);
            if !stays && let Some(h) = f.home {
                home.push((f.pilot, h));
            }
            if !stays && let Some(id) = f.body {
                gone.push(id);
            }
            if !stays && !f.released {
                carried_off.extend(f.loads.iter().map(|l| l.guid));
            }
            stays
        });
        // What a pickup took goes with its helicopter.
        for g in carried_off {
            if let Some(id) = self.cabled_crates.remove(&g) {
                physics.remove_debris(id);
                self.cable_at.remove(&g);
            }
        }
        for id in self.gone_copters.drain(..) {
            physics.remove_vehicle(id);
        }
        releases
    }

    /// Queues the helicopters, the crates hanging from them and the crates
    /// let go; returns the cables to draw and the vehicles hanging, for the
    /// scene to draw posed.
    /// The scripts' objects of the vehicles hanging under a helicopter
    /// now: they follow it, not their own wake radius (the 360's attached
    /// objects take their parent's, `HibLink_SetRadiusTree0` 0x8227C670).
    pub fn hung_vehicles(&self) -> impl Iterator<Item = u32> + '_ {
        (self.flights.iter())
            .filter(|f| !f.released)
            .flat_map(|f| f.loads.iter())
            .filter(|l| l.model.is_none())
            .map(|l| l.guid)
    }

    pub fn draw(&self, queue: &mut DrawQueue, vehicles: &[ParkedVehicle]) -> Hanging {
        let mut cables = Vec::new();
        let mut hung = Vec::new();
        let mut drawn = Vec::new();
        for f in &self.flights {
            let body = self.body(f);
            queue.place("flight", u64::from(f.copter), &[body]);
            if let Some(m) = f.model.and_then(|m| self.models.get(&m)?.as_ref()) {
                let mut nodes = m.rest.clone();
                // As the world's helicopters: one angle for every rotor,
                // the blur or the bare blades by rotor speed (the 360's
                // `Rotor` track, 0x8239FC68).
                let (blur, blades) = m2_engine::vehicle::rotor_shows(f.rotor_speed);
                for r in &m.rotors {
                    let hub = Vec3::from(r.centre);
                    let spin = Mat4::from_translation(hub)
                        * Mat4::from_axis_angle(Vec3::from(r.axis), f.rotor)
                        * Mat4::from_translation(-hub);
                    for &n in &r.nodes {
                        let shown = if r.blur.contains(&n) { blur } else { blades };
                        if let Some(node) = nodes.get_mut(usize::from(n)) {
                            *node = if shown { spin * *node } else { Mat4::ZERO };
                        }
                    }
                }
                m.gpu.draw_moved(queue, body, &nodes, false, &[]);
                drawn.push((m.gpu.hash, m.gpu.bounds, body));
            }
            if f.released {
                continue;
            }
            let hook = body.transform_point3(self.hook(f));
            for l in &f.loads {
                let (at, turn) = self.hanging(f, l, vehicles);
                let place = Mat4::from_rotation_translation(turn, at);
                queue.place("load", u64::from(l.guid), &[place]);
                let top = match l.model {
                    Some(model) => {
                        let Some(m) = self.models.get(&model).and_then(Option::as_ref) else {
                            continue;
                        };
                        m.gpu.draw(queue, place);
                        drawn.push((m.gpu.hash, m.gpu.bounds, place));
                        m.gpu.bounds.1.y
                    }
                    None => {
                        let Some(i) = vehicles.iter().position(|v| v.guid == Some(l.guid)) else {
                            continue;
                        };
                        // One on its helicopter's cable is a body of its
                        // own, drawn with the scene's vehicles.
                        if !self.cabled.contains_key(&l.guid) {
                            hung.push((i, place));
                        }
                        vehicles[i].model.bounds.1.y
                    }
                };
                if !self.adrift.contains(&l.guid) {
                    cables.push((hook, at + Vec3::Y * top, l.guid));
                }
            }
        }
        for c in &self.crates {
            if let Some(m) = self.models.get(&c.model).and_then(Option::as_ref)
                && (!c.broken || m.gpu.has_wreck())
            {
                let at = Mat4::from_rotation_translation(c.turn, c.at);
                queue.place("crate", u64::from(c.guid), &[at]);
                m.gpu.draw_as(queue, at, c.broken);
                drawn.push((m.gpu.hash, m.gpu.bounds, at));
            }
        }
        // Pickups rest on the ground by their lowest point.
        for p in &self.pickups {
            if let Some(m) = p
                .what
                .model
                .and_then(|m| self.models.get(&m).and_then(Option::as_ref))
            {
                let place = match self.tumbling.get(&p.key()) {
                    Some(&(_, place)) => place,
                    None => lying(m.gpu.bounds, p.yaw, p.at),
                };
                let (from, template) = p.key();
                queue.place(
                    "pickup",
                    u64::from(from) << 32 | u64::from(template),
                    &[place],
                );
                m.gpu.draw(queue, place);
                drawn.push((m.gpu.hash, m.gpu.bounds, place));
            }
        }
        Hanging {
            cables,
            hung,
            drawn,
        }
    }

    /// The helicopter's model-to-world transform: placed, turned to its
    /// heading, leaning.
    fn body(&self, f: &Flight) -> Mat4 {
        if let Some(turn) = f.turn {
            return Mat4::from_rotation_translation(turn, f.at);
        }
        let up = (Vec3::Y + f.lean).normalize();
        Mat4::from_rotation_translation(
            Quat::from_rotation_arc(Vec3::Y, up) * Quat::from_rotation_y(f.yaw),
            f.at,
        )
    }

    /// Where the cable hangs from, model space: under its middle.
    fn hook(&self, f: &Flight) -> Vec3 {
        let low = f
            .model
            .and_then(|m| self.models.get(&m)?.as_ref())
            .map_or(0.0, |m| m.gpu.bounds.0.y);
        Vec3::new(0.0, low, 0.0)
    }

    /// A load's box (model space), if its model has loaded.
    /// Load `l`'s mass, kg: a vehicle's, or a crate's template weight
    /// (none known: 0, its pilot's sticks scaled as for the lightest).
    fn load_mass(&self, l: &Load, vehicles: &[ParkedVehicle]) -> f32 {
        match l.model {
            Some(_) => l.weight.map_or(0.0, |(kg, _)| kg),
            None => vehicles
                .iter()
                .find(|v| v.guid == Some(l.guid))
                .map_or(0.0, |v| v.spec.mass),
        }
    }

    fn load_box(&self, l: &Load, vehicles: &[ParkedVehicle]) -> Option<(Vec3, Vec3)> {
        match l.model {
            Some(m) => self.models.get(&m)?.as_ref().map(|m| m.gpu.bounds),
            None => vehicles
                .iter()
                .find(|v| v.guid == Some(l.guid))
                .map(|v| v.model.bounds),
        }
    }

    /// Where load `l` hangs (its origin) and how it is turned: level, as
    /// the helicopter heads, its top [`CABLE`] below the hook.
    fn hanging(&self, f: &Flight, l: &Load, vehicles: &[ParkedVehicle]) -> (Vec3, Quat) {
        if let Some(&placed) = self.cable_at.get(&l.guid) {
            return placed;
        }
        let turn = Quat::from_rotation_y(f.yaw);
        let hook = self.body(f).transform_point3(self.hook(f));
        let (lo, hi) = self
            .load_box(l, vehicles)
            .unwrap_or((Vec3::new(-1.0, 0.0, -1.0), Vec3::new(1.0, LOAD_HEIGHT, 1.0)));
        let top = Vec3::new((lo.x + hi.x) * 0.5, hi.y, (lo.z + hi.z) * 0.5);
        (hook - Vec3::Y * CABLE - turn * top, turn)
    }

    /// The height it hovers at over its drop point: its loads' undersides
    /// [`DROP`] metres over the ground; one landing sits on it.
    fn hover_height(&self, f: &Flight, vehicles: &[ParkedVehicle]) -> f32 {
        if f.lands {
            // Its underside on the ground.
            return f.to.y - self.hook(f).y;
        }
        let tallest = f
            .loads
            .iter()
            .map(|l| {
                self.load_box(l, vehicles)
                    .map_or(LOAD_HEIGHT, |(lo, hi)| hi.y - lo.y)
            })
            .fold(0.0, f32::max);
        f.to.y + DROP + tallest + CABLE - self.hook(f).y
    }
}

/// A delivery's line on its way, for a play test's log: where it is and
/// how fast, its pilot's goal (`to`) and load, the way it heads (degrees,
/// 0 along +z, 90 along +x; read over successive lines, whether it turns
/// on itself) and its stick.
#[allow(clippy::too_many_arguments)]
fn way_line(
    number: u32,
    at: Vec3,
    clock: f32,
    velocity: Vec3,
    to: Vec3,
    careless: bool,
    pilot: &HeliPilot,
    stick: PilotStick,
) -> String {
    let across = |p: Vec3| (to - p).with_y(0.0).length();
    format!(
        "delivery: {number} at {at:.1} {clock:.1} s in, v {velocity:.1}, {:.1} m across from {to:.1}; load {:?} ({:.1} across), clearance {:.1}, careless {careless}, heading {:.0}, stick {stick:?}",
        across(at),
        pilot.load.map(|l| l.at),
        pilot.load.map_or(f32::NAN, |l| across(l.at)),
        pilot.clearance,
        pilot.heading.to_degrees(),
    )
}

/// An angle in -π..π.
fn wrap(a: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    (a + std::f32::consts::PI).rem_euclid(tau) - std::f32::consts::PI
}

/// A thrown pickup's box is at least this thick each way, metres, and it
/// is at rest (no longer in flight) under this speed, m/s (invented).
const THINNEST: f32 = 0.02;
const AT_REST: f32 = 0.5;
/// A vehicle throws what lies in its box, give or take this much
/// (metres), going at this speed or more (m/s; invented, as the props'
/// knock speed, `crate::game`'s 1 m/s).
const RUN_PAD: f32 = 0.15;
const RUN_SPEED: f32 = 1.0;

/// Where a thing left on the ground is drawn, its box (model space)
/// resting on `at` turned to `yaw`: on its broadest side, its thinnest
/// way up. A weapon, modelled barrel up as it is held, lies on its side;
/// so does the ammunition box (`global_pickup_ammo`, 0.6 x 0.4 x 0.3 m,
/// modelled standing 0.4 m tall: it lies 0.3 m tall) and the health pack
/// (0.3 x 0.5 x 0.2 m: 0.2 m tall).
///
/// From the 360 code: what a death leaves is sent off with a velocity
/// (82289F40), a physics object, to come to rest as it falls; a box
/// thrown so comes to rest on a broad side (inferred), as the 360
/// footage shows the ammunition box and health pack lying on their sides
/// (Brendan's stills; footage thread, 00:21:29).
fn lying(bounds: (Vec3, Vec3), yaw: f32, at: Vec3) -> Mat4 {
    let size = bounds.1 - bounds.0;
    let down = if size.y <= size.x.min(size.z) {
        Quat::IDENTITY
    } else if size.x < size.z {
        // Over onto its side: x goes up.
        Quat::from_rotation_z(std::f32::consts::FRAC_PI_2)
    } else {
        // Over onto its back: z goes up.
        Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)
    };
    let low = (0..8)
        .map(|i| {
            let corner = Vec3::new(
                if i & 1 == 0 { bounds.0.x } else { bounds.1.x },
                if i & 2 == 0 { bounds.0.y } else { bounds.1.y },
                if i & 4 == 0 { bounds.0.z } else { bounds.1.z },
            );
            (down * corner).y
        })
        .fold(f32::INFINITY, f32::min);
    Mat4::from_rotation_translation(
        Quat::from_rotation_y(yaw) * down,
        at + Vec3::Y * (-low).max(0.0),
    )
}

/// How high over where it lies a pickup's marker hangs when its model's
/// box isn't known here (a placed pickup, which its prop draws), metres
/// (invented: about a box's height).
const MARKER_RAISE: f32 = 0.4;

/// The world box of box `bounds` (model space) placed by `place`.
fn world_box(place: Mat4, bounds: (Vec3, Vec3)) -> (Vec3, Vec3) {
    (0..8)
        .map(|i| {
            place.transform_point3(Vec3::new(
                if i & 1 == 0 { bounds.0.x } else { bounds.1.x },
                if i & 2 == 0 { bounds.0.y } else { bounds.1.y },
                if i & 4 == 0 { bounds.0.z } else { bounds.1.z },
            ))
        })
        .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), c| {
            (lo.min(c), hi.max(c))
        })
}

/// The height of the first solid thing a crate falling `fall` metres from
/// `was` (its underside) this step meets, if it meets one: a look down
/// from [`FLOOR_REACH`] over it to [`FLOOR_REACH`] under where it ends.
/// The 360 lets a winched load go as a body of its own (0x82195FF8 drops
/// the winch's hold on it and wakes it), and it falls and comes to rest on
/// what is under it; the helicopter over it plays no part.
fn floor_under(physics: &Physics, was: Vec3, fall: f32) -> Option<f32> {
    let top = was + Vec3::Y * FLOOR_REACH;
    physics
        .cast_ray(top, Vec3::NEG_Y, 2.0 * FLOOR_REACH + fall.max(0.0))
        .map(|(t, _)| top.y - t)
}

#[cfg(test)]
pub(crate) mod tests {
    /// The `Supply Drop (...)` templates' `Health` (from samples).
    const SUPPLY_DROP_HP: f32 = 100.0;

    #[test]
    fn a_delivered_load_takes_its_templates_health() {
        let blow = |damage: f32| Strike {
            at: Vec3::ZERO,
            damage,
            key: Some(StaticKey::Entity(5)),
            round: 0.0,
            kind: 0,
            hers: true,
        };
        let mut physics = Physics::new();
        for (health, damage, broken) in [
            // OilCon002's Listening Post: 10 (a bash of 20 breaks it).
            (Some(10.0), 20.0, true),
            // A supply drop's 100 holds it.
            (Some(SUPPLY_DROP_HP), 20.0, false),
            // No `Health`: no harm.
            (None, 1000.0, false),
        ] {
            let mut flights = Flights::default();
            flights.crates.push(Crate {
                guid: 5,
                model: 1,
                at: Vec3::ZERO,
                yaw: 0.0,
                turn: Quat::IDENTITY,
                falling: None,
                body: None,
                still: 0.0,
                cabled: false,
                hp: load_health(health),
                broken: false,
                leaves: Vec::new(),
            });
            let out = flights.strike(&mut physics, &[blow(damage)], &[]);
            assert_eq!(!out.is_empty(), broken, "{health:?}");
        }
        // A blast breaks one with a health, not one without.
        for (health, broken) in [(Some(SUPPLY_DROP_HP), true), (None, false)] {
            let mut flights = Flights::default();
            flights.crates.push(Crate {
                guid: 5,
                model: 1,
                at: Vec3::ZERO,
                yaw: 0.0,
                turn: Quat::IDENTITY,
                falling: None,
                body: None,
                still: 0.0,
                cabled: false,
                hp: load_health(health),
                broken: false,
                leaves: Vec::new(),
            });
            let out = flights.strike(&mut physics, &[], &[Vec3::X]);
            assert_eq!(!out.is_empty(), broken, "{health:?}");
        }
    }

    use super::*;

    /// A vehicle with a driver's seat (10) and three passengers' (11 to 13).
    pub(crate) fn cabin_of_three() -> VehicleSpec {
        use m2_engine::seats::{Seat, VehicleSeats};
        let seat = |name: u32| Seat {
            name,
            hardpoint: Some(name),
            driver: name == 10,
            gunner: false,
            hijackable: false,
            player_use: true,
            toss_speed: 0.0,
            min_ditch_speed: 0.0,
            die_action: Default::default(),
            rows: Vec::new(),
            links: Vec::new(),
            turret: None,
            flags: Default::default(),
            camera: None,
        };
        crate::npc::tests::tank(m2_engine::tuning::VehicleTuning::default()).with_seating(Some(
            std::sync::Arc::new(VehicleSeats {
                seats: (10..14).map(seat).collect(),
                ..Default::default()
            }),
        ))
    }

    // Play of 2026-12-24: aboard the contact's helicopter she stood at its
    // origin, inside its body, and could get in only near that.
    #[test]
    fn a_passenger_boards_by_the_doors_and_sits_in_the_seat() {
        use m2_engine::seats::{Entrance, EntranceParams, EntranceToSeatRow, Seat, VehicleSeats};
        let door = |name: u32, node: u32| Entrance {
            name,
            hardpoint: Some(node),
            params: EntranceParams::default(),
        };
        let seat = |name: u32, driver: bool, node: u32, way: u32| Seat {
            name,
            hardpoint: Some(node),
            driver,
            gunner: false,
            hijackable: false,
            player_use: true,
            toss_speed: 0.0,
            min_ditch_speed: 0.0,
            die_action: Default::default(),
            rows: vec![EntranceToSeatRow {
                link_name: way,
                can_enter: true,
                can_exit: true,
            }],
            links: Vec::new(),
            turret: None,
            flags: Default::default(),
            camera: None,
        };
        let mut spec = crate::npc::tests::tank(m2_engine::tuning::VehicleTuning::default());
        // Nodes: the pilot's seat and door, the cabin's seat and door.
        spec.node_names = vec![1, 2, 3, 4];
        let (cabin, side) = (Vec3::new(-0.6, 0.8, 0.5), Vec3::new(-1.6, 0.0, 4.5));
        spec.rest = [
            Vec3::new(0.4, 0.8, 2.0),
            Vec3::new(1.6, 0.0, 2.0),
            cabin,
            side,
        ]
        .map(Mat4::from_translation)
        .to_vec();
        let spec = spec.with_seating(Some(std::sync::Arc::new(VehicleSeats {
            seats: vec![seat(10, true, 1, 20), seat(11, false, 3, 21)],
            entrances: vec![door(20, 2), door(21, 4)],
            ..Default::default()
        })));
        assert_eq!(next_passenger_seat(&spec, &[]), Some(11));
        assert_eq!(
            seat_hardpoint(&spec, 11),
            Some(Mat4::from_translation(cabin))
        );
        let place = Mat4::from_translation(Vec3::new(50.0, 0.0, 0.0));
        let near = |p: Vec3| at_seat_entrance(&spec, place, 11, place.transform_point3(p));
        // By her own door, further than 4 m from its origin.
        assert!(near(side + Vec3::new(-0.8, 0.0, 0.2)));
        assert!(!near(Vec3::new(2.0, 0.0, 2.0)), "the pilot's door");
        assert!(!near(side + Vec3::X * -2.5), "out of reach");
    }

    // One more passenger takes a seat nobody has, however those in it were
    // seated.
    #[test]
    fn one_more_passenger_takes_a_free_seat() {
        let spec = cabin_of_three();
        let next = |taken: &[Seated]| next_passenger_seat(&spec, taken);
        assert_eq!(next(&[Seated::Driver]), Some(11));
        assert_eq!(next(&[Seated::Passenger(0)]), Some(12));
        assert_eq!(next(&[Seated::Seat(11)]), Some(12), "seated by name");
        assert_eq!(next(&[Seated::Passenger(1)]), Some(11), "the first left");
        let full = [Seated::Seat(11), Seated::Seat(12), Seated::Seat(13)];
        assert_eq!(next(&full), Some(11), "none free: round again");
    }

    // The seat kept for her is passed over, the others go round without it.
    #[test]
    fn riders_are_not_put_in_the_seat_kept_for_her() {
        let spec = cabin_of_three();
        let next = |taken: &[Seated]| next_passenger(&spec, taken, Some(12));
        let p = Seated::Passenger;
        assert_eq!(next(&[]), Some(0));
        assert_eq!(next(&[p(0)]), Some(2), "seat 12 is hers");
        assert_eq!(next(&[p(2)]), Some(0), "the first left");
        // None free: shared with another rider, not with her.
        let mut taken = vec![p(0), p(2)];
        for _ in 0..6 {
            let k = next(&taken).expect("a seat to share");
            assert_ne!(k % 3, 1, "{taken:?}");
            taken.push(p(k));
        }
    }

    /// `copter`, a `spec`, in flight at the origin.
    pub(crate) fn in_flight(copter: u32, spec: VehicleSpec) -> Flights {
        let mut flights = Flights::default();
        let it = Copter {
            guid: copter,
            pilot: 0,
            model: Some(1),
            bank: None,
        };
        flights.start(it, Vec::new(), Vec3::ZERO, Vec3::ZERO);
        flights.specs.insert(1, spec);
        flights
    }

    // With no exit entrance known, riders get out beside the vehicle:
    // passengers on alternate sides, a pair a metre further back, turned
    // with it.
    #[test]
    fn riders_without_an_exit_get_out_beside_the_vehicle() {
        let place = Mat4::from_translation(Vec3::new(10.0, 5.0, 0.0));
        let near = |a: Vec3, b: Vec3| a.distance(b) < 1e-4;
        assert!(near(
            exit_point(None, place, Seated::Passenger(0)),
            Vec3::new(13.0, 5.0, 0.0)
        ));
        assert!(near(
            exit_point(None, place, Seated::Passenger(1)),
            Vec3::new(7.0, 5.0, 0.0)
        ));
        assert!(near(
            exit_point(None, place, Seated::Passenger(2)),
            Vec3::new(13.0, 5.0, -1.0)
        ));
        let turned = Mat4::from_rotation_translation(
            Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
            Vec3::new(10.0, 5.0, 0.0),
        );
        assert!(near(
            exit_point(None, turned, Seated::Driver),
            Vec3::new(10.0, 5.0, -3.0)
        ));
    }

    const COPTER: Copter = Copter {
        guid: 1,
        pilot: 2,
        model: None,
        bank: None,
    };

    /// A plain box of a vehicle, for its physics id.
    fn box_spec() -> VehicleSpec {
        let hull = (Vec3::new(-1.0, 0.0, -2.2), Vec3::new(1.0, 1.5, 2.2));
        VehicleSpec {
            model: 1,
            kind: "car".into(),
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
            mass: 1400.0,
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
            tuning: Default::default(),
        }
    }

    // A vehicle on its helicopter's cable hangs where its body is, not
    // rigidly under the hook; let go, it is the winch's to drop, and the
    // scripts still hear it was dropped.
    #[test]
    fn a_cabled_load_hangs_where_its_body_is_and_goes_to_its_winch() {
        let mut physics = Physics::new();
        let mut flights = Flights::default();
        let to = Vec3::new(0.0, 0.0, 120.0);
        let load = Load {
            guid: 3,
            model: None,
            leaves: Vec::new(),
            weight: None,
            health: Some(SUPPLY_DROP_HP),
        };
        flights.start(COPTER, vec![load], Vec3::new(0.0, 60.0, 0.0), to);
        let body = physics.add_vehicle(&box_spec(), Vec3::new(0.0, 60.0, 0.0), 0.0);
        flights.flights[0].body = Some(body);
        let cargo = physics.add_vehicle(&box_spec(), Vec3::new(0.0, 30.0, 0.0), 0.0);
        flights.cabled(3, cargo);
        let placed = (Vec3::new(1.0, 30.0, 2.0), Quat::IDENTITY);
        flights.cable_at.insert(3, placed);
        let at = flights
            .places(&[])
            .into_iter()
            .find(|p| p.0 == 3)
            .map(|p| p.1);
        assert_eq!(at, Some(placed.0));
        assert_eq!(flights.uncabled(body, &[]), Vec::new());
        // Its pilot lets go (the AI path's release, as `pilot` makes it).
        let f = &mut flights.flights[0];
        f.released = true;
        let mut releases = vec![Release {
            pilot: 2,
            to,
            dropped: Vec::new(),
            done: true,
        }];
        flights.let_go(&mut releases, &mut physics, &mut []);
        assert_eq!(releases[0].dropped, vec![3]);
        assert_eq!(flights.take_detaches(), vec![body]);
        assert!(flights.cabled.is_empty());
    }

    // A delivery's vehicle that comes off its stretched cable (0x82198308)
    // before its pilot lets go has no cable drawn to it: it had one, as
    // long as the two were apart (#1648).
    #[test]
    fn a_vehicle_come_off_its_cable_has_no_line_to_its_helicopter() {
        const DT: f32 = 1.0 / 60.0;
        let mut physics = Physics::new();
        let mut flights = Flights::default();
        let load = Load {
            guid: 3,
            model: None,
            leaves: Vec::new(),
            weight: None,
            health: None,
        };
        let from = Vec3::new(0.0, 60.0, 0.0);
        flights.start(COPTER, vec![load], from, Vec3::Z * 500.0);
        let heli = physics.add_vehicle(&box_spec(), from, 0.0);
        physics.hold_vehicle(heli, true);
        flights.flights[0].body = Some(heli);
        let mut winches = crate::winches::Winches::default();
        let params = m2_engine::winch::WinchParams {
            length: 5.0,
            ..Default::default()
        };
        winches.add(heli, params, Vec3::ZERO);
        winches.set_state(heli, m2_engine::winch::WinchState::Deployed);
        winches.step(&mut physics, DT, &[]);
        let cargo = physics.add_vehicle(&box_spec(), from - Vec3::Y * 8.0, 0.0);
        let hooked = crate::winches::Cargo {
            id: crate::winches::Load::Vehicle(cargo),
            points: Vec::new(),
            carriable: true,
        };
        assert!(winches.attach_under(&mut physics, heli, &hooked));
        flights.cabled(3, cargo);
        let mut truck = crate::hijack::tests::truck(3, &[]);
        truck.id = Some(cargo);
        let vehicles = [truck];
        let cables = |flights: &mut Flights, physics: &Physics, winches: &_| {
            flights.set_cable_places(physics);
            let said = flights.mind_winches(winches).len();
            let drawn = flights.draw(&mut DrawQueue::new(), &vehicles).cables;
            (drawn, said)
        };
        let (drawn, said) = cables(&mut flights, &physics, &winches);
        assert_eq!((drawn.len(), said), (1, 0), "hooked, its cable is drawn");
        // Pulled 40 m off, the winch lets it go after 0.2 s.
        for _ in 0..20 {
            physics.place_vehicle(cargo, Vec3::new(40.0, 55.0, 0.0), Quat::IDENTITY);
            physics.step_frame(DT);
            winches.step(&mut physics, DT, &[]);
        }
        assert!(!winches.holds_vehicle(heli, cargo), "the winch let it go");
        let (drawn, said) = cables(&mut flights, &physics, &winches);
        assert_eq!(drawn, Vec::new(), "a line to a vehicle it no longer holds");
        assert_eq!(said, 1);
        assert_eq!(cables(&mut flights, &physics, &winches).1, 0, "said once");
    }

    // VzaCon001 (night of 2026-12-29): the tank came off its cable, and the
    // pilot flew on to its point, hovered over it and "let go" of the tank
    // 518 m off; only then did the scripts hear of it. The 360 looks first
    // whether its winch holds anything and flies on ahead if not
    // (0x822AFA18, 0x822AF900), its winch's release tells the scripts
    // (0x82195FF8).
    #[test]
    fn a_pilot_whose_load_came_off_its_cable_flies_on_and_the_scripts_hear() {
        const DT: f32 = 1.0 / 60.0;
        let mut physics = Physics::new();
        physics.add_static(
            StaticKey::Cell(1),
            &CollisionShape::cuboid(Vec3::new(900.0, 5.0, 900.0)),
            Vec3::NEG_Y * 5.0,
            Quat::IDENTITY,
        );
        physics.step(DT);
        let mut spec = crate::npc::tests::tank(Default::default());
        spec.kind = m2_engine::vehicle::HELICOPTER.to_owned();
        spec.wheels.clear();
        spec.mass = 1500.0;
        spec.tuning.flight = Some(m2_engine::tuning::FlightTuning::DEFAULT);
        spec.tuning.flight_ai = spec.tuning.flight;
        let mut flights = Flights::default();
        flights.specs.insert(1, spec);
        let copter = Copter {
            model: Some(1),
            ..COPTER
        };
        let load = Load {
            guid: 3,
            model: None,
            leaves: Vec::new(),
            weight: None,
            health: None,
        };
        let (from, to) = (Vec3::Y * 40.0, Vec3::Z * 60.0);
        flights.start(copter, vec![load], from, to);
        flights.step(DT, &mut physics, &mut [], Vec3::ZERO);
        let heli = flights.flights[0].body.unwrap();
        let mut winches = crate::winches::Winches::default();
        let params = m2_engine::winch::WinchParams {
            length: 5.0,
            ..Default::default()
        };
        winches.add(heli, params, Vec3::ZERO);
        winches.set_state(heli, m2_engine::winch::WinchState::Deployed);
        winches.step(&mut physics, DT, &[]);
        let cargo = physics.add_vehicle(&box_spec(), Vec3::Y * 30.0, 0.0);
        let hooked = crate::winches::Cargo {
            id: crate::winches::Load::Vehicle(cargo),
            points: Vec::new(),
            carriable: true,
        };
        assert!(winches.attach_under(&mut physics, heli, &hooked));
        flights.cabled(3, cargo);
        flights.winch_lengths.insert(heli, (5.0, Vec3::ZERO));

        let data = m2_game::mission::GameData::default();
        let mut mission = m2_game::mission::Mission::new(data, "Mattias", [0.0; 3]).unwrap();
        mission.fly_deliveries();
        mission.set_winched(3, Some(COPTER.guid));
        let wait = r#"heard = 0
            Event.Create(Event.ObjectWinched, { 3, 0, "Detach" },
                function() heard = heard + 1 end, {})
            goal = "running"
            Ai.Goal({ AIGuid = 2, Goal = "Deliver", Location = { 0, 0, 60 },
                Callback = function(who, how) goal = how end })"#;
        mission.run(wait, "a delivery").unwrap();
        mission.tick(DT.into());

        // It comes off its cable on the way.
        winches.detach(&mut physics, heli);
        flights.set_cable_places(&physics);
        assert_eq!(flights.mind_winches(&winches).len(), 1);
        let mut released = Vec::new();
        for _ in 0..40 * 60 {
            released.extend(flights.step(DT, &mut physics, &mut [], Vec3::ZERO));
            flights.tell_slipped(&mut mission);
            // As the game does (`mission.rs`).
            for (pilot, done) in flights.take_picked() {
                mission.goal_ended(pilot, done);
            }
            physics.step(DT);
        }
        mission.tick(DT.into());
        assert_eq!(released, Vec::new(), "it let go of what it no longer had");
        let heard: i64 = mission.lua().globals().get("heard").unwrap();
        assert_eq!(heard, 1, "the scripts hear it came off, once");
        // The 360's task keeps running (2) on an empty cable (0x822AF900).
        // `Ai.Deliver` takes no callback (0x82311C50): a goal with one shows
        // what the game says of it.
        let goal: String = mission.lua().globals().get("goal").unwrap();
        assert_eq!(goal, "running", "1 done, 0 failed: a lost load is neither");
        let past = flights.flights.first().map(|f| f.at.z - to.z);
        assert!(past.is_none_or(|z| z > 20.0), "over its point: {past:?}");
    }

    // A pickup whose crate comes off as it rises is over and says so, once:
    // the 360's task ends with 3, done, once it held its load and its winch
    // holds nothing (0x822AFF88). Unsaid, its scripts wait for ever.
    #[test]
    fn a_pickup_whose_crate_comes_off_as_it_rises_is_over() {
        const DT: f32 = 1.0 / 60.0;
        const MODEL: u32 = 9;
        let mut physics = Physics::new();
        // Near under it: high up, the pickup would be done at once.
        physics.add_static(
            StaticKey::Cell(1),
            &CollisionShape::cuboid(Vec3::new(100.0, 1.0, 100.0)),
            Vec3::Y * 51.0,
            Quat::IDENTITY,
        );
        physics.step(DT);
        let mut spec = crate::npc::tests::tank(Default::default());
        spec.kind = m2_engine::vehicle::HELICOPTER.to_owned();
        spec.wheels.clear();
        spec.mass = 1500.0;
        spec.tuning.flight = Some(m2_engine::tuning::FlightTuning::DEFAULT);
        spec.tuning.flight_ai = spec.tuning.flight;
        let mut flights = Flights::default();
        flights.specs.insert(1, spec);
        let copter = Copter {
            model: Some(1),
            ..COPTER
        };
        let load = Load {
            guid: 3,
            model: Some(MODEL),
            leaves: Vec::new(),
            weight: None,
            health: None,
        };
        let from = Vec3::Y * 60.0;
        flights.pick_up(copter, load, from, Vec3::Y * 50.0, Quat::IDENTITY);
        let model = FlightModel {
            gpu: crate::npc::tests::empty_model(),
            rest: Vec::new(),
            rotors: Vec::new(),
        };
        flights.models.insert(MODEL, Some(model));
        flights.step(DT, &mut physics, &mut [], Vec3::ZERO);
        let heli = flights.flights[0].body.unwrap();
        let mut winches = crate::winches::Winches::default();
        let params = m2_engine::winch::WinchParams {
            length: 5.0,
            ..Default::default()
        };
        winches.add(heli, params, Vec3::ZERO);
        winches.set_state(heli, m2_engine::winch::WinchState::Deployed);
        winches.step(&mut physics, DT, &[]);
        let half = Vec3::splat(0.5);
        let piece = LoosePiece::block(None, Vec3::ZERO, half, 200.0);
        let under = Mat4::from_translation(from - Vec3::Y * 6.0);
        let body = physics.add_prop_body(&piece, under, false);
        assert!(winches.attach_body(&mut physics, heli, body, Vec3::Y * 0.5));
        flights.took(heli, 3, body);
        flights.winch_lengths.insert(heli, (5.0, Vec3::ZERO));
        flights.set_cable_places(&physics);
        assert!(flights.mind_winches(&winches).is_empty(), "held");
        flights.step(DT, &mut physics, &mut [], Vec3::ZERO);
        assert_eq!(flights.take_picked(), [], "rising");

        winches.detach(&mut physics, heli);
        flights.mind_winches(&winches);
        let mut ended = Vec::new();
        for _ in 0..60 {
            let released = flights.step(DT, &mut physics, &mut [], Vec3::ZERO);
            assert_eq!(released, Vec::new(), "no delivery's release");
            flights.mind_winches(&winches);
            ended.extend(flights.take_picked());
            physics.step(DT);
        }
        assert_eq!(ended, [(COPTER.pilot, true)]);
        assert_eq!(flights.slipped, [3], "the scripts hear it came off");
        assert!(flights.crates.iter().any(|c| c.guid == 3), "it falls");
        assert!(flights.flying(COPTER.pilot), "there to be sent home");
    }

    // The same for a delivery's crate, a loose body on the cable
    // (0x82195C30 takes either).
    #[test]
    fn a_crate_come_off_its_cable_has_no_line_to_its_helicopter() {
        const DT: f32 = 1.0 / 60.0;
        const MODEL: u32 = 9;
        let mut physics = Physics::new();
        let mut flights = Flights::default();
        let load = Load {
            guid: 3,
            model: Some(MODEL),
            leaves: Vec::new(),
            weight: None,
            health: None,
        };
        let from = Vec3::new(0.0, 60.0, 0.0);
        flights.start(COPTER, vec![load], from, Vec3::Z * 500.0);
        let model = FlightModel {
            gpu: crate::npc::tests::empty_model(),
            rest: Vec::new(),
            rotors: Vec::new(),
        };
        flights.models.insert(MODEL, Some(model));
        let heli = physics.add_vehicle(&box_spec(), from, 0.0);
        physics.hold_vehicle(heli, true);
        flights.flights[0].body = Some(heli);
        let mut winches = crate::winches::Winches::default();
        let params = m2_engine::winch::WinchParams {
            length: 5.0,
            ..Default::default()
        };
        winches.add(heli, params, Vec3::ZERO);
        winches.set_state(heli, m2_engine::winch::WinchState::Deployed);
        winches.step(&mut physics, DT, &[]);
        let half = Vec3::splat(0.5);
        let piece = m2_engine::physics::LoosePiece::block(None, Vec3::ZERO, half, 200.0);
        let under = Mat4::from_translation(from - Vec3::Y * 6.0);
        let body = physics.add_prop_body(&piece, under, false);
        assert!(winches.attach_body(&mut physics, heli, body, Vec3::Y * 0.5));
        flights.crate_cabled(3, body);
        let look = |flights: &mut Flights, physics: &Physics, winches: &_| {
            flights.set_cable_places(physics);
            let said = flights.mind_winches(winches).len();
            (flights.draw(&mut DrawQueue::new(), &[]).cables.len(), said)
        };
        assert_eq!(look(&mut flights, &physics, &winches), (1, 0), "hooked");
        // The helicopter thrown 40 m further off each step, faster than the
        // crate can follow: the winch lets it go after 0.2 s.
        for k in 1..=20 {
            let at = from + Vec3::X * (40.0 * k as f32);
            physics.place_vehicle(heli, at, Quat::IDENTITY);
            physics.step_frame(DT);
            winches.step(&mut physics, DT, &[]);
        }
        assert!(!winches.holds_body(heli, body), "the winch let it go");
        assert!(physics.debris_place(body).is_some(), "it is still there");
        assert_eq!(look(&mut flights, &physics, &winches), (0, 1));
        assert_eq!(look(&mut flights, &physics, &winches), (0, 0), "said once");
    }

    #[test]
    fn a_delivery_flies_in_lets_go_over_the_drop_point_and_leaves() {
        let mut physics = Physics::new();
        let mut flights = Flights::default();
        let to = Vec3::new(0.0, 0.0, 120.0);
        let load = Load {
            guid: 3,
            model: None,
            leaves: Vec::new(),
            weight: None,
            health: Some(SUPPLY_DROP_HP),
        };
        flights.start(COPTER, vec![load], Vec3::new(0.0, 60.0, 0.0), to);
        assert!(flights.flying(2));
        let dt = 1.0 / 60.0;
        let mut released = None;
        let mut lowest = f32::MAX;
        for k in 0..60 * 60 {
            let places = flights.places(&[]);
            if let (Some(c), Some(l)) = (
                places.iter().find(|p| p.0 == 1),
                places.iter().find(|p| p.0 == 3),
            ) {
                // The load hangs under it on the cable.
                assert!(
                    (c.1.y - l.1.y - CABLE - LOAD_HEIGHT).abs() < 0.5,
                    "{c:?} {l:?}"
                );
                lowest = lowest.min(l.1.y);
            }
            let r = flights.step(dt, &mut physics, &mut [], Vec3::ZERO);
            if let Some(r) = r.first() {
                released = Some((k as f32 * dt, r.clone()));
                break;
            }
        }
        let (when, r) = released.expect("let go");
        assert_eq!(r.pilot, 2);
        assert_eq!(r.to, to);
        // About 120 m at up to 25 m/s, slowing to a hover: well under a
        // minute, not at once.
        assert!((5.0..40.0).contains(&when), "let go after {when} s");
        // Its load let go 3 m over the drop point.
        assert!((lowest - DROP).abs() < 0.5, "lowest {lowest}");
        let copter = flights.places(&[])[0].1;
        assert!(copter.with_y(0.0).distance(to) < 1.0, "over {copter}");
        // Then it flies off and is gone.
        for _ in 0..(LEAVE_TIME as usize + 5) * 60 {
            flights.step(dt, &mut physics, &mut [], Vec3::ZERO);
        }
        assert!(!flights.flying(2));
    }

    #[test]
    fn a_landing_sets_down_on_its_pad_and_stays_until_sent_home() {
        let mut physics = Physics::new();
        let mut flights = Flights::default();
        let to = Vec3::new(0.0, -33.6, 120.0);
        flights.start(COPTER, Vec::new(), Vec3::new(0.0, 4.0, 0.0), to);
        flights.land(2);
        let dt = 1.0 / 60.0;
        for _ in 0..120 * 60 {
            flights.step(dt, &mut physics, &mut [], Vec3::ZERO);
        }
        // Down on the pad (not 8 m over it, where a delivery lets go),
        // and still there two minutes on.
        let copter = flights.places(&[])[0].1;
        assert!(copter.distance(to) < 0.5, "at {copter}");
        assert!(flights.flying(2));
        flights.send_home(2, Vec3::new(500.0, 0.0, 0.0));
        for _ in 0..(LEAVE_TIME as usize + 5) * 60 {
            flights.step(dt, &mut physics, &mut [], Vec3::ZERO);
        }
        assert!(!flights.flying(2));
    }

    /// A helicopter with six aboard is sent to land 80 m off, the ground
    /// all round its point sloping at `slope` radians, flown by its AI
    /// pilot; the scripts' callback has the six out unless it hears 0, as
    /// `MrxSoldierDelivery.AllOut` does. How often it ran, what it heard
    /// and how many it had out.
    fn soldiers_flown_onto(slope: f32) -> (i64, i64, i64) {
        const DT: f32 = 1.0 / 60.0;
        let to = Vec3::new(0.0, 0.0, 80.0);
        let mut physics = Physics::new();
        physics.add_static(
            StaticKey::Cell(1),
            // Thin: a search's ray starting inside it would read level.
            &CollisionShape::cuboid(Vec3::new(400.0, 0.1, 400.0)),
            to - Quat::from_rotation_x(slope) * Vec3::Y * 0.1,
            Quat::from_rotation_x(slope),
        );
        physics.step(DT);
        let mut spec = crate::npc::tests::tank(Default::default());
        spec.kind = m2_engine::vehicle::HELICOPTER.to_owned();
        spec.wheels.clear();
        spec.mass = 1500.0;
        spec.tuning.flight = Some(m2_engine::tuning::FlightTuning::DEFAULT);
        spec.tuning.flight_ai = spec.tuning.flight;
        let mut flights = Flights::default();
        flights.specs.insert(1, spec);
        let copter = Copter {
            model: Some(1),
            ..COPTER
        };
        flights.start(copter, Vec::new(), Vec3::new(0.0, 100.0, 0.0), to);
        flights.land(COPTER.pilot);

        let data = m2_game::mission::GameData::default();
        let mut mission = m2_game::mission::Mission::new(data, "Mattias", [0.0; 3]).unwrap();
        mission.fly_deliveries();
        let order = r#"runs, heard, out = 0, -1, 0
            Ai.Goal({ AIGuid = 2, Goal = "HeliLand", Location = { 0, 0, 80 },
                Callback = function(aboard, who, how)
                    runs, heard = runs + 1, how
                    if how ~= 0 then out = aboard end
                end,
                CallbackData = { 6 } })"#;
        mission.run(order, "a soldier delivery").unwrap();
        for _ in 0..100 * 60 {
            for r in flights.step(DT, &mut physics, &mut [], Vec3::ZERO) {
                r.tell(&mut mission);
            }
            physics.step(DT);
        }
        let of = |name: &str| mission.lua().globals().get(name).unwrap();
        (of("runs"), of("heard"), of("out"))
    }

    // AllCon050 (night of 2026-12-28): a soldier delivery's helicopter found
    // no landing spot, the scripts were told it had landed, and all six got
    // out 36 m up.
    #[test]
    fn a_landing_with_no_spot_fails_and_its_soldiers_stay_aboard() {
        assert_eq!(soldiers_flown_onto(0.0), (1, 1, 6), "on the level");
        assert_eq!(soldiers_flown_onto(0.8), (1, 0, 0), "on a steep slope");
    }

    // `MaintainRotorSpeed` reaches the flight by its pilot or by its
    // helicopter (a deploy names the vehicle), and a later goal without it
    // takes it back.
    #[test]
    fn a_kept_rotor_is_set_by_pilot_or_helicopter() {
        let mut flights = Flights::default();
        flights.start(COPTER, Vec::new(), Vec3::ZERO, Vec3::new(0.0, 0.0, 100.0));
        let (copter, pilot) = (flights.flights[0].copter, flights.flights[0].pilot);
        assert!(!flights.flights[0].keep_rotor);
        flights.keep_rotor(copter, true);
        assert!(flights.flights[0].keep_rotor);
        flights.keep_rotor(pilot, false);
        assert!(!flights.flights[0].keep_rotor);
        flights.keep_rotor(pilot, true);
        assert!(flights.flights[0].keep_rotor);
        flights.keep_rotor(0x1234, false);
        assert!(flights.flights[0].keep_rotor, "another's goal");
    }

    #[test]
    fn a_crate_down_breaks_open_to_a_blow_or_a_blast() {
        let mut physics = Physics::new();
        let floor = CollisionShape::cuboid(Vec3::new(500.0, 1.0, 500.0));
        physics.add_static(
            StaticKey::Cell(1),
            &floor,
            Vec3::new(0.0, -1.0, 0.0),
            Quat::IDENTITY,
        );
        physics.step(1.0 / 60.0);
        let mut flights = Flights::default();
        let crates = [3, 4].map(|guid| Load {
            guid,
            model: Some(99),
            leaves: Vec::new(),
            weight: None,
            health: Some(SUPPLY_DROP_HP),
        });
        flights.start(
            COPTER,
            crates.to_vec(),
            Vec3::new(0.0, 30.0, 0.0),
            Vec3::new(0.0, 0.0, 60.0),
        );
        for _ in 0..60 * 60 {
            flights.step(1.0 / 60.0, &mut physics, &mut [], Vec3::ZERO);
            if flights.crates_standing().count() == 2 {
                break;
            }
        }
        assert_eq!(flights.crates_standing().count(), 2, "both down");
        let hit = |damage| Strike {
            at: Vec3::ZERO,
            damage,
            key: Some(StaticKey::Entity(3)),
            round: 0.0,
            kind: 0,
            hers: true,
        };
        // A round chips it; a bash breaks it open.
        assert!(flights.strike(&mut physics, &[hit(34.0)], &[]).is_empty());
        let broke = flights.strike(&mut physics, &[hit(100.0)], &[]);
        assert_eq!(broke.iter().map(|b| b.0).collect::<Vec<_>>(), [3]);
        assert!(flights.crate_standing(3).is_none());
        // A blast beside the other.
        let (at, _) = flights.crate_standing(4).expect("still whole");
        let broke = flights.strike(&mut physics, &[], &[at + Vec3::X * 3.0]);
        assert_eq!(broke.iter().map(|b| b.0).collect::<Vec<_>>(), [4]);
        assert_eq!(flights.take_broken().len(), 2);
        assert!(flights.take_broken().is_empty());
    }

    // A crate let go off a cable is a body until it settles; one that never
    // does (floating in the shallows, VzaCon001's weapon drop) still breaks
    // open to her blow, as the 360's bash deals its cell to whatever its
    // box finds (0x8222A828 -> 0x8222B2E8). A blow beside it misses.
    #[test]
    fn a_crate_still_a_body_breaks_open_to_a_blow_on_it() {
        let mut physics = Physics::new();
        let piece = m2_engine::physics::LoosePiece::block(None, Vec3::ZERO, Vec3::splat(0.5), 80.0);
        let id = physics.add_cargo(&piece, Mat4::from_translation(Vec3::new(0.0, 5.0, 0.0)));
        let mut flights = Flights::default();
        flights.crates.push(Crate {
            guid: 7,
            model: 99,
            at: Vec3::new(0.0, 5.0, 0.0),
            yaw: 0.0,
            turn: Quat::IDENTITY,
            falling: Some(0.0),
            body: Some(id),
            still: 0.0,
            cabled: true,
            hp: SUPPLY_DROP_HP,
            broken: false,
            leaves: Vec::new(),
        });
        let blow = |at: Vec3| Strike {
            at,
            damage: SUPPLY_DROP_HP,
            key: None,
            round: 0.0,
            kind: 0,
            hers: true,
        };
        let missed = flights.strike(&mut physics, &[blow(Vec3::new(4.0, 5.0, 0.0))], &[]);
        assert!(missed.is_empty(), "a blow 4 m off");
        let broke = flights.strike(&mut physics, &[blow(Vec3::new(0.5, 5.0, 0.0))], &[]);
        assert_eq!(broke.iter().map(|b| b.0).collect::<Vec<_>>(), [7]);
        assert!(physics.debris_place(id).is_none(), "its body goes");
    }

    #[test]
    fn a_crate_let_go_lands_on_the_ground_not_on_what_hovers_over_it() {
        let mut physics = Physics::new();
        let floor = CollisionShape::cuboid(Vec3::new(500.0, 1.0, 500.0));
        physics.add_static(
            StaticKey::Cell(1),
            &floor,
            Vec3::new(0.0, -1.0, 0.0),
            Quat::IDENTITY,
        );
        physics.step(1.0 / 60.0);
        let mut flights = Flights::default();
        let to = Vec3::new(0.0, 0.0, 60.0);
        let load = Load {
            guid: 3,
            model: Some(99),
            leaves: Vec::new(),
            weight: None,
            health: Some(SUPPLY_DROP_HP),
        };
        flights.start(COPTER, vec![load], Vec3::new(0.0, 30.0, 0.0), to);
        let dt = 1.0 / 60.0;
        let mut overhead = false;
        for _ in 0..60 * 60 {
            let released = !flights
                .step(dt, &mut physics, &mut [], Vec3::ZERO)
                .is_empty();
            if released && !overhead {
                // The helicopter (here a slab) still over the crate it let
                // go, 8 to 9 m up.
                let hull = CollisionShape::cuboid(Vec3::new(3.0, 0.5, 3.0));
                physics.add_static(
                    StaticKey::Cell(2),
                    &hull,
                    to + Vec3::Y * 8.5,
                    Quat::IDENTITY,
                );
                physics.step(dt);
                overhead = true;
            }
            if flights.crate_standing(3).is_some() {
                break;
            }
        }
        assert!(overhead, "let go");
        // Down on the floor (y 0) where it fell, not up on the hull.
        let at = flights
            .crates
            .iter()
            .find(|c| c.guid == 3)
            .expect("down")
            .at;
        assert!(at.y.abs() < 0.05, "stands at {at}");
        assert!(at.with_y(0.0).distance(to) < 1.0, "{at}");
    }

    #[test]
    fn a_crate_falling_meets_the_first_thing_under_it() {
        let mut physics = Physics::new();
        let slab = CollisionShape::cuboid(Vec3::new(5.0, 0.5, 5.0));
        // Ground with its top at y 0, and something over it from y 8 to 9.
        physics.add_static(StaticKey::Cell(1), &slab, Vec3::Y * -0.5, Quat::IDENTITY);
        physics.add_static(StaticKey::Cell(2), &slab, Vec3::Y * 8.5, Quat::IDENTITY);
        physics.step(1.0 / 60.0);
        let at = |y| floor_under(&physics, Vec3::new(0.0, y, 0.0), 0.1);
        // 0.5 m over the ground: the ground, not the slab 8 m over it.
        assert!((at(0.5).expect("ground") - 0.0).abs() < 1e-3);
        // Nothing within reach yet, high in the air.
        assert_eq!(at(5.0), None);
        // Over the slab, it lands on the slab.
        assert!((at(9.3).expect("slab") - 9.0).abs() < 1e-3);
    }

    // A crate let go from its cable falls as its own body (0x82195C30
    // took it as one) and is down where it comes to rest; then it stands,
    // to be broken open, its body gone.
    #[test]
    fn a_crate_let_go_from_its_cable_falls_as_a_body_and_lands() {
        let mut physics = Physics::new();
        let slab = CollisionShape::cuboid(Vec3::new(20.0, 0.5, 20.0));
        physics.add_static(StaticKey::Cell(1), &slab, Vec3::Y * -0.5, Quat::IDENTITY);
        let (lo, hi) = (Vec3::new(-0.6, 0.0, -0.6), Vec3::new(0.6, 1.0, 0.6));
        let id = physics.add_prop_body(
            &crate_piece(lo, hi, Some((150.0, 1.0))),
            Mat4::from_translation(Vec3::new(0.0, 12.0, 0.0)),
            false,
        );
        let mut flights = Flights::default();
        flights.crates.push(Crate {
            guid: 9,
            model: 1,
            at: Vec3::new(0.0, 12.0, 0.0),
            yaw: 0.0,
            turn: Quat::IDENTITY,
            falling: Some(0.0),
            body: Some(id),
            still: 0.0,
            cabled: true,
            hp: SUPPLY_DROP_HP,
            broken: false,
            leaves: Vec::new(),
        });
        let dt = 1.0 / 60.0;
        // Falling, it is where its body is.
        for _ in 0..30 {
            physics.step(dt);
            flights.step(dt, &mut physics, &mut [], Vec3::ZERO);
        }
        let c = &flights.crates[0];
        assert!(
            c.falling.is_some() && c.at.y < 11.0 && c.at.y > 5.0,
            "{:?}",
            c.at
        );
        for _ in 0..600 {
            physics.step(dt);
            flights.step(dt, &mut physics, &mut [], Vec3::ZERO);
        }
        let c = &flights.crates[0];
        assert!(c.falling.is_none() && c.body.is_none(), "down");
        assert!(c.at.y.abs() < 0.2, "on the ground: {:?}", c.at);
        assert_eq!(physics.debris_place(id), None, "its body gone");
        assert_eq!(flights.crates_standing().collect::<Vec<_>>(), vec![9]);
    }

    // With no connect point read, a crate hangs by the middle of its box's
    // top (0x82197C28 for a box); its weight is its template's, else
    // CRATE_KG.
    #[test]
    fn a_crate_hangs_by_its_top_and_weighs_its_template_s_weight() {
        let (lo, hi) = (Vec3::new(-1.0, 0.0, -0.5), Vec3::new(1.0, 1.2, 0.7));
        assert!(crate_hook(lo, hi).distance(Vec3::new(0.0, 1.2, 0.1)) < 1e-6);
        assert_eq!(crate_piece(lo, hi, Some((80.0, 1.0))).mass, 80.0);
        assert_eq!(crate_piece(lo, hi, None).mass, CRATE_KG);
    }

    #[test]
    fn a_weapon_left_on_the_ground_lies_down() {
        // Modelled barrel up, as held: 1 m tall, 0.2 wide, 0.4 deep.
        let gun = (Vec3::new(-0.1, -0.3, -0.2), Vec3::new(0.1, 0.7, 0.2));
        let m = lying(gun, 0.0, Vec3::new(5.0, 2.0, 0.0));
        let corners: Vec<Vec3> = (0..8)
            .map(|i| {
                m.transform_point3(Vec3::new(
                    if i & 1 == 0 { gun.0.x } else { gun.1.x },
                    if i & 2 == 0 { gun.0.y } else { gun.1.y },
                    if i & 4 == 0 { gun.0.z } else { gun.1.z },
                ))
            })
            .collect();
        let low = corners.iter().map(|c| c.y).fold(f32::INFINITY, f32::min);
        let high = corners
            .iter()
            .map(|c| c.y)
            .fold(f32::NEG_INFINITY, f32::max);
        // On its side, resting on the ground: as tall as it was wide.
        assert!((low - 2.0).abs() < 1e-5, "{low}");
        assert!((high - 2.2).abs() < 1e-5, "{high}");
        // A box wider than tall stands as it is, on the ground.
        let crate_box = (Vec3::new(-0.5, 0.0, -0.5), Vec3::new(0.5, 0.6, 0.5));
        let m = lying(crate_box, 0.0, Vec3::ZERO);
        assert_eq!(
            m.transform_point3(Vec3::new(0.5, 0.6, 0.5)),
            Vec3::new(0.5, 0.6, 0.5)
        );
    }

    #[test]
    fn the_ammunition_box_and_health_pack_lie_on_their_sides() {
        // Height lying, as `lying` puts each down.
        let height = |b: (Vec3, Vec3)| {
            let (lo, hi) = world_box(lying(b, 0.7, Vec3::ZERO), b);
            assert!(lo.y.abs() < 1e-5, "resting on the ground: {lo}");
            hi.y
        };
        // `global_pickup_ammo`: 0.6 x 0.4 x 0.3, modelled 0.4 tall.
        let ammo = (Vec3::new(-0.3, 0.0, -0.15), Vec3::new(0.3, 0.4, 0.15));
        assert!((height(ammo) - 0.3).abs() < 1e-5);
        // `global_pickup_health`: 0.3 x 0.5 x 0.2.
        let health = (Vec3::new(-0.15, 0.05, -0.1), Vec3::new(0.15, 0.55, 0.1));
        assert!((height(health) - 0.2).abs() < 1e-5);
    }

    /// A floor, and a gun (`Assault Rifle`) and an ammunition box lying on
    /// it, the gun at the origin.
    fn lying_by_a_blast() -> (Physics, Flights) {
        let mut physics = Physics::new();
        let floor = CollisionShape::cuboid(Vec3::new(500.0, 1.0, 500.0));
        physics.add_static(
            StaticKey::Cell(1),
            &floor,
            Vec3::new(0.0, -1.0, 0.0),
            Quat::IDENTITY,
        );
        physics.step(1.0 / 60.0);
        let mut flights = Flights::default();
        flights.set_box(1, (Vec3::new(-0.05, -0.3, -0.1), Vec3::new(0.05, 0.7, 0.1)));
        flights.set_box(2, (Vec3::new(-0.3, 0.0, -0.15), Vec3::new(0.3, 0.4, 0.15)));
        for (template, model, at) in [(0x8000_436f, 1, Vec3::ZERO), (0x8000_a286, 2, Vec3::X)] {
            flights.leave(Pickup {
                from: 7,
                what: Leaves {
                    template,
                    model: Some(model),
                    reach: 1.0,
                    ..Leaves::default()
                },
                at,
                yaw: 0.0,
            });
        }
        (physics, flights)
    }

    /// The gun weighs 50 kg, pulled 1.5 times (its `_PropPhysics` and
    /// gravity scale); the box isn't a physics prop.
    fn weigh(t: u32) -> Option<(f32, f32)> {
        (t == 0x8000_436f).then_some((50.0, 1.5))
    }

    #[test]
    fn a_blast_throws_a_gun_lying_by_it_and_it_comes_to_rest_to_be_taken() {
        let (mut physics, mut flights) = lying_by_a_blast();
        let gun = (7, 0x8000_436f);
        let thrown =
            |_: Vec3, _: Vec3, _: f32| (Vec3::new(6.0, 5.0, 0.0), Vec3::new(0.0, 0.0, 3.0));
        let threw = flights.blow(
            &mut physics,
            &[Vec3::new(-2.0, 0.0, 0.0)],
            9.0,
            weigh,
            thrown,
        );
        // The gun, not the box.
        assert_eq!(threw, 1);
        assert!(flights.in_flight(&physics, gun));
        let dt = 1.0 / 60.0;
        let mut highest = 0.0f32;
        for _ in 0..60 * 6 {
            physics.step(dt);
            flights.step(dt, &mut physics, &mut [], Vec3::ZERO);
            let p = flights.pickups().iter().find(|p| p.key() == gun).unwrap();
            highest = highest.max(p.at.y);
        }
        assert!(!flights.in_flight(&physics, gun), "at rest after 6 s");
        let p = *flights.pickups().iter().find(|p| p.key() == gun).unwrap();
        // Up in the air on the way (5 m/s up, 1.5 g: its middle about
        // 0.85 m, less the air's drag; its lowest corner, turning, less),
        // down well off where it lay, on the floor.
        assert!(highest > 0.3, "rose {highest}");
        assert!(p.at.x > 2.0, "landed at {}", p.at);
        assert!(p.at.y.abs() < 0.1, "on the floor: {}", p.at);
        // The box lies where it was.
        let ammo = flights
            .pickups()
            .iter()
            .find(|p| p.what.model == Some(2))
            .unwrap();
        assert_eq!(ammo.at, Vec3::X);
        // Taken, its body goes.
        assert!(flights.take(gun).is_some());
        flights.step(dt, &mut physics, &mut [], Vec3::ZERO);
        assert!(flights.tumbling.is_empty() && flights.gone_bodies.is_empty());
    }

    #[test]
    fn a_vehicle_on_the_move_throws_a_gun_in_its_way() {
        let (mut physics, mut flights) = lying_by_a_blast();
        // A jeep's box over the gun, facing +x.
        let jeep = (Vec3::new(-1.0, 0.0, -2.0), Vec3::new(1.0, 1.8, 2.0));
        let place = Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let flung = |v: Vec3, m: f32, kg: f32| (v * (m / (m + kg)) + Vec3::Y, Vec3::ZERO);
        // Standing: nothing.
        let still = (place, jeep, Vec3::ZERO, 1500.0);
        assert_eq!(flights.run_over(&mut physics, still, weigh, flung), 0);
        // At 8 m/s: the gun goes, ahead of it; the box (not a physics
        // prop) stays.
        let going = (place, jeep, Vec3::new(8.0, 0.0, 0.0), 1500.0);
        assert_eq!(flights.run_over(&mut physics, going, weigh, flung), 1);
        // In flight, it isn't thrown again.
        assert_eq!(flights.run_over(&mut physics, going, weigh, flung), 0);
        let (_, v) = physics_velocity(&physics, &flights, (7, 0x8000_436f));
        assert!(v.x > 7.0, "flung at {v}");
    }

    fn physics_velocity(physics: &Physics, flights: &Flights, key: (u32, u32)) -> (Vec3, Vec3) {
        let (id, _) = flights.tumbling[&key];
        let (v, spin) = physics.debris_velocity(id).unwrap();
        (spin, v)
    }

    #[test]
    fn a_crate_broken_open_leaves_what_she_takes_within_its_reach() {
        let mut physics = Physics::new();
        let floor = CollisionShape::cuboid(Vec3::new(500.0, 1.0, 500.0));
        physics.add_static(
            StaticKey::Cell(1),
            &floor,
            Vec3::new(0.0, -1.0, 0.0),
            Quat::IDENTITY,
        );
        physics.step(1.0 / 60.0);
        // The first contract's: a grenade launcher (not one of hers) and
        // rockets for her RPG.
        let launcher = Leaves {
            template: 0x8000_6ea4,
            model: Some(97),
            reach: 1.0,
            weapon: Some(Weapon::GrenadeLauncher),
            gives: Some((Weapon::GrenadeLauncher, 18)),
            ..Leaves::default()
        };
        let rockets = Leaves {
            template: 0x8000_56dc,
            model: Some(98),
            reach: 1.0,
            weapon: None,
            ..Leaves::default()
        };
        let mut flights = Flights::default();
        let load = Load {
            guid: 3,
            model: Some(99),
            leaves: vec![launcher, rockets],
            weight: None,
            health: Some(SUPPLY_DROP_HP),
        };
        flights.start(
            COPTER,
            vec![load],
            Vec3::new(0.0, 30.0, 0.0),
            Vec3::new(0.0, 0.0, 60.0),
        );
        // What it holds is loaded with it.
        let mut wanted = flights.take_wanted();
        wanted.sort_unstable();
        assert_eq!(wanted, [97, 98, 99]);
        for _ in 0..60 * 60 {
            flights.step(1.0 / 60.0, &mut physics, &mut [], Vec3::ZERO);
            if flights.crates_standing().count() == 1 {
                break;
            }
        }
        let (middle, _) = flights.crate_standing(3).expect("down");
        assert!(flights.pickups().is_empty(), "nothing until it breaks");
        let blow = Strike {
            at: middle,
            damage: 100.0,
            key: Some(StaticKey::Entity(3)),
            round: 0.0,
            kind: 0,
            hers: true,
        };
        flights.strike(&mut physics, &[blow], &[]);
        let [first, lying] = flights.pickups() else {
            panic!("it left two pickups: {:?}", flights.pickups());
        };
        let (first, lying) = (*first, *lying);
        assert_eq!((first.from, first.what), (3, launcher));
        assert_eq!((lying.from, lying.what), (3, rockets));
        // Side by side where it stood, not one in the other.
        let apart = first.at.distance(lying.at);
        assert!((apart - LEFT_APART).abs() < 1e-4, "{apart}");
        let between = (first.at + lying.at) * 0.5;
        let stood = flights.crates.iter().find(|c| c.guid == 3).unwrap().at;
        assert!(between.distance(stood) < 1e-4);
        // The rockets lie on the launcher's +x side (the crate is turned
        // by the helicopter's heading), so stand past them on that side:
        // not from 1.5 m off, nor from a roof over them.
        let out = (lying.at - first.at).normalize();
        let at = lying.at;
        assert_eq!(flights.take_within(at + out * 1.5), None);
        assert_eq!(flights.take_within(at + Vec3::Y * 5.0), None);
        // From 0.8 m off, standing a step lower: the rockets, the nearer.
        let near = at + out * 0.3 - Vec3::Y * 0.3;
        assert_eq!(flights.within(near), Some(&lying));
        assert_eq!(flights.take_within(near), Some(lying));
        assert_eq!(flights.pickups(), [first]);
        // Where they lay, the launcher is within reach.
        assert_eq!(flights.take_within(at), Some(first));
        assert!(flights.pickups().is_empty());
        // What she leaves for it lies to be taken back, its model asked
        // for.
        let rpg = Pickup {
            from: 0,
            what: Leaves {
                template: 0x8000_437b,
                model: Some(96),
                reach: 1.0,
                weapon: Some(Weapon::Rpg),
                gives: Some((Weapon::Rpg, 0)),
                ..Leaves::default()
            },
            at,
            yaw: 0.0,
        };
        flights.leave(rpg);
        assert_eq!(flights.take_wanted(), [96]);
        assert_eq!(flights.take_within(at), Some(rpg));
    }

    // A soldier's grenade and gun lie on one spot: the nearest-first pick
    // gives the grenade, which came first; ranked, the gun she would
    // take comes ahead of it, whatever lies nearer.
    #[test]
    fn what_she_would_take_comes_ahead_of_what_she_would_leave() {
        let mut flights = Flights::default();
        let at = Vec3::new(10.0, 0.1, 10.0);
        let lying = |from, template| Pickup {
            from,
            what: Leaves {
                template,
                reach: 1.5,
                ..Leaves::default()
            },
            at,
            yaw: 0.0,
        };
        let (grenade, pistol) = (lying(1, 0x8000_8a0b), lying(2, 0x8000_6b59));
        flights.leave(grenade);
        flights.leave(pistol);
        let her = at + Vec3::X * 0.5;
        assert_eq!(flights.within(her), Some(&grenade));
        let rank = |p: &Pickup| u8::from(p.what.template == 0x8000_8a0b);
        assert_eq!(flights.within_by(her, None, rank), Some(&pistol));
        // Of two she would take, the first in the store's order, not the
        // nearer (0x8228F450).
        let mut near = lying(3, 0x8000_6b59);
        near.at = at + Vec3::X * 0.4;
        flights.leave(near);
        assert_eq!(flights.within_by(her, None, rank), Some(&pistol));
        assert_eq!(flights.take(pistol.key()), Some(pistol));
        assert_eq!(flights.take(pistol.key()), None);
        // Those out of reach aren't ranked at all (playtest 7: ranking
        // all 800 of the island's every tick ran play at 1 fps).
        for i in 0..800 {
            let mut far = lying(100 + i, 0x8000_6b59);
            far.at = at + Vec3::X * (50.0 + i as f32);
            flights.leave(far);
        }
        let ranked = std::cell::Cell::new(0);
        let counting = |p: &Pickup| {
            ranked.set(ranked.get() + 1);
            rank(p)
        };
        assert_eq!(flights.within_by(her, None, counting), Some(&near));
        assert_eq!(ranked.get(), 2, "the grenade and the near one");
    }

    // Her reach is 3D, at least 1 m (0x82440CB8): a `Radius` 0.5 pickup
    // 0.6 m out and 0.6 m up (0.85 m) is in it; 0.8 m out and 0.8 m up
    // (1.13 m) is not, though the old flat test (0.8 m across, 2 m band)
    // took a `Radius` 1 one there. In a vehicle her reach grows by half
    // its bounds' diagonal.
    #[test]
    fn her_reach_is_3d_and_at_least_a_metre() {
        assert!(in_reach(Vec3::new(0.6, 0.6, 0.0), 0.5, None));
        assert!(!in_reach(Vec3::new(0.8, 0.8, 0.0), 0.5, None));
        assert!(!in_reach(Vec3::new(0.8, 1.5, 0.0), 1.0, None));
        assert!(in_reach(Vec3::new(0.0, 0.0, 0.99), 0.2, None));
        assert!(!in_reach(Vec3::new(0.0, 0.0, 1.01), 0.2, None));
        // A 4 x 2 x 6 m car: half its diagonal is 3.74 m; a `Radius` 1
        // pickup 3.8 m off is in reach (under sqrt(1 + 14) = 3.87 m).
        let diagonal = Vec3::new(4.0, 2.0, 6.0).length();
        assert!(in_reach(Vec3::X * 3.8, 1.0, Some(diagonal)));
        assert!(!in_reach(Vec3::X * 3.9, 1.0, Some(diagonal)));
        // At most 16 are in reach at once, in the store's order.
        let mut flights = Flights::default();
        for i in 0..20 {
            flights.leave(Pickup {
                from: i,
                what: Leaves {
                    template: 7,
                    reach: 1.0,
                    ..Leaves::default()
                },
                at: Vec3::ZERO,
                yaw: 0.0,
            });
        }
        let seen = std::cell::Cell::new(0);
        let first = flights.within_by(Vec3::ZERO, None, |_| {
            seen.set(seen.get() + 1);
            0
        });
        assert_eq!(first.map(|p| p.from), Some(0));
        assert_eq!(seen.get(), MOST_IN_REACH);
    }

    // The play test reads the goal, the heading and the stick from it.
    #[test]
    fn a_delivery_s_line_has_its_goal_heading_and_stick() {
        let mut pilot = HeliPilot::new(
            PilotTuning::DEFAULT,
            &m2_engine::tuning::FlightTuning::DEFAULT,
        );
        let turn = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        pilot.sense(Vec3::new(1.0, 20.0, 2.0), turn, Vec3::ZERO, Some(0.0), 0.1);
        let stick = PilotStick {
            yaw: -0.75,
            ..PilotStick::default()
        };
        let line = way_line(
            7,
            pilot.at,
            3.0,
            Vec3::ZERO,
            Vec3::new(1.0, 0.0, 12.0),
            false,
            &pilot,
            stick,
        );
        assert!(line.starts_with("delivery: 7 at "), "{line}");
        for part in [
            "10.0 m across from [1.0, 0.0, 12.0]",
            "careless false, heading 90, stick PilotStick",
            "yaw: -0.75",
        ] {
            assert!(line.contains(part), "{part}: {line}");
        }
    }

    #[test]
    fn it_flies_over_the_ground_on_its_way() {
        let mut physics = Physics::new();
        // A 40 m hill halfway, under its way in.
        let hill = m2_engine::CollisionShape::mesh(
            &[
                Vec3::new(-50.0, 40.0, 40.0),
                Vec3::new(50.0, 40.0, 40.0),
                Vec3::new(50.0, 40.0, 80.0),
                Vec3::new(-50.0, 40.0, 80.0),
            ],
            &[[0, 2, 1], [0, 3, 2]],
        )
        .unwrap();
        physics.add_static(
            m2_engine::StaticKey::Cell(1),
            &hill,
            Vec3::ZERO,
            Quat::IDENTITY,
        );
        physics.step(1.0 / 60.0);
        let mut flights = Flights::default();
        let load = Load {
            guid: 3,
            model: None,
            leaves: Vec::new(),
            weight: None,
            health: Some(SUPPLY_DROP_HP),
        };
        flights.start(
            COPTER,
            vec![load],
            Vec3::new(0.0, 45.0, 0.0),
            Vec3::new(0.0, 0.0, 200.0),
        );
        let mut lowest_over_hill = f32::MAX;
        for _ in 0..60 * 60 {
            if let Some(l) = flights.places(&[]).iter().find(|p| p.0 == 3)
                && (40.0..80.0).contains(&l.1.z)
            {
                lowest_over_hill = lowest_over_hill.min(l.1.y);
            }
            if !flights
                .step(1.0 / 60.0, &mut physics, &mut [], Vec3::ZERO)
                .is_empty()
            {
                break;
            }
        }
        assert!(
            lowest_over_hill > 40.0 + 5.0,
            "load at {lowest_over_hill} over the hill"
        );
    }
}
