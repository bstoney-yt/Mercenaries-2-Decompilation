//! A pursuit's cars: the ones its faction's pursuit lists send after her
//! by road ([`m2_engine::road_ring`]), driven at her by the 360's AI
//! driver ([`m2_engine::car_driver`]) with their gunners firing on her.
//!
//! From the 360 code:
//! - The pursuit tick (0x822371F8) sends a kind of unit while its count
//!   for her state and the level (the `e480240b` table) is above those
//!   of that kind out, and the kind's gate is shut: after each one sent
//!   the kind waits 5 s (0x82239AD0 sets 5; 0x82238020 counts it down a
//!   whole second at a time).
//! - Cars come in only while she is in a tank, by a road or driving one
//!   (0x822387C0, her states 1, 4 and 5): from behind her (60 m back by
//!   road) with a chance of 0.75 in a tank, 0.5 by a road and 0.25
//!   driving, else from ahead (130 m on); none where her road reaches no
//!   such point.
//! - A car's driver with no gun of his own pursues her (`CarPursue`,
//!   0x822ADE08); its gunners fire their seats' guns at her by the AI's
//!   fire control (`TurretAttack` 0x822B7C10 -> 0x822C95D8 ->
//!   0x822F0098: [`Combat::crews_fire`](crate::combat::Combat), which is
//!   told of her by [`Ask`]).
//!
//! - A driver with a gun of his own, or the driver of a car labelled
//!   `Apc` with a crew (its gunners here), runs `CarAttack` instead
//!   ([`m2_engine::car_attack`], 0x822ACB28), moving and turning by what
//!   each gunner's fire control reports
//!   ([`m2_engine::gunner_aim::Report`]), her line checked by a ray
//!   (0x82166958 sweeps a box). A gunner too far, too near or unable to
//!   bear does not fire (0x822C95D8 ends short of it).
//!
//! - Tanks come from ahead (0x8223A410 -> 0x8223A0A8) while she is in a
//!   tank or driving, each run by `TankAttack`
//!   ([`m2_engine::tank_attack`], 0x822B6508), firing its own gun.
//!
//! - Boats come over the water (0x82239FC8 -> 0x82238E88) while she is in
//!   a boat, off the roads or stopped, each run by `BoatAttack`
//!   ([`m2_engine::boat_attack`], 0x822A9750).
//!
//! Not yet: men are not sent (no faction's table asks for any). Inferred: how long a gunner has
//! gone without seeing her is the time since his sight lines were last
//! clear (the 360 keeps it in her record, +0x8C); car and tank drivers
//! read the same time ([`driver_sight`]). Where the record
//! puts her while she is unsensed is [`TargetRecord`]'s
//! ([`m2_engine::target_record`]). Inferred: the gunners aim at her where she is (0x822C95D8's lead
//! and line-of-fire checks are not ported); the 360 thinks at its own
//! rate (not traced), the alpha every step.
//!
//! From the 360 code: each pursuit tick, a car or tank more than 200 m
//! from her, or a boat more than 400 m, is taken off the pursuit and
//! removed (`Pursuer_CheckRange` 0x82236588,
//! [`m2_engine::pursuit_units`]). The leash is run whether a pursuit is
//! under way or not (0x822371F8 calls the check each tick its units'
//! resources are in), so it is also what takes them out of play once the
//! pursuit is over. Those she put out of a pursuit's car or tank wait on
//! foot, and go unseen past 100 m (`PursuitWaiting_Prune` 0x82236D40,
//! [`crate::npc::People::prune_waiting`]). Invented: once the pursuit is over a car stops
//! (0x822AA568).

use std::collections::HashSet;

use m2_engine::Physics;
use m2_engine::boat_attack::{self, BoatAttack};
use m2_engine::car_attack::{self, AttackWorld, CarAttack, Rider, Sight};
use m2_engine::car_driver::{self, CarDriver, CarInputs, CarState, Quarry};
use m2_engine::gunner_aim::{self, Report};
use m2_engine::path_follower::{self, Follower};
use m2_engine::path_search::{self, PathWorld};
use m2_engine::physics::StaticKey;
use m2_engine::road_ring::{self, Arrival, Flood, RoadNet};
use m2_engine::tank_attack::{Hull, TankAttack};
use m2_engine::target_record::TargetRecord;
use m2_math::glam::{Mat4, Quat, Vec3};

use crate::reinforce::Standing;
use crate::scene::ParkedVehicle;

/// A gunner a pursuit has at her this frame: his fire control's tests are
/// met (in reach, able to bear, a sight line clear). It fires no gun: whoever
/// sits at it does ([`crate::combat::Combat::ask_guns`]), and nobody there,
/// nothing is fired.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ask {
    /// The vehicle (in the scene's) and the seat (of
    /// [`crate::combat::armed_seats`]: 0 the driver's).
    pub vehicle: usize,
    pub seat: usize,
    /// Her velocity, and what he has seen of it
    /// ([`m2_engine::gunner_aim::Watch`]).
    pub velocity: Vec3,
    pub watched: Vec3,
}

/// What gives the `AiHintNode` points of a static ([`crate::path_hints`]).
pub type Hints<'a> = &'a dyn Fn(StaticKey) -> Vec<(u32, Vec3)>;

/// The entities the pursuit's cars are placed as (their own range).
pub const FIRST_ENTITY: u32 = 0xfc00_0000;

/// Seconds a kind waits after one is sent (0x82239AD0's 5).
const GATE: u32 = 5;

/// The reach its driver gives a vehicle's path follower this think: a
/// tank's (0x822B5B98) or a car's (0x822AC008), from its box's width and
/// its speed along its heading ([`m2_engine::path_follower`]).
pub(crate) fn follow_reach(spec: &m2_engine::vehicle::VehicleSpec, car: &CarState) -> f32 {
    let width = spec.bounds.1.x - spec.bounds.0.x;
    if spec.tracked {
        path_follower::tank_reach(width, car.speed())
    } else {
        path_follower::car_reach(width, car.speed(), path_follower::CAR_MOST)
    }
}

/// What `CarAttack` asks of the world, from the alpha's physics.
struct Look<'a> {
    physics: &'a Physics,
    rng: &'a mut u32,
    car: m2_engine::physics::VehicleId,
    /// Its nose, metres ahead of its origin.
    nose: f32,
    /// Its tail, metres behind its origin.
    tail: f32,
    /// Its size for a path search, its way found (with the goal it was
    /// found for), and its path follower with its reach and window
    /// ([`m2_engine::path_follower`]) and the think's seconds.
    size: path_search::Size,
    route: &'a mut Option<(Vec3, Option<path_search::Way>)>,
    follower: &'a mut Follower,
    reach: f32,
    window: f32,
    dt: f32,
    /// The `AiHintNode` points of what a search meets ([`crate::path_hints`]).
    hints: Hints<'a>,
    /// The people in the world's queries ([`Pursuers::people`]): its look
    /// ahead meets them ([`m2_engine::gunner_aim::people_in_sweep`]).
    people: &'a [m2_engine::gunner_aim::PersonBody],
}

/// A path search's world: the alpha's physics, passing through the car
/// searching.
struct Ground<'a> {
    physics: &'a Physics,
    car: m2_engine::physics::VehicleId,
    hints: Hints<'a>,
    sweeps: usize,
    ground_hits: usize,
    body_hits: usize,
}

/// A way for `car`, of `size`, from `from` to `goal`, if its search finds
/// one.
pub fn way_for(
    physics: &Physics,
    car: m2_engine::physics::VehicleId,
    hints: Hints<'_>,
    size: path_search::Size,
    from: Vec3,
    goal: Vec3,
) -> Option<path_search::Way> {
    let mut world = Ground {
        physics,
        car,
        hints,
        sweeps: 0,
        ground_hits: 0,
        body_hits: 0,
    };
    let way = path_search::find(&mut world, size, from, goal);
    eprintln!(
        "pursuers: way to {:.0} from {:.0}: {} ({} sweeps, {} met the ground, {} a body)",
        goal,
        from,
        way.as_ref()
            .map_or("none".to_owned(), |w| format!("{} points", w.points.len())),
        world.sweeps,
        world.ground_hits,
        world.body_hits
    );
    way
}

