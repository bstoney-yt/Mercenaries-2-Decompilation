//! An AI helicopter pilot as the 360 code flies one: its mind keeps a
//! small state of the helicopter (0x822BCDC8, each think) and its tasks
//! work the four stick messages a player's pad sends (lift 0xE6FA6B1B,
//! yaw 0x30FBBF64, ahead 0x330850A1, sideways 0x11C78A3C) through a
//! handful of controllers: hold a height (0x822D3288), a heading
//! (0x822D3370), a speed ahead (0x822D3438) and sideways (0x822D34D8);
//! hover (0x822D35A0) and fly to a point (0x822D39F0, 0x822D3798,
//! 0x822D3638). A message holds until the next sets it again, so each
//! controller here leaves the parts of the stick it does not send.
//!
//! Provenance: all from the 360 code, apart from where it says
//! otherwise. The 360's mind thinks each game frame and its height and
//! heading terms are differences since its last think, so a pilot
//! thinking at another rate reacts by those as its rate says; the
//! alpha's thinks once each of its frames (as the 360's, the rate
//! itself not traced).

use m2_math::glam::{Quat, Vec3};

use crate::tuning::{FlightTuning, PilotTuning};

/// The four stick messages as the 360 code sends them, each -1 to 1:
/// climb (+), turn right (+), ahead (+) and slide right (+).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PilotStick {
    pub lift: f32,
    pub yaw: f32,
    pub ahead: f32,
    pub right: f32,
}

/// The helicopter's state an AI pilot's mind keeps (its 0xD4 bytes at
/// mind+0x960), as far as flying needs it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeliPilot {
    pub tuning: PilotTuning,
    /// Its fastest ahead, sideways and climb, m/s (`_HelicopterPhysicsAi`'s
    /// `MaxFwdSpeed`, `MaxRightSpeed`, `MaxElevationSpeed`: +0x44, +0x48,
    /// +0x4C, from 0x822BCC08).
    pub fastest: (f32, f32, f32),
    /// Where it is and which way it heads, at this think and the last
    /// (the mind's +0x50C and +0x518; its height +0x10 and +0x14).
    pub at: Vec3,
    pub turn: Quat,
    pub heading: f32,
    pub last_heading: f32,
    pub height: f32,
    pub last_height: f32,
    /// Its velocity along its own z (ahead), x and y, m/s (+0x38, +0x3C,
    /// +0x40).
    pub along: Vec3,
    /// The ground under it (+0x8; +0xC is that less 10), and how far it
    /// is over it (+0x4), m.
    pub ground: f32,
    pub clearance: f32,
    /// The heading it flies to face (+0xC8).
    pub face: f32,
    /// The stick as it was last sent.
    pub stick: PilotStick,
    /// The way it steers when going round things (+0x50, +0x54: a
    /// heading and a climb, radians), and how long it keeps steering by
    /// them, and since something was in its way, s (+0x98, +0x9C; each
    /// think takes its time off them, 0x822BCDC8).
    pub steer_heading: f32,
    pub steer_climb: f32,
    pub steering: f32,
    pub blocked: f32,
    /// Its last sweep round things ([`fly_round_to`](Self::fly_round_to)):
    /// the box's middle, turn and half size, the way, how far, and the
    /// share of it made (1 clear). For log lines.
    pub swept: Option<(Vec3, Quat, Vec3, Vec3, f32, f32)>,
    /// Its sticks' scale for its load ([`carry_scale`]; 1 with none).
    pub carry: f32,
    /// It has been off the ground half a second or more (the mind's
    /// +0x70D bit 0x80, from its physics' ground time, 0x822BCDC8).
    pub airborne: bool,
    /// What it carries slung under it, if anything ([`Slung`]).
    pub load: Option<Slung>,
    /// Where its winch is while the load hangs on its cable (+0xB0): a
    /// careful delivery brings this over its point. `None`: there is no
    /// cable (invented, a load fixed under it), and it brings the load.
    pub winch: Option<Vec3>,
    /// Its winch's cable hanging out with nothing on it: where its hook is
    /// (+0xB0) and the winch's `Length`, m (+0xC0). Set for a pickup
    /// ([`pick_up`](Self::pick_up)); its height is then the hook's
    /// (+0x10, 0x822BCDC8 with flag 0x20).
    pub cable: Option<(Vec3, f32)>,
    /// Its attack (the task `HeliAttack`, [`HeliPilot::attack`]): which
    /// part of it (+0x0: circling, a run over the target, turning back),
    /// where on its circle it is (+0x64, radians), how long to its next
    /// crossing over (+0x80, s) and how long its run fires (+0x8C, s).
    pub attack_part: u8,
    pub orbit: f32,
    pub cross_in: f32,
    pub run_fire: f32,
    /// How long, in all, its delivery has held an unsteady load where it
    /// would let a steady one go, s ([`UNSTEADY_HOLD`], invented).
    held_unsteady: f32,
    /// Its idle (the task `HeliIdle`, [`HeliPilot::idle`]): which part of
    /// it (+0x0: moving, circling, hovering), the point it faces as it
    /// hovers (+0x20), how long it hovers yet (+0x90) and how long to its
    /// next nudge (+0x94), s.
    pub idle_part: IdlePart,
    pub idle_point: Vec3,
    pub hover_left: f32,
    pub nudge_in: f32,
    /// Flying to a point, its slide goes to what it asks by this share a
    /// think (the think's seconds: 0x822D34D8 with flag 0x02 of +0xD0, its
    /// last slide in +0xCC). `None`: at once.
    pub slide_share: Option<f32>,
    thought: bool,
}

/// How a pickup stands ([`HeliPilot::pick_up`]): the task's results 2, 3
/// and 4.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickUp {
    Flying,
    Done,
    Failed,
}

/// Holding what it came for, a pickup's helicopter rises to this many of
/// its winch's lengths over the ground (0x820BB6AC), and is done past
/// this many (0x820F8EB0).
const PICKUP_RISE: f32 = 1.5;
const PICKUP_DONE: f32 = 1.3;

/// The parts of an idle AI helicopter's cycle (`TaskHeliIdle_Update`
/// 0x822AEDB8, record +0x0).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IdlePart {
    /// 0: to its goal's point (`HeliIdle_MoveStep` 0x822AE970).
    #[default]
    Move,
    /// 1: onto a circle round its target (`HeliIdle_CircleStep`
    /// 0x822AEB28).
    Circle,
    /// 2: hovering, nudged (`HeliIdle_HoverStep` 0x822AEC78).
    Hover,
}

/// How near its circle's radius it must come to stop circling, m
/// (0x822AEB28: 6.0).
pub const IDLE_ON_CIRCLE: f32 = 6.0;
/// How often a hovering idle helicopter is nudged, s (0x822AEC78: 0.5).
pub const IDLE_NUDGE: f32 = 0.5;

/// A load slung under a helicopter, as its pilot's state keeps it
/// (+0xB0 its winch's place, +0xBC the load, flag 0x04 of +0xD0).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slung {
    /// Where the load is. The 360 brings its winch over the point, not the
    /// load: +0xB0 is the winch's +0x1DC, its bone carried with the
    /// helicopter (0x82198638), here [`HeliPilot::winch`].
    pub at: Vec3,
    /// How far its underside hangs under the helicopter's origin as the
    /// pilot reckons it, m ([`slung_below`]).
    pub below: f32,
    /// It hangs steady under the winch: within 2 m of it across, and under
    /// 4 m/s against the helicopter (0x822BCDC8's flag 0x04: its place
    /// +0x3C off +0xB0, squared, under 0x820B7B6C's 4; its velocity +0x4C
    /// less the pilot's +0x37C, squared, under 0x820BB2F0's 16): see
    /// [`hangs_steady`].
    pub under: bool,
    /// How fast it goes, m/s (its object's velocity, 0x822AFA18 through
    /// the object's +0x4C).
    pub velocity: Vec3,
    /// Its mass, kg (its physics' mass, the object's vtable +0x60 in
    /// 0x822BCDC8), for [`carry_scale`].
    pub mass: f32,
}

/// A slung load hangs steady within this of its winch across, m
/// (0x820B7B6C: 4, squared).
pub const STEADY_ACROSS: f32 = 2.0;
/// ... and under this speed against the helicopter, m/s (0x820BB2F0: 16,
/// squared).
pub const STEADY_SPEED: f32 = 4.0;

/// Whether a load at `load` going at `load_velocity` hangs steady under the
/// winch at `winch` of a helicopter going at `velocity` (0x822BCDC8's flag
/// 0x04, [`Slung::under`]): under [`STEADY_ACROSS`] off it across and under
/// [`STEADY_SPEED`] against the helicopter. Inferred: the speed is of all
/// three axes, and the load's place is its body's origin.
pub fn hangs_steady(load: Vec3, winch: Vec3, load_velocity: Vec3, velocity: Vec3) -> bool {
    (load - winch).with_y(0.0).length_squared() < STEADY_ACROSS * STEADY_ACROSS
        && (load_velocity - velocity).length_squared() < STEADY_SPEED * STEADY_SPEED
}

/// How long in all a careful delivery holds an unsteady load where it
/// would let a steady one go (winch within 2 m, underside within the drop
/// height) before it lets it go anyway, s. INVENTED: the 360 holds it until
/// steady, but here a load that grounds behind the winch may never be (see
/// the delivery gap note, docs/fidelity/gaps/helicopter-delivery.md).
pub const UNSTEADY_HOLD: f32 = 4.0;

/// Of a slung load's largest side, the share the pilot reckons it hangs
/// under its cable's end (0x822BCDC8 with 0x820CAF1C: 0.75).
pub const LOAD_SPAN: f32 = 0.75;

/// How far under the helicopter's origin its pilot reckons a slung load's
/// underside hangs, m: its winch's whole `Length` (the winch's +0x15C,
/// 0x821952E8 sets it from the template; not the cable paid out) plus
/// [`LOAD_SPAN`] of the largest side of the load's bounds (`size`, the
/// load's parts' bounds, 0x82182FF8). From the 360 code: 0x822BCDC8 sets
/// the mind's +0x10, the height its delivery brings over the drop point
/// (0x822D39F0) and its clearance is taken from, to the helicopter's
/// height less this. A reckoning, not where the load is: a load hooked at
/// its top comes over the point that much higher.
pub fn slung_below(winch_length: f32, size: Vec3) -> f32 {
    winch_length + LOAD_SPAN * size.max_element()
}

