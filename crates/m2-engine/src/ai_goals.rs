//! A mind's goals: the 360's goal list, the idle goal, scripted goals, the
//! interest of heard events, and the vehicle, chase and scan rules that
//! post goals. From the 360 code (`docs/fidelity/ai-minds.md`) unless a
//! line says otherwise.
//!
//! - **The list** (`Goals_Insert` 0x822CF7C0, `Goals_DecayAndSort`
//!   0x822CFCB0): at most [`SLOTS`] goals. A goal of the same kind and
//!   target replaces the one held, in place (an `investigate` or an
//!   `aimedscan` whatever its target); an `investigate` within 10 m of
//!   one done is ignored; otherwise a goal goes in front of the first it
//!   beats by [`MARGIN`], and is dropped when the list is full and it
//!   beats none. Each update every priority is multiplied by its decay,
//!   goals under [`DROP_BELOW`] go, and the list is re-sorted with the
//!   same margin.
//! - **Idle** (`Goals_MakeIdle` 0x822D0FA8, `Goals_PostIdle` 0x822D03D8):
//!   `idle` at home, 0.05, decay 1; 0.1 when re-posted.
//! - **Refusals** (`Goals_Post` 0x822D0258): while anchored, the ten
//!   movement kinds ([`GoalKind::moves`]).
//! - **Scripted goals** (`Goals_QueueScripted` 0x822CEF18,
//!   `Goals_ScriptedWins` 0x822B1780): a queue of 16; the script's wins
//!   while its priority is at least the mind's top goal's.
//! - **Heard events** (`PerceptHandler_Sounds` 0x822DF388):
//!   [`heard_interest`] and [`rehandle`].
//! - **Vehicles** (0x822DF988, 0x822E02A0): [`step_aside`] and [`dive`].
//! - **Chase** (0x822E0D68): [`chase`]; **scan**: [`scan_priority`] at most
//!   every [`SCAN_EVERY`] s.
//! - **Budget** (`Ai_UpdateMinds` 0x822F8270): [`Budget`].

use m2_math::glam::Vec3;

/// The most goals a mind holds.
pub const SLOTS: usize = 4;
/// How much a goal must beat another by to rank above it.
pub const MARGIN: f32 = 1.05;
/// Goals under this are dropped.
pub const DROP_BELOW: f32 = 0.0001;
/// The idle goal's priority, and when re-posted.
pub const IDLE: f32 = 0.05;
pub const IDLE_AGAIN: f32 = 0.1;
/// A script's medium and high priority.
pub const MED_PRI: f32 = 3.0;
pub const HI_PRI: f32 = 14.0;
/// Scripted goals queued, at most.
pub const SCRIPT_QUEUE: usize = 16;
/// An `investigate` this near one done is ignored, metres.
pub const INVESTIGATE_NEAR: f32 = 10.0;
/// `aimedscan` at most this often, seconds.
pub const SCAN_EVERY: f32 = 10.0;
/// The AI's budget a frame, milliseconds.
pub const BUDGET_MS: f32 = 4.0;

/// A goal's kind, by its number in the 360's names (0x82B77E38).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GoalKind {
    Follow = 2,
    /// Turn to face a point (the danger sectors' look,
    /// [`crate::danger`]).
    Face = 4,
    FleeFromPos = 5,
    PathMove = 7,
    GoHome = 8,
    Patrol = 0xB,
    WalkTheSidewalks = 0xD,
    Idle = 0x11,
    Drive = 0x12,
    Attack = 0x15,
    TakeCover = 0x16,
    Investigate = 0x17,
    TriggerAlarm = 0x18,
    MoveWithinBoundary = 0x19,
    Enter = 0x1C,
    Exit = 0x1D,
    ChangeFeeling = 0x1F,
    MoveTo = 0x20,
    AimedScan = 0x23,
    React = 0x24,
    Report = 0x25,
}

