//! The log alarms over synthetic logs: for each, a fault it reports with
//! when it was first seen, and the same lines in their normal amount.

use crate::alarms::{KNOWN_UNPORTED, scan};
use crate::detect::{Exit, Killed, Kind, Thresholds, analyse, issue_kinds};

/// The kinds a log sets off.
fn kinds(log: &str) -> Vec<Kind> {
    scan(log, &Thresholds::default())
        .iter()
        .map(|f| f.kind)
        .collect()
}

/// `line` told `t` seconds into play.
fn at(t: f64, line: &str) -> String {
    format!("autoplay {t:.1} s: at [1.0, -30.0, 4.0], on foot\n{line}\n")
}

/// That `log` sets off `kind` alone, first seen at `t` s and line `n`.
fn alarm(log: &str, kind: Kind, t: f64, n: usize) {
    let fs = scan(log, &Thresholds::default());
    assert_eq!(fs.iter().map(|f| f.kind).collect::<Vec<_>>(), [kind]);
    assert_eq!(fs[0].at, Some(t), "{}", fs[0].detail);
    assert!(
        fs[0].detail.contains(&format!("log line {n}")),
        "{}",
        fs[0].detail
    );
}

fn quiet(log: &str) {
    assert_eq!(kinds(log), [], "{log}");
}

#[test]
fn a_voice_line_not_found_is_one_alarm() {
    let lost =
        "voice: line A-Freeplay-1 (#40) is in no voice set or bank read (0 banks: []): not heard";
    alarm(
        &(at(5.0, "x") + &at(9.0, lost) + &at(20.0, lost)),
        Kind::VoiceMissing,
        9.0,
        4,
    );
    quiet(&at(9.0, "voice: line A-Mission-1 (#40), stream 12, 2.5 s"));
    quiet(&at(9.0, "voice: line A-Briefing-1 (#41), bank vo_a, 2.5 s"));
}

#[test]
fn a_voice_line_asked_for_while_a_bank_loads_is_normal() {
    let (lost, read) = (LOST, READ);
    quiet(&(at(9.0, lost) + &at(12.0, read)));
    // Read before it, or long after: the line is in no bank.
    let log = at(5.0, read) + &at(9.0, lost) + &at(60.0, read);
    alarm(&log, Kind::VoiceMissing, 9.0, 4);
    // The limit itself: 10 s after is still soon, 11 s is not.
    quiet(&(at(9.0, lost) + &at(19.0, read)));
    alarm(
        &(at(9.0, lost) + &at(20.0, read)),
        Kind::VoiceMissing,
        9.0,
        2,
    );
}

const LOST: &str =
    "voice: line A-Briefing-1 (#40) is in no voice set or bank read (0 banks: []): not heard";
const READ: &str = "voice bank: vo_a.english read: 1 tables, 9 lines, 9 sounds";
const AGAIN: &str = "start again: FrontEnd: the old world gone in 7.4s, the new one up in 13.5s\n";

#[test]
fn a_restart_keeps_the_voice_lines_missed_before_it() {
    // By the time going back alone, by the line alone, and by both; the
    // new world's banks are read at once, or past the old world's time.
    for log in [
        at(300.0, LOST) + &at(2.0, READ),
        at(300.0, LOST) + AGAIN + READ + "\n",
        at(300.0, LOST) + AGAIN + &at(2.0, READ),
        at(300.0, LOST) + AGAIN + &at(305.0, READ),
        at(300.0, LOST) + &at(2.0, "x") + &at(305.0, READ),
    ] {
        alarm(&log, Kind::VoiceMissing, 300.0, 2);
    }
    // Every world's misses are counted, the first one's place told.
    let log = at(300.0, LOST) + AGAIN + &at(2.0, READ) + &at(50.0, LOST) + AGAIN + READ;
    let fs = scan(&log, &Thresholds::default());
    assert_eq!(fs.len(), 1);
    assert!(
        fs[0].detail.starts_with("2 voice line(s)"),
        "{}",
        fs[0].detail
    );
    assert_eq!(fs[0].at, Some(300.0));
}

