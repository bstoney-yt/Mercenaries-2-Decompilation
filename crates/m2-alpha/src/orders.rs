//! The scripts' `Ai.Goal` orders that aren't a path or a place to go to
//! ([`m2_game::ai_order`]): what each person told to get into a seat or
//! out of one, stop, face, speak, attack or take off does about it, until
//! the order ends and its callback hears 1 (done) or 0 (failed).
//!
//! From the 360 code, the tasks a scripted goal becomes:
//!
//! - `Enter` (`HumanUse`): the seat is picked once
//!   ([`ai_board::pick_seat`], 0x8229D840), among those its `Role` allows
//!   that nobody sits in and nobody nearer has claimed. They run to its
//!   entrance at their `PursueSpeed` (`SprintSpeed` when the vehicle goes
//!   faster than that) and get on within the entrance's `UseDistance`, in
//!   three dimensions. Already in that vehicle: done. The seat taken
//!   meanwhile: another, or with none left it fails, as it does when the
//!   vehicle is wrecked or gone, or they cannot get there. One seated
//!   elsewhere gets out first.
//! - `Exit` (`HumanExit`, 0x822B2CF8): done once out; not in a seat, it
//!   fails (inferred).
//! - `Stop`: done below 1.45 m/s, on foot or at a car's, tank's or boat's
//!   wheel ([`crate::paths::PathMoves::brake`]); helicopters have no such
//!   task, so it fails.
//! - `Face` (`HumanTurn`): on foot only; done within 0.05 rad.
//! - `Speak` (`HumanConverse`): faces the one spoken to, and is done 30 s
//!   on (0x820BB1F8).
//! - `Attack`: the one at the gun fires at what they are given; a seen
//!   foe's goal weighs [`PERCEIVED`], so an order below that gives way to
//!   one and an order above it does not. Over once the target is dead
//!   (inferred).
//! - `HeliTakeoff`: up until 10 m off the ground
//!   ([`m2_engine::heli_pilot::HeliPilot::take_off`]).
//! - `MoveWithinBoundary` is never planned: it fails at once.
//!
//! Ours: an order for someone not in play, or a vehicle not loaded yet,
//! waits for them; the settling of a rider into a seat and out of it takes
//! no time. The goals of one AI wait their turn in the scripts' world
//! ([`m2_game::goal_queue`]), so one order at a time gets here.

use std::collections::HashMap;

use m2_engine::ai_board::{self, Boarding, Claims};
use m2_engine::ai_mover::TargetKind;
use m2_engine::seats;
use m2_game::ai_order::{Aim, Order};
use m2_game::events::World as _;
use m2_game::mission::Mission;
use m2_math::glam::{Mat4, Vec3};

use crate::game::Game;
use crate::mission::{Fleet, bring_out};
use crate::npc::{HER, ORDERED, WAY_REACH};
use crate::scene::ParkedVehicle;

/// What an `Attack` goal for a foe an AI sees weighs.
pub const PERCEIVED: f32 = 9.0;
/// `HumanTurn` is done this near its heading, radians.
pub const FACED: f32 = 0.05;
/// `HumanConverse` is done this long on, seconds (0x820BB1F8).
pub const SPEAK_FOR: f32 = 30.0;

/// How an order stands after a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Running,
    Done,
    Failed,
    /// Nobody to carry it out any more: its callback is not called.
    Dropped,
}

/// Where someone getting into a vehicle is with it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Boards {
    #[default]
    Picking,
    /// On their way to this seat; `stuck`: their way ended short of it.
    Going { to: Boarding, stuck: bool },
    /// Called to a thing of the world's with seats (a bench).
    Bench,
}

#[derive(Clone, Copy, Debug)]
struct Running {
    order: Order,
    boards: Boards,
    clock: f32,
}

/// What the order's person is told to attack, for the crews' guns and
/// drivers ([`crate::combat::Combat::ordered`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    pub at: Vec3,
    /// Its number in a mind's attack slot: [`HER`], or [`ORDERED`].
    pub who: u32,
    /// The seat they sit in (its name, hashed), if known.
    pub seat: Option<u32>,
    /// They drive.
    pub driver: bool,
    pub priority: f32,
}

impl Target {
    /// Whether it goes before a foe the crew sees.
    pub fn outranks_a_foe(&self) -> bool {
        self.priority > PERCEIVED
    }
}

/// The orders being carried out, by who has each.
#[derive(Debug, Default)]
pub struct Orders {
    running: HashMap<u32, Running>,
    claims: Claims,
}

