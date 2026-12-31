//! The autoplay's winch step, for PmcCon013's "Stack the toolbox at least
//! 5m off the ground": seated in a helicopter with a winch, she hovers
//! over the load, presses her winch button, climbs with what the magnet
//! takes, sets it on something high enough near where it lay, lets it go
//! with the button and reels in. All through her [`Intent`], as a
//! player's keys and pad fill it: move, climb, descend and the winch
//! button. No game rule is touched.
//!
//! What the contract asks is the script's `PollHeight`, game data: here as
//! [`crate::winch_check`] records it (over 5 m up, still, and off the
//! winch for 3 s; within 10 m).
//!
//! The flying, the margins and the search for a place to set it down are
//! invented bot tuning.

use crate::player::Intent;
use crate::winches::Winches;
use m2_engine::winch::WinchState;
use m2_engine::{Physics, VehicleId};
use m2_math::glam::{Vec2, Vec3};

/// How far over where it lay the objective wants it, m.
pub const HEIGHT: f32 = 5.0;
/// A place to set it on is this much higher at least, m.
const MARGIN: f32 = 0.3;
/// How far from where it lay a place to set it down is looked for, m
/// (inside the script's 10 m).
const SEARCH: i32 = 8;
/// How high over where it lay a place may be, m.
const HIGHEST: f32 = 20.0;
/// How far over the load's top the hook hangs to take it, m (inside the
/// UH1's `MagnetRadius` of 1 m).
const OVER: f32 = 0.5;
/// How high over the load's top she crosses to it, under the hook, m.
const CROSS: f32 = 6.0;
/// Her fastest over the ground and up or down as she works, m/s: a jerk
/// stretches the cable off its load (0x82198308).
const SPEED: f32 = 3.0;
const CLIMB: f32 = 1.5;
/// How fast she lowers it onto its place, m/s.
const LOWER: f32 = 0.5;
/// How long it must lie still on its place before she lets go, s.
const STILL: f32 = 1.0;

/// The load as first seen, about its origin.
#[derive(Clone, Copy, Debug)]
pub struct Shape {
    pub entity: u32,
    /// Its origin, where it lay.
    pub start: Vec3,
    /// Its bottom and top over its origin.
    pub bottom: f32,
    pub top: f32,
    /// Half its narrower side.
    pub half: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Hook,
    Raise,
    Carry,
    Set,
    Clear,
}

/// One load being stacked.
#[derive(Debug)]
pub struct Lift {
    pub load: Shape,
    phase: Phase,
    /// Where it is to be set down (the surface under it), looked for once.
    spot: Option<Option<Vec3>>,
    /// Where her winch's bone is held.
    hold: Vec3,
    /// The load's height at the last tick, and how long it has not changed.
    still: (f32, f32),
}

impl Lift {
    pub fn new(load: Shape) -> Self {
        Self {
            load,
            phase: Phase::Hook,
            spot: None,
            hold: Vec3::ZERO,
            still: (load.start.y, 0.0),
        }
    }

    fn go(&mut self, phase: Phase, gain: f32) {
        eprintln!(
            "autoplay: winch: {phase:?}, the load {gain:.1} m over where it lay{}",
            match self.spot {
                Some(Some(s)) => format!(", its place {s:.1}"),
                _ => String::new(),
            }
        );
        self.phase = phase;
        self.still.1 = 0.0;
    }

