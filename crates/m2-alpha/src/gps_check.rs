//! `--gps-check`: her GPS route on the PDA's map and the minimap, in the
//! game's own HUD scripts, a made-up road of four points from her to a
//! beacon 300 m east. One `PASS` or `FAIL` line for each thing #1639 is
//! about, and one for all. It opens the PDA, has the map's own command
//! set the beacon (`destinationMarker`, taken where the movie's are: the
//! button's press itself is not played), shuts the PDA, opens it again
//! and clears the beacon. No world and no pictures; its numbers only
//! measure.

use std::sync::Arc;
use std::time::Duration;

use m2_engine::Install;
use m2_engine::gps_route::{GpsRoute, JunctionIn, RoadGraph, RoadIn};
use m2_math::glam::Vec3;

use crate::gamehud::{GameHud, HudState, Prim};
use crate::hero::Hero;

const DT: f32 = 1.0 / 30.0;
/// The longest the HUD's scripts are waited for, frames.
const LOAD: u32 = 600;
/// Where she is, and the destination: 300 m east of her.
const HER: [f32; 3] = [2300.0, 20.0, 900.0];
const DEST: [f32; 2] = [2600.0, 900.0];
/// The longest the map may take to draw the lines once the PDA is open,
/// seconds (under the GPS step's own 15; the movie and its map load in it).
const SOON: f32 = 5.0;

/// The made-up road: two junctions, one road between them that bends.
fn road() -> RoadGraph {
    let p = |x: f32, z: f32| Vec3::new(x, 20.0, z);
    let roads = [RoadIn {
        entity: 1,
        ends: [10, 20],
        points: vec![
            p(2305.0, 900.0),
            p(2400.0, 940.0),
            p(2500.0, 860.0),
            p(2595.0, 900.0),
        ],
        open: true,
    }];
    let junctions = [
        JunctionIn {
            entity: 10,
            at: p(2305.0, 900.0),
            roads: vec![1],
        },
        JunctionIn {
            entity: 20,
            at: p(2595.0, 900.0),
            roads: vec![1],
        },
    ];
    RoadGraph::build(&roads, &junctions, &[])
}

/// Runs the scene; whether the map draws her route's lines.
pub fn run(install: &Install) -> bool {
    let ctx = egui::Context::default();
    let mut hud = GameHud::start(install, Hero::Chris, 100.0);
    let graph = Arc::new(road());
    let mut state = HudState {
        size: [1280.0, 720.0],
        dt: f64::from(DT),
        hp: 100.0,
        position: Some(HER),
        road_graph: Some(Arc::clone(&graph)),
        ..HudState::default()
    };
    let play = |hud: &mut GameHud, state: &HudState, seconds: f32| {
        for _ in 0..(seconds / DT) as u32 {
            hud.update_and_wait(&ctx, state.clone(), Duration::from_secs(5));
        }
    };
    for _ in 0..LOAD {
        play(&mut hud, &state, DT * 1.5);
        if hud.ready() {
            break;
        }
    }
    // The lines the route makes, as the step works them out.
    let mut route = GpsRoute::default();
    let to = Vec3::new(DEST[0], 0.0, DEST[1]);
    route.update(&graph, HER.into(), to);
    let lines = route.trail.lines([HER[0], HER[2]]).len();
    // And what is left of them a frame on: the road's first point is at her
    // feet, so behind her.
    route.trail.pass([HER[0], HER[2]]);
    let left = route.trail.lines([HER[0], HER[2]]).len();

    // Until the map draws `want` lines, at most `SOON`.
    let wait = |hud: &mut GameHud, state: &HudState, want: usize| {
        let mut t = 0.0;
        while t < SOON {
            play(hud, state, 0.5);
            t += 0.5;
            if hud.pda_marks().gps_lines == want {
                return Some(t);
            }
        }
        None
    };
    let mut ok = left > 0;
    let mut say = |what: &str, passed: bool, seen: String| {
        ok &= passed;
        let word = if passed { "PASS" } else { "FAIL" };
        eprintln!("gps-check: {what}: {word}: {seen}");
    };

    // A destination there before the PDA is, as a mission's.
    state.gps_dest = Some(DEST);
    play(&mut hud, &state, 1.0);
    state.gps_dest = None;
    state.support.pda = true;
    let t = wait(&mut hud, &state, left);
    say(
        "route on the opened map",
        t.is_some(),
        format!("{left} lines after {t:?} s"),
    );

    // Cleared and set again by the map's own commands.
    let command = |hud: &mut GameHud, state: &mut HudState, name: &str| {
        let arg = format!("{},{}", DEST[0], DEST[1]);
        state.map_commands = vec![(name.into(), arg)];
        play(hud, state, DT * 1.5);
        state.map_commands.clear();
    };
    command(&mut hud, &mut state, "removeDestinationMarker");
    let t = wait(&mut hud, &state, 0);
    say(
        "the map's clear",
        t.is_some(),
        format!("no lines after {t:?} s"),
    );
    command(&mut hud, &mut state, "destinationMarker");
    let t = wait(&mut hud, &state, lines);
    say(
        "the map's beacon",
        t.is_some(),
        format!("{lines} lines after {t:?} s"),
    );
    let set = hud.pda_marks().beacon;

    state.support.pda = false;
    play(&mut hud, &state, 3.0);
    let n = hud.route_drawn();
    say(
        "route on the minimap, PDA shut",
        n > 0,
        format!("{n} pieces"),
    );

    state.support.pda = true;
    let t = wait(&mut hud, &state, left);
    say(
        "route on the map opened again",
        t.is_some(),
        format!("{left} lines after {t:?} s"),
    );
    let back = hud.pda_marks().beacon;
    say(
        "beacon's icon on the map opened again",
        back.is_some(),
        format!("the scripts gave the movie {set:?} as it was set, {back:?} now"),
    );

    // The scripts' own clearing (`Player.ClearGPS`).
    state.gps_clears += 1;
    let t = wait(&mut hud, &state, 0);
    state.support.pda = false;
    play(&mut hud, &state, 3.0);
    let n = hud.route_drawn();
    say(
        "Player.ClearGPS",
        t.is_some() && n == 0,
        format!("no lines after {t:?} s, {n} pieces on the minimap"),
    );
    eprintln!("gps-check: {}", if ok { "PASS" } else { "FAIL" });
    ok
}

