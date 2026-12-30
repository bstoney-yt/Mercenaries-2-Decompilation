//! Detector, report and issue-dedupe tests over synthetic logs (no game
//! data).

use std::collections::{BTreeMap, HashSet};

use crate::contracts::{FIRST, alpha_args, ids_in, schedule};
use crate::detect::{
    Exit, Failure, Killed, Kind, Thresholds, analyse, issue_kinds, panic_location, stuck_now,
};
use crate::gpu::{Owner, busy, is_stale, parse_tasklist, try_lock};
use crate::issues::{
    Action, Existing, INDEX_MARKER, body, breaks, index_body, key, marker, open_after, plan,
};
use crate::night::{Night, Outcome, RunResult, report, utc_stamp};

fn th() -> Thresholds {
    Thresholds::default()
}

fn clean() -> Exit {
    Exit {
        code: Some(0),
        killed: None,
        wall_seconds: 100.0,
    }
}

fn kinds(fs: &[Failure]) -> Vec<Kind> {
    fs.iter().map(|f| f.kind).collect()
}

/// A run that plays through: objectives change every minute, it
/// completes, healthy pace.
fn passing_log() -> String {
    let mut s = String::new();
    for i in 0..10 {
        let t = i as f64 * 60.0 + 1.0;
        s += &format!("autoplay {t:.1} s: objectives [\"Step {i}\"]\n");
        s += &format!(
            "autoplay {:.1} s: at [{}.0, -30.0, 4.0], on foot\n",
            t + 5.0,
            i * 20
        );
        s += &format!(
            "pace: autoplay {:.0} s of play: 1.60 s of play a second, 10.5 ms a tick, 30 people, 6 vehicles; ms a tick: x 1\n",
            t + 59.0
        );
    }
    s += "autoplay: contract 1 completed after 600.0 s of play\n";
    s += "autoplay: 601.0 s played, 0 hops;\n";
    s
}

#[test]
fn a_clean_completed_run_passes() {
    let a = analyse(&passing_log(), &clean(), &th());
    assert!(a.completed);
    assert_eq!(a.failures, vec![]);
    assert_eq!(a.lowest_y, Some(-30.0));
    assert_eq!(a.worst_tick_ms, Some(10.5));
}

#[test]
fn a_panic_is_found_with_our_location_only() {
    let log = "autoplay 5.0 s: objectives [\"A\"]\n\
thread 'main' panicked at crates\\m2-alpha\\src\\mission.rs:120:9:\n\
index out of bounds\n";
    let a = analyse(
        log,
        &Exit {
            code: Some(101),
            ..clean()
        },
        &th(),
    );
    assert_eq!(kinds(&a.failures), vec![Kind::Panic, Kind::NotCompleted]);
    assert!(
        a.failures[0]
            .detail
            .contains("crates/m2-alpha/src/mission.rs:120:9")
    );
    assert_eq!(issue_kinds(&a.failures), vec![Kind::Panic]);
}

#[test]
fn panic_locations_outside_the_repo_are_dropped() {
    assert_eq!(
        panic_location("thread 'main' (42) panicked at crates/m2-game/src/a.rs:1:2:"),
        Some("crates/m2-game/src/a.rs:1:2".into())
    );
    assert_eq!(
        panic_location("thread 'main' panicked at C:\\Users\\x\\a.rs:1:2:"),
        None
    );
    assert_eq!(panic_location("no panic here"), None);
}

#[test]
fn crash_exit_codes_are_named() {
    let a = analyse(
        "autoplay 9.0 s: objectives [\"A\"]\n",
        &Exit {
            code: Some(0xC000_0005_u32 as i32),
            ..clean()
        },
        &th(),
    );
    assert_eq!(a.failures[0].kind, Kind::Crash);
    assert!(
        a.failures[0]
            .detail
            .contains("0xc0000005 (access violation)"),
        "{}",
        a.failures[0].detail
    );
    assert_eq!(issue_kinds(&a.failures), vec![Kind::Crash]);
}

#[test]
fn an_error_exit_is_an_error() {
    let a = analyse(
        "Error: no install found\n",
        &Exit {
            code: Some(1),
            ..clean()
        },
        &th(),
    );
    assert_eq!(kinds(&a.failures), vec![Kind::Error, Kind::NotCompleted]);
    assert_eq!(issue_kinds(&a.failures), vec![Kind::Error]);
}

#[test]
fn a_hang_kill_is_a_hang_not_a_crash() {
    let a = analyse(
        "autoplay 5.0 s: objectives [\"A\"]\n",
        &Exit {
            code: None,
            killed: Some(Killed::Hang),
            wall_seconds: 400.0,
        },
        &th(),
    );
    assert_eq!(kinds(&a.failures), vec![Kind::Hang, Kind::NotCompleted]);
    assert_eq!(issue_kinds(&a.failures), vec![Kind::Hang]);
}

#[test]
fn a_wall_kill_is_a_timeout_standing_for_not_completed() {
    let mut log = String::new();
    for i in 0..30 {
        log += &format!("autoplay {}.0 s: objectives [\"S{i}\"]\n", i * 50);
    }
    let a = analyse(
        &log,
        &Exit {
            code: None,
            killed: Some(Killed::Wall),
            wall_seconds: 2700.0,
        },
        &th(),
    );
    assert_eq!(kinds(&a.failures), vec![Kind::Timeout, Kind::NotCompleted]);
    assert_eq!(issue_kinds(&a.failures), vec![Kind::Timeout]);
}

#[test]
fn objectives_unchanged_for_ten_minutes_is_stuck() {
    let mut log = String::from("autoplay 3.0 s: objectives [\"Kill enemies (0/4)\"]\n");
    // The count changes but the objective list stays the same text after
    // 100 s; positions keep coming.
    log += "autoplay 100.0 s: objectives [\"Kill enemies (1/4)\"]\n";
    for t in (110..900).step_by(15) {
        log += &format!("autoplay {t}.0 s: at [1.0, -30.0, 1.0], on foot\n");
    }
    log += "autoplay: 900.0 s played, 0 hops; the contract was not completed\n";
    let a = analyse(&log, &clean(), &th());
    let stuck = a
        .failures
        .iter()
        .find(|f| f.kind == Kind::Stuck)
        .expect("stuck");
    assert_eq!(stuck.at, Some(100.0));
    assert!(stuck.detail.contains("for 790 s"), "{}", stuck.detail);
    assert_eq!(issue_kinds(&a.failures), vec![Kind::Stuck]);
    assert_eq!(stuck_now(&log, &th()), Some(790.0));
    // Not yet stuck at a shorter gap.
    let short: String = log.lines().take(30).map(|l| format!("{l}\n")).collect();
    assert_eq!(stuck_now(&short, &th()), None);
}

#[test]
fn nothing_counts_after_completion() {
    let mut log = passing_log();
    for t in (700..2000).step_by(30) {
        log += &format!("after contract: {t}.0 s, she is at [1.0, -30.0, 1.0]\n");
    }
    let a = analyse(&log, &clean(), &th());
    assert_eq!(a.failures, vec![]);
    assert_eq!(stuck_now(&log, &th()), None);
}

#[test]
fn autoplay_fell_through_lines_are_falls() {
    let mut log = passing_log();
    log = log.replace(
        "autoplay: contract 1",
        "autoplay 200.0 s: fell through at [10.0, -90.6, 20.0]; back up on the ground at [10.0, -30.0, 20.0]\nautoplay: contract 1",
    );
    let a = analyse(&log, &clean(), &th());
    assert_eq!(kinds(&a.failures), vec![Kind::FellThrough]);
    assert_eq!(a.fell_through_lines, 1);
    assert!(
        a.failures[0]
            .detail
            .contains("first at 200 s of play at [10, -91, 20]"),
        "{}",
        a.failures[0].detail
    );
}

#[test]
fn a_height_under_the_floor_is_a_fall() {
    let log = passing_log().replace("at [100.0, -30.0", "at [100.0, -400.0");
    let a = analyse(&log, &clean(), &th());
    assert_eq!(kinds(&a.failures), vec![Kind::FellThrough]);
    assert_eq!(a.lowest_y, Some(-400.0));
    // A deeper floor lets it pass.
    let a = analyse(
        &log,
        &clean(),
        &Thresholds {
            floor_y: -500.0,
            ..th()
        },
    );
    assert_eq!(a.failures, vec![]);
}

