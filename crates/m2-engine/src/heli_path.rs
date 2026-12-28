//! A helicopter's pilot sent along a path by the scripts (an `Ai.Goal`
//! `PathMove`: JetCon001's attack helicopter comes in along one).
//!
//! From the 360 code:
//! - **The plan.** The goal (kind 7) asks for no state of its own and
//!   hands the planner a list of tasks to end with (its +0x1C, set by its
//!   reader 0x8230EB48, passed on by 0x822DC468). `MindPathMove` needs bit
//!   25, at the destination; the planner's current state (0x822E97F0)
//!   never has it, and a helicopter's cheapest task that gives it is
//!   `HeliMove`, which needs it airborne. So its pilot takes off if it is
//!   not (`HeliTakeoff`), flies to where on the path the goal starts, and
//!   then follows the path. Inferred: that the list holds `MindPathMove`
//!   alone (its address was read, not what lies there).
//! - **To the start** (`HeliMove` 0x822AEF08): round what is in its way,
//!   flat out, its `MinAltitude` over the ground there, facing its way
//!   while over 3 m off across; done within 2 m across.
//! - **Along the path** (`MindPathMove` 0x822B4538, for a helicopter
//!   `HeliIdle_MoveStep` 0x822AE970): at the path follower's point
//!   ([`crate::path_follower`]), asking 50 m/s times the goal's `Haste`
//!   (0.4 without one, [`crate::path_move`]) over its fastest ahead. On
//!   the path it goes straight at the point, however fast that is
//!   ([`HeliPilot::fly_on_path`]); further off it than its wider side, it
//!   flies back round what is in its way. The path's stretches are 0.7 of
//!   its width and 0.1 m wide to each side (0x822C1390), its reach is
//!   [`HeliPilot::path_reach`], 1.5 times its length for the first think
//!   (0x822C1520), and its slide is smoothed (flag 0x02 of +0xD0, which
//!   both tasks set).
//! - **The end** (0x822BECB0): less of the path left than half its wider
//!   side and 0.4 m (0x822BE240). `Oneway` is then done; a `Loop` has the
//!   whole path put on the end of what it follows, a `Bounce` the path
//!   turned round (0x822B4538).
//! - **Failing**: its follower not getting on for longer than the goal's
//!   `Timeout`, when that is over 0.
//!
//! Inferred: the way between two points is a straight line, as for the
//! port's cars (the 360's is a Hermite curve, 0x822E6020), so it turns
//! more sharply at a point; its box is its hull's.
//!
//! Not ported: flying on ahead while someone is grappled on or hijacks it
//! (`Heli_AvoidBlocked` 0x822AE888, in none of the port's helicopter
//! tasks), and what `Investigate` adds, circling and hovering at what it has found
//! (`TaskHeliIdle_Update` 0x822AEDB8 with a target and a point to watch):
//! without one of those it flies as here.

use m2_math::glam::Vec3;

use crate::heli_pilot::{HeliPilot, PilotStick, PilotWorld};
use crate::path_follower::{self, Follower};
use crate::path_move::Mover;
use crate::path_search::Way;
use crate::path_trail::spaced;

/// `HeliMove` is done this near its point across, metres (0x820B7B6C: 4,
/// squared), and faces its way beyond the second (0x820C7A20).
const THERE: f32 = 2.0;
const FACES_BEYOND: f32 = 3.0;
/// Its path is done with half its wider side and this left, metres
/// (0x822BE240: 0x820C7734).
const END: f32 = 0.4;
/// The half width of a path's stretches: this share of its width, and
/// this more, metres (0x822C1390: 0x82DE8C3C, 0x820BB468).
const HALF_WIDTH: (f32, f32) = (0.7, 0.1);
/// Its first reach, in lengths (0x822C1520: 0x820BB6AC).
const FIRST_REACH: f32 = 1.5;

/// What a path does at its end (the goal's `Mode`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AtEnd {
    #[default]
    Done,
    Loop,
    Bounce,
}

/// How a path stands after a think.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    Flying,
    Done,
    Failed,
}

/// Which of its plan's tasks it is at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Leg {
    /// Nothing planned yet.
    #[default]
    Plan,
    TakeOff,
    ToStart,
    Along,
}

/// A path its pilot is sent along.
#[derive(Clone, Debug)]
pub struct HeliPath {
    /// What is left of it, from where the goal starts on.
    way: Way,
    /// The whole path the way it is travelled, for another time along it.
    lap: Vec<Vec3>,
    at_end: AtEnd,
    haste: Option<f32>,
    timeout: f32,
    leg: Leg,
    follower: Follower,
    reach: Option<f32>,
}

impl HeliPath {
    /// Along `route`, and then by `at_end` along `lap`; `haste` and
    /// `timeout` are the goal's (0 for no `Timeout`). `None` with nowhere
    /// to go.
    pub fn new(
        route: &[Vec3],
        lap: &[Vec3],
        at_end: AtEnd,
        haste: Option<f32>,
        timeout: f32,
    ) -> Option<Self> {
        let points = spaced(route);
        (!points.is_empty()).then(|| Self {
            way: Way { points },
            lap: spaced(lap),
            at_end,
            haste,
            timeout,
            leg: Leg::default(),
            follower: Follower::default(),
            reach: None,
        })
    }

