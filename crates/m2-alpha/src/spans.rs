//! Where play's time goes, for the `pace:` lines: parts of a frame are
//! timed by name ([`time`]) and summed until taken ([`take`]). Playtest 7
//! ran at 1 fps and its log could say only that, not why.
//!
//! Spans may nest (the game's tick holds its props' update): each sums
//! its own time, so the parts don't add up to the whole.

use std::cell::RefCell;
use std::io::Write;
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

/// Runs `f`, adding the time it took to `name`'s. With the `tracy`
/// feature the run is a Tracy zone of the same name too.
pub fn time<T>(name: &'static str, f: impl FnOnce() -> T) -> T {
    #[cfg(feature = "tracy")]
    let _zone = zone(name);
    let started = Instant::now();
    let out = f();
    add(name, started.elapsed());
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
        Self(Instant::now())
    }

    /// Ends the section `name` and starts the next.
    pub fn mark(&mut self, name: &'static str) {
        let now = Instant::now();
        add(name, now - self.0);
        self.0 = now;
    }
}

impl Default for Lap {
    fn default() -> Self {
        Self::new()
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

/// Logs a line as `eprintln!` does, but in one write. `eprintln!` writes
/// each piece between its values on its own, as standard error keeps
/// nothing back: once finding what a blast reaches was cheaper, 31 of the
/// 37 ms of a step 30 bombs went off in were the lines for what broke
/// (#1759, a made-up city of 4,000 props, to a file). For lines that come
/// many to a step.
macro_rules! say {
    ($($line:tt)*) => {
        $crate::spans::write_line(format_args!($($line)*))
    };
}
pub(crate) use say;

/// Writes [`say!`]'s `line`.
pub fn write_line(line: std::fmt::Arguments<'_>) {
    let line = format!("{line}\n");
    let _ = Log.write_all(line.as_bytes());
}

/// Standard error, what each write holds written at once.
struct Log;

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        #[cfg(test)]
        WRITES.set(WRITES.get() + 1);
        eprint!("{}", String::from_utf8_lossy(bytes));
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
thread_local! {
    /// Tests: the writes [`say!`]'s lines have taken.
    pub static WRITES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_said_is_one_write() {
        let before = WRITES.get();
        say!("{} of {}, {:.1}", 1, 2, 3.0);
        assert_eq!(WRITES.get() - before, 1);
        // Written as `eprintln!` writes, the same line takes many.
        let _ = writeln!(Log, "{} of {}, {:.1}", 1, 2, 3.0);
        assert!(WRITES.get() - before > 4);
    }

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