#[test]
fn a_lost_position_is_a_fall() {
    let log = "autoplay 50.0 s: objectives [\"A\"]\nautoplay: her position is not a number after 60.0 s of play: stopping\n";
    let a = analyse(log, &clean(), &th());
    assert_eq!(a.failures[0].kind, Kind::FellThrough);
    assert_eq!(issue_kinds(&a.failures), vec![Kind::FellThrough]);
}

#[test]
fn sustained_slow_ticks_are_a_cliff_but_a_spike_is_not() {
    let slow = |log: &str, at: &str| {
        log.replacen(
            &format!("{at} s of play: 1.60 s of play a second, 10.5 ms"),
            &format!("{at} s of play: 0.20 s of play a second, 80.0 ms"),
            1,
        )
    };
    // One slow minute: no cliff.
    let one = slow(&passing_log(), "120");
    assert_eq!(analyse(&one, &clean(), &th()).failures, vec![]);
    // Three in a row: a cliff from the first of them.
    let three = slow(&slow(&slow(&passing_log(), "120"), "180"), "240");
    let a = analyse(&three, &clean(), &th());
    assert_eq!(kinds(&a.failures), vec![Kind::FpsCliff]);
    assert_eq!(a.failures[0].at, Some(120.0));
    assert_eq!(a.worst_tick_ms, Some(80.0));
    // Two, a fast one, then two: no cliff.
    let broken = slow(
        &slow(&slow(&slow(&passing_log(), "120"), "180"), "300"),
        "360",
    );
    assert_eq!(analyse(&broken, &clean(), &th()).failures, vec![]);
}

#[test]
fn the_whole_tick_is_judged_though_the_game_alone_is_logged() {
    // The pace line also gives the game alone and the autoplay apart;
    // the cliff still judges the whole tick, the autoplay's time in it.
    let slow = |log: &str, at: &str| {
        log.replacen(
            &format!("{at} s of play: 1.60 s of play a second, 10.5 ms a tick, 30 people, 6 vehicles;"),
            &format!(
                "{at} s of play: 0.30 s of play a second, 55.0 ms a tick, 30 people, 6 vehicles, game alone 28.0 ms a tick, autoplay 27.0 ms a tick;"
            ),
            1,
        )
    };
    let three = ["120", "180", "240"]
        .iter()
        .fold(passing_log(), |l, at| slow(&l, at));
    let a = analyse(&three, &clean(), &th());
    assert_eq!(kinds(&a.failures), vec![Kind::FpsCliff]);
    assert_eq!(a.worst_tick_ms, Some(55.0));
}

#[test]
fn windowed_fps_lines_count_too() {
    let mut log = passing_log();
    for _ in 0..3 {
        log += "pace: 9 fps over 5 s, slowest frame 300 ms, 40 over 50 ms, 640x360, 1% low 4 fps, frame ms p50 100.0 p99 290.0\n";
    }
    let a = analyse(&log, &clean(), &th());
    assert_eq!(kinds(&a.failures), vec![Kind::FpsCliff]);
    assert_eq!(a.worst_fps, Some(9.0));
}

#[test]
fn a_cliff_and_a_stuck_run_file_both() {
    let fs = vec![
        Failure {
            kind: Kind::FpsCliff,
            at: None,
            detail: String::new(),
        },
        Failure {
            kind: Kind::Stuck,
            at: None,
            detail: String::new(),
        },
        Failure {
            kind: Kind::NotCompleted,
            at: None,
            detail: String::new(),
        },
    ];
    assert_eq!(issue_kinds(&fs), vec![Kind::Stuck, Kind::FpsCliff]);
}

#[test]
fn a_deadline_kill_is_not_a_failure_to_complete() {
    let a = analyse(
        "autoplay 5.0 s: objectives [\"A\"]\n",
        &Exit {
            code: None,
            killed: Some(Killed::Deadline),
            wall_seconds: 30.0,
        },
        &th(),
    );
    assert_eq!(a.failures, vec![]);
}

#[test]
fn kind_names_round_trip() {
    for k in Kind::ALL {
        assert_eq!(Kind::from_name(k.name()), Some(k));
        let j = serde_json::to_string(&k).unwrap();
        assert_eq!(j, format!("\"{}\"", k.name()));
    }
}

// ---- contracts --------------------------------------------------------------

#[test]
fn contract_ids_are_names_of_scripts() {
    let scripts: HashSet<u32> = ["PirCon001", "VzaCon001", "AllCon050", "AllJob002"]
        .iter()
        .map(|n| m2_assets::name_hash(n))
        .collect();
    assert_eq!(
        ids_in(&scripts, "Con"),
        vec!["VzaCon001", "PirCon001", "AllCon050"]
    );
    assert_eq!(ids_in(&scripts, "Job"), vec!["AllJob002"]);
}

#[test]
fn the_schedule_takes_turns() {
    let ids: Vec<String> = ["VzaCon001", "PmcCon001", "PirCon001", "AllCon001"]
        .map(String::from)
        .to_vec();
    let mut last = BTreeMap::new();
    assert_eq!(schedule(&ids, &last), ids);
    last.insert("VzaCon001".to_string(), 300);
    last.insert("PmcCon001".to_string(), 100);
    assert_eq!(
        schedule(&ids, &last),
        ["PirCon001", "AllCon001", "PmcCon001", "VzaCon001"]
    );
}

#[test]
fn the_first_contract_plays_without_skip_to() {
    let p = std::path::Path::new("out.ppm");
    let i = std::path::Path::new("install");
    assert!(!alpha_args(FIRST, i, p, 1500).contains(&"--skip-to".to_string()));
    let a = alpha_args("PirCon001", i, p, 1500);
    assert_eq!(&a[a.len() - 2..], ["--skip-to", "PirCon001"]);
    assert!(a.windows(2).any(|w| w == ["--mission-seconds", "1500"]));
    // The voice and mix alarms read the sound's lines.
    assert!(a.contains(&"--sound".to_string()));
}

// ---- GPU lock ----------------------------------------------------------------

#[test]
fn tasklist_csv_parses_and_busy_matches_prefixes() {
    let csv = "\"System Idle Process\",\"0\",\"Services\",\"0\",\"8 K\"\r\n\
\"m2-alpha.exe\",\"4242\",\"Console\",\"1\",\"4,100,000 K\"\r\n\
\"m2-alpha-xenia.exe\",\"77\",\"Console\",\"1\",\"9 K\"\r\n\
\"cargo.exe\",\"5\",\"Console\",\"1\",\"9 K\"\r\n";
    let procs = parse_tasklist(csv);
    assert_eq!(procs.len(), 4);
    assert_eq!(procs[1], ("m2-alpha.exe".to_string(), 4242));
    let held = busy(&procs, &["m2-alpha".into(), "xenia".into()]);
    assert_eq!(held.len(), 2);
    assert!(busy(&procs, &[]).is_empty());
}

#[test]
fn stale_locks_are_dead_pids_or_old() {
    let o = Owner {
        pid: 9,
        started_unix: 1000,
        purpose: "x".into(),
        slot: None,
    };
    let alive = vec![("m2-nightly.exe".to_string(), 9)];
    assert!(!is_stale(&o, &alive, 2000, 3600));
    assert!(is_stale(&o, &alive, 1000 + 3601, 3600));
    assert!(is_stale(&o, &[], 2000, 3600));
}