impl Orders {
    /// `guid` is to carry out `order` from now on.
    pub fn give(&mut self, guid: u32, order: Order) {
        self.running.insert(
            guid,
            Running {
                order,
                boards: Boards::default(),
                clock: 0.0,
            },
        );
    }

    /// `guid` has another goal, or none: its order is forgotten, its
    /// callback not called. Whether it had one.
    pub fn cancel(&mut self, guid: u32) -> bool {
        self.claims.retain(|_, c| c.claimant != guid);
        self.running.remove(&guid).is_some()
    }

    /// `guid` came to the end of the way they were sent: whether that was
    /// for their order, so no goal of theirs is done by it.
    pub fn way_ended(&mut self, guid: u32) -> bool {
        match self.running.get_mut(&guid) {
            Some(r) => {
                if let Boards::Going { stuck, .. } = &mut r.boards {
                    *stuck = true;
                }
                true
            }
            None => false,
        }
    }

    /// Carries the orders out for `dt`: those that ended, and whether each
    /// was done.
    pub(crate) fn step(
        &mut self,
        game: &mut Game,
        mission: &mut Mission,
        fleet: &mut Fleet,
        dt: f32,
    ) -> Vec<(u32, bool)> {
        self.claims.retain(|_, c| {
            c.hold -= dt;
            c.hold > 0.0
        });
        game.combat.ordered.clear();
        {
            let w = mission.world().borrow();
            let alive = |g: &u32| w.objects.get(g).is_some_and(|o| o.alive);
            let flies = |pilot: u32, v: u32| alive(&pilot) && w.driver_of(v) == Some(pilot);
            game.gunships.check_pilots(flies);
        }
        let mut who: Vec<u32> = self.running.keys().copied().collect();
        who.sort_unstable();
        let mut ended = Vec::new();
        for guid in who {
            let Some(mut r) = self.running.remove(&guid) else {
                continue;
            };
            let lives = (mission.world().borrow().objects.get(&guid)).is_some_and(|o| o.alive);
            let status = if lives {
                self.carry_out(guid, &mut r, (game, mission, fleet), dt)
            } else {
                Status::Dropped
            };
            if status == Status::Running {
                self.running.insert(guid, r);
                continue;
            }
            self.claims.retain(|_, c| c.claimant != guid);
            game.scene.people.release(guid);
            game.gunships.hold(guid);
            eprintln!("orders: {status:?}: {:x?} of {guid:#x}", r.order);
            match status {
                Status::Done => ended.push((guid, true)),
                Status::Failed => ended.push((guid, false)),
                Status::Running | Status::Dropped => {}
            }
        }
        ended
    }

    fn carry_out(
        &mut self,
        guid: u32,
        r: &mut Running,
        (game, mission, fleet): (&mut Game, &mut Mission, &mut Fleet),
        dt: f32,
    ) -> Status {
        let riding = mission.world().borrow().vehicle_of(guid);
        match r.order {
            Order::MoveWithinBoundary => Status::Failed,
            Order::Enter { target, role } => {
                self.enter(guid, (target, role), r, (game, mission, fleet))
            }
            Order::Exit if riding.is_none() => Status::Failed,
            Order::Exit => {
                bring_out(game, mission, fleet, guid);
                Status::Done
            }
            // One at the wheel brakes ([`crate::paths`] tells its end).
            Order::Stop => match riding {
                Some(v) => {
                    let drives = mission.world().borrow().driver_of(v) == Some(guid);
                    let i = vehicle_index(&game.scene.vehicles, v);
                    match i.map(|i| &game.scene.vehicles[i]) {
                        Some(car) if drives && !car.spec.is_helicopter() => {
                            game.paths.brake(v, guid);
                            Status::Dropped
                        }
                        _ => Status::Failed,
                    }
                }
                None => match game.scene.people.speed(guid) {
                    Some(v) if v < crate::npc::STOPPED_BELOW => Status::Done,
                    _ => Status::Running,
                },
            },
            Order::Face(_) | Order::Speak(_) if riding.is_some() => Status::Failed,
            Order::Face(aim) => match turn_to(game, mission, guid, aim) {
                Turn::Gone => Status::Failed,
                Turn::Faced => Status::Done,
                Turn::Turning => Status::Running,
            },
            Order::Speak(aim) => {
                let turn = turn_to(game, mission, guid, aim);
                if turn == Turn::Faced || r.clock > 0.0 {
                    r.clock += dt;
                }
                match turn {
                    Turn::Gone => Status::Failed,
                    _ if r.clock > SPEAK_FOR => Status::Done,
                    _ => Status::Running,
                }
            }
            Order::Attack { aim, priority } => {
                let Some(at) = place(mission, aim) else {
                    return Status::Done;
                };
                let hers = aim == Aim::Object(m2_game::mission::PLAYER);
                let Some(v) = riding else {
                    let kind = target_kind(game, aim);
                    let people = &mut game.scene.people;
                    people.send_at(guid, at, priority > PERCEIVED, kind);
                    return Status::Running;
                };
                let (seat, driver) = {
                    let w = mission.world().borrow();
                    let seat = w.seats.seat_of(guid).and_then(|s| w.seats.get(s));
                    (seat.map(|s| s.name), w.driver_of(v) == Some(guid))
                };
                if let Some(i) = vehicle_index(&game.scene.vehicles, v)
                    && game.scene.vehicles[i].spec.is_helicopter()
                {
                    // Only at her: a gunship's pilot knows no other foe yet.
                    if driver && hers {
                        let label = &game.scene.vehicles[i].spec.label;
                        game.gunships.order(v, guid, label, true);
                    }
                    return Status::Running;
                }
                let target = Target {
                    at: at + Vec3::Y,
                    who: if hers { HER } else { ORDERED },
                    seat,
                    driver,
                    priority,
                };
                game.combat.ordered.entry(v).or_default().push(target);
                Status::Running
            }
            Order::HeliTakeoff => {
                // A delivery's goes up with the `MoveTo` that follows.
                if game.scene.flights.flying(guid) {
                    return Status::Done;
                }
                let Some(v) = riding else {
                    return Status::Failed;
                };
                let Some(i) = vehicle_index(&game.scene.vehicles, v) else {
                    return Status::Running;
                };
                if !game.scene.vehicles[i].spec.is_helicopter() {
                    return Status::Failed;
                }
                let label = &game.scene.vehicles[i].spec.label;
                if game.gunships.order(v, guid, label, false) {
                    Status::Done
                } else {
                    Status::Running
                }
            }
        }
    }

