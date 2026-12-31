//! `--scripted-prop-check`: an outpost's intercom, spawned near her as the
//! outposts' scripts do and then turned a quarter, stands turned; and an
//! action the scripts offer on it with a reach below zero (as they do on
//! an oil tank) is offered beside it, past [`CONTEXT_REACH`] from its
//! place.
//!
//! [`CONTEXT_REACH`]: m2_game::api::CONTEXT_REACH

use m2_game::mission::Mission;
use m2_math::glam::{Quat, Vec3};

use crate::game::Game;

/// The name the check gives its prop.
const NAME: &str = "scripted-prop-check";
/// How far from her it is put, metres.
const OFF: f32 = 6.0;
/// The turn asked for, degrees.
const TURN: f32 = 90.0;
/// The reach of its action, as the munitions' scripts give theirs, and how
/// far from its box she is put, metres.
const REACH: f32 = -3.0;
const BESIDE: f32 = 2.5;
/// Seconds before it starts, she on foot or still seated; it waits for her
/// or for the prop's model; and she stands by it.
const SETTLED: f32 = 2.0;
const SEATED: f32 = 20.0;
const GIVE_UP: f32 = 120.0;
const WAIT: f32 = 3.0;

#[derive(Debug, Default)]
enum Stage {
    #[default]
    Start,
    Spawned,
    Beside {
        prop: u32,
        turned: bool,
    },
    Done,
}

/// The check, stepped each frame of the mission.
#[derive(Debug, Default)]
pub struct Check {
    t: f32,
    stage: Stage,
}

impl Check {
    fn next(&mut self, stage: Stage) {
        (self.t, self.stage) = (0.0, stage);
    }

    fn end(&mut self, pass: bool, what: &str) {
        let verdict = if pass { "PASS" } else { "FAIL" };
        eprintln!("scripted-prop-check: {verdict} {what}");
        self.next(Stage::Done);
    }

    pub fn tick(&mut self, game: &mut Game, mission: &Mission, dt: f32) {
        self.t += dt;
        match self.stage {
            Stage::Start => {
                let her = game.scene.player.as_ref();
                let on_foot = her.is_some_and(|p| game.on_foot && p.driving.is_none());
                // Still seated (the start's boat): from where she sits.
                let since = if on_foot { SETTLED } else { SEATED };
                let Some(at) = her.map(|p| p.character.position) else {
                    if self.t > GIVE_UP {
                        self.end(false, "she never came into play");
                    }
                    return;
                };
                if self.t < since {
                    return;
                }
                let spawn = format!(
                    r#"local g = Pg.Spawn("_global_intercomA (Invincible)", {}, {}, {}, 0)
                    Object.SetName(g, "{NAME}")
                    Object.SetYaw(g, {TURN})
                    Pg.AddContextAction(g, "[ContextAction.Talk]", {REACH})"#,
                    at.x + OFF,
                    at.y,
                    at.z
                );
                match mission.lua().load(spawn).exec() {
                    Ok(()) => self.next(Stage::Spawned),
                    Err(e) => self.end(false, &format!("the intercom's spawn: {e}")),
                }
            }
            Stage::Spawned => {
                let prop = {
                    let w = mission.world().borrow();
                    w.objects.iter().find(|(_, o)| o.name == NAME).map(|o| *o.0)
                };
                let shown = prop.and_then(|g| Some((g, game.scene.props.placed_bounds(g)?)));
                let Some((prop, (place, (_, hi)))) = shown else {
                    if self.t > GIVE_UP {
                        self.end(false, "the intercom was never shown");
                    }
                    return;
                };
                let (_, rotation, at) = place.to_scale_rotation_translation();
                let to = Quat::from_rotation_y(TURN.to_radians());
                let turned = rotation.angle_between(to) < 0.02;
                let beside = place.transform_point3(Vec3::new(hi.x + BESIDE, 0.0, 0.0));
                eprintln!(
                    "scripted-prop-check: {prop:#x} at {at:.1}, turned {turned}; she is put at \
                     {beside:.1}"
                );
                if let Some(p) = game.scene.player.as_mut() {
                    p.driving = None;
                    p.drop_at(beside);
                }
                game.on_foot = true;
                self.next(Stage::Beside { prop, turned });
            }
            Stage::Beside { prop, turned } => {
                let offered = game.context.as_ref().is_some_and(|c| c.0 == prop);
                if !offered && self.t < WAIT {
                    return;
                }
                let what = format!("the intercom turned: {turned}, offered beside it: {offered}");
                self.end(turned && offered, &what);
            }
            Stage::Done => {}
        }
    }
}
