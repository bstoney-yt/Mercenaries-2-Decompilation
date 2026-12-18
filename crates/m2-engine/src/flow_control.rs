//! Junction flow control: how the 360's road traffic waits at junctions,
//! under traffic lights, in single file at a crossing, or by turn arms at a
//! T-junction.
//!
//! # Provenance
//!
//! From the 360 code:
//! - **What controls a junction.** Every entity with a `PopulationFlow`
//!   component whose first field (`FlowControlTypeEnum`: None, StopSign,
//!   TrafficLight, Yield, YieldT, from the layers' enum table) is not None
//!   gets a flow control record of that kind (0x823FFF88; 0x82400028 drops
//!   it). From samples (vz.wad's template database): the road cross pieces
//!   (46 templates, `_commercial_road10cross`...) are Yield, the T pieces
//!   (41, `_commercial_road10t`...) YieldT, the traffic-light props (4)
//!   TrafficLight and the stop-sign props (3) StopSign; the layers' own
//!   12 records are all None.
//! - **Finding its junction** (0x82234778, 0x82234D00, 0x82234FF0): of the
//!   junctions within 40 m of the control (squared distance under 1,600),
//!   the first 16 are taken and the nearest of them is its junction. On a
//!   failure to find or enter one it backs off for a count of frames that
//!   goes 10, 11, ... 30 and round to 10 again, one more each failure
//!   ([`BACK_OFF`]).
//! - **Entering** (0x82235B88), by kind ([`Kind`]):
//!   - StopSign claims its road. Its road is never set (0x823FFF88 makes
//!     the record zeroed), so it never enters and controls nothing.
//!   - TrafficLight (0x82235958): its entry arm is the junction's arm most
//!     ahead of the light (0x822354B0: the arm's place less the light's,
//!     made unit, dotted with the light's forward; best above -2); it drops
//!     the other controls' claims on the junction's arms (0x82235750),
//!     claims its arm's road, and makes the junction's light timer, or adds
//!     a user to it.
//!   - Yield and YieldT (0x82235AB0) claim every arm road of the junction.
//!     YieldT first finds its three arms (0x822352A8) and becomes Yield
//!     without them.
//! - **Each frame** (0x82234778): a control whose claimed road is no
//!   longer one traffic drives leaves (0x822345B0) and looks again. A
//!   light reads its signal ([`signal`]). A Yield keeps the car it let go
//!   while that car is [`still_queued`], else lets the next in line go. A
//!   YieldT does the same for the cars let go from its two through arms.
//! - **The light timer** (`RtFlowCycleTimer`, 0x8240ADF8): one per
//!   junction, made by its first light, freed when its last light leaves;
//!   30 s round, phases ending at 10, 15, 25 and 30 s ([`CycleTimer`]).
//! - **A driver** (0x822B81A0) is held by the first control claiming the
//!   road it is on whose junction is the one ahead; its speed is then
//!   limited near the road's end by [`light_speed`] or [`yield_speed`]
//!   (0x822B9210), the queue's turn taken by [`Yield::admit`] (0x82234B38).
//! - **Turning** (0x822FF590, 0x822FF408, 0x8223D340): at a road's end a
//!   car turns when the controls on its road allow it and a 0.2 chance
//!   says so ([`TURN_CHANCE`]); that and its lane's side choose the order
//!   of turns it tries ([`turn_order`]); each turn is an arm whose heading
//!   differs from the entry arm's by the turn's [`turn_code`]. With none,
//!   it turns round on the same road.
//!
//! Inferred:
//! - Which signal is green, amber and red: 0 lets cars go, 1 stops them
//!   at the line, 2 stops them where they are ([`Signal`]).
//! - The driver reads its control's signal live; the 360 copies the
//!   control's record when the driver takes a road (0x822B81A0), and what
//!   refreshes the copy isn't traced.
//! - Which of the T's through arms is "slot 0": the one from which the
//!   stem is a turn of code 2.
//!
//! Not ported: the junction's arm masks (which arms may run together,
//! +0x64) and level marks that 0x8223D180 also asks of a turn; the
//! junction-awake test of 0x822354B0.

use std::collections::{HashMap, HashSet};

use m2_assets::Layer;
use m2_math::glam::{Quat, Vec3};

/// A control finds its junction within this, metres (0x82234D00's 1,600
/// squared).
pub const REACH: f32 = 40.0;
/// Of the junctions in reach, the first this many are weighed
/// (0x82234D00).
pub const MOST_WEIGHED: usize = 16;
/// The frames a control backs off after a failure: the first, and the
/// last before it goes round again (0x82234778, `_DAT_82de8aec`).
pub const BACK_OFF: (u32, u32) = (10, 30);
/// A car let go stays let go within this of the control, metres
/// (0x82234688's 900 squared)...
pub const QUEUE_REACH: f32 = 30.0;
/// ...while within this, or still coming toward it (0x82234688's 100).
pub const QUEUE_HOLD: f32 = 10.0;
/// A light's round and its phases' ends, seconds (0x82235958).
pub const CYCLE: f32 = 30.0;
pub const PHASE_ENDS: [f32; 4] = [10.0, 15.0, 25.0, 30.0];
/// The chance a car turns at a junction when it may (0x822FF590,
/// 0x820B8054).
pub const TURN_CHANCE: f32 = 0.2;
/// A Yield's line behind the car it let go (0x82234B38's eight slots).
pub const LINE: usize = 8;