impl PathWorld for Ground<'_> {
    fn sweep(&mut self, from: Vec3, to: Vec3, half: Vec3) -> Option<path_search::Obstacle> {
        self.sweeps += 1;
        let o = self.physics.sweep_obstacle(from, to, half, Some(self.car));
        match o {
            Some(o) if o.ground => self.ground_hits += 1,
            Some(o) => {
                self.body_hits += 1;
                if self.body_hits <= 4 && std::env::var_os("M2_PATH_DEBUG").is_some() {
                    eprintln!(
                        "pursuers: path sweep {:.0} -> {:.0} met body {:#x} at {:.0}, box {:.1} at {:.0}",
                        from,
                        to,
                        o.id,
                        o.point,
                        o.max - o.min,
                        o.pose.0
                    );
                }
            }
            None => {}
        }
        o
    }
    /// Past the car searching (the 360's ray, 0x822E4120, would stand its
    /// first node on its own roof; inferred that it doesn't).
    fn ground(&mut self, at: Vec3) -> Option<(Vec3, Option<u64>)> {
        self.physics.path_ground(at, Some(self.car))
    }
    /// Its `AiHintNode` points, when it is a placed object or a state
    /// layer's prop.
    fn hints(&mut self, id: u64) -> Vec<(u32, Vec3)> {
        self.physics
            .obstacle_key(id)
            .map_or_else(Vec::new, self.hints)
    }
    fn body(&mut self, id: u64) -> Option<path_search::Obstacle> {
        self.physics.obstacle(id)
    }
}

/// The boats, and what stands fixed in 0x822ED248's area for `car`, a boat
/// of height from `lo.y` to `hi.y` round its place.
pub fn around(
    physics: &Physics,
    boats: &[boat_attack::Neighbour],
    car: &CarState,
    (lo, hi): (Vec3, Vec3),
) -> Vec<boat_attack::Neighbour> {
    let ahead = car.at + car.forward * 50.0;
    let reach = Vec3::new(50.0, 0.0, 50.0);
    let area = (
        (ahead - reach).with_y(car.at.y + lo.y),
        (ahead + reach).with_y(car.at.y + hi.y),
    );
    let fixed = physics
        .fixed_near(area.0, area.1)
        .into_iter()
        .map(|(at, radius)| boat_attack::Neighbour {
            at,
            radius,
            velocity: Vec3::ZERO,
        });
    boats.iter().copied().chain(fixed).collect()
}

/// The boats, for those keeping clear (0x822ED248's kind 10).
pub fn afloat(physics: &Physics, vehicles: &[ParkedVehicle]) -> Vec<boat_attack::Neighbour> {
    vehicles
        .iter()
        .filter(|v| v.spec.is_boat() && !v.wrecked)
        .filter_map(|v| {
            let id = v.id?;
            let turn = physics.vehicle_transform(id)?;
            let (lo, hi) = v.spec.bounds;
            Some(boat_attack::Neighbour {
                at: turn.transform_point3((lo + hi) * 0.5),
                radius: (hi - lo).length() * 0.5,
                velocity: physics.vehicle_velocity(id),
            })
        })
        .collect()
}

/// What the boats want to know of her.
#[derive(Clone, Copy, Debug)]
pub struct Her {
    pub forward: Vec3,
    /// Her vehicle's larger side (0x822A94E8's ring).
    pub size: f32,
    pub vehicle: Option<m2_engine::physics::VehicleId>,
    pub swimming: bool,
}

/// What a boat asks of the world ([`boat_attack::BoatWorld`]).
struct Afloat<'a> {
    physics: &'a Physics,
    id: m2_engine::physics::VehicleId,
    from: Vec3,
    face: Vec3,
    length: f32,
    her: Option<m2_engine::physics::VehicleId>,
}

impl boat_attack::BoatWorld for Afloat<'_> {
    fn sweep(&mut self, to: Vec3) -> boat_attack::Sweep {
        let to = to.with_y(self.from.y);
        match self.physics.sweep_afloat(self.from, to, self.face, self.id) {
            // Its own length short of it.
            Some(met) => boat_attack::Sweep {
                blocked: true,
                met: met - (to - self.from).normalize_or_zero() * self.length,
            },
            None => boat_attack::Sweep {
                blocked: false,
                met: to,
            },
        }
    }

    fn open_under(&mut self, her: Vec3, depth: f32) -> bool {
        self.physics
            .path_ground(her, self.her)
            .is_none_or(|(g, _)| g.y < her.y - depth)
    }
}

impl AttackWorld for Look<'_> {
    fn rand(&mut self) -> f32 {
        *self.rng = self.rng.wrapping_mul(0x0019_660d).wrapping_add(0x3c6e_f35f);
        (*self.rng >> 8) as f32 / (1u32 << 24) as f32
    }

    /// Its way to `goal`, searched once for each goal (0x822BF5E0 keeps a
    /// way while its goal stays put), then followed by its path follower
    /// (0x822E2770, started again on a new way: 0x822E23B8); none
    /// when the search found none (0x822BF1C0 marks the way failed).
    fn toward(&mut self, from: Vec3, goal: Vec3) -> Option<Vec3> {
        if self
            .route
            .as_ref()
            .is_none_or(|(g, _)| g.distance(goal) > 0.01)
        {
            let way = way_for(self.physics, self.car, self.hints, self.size, from, goal);
            *self.route = Some((goal, way));
            self.follower.reset();
        }
        match self.route.as_ref() {
            Some((_, Some(w))) => self
                .follower
                .update(w, from, self.reach, self.window, self.dt),
            _ => None,
        }
    }

    /// A ray 1 m up from its middle to 1 m up at her, past the car's own
    /// body, stopping 4 m short of her (the 360 sweeps a box, 0x82166958,
    /// past her: a ray here).
    /// 0x822C8CB8: its box's face (its width by its height, 0.02 m thin),
    /// its middle `lift` m above the middle of its height, swept `reach` m
    /// on from its nose (or back from its tail). Here past its own bodies
    /// and meeting no terrain, as the path search's sweeps
    /// ([`Physics::sweep_obstacle`]; the 360's mask 0x6228651E is layers
    /// 1-4, 8, 10, 13, 14, 19, 21, 25, 29 and 30, not mapped to the alpha's
    /// bodies); the middle of its height taken as half its height up.
    fn room(&mut self, forward: bool, lift: f32, reach: f32) -> bool {
        let Some(m) = self.physics.vehicle_transform(self.car) else {
            return true;
        };
        let way = if forward { 1.0 } else { -1.0 };
        let ahead = m
            .transform_vector3(Vec3::Z)
            .with_y(0.0)
            .normalize_or(Vec3::Z)
            * way;
        let end = if forward { self.nose } else { -self.tail };
        let face = m.transform_point3(Vec3::Z * end) + Vec3::Y * (self.size.height * 0.5 + lift);
        let half = Vec3::new(self.size.width * 0.5, self.size.height * 0.5, 0.01);
        let clear = self
            .physics
            .sweep_obstacle(face, face + ahead * reach, half, Some(self.car))
            .is_none();
        // The look's mask has the people's layer: a person there takes the
        // room as a wall does.
        clear
            && !m2_engine::gunner_aim::people_in_sweep(
                face,
                ahead,
                reach,
                (half.x, half.y),
                self.people,
            )
    }

    fn line_clear(&mut self, from: Vec3, to: Vec3) -> bool {
        let (a, b) = (from + Vec3::Y, to + Vec3::Y);
        let end = b - (b - a).normalize_or_zero() * 4.0;
        self.physics.path_line_clear(a, end, Some(self.car))
    }
}

