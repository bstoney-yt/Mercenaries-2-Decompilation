//! The log (standard error) written in batches when it goes to a file.
//!
//! Rust's standard error is unbuffered: each piece of an `eprintln!` is a
//! write of its own. To a file that is slow, and to one on a network
//! share very slow: measured on the dev machine, a line of the `anim:`
//! kind took 5.2 ms to a local file and 68 ms to the NAS, and an autoplay
//! run writes about 950 of them in a busy minute, inside the game's tick.
//!
//! So when standard error is not a console, [`start`] puts a pipe in its
//! place and a thread writes what comes through to the file, as much at
//! a time as has gathered. [`finish`] puts the file back and waits for
//! the rest to be written, but not for a log that takes nothing any more
//! ([`STALLED`]); a panic does the same before the process ends
//! (`keep_crash_reports`). A process killed from outside loses what was
//! still in the pipe (4 KB at most).
//!
//! A windowed build (`--features windowed`, no console) started from a
//! shortcut or Explorer has no standard error at all; then [`start`]
//! opens `last-run.log` itself (beside the settings file or the exe,
//! where the launcher's `2> last-run.log` put it) and sends standard
//! error and standard output there through the same pipe. A run whose
//! standard error is already a file or a pipe (the dev scripts' own
//! redirects) is written where it was, as before.
//!
//! Invented: nothing here is the original game's.

