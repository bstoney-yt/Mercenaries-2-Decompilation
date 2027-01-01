//! Vehicles the mission scripts send along a path: an `Ai.Goal` with
//! `Goal = "PathMove"` for a vehicle's driver and a path entity as its
//! `Target` (PmcCon001's `GarageSmash` sends the villa tank's driver along
//! `Path_PMC001_GarageSmash`, through the hall wall the script has just
//! killed). The vehicle drives the path's points in turn, as the island's
//! traffic drives its patrols ([`crate::traffic`]), and parks at the last.
//! One she gets into is hers: its path ends.
//!
//! Driven from [`Game::step`](crate::game::Game::step) right after the
//! traffic, so the step's "nobody at the wheel" brake doesn't hold it.
//!
//! Cars and tanks drive by the 360's own drivers: a car by 0x822AC008
//! ([`CarDriver::drive_to`], as `CarMove` 0x822AC458), a tank by 0x822B5B98
//! ([`tank_attack::drive_to`], as `TankMove` 0x822B6150), a boat by
//! 0x822A7C30 ([`boat_attack::drive_to`], as 0x822A8028), keeping clear of
//! other boats.
//!
//! From the 360 code: the speed asked is `MindPathMove`'s
//! ([`m2_engine::path_move`], 0x822B4538): 50 m/s a unit of the speed
//! factor for a car, 25 for a tank, 40 for a boat, the factor 0.4 unless
//! the request gives one; nothing in it stops for what is ahead (a boat
//! still keeps clear of other boats by its own driver).
//!
//! The goal's `Haste` is that factor: the scripts' `PathMove` reader
//! (0x8230EB48) puts it in the request's +0x24, 0 when the goal has none
//! (so the mind's 0.4), and its `Timeout` in +0x28.
//!
//! It steers at its path follower's point on the path
//! ([`m2_engine::path_follower`], 0x822E2770, with its driver's reach),
//! as `CarMove` (0x822AC458), the tank's move and the boat's do. From the
//! 360 code: the move fails (4) once the follower has not got on for longer
//! than the goal's `Timeout` (over 0) (0x822B4538), and the goal's script
//! callback then gets 0; driven to its end, it gets 1 (0x822D94D8 →
//! 0x822CF1A0).
//!
//! **When it is there** (0x822BECB0, from the 360 code): no point of the
//! path is waited for, so one passed wide holds nothing up. The path is
//! done once less of it is left than half the vehicle's wider side and
//! 0.4 m ([`path_follower::end_margin`]). `Loop` and `Bounce` then have
//! the path, or the path turned round, put on the end of what it follows
//! (0x822B4538). Before all that the vehicle's own move takes it to where
//! on the path the goal starts ([`Mover::to_start`]), done by the same
//! test, or as near as that to the place itself.
//!
//! Sent to a place rather than along a path (`MoveTo`), a car or a tank
//! looks for a way there once and follows that ([`path_search`],
//! 0x822BF7A8), and so on its way to a path's start; with none to be found
//! it heads straight for the place (ours). Not ported: the search between
//! a path's points, and a boat's; and `MoveTo` here drives at the path's
//! speeds, not at those of the 360's own moves.

use std::collections::HashMap;

use m2_engine::car_driver::{CarDriver, CarInputs, CarState};
use m2_engine::path_follower::{self, Follower};
use m2_engine::path_move::Mover;
use m2_engine::path_search::{self, Way};
use m2_engine::{Physics, VehicleControls, boat_attack, tank_attack};
use m2_game::path_order::PathMode;
use m2_math::glam::{Vec2, Vec3};

use crate::scene::ParkedVehicle;

/// Steering: full lock at this many radians off the way (as traffic's).
const FULL_LOCK: f32 = 0.6;
/// Where it is is logged every this many steps.
const LOG_EVERY: u32 = 30;

