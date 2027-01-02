//! `--grenade-check`: her own grenade's blast, by the player's data, goes
//! off [`FAR`] m from her in the open, [`NEAR`] m from her, and [`NEAR`] m
//! from her behind a wall put there for it. Far off she loses a little and
//! does not stagger; near she loses much and staggers; behind the wall
//! neither (`docs/fidelity/gaps/grenade-two-blasts.md`). Prints a line a
//! blast and `grenade-check: PASS` or `FAIL`. Its numbers measure; nothing
//! in play uses them.

use m2_engine::physics::StaticKey;
use m2_math::glam::{Quat, Vec3};

use crate::game::Game;

/// How far from her feet the blasts go off across the ground, metres: one
/// past the reach of the grenade's own blast, one well within it.
const FAR: f32 = 10.0;
const NEAR: f32 = 3.0;
/// How high over the ground, metres: a grenade lying there.
const LYING: f32 = 0.1;
/// Her health before each blast.
const HEALTH: f32 = 100.0;
/// What a far blast may cost her, and the least a near one must.
const FAR_LOSS: (f32, f32) = (5.0, 15.0);
const NEAR_LOSS: f32 = 35.0;
/// Before each blast she stands this long, seconds: past the last one's
/// stagger. Each is watched this long.
const LEAD: f32 = 2.5;
const WATCH: f32 = 0.5;
/// How long she is given to land where the scene puts her, seconds.
const LANDING: f32 = 30.0;
/// The bearings tried for a clear way, and the wall's half sizes, metres.
const BEARINGS: usize = 16;
const WALL: Vec3 = Vec3::new(4.0, 4.0, 0.2);
const WALL_KEY: StaticKey = StaticKey::Entity(u32::MAX - 7);

/// Which blast.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Case {
    Far,
    Near,
    Walled,
}

/// Whether she took a blast as she should: `lost` health, `staggered`.
fn good(case: Case, lost: f32, staggered: bool) -> bool {
    match case {
        Case::Far => lost > FAR_LOSS.0 && lost < FAR_LOSS.1 && !staggered,
        Case::Near => lost > NEAR_LOSS && staggered,
        Case::Walled => lost == 0.0 && !staggered,
    }
}

/// A spot on the ground `off` m from her with a clear way to her legs and
/// head.
fn spot(game: &Game, off: f32) -> Option<Vec3> {
    let physics = &game.scene.world.as_ref()?.physics;
    let p = game.scene.player.as_ref()?;
    let feet = p.character.position;
    (0..BEARINGS).find_map(|k| {
        let turn = k as f32 * std::f32::consts::TAU / BEARINGS as f32;
        let top = feet + Vec3::new(turn.sin(), 0.0, turn.cos()) * off + Vec3::Y * 2.0;
        let (down, _) = physics.cast_ray(top, Vec3::NEG_Y, 3.0)?;
        let at = top + Vec3::Y * (LYING - down);
        m2_engine::blast_cover::rays(m2_engine::blast_cover::Rays::Two, at, feet, p.facing)
            .into_iter()
            .all(|(from, to)| {
                physics
                    .cast_ray(from, (to - from).normalize(), from.distance(to))
                    .is_none()
            })
            .then_some(at)
    })
}

/// Runs the check, `step` taking each step of play.
pub fn run(
    game: &mut Game,
    tick: f32,
    mut step: impl FnMut(&mut Game) -> anyhow::Result<()>,
) -> anyhow::Result<bool> {
    let steps = |s: f32| (s / tick).round() as u32;
    let fail = |why: &str| {
        eprintln!("grenade-check: FAIL {why}");
        Ok(false)
    };
    let standing = |game: &Game| {
        (game.scene.player.as_ref()).is_some_and(|p| p.landed && p.character.grounded)
    };
    for _ in 0..steps(LANDING) {
        if standing(game) {
            break;
        }
        step(game)?;
    }
    if !standing(game) {
        return fail("she never landed");
    }
    let blast = (game.scene.arms())
        .and_then(|a| a.thrown("Grenade"))
        .and_then(|g| g.ammo.burst());
    let Some(blast) = blast else {
        return fail("no grenade's blast in the data");
    };
    let mut ok = true;
    for (case, off) in [(Case::Far, FAR), (Case::Near, NEAR), (Case::Walled, NEAR)] {
        for _ in 0..steps(LEAD) {
            step(game)?;
        }
        let (Some(at), Some(p)) = (spot(game, off), game.scene.player.as_ref()) else {
            return fail(&format!("no open spot {off} m from her"));
        };
        let feet = p.character.position;
        if case == Case::Walled
            && let Some(w) = game.scene.world.as_mut()
        {
            let way = (at - feet).with_y(0.0);
            w.physics.add_static(
                WALL_KEY,
                &m2_engine::CollisionShape::cuboid(WALL),
                feet + way * 0.5,
                Quat::from_rotation_y(way.x.atan2(way.z)),
            );
            step(game)?;
        }
        game.combat.max_hp = HEALTH;
        game.combat.hp = HEALTH;
        game.combat.set_off(at, Some(blast));
        let (mut least, mut staggered) = (HEALTH, false);
        for _ in 0..steps(WATCH) {
            step(game)?;
            least = least.min(game.combat.hp);
            staggered |=
                (game.scene.player.as_ref()).is_some_and(crate::player::Player::staggers_long);
        }
        if let Some(w) = game.scene.world.as_mut() {
            w.physics.remove_static(WALL_KEY);
        }
        let lost = HEALTH - least;
        let fine = good(case, lost, staggered);
        ok &= fine;
        eprintln!(
            "grenade-check: {case:?}, {:.1} m off: {lost:.1} lost, {}: {}",
            at.distance(feet),
            if staggered { "a stagger" } else { "no stagger" },
            if fine { "good" } else { "bad" }
        );
    }
    eprintln!("grenade-check: {}", if ok { "PASS" } else { "FAIL" });
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The joined blast's numbers (a stagger far off, too little near, a
    /// stagger behind the wall) fail; the two blasts' pass.
    #[test]
    fn a_joined_blast_fails_and_the_two_apart_pass() {
        assert!(!good(Case::Far, 8.8, true));
        assert!(!good(Case::Near, 29.0, true));
        assert!(!good(Case::Walled, 0.0, true));
        assert!(good(Case::Far, 10.0, false));
        assert!(good(Case::Near, 47.0, true));
        assert!(good(Case::Walled, 0.0, false));
    }
}