/// What a pilot's every stick but its turn is scaled by while it carries
/// a load of `mass` kg (the mind's +0xC4): 0.8 less 0.2 x the load's
/// tonnes, at most one tonne counted. From the 360 code: 0x822BCDC8 sets
/// it (1 with no load) and 0x822D3288, 0x822D3438, 0x822D34D8,
/// 0x822D3798 and 0x822D4848 multiply their lift, ahead and across by it
/// when the mind carries (+0xD0 flag 0x40); 0x822D39F0 divides the
/// distance it starts slowing in by it.
pub fn carry_scale(mass: f32) -> f32 {
    0.8 - 0.2 * (mass * 0.001).min(1.0)
}

/// Where a careless drop reckons `load` lands for a point at `target`'s
/// height (0x822AFA18): carried on at its velocity across for its fall
/// time, `sqrt(2 x its height over the point / 9)`.
pub fn careless_landing(load: Slung, target: Vec3) -> Vec3 {
    let height = load.at.y - target.y;
    let fall = (height * 2.0 / CARELESS_FALL).max(0.0).sqrt();
    load.at + load.velocity.with_y(0.0) * fall
}

/// The furthest across from its point a careless drop's helicopter lets
/// go, and the furthest its reckoned landing may be (0x822AFA18: 900 and
/// 225 squared), m.
pub const CARELESS_REACH: (f32, f32) = (30.0, 15.0);

/// A careless drop's aim, metres: this share of the way left across, at
/// most this far ahead; within the near distance it hovers over the
/// point (0x822AFA18: 0x820CAF1C, 0x820B7FB8, 0x820BAEEC).
const CARELESS_SHARE: f32 = 0.75;
const CARELESS_AHEAD: f32 = 50.0;
const CARELESS_NEAR: f32 = 10.0;
/// The fall the careless drop reckons with: 9 m/s² (0x820F99C4 is 2/9).
const CARELESS_FALL: f32 = 9.0;

/// `x` held to -1..1, as each controller holds its message.
fn unit(x: f32) -> f32 {
    x.clamp(-1.0, 1.0)
}

/// An angle wrapped to -pi..pi (0x82854068).
fn wrap(a: f32) -> f32 {
    let t = std::f32::consts::TAU;
    a - t * ((a + std::f32::consts::PI) / t).floor()
}

/// The heading of a direction, radians (0x82855048: from its x and z).
pub fn heading_of(v: Vec3) -> f32 {
    v.x.atan2(v.z)
}

/// What an attacking pilot's target is, as its mind's target record has
/// it (0x822B0338).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AttackTarget {
    /// Where it is and how it moves.
    pub at: Vec3,
    pub velocity: Vec3,
    /// How long since it was last seen, s (the record's +0x8C).
    pub unseen: f32,
    /// How fast its gun's rounds fly, m/s, if it has a gun (0x822D5620
    /// leads by them; without one it leads by 1.5 s).
    pub round_speed: Option<f32>,
}

/// What an attacking pilot does with its gun ([`HeliPilot::attack`]):
/// aims at a point, or fires at it (0x822AE598 modes 3, and 1 or 2 by
/// the gun's own firing, 0x822B0578).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gun {
    Aim(Vec3),
    Fire(Vec3),
}

/// How a landing goes ([`HeliPilot::land_near`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Landing {
    Flying,
    /// Down (the task done).
    Landed,
    /// No spot found (the task failed).
    Failed,
}

/// 0x822D40E0 and 0x822D3FC8: eight rays `reach` long from `at`, fanned
/// 45 degrees either side of `way` about the up axis, evenly; each
/// side's (the first four, then the last) mean share of its ray that is
/// clear (1 for a ray that meets nothing, inferred: the 360 sums each
/// query's fraction), less a half and doubled, kept above 0; the first
/// side's less the second's, doubled. The pilot turns its heading by
/// minus this x pi a second: toward the open side.
fn fan_turn(at: Vec3, way: Vec3, reach: f32, world: &mut dyn PilotWorld) -> f32 {
    let flat = way.with_y(0.0).normalize_or_zero();
    let share = |i: usize, world: &mut dyn PilotWorld| {
        let angle = -std::f32::consts::FRAC_PI_4 + i as f32 * std::f32::consts::FRAC_PI_2 / 7.0;
        let to = at + Quat::from_rotation_y(angle) * flat * reach;
        world
            .ground(at, to)
            .map_or(1.0, |hit| (hit.distance(at) / reach).min(1.0))
    };
    let mut side = [0.0f32; 2];
    for i in 0..8 {
        side[i / 4] += share(i, world) / 4.0;
    }
    let open = |s: f32| (s - 0.5).max(0.0) * 2.0;
    (open(side[0]) - open(side[1])) * 2.0
}

/// What a pilot looks at in the world as it goes round things.
pub trait PilotWorld {
    /// The first solid thing on the line from `from` to `to`: where.
    fn ground(&mut self, from: Vec3, to: Vec3) -> Option<Vec3>;
    /// How far, of `max` metres along `way`, a box of half extents
    /// `half` turned `turn` goes from `origin` before it meets something
    /// (1 if nothing).
    fn sweep(&mut self, origin: Vec3, turn: Quat, half: Vec3, way: Vec3, max: f32) -> f32;
    /// Whether that box, at `origin`, starts in the ground.
    fn in_ground(&mut self, origin: Vec3, turn: Quat, half: Vec3) -> bool {
        let _ = (origin, turn, half);
        false
    }
    /// Whether the landing clearance disc of `radius` (0.1 m tall)
    /// swept from `top` down `down` metres meets anything
    /// ([`crate::heli_land`]'s clearance checks).
    fn column(&mut self, top: Vec3, down: f32, radius: f32) -> bool {
        let _ = (top, down, radius);
        false
    }
    /// [`column`](Self::column) for the upper clearance check over a
    /// landing spot, which passes through trees: from the 360 code,
    /// 0x822CDB60 gathers the bodies in a box the clear radius wide over
    /// the spot (`PgHavokManager_RayCast`), adds every one of kind 6 whose
    /// object carries the label `tree` (0x71246D6D, store 0x83653C4C) to
    /// the cast's ignore list (`BodyList_AddWithAttached`), then casts
    /// (0x822CE820). The lower check, before it, has only the helicopter
    /// on that list.
    fn column_past_trees(&mut self, top: Vec3, down: f32, radius: f32) -> bool {
        self.column(top, down, radius)
    }
    /// The water's height over `at`, if there is water there.
    fn water(&mut self, at: Vec3) -> Option<f32> {
        let _ = at;
        None
    }
}

/// The alpha's physics as a pilot sees it, past its own helicopter.
pub struct Sight<'a> {
    pub physics: &'a crate::Physics,
    pub own: crate::VehicleId,
    /// The world's index, for which of its objects are trees (a landing
    /// spot's upper clearance check passes through them); `None` sees
    /// every tree as solid.
    pub trees: Option<&'a crate::world::WorldIndex>,
}

impl std::fmt::Debug for Sight<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sight").field("own", &self.own).finish()
    }
}

impl PilotWorld for Sight<'_> {
    fn ground(&mut self, from: Vec3, to: Vec3) -> Option<Vec3> {
        let d = to - from;
        self.physics
            .cast_ray_past(from, d, d.length(), self.own)
            .map(|(t, _)| from + d.normalize_or_zero() * t)
    }

    fn sweep(&mut self, origin: Vec3, turn: Quat, half: Vec3, way: Vec3, max: f32) -> f32 {
        self.physics
            .cast_box_pilot(origin, turn, half, way, max, Some(self.own))
            .map_or(1.0, |t| (t / max).clamp(0.0, 1.0))
    }

    fn in_ground(&mut self, origin: Vec3, turn: Quat, half: Vec3) -> bool {
        self.physics
            .pilot_box_in_ground(origin, turn, half, Some(self.own))
    }

    fn column(&mut self, top: Vec3, down: f32, radius: f32) -> bool {
        self.physics
            .disc_meets_below(top, down, radius, Some(self.own))
    }

    fn column_past_trees(&mut self, top: Vec3, down: f32, radius: f32) -> bool {
        let trees = self.trees;
        self.physics
            .disc_meets_below_except(top, down, radius, Some(self.own), &|k| {
                trees.is_some_and(|i| i.is_tree(k))
            })
            .is_some()
    }

    fn water(&mut self, at: Vec3) -> Option<f32> {
        self.physics.sea_at(at.x, at.z)
    }
}

impl HeliPilot {
    /// A pilot for a helicopter with its `AiHelicopter` record and its AI
    /// handling (its fastest speeds).
    pub fn new(tuning: PilotTuning, flight: &FlightTuning) -> Self {
        Self {
            tuning,
            fastest: (flight.forward, flight.sideways, flight.climb),
            at: Vec3::ZERO,
            turn: Quat::IDENTITY,
            heading: 0.0,
            last_heading: 0.0,
            height: 0.0,
            last_height: 0.0,
            along: Vec3::ZERO,
            ground: 0.0,
            clearance: 0.0,
            face: 0.0,
            stick: PilotStick::default(),
            steer_heading: 0.0,
            steer_climb: 0.0,
            steering: 0.0,
            blocked: 0.0,
            swept: None,
            carry: 1.0,
            airborne: false,
            load: None,
            winch: None,
            cable: None,
            attack_part: 0,
            orbit: 0.0,
            cross_in: 0.0,
            run_fire: 0.0,
            held_unsteady: 0.0,
            idle_part: IdlePart::Move,
            idle_point: Vec3::ZERO,
            hover_left: 0.0,
            nudge_in: 0.0,
            slide_share: None,
            thought: false,
        }
    }