/// The kinds of pursuit unit sent by road (the pursuit tick's kinds 1 and
/// 2, 0x822371F8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// 0x822387C0.
    Car,
    /// 0x8223A410: from ahead (0x8223A0A8), while she is in a tank or
    /// driving.
    Tank,
    /// 0x82239FC8: over the water near her (0x82238E88), while she is in
    /// a boat, off the roads or stopped.
    Boat,
}

impl Kind {
    fn gate(self) -> usize {
        match self {
            Kind::Car => 0,
            Kind::Tank => 1,
            Kind::Boat => 2,
        }
    }

    /// Its spawn type for the pursuit's rules
    /// ([`m2_engine::pursuit_units`]).
    pub fn unit(self) -> m2_engine::pursuit_units::Kind {
        match self {
            Kind::Car => m2_engine::pursuit_units::Kind::Car,
            Kind::Tank => m2_engine::pursuit_units::Kind::Tank,
            Kind::Boat => m2_engine::pursuit_units::Kind::Boat,
        }
    }

    /// Its name in the pursuit tables' `SpawnType` column.
    pub fn table_name(self) -> &'static str {
        match self {
            Kind::Car => "Car",
            Kind::Tank => "Tank",
            Kind::Boat => "Boat",
        }
    }
}

/// What a pursuing driver knows of her: her record (the mind's +0x8D4,
/// [`TargetRecord`]). Its +0x8C, seconds since she was last sensed, is
/// the one timer its driver and gunners share: the record's tick
/// (0x822DE240) adds the think's length, a sensing of her (0x822D5468,
/// 0x822D6030) sets it to 0. `CarAttack` gives up past 20 s of it,
/// `TankAttack`'s states read it at 2, 3 and 5 s. Unsensed, the record
/// has her moving on from where she was sensed at her velocity then
/// (0x822D5468). Inferred: sensed is its sight lines clear, as for its
/// gunners (the 360's other senses are not ported).
fn driver_sight(record: &TargetRecord, vehicle: bool) -> Sight {
    Sight {
        at: record.at(),
        unseen: record.unseen,
        vehicle,
    }
}

/// One unit out.
#[derive(Debug)]
struct Pursuer {
    entity: u32,
    kind: Kind,
    faction: &'static str,
    template: String,
    arrival: Arrival,
    driver: CarDriver,
    held: CarInputs,
    /// Its driver runs `CarAttack` (0x822ADE08's choice: a gun of his
    /// own, or an `Apc` with a crew).
    attacks: bool,
    attack: CarAttack,
    /// A tank's driver: `TankAttack`.
    tank: TankAttack,
    /// A boat's driver: `BoatAttack`.
    boat: BoatAttack,
    /// Its driver's way (0x822BF7A8's path), with its goal, and its path
    /// follower.
    route: Option<(Vec3, Option<path_search::Way>)>,
    follower: Follower,
    /// Seconds to its next look at her, whether it saw her, and seconds
    /// since it last did.
    sight_wait: f32,
    sees: bool,
    unseen: f32,
    /// Its mind's record of her (+0x8D4).
    record: TargetRecord,
    /// What each armed seat's fire control last reported
    /// ([`m2_engine::gunner_aim::Report`]), by [`armed_seats`](crate::combat::armed_seats).
    reports: Vec<Report>,
    leaving: bool,
    /// Taken by a soldier chasing her ([`Pursuers::commandeer`]): not the
    /// pursuit's to call off.
    commandeered: bool,
}

/// One army's patrol vehicle gone after its foe: see [`Assaults`].
#[derive(Debug, Default)]
struct Assault {
    driver: CarDriver,
    held: CarInputs,
    attack: CarAttack,
    tank: TankAttack,
    route: Option<(Vec3, Option<path_search::Way>)>,
    follower: Follower,
    /// Its going off has been logged.
    logged: bool,
}

/// True the first time, for one line per assault.
fn self_log(logged: &mut bool) -> bool {
    !std::mem::replace(logged, true)
}

/// The armies' patrol vehicles while a foe is in their gun's slot
/// ([`crate::combat::Combat::crew_foes`]): they leave their path and fight
/// it as the pursuit's own do, by the same drivers: a tank by `TankAttack`
/// (0x822B6508), a car by `CarAttack` (0x822ACB28) or `CarPursue`
/// (0x822ADE08), as 0x822ADE08's choice has it. Each gunner's report comes
/// from the distance alone (inferred: the fire control's other reports
/// aren't kept for these). That those standing at a post stay there is
/// inferred (they have no path to go back to); boats aren't sent.
#[derive(Debug, Default)]
pub struct Assaults {
    out: std::collections::HashMap<usize, Assault>,
    rng: u32,
    /// The people in the world's queries this frame ([`Pursuers::people`]).
    pub people: Vec<m2_engine::gunner_aim::PersonBody>,
}

impl Assaults {
    /// Forgets the vehicle that was in slot `i`: another has it now.
    pub fn forget_vehicle(&mut self, i: usize) {
        self.out.remove(&i);
    }

    /// Whether vehicle `i` is off after a foe, so not on its path.
    pub fn holds(&self, i: usize) -> bool {
        self.out.contains_key(&i)
    }

    /// Those in `foes` (vehicle, where its foe is, whether that is a
    /// vehicle) drive at them.
    pub fn drive(
        &mut self,
        physics: &mut Physics,
        vehicles: &mut [ParkedVehicle],
        foes: &[(usize, Vec3, bool)],
        labels: impl Fn(&ParkedVehicle) -> Vec<u32>,
        hints: Hints<'_>,
        dt: f32,
    ) {
        self.out.retain(|i, _| foes.iter().any(|f| f.0 == *i));
        for &(i, foe, vehicle) in foes {
            let Some(v) = vehicles.get_mut(i) else {
                continue;
            };
            let Some(id) = v.id.filter(|_| !v.wrecked && !v.spec.is_boat()) else {
                continue;
            };
            let Some(m) = physics.vehicle_transform(id) else {
                continue;
            };
            let a = self.out.entry(i).or_default();
            let at = m.transform_point3(Vec3::ZERO);
            let forward = m
                .transform_vector3(Vec3::Z)
                .with_y(0.0)
                .normalize_or(Vec3::Z);
            let car = CarState {
                at,
                forward,
                velocity: physics.vehicle_velocity(id),
            };
            let sight = Sight {
                at: foe,
                unseen: 0.0,
                vehicle,
            };
            let (lo, hi) = v.spec.bounds;
            let mut world = Look {
                physics,
                rng: &mut self.rng,
                car: id,
                nose: hi.z,
                tail: -lo.z,
                size: path_search::Size {
                    width: hi.x - lo.x,
                    height: hi.y,
                },
                route: &mut a.route,
                follower: &mut a.follower,
                reach: follow_reach(&v.spec, &car),
                window: path_follower::window((hi - lo).max_element(), car.velocity.length(), dt),
                dt,
                hints,
                people: &self.people,
            };
            if v.spec.kind == "tank" {
                if self_log(&mut a.logged) {
                    eprintln!(
                        "assault: {} leaves its path for a foe {:.0} m off",
                        v.spec.label,
                        car.at.distance(foe)
                    );
                }
                let hull = Hull {
                    car,
                    length: hi.z - lo.z,
                    width: hi.x - lo.x,
                    gunner: crate::combat::armed_seats(v).len() > 1,
                };
                a.tank.feel(std::mem::take(&mut v.hit), dt);
                let t = a.tank.think(&hull, &sight, &mut world, dt);
                crate::traffic::drive_ai(
                    physics,
                    id,
                    m2_engine::physics::VehicleControls {
                        throttle: t.throttle,
                        steer: t.steer,
                        brake: false,
                        foot_brake: 0.0,
                        parked: false,
                    },
                );
                continue;
            }
            let seats = crate::combat::armed_seats(v);
            let armed = v.spec.armed.iter().any(|m| m.seat == seats[0]);
            if self_log(&mut a.logged) {
                eprintln!(
                    "assault: {} leaves its path for a foe {:.0} m off",
                    v.spec.label,
                    car.at.distance(foe)
                );
            }
            let input = if car_attack::runs_car_attack(armed, &labels(v), seats.len() - 1) {
                let reports: Vec<Report> = seats
                    .iter()
                    .map(|&seat| {
                        let hint = v
                            .spec
                            .armed
                            .iter()
                            .find(|m| m.seat == seat)
                            .and_then(|m| m.weapon.hint);
                        let (near, far) = hint
                            .map_or((0.0, gunner_aim::NO_HINT_RANGE), |h| (h.min_range, h.range));
                        match car.at.distance(foe) {
                            d if d > far => Report::TooFar,
                            d if d < near => Report::TooNear,
                            _ => Report::Ready,
                        }
                    })
                    .collect();
                let crew = rider_list(v, &reports, car.at, car.forward);
                a.attack.feel(std::mem::take(&mut v.hit), dt);
                a.attack.think(
                    &mut a.driver,
                    &car,
                    hi.z - lo.z,
                    &crew,
                    &sight,
                    &mut world,
                    dt,
                )
            } else {
                let right = m.transform_vector3(Vec3::X).normalize_or(Vec3::X);
                let turning = physics.vehicle_spin(id).y;
                let quarry = Quarry {
                    at: foe,
                    velocity: Vec3::ZERO,
                    vehicle,
                };
                a.driver.pursue(&car, right, turning, i as u32, &quarry, dt)
            };
            let ahead = physics.vehicle_gear(id).is_none_or(|(g, _)| g != 0);
            a.held.take(&input, ahead);
            crate::traffic::drive_ai(physics, id, a.held.controls());
        }
    }
}

