//! The goals the scripts give an AI: a queue of up to [`MOST`], the first
//! of which it carries out.
//!
//! From the 360 code:
//!
//! - A scripted goal goes to the end of its AI's queue and gets an id,
//!   counted from 1 (0x822CEF18); with 16 there already it is not taken,
//!   and the id is -1. The scripts keep the id (`Ai.Goal`'s answer) to
//!   take the goal back.
//! - The front one is planned and carried out. When it ends, done or
//!   failed, or cannot be planned at all, it leaves the queue and the next
//!   is planned; a failure takes none of the others with it (0x822D05C8,
//!   0x822D0860 → 0x822CF1A0).
//! - Its callback hears 1 for done and 0 for the rest. It is put on the
//!   script system's list of calls to make rather than called there
//!   (0x82309000's last argument), so it runs after the goal has left.
//! - `Force = true` first empties the queue: no callback hears of it, and
//!   ids start from 1 again (0x8230FFB8 → 0x822CEE48). So does
//!   `Ai.RemoveGoal` with `Handle` 0; with an id it takes that goal back,
//!   as silently, and the next is planned if that was the front one
//!   (0x822F9188 → 0x822CF020).
//! - An AI anchored to its spot (a radius of 0 up to [`ANCHORED`],
//!   0x822D66A8) takes no goal to go anywhere ([`moves`]): the callback
//!   hears 0 and the id is 0 (0x822D0258).
//! - An `Idle` is never done, so what is behind it waits until it is taken
//!   back. A helicopter's is done once a deployment from it is over
//!   (0x822AF0E0): [`ScriptWorld::deployed`].
//!
//! Inferred: an AI dead or gone has no goals left, and none of their
//! callbacks is called.
//!
//! Ours: the player keeps only her last goal (the 360 gives her none, as
//! she is no AI); `Ai.DefaultGoal` and the AI's own goals are not weighed
//! against these here (the 360 carries out whichever has the higher
//! priority, and keeps the scripted one waiting meanwhile).

use std::collections::{HashMap, VecDeque};

use mlua::{Function, Table, Value};

use crate::api::{Command, ScriptWorld};

/// The most goals an AI's queue holds (0x822CEF18).
pub const MOST: usize = 16;
/// An AI anchored within this far of its spot, metres, goes nowhere
/// (0x820B7A44).
pub const ANCHORED: f32 = 1.0e-4;

/// A goal's callback and the data it is given first.
pub(crate) type Callback = (Function, Option<Table>);

/// A goal as the scripts gave it.
#[derive(Debug)]
pub(crate) struct Goal {
    /// What carrying it out has the game do.
    pub command: Command,
    pub callback: Option<Callback>,
    /// A helicopter on it keeps its rotor turning (`MaintainRotorSpeed`).
    pub keep_rotor: bool,
}

#[derive(Debug, Default)]
struct Queue {
    goals: VecDeque<(i32, Goal)>,
    /// The last id given out.
    last: i32,
}

/// Every AI's goals, by who has them.
#[derive(Debug, Default)]
pub(crate) struct GoalQueues {
    by: HashMap<u32, Queue>,
    /// How near its spot each AI is anchored (`Ai.Anchor`).
    anchors: HashMap<u32, f32>,
}

/// Whether goal `name` has its AI go somewhere, so that one anchored to
/// its spot does not take it: the kinds 0x822D0258 names, as far as their
/// script names are known.
fn moves(command: &Command) -> bool {
    use crate::ai_order::Order;
    match command {
        Command::Goal { goal, .. } => ["MoveTo", "MoveToPos", "PathMove", "Follow"]
            .iter()
            .any(|n| goal.eq_ignore_ascii_case(n)),
        Command::Order { order, .. } => *order == Order::MoveWithinBoundary,
        _ => false,
    }
}

fn idles(command: &Command) -> bool {
    matches!(command, Command::Goal { goal, .. } if goal.eq_ignore_ascii_case("Idle"))
}

impl ScriptWorld {
    /// The scripts give `guid` a goal: its id, -1 when the queue is full,
    /// 0 when it is anchored and the goal would have it move.
    pub(crate) fn post_goal(&mut self, guid: u32, goal: Goal, force: bool) -> i32 {
        self.forget_the_dead();
        if force {
            self.force_goals(guid);
        }
        if guid == crate::mission::PLAYER {
            self.goals.by.remove(&guid);
        }
        let held = |r: &f32| (0.0..=ANCHORED).contains(r);
        if self.goals.anchors.get(&guid).is_some_and(held) && moves(&goal.command) {
            if let Some((f, data)) = goal.callback {
                self.goal_calls.push((guid, (f, data), false));
            }
            return 0;
        }
        let queue = self.goals.by.entry(guid).or_default();
        if queue.goals.len() >= MOST {
            return -1;
        }
        queue.last += 1;
        let id = queue.last;
        queue.goals.push_back((id, goal));
        if queue.goals.len() == 1 {
            self.start_goal(guid);
        }
        id
    }