    /// A step of getting into `target`.
    fn enter(
        &mut self,
        guid: u32,
        (target, role): (u32, i32),
        r: &mut Running,
        (game, mission, fleet): (&mut Game, &mut Mission, &mut Fleet),
    ) -> Status {
        let (riding, there) = {
            let w = mission.world().borrow();
            let there = w.objects.get(&target).map(|o| o.alive);
            (w.vehicle_of(guid), there)
        };
        if riding == Some(target) {
            return Status::Done;
        }
        if let Some(i) = bench(game, target) {
            return sit_down(game, guid, i, r);
        }
        if there != Some(true) {
            return Status::Failed;
        }
        if riding.is_some() {
            bring_out(game, mission, fleet, guid);
            return Status::Running;
        }
        let Some(at) = game.scene.people.place_of(guid) else {
            return Status::Running;
        };
        let car = vehicle_index(&game.scene.vehicles, target);
        if car.is_some_and(|i| game.scene.vehicles[i].wrecked) {
            return Status::Failed;
        }
        let taken = taken(game, mission, target);
        let claims = &self.claims;
        let free = |seat: u32, d2: f32| {
            let score = seats::claim_score(d2);
            !taken.contains(&seat) && ai_board::may_claim(claims, target, seat, guid, score)
        };
        // Where it is now, and the seat: theirs while it is free.
        let picked = {
            let Some((spec, place)) = vehicle(game, target) else {
                return Status::Running;
            };
            let faster = |own: f32| spec.tuning.max_speed.is_some_and(|v| v > own);
            let again = match r.boards {
                Boards::Going { to, stuck } if !taken.contains(&to.seat) => {
                    let e = spec.entrances.iter().find(|e| e.0.name == to.entrance);
                    e.map(|e| {
                        let at = place.transform_point3(e.1);
                        (Boarding { at, ..to }, stuck)
                    })
                }
                _ => None,
            };
            let to = again.or_else(|| {
                let b = ai_board::pick_seat(spec, place, at, role, free)?;
                Some((b, false))
            });
            to.map(|(to, stuck)| (to, stuck, game.scene.people.hurry(guid, faster)))
        };
        let Some((to, stuck, pace)) = picked else {
            return Status::Failed;
        };
        let score = seats::claim_score(at.distance_squared(to.at));
        if !ai_board::claim(&mut self.claims, target, to.seat, guid, score) {
            // Someone nearer has it: another seat at the next step.
            r.boards = Boards::Picking;
            return Status::Running;
        }
        // (No nearer than the end of their way brings them.)
        if at.distance(to.at) <= to.reach.max(WAY_REACH) {
            get_on(game, mission, fleet, guid, target, &to);
            return Status::Done;
        }
        if stuck {
            return Status::Failed;
        }
        if r.boards == Boards::Picking {
            eprintln!(
                "orders: {guid:#x} goes for seat {} of {target:#x}, {:.1} m off",
                m2_engine::population::seat_name(to.seat),
                at.distance(to.at)
            );
            game.scene.people.walk(guid, vec![to.at]);
        }
        game.scene.people.steer(guid, to.at, pace);
        r.boards = Boards::Going { to, stuck };
        Status::Running
    }
}