#[test]
fn a_bank_still_loading_after_a_restart_is_normal() {
    quiet(&(at(300.0, "x") + AGAIN + LOST + "\n" + READ + "\n"));
    quiet(&(at(300.0, "x") + AGAIN + &at(2.0, LOST) + &at(5.0, READ)));
    // Excused before the restart, it stays so.
    quiet(&(at(300.0, LOST) + &at(303.0, READ) + AGAIN + &at(2.0, READ)));
}

#[test]
fn a_voice_line_missed_before_any_time_is_told() {
    let missed = |log: &str| {
        let fs = scan(log, &Thresholds::default());
        assert_eq!(
            fs.iter().map(|f| f.kind).collect::<Vec<_>>(),
            [Kind::VoiceMissing]
        );
        assert_eq!(fs[0].at, None);
        assert!(fs[0].detail.contains("at log line 1"), "{}", fs[0].detail);
    };
    missed(&format!("{LOST}\n{}", at(900.0, READ)));
    missed(&format!("{LOST}\n{}", at(2.0, READ)));
    // The bank read before any time too: it was loading.
    quiet(&format!("{LOST}\n{READ}\n{}", at(5.0, "x")));
}

#[test]
fn a_failed_throw_check_is_an_alarm() {
    let line = |word: &str| {
        format!(
            "throw-check: {word} (in hand 0 of 41 steps, 41 before it appeared, 0 gaps; it goes from the raised left hand)"
        )
    };
    alarm(&at(30.0, &line("FAIL")), Kind::ThrowCheck, 30.0, 2);
    quiet(&at(30.0, &line("PASS")));
}

#[test]
fn a_box_the_hud_cannot_draw_is_an_alarm() {
    let map = "autoplay: at the transit map, of 2 zones she picks option 2";
    let only = "autoplay: only autoplay answers this Transit box: the HUD can't draw it";
    alarm(&(at(700.0, map) + only + "\n"), Kind::UndrawnBox, 700.0, 3);
    alarm(
        &at(7.0, "hud: dialog box 12 Transit: the HUD has no dialog box"),
        Kind::UndrawnBox,
        7.0,
        2,
    );
    // Drawn by the HUD: autoplay's answer alone is nothing.
    quiet(&at(700.0, map));
}

const REFUSED: &str =
    "mission: she calls in Crate: false (she has cash 200, fuel 100; it costs Some((50.0, 10.0)))";
const TAKEN: &str =
    "mission: she calls in Crate: true (she has cash 200, fuel 100; it costs Some((50.0, 10.0)))";
const OUT: &str = "delivery: 42 flies its helicopter by its AI pilot";
const HOME: &str = "delivery: 42 flies out of sight on its way home";

#[test]
fn support_refused_with_the_helicopter_in_is_an_alarm() {
    let log = at(10.0, TAKEN)
        + &at(20.0, OUT)
        + &at(90.0, HOME)
        + &at(100.0, REFUSED)
        + &at(110.0, "mission: support Crate called in: false");
    alarm(&log, Kind::SupportRefused, 100.0, 8);
    // A helicopter that never says it went home stops excusing them.
    let log = at(20.0, OUT) + &at(400.0, REFUSED) + &at(410.0, REFUSED);
    alarm(&log, Kind::SupportRefused, 400.0, 4);
}

