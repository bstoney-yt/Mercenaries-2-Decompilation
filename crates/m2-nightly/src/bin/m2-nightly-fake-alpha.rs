//! A stand-in for m2-alpha in the runner's tests: it writes a synthetic
//! autoplay log to stderr and behaves by the `--skip-to` contract id
//! (`FakePass`, `FakePanic`, `FakeHang`, `FakeStuck`, `FakeCrash`, `FakeAlarm`,
//! `FakeQuit`, `FakeDies`). It
//! reads no game data and draws nothing. Its first line says which wgpu
//! backend it was told to use and whether it was pinned to a GPU. With
//! `--scenes <file>` it plays each line's run in turn, between m2-alpha's
//! `scene:` lines.

use std::io::Write as _;
use std::time::Duration;

/// Plays one stand-in run by its id; `Some(code)` when it ends the
/// process.
fn play(id: &str) -> Option<i32> {
    let mut e = std::io::stderr();
    let _ = writeln!(e, "autoplay 1.0 s: objectives [\"Go\"]");
    let _ = writeln!(e, "autoplay 2.0 s: at [0.0, -30.0, 0.0], on foot");
    match id {
        "FakeAlarm" => {
            let _ = writeln!(e, "throw-check: FAIL (fake)");
            return play("FakePass");
        }
        "FakeQuit" => {
            let _ = writeln!(e, "pause: Quit: back to the front end");
            std::thread::sleep(Duration::from_secs(600));
        }
        "FakePass" => {
            let _ = writeln!(e, "autoplay 30.0 s: objectives []");
            let _ = writeln!(e, "autoplay: contract 1 completed after 30.0 s of play");
            let _ = writeln!(e, "autoplay: 31.0 s played, 0 hops;");
        }
        // Dies once, takes Retry and finishes.
        "FakeDies" => {
            let _ = writeln!(
                e,
                "death: she died (player joined: true; a script watches her death: true)"
            );
            let _ = writeln!(
                e,
                "autoplay: contract cancelled (1 so far) after 2.5 s of play: by her death"
            );
            let _ = writeln!(
                e,
                "autoplay: she takes Retry on the failed contract's fanfare (HUD call 7, retry 1)"
            );
            return play("FakePass");
        }
        "FakePanic" => {
            let _ = writeln!(
                e,
                "thread 'main' panicked at crates/m2-alpha/src/fake.rs:10:5:"
            );
            let _ = writeln!(e, "boom");
            return Some(101);
        }
        "FakeCrash" => return Some(0xC000_0005_u32 as i32),
        "FakeHang" => std::thread::sleep(Duration::from_secs(600)),
        "FakeStuck" => {
            for t in (10..2000).step_by(10) {
                let _ = writeln!(e, "autoplay {t}.0 s: at [5.0, -30.0, 5.0], on foot");
                let _ = e.flush();
                std::thread::sleep(Duration::from_millis(20));
            }
            std::thread::sleep(Duration::from_secs(600));
        }
        _ => {}
    }
    None
}

fn id_of(args: &[String]) -> String {
    args.iter()
        .position(|a| a == "--skip-to")
        .and_then(|i| args.get(i + 1))
        .cloned()
        .unwrap_or_else(|| "FakePass".into())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut e = std::io::stderr();
    let _ = writeln!(
        e,
        "fake: backend {} noop {} gpu {}",
        std::env::var("WGPU_BACKEND").unwrap_or_else(|_| "default".into()),
        std::env::var("WGPU_NOOP_BACKEND").unwrap_or_else(|_| "0".into()),
        args.iter()
            .position(|a| a == "--gpu")
            .and_then(|i| args.get(i + 1))
            .map_or("unpinned", String::as_str)
    );
    // `--scenes <file>`: each line a name and a run, one after another, as
    // m2-alpha's own (`FakeSkip` is left for a launch of its own, and with a
    // `FakeOld` among them it is an exe from before `--scenes`).
    if let Some(file) = args
        .iter()
        .position(|a| a == "--scenes")
        .and_then(|i| args.get(i + 1))
    {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        if text.contains("FakeOld") {
            let _ = writeln!(e, "error: unknown argument --scenes");
            std::process::exit(2);
        }
        let scenes: Vec<(String, String)> = text
            .lines()
            .filter_map(|l| {
                let words: Vec<String> = l.split_whitespace().map(str::to_string).collect();
                Some((words.first()?.clone(), id_of(&words)))
            })
            .collect();
        for (name, id) in &scenes {
            if id == "FakeSkip" {
                let _ = writeln!(e, "scene: skipped {name}: it runs the mission scripts");
            }
        }
        for (name, id) in scenes.iter().filter(|(_, id)| id != "FakeSkip") {
            let _ = writeln!(e, "scene: begin {name}");
            if let Some(code) = play(id) {
                std::process::exit(code);
            }
            let _ = writeln!(e, "scene: end {name}");
        }
        return;
    }
    if let Some(code) = play(&id_of(&args)) {
        std::process::exit(code);
    }
}