/// What a `PopulationFlow` record makes of a junction
/// (`FlowControlTypeEnum`, 1 to 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    StopSign,
    TrafficLight,
    Yield,
    YieldT,
}

impl Kind {
    /// From the record's first field; None (0) and others make nothing.
    pub fn of(value: u32) -> Option<Self> {
        match value {
            1 => Some(Self::StopSign),
            2 => Some(Self::TrafficLight),
            3 => Some(Self::Yield),
            4 => Some(Self::YieldT),
            _ => None,
        }
    }
}

/// Each template's flow control, by id, from its `PopulationFlow`.
pub fn read(db: &Layer<'_>) -> HashMap<u32, Kind> {
    let Some(c) = db.component("PopulationFlow") else {
        return HashMap::new();
    };
    c.records()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(id, rec)| {
            let b = rec.get(0..4)?;
            Some((id, Kind::of(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))?))
        })
        .collect()
}

/// A layer's flow controls: each entity with its own `PopulationFlow`
/// (which wins over its template's), else its template's.
pub fn placed(layer: &Layer<'_>, templates: &HashMap<u32, Kind>) -> Vec<Spot> {
    let own: HashMap<u32, Option<Kind>> = layer
        .component("PopulationFlow")
        .and_then(|c| c.records())
        .unwrap_or_default()
        .into_iter()
        .map(|(e, rec)| {
            let v = rec
                .get(0..4)
                .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            (e, Kind::of(v))
        })
        .collect();
    let mut out: Vec<Spot> = layer
        .placements()
        .into_iter()
        .filter_map(|(entity, p)| {
            let kind = match own.get(&entity) {
                Some(k) => (*k)?,
                None => *templates.get(&p.parent)?,
            };
            let q = Quat::from_array(p.rotation);
            let q = if q.is_finite() && q.length() > 0.5 {
                q.normalize()
            } else {
                Quat::IDENTITY
            };
            Some(Spot {
                entity,
                at: Vec3::from(p.position),
                forward: q * Vec3::Z,
                kind,
            })
        })
        .collect();
    out.sort_by_key(|s| s.entity);
    out
}

/// A placed flow control: its entity, place, forward and kind.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub entity: u32,
    pub at: Vec3,
    pub forward: Vec3,
    pub kind: Kind,
}

/// A junction as the controls see it: its place, and each arm's road and
/// place (the road's end there).
#[derive(Clone, Debug, PartialEq)]
pub struct Arms {
    pub entity: u32,
    pub at: Vec3,
    pub arms: Vec<(u32, Vec3)>,
}

impl Arms {
    /// An arm's heading from the junction out along it, radians about up.
    pub fn heading(&self, arm: usize) -> f32 {
        let d = self.arms[arm].1 - self.at;
        d.x.atan2(d.z)
    }
}

/// A light's signal for one arm (0x82235128: 0, 1 or 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    /// 0: cars go (Inferred green).
    Go,
    /// 1: cars stop at the line (Inferred red).
    Stop,
    /// 2: cars stop where they are (Inferred amber).
    Halt,
}

/// The light timer (`RtFlowCycleTimer`): time, phase and users.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CycleTimer {
    pub time: f32,
    pub phase: usize,
    pub users: u32,
}

impl CycleTimer {
    pub fn new() -> Self {
        Self {
            time: 0.0,
            phase: 0,
            users: 1,
        }
    }

    /// One frame (0x8240ADF8): the time goes on; past the round it comes
    /// round to phase 0; past a phase's end it steps on.
    pub fn advance(&mut self, dt: f32) {
        self.time += dt;
        if self.time > CYCLE {
            while self.time > CYCLE {
                self.time -= CYCLE;
            }
            self.phase = 0;
        }
        while self.phase + 1 < PHASE_ENDS.len() && self.time > PHASE_ENDS[self.phase] {
            self.phase += 1;
        }
    }
}

impl Default for CycleTimer {
    fn default() -> Self {
        Self::new()
    }
}

/// The signal of a light whose entry arm is `arm` at `phase`
/// (0x82235128): odd arms go in phase 0, halt in 1 and stop in 2 and 3;
/// even arms go in 2, halt in 3 and stop in 0 and 1.
pub fn signal(phase: usize, arm: usize) -> Signal {
    let p = if arm % 2 == 1 { phase } else { (phase + 2) % 4 };
    match p {
        0 => Signal::Go,
        1 => Signal::Halt,
        _ => Signal::Stop,
    }
}

/// Stop codes the 360's speed takes for a light and for a queue
/// (0x820F95A4, 0x820F959C): any speed under the driver's hold stops it.
pub const LIGHT_STOP: f32 = -103.0;
pub const YIELD_STOP: f32 = -104.0;