#[test]
fn support_refused_for_a_reason_is_normal() {
    // The helicopter of an earlier call is out, or just called.
    quiet(
        &(at(10.0, TAKEN)
            + &at(15.0, REFUSED)
            + &at(20.0, OUT)
            + &at(50.0, REFUSED)
            + &at(60.0, REFUSED)
            + &at(90.0, HOME)),
    );
    // She can't pay.
    let poor = "mission: she calls in Crate: false (she has cash 20, fuel 100; it costs Some((50.0, 10.0)))";
    quiet(&(at(10.0, poor) + &at(20.0, poor) + &at(30.0, poor)));
    // A single one, and calls taken.
    quiet(&(at(10.0, REFUSED) + &at(60.0, TAKEN) + &at(120.0, TAKEN)));
}

const RESTING: &str = r#"mission: the call is refused, she is told "[red][PDA.Support.denied.denied] Crate: Copter unavailable""#;
const NO_REASON: &str =
    r#"mission: the call is refused, she is told "[red][PDA.Support.denied.denied] Crate""#;

#[test]
fn support_refused_while_the_pilot_rests_is_normal() {
    let refused = |t: f64, why: &str| at(t, REFUSED) + why + "\n";
    let flown = at(10.0, TAKEN) + &at(20.0, OUT) + &at(90.0, HOME);
    quiet(&(flown.clone() + &refused(100.0, RESTING) + &refused(110.0, RESTING)));
    // No reason given: counted, and one good reason clears one refusal only.
    alarm(
        &(flown.clone() + &refused(100.0, NO_REASON) + &refused(110.0, NO_REASON)),
        Kind::SupportRefused,
        100.0,
        8,
    );
    alarm(
        &(flown.clone()
            + &refused(100.0, NO_REASON)
            + &refused(105.0, RESTING)
            + &refused(110.0, NO_REASON)),
        Kind::SupportRefused,
        100.0,
        8,
    );
    // Out long after anyone flew, or with nobody ever having: stuck.
    alarm(
        &(flown + &refused(400.0, RESTING) + &refused(410.0, RESTING)),
        Kind::SupportRefused,
        400.0,
        8,
    );
    alarm(
        &(refused(100.0, RESTING) + &refused(110.0, RESTING)),
        Kind::SupportRefused,
        100.0,
        2,
    );
}

// What PRs 1716 and 1717 say in ordinary play, each more than any limit.
#[test]
fn the_transit_map_and_support_menus_lines_are_normal() {
    let mut log = String::new();
    for i in 0..20 {
        for line in [
            "autoplay: at the transit map, of 3 zones she picks option 2",
            "mission: dialog box 12: option 2 picked",
            "mission: no game HUD to show the transit map: left",
            r#"mission: the scripts refuse her mark ("basic"), and she is told so"#,
            RESTING,
            NO_REASON,
        ] {
            log += &at(100.0 + f64::from(i), line);
        }
    }
    quiet(&log);
}

#[test]
fn a_spawner_that_keeps_finding_no_room_is_an_alarm() {
    let said =
        "traffic 0x1a2b (PointTraffic_A) in reach but not out: no room; list [(\"Car\", 1.0)]";
    let still =
        |n: u32| format!("traffic 0x1a2b: still no room after {n} s: 8 standing and 0 moving out");
    let mut log = at(100.0, said);
    for n in 1..=4 {
        log += &at(100.0 + 60.0 * f64::from(n), &still(60 * n));
    }
    quiet(&log);
    log += &at(400.0, &still(300));
    alarm(&log, Kind::TrafficNoRoom, 100.0, 2);
    // Many spawners turned away once each: a busy place.
    let many: String = (0..20)
        .map(|i| at(100.0, &said.replace("1a2b", &format!("1a{i:02}"))))
        .collect();
    quiet(&many);
}

/// A spawner's line as m2-alpha's spawn_log.rs words it since PR 1721.
fn stands(id: &str, asked: u32, why: &str) -> String {
    format!("spawner vehicle 0x{id} (Roadblock): keeps 1, asked for {asked}, made {asked}: {why}")
}

const STARVED: &str = "no room among the live spawners";

