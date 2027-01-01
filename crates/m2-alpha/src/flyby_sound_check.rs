//! `--flyby-sound-check` (it turns on `--drive`): one plane of each sound
//! set with a looping fly-past cue is flown over her, heard by a silent mixer
//! of its own. Each flies slowly enough to be within its cue's reach still
//! once the cue's longest sound has run out twice over, and every looping
//! track must be heard then, not merely wait for a wave. The plane is then
//! hurried out of the map and its sounds must be over soon after. One line
//! `flyby-sound-check: PASS` or `FAIL`. A test driver: nothing in play
//! depends on it.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use m2_engine::Install;
use m2_math::glam::Vec3;

use crate::game::Game;
use crate::sound::GameAudio;

/// How high the planes start over her, how far short of her, and how far past
/// her they are at most while they must be heard, metres: well inside the
/// 600 m the 360's cues reach.
const HEIGHT: f32 = 100.0;
const SHORT: f32 = 150.0;
const PAST: f32 = 300.0;
/// How long every track must be heard once its sound has run out twice,
/// seconds.
const HEARD: f32 = 1.0;
/// How fast a plane is hurried out of the map after that, m/s, and the
/// longest that may take, seconds.
const HURRY: f32 = 600.0;
const LEAVING: f32 = 60.0;
/// The longest a cue is waited for as it is read, on the clock.
const READING: Duration = Duration::from_secs(60);
/// The longest a sound may go on once its plane is gone, seconds.
const AFTER: f32 = 2.0;

/// Flies one plane of template `what` over `ear` and says what was amiss
/// with its sound, `tracks` looping tracks of `length` seconds at most.
fn fly(
    game: &mut Game,
    audio: &mut GameAudio,
    (guid, what): (u32, &str),
    (tracks, length): (usize, f32),
    ear: Vec3,
    tick: f32,
) -> Result<String, String> {
    let world = game.scene.world.as_ref().ok_or("no world")?;
    let strikes = &mut game.scene.strikes;
    // Past the sound's end twice over, however its pitch is drawn.
    let past = length * 2.0 + 1.0;
    let speed = (SHORT + PAST) / (past + HEARD);
    // Over her and on to the farther edge of the map.
    let way = if ear.x > 0.0 { Vec3::NEG_X } else { Vec3::X };
    let mark = ear + Vec3::Y * HEIGHT;
    strikes.start(
        &m2_game::api::Command::Flyby {
            guid,
            what: what.into(),
            from: (mark - way * SHORT).to_array(),
            to: mark.to_array(),
            speed,
        },
        &world.index.template_db,
    );
    let mut step = |audio: &mut GameAudio, dt: f32| {
        strikes.step(&world.physics, dt);
        let flying: Vec<_> = (strikes.sounding().into_iter())
            .filter(|f| f.0 == guid)
            .collect();
        audio.flybys(&flying);
        audio.run_silent(tick);
        flying.first().map(|f| f.1.distance(ear))
    };
    let mut voices = Vec::new();
    let mut t = 0.0;
    while t < past + HEARD {
        let Some(away) = step(audio, tick) else {
            return Err(format!("{what} left the map after {t:.1} s"));
        };
        if voices.is_empty() {
            voices = audio.flyby_voices(guid);
        }
        t += tick;
        let heard = audio.heard_of(&voices);
        if t > past && heard < tracks {
            return Err(format!(
                "{what}: {heard} of {tracks} tracks heard {t:.1} s into its flight, {away:.0} m \
                 off, its cue {length:.1} s long"
            ));
        }
    }
    let mut left = 0.0;
    while step(audio, tick * (HURRY / speed).max(1.0)).is_some() {
        left += tick;
        if left > LEAVING {
            return Err(format!("{what} did not leave the map"));
        }
    }
    let mut after = 0.0;
    while audio.playing_of(&voices) > 0 {
        if after > AFTER {
            return Err(format!("{what} still sounds {after:.1} s after it left"));
        }
        step(audio, tick);
        after += tick;
    }
    Ok(format!("{what} {tracks} at {past:.1} s"))
}

