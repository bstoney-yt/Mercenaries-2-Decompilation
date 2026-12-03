//! `Ai.Role{ Role = "Follow", ... }`: a person who keeps near a leader on
//! foot and rides with them, and what they do each think.
//!
//! From the 360 code:
//!
//! - `Ai.Role` (0x82310D50 → `AiRole_Parse` 0x82310C08) reads `Role` by
//!   hash: `Follow` (0x4580EAAE) gives mode 1 through `AiRole_ParseFollow`
//!   (0x8230F770); `Patrol` and `Guard` mode 2; `Idle` mode 0. The role's
//!   `Priority` ([`priority`]: a number, or `"loPri"` 0.25, `"medPri"` 3,
//!   `"hiPri"` 14; -1 when absent or unknown, 0x8230CC50) is 4.5 when
//!   below 0, then times 0.9.
//! - `Follow` needs a `Target` (no role without one). `MinDistance` 2,
//!   `MoveDistance` 7 and `MaxDistance` 30 when absent; `HardPriority` a
//!   boolean; `Callback` and `CallbackData`; `IdlePriority` read as a
//!   priority (-1 absent) times 0.9. `Goals_SetRole` (0x822D6648) copies
//!   the record to the mind's goals at +0x720.
//! - Each think (`Goals_FollowMode` 0x822D12A8), in order:
//!   1. the leader is dead or gone: the callback gets `"targetdead"`;
//!   2. the leader is hostile: the callback gets `"targethostile"`, or,
//!      with no callback, the follower's mind gets AI message 0x253CFD09
//!      about it;
//!   3. farther than `MaxDistance`: the callback gets `"targettoofar"`;
//!   4. the leader on foot: a follower in a vehicle gets out (goal 0x1D at
//!      the role's priority); within `MoveDistance` nothing; else a move
//!      to the leader (goal 0x20) at [`urge`];
//!   5. the leader in the follower's own vehicle: nothing;
//!   6. the leader in another vehicle: a seat in it (0x8229D840, the next
//!      seat up first, then down) and in (0x822D2DD8); with none, the
//!      callback gets `"cantenter"`.
//!
//!   Each of 1, 2, 3 and 6's `"cantenter"` ends the role (0x822D0108),
//!   callback or not. A callback gets its data, the follower, then the
//!   reason (0x822D12A8 → 0x82309000).
//!
//! `MinDistance` has no reader found: it is kept, unused.

use mlua::{Table, Value};

/// `MinDistance`, `MoveDistance` and `MaxDistance` when a role gives none
/// (0x820C77A4, 0x820D329C, 0x820BB1F8).
pub const MIN_DISTANCE: f32 = 2.0;
pub const MOVE_DISTANCE: f32 = 7.0;
pub const MAX_DISTANCE: f32 = 30.0;
/// A role's priority when it gives none (0x820F9698), and the scale every
/// role priority takes (0x820D3254).
pub const DEFAULT_PRIORITY: f32 = 4.5;
pub const PRIORITY_SCALE: f32 = 0.9;

/// The reasons a follow role ends with, as its callback hears them.
pub const TARGET_DEAD: &str = "targetdead";
pub const TARGET_HOSTILE: &str = "targethostile";
pub const TARGET_TOO_FAR: &str = "targettoofar";
pub const CANT_ENTER: &str = "cantenter";

/// A priority word or number (0x8230CC50): -1 when absent or not one of
/// the three words, matched as written.
pub fn priority(v: Option<&Value>) -> f32 {
    match v {
        Some(Value::Number(n)) => *n as f32,
        Some(Value::Integer(i)) => *i as f32,
        Some(Value::String(s)) => match s.as_bytes().as_ref() {
            b"loPri" => 0.25,
            b"medPri" => 3.0,
            b"hiPri" => 14.0,
            _ => -1.0,
        },
        _ => -1.0,
    }
}

/// A `Follow` role's settings (the goals' +0x720 record).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FollowRole {
    pub target: u32,
    pub min_distance: f32,
    pub move_distance: f32,
    pub max_distance: f32,
    /// Already times 0.9.
    pub priority: f32,
    pub idle_priority: f32,
    pub hard: bool,
}

impl FollowRole {
    /// Reads a role's table, with its leader `target` (needed: no role
    /// without it).
    pub fn read(t: &Table, target: Option<u32>) -> Option<Self> {
        let target = target?;
        let num = |k: &str, or: f32| match t.raw_get::<Value>(k) {
            Ok(Value::Number(n)) => n as f32,
            Ok(Value::Integer(i)) => i as f32,
            _ => or,
        };
        let mut p = priority(t.raw_get::<Value>("Priority").ok().as_ref());
        if p < 0.0 {
            p = DEFAULT_PRIORITY;
        }
        Some(Self {
            target,
            min_distance: num("MinDistance", MIN_DISTANCE),
            move_distance: num("MoveDistance", MOVE_DISTANCE),
            max_distance: num("MaxDistance", MAX_DISTANCE),
            priority: p * PRIORITY_SCALE,
            idle_priority: priority(t.raw_get::<Value>("IdlePriority").ok().as_ref())
                * PRIORITY_SCALE,
            hard: matches!(t.raw_get::<Value>("HardPriority"), Ok(Value::Boolean(true))),
        })
    }

    /// The priority of the move to a leader `d` metres off: rising
    /// smoothly from 0 with distance, `priority x (1 - k / (d^2 + k))`
    /// with `k = 0.25 (MaxDistance - MoveDistance)^2` (0x820DABDC), or the
    /// whole priority with `HardPriority`.
    pub fn urge(&self, d: f32) -> f32 {
        if self.hard {
            return self.priority;
        }
        let gap = self.max_distance - self.move_distance;
        let k = gap * gap * 0.25;
        (1.0 - k / (d * d + k)) * self.priority
    }