// A spawner's reason is told once, when it changes, and again after a load.
#[test]
fn a_spawner_that_stands_without_room_is_an_alarm() {
    let log = at(100.0, &stands("1a2b", 0, STARVED));
    quiet(&(log.clone() + &at(399.0, "x")));
    // Said once; the log's end is five minutes on.
    alarm(
        &(log.clone() + &at(400.0, "x")),
        Kind::TrafficNoRoom,
        100.0,
        2,
    );
    // Told again with the same reason, or others told of: still it.
    let log = log + &at(200.0, &stands("1a2b", 1, STARVED)) + &at(250.0, &stands("3c", 0, "sent"));
    alarm(&(log + &at(400.0, "x")), Kind::TrafficNoRoom, 100.0, 2);
}

#[test]
fn a_spawner_that_gets_room_or_sleeps_is_normal() {
    for why in ["its one is loading", "its owner is asleep"] {
        quiet(
            &(at(100.0, &stands("1a2b", 0, STARVED))
                + &at(390.0, &stands("1a2b", 1, why))
                + &at(900.0, "x")),
        );
    }
    // The time told and its end in one step of the log.
    quiet(&format!(
        "{}{}\n{}",
        at(100.0, &stands("1a2b", 0, STARVED)),
        "autoplay 399.0 s: at [1.0, -30.0, 4.0], on foot",
        at(399.0, &stands("1a2b", 1, "its one is out")) + &at(900.0, "x")
    ));
    // Without room twice, neither for long; a load or a new world between.
    let twice = |between: &str| {
        at(100.0, &stands("1a2b", 0, STARVED))
            + between
            + &at(300.0, &stands("1a2b", 1, STARVED))
            + &at(500.0, "x")
    };
    quiet(&twice(&at(200.0, &stands("1a2b", 1, "its one is out"))));
    quiet(&twice("load reset: 0 pursuits given up\n"));
    quiet(&(at(700.0, &stands("1a2b", 0, STARVED)) + AGAIN + &at(1100.0, "x")));
    // Only a reason counts, and only the vehicles': the line for them all.
    quiet(
        &(at(
            100.0,
            "spawners vehicle: 9 seen, asked for 0, made 0; 9 no room among the live spawners",
        ) + &at(900.0, "x")),
    );
}

// A retry or a loaded save: the time starts afresh, from the line the game
// says again after it.
#[test]
fn a_spawner_still_starved_after_a_load_is_an_alarm() {
    let log = at(100.0, &stands("1a2b", 0, STARVED))
        + &at(200.0, "load reset: 0 pursuits given up")
        + &at(210.0, &stands("1a2b", 0, STARVED));
    quiet(&(log.clone() + &at(509.0, "x")));
    alarm(&(log + &at(510.0, "x")), Kind::TrafficNoRoom, 210.0, 6);
}

// What PRs 1724, 1725 and 1726 say in ordinary play, each more than any
// limit: the beacon's route, C4 taken up, voice lines found by other ways
// and the start's banks.
#[test]
fn the_beacons_c4s_and_voice_banks_lines_are_normal() {
    let mut log = String::new();
    for i in 0..20 {
        for line in [
            "gps: the beacon set at [2788, -384]",
            "gps: the scripts told of the beacon: runtime error: no widget",
            "gps: the minimap draws 0 pieces of the route's 12 points, 150 m to the rim, her at [1, 2], heading 90",
            "minimap: the disc's layers: none",
            "pickup: she takes Ammo Pickup (1xC4) (0x3): 0 rounds for her Carbine, 0 for her nothing, 0 grenades, 1 C4, 0 mines, 0 health; she has 30+90, None, 0 grenades, 1 C4, 0 mines",
            "sound: voice group 0000abcd of set 0000ef01: 3 variants (Random), plays stream 7",
            "voice: line Ewan-Lost-1 (#4), stream 7, 1.2 s, by the cue list of set 0000ef01",
            "voice: line Ewan-Lost-2 (#5), bank vo_ewan.english, 1.2 s, 2 sounds mixed by set 0000ef01",
            "voice bank: vo_ewan.english read: 1 tables, 40 lines, 40 sounds",
            "voice bank: vo_ewan.english let go",
        ] {
            log += &at(100.0 + f64::from(i), line);
        }
    }
    quiet(&log);
}