#[test]
fn the_lock_is_exclusive_and_released_on_drop() {
    let dir = std::env::temp_dir().join(format!("m2-nightly-lock-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("gpu.lock");
    let _ = std::fs::remove_file(&path);
    let held = try_lock(&path, "test", 3600).unwrap().expect("free");
    // Our own pid is running, so a second take is refused.
    let owner = try_lock(&path, "second", 3600).unwrap().expect_err("held");
    assert_eq!(owner.pid, std::process::id());
    assert_eq!(owner.purpose, "test");
    drop(held);
    assert!(!path.exists());
    // A lock left by a pid that isn't running is taken over.
    std::fs::write(
        &path,
        r#"{"pid":4000000000,"started_unix":1,"purpose":"old"}"#,
    )
    .unwrap();
    let l = try_lock(&path, "new", 3600).unwrap().expect("stale taken");
    drop(l);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- night report ------------------------------------------------------------

fn result(id: &str, outcome: Outcome, kinds: &[Kind]) -> RunResult {
    let mut r = RunResult::skipped(id, "x");
    r.outcome = outcome;
    r.note = None;
    r.issue_kinds = kinds.to_vec();
    r.failures = kinds
        .iter()
        .map(|&k| Failure {
            kind: k,
            at: Some(120.0),
            detail: format!("{} at 120 s", k.name()),
        })
        .collect();
    r
}

fn night(results: Vec<RunResult>) -> Night {
    Night {
        run_id: "20261126-0100Z".into(),
        head: "0123456789abcdef".into(),
        started_unix: 0,
        finished_unix: 3600,
        deadline_unix: None,
        contracts_listed: results.len(),
        results,
    }
}

#[test]
fn utc_stamps() {
    assert_eq!(utc_stamp(0), "19700101-0000Z");
    // 2026-11-26 01:00 UTC.
    assert_eq!(utc_stamp(1_795_654_800), "20261126-0100Z");
}

#[test]
fn the_report_stays_under_3_kb() {
    let mut rs = Vec::new();
    for i in 0..160 {
        let k = if i % 2 == 0 {
            vec![Kind::Stuck, Kind::FpsCliff]
        } else {
            vec![]
        };
        let o = if k.is_empty() {
            Outcome::Pass
        } else {
            Outcome::Fail
        };
        rs.push(result(&format!("PirCon{i:03}"), o, &k));
    }
    let r = report(&night(rs), 3000);
    assert!(r.len() < 3000, "{} bytes", r.len());
    assert!(r.contains("pass 80 | fail 80"), "{r}");
    assert!(r.contains("more line(s)"), "{r}");
    assert!(
        r.contains("- PirCon000 FAIL stuck@120s, fps-cliff@120s"),
        "{r}"
    );
}

#[test]
fn the_report_lists_aborted_and_skipped() {
    let mut s = RunResult::skipped("ChiCon001", "the window closed");
    s.outcome = Outcome::Skipped;
    let r = report(
        &night(vec![
            result("PirCon001", Outcome::Aborted, &[]),
            result("AllCon001", Outcome::Pass, &[]),
            s,
        ]),
        3000,
    );
    assert!(r.contains("- PirCon001 ABORTED"), "{r}");
    assert!(r.contains("pass: AllCon001"), "{r}");
    assert!(r.contains("not run (the window closed): ChiCon001"), "{r}");
}

// ---- issue dedupe ------------------------------------------------------------

fn existing(
    number: u64,
    state: &str,
    contract: &str,
    kind: Kind,
    last_night: &str,
    seen: u64,
) -> Existing {
    let b = crate::issues::Break {
        contract: contract.into(),
        kind,
        detail: "d".into(),
    };
    Existing {
        number,
        state: state.into(),
        title: crate::issues::title(&b),
        body: body(
            &b,
            ("20261120-0100Z", "aaaaaaaaaa"),
            (last_night, "bbbbbbbbbb"),
            seen,
            698,
        ),
    }
}

#[test]
fn bodies_carry_their_markers_and_no_vm_paths() {
    let e = existing(5, "OPEN", "PirCon001", Kind::Stuck, "20261121-0100Z", 2);
    assert_eq!(e.key(), Some("PirCon001/stuck"));
    assert_eq!(marker(&e.body, "nightly-seen"), Some("2"));
    assert_eq!(
        marker(&e.body, "nightly-first"),
        Some("20261120-0100Z aaaaaaaaaa")
    );
    assert!(e.body.contains("--skip-to PirCon001"));
    assert!(e.body.contains("<install dir>"));
    assert!(!e.body.contains("C:\\") && !e.body.contains("Z:\\"));
}

#[test]
fn one_issue_per_contract_and_kind() {
    // Two runs of the same contract in one night (a re-run) give one break.
    let n = night(vec![
        result("PirCon001", Outcome::Fail, &[Kind::Stuck]),
        result("PirCon001", Outcome::Fail, &[Kind::Stuck]),
        result("AllCon001", Outcome::Fail, &[Kind::Panic, Kind::FpsCliff]),
        result("ChiCon001", Outcome::Pass, &[]),
    ]);
    let b = breaks(&n);
    let keys: Vec<String> = b.iter().map(|b| key(&b.contract, b.kind)).collect();
    assert_eq!(
        keys,
        ["PirCon001/stuck", "AllCon001/panic", "AllCon001/fps-cliff"]
    );
    let actions = plan(&n, &[], 698);
    assert_eq!(actions.len(), 3);
    assert!(
        matches!(&actions[0], Action::Create { title, .. } if title == "Nightly autoplay: PirCon001 stuck")
    );
}

#[test]
fn a_known_break_edits_its_issue_and_counts_it() {
    let n = night(vec![result("PirCon001", Outcome::Fail, &[Kind::Stuck])]);
    let ex = vec![
        existing(5, "OPEN", "PirCon001", Kind::Stuck, "20261121-0100Z", 2),
        // Another kind of the same contract is a different issue.
        existing(6, "OPEN", "PirCon001", Kind::Panic, "20261121-0100Z", 1),
    ];
    let actions = plan(&n, &ex, 698);
    assert_eq!(actions.len(), 1);
    let Action::Edit { number, body, .. } = &actions[0] else {
        panic!("{actions:?}")
    };
    assert_eq!(*number, 5);
    assert_eq!(marker(body, "nightly-seen"), Some("3"));
    assert_eq!(
        marker(body, "nightly-first"),
        Some("20261120-0100Z aaaaaaaaaa")
    );
    assert_eq!(
        marker(body, "nightly-last"),
        Some("20261126-0100Z 0123456789")
    );
}

#[test]
fn the_same_night_twice_changes_nothing() {
    let n = night(vec![result("PirCon001", Outcome::Fail, &[Kind::Stuck])]);
    let ex = vec![existing(
        5,
        "OPEN",
        "PirCon001",
        Kind::Stuck,
        "20261126-0100Z",
        3,
    )];
    assert_eq!(plan(&n, &ex, 698), vec![]);
}

#[test]
fn a_closed_break_that_comes_back_is_reopened() {
    let n = night(vec![result("PirCon001", Outcome::Fail, &[Kind::Stuck])]);
    let ex = vec![existing(
        5,
        "CLOSED",
        "PirCon001",
        Kind::Stuck,
        "20261121-0100Z",
        2,
    )];
    let actions = plan(&n, &ex, 698);
    let Action::Reopen {
        number, comment, ..
    } = &actions[0]
    else {
        panic!("{actions:?}")
    };
    assert_eq!(*number, 5);
    assert!(comment.contains("20261126-0100Z"));
    // An open one wins over an older closed one of the same key.
    let ex = vec![
        existing(5, "CLOSED", "PirCon001", Kind::Stuck, "20261121-0100Z", 2),
        existing(9, "OPEN", "PirCon001", Kind::Stuck, "20261122-0100Z", 1),
    ];
    assert!(matches!(
        plan(&n, &ex, 698)[0],
        Action::Edit { number: 9, .. }
    ));
}

#[test]
fn the_index_lists_open_issues_and_new_ones() {
    let n = night(vec![result("AllCon001", Outcome::Fail, &[Kind::Panic])]);
    let ex = vec![
        existing(5, "OPEN", "PirCon001", Kind::Stuck, "20261121-0100Z", 2),
        existing(6, "CLOSED", "ChiCon001", Kind::Hang, "20261121-0100Z", 1),
    ];
    let actions = plan(&n, &ex, 698);
    let open = open_after(&ex, &actions, &[("AllCon001/panic".into(), 12)], &n.run_id);
    let s = index_body(&open);
    assert!(s.starts_with(INDEX_MARKER));
    assert!(
        s.contains("- #12 AllCon001 `panic` (since 20261126-0100Z)"),
        "{s}"
    );
    assert!(
        s.contains("- #5 PirCon001 `stuck` (since 20261120-0100Z)"),
        "{s}"
    );
    assert!(!s.contains("ChiCon001"), "{s}");
    // Sorted by contract: AllCon before PirCon.
    assert!(s.find("AllCon001").unwrap() < s.find("PirCon001").unwrap());
}

#[test]
fn dry_run_posts_nothing_and_says_what_it_would() {
    let n = night(vec![result("AllCon001", Outcome::Fail, &[Kind::Panic])]);
    let tmp = std::env::temp_dir();
    let log = crate::issues::apply("o/r", 698, &n, &[], None, true, &tmp).unwrap();
    assert!(
        log[0].starts_with("create \"Nightly autoplay: AllCon001 panic\""),
        "{log:?}"
    );
    assert!(
        log.iter().any(|l| l == "add the index comment on #698"),
        "{log:?}"
    );
    // With the index already saying the same, it is left alone.
    let open = open_after(
        &[],
        &plan(&n, &[], 698),
        &[("AllCon001/panic".into(), 0)],
        &n.run_id,
    );
    let log = crate::issues::apply(
        "o/r",
        698,
        &n,
        &[],
        Some((1, index_body(&open))),
        true,
        &tmp,
    )
    .unwrap();
    assert!(
        log.iter().any(|l| l == "index on #698: unchanged"),
        "{log:?}"
    );
}

// ---- cancels and Retries -----------------------------------------------------

/// A race cancelled by its timer, Retry taken, and the contract put back
/// on offer instead of restarted (the shape of the nightly trial's run).
fn cancelled_log(retry_restarts: bool) -> String {
    let mut s = String::from("autoplay 4.6 s: on contract Some((\"PirCon001\", 1))\n");
    s += "autoplay 15.8 s: objectives [\"A\", \"Race (0/30)\"]\n";
    for (i, t) in [18.2, 20.9, 25.1, 38.0, 46.6, 61.7, 66.6]
        .iter()
        .enumerate()
    {
        s += &format!(
            "autoplay {t:.1} s: objectives [\"A\", \"Race ({}/30)\"]\n",
            i + 1
        );
        s += &format!("autoplay {t:.1} s: racing to checkpoint{i}\n");
    }
    s += "autoplay 79.8 s: racing, something solid ahead: round it\n";
    s += "mission: contract cancelled (1 so far)\n";
    s += "autoplay: contract cancelled (1 so far) after 79.8 s of play\n";
    s += "autoplay 79.8 s: objectives [\"A\"]\n";
    s += "autoplay 82.6 s: at [1.0, -36.0, 1.0], in a boat\n";
    s += "autoplay: she takes Retry on the failed contract's fanfare (HUD call 734, retry 1)\n";
    if retry_restarts {
        s += "autoplay 85.0 s: objectives [\"A\", \"Race (0/30)\"]\n";
        s += "autoplay 90.0 s: objectives [\"A\", \"Race (1/30)\"]\n";
        s += "autoplay: contract 1 completed after 400.0 s of play\n";
        s += "autoplay: 401.0 s played, 0 hops;\n";
    } else {
        s += "autoplay 82.8 s: on contract None\n";
        for t in (90..710).step_by(15) {
            s += &format!("autoplay {t}.0 s: at [5.0, -36.0, 5.0], on foot\n");
        }
    }
    s
}

#[test]
fn a_cancel_and_a_retry_that_put_it_back_on_offer_are_named() {
    let a = analyse(
        &cancelled_log(false),
        &Exit {
            code: None,
            killed: Some(Killed::Stuck),
            wall_seconds: 600.0,
        },
        &th(),
    );
    let kinds: Vec<Kind> = a.failures.iter().map(|f| f.kind).collect();
    assert_eq!(
        kinds,
        [
            Kind::ContractCancelled,
            Kind::RetryFailed,
            Kind::Stuck,
            Kind::NotCompleted
        ]
    );
    let c = &a.failures[0];
    assert_eq!(c.at, Some(79.8));
    assert!(
        c.detail
            .contains("1 time(s), at 79.8 s of play, the first while racing"),
        "{}",
        c.detail
    );
    assert!(c.detail.contains("1 Retry and 0 Continue"), "{}", c.detail);
    let r = &a.failures[1];
    assert_eq!(r.at, Some(82.6));
    assert!(
        r.detail.contains("on no contract from 82.8 s"),
        "{}",
        r.detail
    );
    // The stuck stretch after it is the cancel's doing: no issue of its own.
    assert_eq!(
        issue_kinds(&a.failures),
        vec![Kind::RetryFailed, Kind::ContractCancelled]
    );
    assert_eq!(Kind::from_name("retry-failed"), Some(Kind::RetryFailed));
    assert_eq!(
        Kind::from_name("contract-cancelled"),
        Some(Kind::ContractCancelled)
    );
}

#[test]
fn a_retry_that_restarts_and_completes_is_a_pass() {
    let a = analyse(&cancelled_log(true), &clean(), &th());
    assert!(a.completed);
    assert_eq!(a.failures, vec![]);
}

#[test]
fn stuck_before_a_cancel_still_files() {
    let fs = vec![
        Failure {
            kind: Kind::Stuck,
            at: Some(100.0),
            detail: String::new(),
        },
        Failure {
            kind: Kind::ContractCancelled,
            at: Some(900.0),
            detail: String::new(),
        },
        Failure {
            kind: Kind::NotCompleted,
            at: None,
            detail: String::new(),
        },
    ];
    assert_eq!(issue_kinds(&fs), vec![Kind::ContractCancelled, Kind::Stuck]);
}

/// The nightly trial2's shape: Retry, autoplay on no contract while the
/// retry save reloads behind the loading screen, then the contract back
/// 5.4 s later and the race again. Not a failed Retry.
#[test]
fn a_retry_that_reloads_behind_the_loading_screen_is_not_failed() {
    let mut s = String::from("autoplay 4.6 s: on contract Some((\"PirCon001\", 45))\n");
    s += "autoplay 15.8 s: objectives [\"A\", \"Race (0/30)\"]\n";
    s += "autoplay 47.0 s: racing to checkpoint5\n";
    s += "autoplay: contract cancelled (1 so far) after 47.4 s of play\n";
    s += "autoplay 47.4 s: objectives [\"A\"]\n";
    s += "autoplay: she takes Retry on the failed contract's fanfare (HUD call 642, retry 1)\n";
    s += "autoplay 50.4 s: on contract None\n";
    s += "loading screen: Start { covered: false } at 50.5 s\n";
    s += "loading screen: FadeOut at 54.6 s\n";
    s += "autoplay 55.8 s: on contract Some((\"PirCon001\", 45))\n";
    s += "autoplay 56.0 s: objectives [\"A\", \"Race (0/30)\"]\n";
    for t in (60..200).step_by(20) {
        s += &format!(
            "autoplay {t}.0 s: objectives [\"A\", \"Race ({}/30)\"]\n",
            t / 20
        );
    }
    let wall = Exit {
        code: None,
        killed: Some(Killed::Wall),
        wall_seconds: 2700.0,
    };
    let a = analyse(&s, &wall, &th());
    let kinds: Vec<Kind> = a.failures.iter().map(|f| f.kind).collect();
    assert!(!kinds.contains(&Kind::RetryFailed), "{:?}", a.failures);
    assert!(kinds.contains(&Kind::ContractCancelled));
    // Cut off before the grace is up (the window closing): not judged.
    let cut: String = s.lines().take(7).map(|l| format!("{l}\n")).collect();
    let deadline = Exit {
        code: None,
        killed: Some(Killed::Deadline),
        wall_seconds: 60.0,
    };
    let a = analyse(&cut, &deadline, &th());
    assert!(
        a.failures.iter().all(|f| f.kind != Kind::RetryFailed),
        "{:?}",
        a.failures
    );
}

/// OilCon001 on the 12-28 nightly, the shape of its second Retry: she lies
/// dead with nothing timed logged, then the cancel, the Retry and the
/// contract back 16.6 s on, over 30 s after the last timed line. Not a
/// failed Retry; one that brings nothing back still is, at its own time.
#[test]
fn a_retry_after_a_silent_death_is_timed_from_the_cancel() {
    let log = |back: bool| {
        let mut s = String::from("autoplay 4.6 s: on contract Some((\"OilCon001\", 49))\n");
        s += "autoplay 1053.5 s: at [1.0, 2.0, 3.0], on foot\n";
        s += "autoplay: contract cancelled (1 so far) after 1066.9 s of play: by her death\n";
        s += "autoplay: she takes Retry on the failed contract's fanfare (HUD call 9, retry 1)\n";
        s += "autoplay 1069.9 s: on contract None\n";
        if back {
            s += "autoplay 1086.5 s: on contract Some((\"OilCon001\", 49))\n";
        }
        s + "autoplay 1120.0 s: at [1.0, 2.0, 3.0], on foot\n"
    };
    let failed = |back: bool| {
        let a = analyse(&log(back), &clean(), &th());
        (a.failures.into_iter()).find(|f| f.kind == Kind::RetryFailed)
    };
    assert_eq!(failed(true), None);
    assert_eq!(failed(false).and_then(|f| f.at), Some(1066.9));
}

// ---- Contact sheets ----------------------------------------------------------

#[test]
fn a_contract_records_a_frame_each_second_of_its_play() {
    let a = alpha_args(
        "PirCon001",
        std::path::Path::new("i"),
        std::path::Path::new("o.ppm"),
        1500,
    );
    assert!(a.windows(2).any(|w| w == ["--record", "0,1500,1"]));
}

#[test]
fn frames_shrink_to_tiles_and_a_minute_makes_a_stamped_sheet() {
    use crate::sheets::{COLUMNS, Picture, ROWS, SHRINK, clock, make};
    let mut ppm = b"P6\n8 4\n255\n".to_vec();
    ppm.extend(std::iter::repeat_n([200u8, 100, 0], 32).flatten());
    let p = Picture::from_ppm(&ppm).unwrap();
    assert_eq!((p.width, p.height), (8, 4));
    let t = p.shrink(SHRINK);
    assert_eq!(
        (t.width, t.height, &t.rgb[..3]),
        (2, 1, &[200u8, 100, 0][..])
    );
    assert_eq!(clock(0), "0:00");
    assert_eq!(clock(125), "2:05");
    // 61 frames of 640x360: two sheets, the second holding the last.
    let dir = std::env::temp_dir().join(format!("m2-sheets-{}", std::process::id()));
    let rec = dir.join("X-rec");
    std::fs::create_dir_all(&rec).unwrap();
    let mut frame = b"P6\n640 360\n255\n".to_vec();
    frame.extend(std::iter::repeat_n(90u8, 640 * 360 * 3));
    for k in 0..61 {
        std::fs::write(rec.join(format!("{k:06}.ppm")), &frame).unwrap();
    }
    assert_eq!(make(&rec, &dir, "X").unwrap(), 2);
    let decoder = png::Decoder::new(std::io::BufReader::new(
        std::fs::File::open(dir.join("X-sheet-000.png")).unwrap(),
    ));
    let info = decoder.read_info().unwrap().info().clone();
    assert_eq!(
        (info.width as usize, info.height as usize),
        (
            COLUMNS * 160 + (COLUMNS + 1) * 2,
            ROWS * 90 + (ROWS + 1) * 2
        )
    );
    assert!(dir.join("X-sheet-001.png").is_file());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_stamp_writes_white_digits_on_black() {
    use crate::sheets::Picture;
    let mut p = Picture::new(40, 20);
    p.rgb.fill(128);
    p.stamp("1", 0, 0, 1);
    // The box is black; the 1's middle column, top row, is white.
    assert_eq!(&p.rgb[..3], &[0, 0, 0]);
    let at = |x: usize, y: usize| &p.rgb[(y * 40 + x) * 3..(y * 40 + x) * 3 + 3];
    assert_eq!(at(2, 1), &[255, 255, 255]);
    assert_eq!(at(39, 19), &[128, 128, 128]);
}

// ---- PR game checks -------------------------------------------------------------

mod pr_check {
    use crate::check::{
        COMMENT_MARKER, Outcome, Seen, Verdict, comment_is_for, contract_note, expand_out, judge,
        local_minute, parse_specs, parse_window, redact, report, report_full, split_args,
        touches_quiet,
    };

    const BODY: &str = "Some prose.\r\n\r\n```\r\nnot a check\r\n```\r\n\r\n\
```game-check\r\n\
name: credits\r\n\
args: --mission --credits-check --size 640x360 --screenshot \"<out>\\credits shot.ppm\"\r\n\
pass: credits-check: PASS\r\n\
fail: credits-check: FAIL\r\n\
minutes: 25\r\n\
```\r\n\
~~~game-check\n\
args: --alpha\n\
pass: one\n\
pass: two\n\
exit: any\n\
stop: pass\n\
~~~\n";

    #[test]
    fn out_folder_takes_either_slash() {
        // Elsewhere than Windows the backslashes after `<out>` are turned.
        let unix = |a| expand_out(a, "/chk/a", false);
        assert_eq!(unix(r"<out>\b shot.ppm"), "/chk/a/b shot.ppm");
        assert_eq!(unix(r"<out>\sub\b.ppm"), "/chk/a/sub/b.ppm");
        assert_eq!(unix("<out>/b.ppm"), "/chk/a/b.ppm");
        assert_eq!(
            unix(r"<out>\a.ppm,<out>\b.ppm"),
            "/chk/a/a.ppm,/chk/a/b.ppm"
        );
        // An argument with no `<out>` is left alone.
        assert_eq!(unix(r"a\b"), r"a\b");
        // On Windows the argument is as it was written.
        let win = |a| expand_out(a, r"C:\chk\a", true);
        assert_eq!(win(r"<out>\b.ppm"), r"C:\chk\a\b.ppm");
        assert_eq!(win("<out>/b.ppm"), r"C:\chk\a/b.ppm");
        assert_eq!(win(r"--x=<out>\a,<out>\b"), r"--x=C:\chk\a\a,C:\chk\a\b");
    }

    #[test]
    fn blocks_parse_from_a_pr_body() {
        let s = parse_specs(BODY).unwrap();
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].name, "credits");
        assert_eq!(
            s[0].args,
            [
                "--mission",
                "--credits-check",
                "--size",
                "640x360",
                "--screenshot",
                "<out>\\credits shot.ppm"
            ]
        );
        assert_eq!(s[0].pass, ["credits-check: PASS"]);
        assert_eq!(s[0].fail, ["credits-check: FAIL"]);
        assert_eq!(s[0].minutes, 25.0);
        // A run stops at its last pass line unless the block says `stop: exit`.
        assert!(s[0].exit_zero && s[0].stop_on_pass && !s[0].headless);
        assert_eq!(s[1].name, "check-2");
        assert_eq!(s[1].pass, ["one", "two"]);
        assert!(!s[1].exit_zero && s[1].stop_on_pass);
        assert_eq!(
            parse_specs("no blocks here\n```rust\nfn x() {}\n```"),
            Ok(vec![])
        );
    }

    #[test]
    fn bad_blocks_say_why() {
        let bad = |b: &str| parse_specs(&format!("```game-check\n{b}\n```")).unwrap_err();
        assert!(bad("args: --alpha").contains("no `pass:`"));
        assert!(bad("pass: x").contains("no `args:`"));
        assert!(bad("args: --install C:\\x\npass: x").contains("--install"));
        assert!(bad("args: --alpha\npass: x\nminutes: 500").contains("minutes"));
        assert!(bad("args: --alpha\npass: x\ncolour: red").contains("unknown key"));
        assert!(bad("args: --alpha\npass: x\nname: a b").contains("name"));
        let two = "```game-check\nname: a\nargs: x\npass: y\n```\n```game-check\nname: a\nargs: x\npass: y\n```";
        assert!(parse_specs(two).unwrap_err().contains("two checks"));
        assert!(bad("args: --alpha\npass: x\ngpu: maybe").contains("gpu is"));
        // The runner picks the GPU.
        assert!(bad("args: --alpha --gpu 1\npass: x").contains("--gpu"));
        assert!(bad("args: --alpha --GPU=A2000\npass: x").contains("--gpu"));
    }

    #[test]
    fn a_block_says_when_it_needs_no_gpu_and_when_to_wait_for_the_exit() {
        let one = |b: &str| parse_specs(&format!("```game-check\n{b}\n```")).unwrap()[0].clone();
        let s = one("args: --prop-bodies-check\npass: x\ngpu: none\nstop: exit");
        assert!(s.headless && !s.stop_on_pass);
        assert!(!one("args: --roof-check\npass: x\ngpu: yes").headless);
        // A whole contract by autoplay is the nightly's kind of check.
        assert!(one("args: --mission --autoplay --contracts 1\npass: x").is_contract());
        assert!(!one("args: --prop-bodies-check --spawn 1,2\npass: x").is_contract());
        let specs = parse_specs(
            "```game-check\nname: a\nargs: --autoplay\npass: x\n```\n```game-check\nname: b\nargs: --roof-check\npass: x\n```",
        )
        .unwrap();
        let note = contract_note(&specs).unwrap();
        assert!(note.contains("`a`") && !note.contains("`b`"), "{note}");
        assert_eq!(contract_note(&specs[1..]), None);
    }

    #[test]
    fn args_split_on_spaces_and_quotes_group() {
        assert_eq!(
            split_args(r#"a  "b c" d"e f"g """#),
            ["a", "b c", "de fg", ""]
        );
    }

    #[test]
    fn a_check_passes_only_on_every_pass_line_no_fail_line_and_a_clean_exit() {
        let spec = parse_specs("```game-check\nargs: x\npass: A\npass: B\n```").unwrap()[0].clone();
        let seen = |p: [bool; 2], code: Option<i32>| Seen {
            pass_seen: p.to_vec(),
            exit_code: code,
            ..Seen::default()
        };
        assert_eq!(judge(&spec, &seen([true, true], Some(0))).0, Verdict::Pass);
        let (v, why) = judge(&spec, &seen([true, false], Some(0)));
        assert_eq!(v, Verdict::Fail);
        assert_eq!(why, ["never saw `B`"]);
        let (_, why) = judge(&spec, &seen([true, true], Some(101)));
        assert_eq!(why, ["exit code 101 (0x00000065)"]);
        let mut s = seen([true, true], Some(0));
        s.fail_lines.push("thread 'main' panicked at x".into());
        assert_eq!(judge(&spec, &s).0, Verdict::Fail);
        let mut s = seen([true, true], None);
        s.timed_out = true;
        assert_eq!(judge(&spec, &s).1, ["stopped at its 30 min limit"]);
        // Stopped by `stop: pass`: no exit code is needed.
        let mut s = seen([true, true], None);
        s.stopped_on_pass = true;
        assert_eq!(judge(&spec, &s).0, Verdict::Pass);
        // Stopped at a fail line: the line is the reason, not the kill.
        let mut s = seen([true, false], None);
        s.stopped_on_fail = true;
        s.fail_lines.push("x-check: FAIL".into());
        assert_eq!(
            judge(&spec, &s).1,
            ["fail line: `x-check: FAIL`", "never saw `B`"]
        );
    }

    #[test]
    fn posted_lines_hide_local_paths() {
        let known = vec![
            (
                r"C:\Games\Mercenaries 2 World in Flames".to_string(),
                "<install dir>",
            ),
            (r"C:\Claude\scratch\chk\gc-1".to_string(), "<out>"),
        ];
        assert_eq!(
            redact(
                r"loaded c:\games\mercenaries 2 World in Flames\data\vz.wad into C:\Claude\scratch\chk\gc-1\a.ppm",
                &known
            ),
            r"loaded <install dir>\data\vz.wad into <out>\a.ppm"
        );
        assert_eq!(
            redact(r"panicked at C:\Users\someone\.cargo\x.rs and `code`", &[]),
            r"panicked at C:\Users\<user>\.cargo\x.rs and 'code'"
        );
        assert_eq!(redact(&"x".repeat(300), &[]).chars().count(), 201);
    }

    #[test]
    fn runs_keep_clear_of_the_night_window() {
        let (from, to) = parse_window("01:00-07:00").unwrap();
        assert_eq!((from, to), (60, 420));
        // 00:20 + 30 min ends 00:50: clear. 00:40 + 30 min reaches 01:10.
        assert!(!touches_quiet(20, 30.0, from, to));
        assert!(touches_quiet(40, 30.0, from, to));
        assert!(touches_quiet(3 * 60, 5.0, from, to));
        assert!(!touches_quiet(7 * 60, 120.0, from, to));
        // 23:50 + 90 min wraps past midnight into 01:20.
        assert!(touches_quiet(23 * 60 + 50, 90.0, from, to));
        // A window across midnight.
        let (f, t) = parse_window("22:00-02:00").unwrap();
        assert!(touches_quiet(23 * 60, 1.0, f, t));
        assert!(touches_quiet(60, 1.0, f, t));
        assert!(!touches_quiet(12 * 60, 60.0, f, t));
        assert!(parse_window("25:00-01:00").is_none());
        // 2026-12-01 14:00 UTC is 06:00 at UTC-8.
        assert_eq!(local_minute(1_796_133_600, -480), 6 * 60);
    }

    #[test]
    fn the_report_holds_verdicts_and_matched_lines_only() {
        let o = |name: &str, v: Verdict| Outcome {
            name: name.into(),
            verdict: v,
            reasons: if v == Verdict::Fail {
                vec!["never saw `B`".into()]
            } else {
                vec![]
            },
            lines: vec!["credits-check: PASS after 431 s".into()],
            minutes: 7.25,
            headless: name == "h",
        };
        let r = report("0123456789ab", &[o("a", Verdict::Pass)], None, "<logs>");
        assert!(r.starts_with(COMMENT_MARKER));
        assert!(r.contains("✅ PASS at `01234567`"));
        assert!(r.contains("- **a**: PASS (7.2 min)"));
        assert!(r.contains("  - `credits-check: PASS after 431 s`"));
        let r = report(
            "0123",
            &[o("a", Verdict::Pass), o("b", Verdict::Fail)],
            None,
            "x",
        );
        assert!(r.contains("❌ FAIL") && r.contains("- **b**: FAIL (7.2 min): never saw `B`"));
        let r = report("0123", &[], Some("not run: busy"), "x");
        assert!(r.contains("NOT RUN") && r.contains("not run: busy"));
        // A check without a GPU passed and the one that draws was not run:
        // not a pass.
        let r = report_full(
            "0123456789",
            &[o("h", Verdict::Pass)],
            &["draws".to_string()],
            &["not run: after 240 min, GPU 0: lock held (nightly)".to_string()],
            "x",
        );
        assert!(r.contains("⚪ NOT RUN at `01234567`"), "{r}");
        assert!(
            r.contains("- **h**: PASS (7.2 min, no GPU)") && r.contains("- **draws**: not run")
        );
        // A failure wins over a check not run.
        let r = report_full(
            "0123",
            &[o("b", Verdict::Fail)],
            &["c".to_string()],
            &[],
            "x",
        );
        assert!(r.contains("❌ FAIL"));
        // A comment is for the head its title names.
        assert!(comment_is_for(&r, "0123"));
        assert!(!comment_is_for(&r, "9999"));
        assert!(!comment_is_for("at `0123`", "0123"));
    }
}

// ---- several PRs from one build ---------------------------------------------------

mod pr_batch {
    use crate::batch::*;
    use crate::check::{Outcome, Verdict};
    use std::path::Path;

    const REPO: &str = "o/r";

    fn pr(number: u64, block: &str) -> Pr {
        Pr {
            number,
            head: format!("{number:040x}"),
            from: REPO.into(),
            labels: vec!["game-check".into()],
            body: format!("Text.\n```game-check\n{block}\n```\n"),
        }
    }

    fn limits() -> Limits {
        Limits {
            label: "game-check".into(),
            max_others: 4,
            gpu_minutes: 60.0,
        }
    }

    #[test]
    fn githubs_pull_list_parses() {
        let json = r#"[{"number":12,"body":null,"head":{"sha":"abc","repo":{"full_name":"o/r"}},
            "labels":[{"name":"game-check"},{"name":"x"}]},
            {"number":13,"body":"b","head":{"sha":"def","repo":null},"labels":[]},
            {"title":"no number"}]"#;
        let p = parse_prs(json);
        assert_eq!(p.len(), 2);
        assert_eq!(
            (p[0].number, p[0].head.as_str(), p[0].from.as_str()),
            (12, "abc", "o/r")
        );
        assert_eq!(p[0].labels, ["game-check", "x"]);
        assert_eq!((p[1].body.as_str(), p[1].from.as_str()), ("b", ""));
        assert!(parse_prs("not json").is_empty());
    }

    #[test]
    fn only_labelled_prs_of_this_repository_with_short_checks_are_gathered() {
        let ok = pr(5, "args: --roof-check\npass: x\nminutes: 10");
        assert_eq!(gatherable(&ok, REPO, &limits()).unwrap().len(), 1);
        let mut fork = ok.clone();
        fork.from = "someone/r".into();
        assert!(
            gatherable(&fork, REPO, &limits())
                .unwrap_err()
                .contains("another repository")
        );
        let mut bare = ok.clone();
        bare.labels.clear();
        assert!(
            gatherable(&bare, REPO, &limits())
                .unwrap_err()
                .contains("label")
        );
        let mut none = ok.clone();
        none.body = "no block".into();
        assert!(
            gatherable(&none, REPO, &limits())
                .unwrap_err()
                .contains("no check block")
        );
        let bad = pr(6, "args: --roof-check");
        assert!(
            gatherable(&bad, REPO, &limits())
                .unwrap_err()
                .contains("pass")
        );
        let long = pr(7, "args: --mission --autoplay --contracts 1\npass: x");
        assert!(
            gatherable(&long, REPO, &limits())
                .unwrap_err()
                .contains("whole contract")
        );
    }

    #[test]
    fn the_longest_waiting_prs_are_tried_first_and_never_the_leader() {
        let open = vec![
            pr(9, "args: a\npass: x"),
            pr(3, "args: a\npass: x\ngpu: none"),
            pr(7, "args: --autoplay\npass: x"),
            pr(4, "args: a\npass: x"),
        ];
        let c = candidates(4, &open, REPO, &limits());
        let order: Vec<u64> = c.iter().map(|(p, _)| p.number).collect();
        assert_eq!(order, [3, 9]);
        // Only checks that draw hold the GPU.
        assert_eq!(gpu_minutes(&c[0].1), 0.0);
        assert_eq!(gpu_minutes(&c[1].1), 30.0);
    }

    #[test]
    fn a_member_passes_only_when_every_check_ran_and_passed() {
        let o = |v| {
            Some(Outcome {
                name: "a".into(),
                verdict: v,
                reasons: Vec::new(),
                lines: Vec::new(),
                minutes: 1.0,
                headless: false,
            })
        };
        assert_eq!(sum(&[o(Verdict::Pass), o(Verdict::Pass)]), Sum::Pass);
        assert_eq!(sum(&[o(Verdict::Pass), None]), Sum::NotRun);
        assert_eq!(sum(&[o(Verdict::Fail), None]), Sum::Fail);
        assert_eq!(sum(&[]), Sum::NotRun);
    }

    #[test]
    fn a_shared_builds_report_names_the_other_prs() {
        assert_eq!(shared_note(5, &[5]), None);
        assert_eq!(
            shared_note(5, &[4, 5, 6]).unwrap(),
            "Checked from one build of this PR's head merged with #4, #6."
        );
        let d = Path::new("b");
        assert_eq!(
            claim_path(d, 12, "0123456789abcdef"),
            d.join("claim-12-01234567.lock")
        );
        assert_eq!(
            done_path(d, 12, "0123456789abcdef"),
            d.join("done-12-0123456789abcdef.md")
        );
    }
}

// ---- GPU slots -----------------------------------------------------------------

mod slots {
    use crate::check::allowed_slots;
    use crate::gpu::*;
    use std::path::Path;

    const VM: Slots = Slots {
        count: 2,
        legacy: 1,
    };

    fn game(pid: u32, cmdline: &str) -> GameProc {
        GameProc {
            name: "m2-alpha.exe".into(),
            pid,
            cmdline: cmdline.into(),
        }
    }

    #[test]
    fn the_legacy_slot_keeps_gpu_lock() {
        let dir = Path::new("locks");
        let l = &dir.join("gpu.lock");
        assert_eq!(VM.lock_path(l, 1), *l);
        assert_eq!(VM.lock_path(l, 0), dir.join("gpu0.lock"));
        assert_eq!(Slots::ONE.lock_path(l, 0), *l);
    }

    #[test]
    fn one_gpu_passes_no_gpu_argument() {
        assert!(Slots::ONE.alpha_args(0).is_empty());
        assert_eq!(VM.alpha_args(0), vec!["--gpu", "0"]);
        assert_eq!(Slots::ONE.order(true), vec![0]);
        assert_eq!(VM.order(true), vec![1, 0]);
        assert_eq!(VM.order(false), vec![0, 1]);
    }

    #[test]
    fn checks_keep_off_the_nightlys_gpu_in_the_window() {
        assert_eq!(allowed_slots(&VM, false), vec![0, 1]);
        assert_eq!(allowed_slots(&VM, true), vec![0]);
        assert!(allowed_slots(&Slots::ONE, true).is_empty());
    }

    #[test]
    fn nvidia_smi_lists_parse() {
        let g = parse_gpus("0, 00000000:06:00.0, No\n1, 00000000:08:00.0, Yes\n");
        assert_eq!(g.len(), 2);
        assert!(g[1].display && !g[0].display);
        assert_eq!(Slots::from_gpus(&g), VM);
        assert_eq!(Slots::from_gpus(&g[..1]), Slots::ONE);
        let apps = parse_apps(
            "00000000:08:00.0, 7620, C:\\Windows\\explorer.exe\n00000000:06:00.0, 11188\nbad line\n",
            &g,
        );
        assert_eq!(apps, vec![(7620, 1), (11188, 0)]);
    }

    #[test]
    fn a_game_counts_against_its_gpu() {
        let apps = vec![(30, 0)];
        // --gpu names the slot.
        assert_eq!(
            slot_of(
                &game(10, r#""m2-alpha.exe" --gpu 0 --install "C:\g""#),
                &apps,
                &VM
            ),
            0
        );
        assert_eq!(slot_of(&game(11, "m2-alpha.exe --gpu=1"), &apps, &VM), 1);
        // A name, or none: nvidia-smi's GPU, else the default pick's.
        assert_eq!(
            slot_of(&game(30, "m2-alpha.exe --gpu A2000"), &apps, &VM),
            0
        );
        assert_eq!(slot_of(&game(31, "m2-alpha.exe --mission"), &apps, &VM), 1);
        assert_eq!(
            slot_of(&game(31, "m2-alpha.exe --gpu 0"), &apps, &Slots::ONE),
            0
        );
        let procs = vec![game(10, "x --gpu 0"), game(31, "x")];
        assert_eq!(busy_on(&procs, &apps, &VM, 0).len(), 1);
        assert_eq!(busy_on(&procs, &apps, &VM, 1)[0].pid, 31);
    }

    #[test]
    fn process_lines_parse() {
        let p = parse_proc_lines(
            "12\tm2-alpha.exe\t\"C:\\a b\\m2-alpha.exe\" --gpu 1\n13\tSystem\t\nx\ty\n",
        );
        assert_eq!(p.len(), 2);
        assert_eq!(arg_slot(&p[0].cmdline), Some(1));
        assert_eq!(p[1].cmdline, "");
    }

    #[test]
    fn two_holders_get_the_two_gpus() {
        let dir = std::env::temp_dir().join(format!("m2-nightly-slots-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let legacy = dir.join("gpu.lock");
        let order = VM.order(false);
        let (a, la) = take_slot(&legacy, &VM, &order, "a", 3600, &[])
            .unwrap()
            .unwrap();
        let (b, lb) = take_slot(&legacy, &VM, &order, "b", 3600, &[])
            .unwrap()
            .unwrap();
        assert_eq!((a, b), (0, 1));
        assert!(legacy.exists() && dir.join("gpu0.lock").exists());
        // A caller that only knows gpu.lock is refused while slot 1 is held.
        assert!(try_lock(&legacy, "old", 3600).unwrap().is_err());
        let why = take_slot(&legacy, &VM, &order, "c", 3600, &[])
            .unwrap()
            .unwrap_err();
        assert!(
            why.contains("GPU 0: lock held (a)") && why.contains("GPU 1"),
            "{why}"
        );
        let text = std::fs::read_to_string(dir.join("gpu0.lock")).unwrap();
        assert!(text.contains("\"slot\":0"), "{text}");
        drop(la);
        drop(lb);
        assert!(!legacy.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_old_lock_file_without_a_slot_still_reads() {
        let o: Owner =
            serde_json::from_str(r#"{"pid":7384,"started_unix":1796872293,"purpose":"pr-check"}"#)
                .unwrap();
        assert_eq!(o.slot, None);
    }
}

#[test]
fn deliveries_let_go_out_of_the_release_limits_are_hard_failures() {
    use crate::detect::delivery_missed;
    let careless = |heli: f64, lands: f64| {
        format!(
            "delivery: 7 lets go 10.4 m across from its point (careless: helicopter {heli:.1} m across, limit 30; landing reckoned {lands:.1} m across, limit 15)"
        )
    };
    // Kept to the limits: none.
    assert_eq!(delivery_missed(&careless(12.0, 9.0)), None);
    assert_eq!(
        delivery_missed("delivery: 7 lets go 1.3 m across from its point (careful, limit 2)"),
        None
    );
    assert_eq!(
        delivery_missed(
            "delivery: 7 lets go of 9 (a vehicle) at [1.0, 2.0, 3.0], 0.5 m over the drop point [1.0, 2.0, 3.0]"
        ),
        None
    );
    // Out of them, or late.
    assert!(delivery_missed(&careless(31.0, 9.0)).is_some());
    assert!(delivery_missed(&careless(12.0, 16.0)).is_some());
    assert!(
        delivery_missed("delivery: 7 lets go 58.9 m across from its point (careful, limit 2)")
            .unwrap()
            .contains("58.9 m across, limit 2")
    );
    // On a cable the 360 judges the winch, and the load by whether it hangs
    // steady under it (0x822AFA18, 0x822BCDC8): the load may lie further
    // off, up to 4 m.
    let careful = |load: f64, winch: f64, after: &str| {
        delivery_missed(&format!(
            "delivery: 7 lets go {load:.1} m across from its point (careful, limit 2), its winch {winch:.1} m across{after}"
        ))
    };
    for after in ["", ", its load steady"] {
        assert_eq!(careful(2.2, 0.2, after), None);
        assert_eq!(careful(2.7, 1.0, after), None);
        assert!(
            careful(1.3, 2.4, after)
                .unwrap()
                .contains("its winch 2.4 m")
        );
        assert!(
            careful(518.2, 0.1, after)
                .unwrap()
                .contains("its load 518.2 m")
        );
    }
    assert!(careful(1.3, 0.2, ", its load unsteady").is_some());
    // Lost on the way: no let-go line comes at all.
    assert!(
        delivery_missed(
            "delivery: 7 lost its load off its cable, itself 50.1 m across from its point"
        )
        .is_some()
    );
    assert!(delivery_missed("delivery: 7 lets go late, its delivery not done in 180 s").is_some());

    // In a run that completes, a late let-go still fails it, on its own.
    let log = passing_log().replace(
        "autoplay: contract 1",
        "delivery: 7 lets go late, its delivery not done in 180 s\ndelivery: 7 lets go 58.9 m across from its point (careful, limit 2)\nautoplay: contract 1",
    );
    let a = analyse(&log, &clean(), &th());
    assert_eq!(kinds(&a.failures), vec![Kind::DeliveryMissed]);
    assert_eq!(issue_kinds(&a.failures), vec![Kind::DeliveryMissed]);
    assert!(
        a.failures[0]
            .detail
            .starts_with("2 delivery load(s) lost or let go out of the release limits, "),
        "{}",
        a.failures[0].detail
    );
    // One within the limits passes.
    let log = passing_log().replace(
        "autoplay: contract 1",
        &format!("{}\nautoplay: contract 1", careless(12.0, 9.0)),
    );
    assert_eq!(analyse(&log, &clean(), &th()).failures, vec![]);
}

// ---- the public results summary ----------------------------------------

fn slot_night(run_id: &str, results: Vec<RunResult>) -> Night {
    let mut n = night(results);
    n.run_id = run_id.into();
    n
}

#[test]
fn a_nights_runners_are_summed_once_per_contract() {
    use crate::summary::entries;
    let a = slot_night(
        "20261215-0602Z-gpu0",
        vec![
            result("PmcCon004", Outcome::Pass, &[]),
            result("PirCon001", Outcome::Fail, &[Kind::Stuck]),
            RunResult::skipped("GurCon001", "window"),
        ],
    );
    let b = slot_night(
        "20261215-0602Z-gpu1s",
        vec![
            result("GurCon001", Outcome::Fail, &[Kind::Timeout]),
            result("ChiCon001", Outcome::Aborted, &[]),
            RunResult::skipped("OilCon002", "window"),
        ],
    );
    let other = slot_night(
        "20261214-0607Z-gpu0",
        vec![result("PirCon001", Outcome::Pass, &[])],
    );
    let es = entries(&[a, b, other]);
    assert_eq!(es.len(), 2);
    assert_eq!(es[0].date, "2026-12-14");
    let e = &es[1];
    assert_eq!(e.night, "20261215-0602Z");
    assert_eq!(e.date, "2026-12-15");
    assert_eq!((e.passed, e.failed, e.aborted, e.played), (1, 2, 1, 4));
    assert_eq!(e.listed, 5);
    assert_eq!(e.pass, vec!["PmcCon004".to_string()]);
    assert_eq!(e.fail["GurCon001"], vec!["timeout".to_string()]);
    assert_eq!(e.fail["PirCon001"], vec!["stuck".to_string()]);
}

#[test]
fn the_summary_keeps_first_completions_and_round_trips() {
    use crate::summary::{FULL_NIGHTS, History, body, entries, parse};
    let mut h = History::default();
    for d in 1..=(FULL_NIGHTS as u32 + 5) {
        let id = if d == 2 { "PirCon001" } else { "VzaCon001" };
        let n = slot_night(
            &format!("202611{:02}-0600Z", d.min(30)),
            vec![result(id, Outcome::Pass, &[])],
        );
        h.add(entries(&[n]));
    }
    // Night 30 was added six times: replaced, not repeated.
    assert_eq!(h.nights.len(), 30);
    assert_eq!(h.first_pass["PirCon001"], "2026-11-02");
    assert_eq!(h.first_pass["VzaCon001"], "2026-11-01");
    let b = body(&h);
    assert!(b.contains("not playtests"), "{b}");
    let back = parse(&b).expect("data block");
    assert_eq!(back, h);
    // A trimmed night's lists are gone but its first completion stays.
    let mut more = back.clone();
    for d in 1..=FULL_NIGHTS as u32 {
        let n = slot_night(
            &format!("202612{d:02}-0600Z"),
            vec![result("VzaCon001", Outcome::Pass, &[])],
        );
        more.add(entries(&[n]));
    }
    assert!(more.nights[0].pass.is_empty());
    assert_eq!(more.first_pass["PirCon001"], "2026-11-02");
}

#[test]
fn the_summary_body_fits_an_issue() {
    use crate::summary::{BODY_LIMIT, History, body, entries, parse};
    let mut h = History::default();
    for d in 1..=60u32 {
        let rs = (0..52)
            .map(|i| {
                result(
                    &format!("PirCon{i:03}"),
                    Outcome::Fail,
                    &[Kind::Stuck, Kind::FpsCliff, Kind::Timeout],
                )
            })
            .collect();
        let n = slot_night(
            &format!("2026{:02}{:02}-0600Z", 10 + d / 28, 1 + d % 28),
            rs,
        );
        h.add(entries(&[n]));
    }
    let b = body(&h);
    assert!(b.len() <= BODY_LIMIT, "{} bytes", b.len());
    assert_eq!(parse(&b).expect("data").nights.len(), 60);
}