/// The scene's vehicle the scripts know as `g`.
pub fn vehicle_index(vehicles: &[ParkedVehicle], g: u32) -> Option<usize> {
    let its = |v: &ParkedVehicle| v.guid.or(v.spot.map(|s| s.0)) == Some(g);
    vehicles.iter().position(its)
}

/// Where the scripts' vehicle `g` is in play, and what it is.
fn vehicle(game: &Game, g: u32) -> Option<(&m2_engine::VehicleSpec, Mat4)> {
    if let Some(i) = vehicle_index(&game.scene.vehicles, g) {
        let v = &game.scene.vehicles[i];
        let place = game
            .scene
            .world
            .as_ref()?
            .physics
            .vehicle_transform(v.id?)?;
        return Some((&v.spec, place));
    }
    game.scene.flights.copter(g)
}

/// The seats of `g` somebody sits in, by name.
fn taken(game: &Game, mission: &Mission, g: u32) -> Vec<u32> {
    let w = mission.world().borrow();
    let mut out: Vec<u32> = (w.objects.iter())
        .filter(|(_, o)| o.vehicle == Some(g))
        .filter_map(|(&rider, _)| Some(w.seats.get(w.seats.seat_of(rider)?)?.name))
        .collect();
    if let Some(i) = vehicle_index(&game.scene.vehicles, g) {
        let crew = &game.scene.vehicles[i].crew;
        out.extend(crew.iter().map(|c| crate::hijack::seat_hash(&c.0)));
    }
    out
}

/// `guid` is in their seat: out of play, drawn as one of its crew, and
/// the scripts hear of it.
fn get_on(
    game: &mut Game,
    mission: &mut Mission,
    fleet: &mut Fleet,
    guid: u32,
    target: u32,
    to: &Boarding,
) {
    let seat = m2_engine::population::seat_name(to.seat);
    eprintln!("orders: {guid:#x} gets into {target:#x} for their order ({seat})");
    game.scene.people.clear_goals(guid);
    if let Some(world) = &mut game.scene.world {
        game.scene
            .people
            .ride_elsewhere(&mut world.physics, guid, to.at);
    }
    let name = {
        let mut w = mission.world().borrow_mut();
        w.seat_named(guid, target, !to.driver, Some(to.seat));
        w.objects.get(&guid).map(|o| o.name.clone())
    };
    join_crew(
        &mut game.scene.vehicles,
        target,
        to.seat,
        name.unwrap_or_default(),
    );
    fleet.sits(guid, target, to.seat);
}

/// `who` (a template's name) is one of the crew of the scripts' vehicle `g`,
/// in its seat named `seat` (hashed), in place of anyone there.
pub fn join_crew(vehicles: &mut [ParkedVehicle], g: u32, seat: u32, who: String) {
    if let Some(i) = vehicle_index(vehicles, g) {
        leave_crew(vehicles, g, seat);
        let seat = m2_engine::population::seat_name(seat);
        vehicles[i].crew.push((seat, who));
    }
}

/// Nobody of the crew of the scripts' vehicle `g` is in its seat named
/// `seat` (hashed) any more.
pub fn leave_crew(vehicles: &mut [ParkedVehicle], g: u32, seat: u32) {
    if let Some(i) = vehicle_index(vehicles, g) {
        vehicles[i]
            .crew
            .retain(|c| crate::hijack::seat_hash(&c.0) != seat);
    }
}

/// The placed object `g` is, if it is a thing people sit at.
fn bench(game: &Game, g: u32) -> Option<usize> {
    let index = &game.scene.world.as_ref()?.index;
    let i = index.objects.iter().position(|o| o.entity == g)?;
    let t = index.objects[i].template;
    index.template_db.social_use.contains_key(&t).then_some(i)
}