/// The speed under a light (0x822B9210, kind 2): `near(m)` is whether
/// the car is within `m` metres of its road's end.
pub fn light_speed(asked: f32, signal: Signal, near: impl Fn(f32) -> bool) -> f32 {
    let stop = signal == Signal::Stop;
    if (near(6.0) && stop) || signal == Signal::Halt {
        LIGHT_STOP
    } else if near(15.0) && stop {
        asked.min(2.0)
    } else if near(18.0) && stop {
        asked.min(asked * 0.25)
    } else if near(20.0) && stop {
        asked.min(asked * 0.5)
    } else {
        asked
    }
}

/// The speed at a Yield or YieldT (0x822B9210, kinds 3 and 4): `admit`
/// asks the queue for its turn (and joins its line), as the 360 does only
/// within 15 m.
pub fn yield_speed(asked: f32, mut admit: impl FnMut() -> bool, near: impl Fn(f32) -> bool) -> f32 {
    if near(6.0) && !admit() {
        return YIELD_STOP;
    }
    if near(15.0) {
        if admit() {
            asked
        } else {
            asked.min(asked * 0.25)
        }
    } else if near(18.0) {
        asked.min(asked * 0.5)
    } else {
        asked
    }
}

/// Whether a car let go is still the queue's (0x82234688): within 30 m of
/// the control and either within 10 m or still coming toward it.
pub fn still_queued(control: Vec3, car: Vec3, car_forward: Vec3) -> bool {
    let d = car - control;
    let d2 = d.length_squared();
    if car_forward.dot(d) <= 0.0 || d2 <= QUEUE_HOLD * QUEUE_HOLD {
        d2 <= QUEUE_REACH * QUEUE_REACH
    } else {
        false
    }
}

/// A turn's code from the entry arm's heading to the exit's (0x8223D340):
/// 4 back the way it came (within 45 degrees), 1 straight on (135 or
/// more), else 2 or 3 by the side.
pub fn turn_code(entry: f32, exit: f32) -> u8 {
    use std::f32::consts::{FRAC_PI_4, PI, TAU};
    let mut d = exit - entry;
    while d > PI {
        d -= TAU;
    }
    while d < -PI {
        d += TAU;
    }
    if d.abs() < FRAC_PI_4 {
        4
    } else if d.abs() >= 3.0 * FRAC_PI_4 {
        1
    } else if d < 0.0 {
        2
    } else {
        3
    }
}

/// The turns a car tries, in order (0x822FF590's two lists on its
/// stack): [2, 1, 3] when whether it turns matches its lane's side being
/// the road's way, else [3, 1, 2].
pub fn turn_order(turn: bool, lane_with_way: bool) -> [u8; 3] {
    if lane_with_way == turn {
        [2, 1, 3]
    } else {
        [3, 1, 2]
    }
}

/// A Yield's queue, or a YieldT's arms (0x82234B38, 0x82234778).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Yield {
    /// Yield: the car let go (+0x20) and the line (+0x24..). YieldT: the
    /// cars let go from slot 0 (+0x24) and 2 (+0x28), and the next from
    /// each (+0x2C, +0x30), in `line[0..4]`.
    pub first: Option<u32>,
    pub line: [Option<u32>; LINE],
    /// YieldT: the roads of its slots 0, 1 (the stem) and 2.
    pub arms: Option<[u32; 3]>,
}

impl Yield {
    /// Whether `car`, from road `from` to road `to`, may go now; one that
    /// may not joins the line (0x82234B38).
    pub fn admit(&mut self, car: u32, from: u32, to: Option<u32>) -> bool {
        let Some(arms) = self.arms else {
            match self.first {
                Some(c) if c == car => return true,
                Some(_) => {
                    for slot in &mut self.line {
                        match slot {
                            None => {
                                *slot = Some(car);
                                return false;
                            }
                            Some(c) if *c == car => return false,
                            _ => {}
                        }
                    }
                    return false;
                }
                None => {
                    self.first = Some(car);
                    return true;
                }
            }
        };
        let Some(to) = to.filter(|&t| t != from) else {
            return true;
        };
        let slot = |r: u32| arms.iter().position(|&a| a == r);
        let (Some(a), Some(b)) = (slot(from), slot(to)) else {
            return true;
        };
        // line[0] = +0x24, line[1] = +0x28, line[2] = +0x2C, line[3] = +0x30.
        let take = |l: &mut [Option<u32>; LINE], i: usize, j: usize| -> bool {
            match l[i] {
                None => {
                    l[i] = Some(car);
                    true
                }
                Some(c) if c == car => true,
                Some(_) => match l[j] {
                    None => {
                        l[j] = Some(car);
                        true
                    }
                    Some(c) => c == car,
                },
            }
        };
        match a {
            0 => take(&mut self.line, 0, 2),
            2 => take(&mut self.line, 1, 3),
            _ => {
                if self.line[1] == Some(car) || self.line[0] == Some(car) {
                    return true;
                }
                if b != 0 {
                    if self.line[0].is_none() && self.line[1].is_none() {
                        self.line[0] = Some(car);
                        self.line[1] = Some(car);
                        true
                    } else {
                        false
                    }
                } else if self.line[0].is_some() {
                    false
                } else {
                    self.line[0] = Some(car);
                    true
                }
            }
        }
    }

