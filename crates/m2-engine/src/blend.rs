//! How long a character crossfades into a new action, as the original
//! decides it.
//!
//! A human's animation driver changes clip when its action changes (its
//! human state: a stance and an action, such as `Upright` `Jump`). The
//! crossfade into the new action's clip lasts [`time`]`(previous, next)`
//! seconds, a linear fade whose weight rises at `1 / time` per second; a
//! time under [`INSTANT`] snaps.
//!
//! What it fades from is a copy of the pose on screen as the action
//! changed, held still, whatever made that pose (other fades, a clip over
//! the upper body, the locomotion node). [`Animator`](crate::Animator)
//! plays it so.
//!
//! | Into | Blend |
//! |---|---|
//! | the first action (none before it) | 0 |
//! | `Jump`, `JumpLandMoving`, `JumpLandStationary`, `ExitVehicle`, `ExitVehicleOpenDoor`, `CrawlExitVehicle`, `GrabLadder`, `Getup`, `MeleeGetup`, `SubdueDefender`, `ActionHijackHijackerA`, `ActionHijackHijackerB`, `ActionHijackHijackeeA` | 0 (a snap) |
//! | `StaggerShort`, `StaggerInPlace`, `StaggerLong`, `DieAnimatedRagdoll` | [`QUICK`] |
//! | `Idle` from `JumpLandMoving` or `JumpLandStationary` | [`QUICK`] |
//! | anything else | [`DEFAULT`] |
//!
//! Actions are named by [`name_hash`](m2_assets::name_hash) of the name, as
//! the original compares them.
//!
//! # Provenance
//!
//! From the 360 code: the table is the blend-time function at
//! `0x8241FCA8`, which the human animation driver (`0x82420A00`) calls
//! with the previous and new actions when the action's row changes and
//! hands to the transition it builds (`0x82421C80`). That applies it with
//! `0x827FA6F0`, the linear fade (rate `1 / time`, snap under `1e-4`). The
//! constants are the program's floats: 0.2 (`0x820B8054`), 0.0
//! (`0x820BAF14`) and 0.06667 (`0x820F8C00`). The action hashes match
//! their names (tested below).
//!
//! The transition (`0x82421C80`) copies the person's bones as they stand
//! (`0x8280E548`) into one snapshot node (`0x8280E408`), adds a track for
//! it that fades from 1 to 0, and the new action's (or the locomotion
//! node's) track fades from 0 to 1. The tracks of earlier changes fade on,
//! all showing the latest copy, at most three at once (`0x827FC228`); a
//! change past that copies nothing. The blend node (`0x827F9C28`) sums the
//! tracks by weight, bone by bone, and divides by the total. An action
//! over the upper body alone comes and goes by the same transition.
//!
//! The driver also lets a script override the time for one change: a
//! component (`0x83656C38`) holds a time, -1 for none; when the action
//! changes and it is 0 or more it is used instead of [`time`] and set back
//! to -1. [`Animator::override_next_blend`](crate::Animator::override_next_blend)
//! is that override; which script call sets it in the original is not
//! traced yet, so nothing in the beta calls it. The 360 program's
//! `transitions` animation table (`ab8fe34b`) has a `TransitionDuration`
//! column but no reader was found, so it plays no part.
//!
//! # Verification
//!
//! Verified in play (m2-alpha shot runs on 2026-10-27, read from the
//! `anim: blend` log lines): landings snapping after moving and standing
//! take-offs, a landing settling into `Idle` over [`QUICK`], and the
//! hijack actions (`ActionHijackHijackerA`, `ActionHijackHijackerB`)
//! snapping. Take-offs logged no line, which fits [`DEFAULT`]; their time
//! was not measured directly.
//!
//! **Not verified at runtime**, covered by unit tests only:
//! - `Getup`, the NPC get-up (needs a mission run);
//! - the air `Jump` (the beta plays it only when no take-off clip is
//!   bound);
//! - the staggers, `DieAnimatedRagdoll` and the vehicle exits (the beta
//!   has no clips for them yet);
//! - the script override (nothing calls it yet).
//!
//! # Locomotion
//!
//! Within `Idle` a stance's locomotion node plays the gaits ([`gait`],
//! [`GAIT`]). From the 360 code: the driver builds the node per stance
//! (0x8241F878: `Upright` 0x82802B10, `Crouched` 0x8280EC68, `Swim`
//! 0x827F9890, all one class), blending into a new stance's node over
//! [`DEFAULT`] (0 into `InVehicle`). The node's step (0x828071A8) keeps
//! it in one of three modes: moving forward (enter 0x82808018, step
//! 0x82808468), moving backward, or standing (enter 0x82809B98), standing
//! when its speed is at most [`STILL`].
//!
//! Moving, it picks a gait from its speed (0x82807F70, [`gait`]) between
//! thresholds set halfway between the template's `_HumanPhysics` paces
//! (0x828070D0). On a change it fades the old gait's weights out and the
//! new one's in, each from the weight it has, over [`GAIT`] seconds,
//! linearly (0x827FA6F0 and 0x827FA620, the same fade as the actions');
//! going between standing and moving fades over the same 0.3 s (the float
//! at 0x8206F940). So from standing to a sprint four clips can be
//! part-weighted at once, and none starts or ends in a frame. Every gait
//! clip plays at the same point of its stride: the gait playing is moved
//! on by `dt * speed / clip speed` and the others are set to the same
//! fraction of their length (the tail of 0x82808468), so the feet stay in
//! step through a blend. A clip of no measurable speed counts as 1, 2.5,
//! 5 and 5 m/s for the four gaits. Standing, the moving gaits wait where
//! they were (the stride is kept at the node's +0x15C4) and the standing
//! clips keep a clock of their own.
//!
//! The four gaits' handles are the node's list at 0x82B4DA98:
//! `Upright_Walk_Forward`, `Upright_Jog_Forward`, `Upright_Run_Forward`
//! and `Upright_Sprint_Forward` (entries 10 to 7, matched by name hash).
//! The beta has no sprint clip bound, so its [`LocoGait::Sprint`] plays the
//! run's (not from the original).
//!
//! Carrying someone, the node picks from its second set ([`carry_gait`]).
//!
//! Turning on the run the node leans the body into the turn
//! ([`RunLean`]). The standing mode's turns round on the spot are in
//! [`crate::on_foot::Shuffle`] (aimed and, for people who are not
//! players, not aimed). **Not ported**: the backward mode's gaits, and a
//! player's unaimed feet following the body at `MaxRotationSpeed`.