    /// One tick in helicopter `heli`, her camera turned `yaw`, the load's
    /// origin now at `at`.
    pub fn step(
        &mut self,
        physics: &Physics,
        winches: &Winches,
        heli: VehicleId,
        yaw: f32,
        at: Vec3,
        dt: f32,
    ) -> Intent {
        let (Some(t), Some((bone, length)), Some(state)) = (
            physics.vehicle_transform(heli),
            winches.rig(heli),
            winches.state(heli),
        ) else {
            return Intent::default();
        };
        let hook_at = t.transform_point3(bone);
        let gain = at.y - self.load.start.y;
        let on = winches.props_held().contains(&(self.load.entity, heli));
        let out = matches!(state, WinchState::Deployed | WinchState::Deploying);
        if (at.y - self.still.0).abs() < 0.02 {
            self.still.1 += dt;
        } else {
            self.still = (at.y, 0.0);
        }
        // Off the winch too low to count: again from the start.
        if !on && self.phase != Phase::Hook && gain < HEIGHT && self.still.1 > STILL {
            self.go(Phase::Hook, gain);
        }
        // How high over where it lay a place's surface is.
        let rest = |s: Vec3| s.y - (self.load.start.y + self.load.bottom);
        let mut press = false;
        let mut rise = CLIMB;
        let to = match self.phase {
            Phase::Hook => {
                if on {
                    let spot = *(self.spot).get_or_insert_with(|| stack_spot(physics, &self.load));
                    if spot.is_none() {
                        eprintln!(
                            "autoplay: winch: nothing {HEIGHT} m up within {SEARCH} m to set it on: held up"
                        );
                    }
                    self.hold = hook_at;
                    self.go(Phase::Raise, gain);
                    hook_at
                } else {
                    let over = at + Vec3::Y * (self.load.top + length + OVER);
                    let flat = (over - hook_at).with_y(0.0).length();
                    let there = flat < 1.0 && (over.y - hook_at.y).abs() < 1.5;
                    // What is not the load is dropped; the cable goes out
                    // once she is over it.
                    press = match winches.loaded(heli) {
                        true => out,
                        false => there && !out,
                    };
                    let cross = at.y + self.load.top + length + CROSS;
                    match flat > 3.0 {
                        true if hook_at.y < cross - 1.0 => hook_at.with_y(cross),
                        true => over.with_y(cross),
                        false => over,
                    }
                }
            }
            Phase::Raise => {
                let spot = self.spot.flatten();
                let want = spot.map_or(HEIGHT + 1.0, |s| (rest(s) + 1.5).max(HEIGHT + 1.0));
                if let Some(s) = spot
                    && gain > want - 0.3
                {
                    self.hold = Vec3::new(s.x, hook_at.y, s.z);
                    self.go(Phase::Carry, gain);
                }
                hook_at.with_y(hook_at.y + want - gain)
            }
            Phase::Carry => {
                let off = (at - self.hold).with_y(0.0).length();
                if off < 0.6 && physics.vehicle_velocity(heli).length() < 0.5 {
                    self.go(Phase::Set, gain);
                }
                self.hold
            }
            Phase::Set => {
                let lowest = self.spot.flatten().map_or(HEIGHT, rest);
                rise = LOWER;
                if gain > lowest + 0.15 && self.still.1 < STILL {
                    self.hold.y = hook_at.y - LOWER;
                } else if on && gain < lowest + 0.4 && self.still.1 >= STILL {
                    press = true;
                    self.hold.y = hook_at.y + 2.0;
                    self.go(Phase::Clear, gain);
                } else if self.still.1 >= STILL {
                    // Caught short of its place: further down.
                    self.hold.y = hook_at.y - LOWER;
                }
                self.hold
            }
            Phase::Clear => {
                // The empty cable in, so the magnet does not take it again.
                press = !on && out;
                self.hold
            }
        };
        let mut intent = fly(physics, heli, hook_at, to, yaw, rise);
        intent.trigger.next_explosive = press;
        intent
    }
}

/// Her move, climb and descend keys for her winch's bone, now at `from`,
/// to go to `to`, `rise` m/s the fastest up or down.
fn fly(physics: &Physics, heli: VehicleId, from: Vec3, to: Vec3, yaw: f32, rise: f32) -> Intent {
    let vel = physics.vehicle_velocity(heli);
    let gap = (to - from).with_y(0.0);
    let want = (gap * 0.4).clamp_length_max(SPEED);
    let push = ((want - vel.with_y(0.0)) / 5.0).clamp_length_max(1.0);
    let ahead = Vec3::new(yaw.sin(), 0.0, yaw.cos());
    let right = Vec3::new(-yaw.cos(), 0.0, yaw.sin());
    let climb = ((to.y - from.y) * 0.5).clamp(-rise, rise) - vel.y;
    Intent {
        movement: Vec2::new(push.dot(right), push.dot(ahead)),
        hold_jump: climb > 0.1,
        reload_held: climb < -0.1,
        ..Intent::default()
    }
}