impl GoalKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Follow => "follow",
            Self::Face => "face",
            Self::FleeFromPos => "flee_from_pos",
            Self::PathMove => "pathmove",
            Self::GoHome => "go_home",
            Self::Patrol => "patrol",
            Self::WalkTheSidewalks => "walkthesidewalks",
            Self::Idle => "idle",
            Self::Drive => "drive",
            Self::Attack => "attack",
            Self::TakeCover => "takecover",
            Self::Investigate => "investigate",
            Self::TriggerAlarm => "triggeralarm",
            Self::MoveWithinBoundary => "move_within_boundary",
            Self::Enter => "enter",
            Self::Exit => "exit",
            Self::ChangeFeeling => "change_feeling",
            Self::MoveTo => "moveto",
            Self::AimedScan => "aimedscan",
            Self::React => "react",
            Self::Report => "report",
        }
    }

    /// The movement kinds an anchored mind refuses.
    pub fn moves(self) -> bool {
        matches!(
            self,
            Self::Follow
                | Self::FleeFromPos
                | Self::PathMove
                | Self::GoHome
                | Self::Patrol
                | Self::WalkTheSidewalks
                | Self::Drive
                | Self::TakeCover
                | Self::MoveWithinBoundary
                | Self::MoveTo
        )
    }

    /// Kinds that replace one of their own whatever its target.
    fn one_only(self) -> bool {
        matches!(self, Self::Investigate | Self::AimedScan)
    }
}

/// A goal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Goal {
    pub kind: GoalKind,
    /// The target's id (0 for none).
    pub target: u32,
    pub priority: f32,
    /// Multiplied into the priority each update.
    pub decay: f32,
    pub position: Option<Vec3>,
    pub scripted: bool,
}

impl Goal {
    pub fn new(kind: GoalKind, target: u32, priority: f32, decay: f32) -> Self {
        Self {
            kind,
            target,
            priority,
            decay,
            position: None,
            scripted: false,
        }
    }

    pub fn at(mut self, position: Vec3) -> Self {
        self.position = Some(position);
        self
    }
}

/// Why a goal was not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// A movement goal while anchored.
    Anchored,
    /// An `investigate` near one done.
    Investigated,
    /// The list is full and it beats none.
    Full,
}

/// A mind's goals, best first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Goals {
    pub list: Vec<Goal>,
    /// Scripted goals waiting, oldest first.
    pub scripted: Vec<Goal>,
    /// Where `investigate`s were done.
    pub investigated: Vec<Vec3>,
    /// Seconds to the next `aimedscan`.
    pub scan_wait: f32,
}

impl Goals {
    /// Posts `goal`; `anchored` while the mind is held to its anchor.
    pub fn post(&mut self, goal: Goal, anchored: bool) -> Result<(), Refused> {
        if anchored && goal.kind.moves() {
            return Err(Refused::Anchored);
        }
        if goal.scripted {
            if self.scripted.len() >= SCRIPT_QUEUE {
                self.scripted.remove(0);
            }
            self.scripted.push(goal);
            return Ok(());
        }
        if goal.kind == GoalKind::Investigate
            && let Some(p) = goal.position
            && self
                .investigated
                .iter()
                .any(|q| q.distance(p) < INVESTIGATE_NEAR)
        {
            return Err(Refused::Investigated);
        }
        if let Some(held) = self
            .list
            .iter_mut()
            .find(|g| g.kind == goal.kind && (g.target == goal.target || goal.kind.one_only()))
        {
            *held = goal;
            return Ok(());
        }
        match self
            .list
            .iter()
            .position(|g| goal.priority > g.priority * MARGIN)
        {
            Some(i) => {
                self.list.insert(i, goal);
                self.list.truncate(SLOTS);
                Ok(())
            }
            None if self.list.len() < SLOTS => {
                self.list.push(goal);
                Ok(())
            }
            None => Err(Refused::Full),
        }
    }

    /// The idle goal at `home`, posted at [`IDLE`] (or [`IDLE_AGAIN`]
    /// once the list has had one) when none is held.
    pub fn post_idle(&mut self, home: Vec3, again: bool) {
        if self.list.iter().any(|g| g.kind == GoalKind::Idle) {
            return;
        }
        let p = if again { IDLE_AGAIN } else { IDLE };
        let _ = self.post(Goal::new(GoalKind::Idle, 0, p, 1.0).at(home), false);
    }