/// The pursuit's cars and tanks out, and the road network they come by.
#[derive(Debug, Default)]
pub struct Pursuers {
    net: Option<RoadNet>,
    out: Vec<Pursuer>,
    next: u32,
    /// Each kind's gate, whole seconds, and the part second counted.
    gate: [u32; 3],
    /// The boats' two placements: the one next, and how far round each
    /// has come (0x8380EC88, 0x83134160, 0x8313415C).
    boat_side: bool,
    boat_sweep: [f32; 2],
    /// Which boat has the run at her (0x822A86B0's claim).
    boat_run: Option<u32>,
    second: f32,
    /// Their gunners who have her in their sights this frame.
    pub asks: Vec<Ask>,
    gone: HashSet<u32>,
    /// Sent so far, for the log.
    pub sent: usize,
    /// Seconds to the next log line.
    log: f32,
    rng: u32,
    /// What their gunners have seen of her motion ([`m2_engine::gunner_aim::Watch`]).
    watch: m2_engine::gunner_aim::Watch,
    /// The people in the world's sight lines this frame: those on foot,
    /// and the riders of vulnerable seats
    /// ([`m2_engine::gunner_aim::people_block`]).
    pub people: Vec<m2_engine::gunner_aim::PersonBody>,
    /// The faction she passes for in its vehicle
    /// ([`crate::npc::People::disguised_as`]): its cars stop and do not fire
    /// while she does, whether the pursuit's or taken by a soldier. The 360's
    /// `CarPursue` ends against a disguised player (0x822ADE08), and its
    /// `CarAttack` (0x822ACB28) and `TankAttack` (0x822B6508) with no target,
    /// which the disguise takes from a mind (0x822E0D68). What a driver does
    /// then is not traced: that he stops is invented, as when a pursuit is
    /// over ([`call_off`](Self::call_off)).
    pub disguised_as: Option<&'static str>,
    /// Sight checks a person blocked, for the log.
    pub blocked_by_people: u32,
}

impl Pursuers {
    /// Whether the scene's vehicle placed for `entity` is one of them.
    pub fn owns(&self, entity: u32) -> bool {
        self.out.iter().any(|p| p.entity == entity)
    }

    /// How many of `kind` `faction` has out.
    pub fn out(&self, faction: &str, kind: Kind) -> usize {
        self.out
            .iter()
            .filter(|p| p.faction == faction && p.kind == kind && !p.leaving)
            .count()
    }

    /// The spawn type of the pursuit's unit placed for `entity`, whoever
    /// got out of it ([`crate::npc::People::prune_waiting`]). Not one a
    /// soldier took to chase her: he was not sent (inferred).
    pub fn sent_as(&self, entity: u32) -> Option<m2_engine::pursuit_units::Kind> {
        self.out
            .iter()
            .find(|p| p.entity == entity && !p.commandeered)
            .map(|p| p.kind.unit())
    }

    /// A random number, 0..1 (the alpha's own: the 360's is 0x8215E260).
    pub fn random(&mut self) -> f32 {
        self.rng = self.rng.wrapping_mul(0x0019_660d).wrapping_add(0x3c6e_f35f);
        (self.rng >> 8) as f32 / (1u32 << 24) as f32
    }

    /// The road network, built from the world's roads the first time.
    pub fn net(
        &mut self,
        roads: &[m2_engine::world::Road],
        junctions: &[m2_engine::world::Junction],
    ) -> &RoadNet {
        self.net
            .get_or_insert_with(|| RoadNet::new(roads, junctions))
    }

    /// Counts the gates down by `dt` (0x82238020).
    pub fn tick(&mut self, dt: f32) {
        self.second += dt;
        while self.second >= 1.0 {
            self.second -= 1.0;
            for g in &mut self.gate {
                *g = g.saturating_sub(1);
            }
        }
    }

    /// Whether one of `kind` may be sent now: her state is one that kind
    /// comes in for (cars 1, 4, 5; tanks 1 and 5) and its gate is open.
    pub fn may_send(&self, kind: Kind, standing: Standing) -> bool {
        self.gate[kind.gate()] == 0
            && match kind {
                Kind::Car => behind_chance(standing).is_some(),
                Kind::Tank => matches!(standing, Standing::Tank | Standing::Driving),
                Kind::Boat => matches!(
                    standing,
                    Standing::Boat | Standing::OffRoad | Standing::Stopped
                ),
            }
    }

    /// Where one of `kind` comes in for her at `her`, facing `forward`, in
    /// `standing`, by the road network: a car from behind or ahead by
    /// 0x822387C0's chance (`rand`, 0..1), a tank from ahead
    /// (0x8223A0A8, `rand` its offset; it is taken as not joining the
    /// traffic).
    pub fn arrival(
        &self,
        kind: Kind,
        her: Vec3,
        forward: Vec3,
        standing: Standing,
        rand: f32,
    ) -> Option<Arrival> {
        let net = self.net.as_ref()?;
        let (road, frac, _) = net.nearest(her)?;
        let frac = frac.clamp(0.001, 0.999);
        let r = &net.roads[road];
        let dir = road_ring::facing_along(r, frac, her, forward, road_ring::NEAR);
        let flood = Flood::new(net, road, frac, dir, road_ring::REACH)?;
        if kind == Kind::Tank {
            return road_ring::tank_ahead(net, &flood, false, rand);
        }
        let p = behind_chance(standing)?;
        if rand <= p {
            road_ring::car_behind(net, &flood)
        } else {
            road_ring::car_ahead(net, &flood)
        }
    }