/// A vehicle driving a path: what is left of it, its haste, and the steps
/// it has driven.
#[derive(Debug)]
struct PathMove {
    /// From the stretch it is on to the end; nothing once cleared.
    route: Way,
    /// The whole path as it is travelled, for another time along it, and
    /// what it does at its end (`Mode`, [`m2_game::path_order`]).
    lap: Vec<Vec3>,
    mode: PathMode,
    /// It has been to the route's first point: it follows the route now.
    begun: bool,
    /// Points behind it, for the log.
    passed: usize,
    haste: Option<f32>,
    steps: u32,
    /// A car's driver and what its input holds.
    driver: CarDriver,
    held: CarInputs,
    /// Who has the goal (its callback's), the goal's `Timeout` (0: none)
    /// and its path follower.
    by: u32,
    timeout: f32,
    follower: Follower,
    /// Its way to the route's first point; `None` until it has looked.
    sought: Option<Way>,
    /// Its goals were cleared: nobody hears of its end.
    quiet: bool,
    /// It only brakes to a stop ([`PathMoves::brake`]).
    brakes: bool,
}

impl PathMove {
    /// At its route's end, sets out along its path again if its mode has
    /// it do so (and the path has a second point to go to): whether it
    /// did. The path is put on the end of what it follows (0x822B4538).
    fn again(&mut self) -> bool {
        if self.lap.len() < 2 {
            return false;
        }
        match self.mode {
            PathMode::Oneway => return false,
            PathMode::Loop => {}
            // Back the way it came.
            PathMode::Bounce => self.lap.reverse(),
        }
        self.route.points.extend(&self.lap);
        self.route.points = m2_engine::path_trail::spaced(&self.route.points);
        self.follower.path_set();
        self.passed = 0;
        true
    }
}

/// The vehicles driving the scripts' paths, by the scripts' guid.
#[derive(Debug, Default)]
pub struct PathMoves {
    moves: HashMap<u32, PathMove>,
    /// Goals ended since they were last taken: who had each and whether it
    /// was done (else it failed).
    ended: Vec<(u32, bool)>,
}

