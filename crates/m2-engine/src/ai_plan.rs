//! How a person's AI chooses what to do: the 360's goal planner. From the
//! 360 code unless a line says otherwise.
//!
//! A person's mind (stepped by 0x822D90D8) takes the next request off its
//! queue (attack, move to, take cover, ...) and turns it into goal state
//! bits ([`Request::goal`], 0x822DC468). The planner (0x822EA808,
//! recursing through 0x822EA9A8) then chains tasks backwards from the goal:
//! for each goal bit not yet true it tries the tasks whose effects set it
//! (lists per bit and value, built at 0x822B5570), whose own preconditions
//! become goals in turn, at most [`MAX_DEPTH`] deep, keeping the cheapest
//! chain. Each task's cost is twice its weight (0x822E9C80 sets the
//! multiplier to 1.0, and the planner adds 1 to it). The tasks, their
//! preconditions, effects and weights are the program's task table (the
//! descriptors registered at 0x822B5638), the on-foot ones of which are
//! [`TASKS`].
//!
//! State bits are numbered as the program numbers them, from 1. What a bit
//! means is inferred from the tasks that set it (named in [`bit`]).

/// State bits, named by what sets them (inferred from the tasks' effects).
pub mod bit {
    /// Standing (`HumanStand`).
    pub const STANDING: u8 = 1;
    /// On foot, not in a vehicle (`HumanExit` sets it, `HumanBoard`
    /// clears it).
    pub const ON_FOOT: u8 = 5;
    /// In a vehicle (`HumanBoard`).
    pub const IN_VEHICLE: u8 = 10;
    /// Armed (`HumanTakeWeapon`).
    pub const ARMED: u8 = 13;
    /// Aimed (`HumanAim`).
    pub const AIMED: u8 = 15;
    /// In cover (`HumanTakeCover`).
    pub const IN_COVER: u8 = 16;
    /// Stopped, walking, running (`HumanStop`, `HumanWalk`, `HumanRun`).
    pub const STOPPED: u8 = 21;
    pub const WALKING: u8 = 22;
    pub const RUNNING: u8 = 23;
    /// At the destination (`HumanWalk`, `HumanRun`).
    pub const ARRIVED: u8 = 25;
    /// Fled (`HumanFlee`).
    pub const FLED: u8 = 26;
    /// Investigated (`HumanInvestigate`).
    pub const INVESTIGATED: u8 = 28;
    /// Faced the target (`HumanTurn`).
    pub const FACED: u8 = 32;
    /// Seated (`HumanSeat`).
    pub const SEATED: u8 = 34;
    /// Fought (`HumanCombat`).
    pub const FOUGHT: u8 = 35;
    /// Took the thing (`HumanTake`, `HumanTakeWeapon`).
    pub const TOOK: u8 = 36;
    /// Used the thing (`HumanUse`).
    pub const USED: u8 = 37;
    /// Observed (`HumanObserve`).
    pub const OBSERVED: u8 = 43;
    /// Walked the sidewalks, idled (`HumanWalkSidewalks`, `HumanIdle`).
    pub const STROLLED: u8 = 53;
    pub const IDLED: u8 = 54;
    /// Conversed (`HumanConverse`).
    pub const CONVERSED: u8 = 59;
}

/// A world state: which bits are known and their values (the planner's
/// pair of 64-bit masks).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub known: u64,
    pub value: u64,
}

impl State {
    fn mask(b: u8) -> u64 {
        1u64 << (b - 1)
    }

    /// The state with bit `b` set to `on`.
    pub fn with(mut self, b: u8, on: bool) -> Self {
        let m = Self::mask(b);
        self.known |= m;
        if on {
            self.value |= m;
        } else {
            self.value &= !m;
        }
        self
    }

    /// Bit `b`, if known.
    pub fn get(&self, b: u8) -> Option<bool> {
        let m = Self::mask(b);
        (self.known & m != 0).then_some(self.value & m != 0)
    }

