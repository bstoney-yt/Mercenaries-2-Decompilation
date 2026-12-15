//! `pr-check` end to end against the stand-in m2-alpha
//! (`m2-nightly-fake-alpha`): no game, no GPU, no game data.

use std::path::PathBuf;
use std::time::Duration;

use m2_nightly::batch;
use m2_nightly::check::{
    Env, GpuWait, Headless, Item, Verdict, parse_specs, run_check, run_many, take_gpu,
};
use m2_nightly::gpu;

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
        headless_exe: PathBuf::from(env!("CARGO_BIN_EXE_m2-nightly-fake-alpha")),
    }
}

fn gpu_wait(dir: &std::path::Path, slots: gpu::Slots) -> GpuWait {
    GpuWait {
        lock: dir.join("gpu.lock"),
        busy: Vec::new(),
        quiet: None,
        utc_offset_minutes: 0,
        wait: Duration::from_millis(200),
        poll: Duration::from_millis(50),
        stale_seconds: 3600,
        slots,
    }
}

fn headless(dir: &std::path::Path, jobs: usize) -> Headless {
    Headless {
        jobs,
        lock_dir: dir.to_path_buf(),
        wait: Duration::from_millis(200),
        poll: Duration::from_millis(50),
        stale_seconds: 3600,
    }
}