/// The blend into most actions, seconds.
pub const DEFAULT: f32 = 0.2;

/// The quick blend into staggers, the animated-ragdoll death and from a
/// landing to `Idle`, seconds: the program's float 0.06667 (about 1/15).
pub const QUICK: f32 = 0.066_67;

/// Fades shorter than this snap.
pub const INSTANT: f32 = 1e-4;

/// The locomotion node's fade between gaits, and between standing and
/// moving, seconds: the program's floats at 0x8206F93C and 0x8206F940.
pub const GAIT: f32 = 0.3;

/// The locomotion node's fade into a turn round on the spot, seconds (the
/// float at 0x8206F944; back out of one it is [`GAIT`]).
pub const TURN: f32 = 0.1;

/// The locomotion node's fade of its aimed layers in and out, seconds
/// (the float at 0x8206F938: 0x8280AE60, 0x8280B4A0, 0x8280B530).
pub const LAYER: f32 = 0.2;

/// The locomotion node stands when its speed is at most this, m/s. The
/// node's step (0x828071A8) compares the squared level speed with the
/// float 0.01 at 0x82052394, so it stands at 0.1 m/s (first read as 0.01
/// m/s, the float itself, which let a creeping walker flip gaits).
pub const STILL: f32 = 0.1;

/// The node's gait threshold above the run when the template has no
/// faster sprint: `FLT_MAX` (the float at 0x820F8BFC, as 0x828070D0
/// stores it; first misread as 0x82108BFC, a .pdata word read as 2.0034).
const NO_SPRINT: f32 = f32::MAX;