    /// A think of the task `HeliIdle` (`TaskHeliIdle_Update` 0x822AEDB8),
    /// for a pilot (the 360 ends it at once for anyone else). `goal` is
    /// its goal's point (the mind's +0x2DC); `target` its target's place
    /// (+0x3B8's object, +0x7F4) and `point` the point it watches (+0x80C's
    /// object), if it has them; `rand` gives numbers in 0..1 (0x8215E260).
    ///
    /// - Moving, it flies to `goal`; once it has a target and a point it
    ///   keeps the point and circles.
    /// - Circling, it flies to where it is on the circle of its
    ///   `SearchRadius` round the target, `SearchHeight` over it, facing
    ///   the target; within [`IDLE_ON_CIRCLE`] of the radius it hovers for
    ///   its `SearchTime` (the `AiHelicopter` record's +0x68, +0x6C, +0x70,
    ///   0x822BCC08).
    /// - Hovering, it faces the point and holds no speed ahead; every
    ///   [`IDLE_NUDGE`] s its lift is set to a random -0.5..0.5 and its
    ///   slide to -1..1 (the stick messages 0xE6FA6B1B and 0x11C78A3C);
    ///   its time up, it moves again.
    ///
    /// Inferred: moving, at its full haste and facing its way (0x822AE970
    /// picks among the 360's fly and hover helpers by its box and flags,
    /// not followed); circling, by [`fly_to`](Self::fly_to) without going
    /// round what is in its way (0x822D43A8's sweep). Its timers run down
    /// here, as the 360's think runs +0x84..+0x9C down (0x822BCDC8).
    pub fn idle(
        &mut self,
        goal: Vec3,
        target: Option<Vec3>,
        point: Option<Vec3>,
        rand: &mut dyn FnMut() -> f32,
        dt: f32,
    ) -> PilotStick {
        for t in [&mut self.hover_left, &mut self.nudge_in] {
            if *t > 0.0 {
                *t -= dt;
            }
        }
        match self.idle_part {
            IdlePart::Move => {
                let stick = self.fly_to(goal, 1.0, true);
                if let (Some(_), Some(p)) = (target, point) {
                    self.idle_point = p;
                    self.idle_part = IdlePart::Circle;
                }
                stick
            }
            IdlePart::Circle => {
                let Some(t) = target else {
                    self.idle_part = IdlePart::Move;
                    return self.stick;
                };
                let centre = t + Vec3::Y * self.tuning.search_height;
                let out = Vec3::new(self.at.x - centre.x, 0.0, self.at.z - centre.z);
                let gap = out.length();
                let radius = self.tuning.search_radius;
                let on = centre + out.normalize_or(Vec3::Z) * radius;
                self.fly_to(on, 1.0, false);
                self.hold_heading(heading_of(-out));
                if (gap - radius).abs() < IDLE_ON_CIRCLE {
                    self.idle_part = IdlePart::Hover;
                    self.hover_left = self.tuning.search_time;
                }
                self.stick
            }
            IdlePart::Hover => {
                self.hold_heading(heading_of(self.idle_point - self.at));
                self.hold_ahead(0.0);
                if self.nudge_in <= 0.0 {
                    self.stick.lift = rand() - 0.5;
                    self.stick.right = (rand() - 0.5) * 2.0;
                    self.nudge_in = IDLE_NUDGE;
                }
                if self.hover_left <= 0.0 {
                    self.idle_part = IdlePart::Move;
                }
                self.stick
            }
        }
    }

    /// Takes in the helicopter at a think (0x822BBAB8, 0x822BCDC8): where
    /// it is, how it is turned, its velocity (world), and the ground
    /// straight under it (the 360 casts from 1000 m down to -1000 m,
    /// 0x822ED8C0; `None` keeps the last it found).
    pub fn sense(&mut self, at: Vec3, turn: Quat, velocity: Vec3, ground: Option<f32>, dt: f32) {
        for t in [&mut self.steering, &mut self.blocked, &mut self.run_fire] {
            if *t > 0.0 {
                *t -= dt;
            }
        }
        let heading = heading_of(turn * Vec3::Z);
        if self.thought {
            self.last_heading = self.heading;
            self.last_height = self.height;
        } else {
            self.last_heading = heading;
            self.last_height = at.y;
            self.thought = true;
        }
        self.at = at;
        self.turn = turn;
        self.heading = heading;
        // With a load its height is the load's underside's (+0x10).
        // With its cable out and empty, the winch's length under it.
        self.height = at.y
            - match (self.load, self.cable) {
                (Some(l), _) => l.below,
                (None, Some((_, length))) => length,
                (None, None) => 0.0,
            };
        self.carry = self.load.map_or(1.0, |l| carry_scale(l.mass));
        self.along = Vec3::new(
            velocity.dot(turn * Vec3::X),
            velocity.dot(turn * Vec3::Y),
            velocity.dot(turn * Vec3::Z),
        );
        if let Some(g) = ground {
            self.ground = g;
        }
        // The higher of +0x8 and +0xC (10 below it): the ground itself.
        self.clearance = (at.y - self.ground).max(0.0) - (at.y - self.height);
    }

    /// Climbs or comes down towards `height` (0x822D3288): unless
    /// `forced`, no lower than its `MinAltitude` over the ground while
    /// under it. Its lift: 0.5 x the height still to go less 25 x how far
    /// it rose since its last think.
    pub fn hold_height(&mut self, height: f32, forced: bool) {
        let mut want = height;
        if !forced && self.clearance < self.tuning.min_altitude {
            want = self.ground + self.tuning.min_altitude;
        }
        let e = want - self.height;
        let rose = (want - self.last_height) - e;
        self.stick.lift = unit(-rose * 25.0 + e * 0.5) * self.carry;
    }

    /// Turns towards `heading` (0x822D3370): 10 x the turn still to go
    /// less 10 x how far it turned since its last think, as a turn right.
    pub fn hold_heading(&mut self, heading: f32) {
        let e = wrap(heading - self.heading);
        let turned = wrap(e - (heading - self.last_heading));
        self.stick.yaw = -unit(turned * 10.0 + e * 10.0);
    }

    /// Works towards `speed` ahead, m/s (0x822D3438): 2 x the speed still
    /// to go.
    pub fn hold_ahead(&mut self, speed: f32) {
        self.stick.ahead = unit((speed - self.along.z) * 2.0) * self.carry;
    }

    /// Works towards `speed` along its own +x (its left), m/s
    /// (0x822D34D8): a slide right of -5 x the speed still to go, at once
    /// (its smoothing: [`slide_share`](Self::slide_share)).
    pub fn hold_across(&mut self, speed: f32) {
        self.stick.right = unit((speed - self.along.x) * -5.0) * self.carry;
    }

    /// Hovers at `height` (0x822D35A0), over the ground if `over_ground`,
    /// else a world height: holds it (forced), holds its heading as it
    /// is, and works to no speed ahead or across.
    pub fn hover(&mut self, height: f32, over_ground: bool) -> PilotStick {
        let height = if over_ground {
            height + self.ground
        } else {
            height
        };
        self.hold_height(height, true);
        self.hold_heading(self.heading);
        self.hold_across(0.0);
        self.hold_ahead(0.0);
        self.stick
    }

    /// Flies to `target` (0x822D39F0) at `haste` (0 to 1) of its fastest,
    /// slowing over its last `MaxFwdSpeed` metres, turning to face the
    /// way if `facing`; within half a metre it hovers at its height.
    pub fn fly_to(&mut self, target: Vec3, haste: f32, facing: bool) -> PilotStick {
        self.fly_to_from(target, haste, facing, self.at)
    }

    /// As [`fly_to`](Self::fly_to), with the level offset measured from
    /// `from` instead of its own middle: 0x822D39F0's last flag, set by
    /// the delivery so its winch, not its middle, comes over the point
    /// (the 360 takes the offset from its winch's x and z, +0xB0 and +0xB8
    /// of the mind's record; its height is still its own).
    pub fn fly_to_from(
        &mut self,
        target: Vec3,
        haste: f32,
        facing: bool,
        from: Vec3,
    ) -> PilotStick {
        let d = Vec3::new(target.x - from.x, target.y - self.height, target.z - from.z);
        self.face = heading_of(d);
        let gap = d.length();
        if gap < 0.5 {
            return self.hover(target.y, false);
        }
        // With a load it starts slowing further out (0x822D39F0).
        let reach = self.fastest.0 / self.carry;
        let haste = if gap >= reach {
            haste
        } else {
            gap / reach * haste
        };
        self.fly_along(haste, d, facing)
    }

    /// Flies along `d` at `haste` of its fastest (0x822D3798): faces its
    /// way if `facing`, then works to the velocity 0x822D3638 asks along
    /// its own axes, its climb by 2 x the climb still to go.
    fn fly_along(&mut self, haste: f32, d: Vec3, facing: bool) -> PilotStick {
        if facing {
            self.hold_heading(self.face);
        }
        let (ahead, across, up) = self.velocity_along(haste, d);
        self.hold_ahead(ahead);
        let slid = self.stick.right;
        self.hold_across(across);
        if let Some(share) = self.slide_share {
            self.stick.right = slid + (self.stick.right - slid) * share;
        }
        self.stick.lift = unit((up - self.along.y) * 2.0) * self.carry;
        self.stick
    }

    /// Flies at `to` on a path it follows (0x822D3798 from
    /// `HeliIdle_MoveStep` 0x822AE970), without slowing for it, at `haste`
    /// (over 1 asks more than its fastest). It faces the way the path runs
    /// (`along`) while under half its `width` off it (`off`), `to` when
    /// over its width off, and between the two a way between them.
    pub fn fly_on_path(
        &mut self,
        to: Vec3,
        haste: f32,
        along: Vec3,
        off: f32,
        width: f32,
    ) -> PilotStick {
        let d = to - self.at;
        let half = width * 0.5;
        let way = if off > width {
            d
        } else if off >= half && off > 0.0 {
            along + (d - along) * ((off - half) / off)
        } else {
            along
        };
        self.face = heading_of(way);
        self.fly_along(haste, d, true)
    }

    /// How far ahead on its path it looks at the next think, metres
    /// (0x822D3798 into the mind's +0x344): 0.75 of its `width` for each
    /// of 1 to 4, 1 more than the share of its fastest it goes ahead at.
    pub fn path_reach(&self, width: f32) -> f32 {
        (self.along.z / self.fastest.0 + 1.0).clamp(1.0, 4.0) * width * 0.75
    }

    /// Takes off (the task `HeliTakeoff`, 0x822AF2F8): the climb held
    /// until it is 10 m over the ground and off it; then the climb let go
    /// and done (`true`).
    pub fn take_off(&mut self) -> (PilotStick, bool) {
        if self.clearance < 10.0 || !self.airborne {
            self.stick.lift = 1.0;
            (self.stick, false)
        } else {
            self.stick.lift = 0.0;
            (self.stick, true)
        }
    }

