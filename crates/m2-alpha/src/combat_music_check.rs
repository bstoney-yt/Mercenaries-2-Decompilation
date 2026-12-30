//! `--combat-music-check`: the score as the game's own `MrxMusic` declares
//! it, run with the port's radios and pause menu music: free play with
//! nobody about, three soldiers aware of her, the pause menu in that fight,
//! nobody again, then a fight beside a radio. No world, no pictures and no
//! sound: what is judged is which piece the port asks to be played. Who is
//! aware of her is given, not worked out from soldiers.
//!
//! What must happen, by the scripts' states (`docs/fidelity/gaps/combat-music.md`):
//! `explore` is 30 s long and goes to `none`; three on foot go over the
//! threshold of 2 and the next weighing, every 5 s, goes to `action`; the
//! pause menu gives its piece back; with nobody left `action`'s own
//! weighing, every 15 s, goes to `explore`; and the combat music ends a
//! radio's song.

use std::fs::File;
use std::io::BufReader;

use m2_assets::WadArchive;
use m2_engine::Install;
use m2_engine::music_source::MusicSource;
use m2_game::mission::{GameData, Mission};
use m2_math::glam::Vec3;

use crate::mission::ScoreRun;

/// The step, seconds.
const STEP: f32 = 0.1;
/// The check's own radio playlist and its one song.
const PLAYLIST: &str = "combat_music_check";
const SONG: &str = "combat_music_check_song";

/// Steps `m` with the radios `near` and `aware` hostile people on foot aware
/// of her until `done`: after how long, or `None` past `most` seconds.
fn until(
    (run, m): (&mut ScoreRun, &mut Mission),
    near: &[MusicSource],
    aware: u32,
    most: f32,
    done: impl Fn(&ScoreRun, &Mission) -> bool,
) -> Option<f32> {
    let mut counts = [0; 4];
    counts[m2_game::music_machine::group(0)] = aware;
    let mut t = 0.0;
    while t < most {
        run.step(m, near, counts, STEP);
        t += STEP;
        if done(run, m) {
            return Some(t);
        }
    }
    None
}

/// Whether the score of `m`, its music declared, does all it must.
fn judge(m: &mut Mission) -> bool {
    let mut all = true;
    let mut told = |what: &str, t: Option<f32>| {
        match t {
            Some(t) => eprintln!("combat-music-check: {what} after {t:.1} s"),
            None => eprintln!("combat-music-check: {what}: never"),
        }
        all &= t.is_some();
    };
    let mut run = ScoreRun::default();
    let state = |s: &'static str| move |_: &ScoreRun, m: &Mission| m.music_state() == s;
    // The combat music heard, not only the score's state.
    let fights = |run: &ScoreRun, m: &Mission| {
        m.music_state() == "action" && run.heard.as_deref().is_some_and(|h| h != SONG)
    };
    let t = until((&mut run, m), &[], 0, 40.0, state("none"));
    told("nobody about, the exploring music gives way to silence", t);
    let t = until((&mut run, m), &[], 3, 12.0, fights);
    told("three soldiers aware of her, the combat music", t);
    let piece = run.heard.clone();
    run.pause(m);
    let back = piece.is_some() && run.heard == piece;
    told(
        "the pause menu closed, that piece again",
        back.then_some(0.0),
    );
    let t = until((&mut run, m), &[], 0, 40.0, state("explore"));
    told("nobody left, the exploring music again", t);
    let radio = [MusicSource {
        entity: 1,
        layer: 0,
        at: Vec3::ZERO,
        playlist: m2_assets::name_hash(PLAYLIST),
        reach: 25.0,
    }];
    let song = |run: &ScoreRun, _: &Mission| run.heard.as_deref() == Some(SONG);
    let t = until((&mut run, m), &radio, 0, 10.0, song);
    told("a radio in reach, its song", t);
    let t = until((&mut run, m), &radio, 3, 12.0, fights);
    told("three soldiers aware of her there, the combat music", t);
    all
}

/// Fills the check's radio playlist and starts free play's music in `m`.
fn begin(m: &mut Mission, enter: &str) -> Result<(), String> {
    m.run(
        &format!(
            "Sound.AddMusicSourcePlaylist('{PLAYLIST}', 0)
             Sound.AddCueToMusicSourcePlaylist('{PLAYLIST}', '{SONG}')
             {enter}"
        ),
        "combat music check",
    )
    .map_err(|e| e.to_string())
}

fn declared(install: &Install) -> Result<Mission, String> {
    let wad = install.world_archive();
    let file = File::open(&wad).map_err(|e| format!("{}: {e}", wad.display()))?;
    let data = WadArchive::open(BufReader::new(file))
        .map_err(|e| e.to_string())
        .and_then(|mut w| GameData::read(&mut w).map_err(|e| e.to_string()))?;
    let mut m = Mission::new(data, "Mattias", [0.0; 3]).map_err(|e| e.to_string())?;
    // The states were declared as the scripts started (`MrxSound.Initialize`).
    begin(&mut m, "MrxMusic.EnterFreeplayMusic()")?;
    let states = m.world().borrow_mut().music.machine().states.len();
    eprintln!(
        "combat-music-check: {} has {states} states",
        m.music_faction()
    );
    Ok(m)
}

/// Runs the check; whether it passed.
pub fn run(install: &Install) -> bool {
    let ok = match declared(install) {
        Ok(mut m) => judge(&mut m),
        Err(e) => {
            eprintln!("combat-music-check: {e}");
            false
        }
    };
    eprintln!("combat-music-check: {}", if ok { "PASS" } else { "FAIL" });
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The states the check needs, declared by hand as the scripts' calls
    /// go (kind before sync), pass.
    #[test]
    fn a_score_declared_as_the_scripts_do_passes() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        begin(
            &mut m,
            r#"
            Sound.AddFactionMusic("field")
            Sound.AddMusicState("none", 15, 0, 0, 5, 0)
            Sound.AddMusicState("explore", 30, 0, 0, 5, 0)
            Sound.AddMusicState("action", 0, 1, 0, 15, 0)
            Sound.AddMusicState("source", 0, 0, 0, 5, 4)
            for _, quiet in ipairs({ "none", "explore" }) do
                Sound.SetActionThresholdsMusic(quiet, 2, 0)
                Sound.AddMusicTransition(quiet, "action", 1, 0, 0)
                Sound.AddSourceMusicEntryState(quiet)
            end
            Sound.AddMusicTransition("none", "explore", 1, 1, 0)
            Sound.AddMusicTransition("explore", "none", 1, 1, 0)
            Sound.AddMusicTransition("source", "action", 1, 0, 0)
            Sound.AddMusicTransition("action", "explore", 1, 0, 0)
            Sound.SetSourceMusic("source")
            Sound.BindMusicCue("mu_explore", "explore")
            Sound.BindMusicCue("mu_action", "action")
            Sound.TransitionMusic("explore")
            "#,
        )
        .unwrap();
        assert!(judge(&mut m));
    }
}