    /// Has the game carry out `guid`'s front goal.
    fn start_goal(&mut self, guid: u32) {
        let front = self.goals.by.get(&guid).and_then(|q| q.goals.front());
        let Some((_, goal)) = front else { return };
        let (command, keep) = (goal.command.clone(), goal.keep_rotor);
        self.rotor(guid, keep);
        self.commands.push(command);
    }

    /// Empties `guid`'s queue, its callbacks unheard: whether it held any.
    fn drop_goals(&mut self, guid: u32) -> bool {
        self.goals
            .by
            .remove(&guid)
            .is_some_and(|q| !q.goals.is_empty())
    }

    /// A goal's `Force`: `guid` leaves what it was on.
    pub(crate) fn force_goals(&mut self, guid: u32) {
        if self.drop_goals(guid) {
            self.commands.push(Command::ClearGoals { guid });
        }
    }

    /// `Ai.RemoveGoal` with `Handle` 0, and a squad's `ClearCommands`.
    pub(crate) fn clear_goals(&mut self, guid: u32) {
        self.drop_goals(guid);
        self.commands.push(Command::ClearGoals { guid });
    }

    /// Takes back `guid`'s goal `id`: whether it had it.
    pub(crate) fn take_back_goal(&mut self, guid: u32, id: i32) -> bool {
        let Some(queue) = self.goals.by.get_mut(&guid) else {
            return false;
        };
        let Some(i) = queue.goals.iter().position(|(g, _)| *g == id) else {
            return false;
        };
        queue.goals.remove(i);
        if i == 0 {
            self.commands.push(Command::ClearGoals { guid });
            self.start_goal(guid);
        }
        true
    }

    /// `guid`'s front goal is over: it leaves the queue, the next one is
    /// started, and the callback is the caller's to call.
    pub(crate) fn pop_goal(&mut self, guid: u32) -> Option<Callback> {
        self.forget_the_dead();
        let (_, goal) = self.goals.by.get_mut(&guid)?.goals.pop_front()?;
        self.start_goal(guid);
        goal.callback
    }

    /// A deployment from the vehicle `driver` drives is over: an `Idle` of
    /// theirs is done with it.
    pub(crate) fn deployed(&mut self, driver: u32) {
        let front = self.goals.by.get(&driver).and_then(|q| q.goals.front());
        if front.is_some_and(|(_, g)| idles(&g.command))
            && let Some(callback) = self.pop_goal(driver)
        {
            self.goal_calls.push((driver, callback, true));
        }
    }

    /// `Ai.Anchor`: `guid` keeps within `radius` of its spot.
    pub(crate) fn anchor_goals(&mut self, guid: u32, radius: f32) {
        self.goals.anchors.insert(guid, radius);
    }

    /// Goals of those the scripts' world has dead go.
    fn forget_the_dead(&mut self) {
        let objects = &self.objects;
        self.goals
            .by
            .retain(|g, _| objects.get(g).is_none_or(|o| o.alive));
    }

    /// `guid` is no more: so are its goals.
    pub(crate) fn no_goals(&mut self, guid: u32) {
        self.goals.by.remove(&guid);
        self.goals.anchors.remove(&guid);
    }

    /// None of them has any goals: the AIs are all made anew. The game is
    /// told of each that had one, or what it was carrying out would go on.
    pub(crate) fn reset_goals(&mut self) {
        let had = self.goals.by.iter().filter(|(_, q)| !q.goals.is_empty());
        let mut who: Vec<u32> = had.map(|(guid, _)| *guid).collect();
        who.sort_unstable();
        for guid in who {
            self.commands.push(Command::ClearGoals { guid });
        }
        self.goals = GoalQueues::default();
        self.goal_calls.clear();
    }

    /// Whether `guid`'s helicopter is to keep its rotor turning while it
    /// idles, told to the game only when it is set or was.
    pub(crate) fn rotor(&mut self, guid: u32, keep: bool) {
        let was = if keep {
            !self.rotor_kept.insert(guid)
        } else {
            self.rotor_kept.remove(&guid)
        };
        if keep || was {
            self.commands.push(Command::KeepRotor { guid, keep });
        }
    }
}

/// The goal table `t`'s `Callback` with its `CallbackData`.
pub(crate) fn callback(t: &Table) -> mlua::Result<Option<Callback>> {
    Ok(match t.raw_get::<Value>("Callback")? {
        Value::Function(f) => Some((f, t.raw_get::<Option<Table>>("CallbackData")?)),
        _ => None,
    })
}

/// Whether the table `t` has `field` true.
pub(crate) fn flag(t: &Table, field: &str) -> mlua::Result<bool> {
    Ok(matches!(t.raw_get::<Value>(field)?, Value::Boolean(true)))
}
