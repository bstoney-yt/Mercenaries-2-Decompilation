//! `--gps-check`: her GPS route on the PDA's map, in the game's own HUD
//! scripts. A made-up road of four points from her to a destination
//! 300 m east, the destination set before the PDA is open (as a
//! mission's is), then the PDA opened. The map draws the route's lines
//! only if they reach it: the 360 sends them to the PDA's own movie,
//! which passes them to its map, and sends them again every 15 s
//! (`GameHud`'s `gps_line`). No world and no pictures; its numbers only
//! measure.

use std::sync::Arc;
use std::time::Duration;

use m2_engine::Install;
use m2_engine::gps_route::{GpsRoute, JunctionIn, RoadGraph, RoadIn};
use m2_math::glam::Vec3;

use crate::gamehud::{GameHud, HudState};
use crate::hero::Hero;

const DT: f32 = 1.0 / 30.0;
/// The longest the HUD's scripts are waited for, frames.
const LOAD: u32 = 600;
/// Where she is, and the destination: 300 m east of her.
const HER: [f32; 3] = [2300.0, 20.0, 900.0];
const DEST: [f32; 2] = [2600.0, 900.0];
/// How long the map is watched once the PDA is open: one wait of the
/// GPS step's (15 s) and a second.
const WATCH: f32 = 16.0;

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

    state.gps_dest = Some(DEST);
    play(&mut hud, &state, 1.0);
    state.support.pda = true;
    let mut first = None;
    let mut drawn = 0;
    let mut t = 0.0;
    while t < WATCH {
        play(&mut hud, &state, 0.5);
        t += 0.5;
        drawn = hud.pda_marks().gps_lines;
        if drawn > 0 && first.is_none() {
            first = Some(t);
        }
    }
    let ok = lines > 0 && drawn == lines;
    eprintln!(
        "gps-check: {}: the route makes {lines} lines; the map draws {drawn} \
         (first {first:?} s after the PDA opened)",
        if ok { "PASS" } else { "FAIL" }
    );
    ok
}