// PR 1726's longer line for one not found, and what its search of the whole
// file adds later: one line missed, not three.
#[test]
fn a_voice_line_sought_in_the_whole_file_is_missed_once() {
    let log = at(
        100.0,
        "voice: line Ewan-Lost-1 (#4, 0000abcd) is in no voice set or bank read (1 banks: [\"vo_ewan.english\"]): not heard; 30 voice sets read; its speaker's, vo_ewan (inferred from its name), not among them; no cue list names it",
    ) + &at(
        101.0,
        "voice: line Ewan-Lost-1: named nowhere in English.wad (900 blocks read)",
    ) + &at(102.0, "voice: line Ewan-Lost-1: in English.wad, a block");
    alarm(&log, Kind::VoiceMissing, 100.0, 2);
    assert!(
        scan(&log, &Thresholds::default())[0]
            .detail
            .starts_with("1 voice line(s)")
    );
}

fn pace(t: f64, vehicles: u32) -> String {
    format!(
        "pace: autoplay {t:.0} s of play: 2.00 s of play a second, 10.0 ms a tick, 30 people, {vehicles} vehicles ({vehicles} placed), game alone 9.0 ms a tick; ms a tick: x 1\n"
    )
}

#[test]
fn a_vehicle_count_that_only_climbs_is_an_alarm() {
    let log: String = [20, 35, 48, 61, 77, 91, 110, 113]
        .iter()
        .enumerate()
        .map(|(i, &n)| at(60.0 * (i + 1) as f64, "x") + &pace(60.0 * (i + 1) as f64, n))
        .collect();
    // Reported where it passed the limit.
    alarm(&log, Kind::VehicleClimb, 420.0, 21);
    // The windowed line reads the same.
    let windowed: String = [20, 110]
        .iter()
        .map(|n| {
            format!("pace: 39 fps over 30 s, 1% low 3 fps; at (1, 2), {n} vehicles, 0 people\n")
        })
        .collect();
    assert_eq!(kinds(&windowed), [Kind::VehicleClimb]);
}

#[test]
fn a_vehicle_count_that_fills_or_falls_is_normal() {
    let run = |ns: &[u32]| -> String { ns.iter().map(|&n| pace(60.0, n)).collect() };
    // A town filling up; a crowded place all along; one left and met again.
    quiet(&run(&[2, 20, 35, 55, 56, 56, 84]));
    quiet(&run(&[90, 101, 104, 99, 108]));
    quiet(&run(&[20, 60, 95, 45, 80, 102]));
}

fn spawned(id: &str) -> String {
    format!("traffic 0x{id} (PointTraffic_A): Car as Car at (1, -2, 3), crew []")
}

#[test]
fn a_spawner_that_runs_away_is_an_alarm() {
    let log: String = (0..5)
        .map(|i| at(100.0 + f64::from(i), &spawned("1a2b")))
        .collect();
    alarm(&log, Kind::SpawnerRunaway, 100.0, 2);
}

#[test]
fn spawners_at_their_cycle_are_normal() {
    // Three in a minute, more over a longer time, several spawners at once.
    let mut log: String = (0..3)
        .map(|i| at(100.0 + f64::from(i), &spawned("1a2b")))
        .collect();
    for i in 0..10 {
        log += &at(200.0 + 30.0 * f64::from(i), &spawned("1a2b"));
        log += &at(200.0 + 30.0 * f64::from(i), &spawned(&format!("2b{i:02}")));
    }
    // The road's own traffic uses its places over and over.
    for _ in 0..10 {
        log += "road traffic 0xf2000001: Car as Car at (1, -2, 3) on road 0xb0156 (Dense, wants 6), crew []\n";
    }
    // A load places them afresh.
    log += &at(600.0, &spawned("3c3c"));
    log += &spawned("3c3c");
    log += "\nload reset: 0 pursuits given up\n";
    log += &(spawned("3c3c") + "\n" + &spawned("3c3c") + "\n");
    quiet(&log);
}

