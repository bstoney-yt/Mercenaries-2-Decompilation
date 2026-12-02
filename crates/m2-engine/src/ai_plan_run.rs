//! Running a plan: the 360's plan runtime (`docs/fidelity/ai-planner.md`).
//!
//! From the 360 code:
//!
//! - Each think, `Mind_CheckPlan` (0x822D94D8) first asks the abort test of
//!   the current step and of every step after it; any "yes" ends the plan
//!   as a failure.
//! - Otherwise `Plan_Step` (0x822EA668) runs the step: a step not yet
//!   started has its start callback run first; then its think, which
//!   reports 2 (running), 3 (done) or 4 (failed); on 3 or 4 its end
//!   callback runs; on 3 the plan moves to the next step, and done on the
//!   last step ends the plan as a success.
//! - `Mind_EndPlan` (0x822D95F0) frees the plan; the next think finds none
//!   and plans again for whatever goal is on top (`Mind_Plan` 0x822D90D8).
//!
//! The callbacks themselves are the caller's ([`Callbacks`]): the tasks'
//! work lives where the people are.

use crate::ai_plan::Task;

/// What a step's think reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// 2.
    Running,
    /// 3.
    Done,
    /// 4.
    Failed,
}

/// How a plan ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    Success,
    Failure,
    /// An abort test said yes (a failure, told apart for the log).
    Aborted,
}

/// The four callbacks of the tasks, by task.
pub trait Callbacks {
    /// The task's abort test (none: never).
    fn abort(&mut self, _task: &Task) -> bool {
        false
    }
    /// Its start (none: nothing to set up).
    fn start(&mut self, _task: &Task) {}
    /// Its think.
    fn think(&mut self, task: &Task) -> Status;
    /// Its end (none: nothing to tidy).
    fn end(&mut self, _task: &Task, _status: Status) {}
}

/// A plan being run: its steps, the current one, and whether it started.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanRun {
    pub steps: Vec<&'static Task>,
    pub current: usize,
    started: bool,
}

impl PlanRun {
    pub fn new(steps: Vec<&'static Task>) -> Self {
        Self {
            steps,
            current: 0,
            started: false,
        }
    }

    /// The step running.
    pub fn step(&self) -> Option<&'static Task> {
        self.steps.get(self.current).copied()
    }

    /// One think; `Some` once the plan has ended.
    pub fn think(&mut self, cb: &mut impl Callbacks) -> Option<Ended> {
        if self.steps[self.current..].iter().any(|t| cb.abort(t)) {
            if self.started
                && let Some(t) = self.step()
            {
                cb.end(t, Status::Failed);
            }
            return Some(Ended::Aborted);
        }
        let task = self.step()?;
        if !self.started {
            cb.start(task);
            self.started = true;
        }
        match cb.think(task) {
            Status::Running => None,
            Status::Failed => {
                cb.end(task, Status::Failed);
                Some(Ended::Failure)
            }
            Status::Done => {
                cb.end(task, Status::Done);
                self.current += 1;
                self.started = false;
                (self.current >= self.steps.len()).then_some(Ended::Success)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai_plan::{State, plan, task};

    struct Log {
        calls: Vec<String>,
        thinks: u32,
        abort: Option<&'static str>,
    }

    impl Callbacks for Log {
        fn abort(&mut self, task: &Task) -> bool {
            self.abort == Some(task.name)
        }
        fn start(&mut self, task: &Task) {
            self.calls.push(format!("start {}", task.name));
        }
        fn think(&mut self, task: &Task) -> Status {
            self.thinks += 1;
            self.calls.push(format!("think {}", task.name));
            if self.thinks.is_multiple_of(2) {
                Status::Done
            } else {
                Status::Running
            }
        }
        fn end(&mut self, task: &Task, status: Status) {
            self.calls.push(format!("end {} {status:?}", task.name));
        }
    }

    // On foot, standing, a vehicle to board (47) and a target getting
    // away (44, 58): the cheapest chain to a fight (35) runs to the
    // vehicle, stops, boards it and pursues.
    #[test]
    fn the_chase_plans_run_stop_board_pursue() {
        let now = State::default()
            .with(5, true)
            .with(1, true)
            .with(47, true)
            .with(44, true)
            .with(58, true)
            .with(6, false)
            .with(7, false)
            .with(8, false)
            .with(9, false)
            .with(10, false)
            .with(25, false)
            .with(21, true);
        let goal = State::default().with(35, true);
        let (steps, _) = plan(now, goal).expect("a plan");
        let names: Vec<_> = steps.iter().map(|t| t.name).collect();
        assert!(names.contains(&"HumanBoard"), "{names:?}");
        assert_eq!(names.last(), Some(&"CarPursue"), "{names:?}");
    }

    #[test]
    fn a_plan_starts_thinks_ends_and_advances() {
        let steps = vec![task("HumanRun").unwrap(), task("HumanStop").unwrap()];
        let mut run = PlanRun::new(steps);
        let mut log = Log {
            calls: Vec::new(),
            thinks: 0,
            abort: None,
        };
        let mut ended = None;
        for _ in 0..4 {
            ended = run.think(&mut log);
        }
        assert_eq!(ended, Some(Ended::Success));
        assert_eq!(
            log.calls,
            [
                "start HumanRun",
                "think HumanRun",
                "think HumanRun",
                "end HumanRun Done",
                "start HumanStop",
                "think HumanStop",
                "think HumanStop",
                "end HumanStop Done"
            ]
        );
    }

    #[test]
    fn a_later_steps_abort_test_ends_the_plan() {
        let steps = vec![task("HumanRun").unwrap(), task("HumanBoard").unwrap()];
        let mut run = PlanRun::new(steps);
        let mut log = Log {
            calls: Vec::new(),
            thinks: 0,
            abort: Some("HumanBoard"),
        };
        assert_eq!(run.think(&mut log), Some(Ended::Aborted));
        assert!(log.calls.is_empty(), "nothing ran: {:?}", log.calls);
    }
}