/// Flies each plane; what to print after `PASS` or `FAIL`.
fn check(game: &mut Game, audio: &mut GameAudio, tick: f32) -> Result<String, String> {
    let db = &game
        .scene
        .world
        .as_ref()
        .ok_or("no world")?
        .index
        .template_db;
    // A template of each set, the first by name.
    let mut names: Vec<&String> = db.names.values().collect();
    names.sort_unstable();
    let mut sets = BTreeMap::new();
    for name in names {
        let sound = db.id(name).and_then(|id| db.spawn_sounds.get(&id));
        if let Some(sound) = sound.filter(|s| s.set != 0) {
            sets.entry(sound.set).or_insert_with(|| name.clone());
        }
    }
    let ear = game.focus();
    audio.update(ear, Vec3::Z);
    let (mut fine, mut amiss) = (Vec::new(), Vec::new());
    for (i, (set, what)) in sets.into_iter().enumerate() {
        if !audio.has_flyby(set) {
            continue;
        }
        let asked = Instant::now();
        let cue = loop {
            if let Some(cue) = audio.flyby_cue(set) {
                break cue;
            }
            if asked.elapsed() > READING {
                amiss.push(format!("{what}'s cue was not read"));
                break None;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let Some((tracks, length)) = cue else {
            eprintln!("flyby-sound-check: {what} (set {set:08x}) has no sound to play");
            continue;
        };
        if tracks == 0 {
            eprintln!("flyby-sound-check: {what} (set {set:08x}) plays once, as its data says");
            continue;
        }
        let guid = 0xf1b0_0000 + i as u32;
        match fly(game, audio, (guid, &what), (tracks, length), ear, tick) {
            Ok(line) => fine.push(line),
            Err(line) => amiss.push(line),
        }
    }
    if amiss.is_empty() && !fine.is_empty() {
        Ok(format!(
            "every looping track of {} planes was heard after its sound had run out twice, and \
             was over within {AFTER:.0} s of its plane leaving: {}",
            fine.len(),
            fine.join(", ")
        ))
    } else {
        Err(format!(
            "{} of {} planes: {}",
            amiss.len(),
            amiss.len() + fine.len(),
            amiss.join("; ")
        ))
    }
}

/// Runs the check.
pub fn run(game: &mut Game, install: Option<&Install>, tick: f32) {
    let mut audio = GameAudio::silent(install);
    match check(game, &mut audio, tick) {
        Ok(line) => eprintln!("flyby-sound-check: PASS {line}"),
        Err(line) => eprintln!("flyby-sound-check: FAIL {line}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sound::tests::{PLANES, audio_with_flyby, looping_mix};
    use m2_engine::audio::{Falloff, KeySounds, SoundBuffer};

    /// The check on a flat world with one plane, whose cue is an 8 s sound
    /// heard to `far` metres, changed by `change`.
    fn checked(far: f32, change: impl FnOnce(&mut KeySounds)) -> Result<String, String> {
        const ID: u32 = 0x8000_0001;
        let mut scene = crate::Scene::new(&mut m2_render::NullBackend::new()).unwrap();
        let mut index = m2_engine::WorldIndex::default();
        let db = &mut index.template_db;
        db.names.insert(ID, "Test Plane".into());
        let sound = m2_engine::spawn_sound::SpawnSound {
            set: PLANES,
            mode: 0,
            chance: 1.0,
            reach: None,
            engine: false,
        };
        db.spawn_sounds.insert(ID, sound);
        scene.world = Some(m2_engine::World::by_hand(index).unwrap());
        let camera = crate::camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z);
        let mut game = Game::new(scene, camera);
        let mut audio = audio_with_flyby(|k| {
            let long = SoundBuffer {
                rate: 1000,
                samples: vec![6554i16; 8000].into(),
                ..k.sounds[0].0.clone()
            };
            k.sounds = vec![(long, 1.0)];
            k.falloff = Falloff::of_record(far / 3.0, far, 1.0);
            change(k);
        });
        check(&mut game, &mut audio, 1.0 / 30.0)
    }

    /// It passes for a mix whose tracks all play on, and hears them within
    /// the 600 m the 360's cues reach though the sound is long.
    #[test]
    fn the_flyby_check_hears_every_track_of_a_long_cue() {
        let tracks = [(0.0, (0.4, 0.6)), (0.0, (0.6, 1.0))];
        let line = checked(600.0, |k| looping_mix(k, &tracks)).unwrap();
        assert!(line.contains("Test Plane 2 at 17.0 s"), "{line}");
    }

    /// Loops that play on unheard, out of earshot and without a wave, do
    /// not pass.
    #[test]
    fn the_flyby_check_fails_loops_nobody_hears() {
        let line = checked(60.0, |k| k.looped = Some(true)).unwrap_err();
        assert!(line.contains("0 of 1 tracks heard"), "{line}");
    }
}
