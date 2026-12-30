//! A quit ends the process even when its closing gets stuck: in a step
//! that never ends, or in a log that takes nothing
//! (`docs/fidelity/gaps/quit-hang.md`). No game files. The last tests quit
//! the game itself, in its window (skipped where there is none to be had).

use std::io::{BufRead as _, BufReader, PipeReader, PipeWriter, Read as _, Write as _};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a test waits for what must happen. No measure of speed: only a
/// process that never ends is waited for this long, and a machine drawing
/// in software may take its time.
const NEVER: Duration = Duration::from_secs(600);

fn game(args: &[&str], stderr: Stdio) -> Child {
    Command::new(env!("CARGO_BIN_EXE_m2-alpha"))
        .args(args)
        // Its pipeline cache goes in the folder it runs in.
        .current_dir(env!("CARGO_TARGET_TMPDIR"))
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
    let mut child = game(&["--quit-limit-check", "step"], Stdio::piped());
    let mut stderr = child.stderr.take().unwrap();
    let log = std::thread::spawn(move || std::io::read_to_string(&mut stderr).unwrap());
    let status = ended(&mut child, NEVER);
    let log = log.join().unwrap();
    let code = status.expect("the process never ended").code();
    assert_eq!(code, Some(0), "stderr:\n{log}");
    assert!(
        log.contains("unload: GIVEN UP at \"a step that never ends\""),
        "stderr:\n{log}"
    );
}

/// Where the game writes to standard error itself (not on Windows), the
/// quit's first line is already stuck.
#[test]
fn a_quit_stuck_with_a_log_that_takes_nothing_ends_too() {
    let (_reader, writer) = full_pipe();
    let mut child = game(&["--quit-limit-check", "log-step"], writer.into());
    let status = ended(&mut child, NEVER);
    assert!(status.is_some(), "the process never ended");
}

/// Windows writes the log through a thread that the process's end waits
/// for; elsewhere the game writes to standard error itself.
#[cfg(windows)]
#[test]
fn a_log_that_takes_nothing_does_not_keep_the_process() {
    let (_reader, writer) = full_pipe();
    let mut child = game(&["--log-check"], writer.into());
    let status = ended(&mut child, NEVER);
    let code = status.expect("the process never ended").code();
    assert_eq!(code, Some(0));
}

/// One window at a time.
static WINDOW: Mutex<()> = Mutex::new(());

/// Whether a run ended because there is no window or graphics to be had.
fn no_window(log: &str) -> bool {
    let whys = ["os error", "adapter", "surface", "display"];
    log.lines()
        .last()
        .is_some_and(|l| l.starts_with("Error: ") && whys.iter().any(|w| l.contains(w)))
}

/// The line after which a check quits.
const QUITTING: &str = "quit-limit-check: quitting";

/// Runs the game in its window, quits it to get stuck at `place`, and gives
/// its exit code and log. The log is read to its end, or (`!read_on`) only
/// until the quit. `None`, and said, where the game could not start.
fn quit_stuck_at(place: &str, read_on: bool) -> Option<(i32, String)> {
    let _one = WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    let mut child = game(&["--quit-limit-check", place], Stdio::piped());
    let mut lines = BufReader::new(child.stderr.take().unwrap());
    let (quits, quitting) = channel();
    let log = std::thread::spawn(move || {
        let mut log = String::new();
        let mut from = 0;
        while lines.read_line(&mut log).is_ok_and(|n| n > 0) {
            if log[from..].trim_end() == QUITTING {
                quits.send(()).unwrap();
                if !read_on {
                    break;
                }
            }
            from = log.len();
        }
        (log, lines)
    });
    // A closed channel: the game ended before its quit.
    let quitting = quitting.recv_timeout(NEVER);
    let status = ended(&mut child, NEVER);
    let (log, _unread) = log.join().unwrap();
    let status = status.unwrap_or_else(|| panic!("{place}: the process never ended:\n{log}"));
    if quitting.is_err() {
        assert!(
            no_window(&log),
            "{place}: ended before the quit ({status}):\n{log}"
        );
        eprintln!("skipping: no window or graphics here:\n{log}");
        return None;
    }
    Some((status.code().expect("an exit code"), log))
}