    /// Whether every bit `goal` knows has its value here.
    pub fn satisfies(&self, goal: &State) -> bool {
        goal.known & !self.known == 0 && (self.value ^ goal.value) & goal.known == 0
    }
}

/// A task the planner chains: its name (the program's), what must hold
/// for it, what it makes hold, and its weight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Task {
    pub name: &'static str,
    pub pre: &'static [(u8, bool)],
    pub fx: &'static [(u8, bool)],
    pub weight: f32,
}

impl Task {
    /// What choosing it costs (twice its weight).
    pub fn cost(&self) -> f32 {
        2.0 * self.weight
    }
}

macro_rules! task {
    ($name:literal, $w:literal, [$($p:literal = $pv:literal),*], [$($f:literal = $fv:literal),*]) => {
        Task {
            name: $name,
            weight: $w,
            pre: &[$(($p, $pv != 0)),*],
            fx: &[$(($f, $fv != 0)),*],
        }
    };
}

/// The 360's task table (descriptors 0x82B78088 to 0x82B7BFC8:
/// preconditions at +0x5c, effects at +0xdc, weight at +0x11c): the
/// on-foot tasks, then those of turrets, tanks, helicopters, cars and
/// boats, and the three on-foot ones the first port left out
/// (`docs/fidelity/ai-planner.md`).
pub const TASKS: [Task; 57] = [
    task!("HumanTake", 1.5, [5 = 1, 25 = 1, 21 = 1], [36 = 1]),
    task!(
        "HumanTakeWeapon",
        1.5,
        [5 = 1, 45 = 1, 25 = 1, 21 = 1],
        [36 = 1, 13 = 1, 14 = 1]
    ),
    task!(
        "HumanWalk",
        12.0,
        [5 = 1, 1 = 1],
        [25 = 1, 32 = 0, 21 = 0, 22 = 1, 23 = 0, 24 = 0]
    ),
    task!(
        "HumanRun",
        8.0,
        [5 = 1, 1 = 1],
        [25 = 1, 32 = 0, 21 = 0, 22 = 0, 23 = 1, 24 = 0]
    ),
    task!("HumanWalkSidewalks", 0.5, [5 = 1], [53 = 1]),
    task!("HumanIdle", 0.5, [5 = 1], [54 = 1]),
    task!("HumanDance", 0.5, [5 = 1], [55 = 1]),
    task!("HumanExercise", 0.5, [5 = 1], [56 = 1]),
    task!("HumanConverse", 0.5, [5 = 1, 32 = 1], [59 = 1]),
    task!("HumanStop", 0.5, [5 = 1], [21 = 1, 22 = 0, 23 = 0, 24 = 0]),
    task!("HumanUse", 3.0, [5 = 1], [37 = 1]),
    task!(
        "HumanBoard",
        1.0,
        [47 = 1, 5 = 1, 1 = 1, 25 = 1, 21 = 1, 22 = 0, 23 = 0, 24 = 0],
        [5 = 0, 6 = 1, 10 = 1]
    ),
    task!("HumanScan", 0.5, [5 = 1, 1 = 1, 21 = 1], [30 = 1]),
    task!("HumanAction", 0.5, [5 = 1, 1 = 1, 21 = 1], [31 = 1]),
    task!("HumanTurn", 0.5, [5 = 1, 1 = 1, 21 = 1], [32 = 1]),
    task!("HumanAlign", 0.5, [5 = 1, 1 = 1, 21 = 1], [33 = 1]),
    task!("HumanStand", 0.5, [5 = 1], [1 = 1, 2 = 0, 3 = 0]),
    task!(
        "HumanExit",
        5.0,
        [5 = 0, 4 = 0, 57 = 1],
        [5 = 1, 6 = 0, 7 = 0, 8 = 0, 9 = 0, 10 = 0]
    ),
    task!("HumanAim", 0.75, [5 = 1, 13 = 1, 21 = 1], [15 = 1]),
    task!("HumanCombat", 0.5, [5 = 1, 13 = 1], [35 = 1]),
    task!("HumanAvoid", 5.0, [5 = 1], [17 = 1]),
    task!("HumanTakeCover", 3.0, [5 = 1], [16 = 1]),
    task!("HumanSateRest", 4.0, [5 = 1, 49 = 1, 37 = 1], [51 = 1]),
    task!("HumanFlee", 4.0, [5 = 1], [26 = 1]),
    task!("HumanObserve", 1.0, [25 = 1, 32 = 1, 21 = 1], [43 = 1]),
    task!("HumanSeat", 0.5, [5 = 1, 25 = 1, 21 = 1, 32 = 1], [34 = 1]),
    task!("HumanRadioIn", 1.0, [5 = 1, 1 = 1], []),
    task!("MindPathMove", 1.0, [25 = 1], []),
    task!("MindIdle", 4.0, [], [54 = 1]),
    task!(
        "HumanInvestigate",
        1.5,
        [5 = 1, 21 = 1, 33 = 1],
        [28 = 1, 32 = 0, 21 = 0, 22 = 0, 23 = 1, 24 = 0]
    ),
    task!("ScanFromVehicle", 0.6, [11 = 1], [30 = 1]),
    task!("humanTriggerAlarm", 1.5, [5 = 1, 1 = 1], [29 = 1]),
    task!("RiderExit", 1.0, [12 = 1], [5 = 1]),
    task!("TurretAttack", 3.0, [11 = 1, 44 = 1], [35 = 1]),
    task!("TurretIdle", 0.5, [11 = 1], [54 = 1]),
    task!(
        "TankMove",
        6.0,
        [8 = 1, 10 = 1],
        [25 = 1, 21 = 0, 22 = 0, 23 = 1, 24 = 0]
    ),
    task!("TankAttack", 3.0, [8 = 1, 10 = 1, 44 = 1], [35 = 1]),
    task!("TankIdle", 0.5, [8 = 1, 10 = 1], [54 = 1]),
    task!("TankDriveRoads", 0.1, [8 = 1, 10 = 1], [53 = 1]),
    task!(
        "HeliMove",
        3.0,
        [6 = 1, 7 = 1, 10 = 1, 4 = 1],
        [25 = 1, 21 = 0, 22 = 0, 23 = 1, 24 = 0]
    ),
    task!("HeliIdle", 3.0, [6 = 1, 7 = 1, 10 = 1], [54 = 1]),
    task!("HeliTakeoff", 1.0, [7 = 1, 10 = 1, 4 = 0], [4 = 1]),
    task!(
        "HeliLand",
        30.0,
        [7 = 1, 10 = 1, 4 = 1],
        [4 = 0, 21 = 1, 22 = 0, 23 = 0, 24 = 0, 25 = 1]
    ),
    task!(
        "HeliDeliver",
        30.0,
        [5 = 0, 6 = 1, 7 = 1, 8 = 0, 9 = 0, 10 = 1, 4 = 1],
        [25 = 1, 41 = 1]
    ),
    task!(
        "HeliPickup",
        30.0,
        [5 = 0, 6 = 1, 7 = 1, 8 = 0, 9 = 0, 10 = 1, 4 = 1],
        [25 = 1, 38 = 1]
    ),
    task!(
        "HeliAttack",
        1.0,
        [
            5 = 0,
            6 = 1,
            7 = 1,
            8 = 0,
            9 = 0,
            10 = 1,
            4 = 1,
            44 = 1,
            13 = 1
        ],
        [35 = 1]
    ),
    task!(
        "CarStop",
        0.5,
        [5 = 0, 6 = 1, 7 = 0, 8 = 0, 9 = 0, 10 = 1],
        [21 = 1, 22 = 0, 23 = 0, 24 = 0]
    ),
    task!(
        "CarDriveRoads",
        0.1,
        [5 = 0, 6 = 1, 7 = 0, 8 = 0, 9 = 0, 10 = 1],
        [53 = 1]
    ),
    task!(
        "CarMove",
        1.0,
        [5 = 0, 6 = 1, 7 = 0, 8 = 0, 9 = 0, 10 = 1],
        [25 = 1, 21 = 1, 22 = 0, 23 = 0, 24 = 0]
    ),
    task!("CarPassengerIdle", 0.5, [5 = 0, 6 = 1, 12 = 1], [54 = 1]),
    task!(
        "CarIdle",
        0.5,
        [5 = 0, 6 = 1, 7 = 0, 8 = 0, 9 = 0, 10 = 1],
        [54 = 1]
    ),
    task!(
        "CarAttack",
        3.0,
        [5 = 0, 6 = 1, 7 = 0, 8 = 0, 9 = 0, 10 = 1, 44 = 1],
        [35 = 1]
    ),
    task!(
        "CarPursue",
        2.0,
        [5 = 0, 6 = 1, 7 = 0, 8 = 0, 9 = 0, 10 = 1, 44 = 1, 58 = 1],
        [35 = 1]
    ),
    task!(
        "BoatStop",
        1.0,
        [6 = 1, 9 = 1, 10 = 1],
        [21 = 1, 22 = 0, 23 = 0, 24 = 0]
    ),
    task!("BoatMove", 1.0, [6 = 1, 9 = 1, 10 = 1], [25 = 1]),
    task!(
        "BoatAttack",
        3.0,
        [5 = 0, 6 = 1, 7 = 0, 8 = 0, 9 = 1, 10 = 1, 44 = 1],
        [35 = 1]
    ),
    task!(
        "BoatIdle",
        0.5,
        [5 = 0, 6 = 1, 7 = 0, 8 = 0, 9 = 1, 10 = 1],
        [54 = 1]
    ),
];

