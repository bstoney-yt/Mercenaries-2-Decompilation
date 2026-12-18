//! `--pda-check`: the PDA's map in the game's own HUD scripts, with an
//! objective near her, one far off and one under her, opened, panned and
//! shut. No world and no pictures. Brendan's playtest of 12-17 had no
//! marks on it at all: the movie leaves placing them to the engine
//! ([`crate::pda_map`]). Its numbers measure; nothing in play uses them.

use std::time::Duration;

use m2_engine::Install;

use crate::gamehud::{GameHud, HudCall, HudState, Plain};
use crate::hero::Hero;
use crate::pda_map::Marks;

const DT: f32 = 1.0 / 30.0;
/// The longest the HUD's scripts are waited for, frames.
const LOAD: u32 = 600;
/// Where she is, and the objectives: hers, 60 m off and 3 km off.
const HER: [f32; 3] = [2300.0, 20.0, 900.0];
const NEAR: [f64; 2] = [2340.0, 945.0];
const FAR: [f64; 2] = [-700.0, 900.0];

fn blip(seq: u64, name: &str, at: [f64; 2]) -> HudCall {
    let text = |s: &str| Plain::Text(s.into());
    HudCall {
        seq,
        group: "Pda.Map".into(),
        method: "AddBlip".into(),
        data: Plain::Table(
            [
                ("sName", text(name)),
                ("sTexture", text("icon_destroy_3_mc")),
                ("nX", Plain::Number(at[0])),
                ("nY", Plain::Number(at[1])),
                ("sLabel", text(name)),
                ("sDesc", text(name)),
            ]
            .into_iter()
            .map(|(k, v)| (text(k), v))
            .collect(),
        ),
        callback: false,
    }
}

/// Where icon `name` is, if it shows inside the window.
fn inside(m: &Marks, name: &str) -> Option<[f32; 2]> {
    let [x, y, w, h] = m.window;
    let (_, at) = m.shown.iter().find(|(n, _)| n == name)?;
    (w > 0.0 && (x..=x + w).contains(&at[0]) && (y..=y + h).contains(&at[1])).then_some(*at)
}

/// Runs the scene; whether the marks are on the map where they should be.
pub fn run(install: &Install) -> bool {
    let ctx = egui::Context::default();
    let mut hud = GameHud::start(install, Hero::Chris, 100.0);
    let mut state = HudState {
        size: [1280.0, 720.0],
        dt: f64::from(DT),
        hp: 100.0,
        position: Some(HER),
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
    state.hud_calls = vec![blip(1, "near", NEAR), blip(2, "far", FAR)];
    play(&mut hud, &state, DT * 1.5);
    state.hud_calls.clear();
    play(&mut hud, &state, 2.0);

    state.support.pda = true;
    play(&mut hud, &state, 3.0);
    let opened = hud.pda_marks().clone();
    let drawn = hud.drawn_with("PDA_map_icons");
    eprintln!("pda-check: opened: {opened:?}, {drawn} pieces drawn");

    // West, with the pad's stick.
    state.stick = [-1.0, 0.0];
    play(&mut hud, &state, 1.0);
    state.stick = [0.0; 2];
    play(&mut hud, &state, 0.5);
    let panned = hud.pda_marks().clone();
    eprintln!("pda-check: panned: {panned:?}");
    // On west to where the movie stops it: what of the window the map
    // leaves bare then, each second (pixels, left, top, right, bottom).
    state.stick = [-1.0, 0.0];
    for second in 1..=8 {
        play(&mut hud, &state, 1.0);
        if let Some((map, window)) = hud.pda_marks().cover {
            let bare = [
                map[0] - window[0],
                map[1] - window[1],
                window[2] - map[2],
                window[3] - map[3],
            ]
            .map(|g| g.max(0.0).round());
            eprintln!("pda-check: west {second} s more: map {map:?}, bare {bare:?}");
        }
    }
    state.stick = [0.0; 2];

    let her = inside(&opened, "player1_mc");
    let near = inside(&opened, "near");
    let far = opened.shown.iter().any(|(n, _)| n == "far");
    // The map slid right under the window, and the marks with it.
    let slid = her
        .zip(inside(&panned, "player1_mc"))
        .map(|(a, b)| b[0] - a[0]);
    let near_slid = near
        .zip(panned.shown.iter().find(|(n, _)| n == "near"))
        .map(|(a, (_, b))| b[0] - a[0]);
    let ok = her.is_some()
        && near.is_some()
        && !far
        && slid.is_some_and(|s| s > 1.0)
        && near_slid.is_none_or(|s| s > 1.0);
    eprintln!(
        "pda-check: {}: her mark {her:?}, the near objective {near:?}, the far one {}, \
         panning west moved them {slid:?} and {near_slid:?}, {drawn} pieces drawn",
        if ok { "PASS" } else { "FAIL" },
        if far { "shown" } else { "off the map" },
    );
    ok
}