fn assert_given_up(place: &str, code: i32, step: &str) {
    let Some((ended, log)) = quit_stuck_at(place, true) else {
        return;
    };
    assert_eq!(ended, code, "{log}");
    let given_up = format!("unload: GIVEN UP at \"{step}\"");
    assert!(log.contains(&given_up), "{log}");
}

#[test]
fn closing_the_game_stuck_in_a_step_ends_without_a_failure() {
    assert_given_up("exit", 0, "the renderer");
}

#[test]
fn a_quit_to_the_menu_stuck_in_unloading_ends_as_a_failure() {
    assert_given_up("menu", 1, "the renderer");
}

#[test]
fn a_quit_to_the_menu_stuck_in_starting_again_ends_as_a_failure() {
    assert_given_up("rebuild", 1, "the new world starting");
}

/// A slow machine: the renderer takes longer to go than the limit of the
/// step that is stuck later. It ends by itself, so it must not be what ends
/// the program. This holds the check itself to that, whose limits are its
/// own; that a limit in play is a step's, not the whole quit's, is held by
/// `unload.rs`'s `a_slow_quit_whose_steps_each_end_in_time_is_not_ended`.
#[test]
fn a_slow_step_before_the_stuck_one_does_not_end_the_program() {
    assert_given_up("slow", 1, "the new world starting");
}

/// The log takes nothing from just before the quit: the quit's own line
/// must not be waited for without a limit.
#[test]
fn closing_the_game_with_a_log_that_takes_nothing_ends() {
    if let Some((code, _)) = quit_stuck_at("log-exit", false) {
        assert_eq!(code, 0);
    }
}

#[test]
fn a_quit_to_the_menu_with_a_log_that_takes_nothing_ends() {
    if let Some((code, _)) = quit_stuck_at("log-menu", false) {
        assert_eq!(code, 1);
    }
}

/// Nothing is stuck in the closing, each step of which the log has, but an
/// exit handler hangs (the limit is far off here): the process ends without
/// running it.
#[cfg(windows)]
#[test]
fn a_closed_game_does_not_wait_for_what_the_process_runs_at_its_end() {
    let Some((code, log)) = quit_stuck_at("end", true) else {
        return;
    };
    assert_eq!(code, 0, "{log}");
    for step in ["the last frame", "the renderer", "the window", "the log"] {
        assert!(log.contains(&format!("unload: {step}")), "{step}:\n{log}");
    }
    assert!(!log.contains("GIVEN UP"), "{log}");
}

/// The empty world is started again in its window, as Quit and as loading a
/// save do, each time no deeper in the stack than the check allows: the play
/// test of 2026-12-29 overflowed the 1 MB Windows gives the main thread at
/// its Quit (`docs/fidelity/gaps/quit-stack-overflow.md`). The main menu and
/// a load in play need the game's files: `--restart-check`, run by hand.
#[test]
fn the_game_starts_again_with_little_stack() {
    let _one = WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    let mut child = game(&["--restart-check-empty"], Stdio::piped());
    let mut stderr = child.stderr.take().unwrap();
    let log = std::thread::spawn(move || std::io::read_to_string(&mut stderr).unwrap());
    let status = ended(&mut child, NEVER);
    let log = log.join().unwrap();
    let status = status.unwrap_or_else(|| panic!("the process never ended:\n{log}"));
    if !status.success() && no_window(&log) && !log.contains("restart-check: restart") {
        eprintln!("skipping: no window or graphics here:\n{log}");
        return;
    }
    assert!(status.success(), "{status}:\n{log}");
    assert!(log.contains("restart-check: PASS the empty world"), "{log}");
}