    /// Where a boat comes in for her at `her`, facing `forward`, moving
    /// `velocity` (0x82238E88): by turns 200 m off at a heading that swings
    /// with each try, making for where she will be in 1.5 s at 25 m/s, and
    /// 125 m off, making for where she will be in 8 s at ten times her
    /// speed (25 to 65 m/s). It must be over water at least 5 m deep.
    /// Not checked: the box of 20 m round the point (0x82153B30).
    pub fn boat_arrival(
        &mut self,
        physics: &Physics,
        her: Vec3,
        forward: Vec3,
        velocity: Vec3,
    ) -> Option<Arrival> {
        let pi = std::f32::consts::PI;
        let second = self.boat_side;
        let t = &mut self.boat_sweep[usize::from(second)];
        *t = if *t < pi { *t + 0.1 } else { 0.0 };
        let (reach, angle) = if second {
            (125.0, *t * 1.4 + 0.942_477_9)
        } else {
            (200.0, 0.628_318_55 - *t * 0.4)
        };
        let (s, c) = angle.sin_cos();
        let f = forward.with_y(0.0).normalize_or(Vec3::Z) * reach;
        let at = her + Vec3::new(f.x * c - f.z * s, 0.0, f.z * c + f.x * s);
        let surface = physics.water_at(at.x, at.z)?;
        let top = Vec3::new(at.x, surface, at.z);
        if physics
            .cast_ray(top + Vec3::Y * 0.1, Vec3::NEG_Y, 5.0)
            .is_some()
        {
            return None;
        }
        let (goal, speed) = if second {
            (
                her + velocity * 8.0,
                (velocity.length() * 10.0).clamp(25.0, 65.0),
            )
        } else {
            (her + velocity * 1.5, 25.0)
        };
        let way = (goal - top).with_y(0.0).normalize_or(Vec3::Z);
        Some(Arrival {
            at: top + Vec3::Y,
            facing: way,
            velocity: way * speed + Vec3::Y,
        })
    }

    /// Sends one: `template` of `faction`, a `kind`, coming in by
    /// `arrival`; returns the entity it is to be placed as. Shuts its gate.
    pub fn send(
        &mut self,
        kind: Kind,
        faction: &'static str,
        template: String,
        arrival: Arrival,
    ) -> u32 {
        let entity = FIRST_ENTITY + self.next;
        self.next += 1;
        self.out.push(Pursuer {
            entity,
            kind,
            faction,
            template,
            arrival,
            driver: CarDriver::default(),
            held: CarInputs::default(),
            attacks: false,
            attack: CarAttack::default(),
            tank: TankAttack::default(),
            boat: BoatAttack::default(),
            route: None,
            follower: Follower::default(),
            sight_wait: 0.0,
            sees: false,
            unseen: 0.0,
            record: TargetRecord::default(),
            reports: Vec::new(),
            leaving: false,
            commandeered: false,
        });
        // 0x82239AD0: 5 s, a boat's 2.
        self.gate[kind.gate()] = if kind == Kind::Boat { 2 } else { GATE };
        if kind == Kind::Boat {
            self.boat_side = !self.boat_side;
        }
        self.sent += 1;
        entity
    }

    /// A soldier of `faction` took the scene's vehicle placed for
    /// `entity` (already in play) to chase her: its driver now runs
    /// `CarPursue` (0x822ADE08) as the pursuit's cars do. Inferred: the
    /// chase is the soldier's, not the pursuit's, so it is never called
    /// off; its car goes once wrecked.
    pub fn commandeer(&mut self, entity: u32, faction: &'static str, template: String, at: Vec3) {
        if self.owns(entity) {
            return;
        }
        self.out.push(Pursuer {
            entity,
            kind: Kind::Car,
            faction,
            template,
            arrival: Arrival {
                at,
                facing: Vec3::Z,
                velocity: Vec3::ZERO,
            },
            driver: CarDriver::default(),
            held: CarInputs::default(),
            attacks: false,
            attack: CarAttack::default(),
            tank: TankAttack::default(),
            boat: BoatAttack::default(),
            route: None,
            follower: Follower::default(),
            sight_wait: 0.0,
            sees: false,
            unseen: 0.0,
            record: TargetRecord::default(),
            reports: Vec::new(),
            leaving: false,
            commandeered: true,
        });
    }

    /// The pursuit of `faction` is over (or there is none): its cars stop.
    pub fn call_off(&mut self, faction: Option<&str>) {
        for p in &mut self.out {
            if !p.commandeered && faction.is_none_or(|f| f != p.faction) {
                p.leaving = true;
            }
        }
    }