/// A gait the locomotion node plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LocoGait {
    Still,
    Walk,
    Jog,
    Run,
    Sprint,
}

/// The gait the locomotion node plays moving `speed` m/s with the
/// template's `Upright` paces `[walk, jog, run, sprint]` (0x82807F70
/// with the thresholds of 0x828070D0): below halfway from walk to jog it
/// walks, below halfway from jog to run it jogs, below halfway from run to
/// sprint it runs, and otherwise sprints. With no sprint faster than the
/// run (the program's default, -1), there is no sprint: it runs on.
pub fn gait(paces: [f32; 4], speed: f32) -> LocoGait {
    if speed <= STILL {
        return LocoGait::Still;
    }
    let [walk, jog, run, sprint] = paces;
    let fast = if sprint > run {
        (run + sprint) * 0.5
    } else {
        NO_SPRINT
    };
    if speed < (walk + jog) * 0.5 {
        LocoGait::Walk
    } else if speed < (jog + run) * 0.5 {
        LocoGait::Jog
    } else if speed < fast {
        LocoGait::Run
    } else {
        LocoGait::Sprint
    }
}

/// The locomotion node's lean into a turn on the run. From the 360 code
/// (`LocoNode_UpdateLean` 0x82806D00, stepped by `LocoNode_Step`
/// 0x828071A8 unless the node is aimed or strafing):
///
/// - Moving at least [`RunLean::MIN_SPEED`] m/s level, turning at least
///   [`RunLean::MIN_RATE`] rad/s, the side is minus the turn's sign. Once
///   one side has held [`RunLean::HOLD`] s (a turn the other way first
///   restarts the count), the lean heads for it. The count only clears
///   when she neither turns nor leans, so a held lean swaps sides at once.
/// - The lean moves towards its side at [`RunLean::IN`] a second, and back
///   to 0 at [`RunLean::OUT`], is smoothstepped (0x82B4DB0C is set) and
///   scaled by [`RunLean::ANGLE`] (0x82DE8810, set by a static
///   initializer at 0x82906508 to 3 x pi/180).
/// - The post node over the graph (`AnimPost` 0x82802780, its solve
///   0x828025F0) turns the root bone by it about the model's z axis (its
///   +0x30), so the whole body rolls about the feet.
///
/// The turn is that of her heading, `atan2(x, z)`, a frame's change over
/// the frame's time (the node's direction after half a second forward
/// is the human's facing).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RunLean {
    /// The eased lean, -1 to 1 (node +0x15D0).
    value: f32,
    /// The side being held (+0x15D4).
    side: f32,
    /// How long it has been held, s (+0x15D8).
    held: f32,
    /// The roll, radians (+0x15CC).
    angle: f32,
}

impl RunLean {
    /// Slowest level speed that leans, m/s (0x82DE8820).
    pub const MIN_SPEED: f32 = 1.5;
    /// Slowest turn that leans, rad/s (0x82DE8824).
    pub const MIN_RATE: f32 = 0.1;
    /// How long a turn holds one way before the lean starts, s (0x82DE881C).
    pub const HOLD: f32 = 0.25;
    /// Rate into the lean, per second (0x82DE8814).
    pub const IN: f32 = 4.0;
    /// Rate back out of it, per second (0x82DE8818).
    pub const OUT: f32 = 2.0;
    /// The full lean, radians: 3 degrees.
    pub const ANGLE: f32 = 3.0 * std::f32::consts::PI / 180.0;