    /// One think: what the follower does about a leader as `leader` is.
    pub fn think(&self, leader: Leader, follower_aboard: bool) -> FollowStep {
        match leader {
            Leader::Gone => FollowStep::End(TARGET_DEAD),
            Leader::Hostile => FollowStep::End(TARGET_HOSTILE),
            Leader::OnFoot { distance } | Leader::InVehicle { distance, .. }
                if distance > self.max_distance =>
            {
                FollowStep::End(TARGET_TOO_FAR)
            }
            Leader::OnFoot { .. } if follower_aboard => FollowStep::GetOut(self.priority),
            Leader::OnFoot { distance } if distance <= self.move_distance => FollowStep::Stay,
            Leader::OnFoot { distance } => FollowStep::MoveTo(self.urge(distance)),
            Leader::InVehicle { ours: true, .. } => FollowStep::Stay,
            Leader::InVehicle { seat: true, .. } => FollowStep::GetIn,
            Leader::InVehicle { .. } => FollowStep::End(CANT_ENTER),
        }
    }
}

/// How the leader is, as the follower's mind sees them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Leader {
    /// Dead, or gone from the follower's record of them.
    Gone,
    Hostile,
    OnFoot {
        distance: f32,
    },
    /// In a vehicle: the follower's own (`ours`), or one with a seat for
    /// the follower (`seat`), or not.
    InVehicle {
        distance: f32,
        ours: bool,
        seat: bool,
    },
}

/// What a follower does this think.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FollowStep {
    /// The role ends; its callback (if any) gets this reason.
    End(&'static str),
    /// Out of the vehicle they are in (goal 0x1D at this priority).
    GetOut(f32),
    Stay,
    /// After the leader (goal 0x20 at this priority).
    MoveTo(f32),
    /// Into the leader's vehicle.
    GetIn,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn role(src: &str) -> Option<FollowRole> {
        let lua = mlua::Lua::new();
        let t: Table = lua.load(src).eval().unwrap();
        FollowRole::read(&t, Some(1))
    }

    #[test]
    fn a_follow_role_takes_the_360_defaults() {
        let r = role("return {}").unwrap();
        assert_eq!(
            (r.min_distance, r.move_distance, r.max_distance),
            (2.0, 7.0, 30.0)
        );
        assert!((r.priority - 4.05).abs() < 1e-5);
        assert!((r.idle_priority + 0.9).abs() < 1e-5 && !r.hard);
        let lua = mlua::Lua::new();
        let t: Table = lua.load("return {}").eval().unwrap();
        assert_eq!(FollowRole::read(&t, None), None);
    }

    #[test]
    fn an_escort_reads_its_samples_settings() {
        // An escort's role (the mission scripts): MinDistance 10,
        // MoveDistance 12, MaxDistance 50, "medPri".
        let r = role(
            "return { MinDistance = 10, MoveDistance = 12, MaxDistance = 50, \
             Priority = 'medPri', HardPriority = true, IdlePriority = 'loPri' }",
        )
        .unwrap();
        assert_eq!(
            (r.min_distance, r.move_distance, r.max_distance),
            (10.0, 12.0, 50.0)
        );
        assert!((r.priority - 2.7).abs() < 1e-5 && r.hard);
        assert!((r.idle_priority - 0.225).abs() < 1e-5);
        // Names as written: "HiPri" is no word.
        let lua = mlua::Lua::new();
        assert_eq!(
            priority(Some(&Value::String(lua.create_string("HiPri").unwrap()))),
            -1.0
        );
    }

    #[test]
    fn the_urge_rises_with_distance() {
        let r = role("return { MoveDistance = 12, MaxDistance = 50 }").unwrap();
        // k = 0.25 x 38^2 = 361: at 19 m half the priority.
        assert!((r.urge(19.0) - r.priority * 0.5).abs() < 1e-4);
        assert!(r.urge(5.0) < r.urge(19.0) && r.urge(19.0) < r.urge(40.0));
        let hard = FollowRole { hard: true, ..r };
        assert_eq!(hard.urge(1.0), hard.priority);
    }

    #[test]
    fn an_escort_stands_within_its_move_distance_walks_beyond_and_gives_up_past_its_max() {
        let r = role("return { MinDistance = 10, MoveDistance = 12, MaxDistance = 50 }").unwrap();
        let on_foot = |d| Leader::OnFoot { distance: d };
        assert_eq!(r.think(on_foot(11.0), false), FollowStep::Stay);
        assert!(matches!(r.think(on_foot(20.0), false), FollowStep::MoveTo(p) if p > 0.0));
        assert_eq!(
            r.think(on_foot(51.0), false),
            FollowStep::End(TARGET_TOO_FAR)
        );
        assert_eq!(r.think(on_foot(5.0), true), FollowStep::GetOut(r.priority));
        assert_eq!(r.think(Leader::Gone, false), FollowStep::End(TARGET_DEAD));
        assert_eq!(
            r.think(Leader::Hostile, false),
            FollowStep::End(TARGET_HOSTILE)
        );
        let car = |ours, seat| Leader::InVehicle {
            distance: 8.0,
            ours,
            seat,
        };
        assert_eq!(r.think(car(true, false), true), FollowStep::Stay);
        assert_eq!(r.think(car(false, true), false), FollowStep::GetIn);
        assert_eq!(
            r.think(car(false, false), false),
            FollowStep::End(CANT_ENTER)
        );
    }
}