    /// Delivers its load to `target` (the task `HeliDeliver`, 0x822AFA18,
    /// for the scripts' `Ai.Deliver`, request 0x1A whose goal bit 40 only
    /// it gives): over `half_wide` (0x2C0, half its wider side) away
    /// across, it flies round things to the point; within 2 m across, its
    /// load hanging steady ([`Slung::under`]) and its underside within
    /// `drop` m over the ground (the order's value, 0.5 when none,
    /// 0x822DC468), it lets go (`true`; the message 0xB422F25E) and hovers
    /// its `MinAltitude` up; else it comes down
    /// onto the point. With nothing slung it flies on 1000 m ahead the
    /// way it heads (0x822AF900). The task never ends of itself. The flags
    /// it hands on (0x822AFE9C, 0x822AFF58): flying round to the point,
    /// facing its way and not held over the ground (r6 1, r7 0); coming
    /// in, not facing and measured from its winch (r6 0, r7 1,
    /// [`fly_to_from`](Self::fly_to_from)). Its distances across are its
    /// winch's ([`HeliPilot::winch`]), else its load's. INVENTED for the
    /// release's 2 m: which position 0x822AFA18 measures there is not
    /// proven, so a load up to 2 m off the winch may go further than 2 m
    /// from the point (see the delivery gap note). An unsteady load it holds over the point
    /// until it is steady, or (invented) until it has held it there,
    /// unsteady, [`UNSTEADY_HOLD`] s in all: the count is kept while it
    /// drifts out of place and back, and starts again with nothing slung.
    ///
    /// INVENTED: coming in (and, careless, within [`CARELESS_NEAR`] m) it
    /// holds the heading it has. Its fly call sends no turn there, and a
    /// message holds until the next, so the last turn of flying round could
    /// spin it until it let go (reproduced in synthetic starts near the
    /// point; not confirmed as what was seen in play). The 360
    /// sends this hold in its pickup's same place (0x822AFF88) and in its
    /// hover (0x822D35A0); whether `HeliDeliver` sends one, or lets its
    /// sticks go first, is not traced.
    ///
    /// `careless` (the order's flag, `Ai.Deliver`'s sixth value, the
    /// scripts' `bCareless`; 0x822DC468 sets the goal's +0x3C by it) drops
    /// it on the move instead ([`deliver_careless`](Self::deliver_careless)).
    #[allow(clippy::too_many_arguments)]
    pub fn deliver(
        &mut self,
        target: Vec3,
        drop: f32,
        careless: bool,
        half_wide: f32,
        size: (f32, f32),
        world: &mut dyn PilotWorld,
        dt: f32,
    ) -> (PilotStick, bool) {
        let Some(load) = self.load else {
            self.held_unsteady = 0.0;
            let ahead = Vec3::new(self.heading.sin(), 0.0, self.heading.cos());
            let away = self.at + ahead * 1000.0;
            let stick = self.fly_round_to(away, 1.0, true, true, size, world, dt);
            return (stick, false);
        };
        if careless {
            return self.deliver_careless(target, load, size, world, dt);
        }
        let from = self.winch.unwrap_or(load.at);
        let across = (target - from).with_y(0.0).length();
        if across > half_wide {
            self.face = self.heading;
            let stick = self.fly_round_to(target, 1.0, true, false, size, world, dt);
            return (stick, false);
        }
        if across <= 2.0 && self.clearance <= drop {
            if load.under || self.held_unsteady >= UNSTEADY_HOLD {
                self.held_unsteady = 0.0;
                let stick = self.hover(self.tuning.min_altitude, true);
                return (stick, true);
            }
            self.held_unsteady += dt;
        }
        self.fly_to_from(target, 1.0, false, from);
        self.hold_heading(self.heading);
        (self.stick, false)
    }

    /// Picks up what lies with its middle at `aim` (the task
    /// `HeliPickup`, 0x822AFF88, for the scripts' `Pickup` goal), its
    /// winch `length` m long. Over `half_wide` (+0x2C0) away across, by
    /// its hook once its cable is out, it flies round things to it,
    /// facing its way; within, it brings its hook down onto the middle,
    /// holding its heading, for the winch's magnet to take it (0x82197710;
    /// it never steers the hook itself). `holding`: whether what hangs on
    /// the winch is the target, `None` with nothing on. Holding it, it
    /// rises to 1.5 winch lengths over the ground and is done once what
    /// hangs is over 1.3 of them up; holding anything else, it has failed.
    #[allow(clippy::too_many_arguments)]
    pub fn pick_up(
        &mut self,
        aim: Vec3,
        length: f32,
        holding: Option<bool>,
        half_wide: f32,
        size: (f32, f32),
        world: &mut dyn PilotWorld,
        dt: f32,
    ) -> (PilotStick, PickUp) {
        match holding {
            Some(true) => {
                let stick = self.hover(length * PICKUP_RISE, true);
                let done = self.clearance > length * PICKUP_DONE;
                return (stick, if done { PickUp::Done } else { PickUp::Flying });
            }
            Some(false) => return (self.stick, PickUp::Failed),
            None => {}
        }
        let from = self.cable.map_or(self.at, |(hook, _)| hook);
        let across = (aim - from).with_y(0.0).length();
        if across > half_wide {
            self.face = self.heading;
            let stick = self.fly_round_to(aim, 1.0, true, false, size, world, dt);
            return (stick, PickUp::Flying);
        }
        self.fly_to_from(aim, 1.0, false, from);
        if across < half_wide {
            self.hold_heading(self.heading);
        }
        (self.stick, PickUp::Flying)
    }

    /// A careless delivery (0x822AFA18 with the goal's +0x3C set): it
    /// flies at a point [`CARELESS_SHARE`] of the way left across ahead
    /// of it, at most [`CARELESS_AHEAD`] m, at the point's height, or
    /// within [`CARELESS_NEAR`] m hovers over the point; and it reckons
    /// where its load would land, carried on at its velocity across for
    /// its fall time, `sqrt(2 x its height over the point / 9)`. It lets
    /// go (`true`) when it is near still (speed across under 1 m/s) with
    /// its load within 5 m across of the point, or when it heads at the
    /// point, its load under 20 m over it, the helicopter within 30 m
    /// across and the landing within 15 m and already past the point
    /// along its way.
    fn deliver_careless(
        &mut self,
        target: Vec3,
        load: Slung,
        size: (f32, f32),
        world: &mut dyn PilotWorld,
        dt: f32,
    ) -> (PilotStick, bool) {
        let to = (target - self.at).with_y(0.0);
        let left = to.length();
        let stick = if left <= CARELESS_NEAR {
            self.fly_to(target, 1.0, false);
            // As coming in to a careful drop: the yaw left from turning
            // would spin it (invented, see [`deliver`](Self::deliver)).
            self.hold_heading(self.heading);
            self.stick
        } else {
            let ahead = (left * CARELESS_SHARE).min(CARELESS_AHEAD);
            let aim = self.at + to / left * ahead;
            self.fly_round_to(aim.with_y(target.y), 1.0, true, false, size, world, dt)
        };
        let v = load.velocity.with_y(0.0);
        let height = load.at.y - target.y;
        let lands = careless_landing(load, target);
        let still =
            v.length_squared() < 1.0 && (load.at - target).with_y(0.0).length_squared() < 25.0;
        let passing = to.dot(v) > 0.0
            && (target - lands).with_y(0.0).dot(v) < 0.0
            && height < 20.0
            && to.length() < CARELESS_REACH.0
            && (target - lands).with_y(0.0).length() < CARELESS_REACH.1;
        (stick, still || passing)
    }

    /// Lands near `target` (the task `HeliLand`, 0x822AF3D8): asks for a
    /// spot ([`crate::heli_land::LandingSearch`], `search`, one think of
    /// it each call; a new one when the target moves over 20 m) and
    /// while it looks flies round things to the target, hovering its
    /// `MinAltitude` up once within 400 m. Found, it flies to the spot
    /// (straight once within the spot's clear radius) and over its
    /// middle (within half a cell) comes down ([`land`](Self::land));
    /// down, it is done. Failing, it hovers where it is. Which facing and
    /// floor flags the 360 hands its fly and hover calls here is not
    /// traced (taken as below).
    #[allow(clippy::too_many_arguments)]
    pub fn land_near(
        &mut self,
        target: Vec3,
        search: &mut Option<crate::heli_land::LandingSearch>,
        box_: (Vec3, Vec3),
        size: (f32, f32),
        world: &mut dyn PilotWorld,
        dt: f32,
    ) -> (PilotStick, Landing) {
        use crate::heli_land::{LandingSearch, Search};
        let moved = search
            .as_ref()
            .is_some_and(|s| (s.target - target).with_y(0.0).length() > 20.0);
        if moved || search.is_none() {
            *search = Some(LandingSearch::new(
                target,
                box_,
                self.tuning.min_altitude,
                self.tuning.landing_slope,
                self.tuning.landing_outer(|_| None),
            ));
        }
        let Some(s) = search.as_mut() else {
            return (self.stick, Landing::Flying);
        };
        match s.step(world) {
            Search::Failed => (self.hover(self.clearance, true), Landing::Failed),
            Search::Looking => {
                if (target - self.at).with_y(0.0).length() < 400.0 {
                    (self.hover(self.tuning.min_altitude, true), Landing::Flying)
                } else {
                    let stick = self.fly_round_to(target, 1.0, true, true, size, world, dt);
                    (stick, Landing::Flying)
                }
            }
            Search::Found(spot) => {
                let off = (spot - self.at).with_y(0.0).length();
                let step = s.step;
                let clear = s.clear;
                if self.airborne && off < step * 0.5 {
                    return (self.land(), Landing::Flying);
                }
                if !self.airborne {
                    self.stick.ahead = 0.0;
                    self.stick.right = 0.0;
                    self.stick.lift = -1.0;
                    return (self.stick, Landing::Landed);
                }
                let stick = if off < clear {
                    self.fly_to(spot, 1.0, true)
                } else {
                    self.fly_round_to(spot, 1.0, true, false, size, world, dt)
                };
                (stick, Landing::Flying)
            }
        }
    }