    /// One frame (0x82234778): lets go of the cars no longer
    /// [`still_queued`] and moves the line up. `queued` says whether a car
    /// still is.
    pub fn update(&mut self, mut queued: impl FnMut(u32) -> bool) {
        if self.arms.is_none() {
            if let Some(c) = self.first {
                if !queued(c) {
                    self.first = None;
                }
                if self.first.is_none() && self.line[0].is_some() {
                    self.first = self.line[0];
                    self.line.rotate_left(1);
                    self.line[LINE - 1] = None;
                }
            }
            return;
        }
        for (held, next) in [(0, 2), (1, 3)] {
            if let Some(c) = self.line[held]
                && !queued(c)
            {
                self.line[held] = None;
            }
            if self.line[held].is_none() && self.line[next].is_some() {
                self.line[held] = self.line[next].take();
            }
        }
    }
}

/// Where a control is in finding its junction (0x82234778's state).
#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    /// -1: counting frames down.
    Backing(u32),
    /// 0: looking for a junction.
    Looking,
    /// 1: entered.
    In,
}

/// One flow control's record (`RtFlowControl`).
#[derive(Clone, Debug, PartialEq)]
pub struct Control {
    pub spot: Spot,
    /// Its kind now (a YieldT without its arms becomes a Yield).
    pub kind: Kind,
    state: State,
    /// Its junction (index into the arms given), and for a light its
    /// entry arm, that arm's road, and whether the junction is that
    /// road's end (+0xC: -1) rather than its start.
    pub junction: Option<usize>,
    pub entry: Option<usize>,
    pub road: Option<u32>,
    pub at_road_end: bool,
    /// A light's signal (+0x1C; none until read).
    pub signal: Option<Signal>,
    pub queue: Yield,
}

/// Every flow control, the junctions' light timers and the roads'
/// claims (tables 0x8365778C, 0x836577C0, 0x836576F8).
#[derive(Clone, Debug, Default)]
pub struct FlowControls {
    pub controls: Vec<Control>,
    /// By junction index.
    pub timers: HashMap<usize, CycleTimer>,
    /// By road entity: the controls claiming it, in order.
    claims: HashMap<u32, Vec<usize>>,
    /// The next back-off (`_DAT_82de8aec`).
    back_off: u32,
    /// Roads destroyed: no longer driven (0x82263058).
    pub closed: HashSet<u32>,
}

impl FlowControls {
    pub fn new(spots: &[Spot]) -> Self {
        Self {
            controls: spots
                .iter()
                .map(|&spot| Control {
                    spot,
                    kind: spot.kind,
                    state: State::Looking,
                    junction: None,
                    entry: None,
                    road: None,
                    at_road_end: false,
                    signal: None,
                    queue: Yield::default(),
                })
                .collect(),
            back_off: BACK_OFF.0,
            ..Self::default()
        }
    }

    /// One frame: the light timers on, then every control
    /// (0x8240ADF8). `junctions` are the junctions with their arms;
    /// `road_ends` each road's start and end junction entity; `car` a
    /// car's place and forward by entity.
    pub fn update(
        &mut self,
        dt: f32,
        junctions: &[Arms],
        road_ends: &HashMap<u32, [u32; 2]>,
        car: impl Fn(u32) -> Option<(Vec3, Vec3)>,
    ) {
        for t in self.timers.values_mut() {
            t.advance(dt);
        }
        for i in 0..self.controls.len() {
            match self.controls[i].state {
                State::Backing(n) => {
                    self.controls[i].state = if n > 1 {
                        State::Backing(n - 1)
                    } else {
                        State::Looking
                    };
                }
                State::Looking => {
                    if self.find(i, junctions) && self.enter(i, junctions, road_ends) {
                        self.controls[i].state = State::In;
                    } else {
                        self.controls[i].state = State::Backing(self.back_off);
                        self.back_off = if self.back_off >= BACK_OFF.1 {
                            BACK_OFF.0
                        } else {
                            self.back_off + 1
                        };
                    }
                }
                State::In => {
                    let c = &self.controls[i];
                    if c.road.is_some_and(|r| self.closed.contains(&r)) {
                        self.leave(i);
                        self.controls[i].state = State::Looking;
                        continue;
                    }
                    match c.kind {
                        Kind::TrafficLight => {
                            let phase = c
                                .junction
                                .and_then(|j| self.timers.get(&j))
                                .map(|t| t.phase);
                            let s = phase.zip(c.entry).map(|(p, a)| signal(p, a));
                            self.controls[i].signal = s;
                        }
                        Kind::Yield | Kind::YieldT => {
                            let at = c.spot.at;
                            self.controls[i]
                                .queue
                                .update(|e| car(e).is_some_and(|(p, f)| still_queued(at, p, f)));
                        }
                        Kind::StopSign => {}
                    }
                }
            }
        }
    }