impl PathMoves {
    /// Sends `vehicle` along `route` with the goal's `Haste` as its speed
    /// factor ([`Mover::speed`]; none: the mind's own 0.4), from the
    /// route's first point.
    /// Along `route` first and then, by `mode`, `lap` (the whole path as
    /// it is travelled) again: round it from its first point (`Loop`) or
    /// back and forth (`Bounce`).
    /// `by` has the goal, and `timeout` is its `Timeout` (0 for none).
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        &mut self,
        vehicle: u32,
        by: u32,
        route: Vec<Vec3>,
        lap: Vec<Vec3>,
        mode: PathMode,
        haste: Option<f32>,
        timeout: f32,
    ) {
        // The mover's trail keeps the path's points at least √0.3 m apart
        // ([`m2_engine::path_trail::spaced`]).
        let (route, lap) = (
            m2_engine::path_trail::spaced(&route),
            m2_engine::path_trail::spaced(&lap),
        );
        if route.is_empty() {
            return;
        }
        // An end of their last one nobody heard of is not this one's.
        self.ended.retain(|e| e.0 != by);
        self.moves.insert(
            vehicle,
            PathMove {
                route: Way { points: route },
                lap,
                mode,
                begun: false,
                passed: 0,
                haste,
                steps: 0,
                driver: CarDriver::default(),
                held: CarInputs::default(),
                by,
                timeout,
                follower: Follower::default(),
                sought: None,
                quiet: false,
                brakes: false,
            },
        );
    }

    /// `by`, at the wheel of `vehicle`, is to stop (an `Ai.Goal` `Stop`):
    /// it leaves its path and brakes until it goes below
    /// [`STOPPED_BELOW`](crate::npc::STOPPED_BELOW), and the goal is done
    /// (`CarStop`, `TankStop`, `BoatStop` in the 360 code).
    pub fn brake(&mut self, vehicle: u32, by: u32) {
        let here = vec![Vec3::ZERO];
        let lap = Vec::new();
        self.start(vehicle, by, here, lap, PathMode::Oneway, None, 0.0);
        if let Some(m) = self.moves.get_mut(&vehicle) {
            m.brakes = true;
        }
    }

    /// `vehicle` is off its path at once, nobody told: its driver has
    /// something else to do, or is out of it.
    pub fn quit(&mut self, vehicle: u32) {
        self.moves.remove(&vehicle);
    }

    /// The scripts cleared the goals of `vehicle`'s driver (`Ai.RemoveGoal`
    /// with `Handle` 0, which empties the AI's goal list in the 360 code,
    /// 0x822CEE48): it drives on no further and, like a path driven to its
    /// end, parks where it is at its next step. Parking is a stand-in
    /// (invented): with no goals the 360's AI falls back on its own
    /// behaviour, which isn't traced here. Whether it was on a path.
    pub fn stop(&mut self, vehicle: u32) -> bool {
        let Some(m) = self.moves.get_mut(&vehicle) else {
            return false;
        };
        m.route.points.clear();
        m.lap.clear();
        // Its place is on what it followed, which may be its searched way.
        m.follower.reset();
        m.sought = None;
        m.quiet = true;
        m.brakes = false;
        true
    }

    /// The goals ended since the last call: who had each, and whether it
    /// was done (else it failed).
    pub fn take_ended(&mut self) -> Vec<(u32, bool)> {
        std::mem::take(&mut self.ended)
    }

    /// Drives each vehicle on a path one step; `driven` is the one she is
    /// in, which leaves its path.
    pub fn drive(
        &mut self,
        physics: &mut Physics,
        vehicles: &[ParkedVehicle],
        driven: Option<usize>,
        hints: crate::pursuers::Hints<'_>,
        dt: f32,
    ) {
        let afloat = crate::pursuers::afloat(physics, vehicles);
        let ended = &mut self.ended;
        self.moves.retain(|&g, m| {
            let Some((i, v)) = vehicles.iter().enumerate().find(|(_, v)| v.guid == Some(g)) else {
                return true;
            };
            // Not placed yet: it waits.
            let Some(id) = v.id else { return true };
            if v.wrecked || driven == Some(i) {
                eprintln!(
                    "paths: {g:#x} leaves its path ({})",
                    if v.wrecked { "wrecked" } else { "she took it" }
                );
                if !m.quiet {
                    ended.push((m.by, false));
                }
                return false;
            }
            let Some(at) = physics.vehicle_transform(id) else {
                return true;
            };
            let here = at.w_axis.truncate();
            if m.brakes {
                let parked = VehicleControls {
                    parked: true,
                    ..VehicleControls::default()
                };
                crate::traffic::drive_ai(physics, id, parked);
                let stopped = physics.vehicle_velocity(id).length() < crate::npc::STOPPED_BELOW;
                if stopped {
                    eprintln!("paths: {g:#x} has stopped, at {here:.1}");
                    ended.push((m.by, true));
                }
                return !stopped;
            }
            let mover = if v.spec.tracked {
                Mover::Tank
            } else if v.spec.is_boat() {
                Mover::Boat
            } else {
                Mover::Car
            };
            let car = CarState {
                at: here,
                forward: at
                    .transform_vector3(Vec3::Z)
                    .with_y(0.0)
                    .normalize_or(Vec3::Z),
                velocity: physics.vehicle_velocity(id),
            };
            let (lo, hi) = v.spec.bounds;
            let side = hi - lo;
            let margin = path_follower::end_margin(side);
            let window = path_follower::window(side.max_element(), car.velocity.length(), dt);
            let reach = |asked: f32| match mover {
                Mover::Boat => path_follower::boat_reach(side.z, car.speed(), asked),
                _ => crate::pursuers::follow_reach(&v.spec, &car),
            };
            // One place alone (`MoveTo`) is driven to as a path is.
            let along = mover.speed(m.haste);
            let mut top = along;
            let mut to = None;
            if let Some(&start) = m.route.points.first()
                && !m.begun
            {
                if m.lap.len() > 1 {
                    top = mover.to_start().unwrap_or(along);
                }
                m.begun = flat(start - here).length() <= margin;
                if !m.begun {
                    let way = m.sought.get_or_insert_with(|| {
                        let size = path_search::Size {
                            width: side.x,
                            height: hi.y,
                        };
                        (mover != Mover::Boat)
                            .then(|| {
                                crate::pursuers::way_for(physics, id, hints, size, here, start)
                            })
                            .flatten()
                            .unwrap_or_else(|| Way {
                                points: vec![here, start],
                            })
                    });
                    to = m.follower.update(way, here, reach(top), window, dt);
                    to = to.or(Some(start));
                    m.begun = m.follower.left(way).is_some_and(|left| left < margin);
                }
                if m.begun {
                    m.passed = 1;
                    m.follower.reset();
                    top = along;
                    eprintln!(
                        "paths: {g:#x} at point 1 of {}, {here:.1}",
                        m.route.points.len()
                    );
                }
            }
            if m.begun || m.route.points.is_empty() {
                to = (m.follower).update(&m.route, here, reach(top), window, dt);
                let before = m.route.points.len();
                m.follower.trim(&mut m.route);
                let points = m.route.points.len();
                if points < before {
                    m.passed += before - points;
                    eprintln!(
                        "paths: {g:#x} at point {} of {}, {here:.1}",
                        m.passed,
                        m.passed + points - 1
                    );
                }
                // (One point alone, or none, has nothing left.)
                if m.follower.left(&m.route).unwrap_or(0.0) < margin {
                    if m.again() {
                        eprintln!(
                            "paths: {g:#x} at its path's end, {here:.1}: along it again ({:?})",
                            m.mode
                        );
                        return true;
                    }
                    let parked = VehicleControls {
                        parked: true,
                        ..VehicleControls::default()
                    };
                    crate::traffic::drive_ai(physics, id, parked);
                    eprintln!("paths: {g:#x} drove its path to the end, at {here:.1}");
                    if !m.quiet {
                        ended.push((m.by, true));
                    }
                    return false;
                }
                if path_follower::stuck_out(m.follower.stuck, m.timeout) {
                    eprintln!(
                        "paths: {g:#x} has not got on for {:.1} s, past its Timeout of {:.1} s: \
                         its PathMove fails, at {here:.1}",
                        m.follower.stuck, m.timeout
                    );
                    physics.drive(
                        id,
                        VehicleControls {
                            parked: true,
                            ..VehicleControls::default()
                        },
                    );
                    ended.push((m.by, false));
                    return false;
                }
            }
            let Some(to) = to else { return true };
            let next = m.route.points[usize::from(m.begun)];
            let (_, want, off) = steer(car.forward, here, next, top, physics.vehicle_speed(id));
            let controls = if v.spec.tracked {
                let t = tank_attack::drive_to(&car, to, top, false);
                VehicleControls {
                    throttle: t.throttle,
                    steer: t.steer,
                    ..VehicleControls::default()
                }
            } else if v.spec.is_boat() {
                let length = side.z;
                let size = length.max(side.x);
                let near = crate::pursuers::around(physics, &afloat, &car, (lo, hi));
                let push = boat_attack::keep_clear(&car, length, size, &near);
                let b = boat_attack::drive_to(&car, to, top, false, push);
                VehicleControls {
                    throttle: b.throttle,
                    steer: b.steer,
                    ..VehicleControls::default()
                }
            } else {
                let input = m.driver.drive_to(&car, to, top, false, dt);
                let forward = physics.vehicle_gear(id).is_none_or(|(g, _)| g != 0);
                m.held.take(&input, forward);
                m.held.controls()
            };
            if m.steps % LOG_EVERY == 0 {
                eprintln!(
                    "paths: {g:#x} at {here:.1}, {:.1} m/s (wants {want:.1}), for point {} \
                     {:.1}, {:.0} degrees off",
                    physics.vehicle_speed(id),
                    m.passed + 1,
                    next,
                    off.to_degrees()
                );
            }
            m.steps += 1;
            crate::traffic::drive_ai(physics, id, controls);
            true
        });
    }
}

