//! `--used-spawner-check` (it turns on `--drive` for its loading): she is
//! stood by the nearest spawner that sends one vehicle only (`SpawnerType`
//! 2 or 5), the vehicle of the nearest such one in whose radius she is gets
//! destroyed, and she stays by for its `SecondsPerCycle` and [`LONGER`]
//! more. It must not ask for another, and that because it is used up, as on
//! the 360 with its first (docs/fidelity/spawners.md): held back by anything
//! else, it is not judged, which is a FAIL ([`judge`]). Then `used-spawner-check: PASS` or `FAIL`.
//! Its distances and times measure; nothing in play uses them.

use std::time::{Duration, Instant};

use m2_math::glam::Vec3;

use crate::game::Game;
use crate::player::Intent;

/// How far beside the spawner she is stood, metres.
const ASIDE: f32 = 12.0;
/// The longest a vehicle has to come, seconds of play.
const COMES: f32 = 45.0;
/// How long past its cycle the spawner is watched, seconds.
const LONGER: f32 = 10.0;

/// Runs the check, `draw` drawing a frame after each step.
pub fn run(
    game: &mut Game,
    tick: f32,
    mut draw: impl FnMut(&mut Game) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    match check(game, tick, &mut draw)? {
        Ok(said) => eprintln!("used-spawner-check: PASS {said}"),
        Err(why) => eprintln!("used-spawner-check: FAIL {why}"),
    }
    Ok(())
}

fn check(
    game: &mut Game,
    tick: f32,
    draw: &mut impl FnMut(&mut Game) -> anyhow::Result<()>,
) -> anyhow::Result<Result<String, String>> {
    let mut step = |game: &mut Game| {
        // Whoever fights here, she lives through it.
        game.combat.hp = game.combat.max_hp;
        game.step(Intent::default(), tick);
        draw(game)
    };
    for _ in 0..(2.0 / tick) as u32 {
        step(game)?;
    }
    let once = |game: &Game| {
        let people = &game.scene.people;
        game.traffic.once(game.focus(), |l| people.layer_in(l))
    };
    let Some((e, name, at, ..)) = once(game).into_iter().next() else {
        return Ok(Err("no spawner that sends once has its layer in".into()));
    };
    eprintln!("used-spawner-check: she is stood by {e:#x} ({name}) at {at:.0}");
    if let Some(p) = game.scene.player.as_mut() {
        p.drop_at(at + Vec3::X * ASIDE);
    }
    let waited = Instant::now();
    while !game.scene.player.as_ref().is_some_and(|p| p.landed)
        && waited.elapsed() < Duration::from_secs(60)
    {
        step(game)?;
    }
    // The nearest that has its vehicle out, she in its radius: nothing but
    // its cycle then keeps the next one back.
    let out = |game: &Game| {
        once(game)
            .into_iter()
            .find_map(|(e, name, _, cycle, near)| {
                if !near {
                    return None;
                }
                let i = game.scene.vehicles.iter().position(|v| {
                    v.id.is_some() && !v.wrecked && v.spot.is_some_and(|(spot, _, _)| spot == e)
                })?;
                Some((i, e, name, cycle))
            })
    };
    let mut found = None;
    for _ in 0..(COMES / tick) as u32 {
        found = out(game);
        if found.is_some() {
            break;
        }
        step(game)?;
    }
    let Some((i, e, name, cycle)) = found else {
        return Ok(Err(format!(
            "none she is in the radius of sent its vehicle in {COMES} s"
        )));
    };
    let label = game.scene.vehicles[i].spec.label.clone();
    let before = game.traffic.asked(e).map_or(0, |a| a.0);
    game.combat.wreck_now(i);
    for _ in 0..(1.0 / tick) as u32 {
        step(game)?;
    }
    if !game.scene.vehicles[i].wrecked {
        return Ok(Err(format!("the {label} of {e:#x} was not destroyed")));
    }
    eprintln!("used-spawner-check: the {label} of {e:#x} ({name}) is destroyed, cycle {cycle} s");
    for _ in 0..((cycle + LONGER) / tick) as u32 {
        step(game)?;
    }
    let (asked, why) = game.traffic.asked(e).unwrap_or((0, "never looked at"));
    let said = format!(
        "{e:#x} ({name}) asked for {} more in {:.0} s after its {label} was destroyed: {why}",
        asked - before.min(asked),
        cycle + LONGER
    );
    Ok(match judge(before, asked, why) {
        Ok(()) => Ok(said),
        Err(but) => Err(format!("{but}: {said}")),
    })
}

/// Whether a spawner that had asked for `before` vehicles when its one was
/// destroyed, and has asked for `asked` by the end, held the next one back
/// as used up. `why` is where the log has it stand ([`crate::spawn_log`]):
/// with any other reason nothing is shown either way.
fn judge(before: u32, asked: u32, why: &str) -> Result<(), &'static str> {
    if asked > before {
        Err("another came")
    } else if why != "used up" {
        Err("not judged, something else held it back")
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::judge;

    // Only a spawner held back as used up passes: one that asked for no
    // other for another reason shows nothing.
    #[test]
    fn only_a_used_up_spawner_passes() {
        assert_eq!(judge(1, 1, "used up"), Ok(()));
        assert_eq!(judge(1, 2, "used up"), Err("another came"));
        assert_eq!(judge(1, 2, "its one is out"), Err("another came"));
        for why in [
            "she isn't in its radius",
            "held off by its data or the scripts",
            "no room among the live spawners",
            "nearer ones are loading first",
            "no model for what it picked",
            "its one is out",
            "its cycle",
            "its owner is asleep",
            "its layer isn't in",
        ] {
            assert!(judge(1, 1, why).unwrap_err().starts_with("not judged"));
        }
    }
}