    pub fn leg(&self) -> Leg {
        self.leg
    }

    /// One think of `pilot`, which has sensed where it is; `hull` is its
    /// box, `grounded` whether it stood on the ground before its rotor was
    /// started for this.
    pub fn think(
        &mut self,
        pilot: &mut HeliPilot,
        hull: (Vec3, Vec3),
        grounded: bool,
        world: &mut dyn PilotWorld,
        dt: f32,
    ) -> (PilotStick, Progress) {
        let side = hull.1 - hull.0;
        let wider = side.x.max(side.z);
        let size = (side.y, wider);
        if self.leg == Leg::Plan {
            self.leg = if pilot.airborne && !grounded {
                Leg::ToStart
            } else {
                Leg::TakeOff
            };
        }
        if self.leg == Leg::TakeOff {
            let (stick, up) = pilot.take_off();
            if up {
                self.leg = Leg::ToStart;
            }
            return (stick, Progress::Flying);
        }
        if self.leg == Leg::ToStart {
            let to = self.way.points[0];
            let off = (to - pilot.at).with_y(0.0).length();
            let facing = off > FACES_BEYOND;
            pilot.slide_share = Some(dt);
            let stick = pilot.fly_round_to(to, 1.0, facing, true, size, world, dt);
            pilot.slide_share = None;
            if off < THERE {
                self.leg = Leg::Along;
            }
            return (stick, Progress::Flying);
        }
        // Along it: the follower first (0x822BED80), then the task.
        let half_width = side.x * HALF_WIDTH.0 + HALF_WIDTH.1;
        let reach = self.reach.unwrap_or(side.z * FIRST_REACH);
        let window = path_follower::window(side.max_element(), pilot.along.length(), dt);
        let point = (self.follower).update_wide(&self.way, pilot.at, reach, window, half_width, dt);
        self.follower.trim(&mut self.way);
        // (A path of one point, a `Last` start's, has nothing left.)
        let left = self.follower.left(&self.way).unwrap_or(0.0);
        if left < wider * 0.5 + END {
            match self.at_end {
                AtEnd::Done => return (pilot.stick, Progress::Done),
                AtEnd::Loop => {}
                AtEnd::Bounce => self.lap.reverse(),
            }
            self.way.points.extend(&self.lap);
            self.way.points = spaced(&self.way.points);
            // As when it was first set (0x822C1390, 0x822C1520).
            self.follower.path_set();
            self.reach = None;
            return (pilot.stick, Progress::Flying);
        }
        let Some(point) = point else {
            return (pilot.stick, Progress::Flying);
        };
        let haste = Mover::Helicopter.speed(self.haste) / pilot.fastest.0;
        let off = self.follower.off;
        pilot.slide_share = Some(dt);
        let stick = if off - half_width > wider {
            pilot.fly_round_to(point, haste, true, false, size, world, dt)
        } else {
            pilot.fly_on_path(point, haste, self.follower.along, off, side.x)
        };
        pilot.slide_share = None;
        self.reach = Some(pilot.path_reach(side.x));
        let stuck = path_follower::stuck_out(self.follower.stuck, self.timeout);
        (
            stick,
            if stuck {
                Progress::Failed
            } else {
                Progress::Flying
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use m2_math::glam::Quat;

    use super::*;
    use crate::tuning::{FlightTuning, PilotTuning};

    struct Empty;
    impl PilotWorld for Empty {
        fn ground(&mut self, _: Vec3, _: Vec3) -> Option<Vec3> {
            None
        }
        fn sweep(&mut self, _: Vec3, _: Quat, _: Vec3, _: Vec3, _: f32) -> f32 {
            1.0
        }
    }

    /// Put along its path again, it looks as far ahead as at first
    /// (0x822C1390 calls 0x822C1520), not as its speed had it.
    #[test]
    fn a_new_lap_starts_with_the_first_reach() {
        let ends = [Vec3::Y * 40.0, Vec3::new(0.0, 40.0, 100.0)];
        let hull = (Vec3::new(-2.0, 0.0, -5.0), Vec3::new(2.0, 3.0, 5.0));
        for at_end in [AtEnd::Loop, AtEnd::Bounce] {
            let mut path = HeliPath::new(&ends, &ends, at_end, None, 0.0).unwrap();
            path.leg = Leg::Along;
            let mut pilot = HeliPilot::new(PilotTuning::DEFAULT, &FlightTuning::DEFAULT);
            let mut think = |z: f32| {
                let at = Vec3::new(0.0, 40.0, z);
                let turn = Quat::IDENTITY;
                pilot.airborne = true;
                pilot.sense(at, turn, Vec3::Z * 20.0, Some(0.0), 0.1);
                let out = path.think(&mut pilot, hull, false, &mut Empty, 0.1);
                assert_eq!(out.1, Progress::Flying);
                (path.reach, path.way.points.len())
            };
            assert!(think(50.0).0.is_some());
            for z in [60.0, 70.0, 80.0, 90.0] {
                think(z);
            }
            let (reach, points) = think(98.0);
            assert_eq!(reach, None, "{at_end:?}");
            assert!(points > 2, "{points}");
        }
    }
}