/// Finds a task by its name.
pub fn task(name: &str) -> Option<&'static Task> {
    TASKS.iter().find(|t| t.name == name)
}

/// The state bits a task must not set against what is wanted (0x5f0).
const WHERE: u64 = 0x5f0;

/// The planner's deepest chain (0x822EA9A8 gives up past 12 levels).
pub const MAX_DEPTH: usize = 12;

/// A request on a person's mind's queue, by the type number the program
/// gives it, and the goal it becomes (0x822DC468; only the requests whose
/// goal is a plain set of bits).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    /// 1: take a thing.
    Take,
    /// 2: go to a thing and stop there.
    GoTo,
    /// 4: face a thing.
    Face,
    /// 5: flee from a thing.
    Flee,
    /// 9: use a thing.
    Use,
    /// 10: move to a place.
    MoveTo,
    /// 13 (0xd): walk the sidewalks.
    Stroll,
    /// 14 (0xe): observe a thing.
    Observe,
    /// 15 (0xf): sit in a seat.
    Sit,
    /// 16 (0x10): stand still.
    StandStill,
    /// 17 (0x11): idle where they are.
    Idle,
    /// 18 (0x12): board a vehicle.
    Board,
    /// 19 (0x13): converse.
    Converse,
    /// 20 (0x14): aim at a thing.
    Aim,
    /// 21 (0x15): attack a thing.
    Attack,
    /// 22 (0x16): take cover from a thing.
    TakeCover,
    /// 23 (0x17): investigate a place.
    Investigate,
}

