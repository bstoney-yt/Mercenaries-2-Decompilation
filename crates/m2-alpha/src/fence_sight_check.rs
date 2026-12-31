//! `--fence-sight-check` (with `--mission`): a person sees through the
//! chain-link fence round the Venezuelans' oil base, as the 360's minds do
//! (their sight rays' mask, 0xA008651A at 0x822E8DF8, has no layer 6). She
//! is put by the fence; once it stands, somebody of the scene is asked
//! whether they would see across it from its one side to its other. Prints
//! `fence-sight-check: PASS` or `FAIL`, and the run ends.

use m2_math::glam::Vec3;

use crate::game::Game;

/// The fence runs along z here, at this x (recovered data: the island's own
/// layer).
const FENCE_X: f32 = 3088.7;
const FENCE_Z: (f32, f32) = (1568.0, 1600.0);
/// The ground there.
const GROUND: f32 = -5.0;
/// Lines are tried from this far on one side to as far on the other, metres.
const OFF: f32 = 3.0;
/// Eyes over the ground, metres.
const EYE: f32 = 1.6;
/// The world has this long to come in before she is put by the fence,
/// seconds.
const FIRST: f32 = 10.0;
/// The run is given up when no fence stands, or nobody is about, after
/// this long, seconds.
const GIVE_UP: f32 = 150.0;
/// This many lines the fence crosses are enough to judge by.
const ENOUGH: usize = 8;

#[derive(Debug, Default)]
pub struct Check {
    t: f32,
    put: bool,
}

impl Check {
    /// `dt` seconds on: true once the verdict is printed.
    pub fn tick(&mut self, game: &mut Game, dt: f32) -> bool {
        self.t += dt;
        // Those in the base shoot at her.
        game.combat.hp = game.combat.max_hp;
        if !self.put {
            if self.t >= FIRST
                && let Some(p) = game.scene.player.as_mut()
            {
                let z = (FENCE_Z.0 + FENCE_Z.1) * 0.5;
                let at = Vec3::new(FENCE_X + 6.0, GROUND + 2.0, z);
                eprintln!("fence-sight-check: she is put by the fence at {at:.1}");
                p.driving = None;
                p.drop_at(at);
                game.ride = None;
                game.on_foot = true;
                self.put = true;
            }
            return false;
        }
        let late = self.t >= GIVE_UP;
        let Some(world) = game.scene.world.as_ref() else {
            return late && fail("no world");
        };
        // The lines something solid is across.
        let mut crossed = Vec::new();
        let mut z = FENCE_Z.0;
        while z <= FENCE_Z.1 {
            let from = Vec3::new(FENCE_X - OFF, GROUND + EYE, z);
            let to = Vec3::new(FENCE_X + OFF, GROUND + EYE, z);
            if !world.physics.line_clear(from, to, None) {
                crossed.push((from, to));
            }
            z += 1.0;
        }
        if crossed.len() < ENOUGH {
            return late && fail(&format!("only {} lines meet a fence", crossed.len()));
        }
        // Whoever is about lends their eyes, and is put back.
        let Some(n) = game.scene.people.npcs.iter_mut().find(|n| n.alive) else {
            return late && fail("nobody is about to look");
        };
        let (stood, visibility) = (n.character.position, n.her_visibility);
        n.her_visibility = crate::npc::ON_FOOT_VISIBILITY;
        let seen = crossed
            .iter()
            .filter(|(from, to)| {
                n.character.position = from.with_y(GROUND);
                n.sees(&world.physics, *to, true)
            })
            .count();
        n.character.position = stood;
        n.her_visibility = visibility;
        // A post or a vehicle may stand on a line too: half is plenty, and
        // without the fix it is none.
        if seen * 2 >= crossed.len() {
            eprintln!(
                "fence-sight-check: PASS seen across the fence on {seen} of {} lines",
                crossed.len()
            );
            return true;
        }
        fail(&format!(
            "seen across the fence on only {seen} of {} lines",
            crossed.len()
        ))
    }
}

fn fail(why: &str) -> bool {
    eprintln!("fence-sight-check: FAIL {why}");
    true
}