fn blast(peak: &str) -> String {
    format!(
        "sound: the second after a blast or a break: mix peak {peak} (over 1 clips), most voices 9, effect sounds started 0 (most 0 in a frame): "
    )
}

#[test]
fn a_mix_that_stays_over_full_scale_is_an_alarm() {
    let fires =
        "sound: fires: most 3 playing at once (0 copies held back), mix peak 1.31 (over 1 clips)";
    let mut log = at(10.0, &blast("0.90"));
    for t in [20.0, 30.0, 40.0, 50.0] {
        log += &at(t, &blast("1.20"));
    }
    log += &at(60.0, fires);
    alarm(&log, Kind::MixClipping, 20.0, 4);
}

/// Builds with the mix's limiter give the peak after it and before it: the
/// one before it says how loud the mix was.
#[test]
fn a_limited_mix_is_judged_by_its_peak_before_the_limiter() {
    let log = |before: &str| -> String {
        [10.0, 20.0, 30.0, 40.0, 50.0]
            .map(|t| {
                at(
                    t,
                    &format!(
                        "sound: fires: most 3 playing at once (0 copies held back), mix peak \
                         1.00 (over 1 clips), {before} before the limiter, most waves 12 of 32"
                    ),
                )
            })
            .concat()
    };
    alarm(&log("1.40"), Kind::MixClipping, 10.0, 2);
    quiet(&log("0.95"));
}

#[test]
fn a_few_loud_blasts_are_normal() {
    let log: String = [
        "1.70", "1.20", "1.10", "1.05", "1.00", "1.30", "1.30", "0.80",
    ]
    .iter()
    .map(|p| at(10.0, &blast(p)))
    .collect();
    quiet(&log);
}

#[test]
fn a_character_never_drawn_in_a_scene_is_an_alarm() {
    let cannot = "raw-clip: 0x4d cannot play idle: no such character drawn; it runs Some(3.3) s";
    let yet = "raw-clip: 0x4d plays idle (3.34 s, not drawn yet)";
    let log = at(50.0, cannot) + &at(53.0, yet) + &at(56.0, yet) + &at(59.0, cannot);
    alarm(&log, Kind::UndrawnCharacter, 50.0, 2);
    // Drawn a moment after the scene began, and one prop with no body.
    let log = at(50.0, yet)
        + &at(51.0, yet)
        + "raw-clip: 0x4d drawn 1.2 s into idle: posed in it\n"
        + &at(53.0, yet)
        + "raw-clip: 0x4d plays idle (3.34 s)\n"
        + &at(56.0, yet)
        + &at(
            56.0,
            "raw-clip: 0x99 cannot play talk: no such character drawn; it runs None s",
        );
    quiet(&log);
}

const SCENE: &str = "mission: cinematic mode on: her controls are the scene's";

#[test]
fn a_new_unported_native_before_a_scene_is_an_alarm() {
    let new = "script: unported native Pg.NewThing called from MrxBriefing:12";
    let log = at(100.0, new) + &at(110.0, SCENE);
    alarm(&log, Kind::NewUnportedNative, 100.0, 2);
    let f = &scan(&log, &Thresholds::default())[0];
    assert!(f.detail.contains("Pg.NewThing"), "{}", f.detail);
    // Within the scene too.
    alarm(
        &(at(100.0, SCENE) + &at(105.0, new)),
        Kind::NewUnportedNative,
        105.0,
        4,
    );
    // Long before one, after one, or with none.
    quiet(&(at(10.0, new) + &at(100.0, SCENE)));
    let over = "mission: cinematic mode off: her controls are hers again";
    quiet(&(at(10.0, SCENE) + &at(20.0, over) + &at(30.0, new)));
}

