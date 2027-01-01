//! Where play's time goes, for the `pace:` lines: parts of a frame are
//! timed by name ([`time`]) and summed until taken ([`take`]). Playtest 7
//! ran at 1 fps and its log could say only that, not why.
//!
//! Spans may nest (the game's tick holds its props' update): each sums
//! its own time, so the parts don't add up to the whole.

use std::cell::RefCell;
use std::time::{Duration, Instant};

thread_local! {
    static SPENT: RefCell<Vec<(&'static str, Duration)>> = const { RefCell::new(Vec::new()) };
    /// The same, since the frame began ([`take_frame`]): what a hitch's
    /// frame spent its time on.
    static FRAME: RefCell<Vec<(&'static str, Duration)>> = const { RefCell::new(Vec::new()) };
    /// Frames drawn and their draws, since last taken ([`take_draws`]).
    static DRAWS: std::cell::Cell<(u64, u64)> = const { std::cell::Cell::new((0, 0)) };
}

/// A frame was drawn with `draws` draws.
pub fn drawn(draws: usize) {
    let (frames, all) = DRAWS.get();
    DRAWS.set((frames + 1, all + draws as u64));
}

/// The draws a frame since last taken, on average.
pub fn take_draws() -> u64 {
    let (frames, all) = DRAWS.take();
    all / frames.max(1)
}

/// Starts the Tracy client, so a profiler can connect: with the `tracy`
/// feature only (see docs/profiling.md), and nothing without it.
pub fn start_profiler() {
    #[cfg(feature = "tracy")]
    tracy_client::Client::start();
}

/// A frame begins: Tracy's frame mark, with the `tracy` feature.
pub fn frame_mark() {
    #[cfg(feature = "tracy")]
    if let Some(client) = tracy_client::Client::running() {
        client.frame_mark();
    }
}

/// A Tracy zone named as the span is, open until dropped.
#[cfg(feature = "tracy")]
fn zone(name: &'static str) -> Option<tracy_client::Span> {
    tracy_client::Client::running().map(|client| client.span_alloc(Some(name), "", file!(), 0, 0))
}

/// The time the spans go by. Tests may stop it ([`FakeClock`]).
fn now() -> Instant {
    #[cfg(test)]
    if let Some(now) = FakeClock::read() {
        return now;
    }
    Instant::now()
}

/// Runs `f`, adding the time it took to `name`'s. With the `tracy`
/// feature the run is a Tracy zone of the same name too.
pub fn time<T>(name: &'static str, f: impl FnOnce() -> T) -> T {
    #[cfg(feature = "tracy")]
    let _zone = zone(name);
    let started = now();
    let out = f();
    add(name, now() - started);
    out
}

/// Adds `took` to `name`'s time.
pub fn add(name: &'static str, took: Duration) {
    let sum = |spent: &mut Vec<(&'static str, Duration)>| match spent
        .iter_mut()
        .find(|(n, _)| *n == name)
    {
        Some((_, t)) => *t += took,
        None => spent.push((name, took)),
    };
    SPENT.with_borrow_mut(sum);
    FRAME.with_borrow_mut(sum);
}

/// Times a run of code in sections: each [`mark`](Self::mark) adds the
/// time since the last (or since [`new`](Self::new)) to its name's.
#[derive(Debug)]
pub struct Lap(Instant);

impl Lap {
    pub fn new() -> Self {
        Self(now())
    }

    /// Ends the section `name` and starts the next.
    pub fn mark(&mut self, name: &'static str) {
        let now = now();
        add(name, now - self.0);
        self.0 = now;
    }
}

impl Default for Lap {
    fn default() -> Self {
        Self::new()
    }
}

/// Tests: this thread's spans go by a clock that stands still but for what
/// the test lets pass, until this is dropped.
#[cfg(test)]
pub struct FakeClock;

#[cfg(test)]
thread_local! {
    /// The time it shows, and how much passes at each reading.
    static FAKE: std::cell::Cell<Option<(Instant, Duration)>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
impl FakeClock {
    /// Stops the clock; `each` passes whenever it is read.
    pub fn stop(each: Duration) -> Self {
        FAKE.set(Some((Instant::now(), each)));
        Self
    }

    /// Lets `time` pass, as slow work would.
    pub fn pass(time: Duration) {
        FAKE.set(FAKE.get().map(|(now, each)| (now + time, each)));
    }

    fn read() -> Option<Instant> {
        let (now, each) = FAKE.get()?;
        FAKE.set(Some((now + each, each)));
        Some(now)
    }
}

#[cfg(test)]
impl Drop for FakeClock {
    fn drop(&mut self) {
        FAKE.set(None);
    }
}

/// The times summed since last taken, longest first.
pub fn take() -> Vec<(&'static str, Duration)> {
    let mut spent = SPENT.with_borrow_mut(std::mem::take);
    spent.sort_by_key(|s| std::cmp::Reverse(s.1));
    spent
}

/// The times summed since last taken by this (each frame), longest first.
pub fn take_frame() -> Vec<(&'static str, Duration)> {
    let mut spent = FRAME.with_borrow_mut(std::mem::take);
    spent.sort_by_key(|s| std::cmp::Reverse(s.1));
    spent
}

/// `spent` over `span` seconds, as a log line's tail: each part's
/// milliseconds a second, the longest `most`.
pub fn describe(spent: &[(&'static str, Duration)], span: f32, most: usize) -> String {
    spent
        .iter()
        .take(most)
        .map(|(n, t)| format!("{n} {:.0}", t.as_secs_f32() * 1000.0 / span.max(1e-3)))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_sum_by_name_longest_first() {
        let _ = take();
        let _ = take_frame();
        add("a", Duration::from_millis(10));
        add("b", Duration::from_millis(30));
        add("a", Duration::from_millis(5));
        let spent = take();
        assert_eq!(
            spent,
            [
                ("b", Duration::from_millis(30)),
                ("a", Duration::from_millis(15))
            ]
        );
        assert!(take().is_empty());
        assert_eq!(take_frame()[0], ("b", Duration::from_millis(30)));
        assert!(take_frame().is_empty());
        assert_eq!(describe(&spent, 2.0, 1), "b 15");
    }
}
