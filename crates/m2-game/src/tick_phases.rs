//! Where a scripts' tick ([`crate::mission::Mission::tick`]) spends its
//! time, by phase: kept per thread, summed by name, for the game to read
//! and report with its own timers ([`take`]).

use std::cell::RefCell;
use std::time::{Duration, Instant};

thread_local! {
    static SPENT: RefCell<Vec<(&'static str, Duration)>> = const { RefCell::new(Vec::new()) };
}

/// Adds `took` to phase `name`.
pub fn add(name: &'static str, took: Duration) {
    SPENT.with(|s| {
        let mut s = s.borrow_mut();
        match s.iter_mut().find(|(n, _)| *n == name) {
            Some((_, t)) => *t += took,
            None => s.push((name, took)),
        }
    });
}

/// The phases' times since last asked, in the order first seen.
pub fn take() -> Vec<(&'static str, Duration)> {
    SPENT.with(|s| std::mem::take(&mut *s.borrow_mut()))
}

/// Marks a tick's phases one after another: each [`mark`](Self::mark)
/// adds the time since the last to the phase it names.
#[derive(Debug)]
pub struct Lap(Instant);

impl Lap {
    pub fn start() -> Self {
        Self(Instant::now())
    }

    pub fn mark(&mut self, name: &'static str) {
        let now = Instant::now();
        add(name, now - self.0);
        self.0 = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phases_sum_by_name_and_are_taken_once() {
        let _ = take();
        add("a", Duration::from_millis(2));
        add("b", Duration::from_millis(1));
        add("a", Duration::from_millis(3));
        assert_eq!(
            take(),
            [
                ("a", Duration::from_millis(5)),
                ("b", Duration::from_millis(1))
            ]
        );
        assert!(take().is_empty());
    }
}