    /// One update: decay, drop, re-sort with the margin, re-post idle.
    /// True if the top goal changed (the mind replans).
    pub fn update(&mut self, home: Vec3, dt: f32) -> bool {
        let before = self.top().map(|g| (g.kind, g.target));
        self.scan_wait = (self.scan_wait - dt).max(0.0);
        for g in &mut self.list {
            g.priority *= g.decay;
        }
        self.list.retain(|g| g.priority >= DROP_BELOW);
        // Insertion by the margin: a goal moves up only past one it
        // beats by 5%.
        for i in 1..self.list.len() {
            let mut j = i;
            while j > 0 && self.list[j].priority > self.list[j - 1].priority * MARGIN {
                self.list.swap(j, j - 1);
                j -= 1;
            }
        }
        self.post_idle(home, true);
        before != self.top().map(|g| (g.kind, g.target))
    }

    /// The mind's own best goal.
    pub fn top(&self) -> Option<&Goal> {
        self.list.first()
    }

    /// What the mind acts on: the newest scripted goal whose priority is
    /// at least the top goal's, else its own top goal.
    pub fn acting(&self) -> Option<&Goal> {
        let own = self.top();
        let floor = own.map_or(0.0, |g| g.priority);
        self.scripted
            .iter()
            .rev()
            .find(|g| g.priority >= floor)
            .or(own)
    }

    /// Drops the goals of `kind`.
    pub fn drop_kind(&mut self, kind: GoalKind) {
        self.list.retain(|g| g.kind != kind);
    }

    /// Marks an `investigate` done at `at`.
    pub fn investigated_at(&mut self, at: Vec3) {
        self.investigated.push(at);
    }

    /// Posts an `aimedscan` toward `at` at its priority by distance `d`,
    /// unless one was posted in the last [`SCAN_EVERY`] s.
    pub fn scan(&mut self, at: Vec3, d: f32) -> bool {
        if self.scan_wait > 0.0 {
            return false;
        }
        let g = Goal::new(GoalKind::AimedScan, 0, scan_priority(d), 1.0).at(at);
        if self.post(g, false).is_ok() {
            self.scan_wait = SCAN_EVERY;
            true
        } else {
            false
        }
    }
}

/// An event kind as heard (its stimulus kind number).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heard {
    Impact,
    Shot,
    Kind27,
    Crash,
    ObjectEvent,
}

/// How much a heard event at `d` metres interests a mind; `attitude` (-100
/// to 100) toward whoever crashed, for another's crash.
pub fn heard_interest(kind: Heard, d: f32, attitude: Option<f32>) -> f32 {
    let d2 = d * d;
    match kind {
        Heard::Impact => 32.0 / (d2 + 16.0),
        Heard::Shot => 200.0 / (d2 + 100.0),
        Heard::Kind27 => 400.0 / (d2 + 400.0),
        Heard::Crash => 16.0 / (d2 + 16.0) * attitude.map_or(1.0, |a| 0.1 + 0.01 * a),
        Heard::ObjectEvent => 192.0 / (d2 + 256.0),
    }
}

/// Seconds before a heard event is handled again.
pub fn rehandle(kind: Heard) -> f32 {
    match kind {
        Heard::Impact => 0.6,
        Heard::Shot | Heard::Crash => 1.0,
        Heard::Kind27 => 5.0,
        Heard::ObjectEvent => 4.0,
    }
}

/// An `aimedscan`'s priority toward something `d` metres off.
pub fn scan_priority(d: f32) -> f32 {
    500.0 / (d * d + 2500.0) + 0.2
}

/// A vehicle at `rel` from a mind on foot (its place less his, flat)
/// moving at `velocity`: how urgently he steps aside, if he does. Within
/// 10 m, 9.8; on a course passing within 2 m (6 m if `hostile`) times 1.2
/// in the next 3 s, `7 (1 - 25 / (v^2 + 25))`.
pub fn step_aside(rel: Vec3, velocity: Vec3, hostile: bool) -> Option<f32> {
    let d = rel.with_y(0.0).length();
    if d < 10.0 {
        return Some(9.8);
    }
    let v = velocity.with_y(0.0);
    let speed2 = v.length_squared();
    if speed2 < 1e-4 {
        return None;
    }
    // Its closest pass to him within 3 s.
    let t = (-rel.with_y(0.0).dot(v) / speed2).clamp(0.0, 3.0);
    let pass = (rel.with_y(0.0) + v * t).length();
    let near = if hostile { 6.0 } else { 2.0 } * 1.2;
    (t > 0.0 && pass < near).then(|| 7.0 * (1.0 - 25.0 / (speed2 + 25.0)))
}

