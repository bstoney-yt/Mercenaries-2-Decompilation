//! `--radio-song-check`: the states of the score a radio may take over
//! from, as the game's own `MrxMusic` names them, run with the port's radio
//! ([`super::Radio`]). No world, no pictures and no sound: what is judged is
//! whether the port asks for the radio's song. The radio and its one song
//! are the check's own; the states and who may be taken over are the game's.
//!
//! The scripts name `none`, `silence` and `explore` (recovered data), and a
//! radio starts over one of those only (0x82362E30).

use std::fs::File;
use std::io::BufReader;

use m2_assets::WadArchive;
use m2_engine::Install;
use m2_engine::music_source::MusicSource;
use m2_game::mission::{GameData, Mission};
use m2_math::glam::Vec3;

use super::{RADIO_SETTLE, Radio, STEP};

const PLAYLIST: &str = "radio_song_check";
const SONG: &str = "radio_song_check_song";
/// Each state asked for, and whether a radio may take over from it.
const STATES: [(&str, bool); 4] = [
    ("explore", true),
    ("silence", true),
    ("none", true),
    ("action", false),
];

/// Whether a radio in reach plays its song with the score in `state`, in
/// twice the time it takes to count as in reach.
fn plays_over(m: &mut Mission, state: &str) -> Result<bool, String> {
    m.run(
        &format!("Sound.TransitionMusic('{state}')"),
        "radio song check",
    )
    .map_err(|e| e.to_string())?;
    if m.music_state() != state {
        return Err(format!("the score is in {}, not {state}", m.music_state()));
    }
    let near = [MusicSource {
        entity: 1,
        layer: 0,
        at: Vec3::ZERO,
        playlist: m2_assets::name_hash(PLAYLIST),
        reach: 25.0,
    }];
    let mut radio = Radio::default();
    let mut t = 0.0;
    while t < 2.0 * RADIO_SETTLE {
        let heard = radio
            .settle(&near, Vec3::ZERO, STEP)
            .filter(|_| m.radio_may_play());
        if let Some(cue) = radio.tune(heard, |hash| m.playlist(hash)) {
            return Ok(cue.as_deref() == Some(SONG));
        }
        t += STEP;
    }
    Ok(false)
}

/// Fills the check's playlist and goes through the states of `m`, its music
/// declared: what is wrong, if anything.
fn judge(m: &mut Mission) -> Result<(), String> {
    m.run(
        &format!(
            "Sound.AddMusicSourcePlaylist('{PLAYLIST}', 0)
             Sound.AddCueToMusicSourcePlaylist('{PLAYLIST}', '{SONG}')"
        ),
        "radio song check",
    )
    .map_err(|e| e.to_string())?;
    let mut wrong = Vec::new();
    for (state, may) in STATES {
        let plays = plays_over(m, state)?;
        eprintln!("radio-song-check: over {state}: song {plays}, expected {may}");
        if plays != may {
            wrong.push(format!(
                "{} over {state}",
                if plays { "a song" } else { "no song" }
            ));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join(", "))
    }
}

/// A mission with the game's scripts started, in free play's music.
fn started(install: &Install) -> Result<Mission, String> {
    let wad = install.world_archive();
    let file = File::open(&wad).map_err(|e| format!("{}: {e}", wad.display()))?;
    let data = WadArchive::open(BufReader::new(file))
        .map_err(|e| e.to_string())
        .and_then(|mut w| GameData::read(&mut w).map_err(|e| e.to_string()))?;
    let mut m = Mission::new(data, "Mattias", [0.0; 3]).map_err(|e| e.to_string())?;
    m.run("MrxMusic.EnterFreeplayMusic()", "radio song check")
        .map_err(|e| e.to_string())?;
    Ok(m)
}

/// Runs the check; whether it passed.
pub fn run(install: &Install) -> bool {
    match started(install).and_then(|mut m| judge(&mut m)) {
        Ok(()) => {
            eprintln!("radio-song-check: PASS");
            true
        }
        Err(e) => {
            eprintln!("radio-song-check: FAIL {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The check tells a score whose states are named from one whose are
    /// not.
    #[test]
    fn the_check_needs_the_states_named() {
        let bare = || Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        assert_eq!(
            judge(&mut bare()),
            Err("no song over explore, no song over silence, no song over none".into())
        );
        let mut m = bare();
        m.run(
            r#"
            for _, state in ipairs({ "none", "silence", "explore" }) do
                Sound.AddSourceMusicEntryState(state)
            end
            "#,
            "music",
        )
        .unwrap();
        assert_eq!(judge(&mut m), Ok(()));
    }
}
