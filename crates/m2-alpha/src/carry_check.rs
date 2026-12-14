//! `--carry-check <s>` (with `--mission --autoplay --after-contract`): that
//! long after the contract, the nearest placed person is knocked down,
//! subdued and picked up by her, as the HVT capture does, and after five
//! seconds carried the check says whether they are carried as the 360
//! carries them: at her root (`HumanPair_Attach` 0x8225BCC8, no offset)
//! and playing one of their `Carried` loops (`carry-check:` lines, ending
//! in `PASS` or `FAIL`). A test driver: nothing in play depends on it.

use crate::game::Game;
use crate::npc::Down;
use m2_math::glam::Vec3;

/// How long she carries them before the check is judged, seconds.
const CARRIED_FOR: f32 = 5.0;
/// How long the knock-down or the subdue may take before the check
/// fails, seconds.
const STEP_LIMIT: f32 = 30.0;
/// How near her root they must be, metres.
const AT_ROOT: f32 = 0.05;

enum Phase {
    Waiting,
    Knocking(u32, f32),
    Subduing(u32, f32),
    Carrying(u32, f32),
    Done,
}

pub struct CarryCheck {
    at: f32,
    phase: Phase,
}

impl CarryCheck {
    pub fn new(at: f32) -> Self {
        Self {
            at,
            phase: Phase::Waiting,
        }
    }

    /// A step, `t` seconds after the contract.
    pub fn step(&mut self, game: &mut Game, t: f32, tick: f32) {
        // 20 s before: out of the HQ onto the villa's grounds, where the
        // layers place people (as `--bash-target` does).
        if (t - (self.at - 20.0)).abs() < tick / 2.0
            && let Some(p) = game.scene.player.as_mut()
            && p.character.position.y > 300.0
        {
            p.drop_at(Vec3::new(2362.0, 0.0, -1150.0));
            eprintln!("carry-check: out of the HQ, onto the villa's grounds");
        }
        let npc = |game: &mut Game, g: u32| {
            game.scene
                .people
                .npcs
                .iter()
                .position(|n| n.spawn == Some(g))
        };
        match self.phase {
            Phase::Waiting if t >= self.at => {
                let Some(her) = game.scene.player.as_ref().map(|p| p.character.position) else {
                    return;
                };
                let nearest = game
                    .scene
                    .people
                    .npcs
                    .iter()
                    .filter(|n| n.alive && n.landed && !n.held && n.down.is_none())
                    .filter_map(|n| Some((n.spawn?, n.character.position)))
                    .min_by(|a, b| a.1.distance(her).total_cmp(&b.1.distance(her)));
                let Some((g, there)) = nearest else {
                    eprintln!("carry-check: FAIL: nobody near her to carry");
                    self.phase = Phase::Done;
                    return;
                };
                if let Some(p) = game.scene.player.as_mut() {
                    let back = (her - there).with_y(0.0).normalize_or(Vec3::X);
                    p.drop_at(there + back * 1.2);
                    p.facing = (-back.x).atan2(-back.z);
                }
                if let Some(k) = npc(game, g) {
                    game.scene.people.npcs[k].knock_down();
                }
                eprintln!("carry-check: knocks {g:#x} down at {there:.1}");
                self.phase = Phase::Knocking(g, t);
            }
            Phase::Knocking(g, since) => {
                let Some(k) = npc(game, g) else {
                    eprintln!("carry-check: FAIL: {g:#x} is gone");
                    self.phase = Phase::Done;
                    return;
                };
                if matches!(game.scene.people.npcs[k].down, Some(Down::Knocked(_))) {
                    let at = game.scene.people.npcs[k].character.position;
                    let seconds = game.scene.player.as_mut().and_then(|p| p.start_subdue(at));
                    game.scene.people.npcs[k].subdue(seconds);
                    eprintln!("carry-check: subdues {g:#x}");
                    self.phase = Phase::Subduing(g, t);
                } else if t - since > STEP_LIMIT {
                    eprintln!("carry-check: FAIL: {g:#x} never lay down");
                    self.phase = Phase::Done;
                }
            }
            Phase::Subduing(g, since) => {
                let Some(k) = npc(game, g) else {
                    eprintln!("carry-check: FAIL: {g:#x} is gone");
                    self.phase = Phase::Done;
                    return;
                };
                if game.scene.people.npcs[k].down == Some(Down::Subdued) {
                    game.scene.people.npcs[k].carry(true);
                    if let Some(p) = game.scene.player.as_mut() {
                        let clip = p.moves.carry_pickup;
                        p.start_driven(clip, false);
                    }
                    eprintln!("carry-check: picks {g:#x} up");
                    self.phase = Phase::Carrying(g, t);
                } else if t - since > STEP_LIMIT {
                    eprintln!("carry-check: FAIL: {g:#x} was never subdued");
                    self.phase = Phase::Done;
                }
            }
            Phase::Carrying(g, since) if t - since >= CARRIED_FOR => {
                self.phase = Phase::Done;
                let Some(k) = npc(game, g) else {
                    eprintln!("carry-check: FAIL: {g:#x} is gone");
                    return;
                };
                let Some(her) = game.scene.player.as_ref().map(|p| p.character.position) else {
                    return;
                };
                let n = &game.scene.people.npcs[k];
                let off = n.character.position.distance(her);
                let carried = n.down == Some(Down::Carried);
                let looping = n.plays_carried_loop();
                eprintln!(
                    "carry-check: {g:#x} carried {carried}, {off:.3} m from her root, a Carried loop playing {looping}"
                );
                if carried && off < AT_ROOT && looping {
                    eprintln!("carry-check: PASS");
                } else {
                    eprintln!("carry-check: FAIL");
                }
            }
            _ => {}
        }
    }
}