/// What a mind does about a vehicle whose path passes within its half
/// width plus 1.2 m of him, `d` metres off: under 4 m a `react` (dive) at
/// 9 when the roll allows, else at 4.5; `None` past its path.
pub fn dive(d: f32, half_width: f32, side: f32, roll_dives: bool) -> Option<f32> {
    if side > half_width + 1.2 {
        return None;
    }
    if d < 4.0 {
        roll_dives.then_some(9.0)
    } else {
        Some(4.5)
    }
}

/// The interest of a vehicle `d` metres off (entry 5).
pub fn vehicle_interest(d: f32) -> f32 {
    3.0 / (d + 3.0)
}

/// The chase goal when the target drives off and the mind is on foot:
/// `drive` (9.6, 0.995) with a usable vehicle under 40 m, else `enter`
/// (9.5, 0.98).
pub fn chase(usable_within: Option<f32>, vehicle: u32) -> Goal {
    match usable_within {
        Some(d) if d < 40.0 => Goal::new(GoalKind::Drive, vehicle, 9.6, 0.995),
        _ => Goal::new(GoalKind::Enter, vehicle, 9.5, 0.98),
    }
}

/// The AI manager's budget: minds are stepped last to first; past a
/// tenth of the budget, a mind whose step would take the rest past it
/// (by the average cost) loses its sense and think flags; past the budget
/// all later minds do. A skipped mind keeps its `dt`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Budget {
    /// The budget, ms.
    pub budget: f32,
    /// The smoothed cost of a mind, ms.
    pub average: f32,
    spent: f32,
    left: usize,
    ran: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            budget: BUDGET_MS,
            average: 0.0,
            spent: 0.0,
            left: 0,
            ran: 0,
        }
    }
}

impl Budget {
    /// A new frame of `minds` minds.
    pub fn start(&mut self, minds: usize) {
        self.spent = 0.0;
        self.left = minds;
        self.ran = 0;
    }

    /// Whether the next mind senses and thinks now.
    pub fn may_run(&mut self) -> bool {
        let left = self.left;
        self.left = self.left.saturating_sub(1);
        if self.spent >= self.budget {
            return false;
        }
        !(self.spent >= self.budget * 0.1 && self.spent + left as f32 * self.average > self.budget)
    }

    /// A mind ran, taking `ms`.
    pub fn ran(&mut self, ms: f32) {
        self.spent += ms;
        self.ran += 1;
    }