    /// Drives the cars for a step of `dt`: each placed where it comes in
    /// as soon as its vehicle has loaded, moving as it comes; then its
    /// driver at her (at `her`, moving `her_velocity`, `in_vehicle` or on
    /// foot) and its gunners asking to fire ([`asks`](Self::asks)).
    /// Those wrecked or off the leash are taken away ([`take_dropped`]).
    #[allow(clippy::too_many_arguments)]
    pub fn drive(
        &mut self,
        physics: &mut Physics,
        vehicles: &mut [ParkedVehicle],
        her: Vec3,
        her_velocity: Vec3,
        in_vehicle: bool,
        she: Her,
        labels: impl Fn(&ParkedVehicle) -> Vec<u32>,
        hints: Hints<'_>,
        dt: f32,
    ) {
        self.asks.clear();
        // Their gunners' watch on her motion (0x822C95D8, every 0.25 s).
        self.watch.see(her, dt);
        let mut drop = Vec::new();
        self.log -= dt;
        let log = self.log <= 0.0;
        if log {
            self.log = 5.0;
        }
        let mut boats = 0;
        let others = afloat(physics, vehicles);
        for p in &mut self.out {
            let Some(i) = vehicles
                .iter()
                .position(|v| v.spot.is_some_and(|(e, _, _)| e == p.entity))
            else {
                continue;
            };
            let v = &mut vehicles[i];
            if v.wrecked {
                self.gone.insert(p.entity);
                drop.push(i);
                continue;
            }
            let id = match v.id {
                Some(id) => id,
                None => {
                    let yaw = car_driver::yaw(p.arrival.facing);
                    // On the ground under the road's point (the alpha's road
                    // paths lie off its drawn surface: inferred).
                    let top = p.arrival.at + Vec3::Y * 5.0;
                    let ground = |q: Vec3| {
                        physics
                            .cast_ray(Vec3::new(q.x, top.y, q.z), Vec3::NEG_Y, 20.0)
                            .map(|(d, _)| top.y - d)
                    };
                    let surface = ground(p.arrival.at);
                    let at = if p.kind == Kind::Boat {
                        p.arrival.at
                    } else {
                        v.spec
                            .rest_on(p.arrival.at, yaw, ground)
                            .map_or(p.arrival.at, |r| r.position)
                    };
                    eprintln!(
                        "pursuers: the road point at {:.2} m, the ground under it at {:?}",
                        p.arrival.at.y, surface
                    );
                    let id = physics.add_vehicle_turned(&v.spec, at, Quat::from_rotation_y(yaw));
                    physics.set_vehicle_velocity(id, p.arrival.velocity);
                    v.id = Some(id);
                    let driver = crate::combat::armed_seats(v)[0];
                    let armed = v.spec.armed.iter().any(|m| m.seat == driver);
                    let crew = crate::combat::armed_seats(v).len() - 1;
                    p.attacks = car_attack::runs_car_attack(armed, &labels(v), crew);
                    eprintln!(
                        "pursuers: {}'s {} in at {:.0}, {:.0} m from her, {:.1} m/s, {}",
                        p.faction,
                        p.template,
                        p.arrival.at,
                        p.arrival.at.distance(her),
                        p.arrival.velocity.length(),
                        match (p.kind, p.attacks) {
                            (Kind::Tank, _) => "TankAttack",
                            (Kind::Boat, _) => "BoatAttack",
                            (Kind::Car, true) => "CarAttack",
                            (Kind::Car, false) => "CarPursue",
                        }
                    );
                    id
                }
            };
            let Some(m) = physics.vehicle_transform(id) else {
                continue;
            };
            let at = m.transform_point3(Vec3::ZERO);
            let forward = m
                .transform_vector3(Vec3::Z)
                .with_y(0.0)
                .normalize_or(Vec3::Z);
            let car = CarState {
                at,
                forward,
                velocity: physics.vehicle_velocity(id),
            };
            // The pursuit's leash (`Pursuer_CheckRange` 0x82236588, each
            // pursuit tick): past 200 m from her (400 m for a boat) it is
            // taken off the pursuit and removed.
            let d = car.at.distance(her);
            if m2_engine::pursuit_units::off_leash(p.kind.unit(), d) {
                eprintln!(
                    "pursuers: {} {:#x} {d:.0} m from her, off its leash: removed",
                    p.kind.table_name(),
                    p.entity
                );
                self.gone.insert(p.entity);
                drop.push(i);
                continue;
            }
            // Off her: called off, or for as long as she passes for theirs.
            let off = p.leaving || self.disguised_as == Some(p.faction);
            if p.kind == Kind::Boat && !off {
                // A boat's driver: `BoatAttack` (0x822A9750).
                let (lo, hi) = v.spec.bounds;
                let seats = v.spec.seating.as_deref();
                let mut bears = boat_attack::Bears::default();
                for &seat in crate::combat::armed_seats(v).iter().skip(1) {
                    let Some(m) = v.spec.armed.iter().find(|m| m.seat == seat) else {
                        continue;
                    };
                    let facing = m
                        .nodes
                        .iter()
                        .flatten()
                        .next()
                        .and_then(|&n| v.spec.rest.get(n))
                        .map_or(Vec3::Z, |t| t.z_axis.truncate().normalize_or(Vec3::Z));
                    let yaw = seats
                        .and_then(|s| s.turret_of(s.seat(seat)?))
                        .map_or((0.0, 0.0), |t| t.yaw);
                    bears.add(facing, yaw);
                }
                let hull = boat_attack::Hull {
                    id: p.entity,
                    car,
                    length: hi.z - lo.z,
                    width: hi.x - lo.x,
                    height: hi.y - lo.y,
                    stern: lo.z,
                    range: v
                        .spec
                        .armed
                        .iter()
                        .find_map(|m| m.weapon.hint.map(|h| h.range)),
                    rank: boats,
                    bears,
                };
                boats += 1;
                let target = boat_attack::Target {
                    sight: Sight {
                        at: her,
                        // Its record's +0x8C: since its sight lines to her
                        // were last clear (below).
                        unseen: p.unseen,
                        vehicle: in_vehicle,
                    },
                    velocity: her_velocity,
                    forward: she.forward,
                    size: she.size,
                    swimming: she.swimming,
                };
                let (state, idle) = (p.boat.state, p.boat.idle);
                let near = around(physics, &others, &car, (lo, hi));
                let mut world = Afloat {
                    physics: &*physics,
                    id,
                    from: at + (lo + hi).y * 0.5 * Vec3::Y,
                    face: Vec3::new(hull.width, hull.height, 0.02) * 0.5,
                    length: hull.length,
                    her: she.vehicle,
                };
                self.rng = self.rng.wrapping_mul(0x0019_660d).wrapping_add(0x3c6e_f35f);
                let rand = (self.rng >> 8) as f32 / (1u32 << 24) as f32;
                let b = p.boat.think(
                    &hull,
                    &target,
                    &mut world,
                    &near,
                    &mut self.boat_run,
                    rand,
                    dt,
                );
                if p.boat.idle != idle {
                    eprintln!(
                        "pursuers: {} {:#x} {}, {:.0} m from her, {:.0} m from where it last had her",
                        p.template,
                        p.entity,
                        if p.boat.idle {
                            "BoatIdle"
                        } else {
                            "BoatAttack again"
                        },
                        car.at.distance(her),
                        p.boat.last.map_or(0.0, |l| car.at.distance(l))
                    );
                }
                if p.boat.state != state {
                    eprintln!(
                        "pursuers: {} {:#x} BoatAttack {:?} -> {:?}, {:.0} m from her",
                        p.template,
                        p.entity,
                        state,
                        p.boat.state,
                        car.at.distance(her)
                    );
                }
                crate::traffic::drive_ai(
                    physics,
                    id,
                    m2_engine::physics::VehicleControls {
                        throttle: b.throttle,
                        steer: b.steer,
                        brake: false,
                        foot_brake: 0.0,
                        parked: false,
                    },
                );
                if log {
                    eprintln!(
                        "pursuers: {} {:#x} {:.0} m from her at {:.1} m/s, {:?}, {} near",
                        p.template,
                        p.entity,
                        car.at.distance(her),
                        car.speed(),
                        p.boat.state,
                        near.len()
                    );
                }
            } else if p.kind == Kind::Tank && !off {
                // A tank's driver: `TankAttack` (0x822B6508), another
                // gunner aboard who can fire (0x822ECA20) taken as any
                // armed seat but his.
                let (lo, hi) = v.spec.bounds;
                let hull = Hull {
                    car,
                    length: hi.z - lo.z,
                    width: hi.x - lo.x,
                    gunner: crate::combat::armed_seats(v).len() > 1,
                };
                let sight = driver_sight(&p.record, in_vehicle);
                // What she has hit it for since the last think (0x822FA988).
                p.tank.feel(std::mem::take(&mut v.hit), dt);
                let state = p.tank.state;
                let mut world = Look {
                    physics,
                    rng: &mut self.rng,
                    car: id,
                    nose: v.spec.bounds.1.z,
                    tail: -v.spec.bounds.0.z,
                    size: path_search::Size {
                        width: v.spec.bounds.1.x - v.spec.bounds.0.x,
                        height: v.spec.bounds.1.y,
                    },
                    route: &mut p.route,
                    people: &self.people,
                    follower: &mut p.follower,
                    reach: follow_reach(&v.spec, &car),
                    window: path_follower::window(
                        (v.spec.bounds.1 - v.spec.bounds.0).max_element(),
                        car.velocity.length(),
                        dt,
                    ),
                    dt,
                    hints,
                };
                let t = p.tank.think(&hull, &sight, &mut world, dt);
                if p.tank.state != state {
                    eprintln!(
                        "pursuers: {} {:#x} TankAttack {:?} -> {:?}, {:.0} m from her",
                        p.template,
                        p.entity,
                        state,
                        p.tank.state,
                        car.at.distance(her)
                    );
                }
                crate::traffic::drive_ai(
                    physics,
                    id,
                    m2_engine::physics::VehicleControls {
                        throttle: t.throttle,
                        steer: t.steer,
                        brake: false,
                        foot_brake: 0.0,
                        parked: false,
                    },
                );
                if log {
                    eprintln!(
                        "pursuers: {} {:#x} {:.0} m from her at {:.1} m/s, {:?}",
                        p.template,
                        p.entity,
                        car.at.distance(her),
                        car.speed(),
                        p.tank.state
                    );
                }
            } else {
                let input = if off {
                    // The wheel straight, or a tracked one goes on turning
                    // on the spot (ours, as is the stop).
                    p.held.steer = 0.0;
                    car_driver::slow_to_stop(&car).unwrap_or_default()
                } else if p.attacks {
                    // The crew as 0x822ECE70 lists them: the riders of the
                    // seats with a gun, each with his fire control's last
                    // report and his weapon slot's distances.
                    let crew = rider_list(v, &p.reports, car.at, car.forward);
                    let (lo, hi) = v.spec.bounds;
                    let sight = driver_sight(&p.record, in_vehicle);
                    let mut world = Look {
                        physics,
                        rng: &mut self.rng,
                        car: id,
                        nose: v.spec.bounds.1.z,
                        tail: -v.spec.bounds.0.z,
                        size: path_search::Size {
                            width: v.spec.bounds.1.x - v.spec.bounds.0.x,
                            height: v.spec.bounds.1.y,
                        },
                        route: &mut p.route,
                        people: &self.people,
                        follower: &mut p.follower,
                        reach: follow_reach(&v.spec, &car),
                        window: path_follower::window(
                            (v.spec.bounds.1 - v.spec.bounds.0).max_element(),
                            car.velocity.length(),
                            dt,
                        ),
                        dt,
                        hints,
                    };
                    p.attack.feel(std::mem::take(&mut v.hit), dt);
                    let state = p.attack.state;
                    let input = p.attack.think(
                        &mut p.driver,
                        &car,
                        hi.z - lo.z,
                        &crew,
                        &sight,
                        &mut world,
                        dt,
                    );
                    if p.attack.state != state {
                        eprintln!(
                            "pursuers: {} {:#x} CarAttack {:?} -> {:?}, {:.0} m from her",
                            p.template,
                            p.entity,
                            state,
                            p.attack.state,
                            car.at.distance(her)
                        );
                    }
                    input
                } else {
                    let right = m.transform_vector3(Vec3::X).normalize_or(Vec3::X);
                    let turning = physics.vehicle_spin(id).y;
                    let quarry = Quarry {
                        at: her,
                        velocity: her_velocity,
                        vehicle: in_vehicle,
                    };
                    p.driver.pursue(&car, right, turning, p.entity, &quarry, dt)
                };
                let forward = physics.vehicle_gear(id).is_none_or(|(g, _)| g != 0);
                p.held.take(&input, forward);
                if log {
                    eprintln!(
                        "pursuers: {} {:#x} {:.0} m from her at {:.1} m/s, touching {}, reports {:?}{}",
                        p.template,
                        p.entity,
                        car.at.distance(her),
                        car.speed(),
                        physics.vehicle_touching(id).len(),
                        p.reports,
                        match (p.leaving, off) {
                            (true, _) => " (leaving)",
                            (_, true) => " (she passes for theirs)",
                            _ => "",
                        }
                    );
                }
                crate::traffic::drive_ai(physics, id, p.held.controls());
                if off {
                    continue;
                }
            }
            // Its line of sight to her, tried once a second (0x822C95D8,
            // 0x822C9250): with no line clear it does not fire.
            p.sight_wait -= dt;
            if p.sight_wait <= 0.0 {
                p.sight_wait = 1.0;
                let (lo, hi) = v.spec.bounds;
                let eye = at + Vec3::Y * ((lo.y + hi.y) * 0.5);
                let aim_at = her + Vec3::Y;
                let half = (hi.x - lo.x).min(hi.z - lo.z) * 0.5;
                let mut by_people = false;
                p.sees = m2_engine::gunner_aim::sight_lines(eye, aim_at, half, 0.25)
                    .iter()
                    .any(|&(a, b)| {
                        // Stopping 1 m short: she or her vehicle is no block.
                        let end = b - (b - a).normalize_or_zero();
                        let clear = physics.sight_clear(a, end, Some(id));
                        // People on the line stop it too (layer 21).
                        let person =
                            clear && m2_engine::gunner_aim::people_block(a, end, &self.people);
                        by_people |= person;
                        clear && !person
                    });
                if !p.sees && by_people {
                    self.blocked_by_people += 1;
                    eprintln!(
                        "pursuers: {}'s {} sight of her blocked by a person",
                        p.faction, p.template
                    );
                }
            }
            if p.sees {
                p.record.sensed(her, her_velocity);
            } else {
                p.record.tick(dt);
            }
            p.unseen = p.record.unseen;
            // Its gunners, and its driver when he has a gun of his own
            // (`CarAttack` and `TankAttack` fire it, 0x822C95D8): each
            // think ends in a report, and short of firing unless ready.
            let seats = crate::combat::armed_seats(v);
            p.reports.resize(seats.len(), Report::default());
            for (k, &seat) in seats.iter().enumerate() {
                if let Some(mount) = v.spec.armed.iter().find(|m| m.seat == seat) {
                    let (near, far) = mount
                        .weapon
                        .hint
                        .map_or((0.0, gunner_aim::NO_HINT_RANGE), |h| (h.min_range, h.range));
                    p.reports[k] = p.reports[k].next(&gunner_aim::FireView {
                        unseen: p.unseen,
                        flat: (her - at).with_y(0.0).length(),
                        near,
                        far,
                        sees: p.sees,
                        reaches: bears(v, mount, k == 0, m, at, her),
                    });
                    if !p.sees || !p.reports[k].fires() {
                        continue;
                    }
                    self.asks.push(Ask {
                        vehicle: i,
                        seat: k,
                        velocity: her_velocity,
                        watched: self.watch.velocity,
                    });
                }
            }
        }
        let gone = &self.gone;
        self.out.retain(|p| !gone.contains(&p.entity));
        take_dropped(physics, vehicles, &drop, she.vehicle);
    }
}

