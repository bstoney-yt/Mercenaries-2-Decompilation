//! `--winch-check` (with `--mission --skip-to PmcCon013`): she
//! is put in the contract's helicopter once it stands with its winch and
//! what it is to lift, and PmcCon013's toolbox is hooked, carried and
//! stacked as a player would. Her winch button is pressed
//! through her intent, as the keys and the pad press it; the magnet does
//! the rest. The helicopter itself is moved along a set path, and a block
//! of [`BLOCK`] m is put up for the toolbox to be stacked on: a check of
//! the winch alone. The autoplay flies a load by its keys
//! ([`crate::winch_lift`]). Before that the container beside it
//! (47,960 kg) is hooked the same way and lifted by the helicopter's own
//! climb, the key held as a player holds it: it must stay over
//! [`LIFTED`] m up for [`HELD`] s. The contract's own script then judges
//! it (over 5 m up, still, and off the winch for 3 s). `winch-check:`
//! lines, ending in `PASS` or `FAIL`. Her autoplay is held while it runs.
//! A test driver: nothing in play depends on it.

use crate::game::Game;
use crate::player::Intent;
use m2_math::glam::{Quat, Vec3};

/// PmcCon013's toolbox, `PmcCon013_Target`.
const TOOLBOX: u32 = 0xf9910;
/// The helicopter the contract sends her to, `PmcCon013_Copter01`.
const COPTER: u32 = 0xf9a29;
/// How long it stands ready before she is put in it, seconds: the
/// contract's script first starts to listen for her boarding it.
const READY: f32 = 5.0;
/// The container by it, `_port_containerb` (of the layer with the
/// helicopters, `vz_state_pmccon013_mp`, the one the contract loads: the
/// check once waited for `_sp`'s, which never stands), and how high and how long it
/// must hang (metres over where it stood, seconds), within how long.
const CONTAINER: u32 = 0xf9a28;
const LIFTED: f32 = 3.0;
const HELD: f32 = 10.0;
const LIFT_LIMIT: f32 = 60.0;
/// How far ahead she works the climb key with it on, seconds.
const LEAD: f32 = 1.5;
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
/// How far over what it is to take the hook hangs, metres: inside the
/// helicopter's `MagnetRadius` (1 m), which 0x82197710 wants it within. At a
/// metre it was only drawn, on a cable with no slack to let it.
const OVER: f32 = 0.5;
const STILL: f32 = 2.5;
/// How long all that may take, seconds.
const WAIT_LIMIT: f32 = 240.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Waiting,
    /// To over the container, the cable out, and up with it under her own
    /// climb.
    OverContainer,
    HookingContainer,
    LiftingContainer,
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
    /// Since when the helicopter and what it is to lift stand ready.
    ready: Option<f32>,
    /// When this phase began, seconds into play.
    since: f32,
    /// The helicopter's place and turn.
    at: Vec3,
    turn: Quat,
    /// Where the container stood and its top over that, and since when it
    /// hangs high enough.
    container: (Vec3, f32),
    high: Option<f32>,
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
            ready: None,
            since: 0.0,
            at: Vec3::ZERO,
            turn: Quat::IDENTITY,
            container: (Vec3::ZERO, 0.0),
            high: None,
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

    /// Puts her at the helicopter's controls once it has stood [`READY`]
    /// with its winch, the toolbox and the container up. `Ok`: she is in it
    /// and all stands; else what is still missing.
    fn seat(&mut self, game: &mut Game, t: f32) -> Result<(), &'static str> {
        let copter = game.scene.vehicles.iter().position(|v| {
            v.guid == Some(COPTER) && v.id.is_some_and(|id| game.winches.rig(id).is_some())
        });
        let up = |e| game.scene.props.model_box(e).is_some();
        let missing = match copter {
            None => Some("the helicopter isn't standing with a winch"),
            _ if !up(TOOLBOX) => Some("the toolbox isn't up"),
            _ if !up(CONTAINER) => Some("the container isn't up"),
            _ => None,
        };
        let (Some(i), None) = (copter, missing) else {
            self.ready = None;
            return Err(missing.unwrap_or("no helicopter"));
        };
        if t - *self.ready.get_or_insert(t) < READY {
            return Err("it has only just come up");
        }
        let Some(p) = game.scene.player.as_mut() else {
            return Err("she isn't in play");
        };
        if p.driving != Some(i) {
            p.driving = Some(i);
            p.landed = true;
            game.take_from_driver(i);
            game.scripts_seated = true;
            eprintln!("winch-check: she is put in {COPTER:#x} at {t:.1} s");
        }
        Ok(())
    }

    /// A step of `dt`, `t` seconds into play: what she presses.
    pub fn step(&mut self, game: &mut Game, t: f32, dt: f32) -> Intent {
        let mut intent = Intent::default();
        if self.phase == Phase::Done {
            return intent;
        }
        if self.phase == Phase::Waiting
            && let Err(missing) = self.seat(game, t)
        {
            if t > WAIT_LIMIT {
                self.fail(&format!("not in the helicopter: {missing}"));
            }
            return intent;
        }
        let heli = (game.scene.player.as_ref())
            .and_then(|p| p.driving)
            .and_then(|i| game.scene.vehicles[i].id)
            .and_then(|id| Some((id, game.winches.rig(id)?)));
        let held = game.winches.props_held();
        let box_at = game.scene.props.place_of(TOOLBOX);
        let container = (game.scene.props.place_of(CONTAINER))
            .zip(game.scene.props.model_box(CONTAINER))
            .map(|(at, (_, lo, hi))| (at, hi.y - lo.y));
        let Some(world) = game.scene.world.as_mut() else {
            return intent;
        };
        let physics = &mut world.physics;
        let Some((id, (bone, length))) = heli else {
            self.fail("she is out of the helicopter");
            return intent;
        };
        if self.phase == Phase::Waiting {
            let (Some(start), Some(at), Some((_, lo, hi)), Some(container)) = (
                box_at,
                physics.vehicle_transform(id),
                game.scene.props.model_box(TOOLBOX),
                container,
            ) else {
                return intent;
            };
            (_, self.turn, self.at) = at.to_scale_rotation_translation();
            self.start = start;
            self.container = container;
            self.top = hi.y - lo.y;
            physics.add_static(
                m2_engine::StaticKey::Member(usize::MAX, 0),
                &m2_engine::CollisionShape::cuboid(Vec3::new(BLOCK_HALF, BLOCK * 0.5, BLOCK_HALF)),
                start + BLOCK_FROM + Vec3::Y * (BLOCK * 0.5),
                Quat::IDENTITY,
            );
            eprintln!("winch-check: she is in it; the toolbox stands at {start:.2}");
            self.go(Phase::OverContainer, t);
        }
        if self.phase == Phase::LiftingContainer {
            let Some(up) = (game.scene.props.loose_places(physics).into_iter())
                .find(|l| l.0 == CONTAINER)
                .map(|l| l.1.y - self.container.0.y)
            else {
                self.fail("the container is gone");
                return intent;
            };
            if !held.contains(&(CONTAINER, id)) {
                let why = format!("the container came off the winch {up:.2} m up");
                self.fail(&why);
                return intent;
            }
            // Up with it, then the key worked to keep it there, as a
            // player does: early, since the load answers late.
            let climb = (up - self.last.0) / dt;
            self.last = (up, t);
            intent.hold_jump = up + climb * LEAD < LIFTED + 5.0;
            self.high = (up > LIFTED).then(|| self.high.unwrap_or(t));
            if self.high.is_some_and(|since| t - since >= HELD) {
                eprintln!(
                    "winch-check: the container (47,960 kg) hung over {LIFTED} m up for {HELD} s"
                );
                intent = Intent::default();
                intent.trigger.next_explosive = true;
                if let Some(at) = physics.vehicle_transform(id) {
                    self.at = at.w_axis.truncate();
                }
                self.go(Phase::Over, t);
            } else if t - self.since > LIFT_LIMIT {
                let why = format!("the container is only {up:.2} m up");
                self.fail(&why);
            }
            return intent;
        }
        // Where the helicopter is for its winch's bone to be at `p`.
        let under = |p: Vec3| p - self.turn * bone;
        let over_box = under(self.start + Vec3::Y * (self.top + length + OVER));
        let block = self.start + BLOCK_FROM + Vec3::Y * BLOCK;
        let (crate_at, crate_top) = self.container;
        let to = match self.phase {
            Phase::OverContainer | Phase::HookingContainer => {
                under(crate_at + Vec3::Y * (crate_top + length + OVER))
            }
            Phase::Over | Phase::Hooking => over_box,
            // Let go, up and away before the magnet looks again.
            Phase::Lifting | Phase::Dropped => under(block + Vec3::Y * (self.top + length + 4.0)),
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
        // Its climb held, so its rotor is at full when it is let fly.
        intent.hold_jump = matches!(self.phase, Phase::OverContainer | Phase::HookingContainer);
        match self.phase {
            Phase::OverContainer if there && waited > 1.0 => {
                intent.trigger.next_explosive = true;
                self.go(Phase::HookingContainer, t);
            }
            Phase::HookingContainer if held.contains(&(CONTAINER, id)) => {
                eprintln!("winch-check: the magnet has the container after {waited:.1} s");
                self.last = (0.0, t);
                self.go(Phase::LiftingContainer, t);
            }
            Phase::HookingContainer if waited > HOOK_LIMIT => {
                self.fail("the magnet never took the container");
            }
            // The cable is still out from the container: the magnet may
            // have the toolbox on the way down.
            Phase::Over if (there && waited > 1.0) || on => {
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