    /// Attacks `target` (the task `HeliAttack`, 0x822B1250): its stick let
    /// go first (0x6C5F1491), then by its part:
    ///
    /// - circling (0x822B0F58): round a point `AttackRadius` out from the
    ///   target and `AttackHeight` up, crossing to the far side every
    ///   `FlyoverAttackRate` s, creeping round 0.01 rad a think the way it
    ///   slides; facing the target, firing at where it will be when
    ///   facing it within 0.3 rad and it was seen within the second. With
    ///   the way from the point to the target blocked it picks another
    ///   point at random and hovers. Once on its point, seen within the
    ///   second, its run not firing, facing within 0.2 rad, at its height
    ///   within 3 m, and its way to the target clear, it starts a run.
    /// - a run (0x822B09F0, 0x822B06F0): flat out ahead at its height and
    ///   heading, firing for 20 s, until the target is over 120 degrees
    ///   off its nose and 0.75 of `AttackRadius` behind.
    /// - turning back to it at a fifth of its throttle until it faces it
    ///   within 0.785 rad, then circling again from where it is
    ///   (0x822B1198).
    ///
    /// Not ported: 0x822C2678's check while low (taken as passed), the
    /// boxes swept beside its rays to and from the target (0x822B0C90,
    /// 0x822B06F0: here its circling looks by the ray alone, its run by a
    /// box along the way alone), and how a burst is timed (the gun's own, 0x822B0578).
    /// `rand` is the game's random number in 0..1 (0x8215E260).
    #[allow(clippy::too_many_arguments)]
    pub fn attack(
        &mut self,
        target: &AttackTarget,
        size: (f32, f32),
        world: &mut dyn PilotWorld,
        rand: f32,
        dt: f32,
    ) -> (PilotStick, Gun) {
        use std::f32::consts::{PI, TAU};
        self.stick = PilotStick::default();
        let t = &self.tuning;
        let (radius, height) = (t.attack_radius, t.attack_height);
        let at = target.at + Vec3::Y;
        let lead_time = match target.round_speed {
            Some(speed) => {
                let to = target.at - self.at;
                let dist = to.length();
                let dir = to / (dist + 1e-4);
                let closing = speed - target.velocity.dot(dir);
                if closing > 0.0 {
                    dist / closing
                } else {
                    1000.0
                }
            }
            None => 1.5,
        };
        let lead = at + target.velocity * lead_time;
        let off = |p: Vec3, h: f32| wrap(heading_of(p - self.at) - h).abs();
        let facing = off(at, self.heading);
        let wrap_turn = |a: f32| a.rem_euclid(TAU);
        let gun_at = |facing: f32| {
            if facing >= 0.3 || target.unseen >= 1.0 {
                Gun::Aim(lead)
            } else {
                Gun::Fire(lead)
            }
        };
        match self.attack_part {
            0 => {
                // Circling (0x822B0F58).
                self.cross_in -= dt;
                if self.cross_in < 0.0 {
                    self.orbit = wrap_turn(self.orbit + PI);
                    self.cross_in = t.flyover_rate;
                }
                let centre = if height == 0.0 {
                    Vec3::new(at.x, (at.y * 0.2).floor() * 5.0, at.z)
                } else {
                    Vec3::new(lead.x, at.y, lead.z)
                };
                let point = centre
                    + Vec3::new(-self.orbit.sin(), 0.0, self.orbit.cos()) * radius
                    + Vec3::Y * height;
                let blocked = world.ground(point, at).is_some();
                let mut ready = false;
                if blocked {
                    self.orbit = rand * TAU;
                    self.hover(self.clearance, true);
                } else {
                    if (point - self.at).with_y(0.0).length() < self.fastest.1 {
                        ready = true;
                        let creep = if self.along.x <= 0.0 { -0.01 } else { 0.01 };
                        self.orbit = wrap_turn(self.orbit + creep);
                    }
                    self.fly_round_to(point, 1.0, true, true, size, world, dt);
                }
                self.hold_heading(heading_of(at - self.at));
                let gun = gun_at(facing);
                // A run, when it can (0x822B06F0).
                if ready && target.unseen < 1.0 && self.run_fire <= 0.0 && facing < 0.2 {
                    let level = ((self.at.y - at.y) - height).abs() < 3.0;
                    let way = (lead - self.at).normalize_or_zero();
                    let clear = level
                        && world.sweep(
                            self.at,
                            self.turn,
                            Vec3::new(size.1, size.0, size.1) * 0.5,
                            way,
                            radius * 2.0 + size.1 * 2.0,
                        ) >= 1.0;
                    if clear {
                        self.attack_part = 1;
                        self.run_fire = 20.0;
                    }
                }
                (self.stick, gun)
            }
            1 => {
                // A run (0x822B09F0).
                let here = self.height;
                self.hold_height(here, false);
                self.hold_across(0.0);
                self.hold_ahead(self.fastest.0);
                self.hold_heading(self.heading);
                let mut done = false;
                if facing > 2.094 {
                    let behind = (self.at - at).with_y(0.0).length();
                    if (radius * 0.75).powi(2) <= behind * behind {
                        done = true;
                    }
                }
                let gun = if !done && self.run_fire > 0.0 {
                    Gun::Fire(lead)
                } else {
                    done = true;
                    Gun::Aim(lead)
                };
                if done {
                    self.attack_part = 2;
                }
                (self.stick, gun)
            }
            _ => {
                // Turning back (0x822C2008: a whole turn its way).
                let way = wrap(heading_of(self.at - at) - self.heading);
                let turn = if way > 0.0 {
                    -1.0
                } else if way < 0.0 {
                    1.0
                } else {
                    0.0
                };
                self.stick.yaw = -turn;
                self.stick.ahead = 0.2;
                let ahead = self.turn * Vec3::Z;
                let to = (at - self.at).normalize_or_zero();
                if (0.785f32).cos() < to.x * ahead.x + to.z * ahead.z {
                    self.orbit = wrap_turn(-heading_of(self.at - target.at));
                    self.attack_part = 0;
                }
                (self.stick, Gun::Aim(lead))
            }
        }
    }

    /// Comes down to land (0x822D4848): holds its heading, works to no
    /// speed ahead or across, and comes down at a lift of -(0.1 + ((its
    /// clearance - 0.2) / 10)², the square at most 0.9), at most -0.5;
    /// within 0.2 m of the ground, -1.
    pub fn land(&mut self) -> PilotStick {
        self.hold_heading(self.heading);
        self.hold_across(0.0);
        self.hold_ahead(0.0);
        self.stick.lift = if self.clearance > 0.2 {
            let s = ((self.clearance - 0.2) * 0.1).powi(2).min(0.9);
            -(s + 0.1).min(0.5)
        } else {
            -1.0
        } * self.carry;
        self.stick
    }

    /// Rests, as a goal's `Idle` with nowhere to search
    /// (`TaskHeliIdle_Think` 0x822AF0E0; [`idle`](Self::idle) is the
    /// search round a point): ahead, sideways and yaw
    /// 0, and a lift of -1, so on the ground its rotor spins down; a lift
    /// of [`KEEP_ROTOR_LIFT`](crate::physics::KEEP_ROTOR_LIFT) instead when
    /// its goal or hold entry keeps the rotor turning
    /// (`MaintainRotorSpeed`).
    pub fn rest(&mut self, keep_rotor: bool) -> PilotStick {
        self.stick = PilotStick {
            lift: if keep_rotor {
                crate::physics::KEEP_ROTOR_LIFT
            } else {
                -1.0
            },
            ..PilotStick::default()
        };
        self.stick
    }
    /// Flies to `target` going round what is in its way (0x822D43A8),
    /// at `haste`, facing its way if `facing`; held its `MinAltitude`
    /// over the ground there if `above` (0x822D3B60: a ray from 2 m over
    /// the point to that far under it). `size` is its box's height and
    /// its wider of its width and length (the mind's +0x2A0 box; +0x2C0
    /// is half the wider), `dt` the think's step (at most 1/30 s here).
    ///
    /// From its box's middle it heads for the point by a way it turns
    /// to: straight there unless it was steering in the last 2 s, else by
    /// its last way, turned towards the point by at most a quarter turn
    /// a second in heading and in climb. A box as wide and long as its wider side and as tall as it is
    /// (0x82166880 halves them for Havok) is swept that way, up to 50
    /// m or its distance less half its box's diagonal; anything in the
    /// way marks it blocked for 1 s and tips its way up by (1 - the share
    /// of the sweep made) x one turn (2 pi) a second. It flies to the
    /// point as far along its way as the target is ([`fly_to`](Self::fly_to)).
    /// Blocked, it also turns toward the open side of its way by the fan
    /// of eight rays ([`fan_turn`]). The 360 reads the fan cast the frame
    /// before; here it is cast and read at once.
    #[allow(clippy::too_many_arguments)]
    pub fn fly_round_to(
        &mut self,
        target: Vec3,
        haste: f32,
        facing: bool,
        above: bool,
        size: (f32, f32),
        world: &mut dyn PilotWorld,
        dt: f32,
    ) -> PilotStick {
        let dt = dt.min(1.0 / 30.0);
        let (box_height, wide) = size;
        let tall = (self.at.y - self.height) + box_height;
        let lift = tall * 0.5 - (tall - box_height);
        let origin = Vec3::new(self.at.x, self.at.y + lift, self.at.z);
        let mut target = target;
        if above {
            let floor = self.tuning.min_altitude;
            if let Some(g) = world.ground(target + Vec3::Y * 2.0, target - Vec3::Y * floor) {
                target = g + Vec3::Y * floor;
            }
        }
        target.y += lift;
        let d = target - origin;
        let gap = d.length();
        let flat = d.with_y(0.0).length();
        let want_heading = heading_of(d);
        let want_climb = if flat > 0.0 { (d.y / flat).atan() } else { 0.0 };
        let way = if self.steering > 0.0 {
            let ahead = Vec3::new(self.steer_heading.sin(), 0.0, self.steer_heading.cos());
            let across = Vec3::new(-self.steer_heading.cos(), 0.0, self.steer_heading.sin());
            let way = Quat::from_axis_angle(across, self.steer_climb) * ahead;
            let most = std::f32::consts::FRAC_PI_2 * dt;
            self.steer_heading += wrap(want_heading - self.steer_heading).clamp(-most, most);
            self.steer_climb += wrap(want_climb - self.steer_climb).clamp(-most, most);
            way
        } else {
            self.steer_heading = want_heading;
            self.steer_climb = want_climb;
            d / (gap + 0.01)
        };
        self.steering = 2.0;
        let reach = gap - (tall * tall + wide * wide + wide * wide).sqrt() * 0.5;
        let sweep = reach.min(50.0);
        let made = if sweep > 0.0 {
            let made = world.sweep(
                origin,
                self.turn,
                Vec3::new(wide, tall, wide) * 0.5,
                way,
                sweep,
            );
            if made < 1.0 {
                self.blocked = 1.0;
            }
            self.swept = Some((
                origin,
                self.turn,
                Vec3::new(wide, tall, wide) * 0.5,
                way,
                sweep,
                made,
            ));
            made
        } else {
            1.0
        };
        let point = origin + way * gap;
        if made < 1.0 || self.blocked > 0.0 {
            self.steer_climb += (1.0 - made) * std::f32::consts::TAU * dt;
            let reach = (made * sweep.max(0.0) * 2.0).max(20.0);
            self.steer_heading -= fan_turn(self.at, way, reach, world) * std::f32::consts::PI * dt;
        }
        self.fly_to(point, haste, facing);
        // Its box starting in the ground (the helicopter or its load down
        // on it): a full climb till it is clear (invented; what the 360's
        // cast does with a start in the ground is VMX code Ghidra cannot
        // follow, GAPS). Before, the sweep read the ground at 0 m, called
        // it blocked for good and its steer climb wound round and round,
        // the lift going up and down with it (VzaCon001's drops on #1363,
        // 2026-12-13).
        if world.in_ground(origin, self.turn, Vec3::new(wide, tall, wide) * 0.5) {
            self.stick.lift = self.carry;
        }
        self.stick
    }

