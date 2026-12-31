//! `--up-seat-check` (with `--mission --skip-to OilCon021`): the contract's
//! man is told to sit on the chair of its layer as she comes within 60 m,
//! stays there, and is told to get up and face her as she comes within 4 m
//! (recovered data: the contract's script, vz_6de0c204 lines 196-337). She
//! is put 12 m from him, and once he has sat for a while 3 m from him.
//! Prints `up-seat-check: PASS` or `FAIL`, and the run ends.

use m2_math::glam::{Quat, Vec3};

use crate::game::Game;

/// The man (recovered data: layer `vz_state_oilcon021`).
const MAN: u32 = 0x12_2535;
/// His name in the contract's layer.
pub const MAN_NAME: &str = "MailTalk";
/// The contract has this long to start before she is put by him, seconds;
/// the run is given up when its layer is not in after this long.
const FIRST: f32 = 10.0;
const GIVE_UP: f32 = 120.0;
/// She is put this far from him, and then this far, metres.
const OFF: f32 = 12.0;
const NEAR: f32 = 3.0;
/// He has this long to sit down once she is put by him, seconds.
const PATIENCE: f32 = 60.0;
/// He must stay seated this long: longer than any bench's 30 s, seconds.
const STAYS: f32 = 35.0;
/// Once she is near he has this long to get up and face her, seconds.
const GETS_UP: f32 = 20.0;
/// He faces her within this, radians.
const FACES: f32 = 0.2;

#[derive(Clone, Copy, Debug, Default)]
enum Stage {
    #[default]
    Loading,
    /// She is put by him, this way off.
    Sits(Vec3),
    /// He sits, for this long so far.
    Stays(Vec3, f32),
    /// She is near.
    GetsUp,
}

#[derive(Debug, Default)]
pub struct Check {
    stage: Stage,
    /// How long that stage has lasted.
    t: f32,
}

impl Check {
    /// `dt` seconds on, the man at `man_at` as the scripts have him: true
    /// once the verdict is printed.
    pub fn tick(&mut self, game: &mut Game, man_at: Option<Vec3>, dt: f32) -> bool {
        self.t += dt;
        let man = game.scene.people.index_of(MAN);
        let seated = man.is_some_and(|i| game.scene.people.npcs[i].seated_at_use());
        let next = match self.stage {
            Stage::Loading => {
                if self.t < FIRST {
                    return false;
                }
                let Some(world) = &game.scene.world else {
                    return fail("no world");
                };
                let Some(man_at) = man_at else {
                    return self.t >= GIVE_UP && fail("the contract's layer is not in");
                };
                // The way off with the clearest line to him.
                let eye = man_at + Vec3::Y * 1.5;
                let way = (0..8)
                    .map(|k| Quat::from_rotation_y(k as f32 * std::f32::consts::FRAC_PI_4))
                    .map(|q| q * Vec3::Z)
                    .find(|&w| world.physics.line_clear(eye, eye + w * OFF, None))
                    .unwrap_or(Vec3::Z);
                put(game, man_at + way * OFF);
                Stage::Sits(way)
            }
            Stage::Sits(way) if seated => {
                eprintln!("up-seat-check: he sits {:.1} s after she came", self.t);
                Stage::Stays(way, 0.0)
            }
            Stage::Sits(_) => {
                return self.t >= PATIENCE
                    && fail(if man.is_some() {
                        "he does not sit down"
                    } else {
                        "he is not in play"
                    });
            }
            Stage::Stays(_, sat) if !seated => {
                return fail(&format!("he got up by himself after {sat:.0} s"));
            }
            Stage::Stays(way, sat) if sat < STAYS => {
                self.stage = Stage::Stays(way, sat + dt);
                return false;
            }
            Stage::Stays(way, _) => {
                let Some(at) = game.scene.people.place_of(MAN) else {
                    return fail("he is gone");
                };
                put(game, at + way * NEAR);
                Stage::GetsUp
            }
            Stage::GetsUp => {
                let her = game.scene.player.as_ref().map(|p| p.character.position);
                let off = her.and_then(|h| game.scene.people.off_heading(MAN, h));
                if !seated && off.is_some_and(|o| o <= FACES) {
                    eprintln!(
                        "up-seat-check: PASS he sat {STAYS:.0} s, and was up and facing her {:.1} s after she came near",
                        self.t
                    );
                    return true;
                }
                return self.t >= GETS_UP
                    && fail(&format!("seated {seated}, off her by {off:?} radians"));
            }
        };
        self.stage = next;
        self.t = 0.0;
        false
    }
}

/// She stands at `at`, on foot.
fn put(game: &mut Game, at: Vec3) {
    if let Some(p) = game.scene.player.as_mut() {
        eprintln!("up-seat-check: she is put at {at:.1}");
        p.driving = None;
        p.drop_at(at + Vec3::Y);
        game.ride = None;
        game.on_foot = true;
    }
}

fn fail(why: &str) -> bool {
    eprintln!("up-seat-check: FAIL {why}");
    true
}