/// Takes away the vehicles a pursuit drops (off its leash: to the removal
/// queue, `Pursuer_CheckRange` 0x82236588; the port drops its wrecked cars
/// too). One the pursuit sent is gone for good, as each has an entity of
/// its own; one a soldier took is the layers' or the scripts', so keeps
/// its entry, and so does the one she sits in (body `hers`).
pub fn take_dropped(
    physics: &mut Physics,
    vehicles: &mut [ParkedVehicle],
    dropped: &[usize],
    hers: Option<m2_engine::physics::VehicleId>,
) {
    for &i in dropped {
        let v = &mut vehicles[i];
        let sent = v.guid.is_none() && v.spot.is_some_and(|(e, _, _)| e >= FIRST_ENTITY);
        let id = if sent && (v.id.is_none() || v.id != hers) {
            v.leave()
        } else {
            v.id.take()
        };
        if let Some(id) = id {
            physics.remove_vehicle(id);
        }
    }
}

/// The riders of `v`'s seats with a gun, its driver's left out (he asks
/// 0x822ECE70), as `CarAttack` reads them: each with the report in
/// `reports`, at the vehicle's middle and heading (inferred: nothing here
/// turns a pursuit gunner's turret).
fn rider_list(v: &ParkedVehicle, reports: &[Report], at: Vec3, forward: Vec3) -> Vec<Rider> {
    crate::combat::armed_seats(v)
        .iter()
        .enumerate()
        .skip(1)
        .filter_map(|(k, &seat)| {
            let m = v.spec.armed.iter().find(|m| m.seat == seat)?;
            let (near, far) = m
                .weapon
                .hint
                .map_or((0.0, gunner_aim::NO_HINT_RANGE), |h| (h.min_range, h.range));
            Some(Rider {
                seat,
                report: reports.get(k).copied().unwrap_or_default(),
                near: gunner_aim::slot_near(near, m.weapon.ammo.blast.as_ref().map(|b| b.radius)),
                far,
                at,
                facing: car_driver::yaw(forward),
            })
        })
        .collect()
}

/// Whether the rider of a seat with gun `mount` can bring it to bear on
/// `her`, `v` at `body` with its middle `at`: from the 360 code (0x822C95D8,
/// by what his mind's +0x14 top byte says he rides, 0x822BB608): a seat
/// with a turret (7), inside its arc and tilt (0x822EF8C8), a driver of
/// a fixed gun (1..4), inside its weapon's cone round the nose; a seat
/// with neither (6) is not asked. A driver who turns the main turret
/// has it go all the way round. Inferred: out of its arc a turret is not
/// also within its weapon's cone (nothing turns a pursuit gunner's turret
/// to be).
fn bears(
    v: &ParkedVehicle,
    mount: &m2_engine::weapons::Mounted,
    driver: bool,
    body: Mat4,
    at: Vec3,
    her: Vec3,
) -> bool {
    match v.spec.aimer_of_seat(mount.seat) {
        Some(a) => {
            let want = v.spec.aim_toward(a, body, v.turret, her);
            let margin = m2_engine::weapons::ai_turret_margin(mount.weapon.aim_ai);
            v.spec.aimers[a].record.reaches(want, margin)
        }
        None if driver && !v.spec.turns_main_turret(None) => {
            let nose = body.transform_vector3(Vec3::Z).normalize_or(Vec3::Z);
            (her - at).normalize_or(nose).dot(nose)
                > m2_engine::weapons::ai_aim_cosine(mount.weapon.aim_ai)
        }
        None => true,
    }
}