/// A step of sitting down at placed object `i`.
fn sit_down(game: &mut Game, guid: u32, i: usize, r: &mut Running) -> Status {
    let people = &mut game.scene.people;
    let Some(who) = people.index_of(guid) else {
        return Status::Running;
    };
    if r.boards == Boards::Bench {
        let n = &people.npcs[who];
        return match n.using() {
            Some(_) if n.seated_at_use() => Status::Done,
            Some(_) => Status::Running,
            None => Status::Failed,
        };
    }
    let Some(world) = &game.scene.world else {
        return Status::Running;
    };
    let source = game.scene.source.as_mut();
    if !game.social.send(&world.index, source, people, i, who) {
        return Status::Failed;
    }
    r.boards = Boards::Bench;
    Status::Running
}

/// Where `aim` is; `None` once the object is dead or gone.
fn place(mission: &Mission, aim: Aim) -> Option<Vec3> {
    match aim {
        Aim::Place(p) => Some(Vec3::from(p)),
        Aim::Object(g) => {
            let w = mission.world().borrow();
            let o = w.objects.get(&g).filter(|o| o.alive)?;
            Some(Vec3::from(*o.position))
        }
    }
}

/// What a soldier sent at `aim` throws his grenades at, or not
/// ([`TargetKind::takes_grenades`]): a vehicle by its kind, her as she is
/// to all of them. A bare place has no record in the 360: taken as a
/// person, so he throws there as before (invented).
fn target_kind(game: &Game, aim: Aim) -> TargetKind {
    let people = &game.scene.people;
    match aim {
        Aim::Object(m2_game::mission::PLAYER) => people.her_kind,
        Aim::Object(g) => {
            let mut vehicles = game.scene.vehicles.iter();
            match vehicles.find(|v| v.guid == Some(g)) {
                Some(v) => v.spec.target_kind(),
                None if people.place_of(g).is_some() => TargetKind::Person,
                None => TargetKind::Other,
            }
        }
        Aim::Place(_) => TargetKind::Person,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Turn {
    Gone,
    Turning,
    Faced,
}

/// Has `guid` face `aim`.
fn turn_to(game: &mut Game, mission: &Mission, guid: u32, aim: Aim) -> Turn {
    let Some(to) = place(mission, aim) else {
        return Turn::Gone;
    };
    let people = &mut game.scene.people;
    people.heed(guid, to);
    match people.off_heading(guid, to) {
        Some(off) if off <= FACED => Turn::Faced,
        _ => Turn::Turning,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_way_walked_for_an_order_ends_no_goal() {
        let mut o = Orders::default();
        assert!(!o.way_ended(7), "no order: the route was a goal's own");
        o.give(7, Order::Enter { target: 9, role: 4 });
        assert!(o.way_ended(7));
        assert!(o.cancel(7));
        assert!(!o.way_ended(7));
        assert!(!o.cancel(7));
    }

    // What one sent at an object holds for its kind (0x822C6B78 asks it
    // before a grenade): a vehicle's own, hers by what she drives, and for
    // a thing that is neither vehicle nor person none he throws at.
    #[test]
    fn one_sent_at_a_vehicle_knows_its_kind() {
        use crate::scene::Scene;
        let mut scene = Scene::new(&mut m2_render::NullBackend::new()).unwrap();
        for (guid, kind) in [(70, "car"), (71, "tank")] {
            let mut spec = crate::npc::tests::tank(Default::default());
            spec.kind = kind.into();
            spec.tracked = kind == "tank";
            let mut v = crate::tank_grenade_check::parked(spec, None);
            v.guid = Some(guid);
            scene.vehicles.push(v);
        }
        scene.people.her_kind = TargetKind::Boat;
        let camera = crate::camera::FlyCamera::looking_at(Vec3::Y, Vec3::ZERO);
        let game = Game::new(scene, camera);
        let of = |aim| target_kind(&game, aim);
        assert_eq!(of(Aim::Object(70)), TargetKind::Car);
        assert_eq!(of(Aim::Object(71)), TargetKind::Tank);
        assert_eq!(of(Aim::Object(99)), TargetKind::Other);
        assert_eq!(of(Aim::Object(m2_game::mission::PLAYER)), TargetKind::Boat);
        assert_eq!(of(Aim::Place([0.0; 3])), TargetKind::Person);
    }

    /// `"MedPri"` as the scripts write it is the default, 4.5: a foe in
    /// sight goes before it; `"hiPri"`, 14, goes before the foe.
    #[test]
    fn an_order_outranks_a_seen_foe_by_its_priority() {
        let t = |priority| Target {
            at: Vec3::ZERO,
            who: ORDERED,
            seat: None,
            driver: true,
            priority,
        };
        assert!(t(14.0).outranks_a_foe());
        assert!(!t(4.5).outranks_a_foe());
    }
}
