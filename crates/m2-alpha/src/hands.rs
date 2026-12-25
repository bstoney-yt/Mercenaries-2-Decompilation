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
use crate::support::Phase;

/// What she can do with her hands now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hands {
    /// Who has her controls: `"hers"`, or what keeps them.
    pub controls: &'static str,
    /// Where a throw of hers stands ([`crate::combat::Combat::throw_state`]).
    pub throw: &'static str,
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
                Phase::Designating { .. } if support.lasing() => "the laser designator's",
                _ => "the satellite's",
            }
        };
        Some(Self {
            controls,
            throw: game.combat.throw_state(),
            smoke: game.combat.to_throw,
            away: p.weapons_away(),
            standing: p.standing(),
        })
    }
}

/// The last state told, and how long it has held, seconds.
#[derive(Debug, Default)]
pub struct HandsWatch {
    last: Option<Hands>,
    held: f32,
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
                " (for {held:.1} s before: controls {}, throw {})",
                w.controls, w.throw
            )
        });
        Some(format!(
            "hands-check: controls {}, throw {}, smoke to throw {}, weapons away {}, standing {:?}{before}",
            now.controls, now.throw, now.smoke, now.away, now.standing
        ))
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
        assert!(line.contains("standing Settled (for 1.0 s before: controls hers, throw none)"));
        assert_eq!(w.step(menu, 5.0), None);
        let line = w.step(hers, 0.1).unwrap();
        assert!(line.contains("(for 5.1 s before: controls the support menu's"));
    }
}
