//! `--raised-vehicle-check` (with `--mission --skip-to AllCon003`): the
//! contract's third anti-air tank, which its layer has about 5 m over the
//! ground with nothing else under it, comes into play once she stands by
//! it, and comes to rest whole and upright on the ground there. Prints `raised-vehicle-check: PASS` or `FAIL`, and the run ends.

use m2_math::glam::Vec3;

use crate::game::Game;

/// The tank, `AllCon003_A03`.
const TANK: u32 = 0xf_9aa3;
/// Its name in the contract's layer.
pub const TANK_NAME: &str = "AllCon003_A03";
/// The contract's layers have this long to come in before she is put by
/// it, seconds.
const FIRST: f32 = 10.0;
/// She is put this far from it, metres.
const OFF: f32 = 40.0;
/// Once its model is in, it has this long to get a body, seconds.
const PATIENCE: f32 = 60.0;
/// Once it has one, it has this long to come to rest, seconds.
const SETTLE: f32 = 20.0;
/// It is at rest once it has been so for this long, seconds.
const REST: f32 = 1.0;
/// The run is given up when its model is not in after this long, seconds.
const GIVE_UP: f32 = 150.0;
/// At rest it is no faster than this, m/s; its up is within 45 degrees of
/// up; its origin is within this of the ground under it, metres; and that
/// is no further than this from where its layer has it (flat), metres.
const STILL: f32 = 0.3;
const UPRIGHT: f32 = 0.7;
const ON_GROUND: f32 = 1.0;
const DRIFT: f32 = 15.0;

/// How the tank stands.
#[derive(Clone, Copy, Debug)]
struct Stands {
    wrecked: bool,
    speed: f32,
    /// Its up, along the world's.
    up: f32,
    /// Its origin over the ground, if there is any near under it.
    over: Option<f32>,
    /// From where its layer has it: across, and how far down.
    drift: f32,
    fell: f32,
}

impl Stands {
    /// At rest on the ground, whole and upright (never with a number that
    /// is none).
    fn well(&self) -> bool {
        !self.wrecked
            && self.speed <= STILL
            && self.up >= UPRIGHT
            && self.over.is_some_and(|d| d.abs() <= ON_GROUND)
            && self.drift <= DRIFT
            && self.fell.is_finite()
    }
}

#[derive(Debug, Default)]
pub struct Check {
    t: f32,
    /// Where its layer has it, once she was put by it.
    authored: Option<Vec3>,
    /// How long its model has been in with no body, and how long it has
    /// had one.
    waited: f32,
    placed: f32,
    /// How long it has stood well.
    rested: f32,
}

impl Check {
    /// `dt` seconds on, the tank at `tank` as the scripts have it: true
    /// once the verdict is printed.
    pub fn tick(&mut self, game: &mut Game, tank: Option<Vec3>, dt: f32) -> bool {
        self.t += dt;
        // Those round the tank shoot at her.
        game.combat.hp = game.combat.max_hp;
        let Some(authored) = self.authored else {
            if self.t >= FIRST
                && let Some(at) = tank
                && let Some(p) = game.scene.player.as_mut()
            {
                eprintln!("raised-vehicle-check: she is put {OFF:.0} m from the tank at {at:.1}");
                p.driving = None;
                p.drop_at(at - Vec3::Z * OFF + Vec3::Y * 2.0);
                game.ride = None;
                game.on_foot = true;
                self.authored = Some(at);
            }
            return self.t >= GIVE_UP && fail("the contract's layers have no such tank");
        };
        let Some(v) = game.scene.vehicles.iter().find(|v| v.guid == Some(TANK)) else {
            return self.t >= GIVE_UP && fail("its model is not in");
        };
        let body = v.id.zip(game.scene.world.as_ref());
        let Some((id, world)) = body else {
            self.waited += dt;
            return self.waited >= PATIENCE
                && fail(&format!(
                    "its model has been in for {PATIENCE:.0} s and it has no body"
                ));
        };
        self.placed += dt;
        let Some(m) = world.physics.vehicle_transform(id) else {
            return fail("its body has no place");
        };
        let at = m.w_axis.truncate();
        let stands = Stands {
            wrecked: v.wrecked,
            speed: world.physics.vehicle_velocity(id).length(),
            up: m.y_axis.truncate().normalize_or_zero().y,
            over: (world.physics)
                .cast_ray_past(at + Vec3::Y * 2.0, Vec3::NEG_Y, 6.0, id)
                .map(|(d, _)| d - 2.0),
            drift: (at - authored).with_y(0.0).length(),
            fell: authored.y - at.y,
        };
        self.rested = if stands.well() { self.rested + dt } else { 0.0 };
        if stands.wrecked || self.placed >= SETTLE {
            return fail(&format!(
                "it is not at rest, whole and upright on the ground {:.1} s after it got a \
                 body: {stands:.2?}",
                self.placed
            ));
        }
        if self.rested < REST {
            return false;
        }
        eprintln!(
            "raised-vehicle-check: PASS it got a body {:.1} s after its model came in and is \
             at rest on the ground {:.1} s later: {stands:.2?}",
            self.waited, self.placed
        );
        true
    }
}

fn fail(why: &str) -> bool {
    eprintln!("raised-vehicle-check: FAIL {why}");
    true
}

#[cfg(test)]
mod tests {
    use super::Stands;

    #[test]
    fn only_a_whole_upright_tank_at_rest_on_the_ground_passes() {
        let good = Stands {
            wrecked: false,
            speed: 0.01,
            up: 0.95,
            over: Some(0.1),
            drift: 1.0,
            fell: 4.9,
        };
        assert!(good.well());
        for bad in [
            Stands {
                wrecked: true,
                ..good
            },
            Stands { speed: 3.0, ..good },
            Stands { up: -0.9, ..good },
            Stands { over: None, ..good },
            Stands {
                over: Some(3.0),
                ..good
            },
            Stands {
                drift: 40.0,
                ..good
            },
            Stands {
                fell: f32::NAN,
                ..good
            },
            Stands {
                speed: f32::NAN,
                ..good
            },
            Stands {
                up: f32::NAN,
                ..good
            },
        ] {
            assert!(!bad.well(), "{bad:?}");
        }
    }
}
