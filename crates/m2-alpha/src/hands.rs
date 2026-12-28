//! What has her hands and her controls, said in the console each time it
//! changes (`hands-check:`), with how she stands and how long the last
//! state held.
//!
//! Diagnostic, the port's own: a play test of 2026-12-24 had her stuck in
//! an idle, her rifle hanging down, until fire was pressed, and its log
//! could not say what held her
//! (`docs/fidelity/gaps/stuck-idle-after-throw.md`). It changes nothing.

use m2_engine::stand_idle::Standing;

use crate::game::Game;
use crate::player::Player;
use crate::support::Phase;

/// The clips of hers that hold off her standing idle or play over her upper
/// body, by [`Clips`]' order.
const CLIPS: [&str; 8] = [
    "grab", "throw", "bash", "detonate", "switch", "reload", "pick up", "subdue",
];

/// Which of [`CLIPS`] are under way, as the player herself has them. The
/// fight keeps a throw's state of its own ([`Hands::throw`]): a clip left
/// running with that state clear shows here alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Clips([bool; CLIPS.len()]);

impl Clips {
    fn of(p: &Player) -> Self {
        Self([
            p.grabbing.is_some(),
            p.throwing.is_some(),
            p.bashing.is_some(),
            p.detonating.is_some(),
            p.switching.is_some(),
            p.reloading.is_some(),
            p.picking.is_some(),
            p.subduing.is_some(),
        ])
    }
}

impl std::fmt::Display for Clips {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let on: Vec<&str> = CLIPS
            .iter()
            .zip(self.0)
            .filter_map(|(name, on)| on.then_some(*name))
            .collect();
        if on.is_empty() {
            f.write_str("none")
        } else {
            f.write_str(&on.join(" + "))
        }
    }
}

/// What she can do with her hands now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hands {
    /// Who has her controls: `"hers"`, or what keeps them.
    pub controls: &'static str,
    /// Where a throw of hers stands ([`crate::combat::Combat::throw_state`]).
    pub throw: &'static str,
    /// The clips under way on her.
    pub clips: Clips,
    /// A smoke the scripts handed her is hers to throw.
    pub smoke: bool,
    /// Her weapons are put away (by the scripts, or swimming).
    pub away: bool,
    /// How she stands. Its changes alone are not told (`anim: standing`
    /// tells them).
    pub standing: Standing,
}

impl Hands {
    pub fn of(game: &Game) -> Option<Self> {
        let p = game.scene.player.as_ref()?;
        let support = &game.support;
        let controls = if game.input_locked {
            "off by the scripts"
        } else if game.dialog_up {
            "a dialog box's"
        } else if game.cinematic && !support.keeps_keys() {
            "a scene's"
        } else if p.down {
            "none, she is down"
        } else if game.boarding.is_some() || p.driving.is_some() {
            "a vehicle's"
        } else if support.pda {
            "the PDA's"
        } else {
            match support.phase {
                Phase::Idle => "hers",
                Phase::Menu => "the support menu's",
                Phase::Designating { .. } if support.lasing() => {
                    "hers, but fire the laser designator's"
                }
                _ => "the satellite's",
            }
        };
        Some(Self {
            controls,
            throw: game.combat.throw_state(),
            clips: Clips::of(p),
            smoke: game.combat.to_throw,
            away: p.weapons_away(),
            standing: p.standing(),
        })
    }
}

/// Asked to walk for this long and standing still, she is said to be held,
/// seconds.
const HELD: f32 = 2.0;
/// Under this she stands still, metres a second (the 360's own standing
/// speed, docs/fidelity/locomotion-node-gait-pick.md).
const STILL: f32 = 0.1;

/// Her on foot and hardly moving, with what else could keep her there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Still {
    /// A clip that moves her itself is under way.
    pub driven: bool,
    pub grounded: bool,
}

impl Still {
    /// None while she moves, or is not on her feet at all.
    pub fn of(game: &Game) -> Option<Self> {
        let p = game.scene.player.as_ref()?;
        let on_foot = game.on_foot && !p.down && p.driving.is_none() && game.boarding.is_none();
        let speed = p.character.velocity.with_y(0.0).length();
        (on_foot && speed < STILL).then(|| Self {
            driven: p.driven.is_some(),
            grounded: p.character.grounded,
        })
    }
}

/// The last state told, and how long it has held, seconds.
#[derive(Debug, Default)]
pub struct HandsWatch {
    last: Option<Hands>,
    held: f32,
    /// How long she has been asked to walk and stood still, seconds.
    asked: f32,
}

impl HandsWatch {
    /// `now` a step of `dt` on: the line to say, if anything but how she
    /// stands changed.
    pub fn step(&mut self, now: Hands, dt: f32) -> Option<String> {
        self.held += dt;
        let was = self.last;
        self.last = Some(now);
        let same = was.is_some_and(|w| {
            now == Hands {
                standing: now.standing,
                ..w
            }
        });
        if same {
            return None;
        }
        let held = std::mem::take(&mut self.held);
        let before = was.map_or(String::new(), |w| {
            format!(
                " (for {held:.1} s before: controls {}, throw {}, clips {})",
                w.controls, w.throw, w.clips
            )
        });
        Some(format!(
            "hands-check: controls {}, throw {}, clips {}, smoke to throw {}, weapons away {}, standing {:?}{before}",
            now.controls, now.throw, now.clips, now.smoke, now.away, now.standing
        ))
    }