impl Request {
    /// The goal state the request asks for.
    pub fn goal(self) -> State {
        let bits: &[u8] = match self {
            Request::Take => &[bit::TOOK],
            Request::GoTo => &[bit::STOPPED, bit::ARRIVED],
            Request::Face => &[bit::FACED],
            Request::Flee => &[bit::FLED, 57],
            Request::Use => &[bit::USED],
            Request::MoveTo => &[bit::ARRIVED],
            Request::Stroll => &[bit::STROLLED],
            Request::Observe => &[bit::OBSERVED],
            Request::Sit => &[bit::SEATED],
            Request::StandStill => &[bit::STANDING, bit::STOPPED],
            Request::Idle => &[bit::IDLED],
            Request::Board => &[bit::IN_VEHICLE],
            Request::Converse => &[bit::CONVERSED],
            Request::Aim => &[bit::AIMED],
            Request::Attack => &[bit::FOUGHT],
            Request::TakeCover => &[bit::IN_COVER],
            Request::Investigate => &[bit::INVESTIGATED],
        };
        bits.iter().fold(State::default(), |s, &b| s.with(b, true))
    }
}

/// The cheapest chain of tasks from `now` to `goal` (first to do first),
/// with its cost; `None` when no chain within [`MAX_DEPTH`] gets there.
pub fn plan(now: State, goal: State) -> Option<(Vec<&'static Task>, f32)> {
    let mut best: Option<(Vec<&'static Task>, f32)> = None;
    let mut chain = Vec::new();
    search(now, goal, 0.0, &mut chain, &mut best);
    best.map(|(mut c, cost)| {
        c.reverse();
        (c, cost)
    })
}

/// The `report` goal's forced chain (0x82DE8B24, one task name hash and
/// a 0): it ends with `HumanRadioIn`. `Goals_Select` (0x822DC468) hands it
/// to the planner when a `report` (0x25) goal is taken on foot.
pub const REPORT_CHAIN: &[&str] = &["HumanRadioIn"];

/// [`plan`] for a goal that forces the last tasks of its chain
/// (`Plan_Create` 0x822EA340): `forced` (first to do first) is built back
/// from the goal, each step costing twice its weight on top of the one it
/// leads to, and the search then plans from `now` to the first forced
/// task's preconditions (its node takes that task's preconditions, not the
/// goal's state). Names not in [`TASKS`] are left out (the 360 looks each
/// hash up in its task registry). With none left, this is [`plan`].
pub fn plan_forced(now: State, goal: State, forced: &[&str]) -> Option<(Vec<&'static Task>, f32)> {
    let forced: Vec<&'static Task> = forced.iter().filter_map(|n| task(n)).collect();
    let Some(head) = forced.first() else {
        return plan(now, goal);
    };
    let wanted = head
        .pre
        .iter()
        .fold(State::default(), |s, &(b, v)| s.with(b, v));
    let (mut chain, cost) = plan(now, wanted)?;
    let tail: f32 = forced.iter().map(|t| t.cost()).sum();
    chain.extend(forced);
    Some((chain, cost + tail))
}

/// How a person stands (the mind's 4-bit stance, from bit 11 of +0x14).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stance {
    #[default]
    Upright,
    /// Stance 1 (inferred: crouched).
    Crouched,
    /// Stance 2 (inferred: prone).
    Prone,
}