    /// The velocity along its own z, x and y it flies `d` at `haste`
    /// with (0x822D3638): the way `d` points on its own axes, at `haste`
    /// x its fastest ahead, slowed so neither the part across nor the
    /// climb passes its fastest those ways.
    fn velocity_along(&self, haste: f32, d: Vec3) -> (f32, f32, f32) {
        let (fwd, right, climb) = self.fastest;
        let dir = d.normalize_or_zero();
        let (x, y, z) = (
            dir.dot(self.turn * Vec3::X),
            dir.dot(self.turn * Vec3::Y),
            dir.dot(self.turn * Vec3::Z),
        );
        let mut s = haste;
        if x != 0.0 {
            s = s.min((right / fwd / x).abs());
        }
        if y != 0.0 {
            s = s.min((climb / fwd / y).abs());
        }
        (fwd * s * z, fwd * s * x, fwd * s * y)
    }
}

#[cfg(test)]
mod tests {
    // 0x822BCDC8: a 5 m winch and a car 4.4 m long, 1.6 m high: its
    // underside reckoned 5 + 0.75 x 4.4 = 8.3 m under the helicopter.
    #[test]
    fn a_slung_load_is_reckoned_by_its_winch_and_largest_side() {
        let below = slung_below(5.0, Vec3::new(1.9, 1.6, 4.4));
        assert!((below - 8.3).abs() < 1e-5, "{below}");
    }

    use super::*;

    // Idle (0x822AF0E0): nothing but a lift of -1, or 5.0 when the rotor
    // is kept turning.
    #[test]
    fn an_idle_pilot_lets_the_rotor_down_unless_kept() {
        let mut p = pilot();
        p.stick = PilotStick {
            lift: 0.3,
            yaw: 0.2,
            ahead: 0.5,
            right: -0.1,
        };
        assert_eq!(
            p.rest(false),
            PilotStick {
                lift: -1.0,
                ..PilotStick::default()
            }
        );
        assert_eq!(p.rest(true).lift, crate::physics::KEEP_ROTOR_LIFT);
        assert_eq!(p.rest(true).ahead, 0.0);
    }

    fn pilot() -> HeliPilot {
        HeliPilot::new(PilotTuning::DEFAULT, &FlightTuning::DEFAULT)
    }

    // 0x822BCDC8: 0.8 less 0.2 x the load's tonnes, one at most; the
    // sticks it sends but its turn are scaled by it while it carries, and
    // it starts slowing further out (0x822D39F0).
    #[test]
    fn a_loaded_pilot_scales_its_sticks_by_its_load() {
        assert!((carry_scale(0.0) - 0.8).abs() < 1e-6);
        assert!((carry_scale(150.0) - 0.77).abs() < 1e-6);
        assert!((carry_scale(1000.0) - 0.6).abs() < 1e-6);
        assert!((carry_scale(5000.0) - 0.6).abs() < 1e-6);
        let stick = |mass: Option<f32>| {
            let mut p = pilot();
            p.load = mass.map(|mass| Slung {
                at: Vec3::new(0.0, 40.0, 0.0),
                below: 5.0,
                under: true,
                velocity: Vec3::ZERO,
                mass,
            });
            p.sense(
                Vec3::new(0.0, 45.0, 0.0),
                Quat::IDENTITY,
                Vec3::ZERO,
                Some(0.0),
                1.0 / 30.0,
            );
            p.fly_to(Vec3::new(0.0, 80.0, 500.0), 1.0, false)
        };
        let (free, loaded) = (stick(None), stick(Some(1000.0)));
        assert_eq!(free.lift, 1.0);
        assert_eq!(free.ahead, 1.0);
        assert!((loaded.lift - 0.6).abs() < 1e-6, "{loaded:?}");
        assert!((loaded.ahead - 0.6).abs() < 1e-6, "{loaded:?}");
    }

    // 0x822AEDB8: move until it has a target and a point, circle the
    // target at `SearchRadius` (30) and `SearchHeight` (20) facing it,
    // within 6 m hover `SearchTime` (5 s) nudged every 0.5 s, then move.
    #[test]
    fn an_idle_helicopter_moves_circles_hovers_and_moves_again() {
        let mut p = pilot();
        let dt = 1.0 / 30.0;
        let mut r = 0.9f32;
        let mut rand = move || {
            r = 1.0 - r;
            r
        };
        let target = Vec3::new(0.0, 0.0, 0.0);
        let watch = Vec3::new(10.0, 0.0, 0.0);
        p.sense(
            Vec3::new(0.0, 40.0, 100.0),
            Quat::IDENTITY,
            Vec3::ZERO,
            Some(0.0),
            dt,
        );
        p.idle(Vec3::new(0.0, 40.0, 50.0), None, None, &mut rand, dt);
        assert_eq!(p.idle_part, IdlePart::Move);
        p.idle(
            Vec3::new(0.0, 40.0, 50.0),
            Some(target),
            Some(watch),
            &mut rand,
            dt,
        );
        assert_eq!((p.idle_part, p.idle_point), (IdlePart::Circle, watch));
        // 100 m out: it heads in to the circle, turned to face the target
        // (at -z from it: a turn of half a circle).
        p.idle(Vec3::ZERO, Some(target), Some(watch), &mut rand, dt);
        assert_eq!(p.idle_part, IdlePart::Circle);
        assert!(p.stick.ahead < 0.0 || p.stick.yaw != 0.0, "{:?}", p.stick);
        // 33 m out: on its circle (within 6 m of 30), it hovers 5 s.
        p.sense(
            Vec3::new(0.0, 20.0, 33.0),
            Quat::IDENTITY,
            Vec3::ZERO,
            Some(0.0),
            dt,
        );
        p.idle(Vec3::ZERO, Some(target), Some(watch), &mut rand, dt);
        assert_eq!(p.idle_part, IdlePart::Hover);
        assert_eq!(p.hover_left, 5.0);
        p.idle(Vec3::ZERO, Some(target), Some(watch), &mut rand, dt);
        assert!((p.stick.lift + 0.4).abs() < 1e-5, "{}", p.stick.lift);
        assert!((p.stick.right - 0.8).abs() < 1e-5, "{}", p.stick.right);
        let mut nudges = 1;
        let mut ticks = 1;
        while p.idle_part == IdlePart::Hover {
            let before = (p.stick.lift, p.stick.right, p.nudge_in);
            p.idle(Vec3::ZERO, Some(target), Some(watch), &mut rand, dt);
            if p.nudge_in > before.2 {
                nudges += 1;
            }
            ticks += 1;
            assert!(ticks < 1000);
        }
        // 5 s at a nudge each 0.5 s, and the hover over at 5 s.
        assert!((150..=152).contains(&ticks), "{ticks}");
        assert!((10..=11).contains(&nudges), "{nudges}");
        assert_eq!(p.idle_part, IdlePart::Move);
    }

    // Its lift is 0.5 x the height to go less 25 x the rise since its
    // last think (0x822D3288); under its `MinAltitude` over the ground
    // it aims for that instead, unless forced.
    #[test]
    fn its_lift_works_on_the_height_to_go_and_the_rise() {
        let mut p = pilot();
        p.sense(
            Vec3::new(0.0, 20.0, 0.0),
            Quat::IDENTITY,
            Vec3::ZERO,
            Some(0.0),
            1.0 / 60.0,
        );
        p.sense(
            Vec3::new(0.0, 20.02, 0.0),
            Quat::IDENTITY,
            Vec3::ZERO,
            Some(0.0),
            1.0 / 60.0,
        );
        p.hold_height(21.0, true);
        let want = (0.98 * 0.5 - 0.02 * 25.0f32).clamp(-1.0, 1.0);
        assert!((p.stick.lift - want).abs() < 1e-4, "{}", p.stick.lift);
        // 3 m up, asked down to 2 m: held up to its 10 m.
        p.sense(
            Vec3::new(0.0, 3.0, 0.0),
            Quat::IDENTITY,
            Vec3::ZERO,
            Some(0.0),
            1.0 / 60.0,
        );
        p.sense(
            Vec3::new(0.0, 3.0, 0.0),
            Quat::IDENTITY,
            Vec3::ZERO,
            Some(0.0),
            1.0 / 60.0,
        );
        p.hold_height(2.0, false);
        assert_eq!(p.stick.lift, 1.0);
        p.hold_height(2.0, true);
        assert_eq!(p.stick.lift, -0.5);
    }