/// The controls that take a vehicle facing `forward` at `here`, going
/// `speed`, towards `to` at up to `top` m/s (slower into a turn), with the
/// speed it wants and how far off its way it points (radians, positive:
/// the point is to its left). As traffic's.
fn steer(forward: Vec3, here: Vec3, to: Vec3, top: f32, speed: f32) -> (VehicleControls, f32, f32) {
    let forward = flat(forward).normalize_or_zero();
    let way = flat(to - here).normalize_or_zero();
    // Positive: the point is to the left (+x of a vehicle facing +z), and
    // wheels turned the positive way steer left.
    let off = -forward.perp_dot(way).atan2(forward.dot(way));
    let want = top * (1.0 - (off.abs() / std::f32::consts::PI).min(0.6));
    let controls = VehicleControls {
        throttle: ((want - speed) / want.max(1.0)).clamp(-1.0, 1.0),
        steer: (off / FULL_LOCK).clamp(-1.0, 1.0),
        brake: speed > want * 1.3,
        foot_brake: 0.0,
        parked: false,
    };
    (controls, want, off)
}

fn flat(v: Vec3) -> Vec2 {
    Vec2::new(v.x, v.z)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_straight_ahead_is_driven_at_full_haste() {
        let (c, want, off) = steer(Vec3::Z, Vec3::ZERO, Vec3::new(0.0, 0.0, 30.0), 10.0, 0.0);
        assert!(off.abs() < 1e-5);
        assert!((want - 10.0).abs() < 1e-5);
        assert!((c.throttle - 1.0).abs() < 1e-5);
        assert!(c.steer.abs() < 1e-5 && !c.brake && !c.parked);
    }

    #[test]
    fn a_point_to_the_left_steers_left_and_slows() {
        // Facing +z, +x is to the left.
        let (c, want, off) = steer(Vec3::Z, Vec3::ZERO, Vec3::new(10.0, 0.0, 10.0), 10.0, 0.0);
        assert!(off > 0.0);
        assert!(c.steer > 0.0);
        assert!(want < 10.0);
    }

    #[test]
    fn far_too_fast_brakes() {
        let (c, ..) = steer(Vec3::Z, Vec3::ZERO, Vec3::new(0.0, 0.0, 30.0), 5.0, 9.0);
        assert!(c.brake);
        assert!(c.throttle < 0.0);
    }

    #[test]
    fn an_empty_route_is_not_driven() {
        let mut p = PathMoves::default();
        p.start(7, 7, Vec::new(), Vec::new(), PathMode::Oneway, None, 0.0);
        assert!(p.moves.is_empty());
        p.start(
            7,
            7,
            vec![Vec3::ZERO],
            vec![Vec3::ZERO],
            PathMode::Oneway,
            None,
            0.0,
        );
        assert!(p.moves.contains_key(&7));
    }

    /// Its goals cleared on a later stretch of the way it looked for, to a
    /// path's start or to one place, it parks at its next step.
    #[test]
    fn a_driver_cleared_partway_along_its_searched_way_parks() {
        let z = |z: f32| Vec3::new(0.0, 0.0, z);
        for route in [vec![z(60.0)], vec![z(60.0), z(90.0)]] {
            let (_, mut p, v) = crate::traffic::tests::truck_on_patrol(7, &["seat_driver"]);
            let mut paths = PathMoves::default();
            let mode = PathMode::Oneway;
            paths.start(7, 1, route.clone(), route, mode, Some(0.4), 0.0);
            paths.moves.get_mut(&7).unwrap().sought = Some(Way {
                points: vec![z(0.0), z(5.0), z(10.0), z(60.0)],
            });
            let mut step = |paths: &mut PathMoves| {
                p.step(1.0 / 60.0);
                paths.drive(&mut p, &v, None, &|_| Vec::new(), 1.0 / 60.0);
                p.vehicle_transform(v[0].id.unwrap()).unwrap().w_axis.z
            };
            let mut at = 0.0;
            for _ in 0..600 {
                at = step(&mut paths);
                if at > 20.0 {
                    break;
                }
            }
            assert!(at > 20.0 && !paths.moves[&7].begun, "at {at:.1}");
            assert!(paths.stop(7));
            step(&mut paths);
            assert!(paths.moves.is_empty() && paths.take_ended().is_empty());
        }
    }

    /// A `Stop` takes the place of the path, a path that of the `Stop`;
    /// cleared, nobody is told; out of the vehicle, nothing is left.
    #[test]
    fn a_driver_told_to_stop_brakes_until_told_otherwise() {
        let lap = vec![Vec3::ZERO, Vec3::X * 50.0];
        let mut p = PathMoves::default();
        p.start(7, 1, lap.clone(), lap.clone(), PathMode::Loop, None, 0.0);
        p.brake(7, 1);
        assert!(p.moves[&7].brakes && !p.moves[&7].quiet);
        p.start(7, 1, lap.clone(), lap, PathMode::Loop, None, 0.0);
        assert!(!p.moves[&7].brakes);
        assert!(p.stop(7));
        assert!(p.moves[&7].quiet);
        p.quit(7);
        assert!(p.moves.is_empty() && p.take_ended().is_empty());
    }

    #[test]
    fn a_cleared_driver_goes_no_further_and_does_not_go_round_again() {
        let lap = vec![Vec3::ZERO, Vec3::X * 50.0, Vec3::new(50.0, 0.0, 50.0)];
        let mut p = PathMoves::default();
        assert!(!p.stop(7), "not on a path");
        p.start(7, 7, lap.clone(), lap, PathMode::Loop, None, 0.0);
        assert!(p.stop(7));
        let m = p.moves.get_mut(&7).unwrap();
        // At its end at once (parked at the next step), and no lap to loop.
        assert!(m.route.points.is_empty());
        assert!(!m.again());
    }

    #[test]
    fn at_its_end_a_path_is_parked_on_looped_or_bounced_by_its_mode() {
        let lap = vec![Vec3::ZERO, Vec3::X * 50.0, Vec3::new(50.0, 0.0, 50.0)];
        let at_end = |mode| {
            let mut p = PathMoves::default();
            // Joined at its second point (a `Nearest` start).
            p.start(7, 7, lap[1..].to_vec(), lap.clone(), mode, None, 0.0);
            let mut m = p.moves.remove(&7).unwrap();
            let left = m.route.points.clone();
            let again = m.again();
            assert!(m.route.points.starts_with(&left));
            (again, m.route.points.split_off(left.len()))
        };
        assert_eq!(at_end(PathMode::Oneway), (false, vec![]));
        // Round again: on from its end to the path's first point.
        assert_eq!(at_end(PathMode::Loop), (true, lap.clone()));
        // Back: the path reversed, from the end it is at.
        let back: Vec<Vec3> = lap.iter().rev().skip(1).copied().collect();
        assert_eq!(at_end(PathMode::Bounce), (true, back));
        // One point is nowhere to go again.
        let mut p = PathMoves::default();
        p.start(
            7,
            7,
            vec![Vec3::ZERO],
            vec![Vec3::ZERO],
            PathMode::Loop,
            None,
            0.0,
        );
        assert!(!p.moves.get_mut(&7).unwrap().again());
    }
}