    /// The nearest of the first [`MOST_WEIGHED`] junctions within
    /// [`REACH`] (0x82234D00).
    fn find(&mut self, i: usize, junctions: &[Arms]) -> bool {
        let at = self.controls[i].spot.at;
        let near = junctions
            .iter()
            .enumerate()
            .filter(|(_, j)| j.at.distance_squared(at) < REACH * REACH)
            .take(MOST_WEIGHED)
            .min_by(|a, b| {
                a.1.at
                    .distance_squared(at)
                    .total_cmp(&b.1.at.distance_squared(at))
            })
            .map(|(k, _)| k);
        self.controls[i].junction = near;
        near.is_some()
    }

    fn claim(&mut self, road: u32, i: usize) {
        let v = self.claims.entry(road).or_default();
        if !v.contains(&i) {
            v.push(i);
        }
    }

    fn unclaim(&mut self, road: u32, i: usize) {
        if let Some(v) = self.claims.get_mut(&road) {
            v.retain(|&c| c != i);
        }
    }

    /// 0x82235B88 by kind.
    fn enter(&mut self, i: usize, junctions: &[Arms], road_ends: &HashMap<u32, [u32; 2]>) -> bool {
        let Some(j) = self.controls[i].junction else {
            return false;
        };
        let arms = &junctions[j];
        self.controls[i].signal = None;
        match self.controls[i].kind {
            // Its road is never set: it never enters.
            Kind::StopSign => self.controls[i].road.is_some(),
            Kind::TrafficLight => {
                let c = &self.controls[i];
                let best = arms
                    .arms
                    .iter()
                    .enumerate()
                    .map(|(k, (_, p))| {
                        (k, (*p - c.spot.at).normalize_or_zero().dot(c.spot.forward))
                    })
                    .filter(|&(_, d)| d > -2.0)
                    .max_by(|a, b| a.1.total_cmp(&b.1));
                let Some((arm, _)) = best else {
                    return false;
                };
                let road = arms.arms[arm].0;
                let ends = road_ends.get(&road).copied().unwrap_or_default();
                // The other controls' claims on its junction's arms go
                // (0x82235750).
                for &(r, _) in &arms.arms {
                    let others: Vec<usize> = self
                        .claims
                        .get(&r)
                        .map(|v| {
                            v.iter()
                                .copied()
                                .filter(|&o| {
                                    o != i
                                        && self.controls[o].junction == Some(j)
                                        && self.controls[o].kind != Kind::TrafficLight
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    for o in others {
                        self.unclaim(r, o);
                    }
                }
                let c = &mut self.controls[i];
                c.entry = Some(arm);
                c.road = Some(road);
                c.at_road_end = ends[0] != arms.entity && ends[1] == arms.entity;
                self.claim(road, i);
                self.timers
                    .entry(j)
                    .and_modify(|t| t.users += 1)
                    .or_default();
                true
            }
            Kind::Yield | Kind::YieldT => {
                if self.controls[i].kind == Kind::YieldT {
                    match t_arms(arms) {
                        Some(a) => self.controls[i].queue.arms = Some(a),
                        None => self.controls[i].kind = Kind::Yield,
                    }
                }
                for &(r, _) in &arms.arms {
                    self.claim(r, i);
                }
                true
            }
        }
    }

    /// 0x822345B0: drops its claims and, for a light, a user of the
    /// timer (freed at none).
    fn leave(&mut self, i: usize) {
        let roads: Vec<u32> = self
            .claims
            .iter()
            .filter(|(_, v)| v.contains(&i))
            .map(|(&r, _)| r)
            .collect();
        for r in roads {
            self.unclaim(r, i);
        }
        let c = &mut self.controls[i];
        if c.kind == Kind::TrafficLight
            && let Some(j) = c.junction
            && let Some(t) = self.timers.get_mut(&j)
        {
            t.users = t.users.saturating_sub(1);
            if t.users == 0 {
                self.timers.remove(&j);
            }
        }
        c.junction = None;
        c.road = None;
        c.entry = None;
        c.signal = None;
        c.queue = Yield::default();
        c.kind = c.spot.kind;
    }

    /// The control holding a car on `road` bound for junction `junction`
    /// (0x822B81A0): the first claiming the road whose junction it is.
    pub fn holding(&self, road: u32, junction: usize) -> Option<usize> {
        self.claims
            .get(&road)?
            .iter()
            .copied()
            .find(|&c| self.controls[c].junction == Some(junction))
    }

    /// A held car's speed (0x822B9210): `near(m)` says whether it is
    /// within `m` metres of its road's end.
    pub fn speed(
        &mut self,
        control: usize,
        car: u32,
        from: u32,
        to: Option<u32>,
        asked: f32,
        near: impl Fn(f32) -> bool,
    ) -> f32 {
        let c = &mut self.controls[control];
        match c.kind {
            Kind::TrafficLight => match c.signal {
                Some(s) => light_speed(asked, s, near),
                None => asked,
            },
            Kind::Yield | Kind::YieldT => {
                let q = &mut c.queue;
                yield_speed(asked, || q.admit(car, from, to), near)
            }
            Kind::StopSign => asked,
        }
    }

    /// Whether a car at the end of `road` may turn (0x822FF408): not while
    /// a control claiming its road, at the end it has come to, shows other
    /// than go (`at_end`: it has come to the road's end, not its start).
    pub fn may_turn(&self, road: u32, at_end: bool) -> bool {
        self.claims.get(&road).is_none_or(|v| {
            v.iter().all(|&i| {
                let c = &self.controls[i];
                c.at_road_end != at_end || c.signal == Some(Signal::Go)
            })
        })
    }

    /// Whether control `control` holds `car` (from road `from`, bound for
    /// `to`) at the line now, read without changing its queue: a light
    /// showing other than go, or a yield whose turn is not the car's.
    pub fn holds_at_line(&self, control: usize, car: u32, from: u32, to: Option<u32>) -> bool {
        let c = &self.controls[control];
        match c.kind {
            Kind::TrafficLight => c.signal.is_some_and(|s| s != Signal::Go),
            Kind::Yield | Kind::YieldT => !c.queue.clone().admit(car, from, to),
            Kind::StopSign => false,
        }
    }

    /// Every queue emptied: the cars are gone (a load).
    pub fn forget_cars(&mut self) {
        for c in &mut self.controls {
            let arms = c.queue.arms;
            c.queue = Yield {
                arms,
                ..Yield::default()
            };
        }
    }

    /// A road destroyed (0x82263058): no longer driven; the controls at
    /// its two junctions leave and enter again.
    pub fn close_road(&mut self, road: u32, junctions: &[Arms]) {
        self.closed.insert(road);
        let at: Vec<usize> = junctions
            .iter()
            .enumerate()
            .filter(|(_, j)| j.arms.iter().any(|&(r, _)| r == road))
            .map(|(k, _)| k)
            .collect();
        for i in 0..self.controls.len() {
            if self.controls[i].junction.is_some_and(|j| at.contains(&j)) {
                self.leave(i);
                self.controls[i].state = State::Looking;
            }
        }
    }
}

/// A T-junction's arms (0x822352A8): slots 0 and 2 the through arms
/// (each with an arm straight across), slot 0 the one from which the stem
/// is a turn of code 2; slot 1 the stem (no arm straight across).
pub fn t_arms(j: &Arms) -> Option<[u32; 3]> {
    let n = j.arms.len();
    let code = |a: usize, b: usize| turn_code(j.heading(a), j.heading(b));
    let across = |a: usize| (0..n).any(|b| b != a && code(a, b) == 1);
    let stems: Vec<usize> = (0..n).filter(|&a| !across(a)).collect();
    let [stem] = stems[..] else {
        return None;
    };
    let through: Vec<usize> = (0..n).filter(|&a| a != stem).collect();
    let [a, b] = through[..] else {
        return None;
    };
    let (zero, two) = if code(a, stem) == 2 { (a, b) } else { (b, a) };
    Some([j.arms[zero].0, j.arms[stem].0, j.arms[two].0])
}

#[cfg(test)]
mod tests {
    // A light holds at the line on halt and stop, not on go; a yield holds
    // all but the car whose turn it is, and asking does not join the line.
    #[test]
    fn the_line_holds_on_red_and_amber_and_out_of_turn() {
        let at = |x: f32| Spot {
            entity: 1,
            at: Vec3::new(x, 0.0, 0.0),
            forward: Vec3::Z,
            kind: Kind::TrafficLight,
        };
        let mut f = FlowControls::new(&[
            at(0.0),
            Spot {
                kind: Kind::Yield,
                ..at(1.0)
            },
        ]);
        for (s, held) in [
            (Some(Signal::Go), false),
            (Some(Signal::Halt), true),
            (Some(Signal::Stop), true),
            (None, false),
        ] {
            f.controls[0].signal = s;
            assert_eq!(f.holds_at_line(0, 7, 1, None), held, "{s:?}");
        }
        assert!(!f.holds_at_line(1, 7, 1, None), "the first to ask goes");
        assert_eq!(f.controls[1].queue.first, None, "asking joined nothing");
        f.controls[1].queue.first = Some(8);
        assert!(f.holds_at_line(1, 7, 1, None));
        assert!(!f.holds_at_line(1, 8, 1, None));
        assert_eq!(f.controls[1].queue.line, [None; LINE]);
    }

    use super::*;

    fn cross() -> Arms {
        Arms {
            entity: 0x50,
            at: Vec3::ZERO,
            arms: vec![
                (1, Vec3::new(0.0, 0.0, 10.0)),
                (2, Vec3::new(10.0, 0.0, 0.0)),
                (3, Vec3::new(0.0, 0.0, -10.0)),
                (4, Vec3::new(-10.0, 0.0, 0.0)),
            ],
        }
    }

    fn tee() -> Arms {
        Arms {
            entity: 0x60,
            at: Vec3::ZERO,
            arms: vec![
                (11, Vec3::new(10.0, 0.0, 0.0)),
                (12, Vec3::new(0.0, 0.0, 10.0)),
                (13, Vec3::new(-10.0, 0.0, 0.0)),
            ],
        }
    }

    /// The 360's 30 s light: phase 0 to 10 s, 1 to 15, 2 to 25, 3 to 30,
    /// then round again.
    #[test]
    fn the_light_timer_runs_the_360s_30_s_round() {
        let mut t = CycleTimer::new();
        let mut phases = Vec::new();
        for _ in 0..(35 * 60) {
            t.advance(1.0 / 60.0);
            phases.push(t.phase);
        }
        let at = |s: f32| phases[(s * 60.0) as usize];
        assert_eq!(
            [at(5.0), at(12.0), at(20.0), at(27.0), at(32.0)],
            [0, 1, 2, 3, 0]
        );
    }

    /// Odd arms go in phase 0 and even ones in 2; each has 10 s of go,
    /// 5 s of halt and 15 s of stop.
    #[test]
    fn odd_and_even_arms_take_turns() {
        assert_eq!(
            (0..4).map(|p| signal(p, 1)).collect::<Vec<_>>(),
            [Signal::Go, Signal::Halt, Signal::Stop, Signal::Stop]
        );
        assert_eq!(
            (0..4).map(|p| signal(p, 0)).collect::<Vec<_>>(),
            [Signal::Stop, Signal::Stop, Signal::Go, Signal::Halt]
        );
    }

    /// Under a stop, the speed falls to the line: half from 20 m, a
    /// quarter from 18, 2 m/s from 15, stopped from 6; a halt stops
    /// anywhere; go never limits.
    #[test]
    fn a_light_slows_a_car_to_its_line() {
        let at = |d: f32| move |m: f32| d < m;
        assert_eq!(light_speed(16.0, Signal::Stop, at(19.0)), 8.0);
        assert_eq!(light_speed(16.0, Signal::Stop, at(17.0)), 4.0);
        assert_eq!(light_speed(16.0, Signal::Stop, at(10.0)), 2.0);
        assert!(light_speed(16.0, Signal::Stop, at(5.0)) < 0.0);
        assert!(light_speed(16.0, Signal::Halt, at(100.0)) < 0.0);
        assert_eq!(light_speed(16.0, Signal::Go, at(1.0)), 16.0);
        assert_eq!(light_speed(16.0, Signal::Stop, at(30.0)), 16.0);
    }

    /// A single-file queue: the first car goes, the next waits in line
    /// and goes once the first is 10 m past and going away.
    #[test]
    fn a_yield_lets_one_car_go_at_a_time() {
        let mut q = Yield::default();
        assert!(q.admit(7, 1, Some(3)));
        assert!(!q.admit(8, 2, Some(4)));
        assert!(q.admit(7, 1, Some(3)), "the first keeps its turn");
        assert_eq!(q.line[0], Some(8));
        q.update(|_| true);
        assert_eq!(q.first, Some(7));
        q.update(|c| c != 7);
        assert_eq!(q.first, Some(8));
        assert!(q.admit(8, 2, Some(4)));
    }

    /// The queue's hold: within 30 m, and either within 10 m or coming on.
    #[test]
    fn a_car_stays_queued_until_it_is_past() {
        let c = Vec3::ZERO;
        let toward = Vec3::new(0.0, 0.0, -1.0);
        assert!(still_queued(c, Vec3::new(0.0, 0.0, 25.0), toward));
        assert!(!still_queued(c, Vec3::new(0.0, 0.0, 31.0), toward));
        assert!(still_queued(c, Vec3::new(0.0, 0.0, -8.0), toward));
        assert!(!still_queued(c, Vec3::new(0.0, 0.0, -12.0), toward));
    }

    /// Near the line a car with no turn crawls at a quarter and stops by
    /// 6 m; one let go keeps its speed.
    #[test]
    fn a_yield_holds_the_cars_without_their_turn() {
        let at = |d: f32| move |m: f32| d < m;
        assert_eq!(yield_speed(12.0, || false, at(17.0)), 6.0);
        assert_eq!(yield_speed(12.0, || false, at(10.0)), 3.0);
        assert!(yield_speed(12.0, || false, at(5.0)) < 0.0);
        assert_eq!(yield_speed(12.0, || true, at(5.0)), 12.0);
        assert_eq!(yield_speed(12.0, || false, at(40.0)), 12.0);
    }

    /// The turn codes: straight across 1, back 4, the two sides 2 and 3.
    #[test]
    fn turns_are_coded_by_the_arms_headings() {
        let j = cross();
        let codes: Vec<u8> = (0..4)
            .map(|k| turn_code(j.heading(0), j.heading(k)))
            .collect();
        assert_eq!(codes, [4, 3, 1, 2]);
        assert_eq!(turn_order(true, true), [2, 1, 3]);
        assert_eq!(turn_order(false, true), [3, 1, 2]);
    }

    /// A T's arms: the stem has nothing straight across; the through arm
    /// from which the stem is a code-2 turn is slot 0.
    #[test]
    fn a_tees_arms_are_found() {
        let j = tee();
        assert_eq!(t_arms(&j), Some([11, 12, 13]));
        assert_eq!(t_arms(&cross()), None);
    }

    /// A YieldT: through traffic from each side goes on its own; the stem
    /// crossing both waits for both to be clear.
    #[test]
    fn a_yield_t_lets_the_through_arms_go_and_holds_the_stem() {
        let mut q = Yield {
            arms: Some([13, 12, 11]),
            ..Yield::default()
        };
        assert!(q.admit(1, 13, Some(11)), "through from slot 0");
        assert!(q.admit(2, 11, Some(13)), "through from slot 2");
        assert!(!q.admit(3, 12, Some(11)), "the stem across both");
        q.update(|c| c == 3);
        assert!(q.admit(3, 12, Some(11)));
        // A second from slot 0 goes too, behind the first (+0x2C).
        assert!(q.admit(4, 13, Some(11)));
        assert_eq!(q.line[2], Some(4));
    }

    fn ends() -> HashMap<u32, [u32; 2]> {
        HashMap::from([
            (1, [0x50, 0x99]),
            (2, [0x50, 0x98]),
            (3, [0x97, 0x50]),
            (4, [0x50, 0x96]),
        ])
    }

    /// A light finds its junction within 40 m, takes the arm ahead of it,
    /// makes the junction's timer, and holds cars on that arm only.
    #[test]
    fn a_light_enters_its_junction_and_holds_its_arm() {
        let spot = Spot {
            entity: 0x70,
            at: Vec3::new(3.0, 0.0, -14.0),
            forward: Vec3::new(0.0, 0.0, 1.0),
            kind: Kind::TrafficLight,
        };
        let far = Spot {
            at: Vec3::new(100.0, 0.0, 0.0),
            ..spot
        };
        let mut f = FlowControls::new(&[spot, far]);
        let js = [cross()];
        f.update(1.0 / 60.0, &js, &ends(), |_| None);
        assert_eq!(f.controls[0].junction, Some(0));
        assert_eq!(f.controls[0].road, Some(1));
        assert_eq!(f.controls[1].junction, None, "100 m off: none");
        assert_eq!(f.timers.len(), 1);
        assert_eq!(f.holding(1, 0), Some(0));
        assert_eq!(f.holding(2, 0), None);
        // Arm 0 is even: stopped for the first 15 s.
        f.update(1.0 / 60.0, &js, &ends(), |_| None);
        assert_eq!(f.controls[0].signal, Some(Signal::Stop));
        assert!(!f.may_turn(1, false), "its junction is road 1's start");
        assert!(f.may_turn(1, true));
    }

    /// A Yield piece claims all its arms; a light at the same junction
    /// takes its arm off it.
    #[test]
    fn a_light_wins_its_arm_from_a_yield() {
        let y = Spot {
            entity: 0x50,
            at: Vec3::ZERO,
            forward: Vec3::Z,
            kind: Kind::Yield,
        };
        let l = Spot {
            entity: 0x71,
            at: Vec3::new(3.0, 0.0, -14.0),
            forward: Vec3::Z,
            kind: Kind::TrafficLight,
        };
        let mut f = FlowControls::new(&[y, l]);
        let js = [cross()];
        f.update(0.0, &js, &ends(), |_| None);
        assert_eq!(f.holding(1, 0), Some(1));
        assert_eq!(f.holding(2, 0), None, "the light took the yield's claims");
    }

    /// A stop sign never enters (its road is never set), and backs off
    /// 10 frames, then 11.
    #[test]
    fn a_stop_sign_never_enters() {
        let s = Spot {
            entity: 0x72,
            at: Vec3::ZERO,
            forward: Vec3::Z,
            kind: Kind::StopSign,
        };
        let mut f = FlowControls::new(&[s]);
        let js = [cross()];
        f.update(0.0, &js, &ends(), |_| None);
        assert_eq!(f.controls[0].state, State::Backing(10));
        for _ in 0..10 {
            f.update(0.0, &js, &ends(), |_| None);
        }
        f.update(0.0, &js, &ends(), |_| None);
        assert_eq!(f.controls[0].state, State::Backing(11));
        assert!(f.claims.values().all(Vec::is_empty));
    }

    /// A destroyed road is closed and the controls at its junction let go
    /// and enter again.
    #[test]
    fn a_closed_road_sends_its_junctions_controls_round_again() {
        let l = Spot {
            entity: 0x71,
            at: Vec3::new(3.0, 0.0, -14.0),
            forward: Vec3::Z,
            kind: Kind::TrafficLight,
        };
        let mut f = FlowControls::new(&[l]);
        let js = [cross()];
        f.update(0.0, &js, &ends(), |_| None);
        assert!(f.timers.contains_key(&0));
        f.close_road(2, &js);
        assert!(f.closed.contains(&2));
        assert!(f.timers.is_empty(), "its last light left");
        assert_eq!(f.holding(1, 0), None);
        f.update(0.0, &js, &ends(), |_| None);
        assert_eq!(f.holding(1, 0), Some(0), "entered again");
    }
}
