//! `--winch-check` (with `--mission --autoplay --skip-to PmcCon013`): once
//! she sits in a helicopter with a winch, PmcCon013's toolbox is hooked,
//! carried and stacked as a player would. Her winch button is pressed
//! through her intent, as the keys and the pad press it; the magnet does
//! the rest. The helicopter itself is moved along a set path, and a block
//! of [`BLOCK`] m is put up for the toolbox to be stacked on, since the
//! autoplay can't fly a load yet. The contract's own script then judges
//! it (over 5 m up, still, and off the winch for 3 s). `winch-check:`
//! lines, ending in `PASS` or `FAIL`. Her autoplay is held while it runs.
//! A test driver: nothing in play depends on it.

use crate::game::Game;
use crate::player::Intent;
use m2_math::glam::{Quat, Vec3};

/// PmcCon013's toolbox, `PmcCon013_Target`.
const TOOLBOX: u32 = 0xf9910;
/// How high the block is, and half its sides, metres.
const BLOCK: f32 = 6.0;
const BLOCK_HALF: f32 = 2.5;
/// Where the block stands from the toolbox: inside the script's 10 m.
const BLOCK_FROM: Vec3 = Vec3::new(0.0, 0.0, -6.0);
/// How fast the helicopter is moved, m/s, and how high over the toolbox
/// it crosses to it.
const SPEED: f32 = 2.0;
const CROSS: f32 = 16.0;
/// How long the magnet may take, and the toolbox must lie still, seconds.
const HOOK_LIMIT: f32 = 40.0;
const STILL: f32 = 2.5;
/// How long she may take to get in, seconds.
const WAIT_LIMIT: f32 = 240.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Waiting,
    /// To over the toolbox, up first.
    Over,
    /// The cable out: until the magnet has it.
    Hooking,
    /// Up and to over the block, then down to it.
    Lifting,
    Lowering,
    /// Let go: the cable reeled in, the toolbox to lie still.
    Dropped,
    Done,
}

#[derive(Debug)]
pub struct WinchCheck {
    phase: Phase,
    /// When this phase began, seconds into play.
    since: f32,
    /// The helicopter's place and turn.
    at: Vec3,
    turn: Quat,
    /// Where the toolbox stood, and its hang point over that.
    start: Vec3,
    top: f32,
    /// Its height at the last step, and since when it is the same.
    last: (f32, f32),
}

impl WinchCheck {
    pub fn new() -> Self {
        Self {
            phase: Phase::Waiting,
            since: 0.0,
            at: Vec3::ZERO,
            turn: Quat::IDENTITY,
            start: Vec3::ZERO,
            top: 0.0,
            last: (0.0, 0.0),
        }
    }

    /// Whether it is under way (her autoplay held).
    pub fn holding(&self) -> bool {
        !matches!(self.phase, Phase::Waiting | Phase::Done)
    }

    fn go(&mut self, phase: Phase, t: f32) {
        self.phase = phase;
        self.since = t;
    }

    fn fail(&mut self, why: &str) {
        eprintln!("winch-check: FAIL: {why} ({:?})", self.phase);
        self.phase = Phase::Done;
    }

