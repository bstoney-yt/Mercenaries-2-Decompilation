//! `--drown-check` (with `--mission --skip-to OilCon020`): one the game
//! runs dies in water out of his depth, and she swims on in it
//! ([`m2_engine::on_foot::swim::drowns`]). The same scene as was watched
//! in the 360 game: she is put in the sea off the contract's dock, then
//! its two soldiers are let go a little over where they go. The first
//! goes back down on the dock and must live; the second goes into the
//! water beside her and must die, while she goes on swimming. Prints
//! `drown-check:` lines, ending in `PASS` or `FAIL`. A test driver:
//! nothing in play depends on it, and its numbers only measure.

use m2_math::glam::Vec3;

use crate::game::Game;
use crate::npc::Npc;

/// In the sea off the dock, where the 360 game was watched.
const SEA: Vec3 = Vec3::new(2715.0, -36.0, -440.0);
/// The dock's soldiers (`VZ Soldier`): who is let go on land, and who in
/// the water.
const DRY: u32 = 0xfa486;
const WET: u32 = 0xfa488;
/// How long she floats before the first, and how long each is watched,
/// seconds.
const WATCH: f32 = 5.0;
/// How far over where he goes each is let go, metres (under any fall
/// that hurts), and how far from her he goes in.
const OVER: f32 = 0.5;
const BESIDE: f32 = 3.0;
/// How long the soldiers may take to come in, seconds.
const WAIT_LIMIT: f32 = 240.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    /// For her to stand in play.
    Waiting,
    /// In the sea, the soldiers to come in.
    Floating,
    /// The first let go on the dock.
    Dry,
    /// The second let go in the water; when he died, if he has.
    Wet {
        died: Option<f32>,
        swam: bool,
    },
    Done,
}

#[derive(Debug)]
pub struct DrownCheck {
    phase: Phase,
    /// When the phase began, seconds of play.
    since: f32,
}

fn him(game: &mut Game, spawn: u32) -> Option<&mut Npc> {
    (game.scene.people.npcs.iter_mut()).find(|n| n.spawn == Some(spawn))
}

/// Whether he stands in play, the game's to run and unhurt.
fn ready(game: &mut Game, spawn: u32) -> bool {
    him(game, spawn).is_some_and(|n| n.ai_run && n.alive && n.landed && n.down.is_none())
}

/// Lets him go over `to`, else over where he stands.
fn let_go(game: &mut Game, spawn: u32, to: Option<Vec3>) {
    if let Some(n) = him(game, spawn) {
        let to = to.unwrap_or(n.character.position);
        eprintln!(
            "drown-check: {spawn:08x} at {:.1}, health {:.0}, is let go over {to:.1}",
            n.character.position, n.hp
        );
        n.character.position = to + Vec3::Y * OVER;
        n.character.velocity = Vec3::ZERO;
    }
}

impl DrownCheck {
    pub fn new() -> Self {
        Self {
            phase: Phase::Waiting,
            since: 0.0,
        }
    }

    fn go(&mut self, phase: Phase, now: f32) {
        (self.phase, self.since) = (phase, now);
    }

    fn fail(&mut self, why: &str, now: f32) {
        eprintln!("drown-check: FAIL {why}");
        self.go(Phase::Done, now);
    }

    /// One step of play, `now` seconds in.
    pub fn step(&mut self, game: &mut Game, now: f32) {
        let for_long = now - self.since;
        let her = game.scene.player.as_ref();
        let swims = her.is_some_and(|p| p.swimming()) && game.combat.hp > 0.0;
        let at = her.map_or(SEA, |p| p.character.position);
        match self.phase {
            Phase::Waiting => {
                if let Some(p) = game.scene.player.as_mut().filter(|p| p.landed) {
                    p.swim_at(SEA);
                    self.go(Phase::Floating, now);
                }
            }
            Phase::Floating => {
                if for_long >= WATCH && swims && ready(game, DRY) && ready(game, WET) {
                    let_go(game, DRY, None);
                    self.go(Phase::Dry, now);
                } else if for_long > WAIT_LIMIT {
                    self.fail("she or the dock's soldiers never got there", now);
                }
            }
            Phase::Dry if for_long >= WATCH => {
                if !him(game, DRY).is_some_and(|n| n.alive) {
                    self.fail("the one let go on the dock is dead or gone", now);
                } else {
                    let_go(game, WET, Some(at + Vec3::X * BESIDE));
                    let (died, swam) = (None, true);
                    self.go(Phase::Wet { died, swam }, now);
                }
            }
            Phase::Wet { died, swam } => {
                let dead = him(game, WET).is_some_and(|n| !n.alive);
                let died = died.or(dead.then_some(for_long));
                let swam = swam && swims;
                self.phase = Phase::Wet { died, swam };
                if for_long >= WATCH {
                    let ok = died.is_some() && swam;
                    eprintln!(
                        "drown-check: {} the one let go on the dock lived; the one in the water died {}; she {} ({:.0} health)",
                        if ok { "PASS" } else { "FAIL" },
                        died.map_or("never".to_owned(), |t| format!("{t:.2} s in")),
                        if swam {
                            "swam throughout"
                        } else {
                            "did not swim throughout"
                        },
                        game.combat.hp
                    );
                    self.go(Phase::Done, now);
                }
            }
            Phase::Dry | Phase::Done => {}
        }
    }
}
