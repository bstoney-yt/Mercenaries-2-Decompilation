//! `--fanfare-check`: the contract-complete panel in the game's own HUD
//! scripts, put up as `MrxTaskContract` does when a contract is done, left
//! to count up and closed with Enter, as Brendan could not (playtest of
//! 12-17: it played its way out and came back for good). No world and no
//! pictures. Its numbers measure; nothing in play uses them.

use std::time::Duration;

use m2_engine::Install;

use crate::gamehud::{GameHud, HudCall, HudState, Plain};
use crate::hero::Hero;

const DT: f32 = 1.0 / 30.0;
/// The longest the HUD's scripts are waited for, frames.
const LOAD: u32 = 600;
/// How long the panel is left to count up and wait, seconds: its movie's
/// count-up takes under 5.
const COUNT_UP: f32 = 8.0;
/// How long it is watched after Enter, seconds.
const WATCH: f32 = 6.0;
/// How soon after Enter it must be closed, seconds.
const CLOSE: f32 = 2.0;

fn call(seq: u64, method: &str, data: Vec<(&str, Plain)>, callback: bool) -> HudCall {
    HudCall {
        seq,
        group: "Fanfare".into(),
        method: method.into(),
        data: Plain::Table(
            data.into_iter()
                .map(|(k, v)| (Plain::Text(k.into()), v))
                .collect(),
        ),
        callback,
    }
}

/// The calls of a contract done for a bonus of 9,000.
fn calls() -> Vec<HudCall> {
    let text = |s: &str| Plain::Text(s.into());
    let item = |seq, what: &str, value| {
        call(
            seq,
            "AddItem",
            vec![
                ("sDescription", text(what)),
                ("sValueType", text("$")),
                ("nValue", Plain::Number(value)),
                ("nPlayer", Plain::Number(1.0)),
            ],
            false,
        )
    };
    vec![
        call(
            1,
            "Create",
            vec![
                ("sType", text("contract")),
                ("sProfileName1", text("Chris")),
            ],
            true,
        ),
        item(2, "[Fanfare.Completion.ContractFee]", 0.0),
        item(3, "[Fanfare.Completion.Bonus]", 9000.0),
        item(4, "[Fanfare.Completion.Total]", 9000.0),
        call(5, "Commence", Vec::new(), false),
    ]
}

/// Runs the check; whether it passed.
pub fn run(install: &Install) -> bool {
    let mut hud = GameHud::start(install, Hero::Chris, 100.0);
    let ctx = egui::Context::default();
    let state = HudState {
        size: [1280.0, 720.0],
        dt: f64::from(DT),
        hp: 100.0,
        ..HudState::default()
    };
    let mut step = |state: HudState| {
        hud.update_and_wait(&ctx, state, Duration::from_secs(5));
        // The panel's callback may carry her answer (Retry or not).
        let mut told = hud.take_callbacks();
        told.extend(hud.take_callback_args().into_iter().map(|(seq, _)| seq));
        (hud.ready(), hud.fanfare_up(), hud.drawn(), told)
    };
    let mut ready = false;
    for _ in 0..LOAD {
        ready = step(state.clone()).0;
        if ready {
            break;
        }
    }
    for _ in 0..30 {
        step(state.clone());
    }
    let before = step(state.clone()).2;
    let mut up = false;
    for n in 0..(COUNT_UP / DT) as u32 {
        let mut s = state.clone();
        if n == 0 {
            s.hud_calls = calls();
        }
        up = step(s).1;
    }
    // Enter, as the play passes it on: the movie's key and the scripts'
    // button.
    let mut s = state.clone();
    s.keys = vec![(13, true), (13, false)];
    s.buttons = vec!["selection".into()];
    let (mut closed, mut called, mut back) = (None, None, false);
    // The most drawn at once after it: the HUD's boxes hide again by
    // themselves a little later.
    let mut after = 0;
    for n in 0..(WATCH / DT) as u32 {
        let (_, shown, drawn, callbacks) = step(std::mem::replace(&mut s, state.clone()));
        let t = (n + 1) as f32 * DT;
        if callbacks.contains(&1) {
            called.get_or_insert(t);
        }
        if !shown {
            closed.get_or_insert(t);
        }
        back |= shown && closed.is_some();
        if !shown {
            after = after.max(drawn);
        }
    }
    let soon = |t: Option<f32>| t.is_some_and(|t| t < CLOSE);
    let ok = ready && up && soon(closed) && soon(called) && !back && after >= before;
    eprintln!(
        "fanfare-check: scripts ready {ready}; panel up after {COUNT_UP} s {up}; Enter: closed after {closed:?} s, the contract told after {called:?} s, came back {back}; HUD pieces drawn before {before}, after {after}"
    );
    eprintln!("fanfare-check: {}", if ok { "PASS" } else { "FAIL" });
    ok
}