/// The seat kinds the mind keeps (the top byte of +0x14).
pub mod seat {
    pub const ON_FOOT: u8 = 0;
    pub const TANK: u8 = 2;
    pub const HELI: u8 = 3;
    pub const BOAT: u8 = 4;
    pub const PASSENGER: u8 = 6;
    pub const MOUNTED_GUN: u8 = 7;
}

/// What `Mind_BuildWorldState` (0x822E97F0) reads of a person.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Person {
    pub stance: Stance,
    /// The template that always counts as crouched (0x1E5B33F7).
    pub always_low: bool,
    /// Flag 0x80 of mind +0x70D (inferred: airborne).
    pub airborne: bool,
    /// Seat kind ([`seat`]), and whether they are in a vehicle (+0x39C).
    pub seat: u8,
    pub in_vehicle: bool,
    /// The held weapon's record flag 0x800 (+0x3EC); its meaning is open.
    pub weapon_flag: bool,
    /// Speed, m/s (the velocity at +0x37C).
    pub speed: f32,
    /// A target (+0x7FC), and the mind's three other records (+0x804,
    /// +0x800, +0x808: bits 45, 46, 47; 47 a vehicle to board, as
    /// `HumanBoard` needs it).
    pub target: bool,
    pub records: [bool; 3],
    /// Flag 1 of +0x18 (the target getting away).
    pub getting_away: bool,
}