/// The nearest flat place to where `load` lay, at least [`HEIGHT`] over
/// its bottom: rays down on a metre grid within [`SEARCH`] m.
fn stack_spot(physics: &Physics, load: &Shape) -> Option<Vec3> {
    let floor = load.start.y + load.bottom;
    let surface = |x: f32, z: f32| {
        let from = Vec3::new(x, floor + HIGHEST, z);
        physics
            .cast_ray_fixed(from, Vec3::NEG_Y, HIGHEST - HEIGHT - MARGIN)
            .filter(|(d, normal)| *d > 0.0 && normal.y > 0.95)
            .map(|(d, _)| from.y - d)
    };
    let mut best: Option<(f32, Vec3)> = None;
    for dx in -SEARCH..=SEARCH {
        for dz in -SEARCH..=SEARCH {
            let off = Vec2::new(dx as f32, dz as f32);
            let d = off.length();
            if d > SEARCH as f32 || best.is_some_and(|b| b.0 <= d) {
                continue;
            }
            let (x, z) = (load.start.x + off.x, load.start.z + off.y);
            let Some(y) = surface(x, z) else {
                continue;
            };
            // Room for all of it, level.
            let h = load.half + 0.3;
            let level = [(h, h), (h, -h), (-h, h), (-h, -h)]
                .iter()
                .all(|(a, b)| surface(x + a, z + b).is_some_and(|c| (c - y).abs() < 0.15));
            if level {
                best = Some((d, Vec3::new(x, y, z)));
            }
        }
    }
    best.map(|b| b.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::winches::{Cargo, Load};
    use m2_engine::physics::LoosePiece;
    use m2_engine::winch::WinchParams;

    const DT: f32 = 1.0 / 60.0;
    /// PmcCon013's script timer: the log of the 12-23 nightly has its
    /// objective at 44.8 s and the cancel at 344.7 s.
    const LIMIT: f32 = 300.0;

    /// The load's height over where it lay, each tick, and the winch's
    /// hold on it: the real winch and flight physics, her keys taken as
    /// the game takes them. `block`: a flat top that high, 6 m off.
    fn flown(block: Option<f32>) -> (Vec<(f32, bool)>, Option<WinchState>) {
        let mut p = Physics::new();
        let flat = |p: &mut Physics, key, half: Vec3, at: Vec3| {
            p.add_static(
                m2_engine::StaticKey::Object(key),
                &m2_engine::CollisionShape::cuboid(half),
                at,
                m2_math::glam::Quat::IDENTITY,
            );
        };
        flat(
            &mut p,
            1,
            Vec3::new(200.0, 0.5, 200.0),
            Vec3::new(0.0, -0.5, 0.0),
        );
        if let Some(h) = block {
            flat(
                &mut p,
                2,
                Vec3::new(2.5, h * 0.5, 2.5),
                Vec3::new(0.0, h * 0.5, -6.0),
            );
        }
        let mut spec = crate::npc::tests::tank(Default::default());
        spec.kind = m2_engine::vehicle::HELICOPTER.to_owned();
        spec.wheels = Vec::new();
        spec.tracked = false;
        spec.tuning.flight = Some(m2_engine::tuning::FlightTuning::DEFAULT);
        // As far from the toolbox as the UH1 was from it in the log.
        let heli = p.add_vehicle(&spec, Vec3::new(12.0, 0.0, -9.0), 0.0);
        p.set_driver(heli, Some(m2_engine::Driver::Player));
        let piece = LoosePiece::block(None, Vec3::new(0.0, 0.5, 0.0), Vec3::splat(0.5), 200.0);
        let body = p.add_prop_body(&piece, piece.from_model.inverse(), true);
        p.step_frame(DT);
        let origin = |p: &Physics| p.debris_place(body).unwrap().w_axis.truncate();
        let top = p.debris_hang_point(body, Vec3::Y * 50.0).unwrap().y;
        let start = origin(&p);
        let mut winches = Winches::default();
        // The UH1's cable and where it hangs from (the log's `winch:` line).
        winches.add(heli, WinchParams::default(), Vec3::new(0.0, 0.59, 3.43));
        let mut lift = Lift::new(Shape {
            entity: 0xf9910,
            start,
            bottom: top - 1.0 - start.y,
            top: top - start.y,
            half: 0.5,
        });
        let cargo = [Cargo {
            id: Load::Prop(0xf9910, body),
            points: Vec::new(),
            carriable: true,
        }];
        let mut seen = Vec::new();
        for _ in 0..(LIMIT / DT) as usize {
            let intent = lift.step(&p, &winches, heli, 0.0, origin(&p), DT);
            let (ahead, across) =
                crate::game::heli_sticks(intent.movement, 0.0, p.vehicle_transform(heli).unwrap());
            p.drive(
                heli,
                m2_engine::VehicleControls {
                    throttle: ahead,
                    steer: 0.0,
                    brake: false,
                    foot_brake: 0.0,
                    parked: false,
                },
            );
            p.strafe(heli, across);
            p.fly(
                heli,
                f32::from(u8::from(intent.hold_jump)) - f32::from(u8::from(intent.reload_held)),
            );
            if intent.trigger.next_explosive {
                winches.press(&mut p, heli);
            }
            winches.step(&mut p, DT, &cargo);
            p.step_frame(DT);
            let on = winches.props_held().contains(&(0xf9910, heli));
            seen.push((origin(&p).y - start.y, on));
        }
        (seen, winches.state(heli))
    }

    #[test]
    fn she_winches_the_load_up_and_stacks_it_within_the_time_limit() {
        let (seen, state) = flown(Some(6.0));
        // Hooked and raised past the height asked.
        assert!(seen.iter().any(|&(h, on)| on && h > HEIGHT));
        // Off the winch, the cable in, and still for the last 30 s.
        let (last, on) = *seen.last().unwrap();
        assert!(!on && last > HEIGHT, "held {on}, {last:.2} m up");
        assert_eq!(state, Some(WinchState::Retracted));
        let tail = &seen[seen.len() - (30.0 / DT) as usize..];
        assert!(
            tail.iter().all(|&(h, on)| !on && (h - last).abs() < 0.01),
            "it moves at the end"
        );
    }

    #[test]
    fn with_nothing_high_to_set_it_on_she_holds_it_up() {
        let (seen, _) = flown(None);
        let (last, on) = *seen.last().unwrap();
        assert!(on && last > HEIGHT, "held {on}, {last:.2} m up");
    }
}
