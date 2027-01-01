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
//!   A thing people sit at (a bench, OilCon021's chair) is got on by its
//!   seat too, and one ordered onto it stays ([`crate::social::Social::send`]).
//! - `Exit` (`HumanExit`, 0x822B2CF8): done once out, of a vehicle or of
//!   such a thing's seat; still in it after [`EXIT_FOR`], it fails; not in
//!   a seat, it fails (inferred).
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
use m2_engine::{StaticKey, seats};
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

/// `HumanExit` fails when they are still in their seat after this long,
/// seconds (0x820BAF84, read at 0x822B2CF8).
pub const EXIT_FOR: f32 = 5.0;

/// How an order stands after a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Running,
    Done,
    /// Not done, and why, for the log.
    Failed(&'static str),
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
    /// Called to a thing of the world's with seats (a bench), or getting
    /// off it.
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
        off_what_is_gone(game);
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
                Status::Failed(_) => ended.push((guid, false)),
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
            Order::MoveWithinBoundary => Status::Failed("not carried out here"),
            Order::Enter { target, role } => {
                self.enter(guid, (target, role), r, (game, mission, fleet))
            }
            Order::Exit if riding.is_none() => get_up(game, guid, r, dt),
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
                        _ => Status::Failed("they drive nothing that brakes"),
                    }
                }
                None => match game.scene.people.speed(guid) {
                    Some(v) if v < crate::npc::STOPPED_BELOW => Status::Done,
                    _ => Status::Running,
                },
            },
            Order::Face(_) | Order::Speak(_)
                if riding.is_some() || game.scene.people.seated_by_order(guid) =>
            {
                Status::Failed("they are seated")
            }
            Order::Face(aim) => match turn_to(game, mission, guid, aim) {
                Turn::Gone => Status::Failed("whom or what they were to face is gone"),
                Turn::Faced => Status::Done,
                Turn::Turning => Status::Running,
            },
            Order::Speak(aim) => {
                let turn = turn_to(game, mission, guid, aim);
                if turn == Turn::Faced || r.clock > 0.0 {
                    r.clock += dt;
                }
                match turn {
                    Turn::Gone => Status::Failed("whom or what they were to face is gone"),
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
                    game.scene.people.send_at(guid, at, priority > PERCEIVED);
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
                    return Status::Failed("they are in no vehicle");
                };
                let Some(i) = vehicle_index(&game.scene.vehicles, v) else {
                    return Status::Running;
                };
                if !game.scene.vehicles[i].spec.is_helicopter() {
                    return Status::Failed("their vehicle is no helicopter");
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
        if let Some(thing) = bench(game, target) {
            return sit_down(game, guid, thing, r);
        }
        if there != Some(true) {
            return Status::Failed("it is destroyed or not in the world");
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
            return Status::Failed("it is a wreck");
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
            return Status::Failed("no free seat for the role");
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
            return Status::Failed("they cannot get there");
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

/// The thing people sit at that `g` is, if it is one: an object of the
/// island's, or one a state layer places (OilCon021's `UPseat`).
fn bench(game: &Game, g: u32) -> Option<StaticKey> {
    let index = &game.scene.world.as_ref()?.index;
    let (key, o) = match index.objects.iter().position(|o| o.entity == g) {
        Some(i) => (StaticKey::Object(i), &index.objects[i]),
        None => (StaticKey::Entity(g), index.state_objects.get(&g)?),
    };
    let usable = &index.template_db.social_use;
    usable.contains_key(&o.template).then_some(key)
}

/// Whether the thing `key` can still be sat at: a state layer's stands
/// where the layer has it, whole. (The island's own: [`crate::social`].)
fn stands(game: &Game, key: StaticKey) -> bool {
    let StaticKey::Entity(e) = key else {
        return true;
    };
    let props = &game.scene.props;
    props.get(e).is_some_and(|(p, _)| !p.wrecked) && props.knocked_loose(e).is_none()
}

/// Those at a state layer's thing that broke, was knocked away or went
/// with its layer give it up, as at the island's own.
fn off_what_is_gone(game: &mut Game) {
    for who in 0..game.scene.people.npcs.len() {
        let using = game.scene.people.npcs[who].using();
        if using.is_some_and(|u| !stands(game, u.0)) {
            game.scene.people.npcs[who].drop_use();
        }
    }
}

/// A step of `Exit` for someone in no vehicle: up from the thing they sit
/// at.
fn get_up(game: &mut Game, guid: u32, r: &mut Running, dt: f32) -> Status {
    let people = &mut game.scene.people;
    let Some(who) = people.index_of(guid) else {
        return Status::Failed("they are not in play");
    };
    let n = &mut people.npcs[who];
    if r.boards != Boards::Bench && !n.seated_at_use() {
        // One still on their way to it does not go on ([`crate::npc::Npc::leave_use`]).
        n.leave_use();
        return Status::Failed("they are in no seat");
    }
    r.boards = Boards::Bench;
    if !n.leave_use() {
        return Status::Done;
    }
    r.clock += dt;
    if r.clock > EXIT_FOR {
        Status::Failed("still in the seat after 5 s")
    } else {
        Status::Running
    }
}

/// A step of sitting down at the thing `key`.
fn sit_down(game: &mut Game, guid: u32, key: StaticKey, r: &mut Running) -> Status {
    if !stands(game, key) {
        return Status::Failed("it does not stand whole where its layer has it");
    }
    let people = &mut game.scene.people;
    let Some(who) = people.index_of(guid) else {
        return Status::Running;
    };
    if r.boards == Boards::Bench {
        let n = &people.npcs[who];
        return match n.using() {
            Some(_) if n.seated_at_use() => Status::Done,
            Some(_) => Status::Running,
            None => Status::Failed(n.gave_up().unwrap_or("they left it")),
        };
    }
    let Some(world) = &game.scene.world else {
        return Status::Running;
    };
    let source = game.scene.source.as_mut();
    if let Err(no) = game.social.send(&world.index, source, people, key, who) {
        return Status::Failed(no.why());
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

    const MAN: u32 = 7;
    const CHAIR: u32 = 9;
    const DT: f32 = 1.0 / 60.0;
    const SEAT_AT: Vec3 = Vec3::new(1.5, 0.4, 0.0);

    /// `MAN` stands 1.5 m from `CHAIR`, a chair with one seat a state layer
    /// placed, whose own uses last 20 s; its clips take a second each. His
    /// body has other bones than the people's rig, as the OC Soldier's has.
    fn by_a_layers_chair() -> (Game, Mission, Fleet) {
        use crate::npc::{Brain, Npc, tests::ground};
        use m2_assets::animation_table::{ANY, AnimationTable};
        use m2_assets::name_hash;
        use m2_engine::world::ObjectPlacement;
        use m2_math::glam::Quat;
        const TEMPLATE: u32 = 0x9000_0001;
        const MODEL: u32 = 5;
        const SEAT: u32 = 11;
        const NODE: u32 = 12;
        let mut index = m2_engine::WorldIndex::default();
        let placed = ObjectPlacement {
            entity: CHAIR,
            model: MODEL,
            position: SEAT_AT.with_y(0.0),
            rotation: Quat::IDENTITY,
            named: false,
            fade: None,
            template: TEMPLATE,
        };
        index.state_objects.insert(CHAIR, placed);
        let db = &mut index.template_db;
        let used = m2_engine::social_use::SocialUse {
            kind: 2,
            range: 5.0,
            rest: 60.0,
            duration: 20.0,
        };
        db.social_use.insert(TEMPLATE, used);
        db.animation_sets.insert(TEMPLATE, (1, 2));
        let seat = seats::Seat {
            name: SEAT,
            hardpoint: Some(NODE),
            driver: true,
            gunner: false,
            hijackable: false,
            player_use: false,
            toss_speed: 0.0,
            min_ditch_speed: 0.0,
            die_action: Default::default(),
            rows: Vec::new(),
            links: Vec::new(),
            turret: None,
            flags: Default::default(),
            camera: None,
        };
        let chair = seats::VehicleSeats {
            seats: vec![seat],
            ..Default::default()
        };
        db.vehicle_seats.insert(TEMPLATE, chair.into());
        // Clip 1 sits, 2 gets on, 3 gets off; a table's row 0 is skipped.
        let actions = ["Idle", "EnterVehicle", "ExitVehicle"];
        let named = actions.iter().zip(100..).map(|(a, handle)| {
            let (stance, action) = (name_hash("InVehicle"), name_hash(a));
            [stance, action, ANY, ANY, SEAT, ANY, ANY, ANY, handle]
        });
        let rows: Vec<[u32; 9]> = std::iter::once([ANY; 9]).chain(named).collect();
        let columns = [
            "Stance",
            "Action",
            "AimState",
            "Tandem",
            "Seat",
            "Target",
            "ActionDirection",
            "DamageDirection",
            "AnimationHandles",
        ]
        .map(|c| (c, 4));
        let actions =
            AnimationTable::from_rows(&columns, &rows.iter().map(|r| &r[..]).collect::<Vec<_>>());
        let columns = [
            "Handle",
            "VehicleClass",
            "VehicleName",
            "SeatName",
            "MountedEquipmentClass",
            "MountedEquipmentName",
            "Animation",
        ]
        .map(|c| (c, 4));
        let rows = [ANY, 1, 2, 3].map(|clip| match clip {
            ANY => [ANY; 7],
            _ => [99 + clip, 1, 2, SEAT, ANY, ANY, clip],
        });
        let vehicles =
            AnimationTable::from_rows(&columns, &rows.iter().map(|r| &r[..]).collect::<Vec<_>>());

        let mut scene = crate::Scene::new(&mut m2_render::NullBackend::new()).unwrap();
        let mut world = m2_engine::World::by_hand(index).unwrap();
        world.physics = ground();
        scene.world = Some(world);
        scene.props.show_for_test(CHAIR, placed.position);
        let tables = (actions.clone(), vehicles.clone());
        let rig = crate::scene::tests::soldiers_rig(&mut scene, 4, tables);
        let post = Brain::Post { facing: 0.0 };
        let mut n = Npc::new(0, &rig, Vec3::ZERO, 0.0, post, Some(MAN));
        n.landed = true;
        scene.people.npcs.push(n);
        let mut game = Game::new(scene, crate::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z));
        let nodes = vec![(NODE, Mat4::from_translation(Vec3::Y * SEAT_AT.y))];
        game.social = crate::social::Social::by_hand(MODEL, nodes, (actions, vehicles));

        let data = m2_game::mission::GameData::default();
        let mission = Mission::new(data, "Mattias", [0.0; 3]).unwrap();
        for (g, name) in [(MAN, "MailTalk"), (CHAIR, "UPseat")] {
            let o = m2_game::api::Object::new(name, [0.0; 3]);
            mission.world().borrow_mut().insert(g, o);
        }
        (game, mission, Fleet::default())
    }

    /// `seconds` of the orders and of the man: the orders that ended.
    fn run(
        o: &mut Orders,
        (game, mission, fleet): &mut (Game, Mission, Fleet),
        seconds: f32,
    ) -> Vec<(u32, bool)> {
        let mut ended = Vec::new();
        for _ in 0..(seconds / DT).round() as u32 {
            ended.extend(o.step(game, mission, fleet, DT));
            let physics = &mut game.scene.world.as_mut().unwrap().physics;
            game.scene.people.update(physics, &[], Vec3::ZERO, None, DT);
        }
        ended
    }

    const ON: Order = Order::Enter {
        target: CHAIR,
        role: 4,
    };

    /// OilCon021's man (vz_6de0c204 lines 196-337): told onto the chair of
    /// his layer he sits, and the order is done; he stays past the chair's
    /// own 20 s; told out he gets up, and that order is done too, so the
    /// script goes on to have him face her.
    #[test]
    fn one_ordered_onto_a_layers_chair_sits_until_ordered_off() {
        let mut o = Orders::default();
        let mut play = by_a_layers_chair();
        o.give(MAN, ON);
        assert_eq!(run(&mut o, &mut play, 3.0), [(MAN, true)]);
        let man = |play: &(Game, Mission, Fleet)| {
            let n = &play.0.scene.people.npcs[0];
            (n.seated_at_use(), n.character.position)
        };
        assert_eq!(man(&play), (true, SEAT_AT));
        run(&mut o, &mut play, 30.0);
        assert!(man(&play).0, "he got up by himself");
        // Seated he turns to nobody: it fails, as in a vehicle.
        o.give(MAN, Order::Face(Aim::Place([0.0, 0.0, 9.0])));
        assert_eq!(run(&mut o, &mut play, 0.1), [(MAN, false)]);
        // Off: not at once, but by the clip.
        o.give(MAN, Order::Exit);
        assert_eq!(run(&mut o, &mut play, 0.5), []);
        assert!(man(&play).0);
        assert_eq!(run(&mut o, &mut play, 1.5), [(MAN, true)]);
        assert!(!man(&play).0);
        o.give(MAN, Order::Face(Aim::Place([0.0, 0.0, 9.0])));
        assert_eq!(run(&mut o, &mut play, 5.0), [(MAN, true)]);
    }

    /// The whole way of OilCon021's man, by a script of our own that asks
    /// for the same things in the same order: he sits; she comes within
    /// 4 m and he is told off the chair, then to face the one the event
    /// named, again every 4 s, with the role `Idle` after it. He turns to
    /// her (and again, having stepped back towards his post between), and
    /// no script fails.
    #[test]
    fn one_told_off_his_chair_as_she_comes_turns_to_her() {
        use m2_game::api::Command;
        let mut o = Orders::default();
        let mut play = by_a_layers_chair();
        let stand = |play: &(Game, Mission, Fleet), at: Vec3| {
            let mut w = play.1.world().borrow_mut();
            let her = w.objects.get_mut(&m2_game::mission::PLAYER).unwrap();
            *her.position = at.to_array();
        };
        // Behind him as he first stands and as he sits.
        let near = Vec3::new(0.5, 0.0, -2.5);
        stand(&play, Vec3::Z * -20.0);
        play.1
            .lua()
            .load(
                r#"
                local man = Pg.GetGuidByName("MailTalk")
                local face
                function face(task, who)
                    Ai.Goal({ AIGuid = man, Target = who[1], Goal = "Face", Position = true,
                        Priority = "hiPri" })
                    Event.Create(Event.TimerRelative, { 4 }, face, { task, who })
                    Ai.Role({ AIGuid = man, Role = "Idle", Priority = "hiPri" })
                end
                local function off(task, who)
                    Ai.Goal({ AIGuid = man, Goal = "Exit", Priority = "hiPri", Force = true,
                        Callback = face, CallbackData = { task, who } })
                end
                Ai.Goal({ AIGuid = man, Target = Pg.GetGuidByName("UPseat"), Goal = "Enter",
                    Priority = "hiPri", Callback = function(task)
                        Ai.Goal({ AIGuid = man, Goal = "Idle", Priority = "hiPri" })
                        Event.Create(Event.ObjectProximity,
                            { Player.GetAnyCharacter(), man, "<", 4, false, false },
                            off, { task })
                    end, CallbackData = { {} } })
                "#,
            )
            .exec()
            .unwrap();
        let mut told = Vec::new();
        let mut log = Vec::new();
        let mut go = |play: &mut (Game, Mission, Fleet), seconds: f32| {
            for _ in 0..(seconds / DT).round() as u32 {
                play.1.tick(f64::from(DT));
                for c in play.1.take_commands() {
                    match c {
                        Command::Order { guid: MAN, order } => {
                            told.push(order);
                            o.give(MAN, order);
                        }
                        Command::Follow { guid, .. } => {
                            play.0.scene.people.follow(guid, None, None);
                        }
                        _ => {}
                    }
                }
                for (who, done) in run(&mut o, play, DT) {
                    play.1.goal_ended(who, done);
                }
                log.extend(play.1.take_log());
            }
        };
        go(&mut play, 5.0);
        assert!(play.0.scene.people.npcs[0].seated_at_use());
        stand(&play, near);
        go(&mut play, 8.0);
        assert!(!play.0.scene.people.npcs[0].seated_at_use());
        let face = Order::Face(Aim::Place(near.to_array()));
        assert_eq!(told[1..], [Order::Exit, face, face]);
        let off = play.0.scene.people.off_heading(MAN, near).unwrap();
        assert!(off < 0.1, "{off} radians off her");
        let failed: Vec<_> = log.iter().filter(|l| l.contains("error")).collect();
        assert!(failed.is_empty(), "{failed:?}");
    }

    /// `Exit` to one still on their way to the chair: it fails, as they are
    /// in no seat, and they do not go on to sit down.
    #[test]
    fn exit_on_the_way_to_a_chair_ends_the_walk() {
        let mut o = Orders::default();
        let mut play = by_a_layers_chair();
        // Out of the entrance's reach, so that they have to walk.
        play.0.scene.people.npcs[0].character.position = Vec3::X * -6.0;
        o.give(MAN, ON);
        assert_eq!(run(&mut o, &mut play, 0.2), []);
        let man = |play: &(Game, Mission, Fleet)| {
            let n = &play.0.scene.people.npcs[0];
            (n.using().is_some(), n.seated_at_use())
        };
        assert_eq!(man(&play), (true, false), "on his way");
        o.give(MAN, Order::Exit);
        assert_eq!(run(&mut o, &mut play, 0.1), [(MAN, false)]);
        assert_eq!(man(&play), (false, false));
        run(&mut o, &mut play, 10.0);
        assert_eq!(man(&play), (false, false), "he went on to sit");
    }

    /// `Exit` fails for one on their feet, and for one still in the seat
    /// after 5 s (0x822B2CF8).
    #[test]
    fn exit_fails_on_foot_and_after_five_seconds() {
        let mut o = Orders::default();
        let mut play = by_a_layers_chair();
        o.give(MAN, Order::Exit);
        assert_eq!(run(&mut o, &mut play, 0.1), [(MAN, false)]);
        o.give(MAN, ON);
        assert_eq!(run(&mut o, &mut play, 3.0), [(MAN, true)]);
        o.give(MAN, Order::Exit);
        // The man's own steps do not run: he never gets off.
        let (game, mission, fleet) = &mut play;
        let mut waited = 0.0;
        let ended = loop {
            let ended = o.step(game, mission, fleet, DT);
            waited += DT;
            if !ended.is_empty() || waited > 10.0 {
                break ended;
            }
        };
        assert_eq!(ended, [(MAN, false)]);
        assert!((waited - EXIT_FOR).abs() < 0.1, "{waited} s");
    }

    /// An `Enter` that fails says why: OilCon021's man's did not, and his
    /// rig lacked the clip.
    #[test]
    fn a_failed_enter_says_why() {
        type Play = (Game, Mission, Fleet);
        let why = |spoil: &dyn Fn(&mut Play), later: &dyn Fn(&mut Play)| {
            let mut o = Orders::default();
            let mut play = by_a_layers_chair();
            spoil(&mut play);
            let mut r = Running {
                order: ON,
                boards: Boards::default(),
                clock: 0.0,
            };
            let mut step = |play: &mut Play| {
                let (game, mission, fleet) = play;
                o.carry_out(MAN, &mut r, (game, mission, fleet), DT)
            };
            let first = step(&mut play);
            if first != Status::Running {
                return first;
            }
            later(&mut play);
            let physics = &mut play.0.scene.world.as_mut().unwrap().physics;
            let people = &mut play.0.scene.people;
            people.update(physics, &[], Vec3::ZERO, None, DT);
            step(&mut play)
        };
        let nothing = |_: &mut Play| {};
        assert_eq!(why(&nothing, &nothing), Status::Done);
        let no_clip = |p: &mut Play| {
            p.0.scene.people.npcs[0].rig = crate::scene::tests::rig_of(1);
        };
        let gone = |p: &mut Play| {
            let physics = &mut p.0.scene.world.as_mut().unwrap().physics;
            p.0.scene.props.hide(physics, [CHAIR]);
        };
        let held = |p: &mut Play| p.0.scene.people.npcs[0].held = true;
        for (got, want) in [
            (why(&no_clip, &nothing), "their rig lacks the clip"),
            (why(&gone, &nothing), "it does not stand whole"),
            (why(&nothing, &held), "the scripts hold them"),
        ] {
            let Status::Failed(got) = got else {
                panic!("{got:?}, not failed: {want}");
            };
            assert!(got.starts_with(want), "{got}, not {want}");
        }
    }

    /// The chair wrecked, or gone with its layer: he is on his feet, and
    /// nobody is sent to sit there.
    #[test]
    fn a_layers_chair_that_is_gone_seats_nobody() {
        for wrecked in [true, false] {
            let mut o = Orders::default();
            let mut play = by_a_layers_chair();
            o.give(MAN, ON);
            run(&mut o, &mut play, 3.0);
            assert!(play.0.scene.people.npcs[0].seated_at_use());
            let scene = &mut play.0.scene;
            let physics = &mut scene.world.as_mut().unwrap().physics;
            if wrecked {
                assert!(scene.props.wreck(physics, CHAIR, None));
            } else {
                scene.props.hide(physics, [CHAIR]);
            }
            run(&mut o, &mut play, 0.1);
            assert_eq!(play.0.scene.people.npcs[0].using(), None);
            o.give(MAN, ON);
            // At once, before he goes for it.
            assert_eq!(run(&mut o, &mut play, DT), [(MAN, false)]);
        }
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