/// Speed under which a person counts as stopped (bit 21), and over
/// which as fast (bit 24).
pub const STOPPED_UNDER: f32 = 1.45;
pub const FAST_OVER: f32 = 5.0;

/// The planner's current state for `p` (`Mind_BuildWorldState`
/// 0x822E97F0): bits 1 to 59 all known, false unless set from the person.
pub fn world_state(p: &Person) -> State {
    let mut s = State {
        known: (1u64 << 59) - 1,
        value: 0,
    };
    let mut set = |b: u8, on: bool| {
        if on {
            s = s.with(b, true);
        }
    };
    let seat_kind = p.seat;
    set(1, !matches!(p.stance, Stance::Crouched | Stance::Prone));
    set(2, p.stance == Stance::Crouched || p.always_low);
    set(3, p.stance == Stance::Prone);
    set(4, p.airborne);
    set(bit::ON_FOOT, seat_kind == seat::ON_FOOT);
    set(6, p.in_vehicle);
    set(7, p.in_vehicle && seat_kind == seat::HELI);
    set(8, p.in_vehicle && seat_kind == seat::TANK);
    set(9, p.in_vehicle && seat_kind == seat::BOAT);
    set(
        bit::IN_VEHICLE,
        p.in_vehicle
            && !matches!(
                seat_kind,
                seat::ON_FOOT | seat::PASSENGER | seat::MOUNTED_GUN
            ),
    );
    set(11, seat_kind == seat::MOUNTED_GUN);
    set(12, seat_kind == seat::PASSENGER);
    set(bit::ARMED, true);
    set(14, p.weapon_flag);
    set(bit::STOPPED, p.speed < STOPPED_UNDER);
    set(24, p.speed > FAST_OVER);
    set(44, p.target);
    set(45, p.records[0]);
    set(46, p.records[1]);
    set(47, p.records[2]);
    set(58, p.getting_away);
    s
}

/// The tasks `Plan_ForceBoardChain` (0x822EB0E0) forces when the goal
/// wants a person at the controls (bit 10) and they are on foot (bit 5).
pub const BOARD_CHAIN: &[&str] = &["HumanRun", "HumanStop", "HumanBoard"];

/// The plan `Plan_Create` (0x822EA340) builds: the goal's forced chain
/// ([`plan_forced`]), and before it, for a goal at the controls asked of
/// someone on foot, run, stop and board ([`BOARD_CHAIN`]), each step
/// built back from the one after; the search then plans from `now` to
/// the first of them.
pub fn plan_for(now: State, goal: State, forced: &[&str]) -> Option<(Vec<&'static Task>, f32)> {
    let wants_controls = goal.get(bit::IN_VEHICLE) == Some(true);
    let on_foot = now.value & State::mask(bit::ON_FOOT) != 0;
    if wants_controls && on_foot {
        let chain: Vec<&str> = BOARD_CHAIN.iter().chain(forced).copied().collect();
        plan_forced(now, goal, &chain)
    } else {
        plan_forced(now, goal, forced)
    }
}

