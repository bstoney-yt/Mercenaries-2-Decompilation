//! `--stumble-check`: a grenade's blast, then a wrecked car's, goes off
//! [`OFF`] m from her standing and walking, and what her body plays while
//! the stagger moves her is read each step: the stagger's own clip to its
//! end, with nothing laid over it. Prints a line a blast and
//! `stumble-check: PASS` or `FAIL`. Its numbers measure; nothing in play
//! uses them.

use m2_math::glam::{Vec2, Vec3};

use crate::game::Game;
use crate::player::Intent;

/// How far from her each blast goes off, metres (the car blast of the
/// recorded run of the original went off 3.2 m from its player).
const OFF: f32 = 3.2;
/// Before each blast she stands or walks this long, seconds: past the last
/// one's cooldown.
const LEAD: f32 = 2.0;
/// How long she is given to land where the scene puts her, seconds.
const LANDING: f32 = 30.0;
/// How long each blast's stagger is waited for and watched, seconds: the
/// longest `StaggerLong` clip is 1.17 s.
const WATCH: f32 = 3.0;

/// What was read of one blast's stagger.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Read {
    /// Steps the stagger's clip moved her, and those of them her body
    /// played that clip, with nothing over it.
    moved: u32,
    shown: u32,
    /// How far into the clip her body got, and the clip's length, seconds.
    reached: f32,
    length: f32,
}

/// Whether the stagger showed: it moved her, her body played its clip on
/// every one of those steps, and to its end within two steps of `tick`.
fn showed(r: Read, tick: f32) -> bool {
    r.moved > 0 && r.shown == r.moved && r.reached + 2.0 * tick >= r.length
}

/// Runs the check, `step` taking each step of play.
pub fn run(
    game: &mut Game,
    tick: f32,
    mut step: impl FnMut(&mut Game, Intent) -> anyhow::Result<()>,
) -> anyhow::Result<bool> {
    let steps = |s: f32| (s / tick).round() as u32;
    let standing = |game: &Game| {
        (game.scene.player.as_ref()).is_some_and(|p| p.landed && p.character.grounded)
    };
    for _ in 0..steps(LANDING) {
        if standing(game) {
            break;
        }
        step(game, Intent::default())?;
    }
    if !standing(game) {
        eprintln!("stumble-check: FAIL she never landed");
        return Ok(false);
    }
    let mut ok = true;
    for (what, name) in [
        ("grenade", crate::combat::fx::GRENADE),
        ("car", "fx_Explosion_Large"),
    ] {
        let blasts = game
            .combat
            .wreck_blasts
            .get(&m2_assets::name_hash(name))
            .cloned()
            .unwrap_or_default();
        if blasts.is_empty() {
            eprintln!("stumble-check: FAIL no blast {name}");
            return Ok(false);
        }
        for walking in [false, true] {
            // She is to live through all four.
            game.combat.max_hp = 10_000.0;
            game.combat.hp = 10_000.0;
            let intent = Intent {
                movement: if walking { Vec2::Y } else { Vec2::ZERO },
                ..Intent::default()
            };
            for _ in 0..steps(LEAD) {
                step(game, intent)?;
            }
            let Some(p) = game.scene.player.as_ref() else {
                eprintln!("stumble-check: FAIL no player");
                return Ok(false);
            };
            let ahead = Vec3::new(p.facing.sin(), 0.0, p.facing.cos());
            let from = p.character.position;
            for &(offset, b) in &blasts {
                let at = from + ahead * OFF + Vec3::Y * 0.5;
                game.combat.set_off(at + offset, Some(b));
            }
            let mut r = Read::default();
            for _ in 0..steps(WATCH) {
                step(game, intent)?;
                let Some(p) = game.scene.player.as_ref() else {
                    continue;
                };
                let (Some(d), Some((_, rig))) = (p.driven, p.model.as_ref()) else {
                    if r.moved > 0 {
                        break;
                    }
                    continue;
                };
                r.moved += 1;
                r.length = rig.clips[d.clip].info.duration;
                if let Some((clip, at)) = rig.animator.current()
                    && clip == d.clip
                    && rig.animator.upper().is_none()
                {
                    r.shown += 1;
                    r.reached = at;
                }
            }
            let slid = game
                .scene
                .player
                .as_ref()
                .map_or(0.0, |p| (p.character.position - from).with_y(0.0).length());
            let good = showed(r, tick);
            ok &= good;
            eprintln!(
                "stumble-check: {what} blast, {}: her body played the stagger on {} of {} steps, \
                 {:.2} of {:.2} s, {slid:.2} m from there: {}",
                if walking { "walking" } else { "standing" },
                r.shown,
                r.moved,
                r.reached,
                r.length,
                if good { "good" } else { "bad" }
            );
        }
    }
    eprintln!("stumble-check: {}", if ok { "PASS" } else { "FAIL" });
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stagger_unseen_cut_short_or_never_begun_fails() {
        let tick = 1.0 / 60.0;
        let good = Read {
            moved: 56,
            shown: 56,
            reached: 0.92,
            length: 0.934,
        };
        assert!(showed(good, tick));
        // Moved along in the old pose, as before the fix.
        assert!(!showed(
            Read {
                shown: 0,
                reached: 0.0,
                ..good
            },
            tick
        ));
        assert!(!showed(Read { shown: 55, ..good }, tick));
        assert!(!showed(
            Read {
                reached: 0.5,
                ..good
            },
            tick
        ));
        assert!(!showed(Read::default(), tick));
    }
}