#[test]
fn the_known_unported_natives_are_normal_before_a_scene() {
    let mut log = String::new();
    for n in KNOWN_UNPORTED {
        log += &at(
            100.0,
            &format!("script: unported native {n} called from A:1"),
        );
    }
    quiet(&(log + &at(101.0, SCENE)));
}

#[test]
fn a_death_the_scripts_leave_is_an_alarm() {
    let died = "death: she died (player joined: true; a script watches her death: true)";
    alarm(
        &(at(200.0, died)
            + &at(
                230.0,
                "death: no revive from the scripts in 30 s: the alpha stands her up",
            )),
        Kind::NoRevive,
        230.0,
        4,
    );
    quiet(
        &(at(200.0, died)
            + &at(
                206.0,
                "death: the scripts revive her with 50.0 at [1, 2, 3] (the sickbay's RiseFromYourGrave)",
            )),
    );
}

const QUIT: &str =
    "autoplay 60.0 s: at [1.0, -30.0, 4.0], on foot\npause: Quit: back to the front end\n";

#[test]
fn a_quit_that_never_ends_is_its_own_failure() {
    let th = Thresholds::default();
    let hung = Exit {
        code: None,
        killed: Some(Killed::Hang),
        wall_seconds: 100.0,
    };
    // What the old world still says as it goes is no end of the quit.
    let log = format!("{QUIT}hud events at end: GuiUpdate 1/1\n");
    for exit in [hung, Exit::default()] {
        let a = analyse(&log, &exit, &th);
        let f = &a.failures[0];
        assert_eq!((f.kind, f.at), (Kind::QuitHung, Some(60.0)));
        assert!(f.detail.contains("log line 2"), "{}", f.detail);
        assert_eq!(issue_kinds(&a.failures), [Kind::QuitHung]);
    }
}

#[test]
fn a_quit_that_ends_is_normal() {
    let th = Thresholds::default();
    let none = |log: &str, exit: &Exit| {
        let a = analyse(log, exit, &th);
        assert!(a.failures.iter().all(|f| f.kind != Kind::QuitHung));
    };
    // Back at the main menu, or the process ended.
    let back = "start again: FrontEnd: the old world gone in 7.4s, the new one up in 13.5s\n";
    none(&format!("{QUIT}{back}"), &Exit::default());
    let ended = Exit {
        code: Some(0),
        ..Exit::default()
    };
    none(QUIT, &ended);
    // A hang after the quit is over is a plain one.
    let hung = Exit {
        killed: Some(Killed::Hang),
        ..Exit::default()
    };
    let a = analyse(&format!("{QUIT}{back}"), &hung, &th);
    assert_eq!(a.failures[0].kind, Kind::Hang);
}

#[test]
fn a_players_log_is_timed_by_its_hud() {
    let log = "hud events at 30s: GuiUpdate 9/9\nthrow-check: FAIL (x)\n";
    alarm(log, Kind::ThrowCheck, 30.0, 2);
    // With no clock at all the line number stands.
    let fs = scan("throw-check: FAIL (x)\n", &Thresholds::default());
    assert_eq!(fs[0].at, None);
    assert!(fs[0].detail.ends_with("first at log line 1"));
}

#[test]
fn an_alarm_is_filed_beside_what_stopped_the_contract() {
    let a = analyse(
        "autoplay 700.0 s: at [1.0, -30.0, 4.0], on foot\nthrow-check: FAIL (x)\n",
        &Exit {
            code: Some(0),
            ..Exit::default()
        },
        &Thresholds::default(),
    );
    assert_eq!(issue_kinds(&a.failures), [Kind::Stuck, Kind::ThrowCheck]);
}