    /// The frame is over: the average follows its cost a mind (smoothing
    /// invented: a quarter of the way each frame).
    pub fn end(&mut self) {
        if self.ran > 0 {
            let cost = self.spent / self.ran as f32;
            self.average += (cost - self.average) * 0.25;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(kind: GoalKind, target: u32, p: f32) -> Goal {
        Goal::new(kind, target, p, 1.0)
    }

    #[test]
    fn goals_rank_by_the_margin_and_four_at_most() {
        let mut l = Goals::default();
        l.post_idle(Vec3::ZERO, false);
        assert_eq!(l.top().unwrap().priority, IDLE);
        l.post(g(GoalKind::Attack, 1, 9.0), false).unwrap();
        // 9.4 does not beat 9 by 5%: behind it.
        l.post(g(GoalKind::Enter, 2, 9.4), false).unwrap();
        assert_eq!(l.top().unwrap().kind, GoalKind::Attack);
        l.post(g(GoalKind::Drive, 2, 9.6), false).unwrap();
        assert_eq!(l.top().unwrap().kind, GoalKind::Drive);
        assert_eq!(l.list.len(), 4);
        assert_eq!(
            l.post(g(GoalKind::MoveTo, 3, 0.01), false),
            Err(Refused::Full)
        );
        // Same kind and target replaces.
        l.post(g(GoalKind::Attack, 1, 1.0), false).unwrap();
        assert_eq!(
            l.list.iter().filter(|x| x.kind == GoalKind::Attack).count(),
            1
        );
    }

    #[test]
    fn goals_decay_drop_and_idle_comes_back() {
        let mut l = Goals::default();
        l.post(Goal::new(GoalKind::React, 0, 9.0, 0.5), false)
            .unwrap();
        assert!(!l.update(Vec3::ZERO, 0.1), "react stays on top");
        assert!(
            l.list.iter().any(|x| x.kind == GoalKind::Idle),
            "idle added under it"
        );
        for _ in 0..20 {
            l.update(Vec3::ZERO, 0.1);
        }
        assert!(l.list.iter().all(|x| x.kind != GoalKind::React));
        let idle = l.top().unwrap();
        assert_eq!((idle.kind, idle.priority), (GoalKind::Idle, IDLE_AGAIN));
        // 0.98 halves in about 34 updates.
        let mut x = 1.0f32;
        for _ in 0..34 {
            x *= 0.98;
        }
        assert!((x - 0.5).abs() < 0.01);
    }

    #[test]
    fn anchored_minds_refuse_moves_and_scripts_win_at_the_top() {
        let mut l = Goals::default();
        assert_eq!(
            l.post(g(GoalKind::TakeCover, 0, 8.0), true),
            Err(Refused::Anchored)
        );
        l.post(g(GoalKind::Attack, 1, 9.0), true).unwrap();
        let mut s = g(GoalKind::MoveTo, 0, MED_PRI);
        s.scripted = true;
        l.post(s, false).unwrap();
        assert_eq!(l.acting().unwrap().kind, GoalKind::Attack);
        s.priority = HI_PRI;
        l.post(s, false).unwrap();
        assert_eq!(l.acting().unwrap().kind, GoalKind::MoveTo);
        // Investigate near one done.
        l.investigated_at(Vec3::ZERO);
        let near = g(GoalKind::Investigate, 0, 5.0).at(Vec3::X * 5.0);
        assert_eq!(l.post(near, false), Err(Refused::Investigated));
    }

    #[test]
    fn heard_events_interest_by_distance() {
        let shot10 = heard_interest(Heard::Shot, 10.0, None);
        let impact2 = heard_interest(Heard::Impact, 2.0, None);
        assert!(
            (shot10 / impact2 - 0.625).abs() < 1e-4, // 200/200 against 32/20; the page's "1.8 times" does not follow from its formulas
            "{}",
            shot10 / impact2
        );
        assert!(heard_interest(Heard::Shot, 30.0, None) < 0.21);
        assert_eq!(heard_interest(Heard::Crash, 0.0, Some(-100.0)), -0.9);
        assert_eq!(rehandle(Heard::Impact), 0.6);
        assert_eq!(rehandle(Heard::ObjectEvent), 4.0);
    }

    #[test]
    fn vehicles_scans_and_chases() {
        // 30 m off, coming straight at him at 15 m/s.
        let rel = Vec3::new(0.0, 0.0, 30.0);
        let u = step_aside(rel, Vec3::new(0.0, 0.0, -15.0), false).unwrap();
        assert!((u - 7.0 * (1.0 - 25.0 / 250.0)).abs() < 1e-4);
        assert!(step_aside(rel, Vec3::new(15.0, 0.0, 0.0), false).is_none());
        assert_eq!(step_aside(Vec3::X * 5.0, Vec3::ZERO, false), Some(9.8));
        assert_eq!(dive(3.0, 1.0, 0.5, true), Some(9.0));
        assert_eq!(dive(3.0, 1.0, 0.5, false), None);
        assert_eq!(dive(8.0, 1.0, 0.5, true), Some(4.5));
        assert_eq!(dive(8.0, 1.0, 3.0, true), None);
        assert!((scan_priority(0.0) - 0.4).abs() < 1e-6);
        assert_eq!(chase(Some(20.0), 5).kind, GoalKind::Drive);
        assert_eq!(chase(None, 5).priority, 9.5);
        let mut l = Goals::default();
        assert!(l.scan(Vec3::X, 10.0));
        assert!(!l.scan(Vec3::X, 10.0), "once per 10 s");
        l.update(Vec3::ZERO, 10.0);
        assert!(l.scan(Vec3::Y, 10.0));
    }

    #[test]
    fn the_budget_skips_minds_past_4_ms() {
        let mut b = Budget {
            average: 1.0,
            ..Budget::default()
        };
        b.start(10);
        let mut ran = 0;
        for _ in 0..10 {
            if b.may_run() {
                b.ran(1.0);
                ran += 1;
            }
        }
        b.end();
        assert!((1..=4).contains(&ran), "{ran}");
    }
}