    /// The line to say, once, when she has stood still for [`HELD`] seconds
    /// though asked to walk: what could be holding her. `still` is none
    /// while she is not asked to, or goes. A wall she is walked into says
    /// it too, with her controls hers.
    pub fn held(&mut self, now: Hands, still: Option<Still>, dt: f32) -> Option<String> {
        let Some(still) = still else {
            self.asked = 0.0;
            return None;
        };
        let before = self.asked;
        self.asked += dt;
        (before < HELD && self.asked >= HELD).then(|| {
            format!(
                "hands-check: HELD, asked to walk for {HELD:.0} s and standing still: controls {}, \
                 throw {}, clips {}, driven clip {}, grounded {}, weapons away {}, standing {:?}",
                now.controls,
                now.throw,
                now.clips,
                still.driven,
                still.grounded,
                now.away,
                now.standing
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_holds_her_is_told_as_it_changes_and_for_how_long() {
        let hers = Hands {
            controls: "hers",
            throw: "none",
            clips: Clips::default(),
            smoke: false,
            away: false,
            standing: Standing::Idle,
        };
        let mut w = HandsWatch::default();
        assert!(w.step(hers, 0.5).is_some());
        // How she stands alone is no news.
        let settled = Hands {
            standing: Standing::Settled,
            ..hers
        };
        assert_eq!(w.step(settled, 0.5), None);
        let menu = Hands {
            controls: "the support menu's",
            ..settled
        };
        let line = w.step(menu, 0.5).unwrap();
        assert!(line.starts_with("hands-check: controls the support menu's, throw none"));
        assert!(line.contains(
            "standing Settled (for 1.0 s before: controls hers, throw none, clips none)"
        ));
        assert_eq!(w.step(menu, 5.0), None);
        let line = w.step(hers, 0.1).unwrap();
        assert!(line.contains("(for 5.1 s before: controls the support menu's"));
    }

    /// Asked to walk and standing still she is said to be held, once, by
    /// what; going, or asked no more, starts the wait again.
    #[test]
    fn standing_still_though_asked_to_walk_names_what_holds_her_once() {
        let menu = Hands {
            controls: "the support menu's",
            throw: "none",
            clips: Clips::default(),
            smoke: false,
            away: false,
            standing: Standing::Settled,
        };
        let still = Some(Still {
            driven: false,
            grounded: true,
        });
        let mut w = HandsWatch::default();
        assert_eq!(w.held(menu, still, 1.5), None);
        assert_eq!(w.held(menu, None, 0.1), None);
        assert_eq!(w.held(menu, still, 1.5), None);
        let line = w.held(menu, still, 0.6).unwrap();
        assert!(line.contains("HELD") && line.contains("controls the support menu's, throw none"));
        assert!(line.contains("standing Settled"), "{line}");
        assert_eq!(w.held(menu, still, 9.0), None, "once");
        assert_eq!(w.held(menu, None, 0.1), None);
        assert!(w.held(menu, still, 2.0).is_some());
    }

    /// A clip left running on her while the fight has no throw is named,
    /// each by its own name, and so is its end.
    #[test]
    fn a_clip_left_running_is_named_though_the_fight_has_no_throw() {
        use crate::player::Bash;
        type Start = fn(&mut Player);
        fn a_switch() -> crate::held::Switch {
            crate::held::Switch {
                from: Default::default(),
                to: Default::default(),
                time: 0.0,
                stow: None,
                equip: None,
            }
        }
        let starts: [(&str, Start); 7] = [
            ("grab", |p| p.grabbing = Some(0.1)),
            ("throw", |p| p.throwing = Some(0.1)),
            ("detonate", |p| p.detonating = Some((0, 0.1))),
            ("switch", |p| p.switching = Some(a_switch())),
            ("reload", |p| p.reloading = Some((0, 0.1))),
            ("pick up", |p| p.picking = Some((0, 0.1))),
            ("subdue", |p| p.subduing = Some((0, 0.1))),
        ];
        let mut backend = m2_render::NullBackend::new();
        let scene = crate::scene::Scene::new(&mut backend).unwrap();
        let eye = m2_math::glam::Vec3::ZERO;
        let look = m2_math::glam::Vec3::Z;
        let mut game = Game::new(scene, crate::camera::FlyCamera::looking_at(eye, look));
        let mut told = |start: &dyn Fn(&mut Player)| {
            let mut watch = HandsWatch::default();
            game.scene.player = Some(Player::new(0.0, 0.0, 0.0, None));
            watch.step(Hands::of(&game).unwrap(), 0.1);
            start(game.scene.player.as_mut().unwrap());
            let line = watch.step(Hands::of(&game).unwrap(), 0.1);
            assert_eq!(watch.step(Hands::of(&game).unwrap(), 2.0), None);
            game.scene.player = Some(Player::new(0.0, 0.0, 0.0, None));
            let ended = watch.step(Hands::of(&game).unwrap(), 0.1);
            (line.expect("told"), ended.expect("told"))
        };
        for (name, start) in starts {
            let (line, ended) = told(&start);
            let named = format!("controls hers, throw none, clips {name}, ");
            assert!(line.contains(&named), "{line}");
            let after = format!("(for 2.1 s before: controls hers, throw none, clips {name})");
            assert!(ended.contains(&after), "{ended}");
        }
        let (line, _) = told(&|p| {
            p.bashing = Some(Bash::default());
            p.grabbing = Some(0.1);
        });
        assert!(line.contains("clips grab + bash, "), "{line}");
    }
}