/// Backwards from `goal`: each step picks a task that sets an unmet goal
/// bit to its wanted value without undoing another goal bit, and its
/// preconditions join what is still wanted.
fn search(
    now: State,
    goal: State,
    cost: f32,
    chain: &mut Vec<&'static Task>,
    best: &mut Option<(Vec<&'static Task>, f32)>,
) {
    if best.as_ref().is_some_and(|(_, b)| cost >= *b) {
        return;
    }
    // What is still wanted: the goal bits `now` doesn't already give.
    let unmet = goal.known & !(now.known & !(now.value ^ goal.value));
    if unmet == 0 {
        *best = Some((chain.clone(), cost));
        return;
    }
    if chain.len() >= MAX_DEPTH {
        return;
    }
    let want = unmet.trailing_zeros() as u8 + 1;
    let wanted = goal.get(want).unwrap_or(true);
    for t in TASKS.iter() {
        if !t.fx.iter().any(|&(b, v)| b == want && v == wanted) {
            continue;
        }
        // Only where the person is (on foot, in which seat) must agree
        // with what is still wanted: the planner checks the state bits
        // 0x5f0 masks alone (5 to 9 and 11) and lets a chain undo the
        // rest, which the mind plans again for once the chain is done.
        if t.fx
            .iter()
            .any(|&(b, v)| WHERE & State::mask(b) != 0 && goal.get(b).is_some_and(|g| g != v))
        {
            continue;
        }
        if chain.iter().any(|c| std::ptr::eq(*c, t)) {
            continue;
        }
        // What remains: the goal less what it sets, plus what it needs.
        let mut next = goal;
        for &(b, _) in t.fx {
            let m = State::mask(b);
            next.known &= !m;
            next.value &= !m;
        }
        let mut clash = false;
        for &(b, v) in t.pre {
            if next.get(b).is_some_and(|g| g != v) {
                clash = true;
            }
            next = next.with(b, v);
        }
        if clash {
            continue;
        }
        chain.push(t);
        search(now, next, cost + t.cost(), chain, best);
        chain.pop();
    }
}

#[cfg(test)]
mod tests {

    // A soldier standing still on foot next to a car (bit 47), told to
    // take its controls: the 360 forces run, stop, board.
    #[test]
    fn a_soldier_by_a_car_runs_stops_and_boards() {
        let p = Person {
            records: [false, false, true],
            ..Person::default()
        };
        let now = world_state(&p);
        assert_eq!(now.get(bit::ON_FOOT), Some(true));
        assert_eq!(now.get(bit::STOPPED), Some(true));
        assert_eq!(now.get(bit::IN_VEHICLE), Some(false));
        let goal = State::default().with(bit::IN_VEHICLE, true);
        let (chain, cost) = plan_for(now, goal, &[]).expect("a plan");
        let names: Vec<_> = chain.iter().map(|t| t.name).collect();
        assert_eq!(names, BOARD_CHAIN);
        assert_eq!(cost, 2.0 * (8.0 + 0.5 + 1.0));
    }

    #[test]
    fn the_world_state_reads_seat_stance_and_speed() {
        let tank = world_state(&Person {
            seat: seat::TANK,
            in_vehicle: true,
            speed: 6.0,
            stance: Stance::Crouched,
            ..Person::default()
        });
        for (b, v) in [
            (1, false),
            (2, true),
            (5, false),
            (6, true),
            (8, true),
            (10, true),
            (21, false),
            (24, true),
            (13, true),
        ] {
            assert_eq!(tank.get(b), Some(v), "bit {b}");
        }
        let rider = world_state(&Person {
            seat: seat::PASSENGER,
            in_vehicle: true,
            ..Person::default()
        });
        assert_eq!(rider.get(10), Some(false));
        assert_eq!(rider.get(12), Some(true));
        assert_eq!(rider.get(59), Some(false), "known to 59");
        assert_eq!(rider.get(60), None);
    }

    // A `report` goal on foot: the radio call is the plan's last step,
    // and the search only has to reach its preconditions.
    #[test]
    fn a_report_plans_to_its_forced_radio_call() {
        let now = State::default().with(5, true).with(1, true);
        let (chain, cost) = plan_forced(now, State::default(), REPORT_CHAIN).unwrap();
        let names: Vec<_> = chain.iter().map(|t| t.name).collect();
        assert_eq!(names, ["HumanRadioIn"]);
        assert_eq!(cost, 2.0);
        // Not yet meeting its preconditions: the search leads up to it.
        let off = State::default().with(1, true);
        if let Some((chain, cost)) = plan_forced(off, State::default(), REPORT_CHAIN) {
            assert_eq!(chain.last().map(|t| t.name), Some("HumanRadioIn"));
            assert!(chain.len() >= 2 && cost > 2.0, "{chain:?}");
        }
        // Unknown names are left out; none left is a plain plan.
        let goal = Request::Idle.goal();
        assert_eq!(plan_forced(now, goal, &["NoSuchTask"]), plan(now, goal));
    }

    use super::*;

    fn standing_armed() -> State {
        State::default()
            .with(bit::ON_FOOT, true)
            .with(bit::STANDING, true)
            .with(bit::ARMED, true)
            .with(bit::STOPPED, true)
    }

    fn names(p: &(Vec<&'static Task>, f32)) -> Vec<&'static str> {
        p.0.iter().map(|t| t.name).collect()
    }

    #[test]
    fn an_armed_soldier_asked_to_attack_fights() {
        let p = plan(standing_armed(), Request::Attack.goal()).unwrap();
        assert_eq!(names(&p), ["HumanCombat"]);
        assert_eq!(p.1, 1.0);
    }

    #[test]
    fn moving_to_a_place_he_runs_the_cheaper_way() {
        // Running (weight 8) is cheaper than walking (12).
        let p = plan(standing_armed(), Request::MoveTo.goal()).unwrap();
        assert_eq!(names(&p), ["HumanRun"]);
        // Stopped already, going there and stopping is a run (the stop
        // comes from the next plan, once there); on the move, a stop too.
        let p = plan(standing_armed(), Request::GoTo.goal()).unwrap();
        assert_eq!(names(&p), ["HumanRun"]);
        let moving = standing_armed().with(bit::STOPPED, false);
        let p = plan(moving, Request::GoTo.goal()).unwrap();
        assert_eq!(names(&p), ["HumanRun", "HumanStop"]);
    }

    #[test]
    fn aiming_on_the_move_he_stops_first() {
        let moving = standing_armed().with(bit::STOPPED, false);
        let p = plan(moving, Request::Aim.goal()).unwrap();
        assert_eq!(names(&p), ["HumanStop", "HumanAim"]);
    }

    #[test]
    fn unarmed_he_cannot_fight_without_a_weapon_to_take() {
        let unarmed = standing_armed().with(bit::ARMED, false);
        assert!(plan(unarmed, Request::Attack.goal()).is_none());
        // With one lying there (bit 45), he runs to it, takes it, fights.
        let p = plan(unarmed.with(45, true), Request::Attack.goal()).unwrap();
        assert_eq!(names(&p), ["HumanRun", "HumanTakeWeapon", "HumanCombat"]);
    }

    #[test]
    fn cover_and_flight_are_one_task_each() {
        let p = plan(standing_armed(), Request::TakeCover.goal()).unwrap();
        assert_eq!(names(&p), ["HumanTakeCover"]);
        assert_eq!(p.1, 6.0);
    }
}

/// What a fighting mind asks of the planner about its target (0x822D8890,
/// from the mind's think 0x822D9C10): to attack it when it is within the
/// longest range of the weapons it can use (the best of up to four) plus
/// its anchor radius (mind+0x7BC: set by the scripts' `Ai.Anchor`
/// `AnchorRadius`, 50 m when anchored to an object by 0x82243320, 0 when
/// not anchored), else to take cover from it. Both requests carry a keep
/// factor of 0.99 and a value of twice mind+0x1470 (provisional: only its
/// resets to 0 are found).
pub fn attack_or_cover(distance: f32, best_range: f32, anchor_radius: f32) -> Request {
    if distance <= best_range + anchor_radius {
        Request::Attack
    } else {
        Request::TakeCover
    }
}

#[cfg(test)]
mod decide_tests {
    use super::*;

    #[test]
    fn out_of_his_guns_reach_he_takes_cover() {
        assert_eq!(attack_or_cover(40.0, 70.0, 0.0), Request::Attack);
        assert_eq!(attack_or_cover(90.0, 70.0, 0.0), Request::TakeCover);
        // Anchored, his anchor radius stretches it.
        assert_eq!(attack_or_cover(90.0, 70.0, 50.0), Request::Attack);
    }
}
