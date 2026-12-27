//! A quit ends the process even when its closing gets stuck: in a step
//! that never ends, or in a log that takes nothing
//! (`docs/fidelity/gaps/quit-hang.md`). No game files, window or graphics.

use std::io::{PipeReader, PipeWriter, Read as _, Write as _};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

fn game(check: &str, stderr: Stdio) -> Child {
    Command::new(env!("CARGO_BIN_EXE_m2-alpha"))
        .arg(check)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(stderr)
        .spawn()
        .expect("runs")
}

/// How the process ended, or `None` (and it is killed) after `limit`.
fn ended(child: &mut Child, limit: Duration) -> Option<ExitStatus> {
    let until = Instant::now() + limit;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return Some(status);
        }
        if Instant::now() >= until {
            child.kill().unwrap();
            child.wait().unwrap();
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A pipe already full, with nobody reading it: each further write to it
/// blocks until the reader goes.
fn full_pipe() -> (PipeReader, PipeWriter) {
    let (mut reader, writer) = std::io::pipe().unwrap();
    let mut filling = writer.try_clone().unwrap();
    let filled = Arc::new(AtomicU64::new(0));
    let full = Arc::new(AtomicBool::new(false));
    let (count, stop) = (filled.clone(), full.clone());
    let filler = std::thread::spawn(move || {
        while !stop.load(Ordering::SeqCst) && filling.write_all(&[b'.'; 64]).is_ok() {
            count.fetch_add(1, Ordering::SeqCst);
        }
    });
    let mut last = 0;
    loop {
        std::thread::sleep(Duration::from_millis(300));
        let now = filled.load(Ordering::SeqCst);
        if now > 0 && now == last {
            break;
        }
        last = now;
    }
    // Windows does one thing at a time with a pipe's end: a write still
    // blocked here would hold the game up as it starts and asks what its
    // standard error is. Room for just that write lets it end. (On Linux
    // it may stay, and reading would free a whole page.)
    if cfg!(windows) {
        full.store(true, Ordering::SeqCst);
        reader.read_exact(&mut [0; 64]).unwrap();
        filler.join().unwrap();
    }
    (reader, writer)
}

#[test]
fn a_quit_stuck_in_a_step_ends_and_the_log_names_it() {
    let mut child = game("--quit-limit-check", Stdio::piped());
    let mut stderr = child.stderr.take().unwrap();
    let log = std::thread::spawn(move || std::io::read_to_string(&mut stderr).unwrap());
    let status = ended(&mut child, Duration::from_secs(30));
    let log = log.join().unwrap();
    let code = status.expect("the process never ended").code();
    assert_eq!(code, Some(0), "stderr:\n{log}");
    assert!(
        log.contains("unload: GIVEN UP at \"a step that never ends\""),
        "stderr:\n{log}"
    );
}

#[test]
fn a_quit_stuck_with_a_log_that_takes_nothing_ends_too() {
    let (_reader, writer) = full_pipe();
    let mut child = game("--quit-limit-check", writer.into());
    let status = ended(&mut child, Duration::from_secs(30));
    assert!(status.is_some(), "the process never ended");
}

/// Windows writes the log through a thread that the process's end waits
/// for; elsewhere the game writes to standard error itself.
#[cfg(windows)]
#[test]
fn a_log_that_takes_nothing_does_not_keep_the_process() {
    let (_reader, writer) = full_pipe();
    let mut child = game("--log-check", writer.into());
    let status = ended(&mut child, Duration::from_secs(30));
    let code = status.expect("the process never ended").code();
    assert_eq!(code, Some(0));
}
