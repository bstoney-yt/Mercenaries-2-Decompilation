//! `pr-check` end to end against the stand-in m2-alpha
//! (`m2-nightly-fake-alpha`): no game, no GPU, no game data.

use std::path::PathBuf;
use std::time::Duration;

use m2_nightly::check::{Env, GpuWait, Verdict, parse_specs, run_check, take_gpu};

fn env(tag: &str) -> Env {
    let out = std::env::temp_dir().join(format!("m2-pr-check-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    Env {
        exe: PathBuf::from(env!("CARGO_BIN_EXE_m2-nightly-fake-alpha")),
        install: PathBuf::from("no-install"),
        out,
        hide: Vec::new(),
        poll: Duration::from_millis(50),
        gpu_args: Vec::new(),
    }
}

fn spec(block: &str) -> m2_nightly::check::Spec {
    parse_specs(&format!("```game-check\n{block}\n```")).unwrap()[0].clone()
}

#[test]
fn a_run_that_logs_its_pass_line_and_exits_cleanly_passes() {
    let e = env("pass");
    let o = run_check(
        &e,
        &spec("name: p\nargs: --skip-to FakePass\npass: contract 1 completed"),
    );
    assert_eq!(o.verdict, Verdict::Pass, "{o:?}");
    assert_eq!(
        o.lines,
        ["autoplay: contract 1 completed after 30.0 s of play"]
    );
    // The logs stay in the check's folder.
    assert!(e.out.join("p").join("p.err").exists());
    let _ = std::fs::remove_dir_all(&e.out);
}

#[test]
fn a_panic_fails_whatever_else_it_logged() {
    let e = env("panic");
    let o = run_check(&e, &spec("args: --skip-to FakePanic\npass: objectives"));
    assert_eq!(o.verdict, Verdict::Fail);
    assert!(o.reasons.iter().any(|r| r.contains("panicked at")), "{o:?}");
    assert!(
        o.reasons.iter().any(|r| r.contains("exit code 101")),
        "{o:?}"
    );
    let _ = std::fs::remove_dir_all(&e.out);
}

#[test]
fn a_run_past_its_limit_is_stopped_and_fails() {
    let e = env("hang");
    let o = run_check(
        &e,
        &spec("args: --skip-to FakeHang\npass: never\nminutes: 0.02"),
    );
    assert_eq!(o.verdict, Verdict::Fail);
    assert!(o.reasons.iter().any(|r| r.contains("limit")), "{o:?}");
    assert!(o.minutes < 0.5);
    let _ = std::fs::remove_dir_all(&e.out);
}

#[test]
fn stop_on_pass_ends_the_run_at_its_last_pass_line() {
    let e = env("stop");
    let o = run_check(
        &e,
        &spec("args: --skip-to FakeStuck\npass: autoplay 100.0 s\nstop: pass\nminutes: 2"),
    );
    assert_eq!(o.verdict, Verdict::Pass, "{o:?}");
    assert!(o.minutes < 0.5, "{o:?}");
    let _ = std::fs::remove_dir_all(&e.out);
}

#[test]
fn the_gpu_is_not_taken_while_its_lock_is_held() {
    let dir = std::env::temp_dir().join(format!("m2-pr-check-lock-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let w = GpuWait {
        lock: dir.join("gpu.lock"),
        busy: Vec::new(),
        quiet: None,
        utc_offset_minutes: 0,
        wait: Duration::from_millis(200),
        poll: Duration::from_millis(50),
        stale_seconds: 3600,
        slots: m2_nightly::gpu::Slots::ONE,
    };
    let held = take_gpu(&w, "first", 1.0).expect("free");
    let why = take_gpu(&w, "second", 1.0).unwrap_err();
    assert!(why.contains("held (first)"), "{why}");
    drop(held);
    assert!(take_gpu(&w, "third", 1.0).is_ok());
    // A run that would reach the quiet window waits (here: the whole day).
    let mut q = w.clone();
    q.quiet = Some((0, 1439));
    assert!(take_gpu(&q, "quiet", 1.0).unwrap_err().contains("nightly"));
    let _ = std::fs::remove_dir_all(&dir);
}