    /// Steps the lean `dt` seconds with her level `speed` (m/s), her
    /// heading's change `turned` (radians, wrapped to +-pi) and whether the
    /// node is aimed or strafing; gives the roll, radians.
    pub fn step(&mut self, dt: f32, speed: f32, turned: f32, aimed: bool) -> f32 {
        let mut target = 0.0;
        let mut turning = false;
        if !aimed && speed >= Self::MIN_SPEED {
            let rate = if dt > 0.0 { turned / dt } else { 0.0 };
            if rate.abs() >= Self::MIN_RATE {
                turning = true;
                let side = -rate.signum();
                if self.held < Self::HOLD {
                    if self.held == 0.0 {
                        self.side = side;
                    }
                    if side == self.side {
                        self.held += dt;
                    } else {
                        self.held = 0.0;
                    }
                }
                if self.held >= Self::HOLD {
                    target = side;
                }
            }
        }
        if target == 0.0 && self.angle == 0.0 {
            if !turning {
                self.held = 0.0;
            }
        } else {
            let rate = if target == 0.0 { Self::OUT } else { Self::IN };
            let step = rate * dt;
            self.value += (target - self.value).clamp(-step, step);
            let t = self.value.abs();
            self.angle = (3.0 - 2.0 * t) * t * t * self.value.signum() * Self::ANGLE;
            if self.value == 0.0 {
                self.angle = 0.0;
            }
        }
        self.angle
    }

    /// The roll, radians: positive turns the model's y axis towards -x.
    pub fn angle(&self) -> f32 {
        self.angle
    }
}

/// The stances whose graphs the 360 lowers by [`STANCE_DROP`]: when the
/// animation driver (0x82420A00) builds a graph for one of these it sets
/// the post node's height (+0x34) to -0.06 m, and the locomotion node
/// (0x828071A8) and the rider's (0x8280DB48) do the same for theirs.
/// From the 360 code, by hash: `Upright`, `Crouched`, `Cower`,
/// `Subdued`, `Carrying`, `Carried` and two not named (b9832ce2,
/// 42c96259). `Prone`, `Swim`, `InAir`, `OnLadder`, `KnockedDown` and
/// `InVehicle` are not lowered.
pub const DROPPED_STANCES: [u32; 8] = [
    0x12c0_7b18,
    0xc888_6020,
    0x1e5b_33f7,
    0x67ea_aa1b,
    0xe7b6_4876,
    0xe2fc_8cb1,
    0xb983_2ce2,
    0x42c9_6259,
];

/// How far those stances' graphs lower the body, m (0x82B75FF0).
pub const STANCE_DROP: f32 = 0.06;

/// The 360 character proxy's keep distance, m: how far over the ground
/// it holds the person (`HkCharProxy_Ctor` 0x8268EE90, from the 360
/// code; [locomotion.md]). The drop takes the feet back down to it.
pub const PROXY_KEEP: f32 = 0.05;

/// The body's drop in stance `stance` ([`DROPPED_STANCES`]), m.
pub fn stance_drop(stance: &str) -> f32 {
    if DROPPED_STANCES.contains(&m2_assets::name_hash(stance)) {
        STANCE_DROP
    } else {
        0.0
    }
}

/// The gait the locomotion node plays carrying someone, moving `speed`
/// m/s with the template's `[CarryWalkSpeed, CarryJogSpeed]`: from the
/// 360 code, `LocoNode_PickGait` (0x82807F70) with its carry flag set
/// jogs from halfway between the two (the threshold `LocoNode_SetPaces`
/// 0x828070D0 keeps at +0x15B8, from the record's +0x40 and +0x44) and
/// walks below; at most [`STILL`] it stands, as uncarrying. The carry
/// set has no run or sprint (one clip from the jog up,
/// `hero_action::CARRY_GAITS`).
pub fn carry_gait(paces: [f32; 2], speed: f32) -> LocoGait {
    if speed <= STILL {
        LocoGait::Still
    } else if speed < (paces[0] + paces[1]) * 0.5 {
        LocoGait::Walk
    } else {
        LocoGait::Jog
    }
}

/// Stance name hashes, each with a locomotion node of its own (the
/// driver's switch at 0x8241F878).
pub mod stance {
    pub const UPRIGHT: u32 = 0x12c0_7b18;
    pub const CROUCHED: u32 = 0xc888_6020;
    pub const SWIM: u32 = 0x614d_b965;
    pub const CARRYING: u32 = 0xe7b6_4876;
}