/// `--gps-route-check`: how the minimap draws the route on the same
/// made-up road, in the game's own HUD scripts, the PDA shut: untinted
/// white, dashed, its dashes on the move, and from her on, also once she
/// has gone on along it.
pub fn run_look(install: &Install) -> bool {
    let ctx = egui::Context::default();
    let mut hud = GameHud::start(install, Hero::Chris, 100.0);
    let mut state = HudState {
        size: [1280.0, 720.0],
        dt: f64::from(DT),
        hp: 100.0,
        position: Some(HER),
        road_graph: Some(Arc::new(road())),
        ..HudState::default()
    };
    // The pieces drawn after `frames` more.
    let mut after = |state: &HudState, frames: u32| {
        for _ in 0..frames {
            hud.update_and_wait(&ctx, state.clone(), Duration::from_secs(5));
        }
        (hud.ready(), hud.route_pieces())
    };
    for _ in 0..LOAD {
        if after(&state, 1).0 {
            break;
        }
    }
    let mut ok = true;
    let mut say = |what: &str, passed: bool, seen: String| {
        ok &= passed;
        let word = if passed { "PASS" } else { "FAIL" };
        // Not "gps-route-check: ", which is the last line's alone.
        eprintln!("gps-route: {what}: {word}: {seen}");
    };
    state.gps_dest = Some(DEST);
    let first = after(&state, 30).1;
    let later = after(&state, 6).1;
    // Half way along the road, before the step's next go at 15 s.
    state.position = Some([2450.0, 20.0, 900.0]);
    let on = after(&state, 30).1;

    let white = |p: &Prim| p.colour == [1.0; 4];
    say(
        "untinted",
        !first.is_empty() && first.iter().all(white),
        format!(
            "{} pieces, {:?}",
            first.len(),
            first.first().map(|p| p.colour)
        ),
    );
    // How much of the texture's length each piece runs over.
    let runs: Vec<f32> = first.iter().map(|p| p.uv[1][0] - p.uv[0][0]).collect();
    say(
        "dashed",
        runs.iter().any(|r| r.abs() > 0.1),
        format!("over {runs:.2?} of the texture"),
    );
    let u = |pieces: &[Prim]| pieces.first().map(|p| p.uv[0][0]);
    say(
        "on the move",
        matches!((u(&first), u(&later)), (Some(a), Some(b)) if (a - b).abs() > 0.1),
        format!("the texture at {:?}, then {:?}", u(&first), u(&later)),
    );
    // She is the middle of the minimap, wherever she is.
    let start = |pieces: &[Prim]| {
        pieces
            .first()
            .map(|p| [0, 1].map(|i| (p.corners[0][i] + p.corners[3][i]) / 2.0))
    };
    say(
        "from her on",
        matches!((start(&first), start(&on)), (Some(a), Some(b))
            if (a[0] - b[0]).hypot(a[1] - b[1]) < 1.0),
        format!("from {:?}, then from {:?}", start(&first), start(&on)),
    );
    eprintln!("gps-route-check: {}", if ok { "PASS" } else { "FAIL" });
    ok
}