    // Asked to face left of where it heads it turns left (a negative
    // turn right), and its turn since the last think holds it back
    // (0x822D3370).
    #[test]
    fn it_turns_to_the_heading_asked() {
        let mut p = pilot();
        p.sense(Vec3::ZERO, Quat::IDENTITY, Vec3::ZERO, None, 1.0 / 60.0);
        p.hold_heading(0.05);
        assert!((p.stick.yaw + 0.5).abs() < 1e-4, "{}", p.stick.yaw);
        let turned = Quat::from_rotation_y(0.04);
        p.sense(Vec3::ZERO, turned, Vec3::ZERO, None, 1.0 / 60.0);
        p.hold_heading(0.05);
        assert!((p.stick.yaw + (0.1 - 0.4)).abs() < 1e-3, "{}", p.stick.yaw);
    }

    // Flying a way across it, its speed across is held to its fastest
    // that way, the speed ahead with it (0x822D3638).
    #[test]
    fn its_speed_across_is_held_to_its_fastest_that_way() {
        let mut p = pilot();
        p.sense(
            Vec3::ZERO,
            Quat::IDENTITY,
            Vec3::ZERO,
            Some(-50.0),
            1.0 / 60.0,
        );
        let (ahead, across, up) = p.velocity_along(1.0, Vec3::new(1.0, 0.0, 1.0));
        assert!((across - 20.0).abs() < 1e-3, "{across}");
        assert!((ahead - 20.0).abs() < 1e-3, "{ahead}");
        assert!(up.abs() < 1e-4);
        // Straight ahead: its fastest ahead.
        let (ahead, _, _) = p.velocity_along(1.0, Vec3::Z);
        assert!((ahead - 30.0).abs() < 1e-3);
    }

    // Coming down to land it eases its descent as it nears the ground
    // (0x822D4848): 20 m up -0.5, 2 m up -0.13, at 0.2 m all it can.
    #[test]
    fn it_comes_down_slower_near_the_ground() {
        let mut p = pilot();
        let at = |p: &mut HeliPilot, y: f32| {
            p.sense(
                Vec3::new(0.0, y, 0.0),
                Quat::IDENTITY,
                Vec3::ZERO,
                Some(0.0),
                1.0 / 60.0,
            );
            p.land().lift
        };
        assert_eq!(at(&mut p, 20.0), -0.5);
        assert!((at(&mut p, 2.0) + (0.1 + 0.18f32 * 0.18)).abs() < 1e-4);
        assert_eq!(at(&mut p, 0.1), -1.0);
    }

    struct Wall;

    impl PilotWorld for Wall {
        fn ground(&mut self, _: Vec3, _: Vec3) -> Option<Vec3> {
            None
        }
        fn sweep(&mut self, _: Vec3, _: Quat, _: Vec3, _: Vec3, _: f32) -> f32 {
            0.5
        }
    }

    // Something half way along its sweep marks it blocked and tips its
    // way up by half of one turn a second (0x822D43A8).
    #[test]
    fn blocked_it_tips_its_way_up() {
        let mut p = pilot();
        p.sense(
            Vec3::new(0.0, 30.0, 0.0),
            Quat::IDENTITY,
            Vec3::ZERO,
            Some(0.0),
            1.0 / 60.0,
        );
        let dt = 1.0 / 60.0;
        p.fly_round_to(
            Vec3::new(0.0, 30.0, 200.0),
            1.0,
            true,
            false,
            (3.0, 12.0),
            &mut Wall,
            dt,
        );
        assert_eq!(p.blocked, 1.0);
        assert!(
            (p.steer_climb - 0.5 * std::f32::consts::TAU * dt).abs() < 1e-5,
            "{}",
            p.steer_climb
        );
        assert_eq!(p.steering, 2.0);
    }

    /// Its box starts in the ground everywhere.
    struct Buried;

    impl PilotWorld for Buried {
        fn ground(&mut self, _: Vec3, _: Vec3) -> Option<Vec3> {
            None
        }
        fn sweep(&mut self, _: Vec3, _: Quat, _: Vec3, _: Vec3, _: f32) -> f32 {
            1.0
        }
        fn in_ground(&mut self, _: Vec3, _: Quat, _: Vec3) -> bool {
            true
        }
    }

    // Its sweep box starting in the ground (down on it with its load), it
    // climbs at full lift, its sticks scaled by its load (invented, #1363).
    #[test]
    fn a_pilot_whose_box_starts_in_the_ground_climbs_at_full_lift() {
        let mut p = pilot();
        p.load = Some(Slung {
            at: Vec3::new(0.0, 0.5, 0.0),
            below: 1.0,
            under: true,
            velocity: Vec3::ZERO,
            mass: 1000.0,
        });
        p.sense(
            Vec3::new(0.0, 1.5, 0.0),
            Quat::IDENTITY,
            Vec3::ZERO,
            Some(0.0),
            1.0 / 60.0,
        );
        // Its point is level with it, ahead: on its own it would not climb.
        let stick = p.fly_round_to(
            Vec3::new(0.0, 0.0, 200.0),
            1.0,
            true,
            false,
            (3.0, 12.0),
            &mut Buried,
            1.0 / 60.0,
        );
        assert!((stick.lift - 0.6).abs() < 1e-6, "{stick:?}");
        let level = p.fly_round_to(
            Vec3::new(0.0, 0.0, 200.0),
            1.0,
            true,
            false,
            (3.0, 12.0),
            &mut Open,
            1.0 / 60.0,
        );
        assert!(level.lift < 0.6, "{level:?}");
    }

    // It takes off with the climb held until 10 m up and off the ground,
    // then lets go of it (0x822AF2F8).
    #[test]
    fn it_takes_off_to_10_m() {
        let mut p = pilot();
        p.sense(
            Vec3::new(0.0, 4.0, 0.0),
            Quat::IDENTITY,
            Vec3::ZERO,
            Some(0.0),
            1.0 / 60.0,
        );
        p.airborne = true;
        assert_eq!(
            p.take_off(),
            (
                PilotStick {
                    lift: 1.0,
                    ..PilotStick::default()
                },
                false
            )
        );
        p.sense(
            Vec3::new(0.0, 11.0, 0.0),
            Quat::IDENTITY,
            Vec3::ZERO,
            Some(0.0),
            1.0 / 60.0,
        );
        p.airborne = false;
        assert!(!p.take_off().1);
        p.airborne = true;
        let (stick, done) = p.take_off();
        assert!(done && stick.lift == 0.0);
    }

    struct Open;

    impl PilotWorld for Open {
        fn ground(&mut self, _: Vec3, _: Vec3) -> Option<Vec3> {
            None
        }
        fn sweep(&mut self, _: Vec3, _: Quat, _: Vec3, _: Vec3, _: f32) -> f32 {
            1.0
        }
    }

    // Delivering, it lets its load go once over the point and its load's
    // underside within the drop height, then hovers its `MinAltitude`
    // up; with nothing slung it flies on ahead (0x822AFA18, 0x822AF900).
    #[test]
    fn it_lets_its_load_go_over_the_point_and_low() {
        let mut p = pilot();
        let target = Vec3::new(0.0, 0.0, 1.0);
        p.load = Some(Slung {
            at: Vec3::new(0.0, 0.3, 0.0),
            below: 5.0,
            under: true,
            velocity: Vec3::ZERO,
            mass: 150.0,
        });
        p.sense(
            Vec3::new(0.0, 5.3, 0.0),
            Quat::IDENTITY,
            Vec3::ZERO,
            Some(0.0),
            1.0 / 60.0,
        );
        let (_, gone) = p.deliver(target, 0.5, false, 6.0, (3.0, 12.0), &mut Open, 1.0 / 60.0);
        assert!(gone);
        // Too high yet: it comes down onto the point.
        p.sense(
            Vec3::new(0.0, 9.0, 0.0),
            Quat::IDENTITY,
            Vec3::ZERO,
            Some(0.0),
            1.0 / 60.0,
        );
        let (stick, gone) = p.deliver(target, 0.5, false, 6.0, (3.0, 12.0), &mut Open, 1.0 / 60.0);
        assert!(!gone && stick.lift < 0.0, "{stick:?}");
        // Unladen: on ahead, the way it heads.
        p.load = None;
        p.sense(
            Vec3::new(0.0, 30.0, 0.0),
            Quat::IDENTITY,
            Vec3::ZERO,
            Some(0.0),
            1.0 / 60.0,
        );
        let (stick, gone) = p.deliver(target, 0.5, false, 6.0, (3.0, 12.0), &mut Open, 1.0 / 60.0);
        assert!(!gone && stick.ahead > 0.9, "{stick:?}");
    }

    // Coming in to drop (0x822AFF58) with no winch, it lines its load up,
    // not itself: with its load hung 3 m to its side over the point, it
    // holds there instead of sliding across.
    #[test]
    fn a_delivery_brings_its_load_over_the_point() {
        let mut p = pilot();
        let target = Vec3::new(3.0, 0.0, 0.0);
        p.load = Some(Slung {
            at: Vec3::new(3.0, 15.0, 0.0),
            below: 5.0,
            under: true,
            velocity: Vec3::ZERO,
            mass: 150.0,
        });
        p.sense(
            Vec3::new(0.0, 20.0, 0.0),
            Quat::IDENTITY,
            Vec3::ZERO,
            Some(0.0),
            1.0 / 60.0,
        );
        let (stick, gone) = p.deliver(target, 0.5, false, 6.0, (3.0, 12.0), &mut Open, 1.0 / 60.0);
        assert!(!gone);
        assert!(
            stick.right.abs() < 1e-3 && stick.ahead.abs() < 1e-3,
            "{stick:?}"
        );
        assert!(stick.lift < 0.0, "it comes down: {stick:?}");
    }