/// Action name hashes the blend times depend on.
pub mod action {
    /// The upright action locomotion plays in (idle, walk, run).
    pub const IDLE: u32 = 0xb4da_003b;
    /// An action with no special blend, for a clip the beta plays outside
    /// the human states (a pickup, a bash, a scripted clip).
    pub const UNNAMED: u32 = 0;
    pub const RUN_STOP: u32 = 0x74c3_9348;
    pub const JUMP: u32 = 0x6fbe_1165;
    pub const JUMP_TAKEOFF_MOVING: u32 = 0x8a05_004d;
    pub const JUMP_TAKEOFF_STATIONARY: u32 = 0xfb4d_afb5;
    pub const JUMP_LAND_MOVING: u32 = 0xadce_d6b8;
    pub const JUMP_LAND_STATIONARY: u32 = 0xc959_2be4;
    pub const EXIT_VEHICLE: u32 = 0x57b2_5a1f;
    pub const EXIT_VEHICLE_OPEN_DOOR: u32 = 0x253f_f6bb;
    pub const CRAWL_EXIT_VEHICLE: u32 = 0x10dc_cd7e;
    pub const GRAB_LADDER: u32 = 0x8484_7ed7;
    pub const GETUP: u32 = 0xa433_86b8;
    pub const MELEE_GETUP: u32 = 0x8f2b_12ce;
    pub const SUBDUE_DEFENDER: u32 = 0xc79e_9b70;
    pub const HIJACK_HIJACKER_A: u32 = 0x779c_968f;
    pub const HIJACK_HIJACKER_B: u32 = 0xed9f_8ee8;
    pub const HIJACK_HIJACKEE_A: u32 = 0xae7e_0d1e;
    pub const STAGGER_SHORT: u32 = 0x3eb6_2604;
    pub const STAGGER_IN_PLACE: u32 = 0x03ca_a640;
    pub const STAGGER_LONG: u32 = 0x9dfc_6a70;
    pub const DIE_ANIMATED_RAGDOLL: u32 = 0xd873_91b3;
}

use action::*;

/// Actions entered without a blend.
const SNAP: [u32; 13] = [
    JUMP,
    JUMP_LAND_MOVING,
    JUMP_LAND_STATIONARY,
    EXIT_VEHICLE,
    EXIT_VEHICLE_OPEN_DOOR,
    CRAWL_EXIT_VEHICLE,
    GRAB_LADDER,
    GETUP,
    MELEE_GETUP,
    SUBDUE_DEFENDER,
    HIJACK_HIJACKER_A,
    HIJACK_HIJACKER_B,
    HIJACK_HIJACKEE_A,
];

/// Actions entered with the [`QUICK`] blend.
const QUICK_INTO: [u32; 4] = [
    STAGGER_SHORT,
    STAGGER_IN_PLACE,
    STAGGER_LONG,
    DIE_ANIMATED_RAGDOLL,
];