use std::io::{Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

/// The log a windowed build writes when started without one.
#[cfg(windows)]
const LOG_FILE: &str = "last-run.log";

/// How long [`finish`] waits while the log takes nothing before it leaves
/// the rest unwritten: a standard error that is a pipe nobody reads, or a
/// file on a share that is gone, blocks a write for good, and the game's
/// end with it. The slowest line measured (above) took 68 ms.
#[cfg_attr(not(windows), allow(dead_code))]
const STALLED: Duration = Duration::from_secs(5);

/// Copies `from` to `to` until `from` ends, each read's worth in one
/// write, counted in `written`.
#[cfg_attr(not(windows), allow(dead_code))]
fn pump(mut from: impl Read, mut to: impl Write, written: &AtomicU64) {
    let mut buffer = vec![0u8; 1 << 16];
    loop {
        match from.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                // A log that can't be written is lost; the game goes on.
                let _ = to.write_all(&buffer[..n]);
                written.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    let _ = to.flush();
}

/// Waits for the log thread, which holds the other end of `ending`, for as
/// long as it goes on writing; false once it has written nothing for
/// `stalled`.
#[cfg_attr(not(windows), allow(dead_code))]
fn written_out(ending: &Receiver<()>, written: &AtomicU64, stalled: Duration) -> bool {
    written_out_by(|time| ending.recv_timeout(time), written, stalled)
}

/// As [`written_out`], `wait` waiting that long at most for the thread's
/// end: a test's passes the time itself.
#[cfg_attr(not(windows), allow(dead_code))]
fn written_out_by(
    mut wait: impl FnMut(Duration) -> Result<(), RecvTimeoutError>,
    written: &AtomicU64,
    stalled: Duration,
) -> bool {
    let mut last = written.load(Ordering::Relaxed);
    while wait(stalled) == Err(RecvTimeoutError::Timeout) {
        let now = written.load(Ordering::Relaxed);
        if now == last {
            return false;
        }
        last = now;
    }
    true
}

#[cfg(windows)]
mod piped {
    use std::io::IsTerminal;
    use std::os::windows::io::{AsHandle, OwnedHandle};
    use std::sync::atomic::AtomicU64;
    use std::sync::mpsc::{Receiver, channel};
    use std::sync::{Arc, Mutex};

    /// The pipe's writing end (the standard error while this stands), the
    /// file it stood in for, and the thread writing to that: how many
    /// writes it has made, and what closes as it ends.
    struct Piped {
        writer: OwnedHandle,
        original: OwnedHandle,
        written: Arc<AtomicU64>,
        ending: Receiver<()>,
    }

    static PIPED: Mutex<Option<Piped>> = Mutex::new(None);

    /// The log file this process opened itself, when it had no standard
    /// error.
    static OWN_FILE: Mutex<Option<std::path::PathBuf>> = Mutex::new(None);

    pub fn own_file() -> Option<std::path::PathBuf> {
        OWN_FILE.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn start() -> std::io::Result<()> {
        let stderr = std::io::stderr();
        if stderr.is_terminal() {
            return Ok(());
        }
        let mut piped = PIPED.lock().unwrap_or_else(|e| e.into_inner());
        if piped.is_some() {
            return Ok(());
        }
        let missing = m2_sys::stdio::is_missing(stderr.as_handle());
        let original = if missing {
            let path = crate::config::Config::file_beside(super::LOG_FILE);
            let file = std::fs::File::create(&path)?;
            *OWN_FILE.lock().unwrap_or_else(|e| e.into_inner()) = Some(path);
            OwnedHandle::from(file)
        } else {
            stderr.as_handle().try_clone_to_owned()?
        };
        let sink = std::fs::File::from(original.try_clone()?);
        let (reader, writer) = std::io::pipe()?;
        let writer = OwnedHandle::from(writer);
        let written = Arc::new(AtomicU64::new(0));
        let theirs = written.clone();
        let (ends, ending) = channel();
        std::thread::Builder::new()
            .name("log".into())
            .spawn(move || {
                let _ends: std::sync::mpsc::Sender<()> = ends;
                super::pump(reader, sink, &theirs);
            })?;
        m2_sys::stdio::set_stderr(&writer)?;
        // Without a console the standard output is missing too: what the
        // game prints goes to the same log.
        if missing && m2_sys::stdio::is_missing(std::io::stdout().as_handle()) {
            m2_sys::stdio::set_stdout(&writer)?;
        }
        *piped = Some(Piped {
            writer,
            original,
            written,
            ending,
        });
        Ok(())
    }

    pub fn finish() {
        let taken = PIPED.lock().unwrap_or_else(|e| e.into_inner()).take();
        let Some(p) = taken else {
            return;
        };
        if m2_sys::stdio::set_stderr(&p.original).is_ok() {
            // The standard error from here on: never closed.
            std::mem::forget(p.original);
        }
        // The pipe's only writing end: the thread reads to its end.
        drop(p.writer);
        // Nothing is said when it gives up: standard error is the log that
        // takes nothing.
        super::written_out(&p.ending, &p.written, super::STALLED);
    }
}

/// Starts batching the log, when standard error is a file or a pipe (not
/// a console); when it is missing (a windowed build started plainly),
/// opens `last-run.log` for it first. Only on Windows; elsewhere, and
/// when it can't be set up, the log is written as before.
pub fn start() {
    #[cfg(windows)]
    let _ = piped::start();
}

/// The log file [`start`] opened itself, if it did: where to send the
/// player when the game can't start.
pub fn own_file() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    return piped::own_file();
    #[cfg(not(windows))]
    None
}

/// Writes out what is left of the log and puts standard error back,
/// giving up on a log that takes nothing for [`STALLED`].
/// Safe to call twice, or without [`start`].
pub fn finish() {
    #[cfg(windows)]
    piped::finish();
}

/// Ends the process with `code` once the log's last lines are out: the
/// standard output flushed and [`finish`] done. Use this, never
/// `std::process::exit` (which skips both): with standard error piped to
/// a file, a check that exited straight after its `PASS`/`FAIL` lines
/// lost them all (`--ragdoll-check`, `--binocular-check`) or their tail
/// (`--camera-check`). Clippy holds the crate to it (`clippy.toml`).
#[allow(clippy::disallowed_methods)]
pub fn exit(code: i32) -> ! {
    let _ = std::io::stdout().flush();
    finish();
    std::process::exit(code)
}

/// Lines [`check`] writes before its result.
pub const CHECK_LINES: u32 = 5;

/// `--log-check`: [`CHECK_LINES`] numbered lines and `log-check: RESULT
/// PASS` to standard error, then [`exit`] at once, as a short check ends
/// (`--ragdoll-check`): all of it must be in the log (the integration
/// test `check_output` reads it). Measured: exiting this way without
/// [`finish`], 6 runs in 6 wrote nothing at all, to a file or a pipe (the
/// log thread had not read yet); with it, 6 in 6 wrote all 6 lines.
pub fn check() -> ! {
    for i in 0..CHECK_LINES {
        eprintln!("log-check: line {i}");
    }
    eprintln!("log-check: RESULT PASS");
    exit(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A reader that hands out its bytes a few at a time, as a pipe does.
    struct Trickle<'a>(&'a [u8]);

    impl Read for Trickle<'_> {
        fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
            let n = self.0.len().min(7).min(into.len());
            into[..n].copy_from_slice(&self.0[..n]);
            self.0 = &self.0[n..];
            Ok(n)
        }
    }

    #[test]
    fn pump_copies_everything_in_order() {
        let text: Vec<u8> = (0..1000u32)
            .flat_map(|i| format!("line {i}\n").into_bytes())
            .collect();
        let mut out = Vec::new();
        let written = AtomicU64::new(0);
        pump(Trickle(&text), &mut out, &written);
        assert_eq!(out, text);
        assert_eq!(written.into_inner(), text.len().div_ceil(7) as u64);
    }

    #[test]
    fn a_log_still_being_written_is_waited_for_and_a_stalled_one_is_not() {
        let ms = Duration::from_millis;
        // A log on a clock of the test's own: a write every 100 ms, `writes`
        // of them, after which its thread ends or stands still. Gives
        // whether it was written out, the writes made and the time waited.
        let log = |writes: u32, ends: bool| {
            let written = AtomicU64::new(0);
            let mut time = Duration::ZERO;
            let out = written_out_by(
                |wait| {
                    assert!(time < ms(10_000), "waits for a stalled log for good");
                    let until = time + wait;
                    let over = ms(100) * writes;
                    let made = until.min(over).as_millis() / 100;
                    written.store(made as u64, Ordering::Relaxed);
                    if ends && over <= until {
                        time = over;
                        return Err(RecvTimeoutError::Disconnected);
                    }
                    time = until;
                    Err(RecvTimeoutError::Timeout)
                },
                &written,
                ms(400),
            );
            (out, written.into_inner(), time)
        };
        // Longer in all than the 400 ms without a write that are a stall.
        assert_eq!(log(18, true), (true, 18, ms(1800)));
        // The same, but its last write is never followed by an end: given
        // up on after the first 400 ms without one.
        assert_eq!(log(18, false), (false, 18, ms(2400)));
        // One that never writes.
        assert_eq!(log(0, false), (false, 0, ms(400)));

        // By the system's clock: a thread that ended, however long the wait
        // may be, and one that never writes nor ends.
        let written = AtomicU64::new(0);
        let (ends, ending) = std::sync::mpsc::channel::<()>();
        drop(ends);
        assert!(written_out(&ending, &written, ms(60_000)));
        let (_ends, ending) = std::sync::mpsc::channel::<()>();
        let began = std::time::Instant::now();
        assert!(!written_out(&ending, &written, ms(50)));
        // Not before its limit; how long after is the machine's affair.
        assert!(began.elapsed() >= ms(50), "gave up at once");
    }

    #[test]
    fn finish_without_start_does_nothing() {
        finish();
        finish();
    }
}