/// 0x822387C0's chance of a car coming from behind her, by her state:
/// none for the states it sends no car in.
fn behind_chance(standing: Standing) -> Option<f32> {
    match standing {
        Standing::Tank => Some(0.75),
        Standing::Stopped => Some(0.5),
        Standing::Driving => Some(0.25),
        _ => None,
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_driver_reads_her_record() {
        // Her record's +0x8C (0x822DE240 adds the think, a sensing
        // clears it), not a constant 0; unsensed, her point moves on at
        // her velocity when sensed (0x822D5468).
        let mut r = TargetRecord::default();
        r.sensed(Vec3::X, Vec3::Z * 10.0);
        let s = driver_sight(&r, true);
        assert_eq!((s.at, s.unseen, s.vehicle), (Vec3::X, 0.0, true));
        r.tick(1.5);
        let s = driver_sight(&r, false);
        assert_eq!(s.unseen, 1.5);
        assert!((s.at - Vec3::new(1.0, 0.0, 15.0)).length() < 1e-5);
    }

    use super::*;

    /// A pursuit's car past its leash, or wrecked, leaves its slot and the
    /// world; one a soldier took from the layers keeps its entry, and so
    /// does the one she sits in.
    #[test]
    fn a_pursuits_dropped_car_leaves_its_slot() {
        use crate::scene::tests::parked;
        let after = |taken: bool, wrecked: bool, hers: bool, far: f32| {
            let mut p = Pursuers::default();
            let arrival = Arrival {
                at: Vec3::ZERO,
                facing: Vec3::Z,
                velocity: Vec3::ZERO,
            };
            let mut physics = Physics::new();
            let entity = if taken {
                p.commandeer(0x77, "Vza", "x".into(), Vec3::ZERO);
                0x77
            } else {
                p.send(Kind::Car, "Vza", "x".into(), arrival)
            };
            let mut v = parked(Some(entity), None);
            let id = physics.add_vehicle(&v.spec, Vec3::ZERO, 0.0);
            (v.id, v.wrecked) = (Some(id), wrecked);
            let mut vehicles = [v];
            let she = Her {
                forward: Vec3::Z,
                size: 0.0,
                vehicle: hers.then_some(id),
                swimming: false,
            };
            p.drive(
                &mut physics,
                &mut vehicles,
                Vec3::X * far,
                Vec3::ZERO,
                hers,
                she,
                |_| Vec::new(),
                &|_| Vec::new(),
                0.1,
            );
            let there = physics.vehicle_transform(id).is_some();
            assert_eq!(there, vehicles[0].id.is_some());
            (vehicles[0].gone, there)
        };
        assert_eq!(after(false, false, false, 50.0), (false, true));
        assert_eq!(after(false, false, false, 5000.0), (true, false));
        assert_eq!(after(false, true, false, 50.0), (true, false));
        assert_eq!(after(false, true, true, 50.0), (false, false));
        assert_eq!(after(true, false, false, 5000.0), (false, false));
    }

    /// A pursuit's car, and one a soldier took, stop and hold their fire
    /// while she passes for their faction, and go for her again after; one
    /// of another faction is not fooled. (That a pursuer's task ends then:
    /// 0x822ADE08; that he stops is ours.)
    #[test]
    fn a_pursuits_car_stops_while_she_passes_for_its_faction() {
        use crate::scene::tests::parked;
        for (kind, taken) in [(Kind::Car, false), (Kind::Tank, false), (Kind::Car, true)] {
            let mut p = Pursuers::default();
            let entity = if taken {
                p.commandeer(0x77, "Vza", "x".into(), Vec3::ZERO);
                0x77
            } else {
                let arrival = Arrival {
                    at: Vec3::ZERO,
                    facing: Vec3::Z,
                    velocity: Vec3::ZERO,
                };
                p.send(kind, "Vza", "x".into(), arrival)
            };
            let mut physics = crate::npc::tests::ground();
            let mut v = parked(Some(entity), None);
            let id = physics.add_vehicle(&v.spec, Vec3::ZERO, 0.0);
            v.id = Some(id);
            let mut vehicles = [v];
            // At 8 m/s with her 60 m ahead, one think: whether the driver
            // only brakes, and whether the crew looks for her to fire at.
            let mut think = |p: &mut Pursuers, disguised_as| {
                p.disguised_as = disguised_as;
                let him = &mut p.out[0];
                him.held = CarInputs::default();
                (him.sees, him.sight_wait) = (false, 0.0);
                physics.set_vehicle_velocity(id, Vec3::Z * 8.0);
                let she = Her {
                    forward: Vec3::Z,
                    size: 5.0,
                    vehicle: None,
                    swimming: false,
                };
                p.drive(
                    &mut physics,
                    &mut vehicles,
                    Vec3::Z * 60.0,
                    Vec3::ZERO,
                    true,
                    she,
                    |_| Vec::new(),
                    &|_| Vec::new(),
                    1.0 / 60.0,
                );
                let him = &p.out[0];
                (him.held.brake == 1.0 && him.held.pedal == 0.0, him.sees)
            };
            let what = format!("{kind:?}, taken {taken}");
            assert_eq!(think(&mut p, None), (false, true), "{what}");
            assert_eq!(think(&mut p, Some("Vza")), (true, false), "{what}");
            assert_eq!(think(&mut p, None), (false, true), "{what}");
            assert_eq!(think(&mut p, Some("Chi")), (false, true), "{what}");
            // Still the pursuit's, not sent home.
            assert!(!p.out[0].leaving);
        }
    }

    #[test]
    fn an_assault_ends_with_its_foe_and_the_vehicle_goes_back_to_its_path() {
        let mut assaults = Assaults::default();
        assaults.out.insert(3, Assault::default());
        assert!(assaults.holds(3));
        let mut physics = Physics::new();
        assaults.drive(
            &mut physics,
            &mut [],
            &[],
            |_| Vec::new(),
            &|_| Vec::new(),
            0.1,
        );
        assert!(!assaults.holds(3));
    }
    // Cars come in only for her in a tank, by a road or driving, tanks
    // only for her in a tank or driving; each kind's gate shuts for 5
    // whole seconds after one of it is sent.
    #[test]
    fn units_come_for_some_states_and_wait_between() {
        use Kind::{Car, Tank};
        let mut p = Pursuers::default();
        assert!(p.may_send(Car, Standing::Driving));
        assert!(p.may_send(Car, Standing::Stopped));
        assert!(!p.may_send(Car, Standing::OffRoad));
        assert!(!p.may_send(Car, Standing::Heli));
        assert!(p.may_send(Tank, Standing::Tank));
        assert!(!p.may_send(Tank, Standing::Stopped));
        let a = Arrival {
            at: Vec3::ZERO,
            facing: Vec3::Z,
            velocity: Vec3::ZERO,
        };
        p.send(Car, "Vza", "M151".into(), a);
        assert!(!p.may_send(Car, Standing::Driving));
        assert!(p.may_send(Tank, Standing::Driving));
        p.tick(4.5);
        assert!(!p.may_send(Car, Standing::Driving));
        p.tick(0.5);
        assert!(p.may_send(Car, Standing::Driving));
        assert_eq!(p.out("Vza", Car), 1);
        assert_eq!(p.out("Vza", Tank), 0);
        p.call_off(None);
        assert_eq!(p.out("Vza", Car), 0);
    }
}
