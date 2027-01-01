//! `--magazine-check`: she changes her rifle's clip standing and on the
//! move, and when its magazine leaves the gun, shows in her left hand,
//! falls and is in the gun again is read against the events of the clip
//! she plays. Each is read from what the scene draws of the gun's model
//! ([`crate::combat::WeaponModel::draws_less`]), not from what the fight
//! says of it. Prints a line a reload and `magazine-check: PASS` or `FAIL`.
//! Its numbers measure; nothing in play uses them.

use m2_math::glam::Vec2;

use crate::combat::{Trigger, Weapon};
use crate::game::Game;
use crate::player::Intent;

/// How long she stands or walks before asking, and is watched after, s.
const BEFORE: f32 = 1.5;
const WATCH: f32 = 2.5;
/// How far off its event a change may show, seconds: two steps.
const NEAR: f32 = 0.035;
/// How far one must have dropped to count as falling, metres.
const DROP: f32 = 0.5;

/// Seconds into the clip: out of the gun, in her hand, gone from her
/// hand, in the gun again.
type Times = [Option<f32>; 4];

/// The clip events those four are.
const EVENTS: [&str; 4] = [
    "weaponejectmag",
    "weaponcreatemag",
    "weapondestroymag",
    "weaponshowmag",
];

/// Whether what was `seen` is what the clip `says`, an old magazine
/// having dropped `dropped` metres. A clip without the events proves
/// nothing.
fn verdict(says: Times, seen: Times, dropped: f32) -> bool {
    dropped >= DROP
        && says
            .iter()
            .zip(seen)
            .all(|(a, b)| matches!((a, b), (Some(a), Some(b)) if (a - b).abs() <= NEAR))
}

/// The clip she changes her gun's clip with, how far in she is, and when
/// its events come.
fn playing(game: &Game) -> Option<(f32, Times)> {
    let p = game.scene.player.as_ref()?;
    let (clip, t) = p.reloading?;
    let events = &p.model.as_ref()?.1.clips.get(clip)?.clip.events;
    let at = |name: &str| {
        (events.iter())
            .find(|e| e.name.eq_ignore_ascii_case(name))
            .map(|e| e.time)
    };
    Some((t, EVENTS.map(at)))
}

/// Runs the check, `step` taking each step of play.
pub fn run(
    game: &mut Game,
    tick: f32,
    mut step: impl FnMut(&mut Game, Intent) -> anyhow::Result<()>,
) -> anyhow::Result<bool> {
    let mut ok = true;
    for moving in [false, true] {
        let press = (BEFORE / tick).round() as u32;
        let (mut says, mut seen, mut now) = (Times::default(), Times::default(), 0.0);
        let (mut top, mut dropped) = (None, 0.0f32);
        for i in 0..press + (WATCH / tick).round() as u32 {
            if i == press {
                // Rounds spent, so the clip has room.
                let r = &mut game.combat.rifle_rounds;
                r.clip = r.clip.saturating_sub(5).max(1);
            }
            let intent = Intent {
                movement: if moving { Vec2::Y } else { Vec2::ZERO },
                trigger: Trigger {
                    reload: i == press,
                    ..Trigger::default()
                },
                ..Intent::default()
            };
            step(game, intent)?;
            if let Some((t, times)) = playing(game) {
                (now, says) = (t, times);
            }
            // As the scene draws them.
            let (c, arsenal) = (&game.combat, &game.scene.arsenal);
            let m = &c.magazines;
            let loaded = c.shows_round(Weapon::Rifle);
            let out = (arsenal.of_gun(&c.rifle)).is_some_and(|w| w.draws_less(loaded));
            let hand = m.in_hand().is_some_and(|h| arsenal.of_model(h).is_some());
            for (k, is) in [
                out,
                hand,
                seen[1].is_some() && !hand,
                seen[0].is_some() && !out,
            ]
            .into_iter()
            .enumerate()
            {
                if is {
                    seen[k].get_or_insert(now);
                }
            }
            if let Some(f) = m.falling().last().filter(|f| arsenal.thrown(f).is_some()) {
                let y = f.at.w_axis.y;
                dropped = dropped.max(*top.get_or_insert(y) - y);
            }
        }
        let good = verdict(says, seen, dropped);
        ok &= good;
        eprintln!(
            "magazine-check: {}: the clip says out, in hand, off hand, in the gun {says:.2?}, \
             seen {seen:.2?}, the old one dropped {dropped:.2} m: {}",
            if moving { "moving" } else { "standing" },
            if good { "ok" } else { "not so" }
        );
    }
    eprintln!("magazine-check: {}", if ok { "PASS" } else { "FAIL" });
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_magazine_never_out_late_or_not_falling_fails() {
        let says = [0.0, 0.23, 0.5, 0.51].map(Some);
        let seen = [0.02, 0.24, 0.52, 0.52].map(Some);
        assert!(verdict(says, seen, 1.0));
        assert!(!verdict(says, Times::default(), 0.0), "never out");
        assert!(!verdict(says, [0.02, 0.4, 0.52, 0.52].map(Some), 1.0));
        assert!(!verdict(says, seen, 0.1), "it hung in the air");
        assert!(!verdict(Times::default(), Times::default(), 1.0));
    }
}