    /// A step of `dt`, `t` seconds into play: what she presses.
    pub fn step(&mut self, game: &mut Game, t: f32, dt: f32) -> Intent {
        let mut intent = Intent::default();
        if self.phase == Phase::Done {
            return intent;
        }
        let heli = (game.scene.player.as_ref())
            .and_then(|p| p.driving)
            .and_then(|i| game.scene.vehicles[i].id)
            .and_then(|id| Some((id, game.winches.rig(id)?)));
        let held = game.winches.props_held();
        let box_at = game.scene.props.place_of(TOOLBOX);
        let Some(world) = game.scene.world.as_mut() else {
            return intent;
        };
        let physics = &mut world.physics;
        let Some((id, (bone, length))) = heli else {
            if self.phase != Phase::Waiting {
                self.fail("she is out of the helicopter");
            } else if t > WAIT_LIMIT {
                self.fail("she never got into a helicopter with a winch");
            }
            return intent;
        };
        if self.phase == Phase::Waiting {
            let (Some(start), Some(at), Some((_, lo, hi))) = (
                box_at,
                physics.vehicle_transform(id),
                game.scene.props.model_box(TOOLBOX),
            ) else {
                return intent;
            };
            (_, self.turn, self.at) = at.to_scale_rotation_translation();
            self.start = start;
            self.top = hi.y - lo.y;
            physics.add_static(
                m2_engine::StaticKey::Member(usize::MAX, 0),
                &m2_engine::CollisionShape::cuboid(Vec3::new(BLOCK_HALF, BLOCK * 0.5, BLOCK_HALF)),
                start + BLOCK_FROM + Vec3::Y * (BLOCK * 0.5),
                Quat::IDENTITY,
            );
            eprintln!("winch-check: she is in it; the toolbox stands at {start:.2}");
            self.go(Phase::Over, t);
        }
        // Where the helicopter is for its winch's bone to be at `p`.
        let under = |p: Vec3| p - self.turn * bone;
        let over_box = under(self.start + Vec3::Y * (self.top + length + 1.0));
        let block = self.start + BLOCK_FROM + Vec3::Y * BLOCK;
        let to = match self.phase {
            Phase::Over | Phase::Hooking => over_box,
            Phase::Lifting => under(block + Vec3::Y * (self.top + length + 4.0)),
            _ => under(block + Vec3::Y * (self.top + length + 0.5)),
        };
        // Up, across, then down.
        let cross = self.start.y + CROSS;
        let flat = (to - self.at).with_y(0.0).length();
        let next = match flat > 0.05 {
            true if self.at.y < cross.min(to.y + 4.0) - 0.05 => self.at.with_y(cross),
            true => to.with_y(self.at.y),
            false => to,
        };
        self.at += (next - self.at).clamp_length_max(SPEED * dt);
        physics.place_vehicle(id, self.at, self.turn);
        let there = self.at.distance(to) < 0.05;
        let waited = t - self.since;
        let on = held.contains(&(TOOLBOX, id));
        match self.phase {
            Phase::Over if there && waited > 1.0 => {
                intent.trigger.next_explosive = true;
                self.go(Phase::Hooking, t);
            }
            Phase::Hooking if on => {
                eprintln!("winch-check: the magnet has it after {waited:.1} s");
                self.go(Phase::Lifting, t);
            }
            Phase::Hooking if waited > HOOK_LIMIT => self.fail("the magnet never took it"),
            Phase::Lifting | Phase::Lowering if !on => self.fail("it came off the winch"),
            Phase::Lifting if there && waited > 30.0 => self.go(Phase::Lowering, t),
            Phase::Lowering if there && waited > 15.0 => {
                intent.trigger.next_explosive = true;
                self.last = (f32::NAN, t);
                self.go(Phase::Dropped, t);
            }
            Phase::Dropped => {
                let at = (game.scene.props.loose_places(physics).into_iter())
                    .find(|l| l.0 == TOOLBOX)
                    .map(|l| l.1.y - self.start.y);
                let Some(height) = at else {
                    self.fail("the toolbox is gone");
                    return intent;
                };
                if height != self.last.0 {
                    self.last = (height, t);
                }
                if !on && height > 5.0 && t - self.last.1 >= STILL {
                    eprintln!(
                        "winch-check: PASS: let go, it lies still {height:.2} m over its start"
                    );
                    self.phase = Phase::Done;
                } else if waited > 60.0 {
                    let still = t - self.last.1;
                    let why = format!("on {on}, {height:.2} m up, still for {still:.1} s");
                    self.fail(&why);
                }
            }
            _ => {}
        }
        intent
    }
}