    // 0x822BCDC8's flag 0x04: under 2 m off the winch across, whatever the
    // height, and under 4 m/s against the helicopter on any axis.
    #[test]
    fn a_load_hangs_steady_within_2_m_and_under_4_m_a_second() {
        let winch = Vec3::new(10.0, 30.0, -5.0);
        let going = Vec3::new(20.0, 1.0, 0.0);
        let steady =
            |off: Vec3, against: Vec3| hangs_steady(winch + off, winch, going + against, going);
        assert!(steady(Vec3::new(0.0, -7.0, 0.0), Vec3::ZERO));
        assert!(steady(Vec3::new(1.99, -7.0, 0.0), Vec3::ZERO));
        assert!(!steady(Vec3::new(2.01, -7.0, 0.0), Vec3::ZERO));
        // Across is both level axes together.
        assert!(!steady(Vec3::new(1.5, -7.0, 1.5), Vec3::ZERO));
        for axis in [Vec3::X, Vec3::NEG_Y, Vec3::Z] {
            assert!(steady(Vec3::ZERO, axis * 3.99), "{axis}");
            assert!(!steady(Vec3::ZERO, axis * 4.01), "{axis}");
        }
    }

    // On a cable it lets go by where its winch is, not its load (invented,
    // the 360's measured point is not proven), and only while the load
    // hangs steady; unsteady, it holds over the point.
    #[test]
    fn it_brings_its_winch_over_and_holds_an_unsteady_load() {
        let target = Vec3::ZERO;
        let go = |winch_x: f32, load_x: f32, under: bool| {
            let mut p = pilot();
            p.winch = Some(Vec3::new(winch_x, 5.0, 0.0));
            p.load = Some(Slung {
                at: Vec3::new(load_x, 0.3, 0.0),
                below: 5.0,
                under,
                velocity: Vec3::ZERO,
                mass: 150.0,
            });
            p.sense(
                Vec3::new(winch_x, 5.3, 0.0),
                Quat::IDENTITY,
                Vec3::ZERO,
                Some(0.0),
                1.0 / 60.0,
            );
            p.deliver(target, 0.5, false, 6.0, (3.0, 12.0), &mut Open, 1.0 / 60.0)
        };
        // Steady over the point.
        assert!(go(0.0, 0.0, true).1);
        assert!(go(1.9, 3.5, true).1);
        assert!(!go(2.1, 0.5, true).1);
        let (stick, gone) = go(0.0, 0.0, false);
        assert!(!gone);
        assert!(
            stick.right.abs() < 1e-3 && stick.ahead.abs() < 1e-3,
            "{stick:?}"
        );
    }

    // Invented: the load beside the point and the winch over it, as one
    // VzaCon001 trial dropped it (load 2.2 m across, winch 0.3 m). The load
    // is 1.9 m off the winch, so it hangs steady and is let go.
    #[test]
    fn a_load_beside_the_point_is_let_go_with_the_winch_over_it() {
        let winch = Vec3::new(0.3, 5.0, 0.0);
        let load = Vec3::new(2.2, 0.3, 0.0);
        let mut p = pilot();
        p.winch = Some(winch);
        p.load = Some(Slung {
            at: load,
            below: 5.0,
            under: hangs_steady(load, winch, Vec3::ZERO, Vec3::ZERO),
            velocity: Vec3::ZERO,
            mass: 150.0,
        });
        p.sense(
            Vec3::new(0.3, 5.3, 0.0),
            Quat::IDENTITY,
            Vec3::ZERO,
            Some(0.0),
            1.0 / 60.0,
        );
        let (_, gone) = p.deliver(
            Vec3::ZERO,
            0.5,
            false,
            6.0,
            (3.0, 12.0),
            &mut Open,
            1.0 / 60.0,
        );
        assert!(gone);
    }

    // Invented: an unsteady load is let go once it has been held in place
    // UNSTEADY_HOLD s in all, time out of place neither counting nor
    // starting it again; nothing slung does.
    #[test]
    fn an_unsteady_load_is_held_only_so_long_in_all() {
        let mut p = pilot();
        let load = Slung {
            at: Vec3::new(0.0, 0.3, 0.0),
            below: 5.0,
            under: false,
            velocity: Vec3::ZERO,
            mass: 150.0,
        };
        let think = |p: &mut HeliPilot, x: f32, load: Option<Slung>| {
            p.load = load;
            p.winch = Some(Vec3::new(x, 5.0, 0.0));
            p.sense(
                Vec3::new(x, 5.3, 0.0),
                Quat::IDENTITY,
                Vec3::ZERO,
                Some(0.0),
                0.5,
            );
            p.deliver(Vec3::ZERO, 0.5, false, 6.0, (3.0, 12.0), &mut Open, 0.5)
                .1
        };
        // How many thinks in place until it lets go.
        let thinks = |p: &mut HeliPilot| (1..100).find(|_| think(p, 0.0, Some(load)));
        let all = (UNSTEADY_HOLD / 0.5) as usize + 1;
        for _ in 0..3 {
            assert!(!think(&mut p, 0.0, Some(load)));
        }
        for _ in 0..20 {
            assert!(!think(&mut p, 3.0, Some(load)));
        }
        assert_eq!(thinks(&mut p), Some(all - 3));
        // Having let go it starts again, as it does with nothing slung.
        assert_eq!(thinks(&mut p), Some(all));
        assert!(!think(&mut p, 0.0, Some(load)));
        think(&mut p, 0.0, None);
        assert_eq!(thinks(&mut p), Some(all));
    }

    // Coming in careful, or within 10 m careless, its fly call sends no
    // turn, so a turn left from flying round must not stay set.
    #[test]
    fn coming_in_it_does_not_keep_an_old_turn() {
        for careless in [false, true] {
            let mut p = pilot();
            p.load = Some(Slung {
                at: Vec3::new(0.0, 5.0, -3.0),
                below: 5.0,
                under: true,
                velocity: Vec3::new(5.0, 0.0, 0.0),
                mass: 150.0,
            });
            let at = Vec3::new(0.0, 10.0, -3.0);
            p.sense(at, Quat::IDENTITY, Vec3::ZERO, Some(0.0), 1.0 / 60.0);
            p.stick.yaw = -0.75;
            let (stick, _) = p.deliver(
                Vec3::ZERO,
                0.5,
                careless,
                6.0,
                (3.0, 12.0),
                &mut Open,
                1.0 / 60.0,
            );
            assert_eq!(stick.yaw, 0.0, "careless {careless}: {stick:?}");
        }
    }

    // A careless delivery (0x822AFA18, the order's flag) lets go on the
    // move: once the reckoned landing, carried on at its velocity for the
    // fall, is past the point within 15 m, under 20 m up and within 30 m;
    // or near still within 5 m.
    #[test]
    fn a_careless_delivery_lets_go_on_the_move() {
        let target = Vec3::ZERO;
        let at = |p: &mut HeliPilot, x: f32, y: f32, v: Vec3, below: f32| {
            p.load = Some(Slung {
                at: Vec3::new(x, y - below, 0.0),
                below,
                under: true,
                velocity: v,
                mass: 150.0,
            });
            p.sense(
                Vec3::new(x, y, 0.0),
                Quat::IDENTITY,
                v,
                Some(0.0),
                1.0 / 60.0,
            );
            p.deliver(target, 0.5, true, 6.0, (3.0, 12.0), &mut Open, 1.0 / 60.0)
        };
        let mut p = pilot();
        let v = Vec3::new(10.0, 0.0, 0.0);
        // 25 m short at 10 m/s, its load 14 m up: the fall (1.76 s) carries
        // it 17.6 m, landing 7.4 m short: not yet.
        assert!(!at(&mut p, -25.0, 19.0, v, 5.0).1);
        // 15 m short: it lands 2.6 m past: let go.
        assert!(at(&mut p, -15.0, 19.0, v, 5.0).1);
        // Too high (25 m): held.
        assert!(!at(&mut p, -15.0, 30.0, v, 5.0).1);
        // Going away from it: held.
        assert!(!at(&mut p, 15.0, 19.0, v, 5.0).1);
        // Near still within 5 m: let go.
        assert!(at(&mut p, 3.0, 19.0, Vec3::new(0.5, 0.0, 0.0), 5.0).1);
        // Far off, it makes for a point 50 m on (0.75 of 200 is more),
        // at full tilt ahead.
        let (stick, gone) = at(&mut p, -200.0, 40.0, Vec3::ZERO, 5.0);
        assert!(!gone && stick.ahead > 0.0, "{stick:?}");
    }

    // Attacking, it circles a point `AttackRadius` out and `AttackHeight`
    // up; on it, facing the target, level and with its way clear it
    // starts a run, firing for 20 s (0x822B0F58, 0x822B06F0).
    #[test]
    fn attacking_it_circles_then_makes_a_run() {
        let mut p = pilot();
        let target = AttackTarget {
            at: Vec3::ZERO,
            velocity: Vec3::ZERO,
            unseen: 0.0,
            round_speed: None,
        };
        let facing_in = Quat::from_rotation_y(std::f32::consts::PI);
        p.sense(
            Vec3::new(0.0, 21.0, 80.0),
            facing_in,
            Vec3::ZERO,
            Some(0.0),
            1.0 / 60.0,
        );
        p.cross_in = 5.0;
        let (_, gun) = p.attack(&target, (3.0, 12.0), &mut Open, 0.5, 1.0 / 60.0);
        assert_eq!(gun, Gun::Fire(Vec3::Y));
        assert_eq!(p.attack_part, 1);
        assert_eq!(p.run_fire, 20.0);
        assert!(
            (p.orbit - (std::f32::consts::TAU - 0.01)).abs() < 1e-4,
            "{}",
            p.orbit
        );
        // Far off its point it only circles.
        let mut q = pilot();
        q.sense(
            Vec3::new(0.0, 21.0, 300.0),
            facing_in,
            Vec3::ZERO,
            Some(0.0),
            1.0 / 60.0,
        );
        q.cross_in = 5.0;
        q.attack(&target, (3.0, 12.0), &mut Open, 0.5, 1.0 / 60.0);
        assert_eq!(q.attack_part, 0);
    }

    // The fan: rays toward +x stopped at once, -x open: it is to turn
    // toward -x, its heading down.
    #[test]
    fn the_fan_turns_it_to_the_open_side() {
        struct Side;
        impl PilotWorld for Side {
            fn ground(&mut self, from: Vec3, to: Vec3) -> Option<Vec3> {
                (to.x > from.x + 1.0).then_some(from)
            }
            fn sweep(&mut self, _: Vec3, _: Quat, _: Vec3, _: Vec3, _: f32) -> f32 {
                1.0
            }
        }
        let t = fan_turn(Vec3::ZERO, Vec3::Z, 20.0, &mut Side);
        assert!((t - 2.0).abs() < 1e-5, "{t}");
    }
}