fn items(e: &Env, body: &str) -> Vec<Item> {
    parse_specs(body)
        .unwrap()
        .into_iter()
        .map(|spec| Item {
            env: e.clone(),
            label: spec.name.clone(),
            spec,
        })
        .collect()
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
fn a_run_is_stopped_at_its_first_fail_line() {
    // The stand-in would log for a long time yet, and then sleep.
    let e = env("failfast");
    let o = run_check(
        &e,
        &spec("args: --skip-to FakeStuck\npass: never\nfail: autoplay 50.0 s\nminutes: 2"),
    );
    assert_eq!(o.verdict, Verdict::Fail, "{o:?}");
    assert!(
        o.reasons[0].starts_with("fail line: `autoplay 50.0 s"),
        "{o:?}"
    );
    // Stopped by the runner: no exit code or time limit among the reasons.
    assert!(
        !o.reasons
            .iter()
            .any(|r| r.contains("exit") || r.contains("limit")),
        "{o:?}"
    );
    assert!(o.minutes < 0.5, "{o:?}");
    let _ = std::fs::remove_dir_all(&e.out);
}

#[test]
fn stop_exit_waits_for_the_game_and_judges_its_exit_code() {
    let e = env("stopexit");
    let o = run_check(
        &e,
        &spec("args: --skip-to FakeCrash\npass: objectives\nstop: exit"),
    );
    assert_eq!(o.verdict, Verdict::Fail, "{o:?}");
    assert!(o.reasons.iter().any(|r| r.contains("exit code")), "{o:?}");
    let _ = std::fs::remove_dir_all(&e.out);
}

#[test]
fn checks_without_a_gpu_run_unpinned_on_the_noop_backend_beside_the_one_that_draws() {
    let e = env("many");
    std::fs::create_dir_all(&e.out).unwrap();
    let two_gpus = gpu::Slots {
        count: 2,
        legacy: 1,
    };
    let body = "```game-check\nname: draws\nargs: --skip-to FakePass\npass: fake: backend\n```\n\
```game-check\nname: h1\nargs: --skip-to FakePass\npass: fake: backend\ngpu: none\n```\n\
```game-check\nname: h2\nargs: --skip-to FakeStuck\npass: fake: backend\npass: autoplay 60.0 s\ngpu: none\n```\n";
    let ran = run_many(
        &items(&e, body),
        &gpu_wait(&e.out, two_gpus),
        &headless(&e.out, 2),
        "test",
    );
    assert!(ran.notes.is_empty(), "{ran:?}");
    let o: Vec<_> = ran.outcomes.into_iter().map(Option::unwrap).collect();
    assert!(o.iter().all(|o| o.verdict == Verdict::Pass), "{o:?}");
    // In the blocks' order, whatever order they finished in.
    assert_eq!(
        o.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(),
        ["draws", "h1", "h2"]
    );
    // The one that draws is pinned to the GPU slot it took (the first tried).
    assert!(o[0].lines[0].ends_with("gpu 0") && !o[0].headless, "{o:?}");
    for h in &o[1..] {
        assert_eq!(h.lines[0], "fake: backend noop noop 1 gpu unpinned");
        assert!(h.headless);
    }
    // Every lock is given back.
    for f in ["gpu.lock", "gpu0.lock", "headless0.lock", "headless1.lock"] {
        assert!(!e.out.join(f).exists(), "{f}");
    }
    let _ = std::fs::remove_dir_all(&e.out);
}

#[test]
fn a_check_without_a_gpu_waits_for_a_free_place_and_says_so() {
    let e = env("places");
    std::fs::create_dir_all(&e.out).unwrap();
    // The one place is held (by this process, so not stale).
    let held = gpu::try_lock(&e.out.join("headless0.lock"), "another run", 3600)
        .unwrap()
        .unwrap();
    let body = "```game-check\nname: h\nargs: --skip-to FakePass\npass: objectives\ngpu: none\n```";
    let w = gpu_wait(&e.out, gpu::Slots::ONE);
    let ran = run_many(&items(&e, body), &w, &headless(&e.out, 1), "test");
    assert_eq!(ran.outcomes, [None]);
    assert!(ran.notes[0].contains("no place free"), "{ran:?}");
    assert_eq!(batch::sum(&ran.outcomes), batch::Sum::NotRun);
    drop(held);
    let ran = run_many(&items(&e, body), &w, &headless(&e.out, 1), "test");
    assert_eq!(batch::sum(&ran.outcomes), batch::Sum::Pass, "{ran:?}");
    let _ = std::fs::remove_dir_all(&e.out);
}

fn batch_config(tag: &str, body: &str) -> batch::Config {
    let e = env(tag);
    batch::Config {
        repo: "o/r".into(),
        pr: 12,
        head: "0123456789abcdef".into(),
        body: Some(body.into()),
        src: e.out.join("src"),
        target_dir: e.out.join("target"),
        out_root: e.out.clone(),
        install: e.install.clone(),
        hide: Vec::new(),
        wait: gpu_wait(&e.out, gpu::Slots::ONE),
        headless: headless(&e.out, 1),
        limits: batch::Limits {
            label: "game-check".into(),
            max_others: 0,
            gpu_minutes: 60.0,
        },
        post: false,
        claim_wait_seconds: 0,
        plan_only: false,
    }
}

#[test]
fn a_pr_that_passed_in_another_prs_batch_ends_at_once() {
    // No checkout, no cargo, no gh: none is needed.
    let cfg = batch_config("done", "no block");
    let dir = cfg.out_root.join("batch");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(batch::done_path(&dir, 12, &cfg.head), "PASS").unwrap();
    assert_eq!(batch::run(&cfg).unwrap(), 0);
    // Its claim is given back.
    assert!(!batch::claim_path(&dir, 12, &cfg.head).exists());
    let _ = std::fs::remove_dir_all(&cfg.out_root);
}

#[test]
fn a_pr_claimed_by_a_leader_waits_for_it() {
    let cfg = batch_config("claimed", "no block");
    let dir = cfg.out_root.join("batch");
    std::fs::create_dir_all(&dir).unwrap();
    let held = gpu::try_lock(&batch::claim_path(&dir, 12, &cfg.head), "pr-batch #9", 3600)
        .unwrap()
        .unwrap();
    let err = batch::run(&cfg).unwrap_err().to_string();
    assert!(err.contains("claimed by pr-batch #9"), "{err}");
    drop(held);
    // Free, and with no block to run: the report says so, exit 1.
    assert_eq!(batch::run(&cfg).unwrap(), 1);
    let rep =
        std::fs::read_to_string(cfg.out_root.join("gc-12-01234567").join("report.md")).unwrap();
    assert!(rep.contains("No `game-check` block"), "{rep}");
    let _ = std::fs::remove_dir_all(&cfg.out_root);
}

#[test]
fn stop_on_pass_ends_the_run_at_its_last_pass_line() {
    let e = env("stop");
    let o = run_check(
        &e,
        &spec("args: --skip-to FakeStuck\npass: autoplay 100.0 s\nminutes: 2"),
    );
    assert_eq!(o.verdict, Verdict::Pass, "{o:?}");
    assert!(o.minutes < 0.5, "{o:?}");
    let _ = std::fs::remove_dir_all(&e.out);
}

#[test]
fn the_gpu_is_not_taken_while_its_lock_is_held() {
    let dir = std::env::temp_dir().join(format!("m2-pr-check-lock-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let w = gpu_wait(&dir, gpu::Slots::ONE);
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