/// The crossfade into action `next` from `previous` (`None` for the
/// first), seconds.
pub fn time(previous: Option<u32>, next: u32) -> f32 {
    let Some(previous) = previous else {
        return 0.0;
    };
    if (previous == JUMP_LAND_MOVING || previous == JUMP_LAND_STATIONARY) && next == IDLE {
        return QUICK;
    }
    if SNAP.contains(&next) {
        0.0
    } else if QUICK_INTO.contains(&next) {
        QUICK
    } else {
        DEFAULT
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_assets::name_hash;

    #[test]
    fn the_run_leans_into_a_held_turn_and_back() {
        let dt = 1.0 / 60.0;
        let mut lean = RunLean::default();
        // Turning left (heading growing) at 1 rad/s, running at 5 m/s.
        let mut a = 0.0;
        for _ in 0..14 {
            a = lean.step(dt, 5.0, dt, false);
        }
        // Not before a quarter of a second.
        assert_eq!(a, 0.0);
        for _ in 0..60 {
            a = lean.step(dt, 5.0, dt, false);
        }
        // Then all the way, the side away from the turn's sign: -3 degrees.
        assert!((a + RunLean::ANGLE).abs() < 1e-6, "{a}");
        // Straight again it eases back, at half the rate in.
        let mut n = 0;
        while lean.step(dt, 5.0, 0.0, false) != 0.0 {
            n += 1;
        }
        assert!((29..=31).contains(&n), "{n} frames");
    }

    #[test]
    fn walking_aiming_or_turning_slowly_does_not_lean() {
        let dt = 1.0 / 60.0;
        for (speed, turn, aimed) in [(1.4, 1.0, false), (5.0, 0.09, false), (5.0, 1.0, true)] {
            let mut lean = RunLean::default();
            for _ in 0..120 {
                assert_eq!(lean.step(dt, speed, turn * dt, aimed), 0.0);
            }
        }
    }

    #[test]
    fn a_held_lean_swaps_sides_at_once() {
        let dt = 1.0 / 60.0;
        let mut lean = RunLean::default();
        for _ in 0..60 {
            lean.step(dt, 5.0, dt, false);
        }
        // The count stays full, so turning right heads straight for +1.
        let a = lean.step(dt, 5.0, -dt, false);
        assert!(a > -RunLean::ANGLE, "{a}");
        for _ in 0..60 {
            lean.step(dt, 5.0, -dt, false);
        }
        assert!((lean.angle() - RunLean::ANGLE).abs() < 1e-6);
    }

    #[test]
    fn standing_stances_lower_the_body_and_others_do_not() {
        for s in [
            "Upright", "Crouched", "Cower", "Subdued", "Carrying", "Carried",
        ] {
            assert_eq!(stance_drop(s), STANCE_DROP, "{s}");
        }
        for s in [
            "Prone",
            "Swim",
            "InAir",
            "OnLadder",
            "KnockedDown",
            "InVehicle",
        ] {
            assert_eq!(stance_drop(s), 0.0, "{s}");
        }
    }

    #[test]
    fn carrying_jogs_from_halfway_between_the_carry_paces() {
        // The defaults, 1.5 and 2.9 m/s: the jog from 2.2.
        let paces = [1.5, 2.9];
        assert_eq!(carry_gait(paces, 0.05), LocoGait::Still);
        assert_eq!(carry_gait(paces, 1.0), LocoGait::Walk);
        assert_eq!(carry_gait(paces, 2.19), LocoGait::Walk);
        assert_eq!(carry_gait(paces, 2.2), LocoGait::Jog);
        // Never faster than the jog, however fast.
        assert_eq!(carry_gait(paces, 9.0), LocoGait::Jog);
        // Where the upright paces (2, 5, 7) would still walk, carrying jogs.
        assert_eq!(gait([2.0, 5.0, 7.0, -1.0], 3.0), LocoGait::Walk);
        assert_eq!(carry_gait(paces, 3.0), LocoGait::Jog);
    }

    #[test]
    fn action_hashes_are_their_names() {
        for (hash, name) in [
            (IDLE, "Idle"),
            (JUMP, "Jump"),
            (JUMP_TAKEOFF_MOVING, "JumpTakeoffMoving"),
            (JUMP_TAKEOFF_STATIONARY, "JumpTakeoffStationary"),
            (JUMP_LAND_MOVING, "JumpLandMoving"),
            (JUMP_LAND_STATIONARY, "JumpLandStationary"),
            (EXIT_VEHICLE, "ExitVehicle"),
            (EXIT_VEHICLE_OPEN_DOOR, "ExitVehicleOpenDoor"),
            (CRAWL_EXIT_VEHICLE, "CrawlExitVehicle"),
            (GRAB_LADDER, "GrabLadder"),
            (GETUP, "Getup"),
            (MELEE_GETUP, "MeleeGetup"),
            (SUBDUE_DEFENDER, "SubdueDefender"),
            (HIJACK_HIJACKER_A, "ActionHijackHijackerA"),
            (HIJACK_HIJACKER_B, "ActionHijackHijackerB"),
            (HIJACK_HIJACKEE_A, "ActionHijackHijackeeA"),
            (STAGGER_SHORT, "StaggerShort"),
            (STAGGER_IN_PLACE, "StaggerInPlace"),
            (STAGGER_LONG, "StaggerLong"),
            (DIE_ANIMATED_RAGDOLL, "DieAnimatedRagdoll"),
        ] {
            assert_eq!(hash, name_hash(name), "{name}");
        }
    }

    #[test]
    fn the_default_blend_is_a_fifth_of_a_second() {
        let some = name_hash("Pickup");
        assert_eq!(time(Some(IDLE), some), 0.2);
        assert_eq!(time(Some(some), IDLE), 0.2);
        assert_eq!(time(Some(UNNAMED), UNNAMED), 0.2);
        // Take-offs are not in the snap list, only the air `Jump`.
        assert_eq!(time(Some(IDLE), JUMP_TAKEOFF_MOVING), 0.2);
        assert_eq!(time(Some(IDLE), JUMP_TAKEOFF_STATIONARY), 0.2);
    }

    #[test]
    fn the_first_action_snaps() {
        assert_eq!(time(None, IDLE), 0.0);
        assert_eq!(time(None, STAGGER_LONG), 0.0);
    }

    #[test]
    fn jumps_landings_exits_ladders_getups_and_hijacks_snap() {
        for next in SNAP {
            assert_eq!(time(Some(IDLE), next), 0.0, "{next:08x}");
            assert_eq!(time(Some(JUMP), next), 0.0, "{next:08x}");
        }
    }

    #[test]
    fn staggers_and_the_ragdoll_death_blend_quickly() {
        for next in QUICK_INTO {
            assert_eq!(time(Some(IDLE), next), QUICK, "{next:08x}");
        }
        assert!((QUICK - 1.0 / 15.0).abs() < 1e-4);
    }

    #[test]
    fn gaits_change_halfway_between_the_paces() {
        use super::{LocoGait::*, gait};
        // Jennifer: 2, 5, 7 and 12 m/s; thresholds 3.5, 6 and 9.5.
        let jen = [2.0, 5.0, 7.0, 12.0];
        assert_eq!(gait(jen, 0.0), Still);
        assert_eq!(gait(jen, 0.01), Still);
        assert_eq!(gait(jen, 3.49), Walk);
        assert_eq!(gait(jen, 3.5), Jog);
        assert_eq!(gait(jen, 5.99), Jog);
        assert_eq!(gait(jen, 6.0), Run);
        assert_eq!(gait(jen, 9.49), Run);
        assert_eq!(gait(jen, 9.5), Sprint);
        // The program's defaults, no sprint: 1.85, then 3.75 and on.
        let people = [1.2, 2.5, 5.0, -1.0];
        assert_eq!(gait(people, 1.84), Walk);
        assert_eq!(gait(people, 1.85), Jog);
        assert_eq!(gait(people, 3.74), Jog);
        assert_eq!(gait(people, 3.75), Run);
        assert_eq!(gait(people, 5.0), Run);
        assert_eq!(gait(people, 50.0), Run);
        assert_eq!((super::GAIT, super::STILL), (0.3, 0.1));
        // A creeping walker stands: 0.1 m/s is 0.01 squared.
        assert_eq!(gait(people, 0.05), Still);
        assert_eq!(gait(people, 0.1), Still);
        assert_eq!(gait(people, 0.11), Walk);
    }

    #[test]
    fn a_landing_settles_into_idle_quickly() {
        assert_eq!(time(Some(JUMP_LAND_MOVING), IDLE), QUICK);
        assert_eq!(time(Some(JUMP_LAND_STATIONARY), IDLE), QUICK);
        // Only into Idle: a landing into anything else blends as usual.
        assert_eq!(time(Some(JUMP_LAND_MOVING), UNNAMED), DEFAULT);
        assert_eq!(time(Some(JUMP_LAND_STATIONARY), JUMP), 0.0);
    }

    #[test]
    fn the_beta_values_are_gone() {
        // The beta faded 0.25 s into loops and 0.1 s into one-shots
        // whatever the clips (invented); neither is an original time.
        for previous in [None, Some(IDLE), Some(JUMP_LAND_MOVING)] {
            for next in [IDLE, UNNAMED, JUMP, STAGGER_SHORT] {
                let t = time(previous, next);
                assert!(t != 0.25 && t != 0.1, "{t}");
            }
        }
    }
}
