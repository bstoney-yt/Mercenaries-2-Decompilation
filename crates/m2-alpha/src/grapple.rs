//! The grappling hook: she hooks a helicopter and is reeled in to hijack it.
//!
//! The game's own hints say how it is used: "Helicopters can be hijacked
//! with a grappling hook", "To hijack a helicopter get as close to it as
//! you can", "Then aim at the helicopter and press [action] when
//! prompted"; once on the line the prompt is "Stop grappling". The hero's
//! data says how far and how fast ([`m2_engine::grapple::Grapple`]: the
//! hook reaches 65 m, flies at 55 m/s for at most 10 s, reels her in at
//! 10 m/s and lets go 3 m short). The scripts turn it on once the PMC has
//! a mechanic (`Player.SetGrappleEnabled`) and ask whether she is on the
//! line (`Human.IsGrappling`).
//!
//! Here the hook flies from her chest to the helicopter's entrance (its
//! hijack hardpoint's side, the vehicle's door); hooked, she is pulled
//! straight along the line, unaffected by gravity, and 3 m short she is
//! put at the entrance and the helicopter's hijack starts as the use key
//! would start it ([`crate::hijack`]). The helicopters' hijack scripts take
//! only one in the air (`MrxActionHijack.CheckGoodStart`: the helicopter
//! rule set asks `Vehicle.IsFlying`), so on a parked one the hijack is
//! refused, as the game's would be; the alpha's helicopters do not fly
//! with a crew yet. Invented: the aim test (the
//! helicopter within [`AIM_DEGREES`] of where the camera looks), the
//! straight pull.
//!
//! From the 360 code (`Grapple_ReadMessages` 0x82171CE0, fire): the hook
//! is fired only at a target with hardpoint `hp_grapple` (0x892CF579), and
//! only when a ray from 1.8 m over her feet to that hardpoint hits the
//! target first and a second ray from that hit on toward the hardpoint
//! hits it again ([`hooks_at`]); the line attaches at the first hit. Here
//! the hook flies to that hit, held in the helicopter's frame; a
//! helicopter whose model has no `hp_grapple` node is aimed at by its
//! door (inferred fallback: which models carry the node is unchecked).

use m2_engine::grapple::Grapple;
use m2_math::glam::Vec3;

use crate::game::Game;

/// How far off where she looks a helicopter may be and still be hooked,
/// degrees (invented).
pub const AIM_DEGREES: f32 = 12.0;

/// Where she is held on the line, this high above her feet, metres
/// (invented: her chest).
const CHEST: f32 = 1.3;

/// The grapple's sight line starts this high above her feet, metres
/// (0x82171CE0).
pub const SIGHT_FROM: f32 = 1.8;

/// The hardpoint a target is hooked by: `hp_grapple` (0x892CF579).
pub const GRAPPLE_HARDPOINT: u32 = 0x892C_F579;

/// Where a hook fired from `from` at a target's grapple hardpoint `point`
/// catches (0x82171CE0), if it does: `cast(origin, to)` casts a ray from
/// `origin` toward `to` (no farther) and gives the distance to the first
/// body hit and whether it is the target's. The first hit must be the
/// target's, and a ray from there on toward `point` must hit it again.
pub fn hooks_at(
    from: Vec3,
    point: Vec3,
    cast: impl Fn(Vec3, Vec3) -> Option<(f32, bool)>,
) -> Option<Vec3> {
    let (d, target) = cast(from, point)?;
    if !target {
        return None;
    }
    let hit = from + (point - from).normalize_or_zero() * d;
    match cast(hit, point) {
        Some((_, true)) => Some(hit),
        _ => None,
    }
}

/// Where the line is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Line {
    /// Not fired.
    #[default]
    Idle,
    /// The hook flies toward vehicle `vehicle`: how far it has come and
    /// how long it has flown.
    Flying {
        vehicle: usize,
        hook: Vec3,
        flown: f32,
        time: f32,
    },
    /// Hooked to vehicle `vehicle` (at `hook`, in its frame): she is
    /// pulled in.
    Reeling {
        vehicle: usize,
        time: f32,
        /// Where the pull has her (kept, so that her own fall between
        /// ticks does not drag the line down).
        at: Vec3,
    },
}

/// What a tick of the line came to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome {
    /// The hook caught after this many seconds, this far away.
    Hooked { seconds: f32, metres: f32 },
    /// The hook flew its life without catching.
    Missed,
    /// She was pulled to the entrance in this many seconds.
    Arrived { seconds: f32 },
}

/// The player's grappling hook.
#[derive(Clone, Debug, Default)]
pub struct Grappler {
    /// Its reach and pull (the hero's data).
    pub params: Grapple,
    /// The scripts (or `--grapple`) let her grapple.
    pub enabled: bool,
    pub line: Line,
    /// The helicopter in her sights that the use key would hook, if any,
    /// and where on it the hook catches (in its frame).
    pub target: Option<(usize, Vec3)>,
    /// Her pose's two numbers on the line, as they follow its way
    /// ([`m2_engine::grapple_aim::Smooth`]).
    pub smooth: m2_engine::grapple_aim::Smooth,
    /// How far the pose's difference clip has played, seconds.
    pub wobble: f32,
}

/// Whether `to` is within `degrees` across of the way `look` points, from
/// `from`, seen from above (a helicopter overhead is in sight whatever
/// its height).
pub fn in_sight(from: Vec3, look: Vec3, to: Vec3, degrees: f32) -> bool {
    let d = (to - from).with_y(0.0).normalize_or_zero();
    let l = look.with_y(0.0).normalize_or_zero();
    d != Vec3::ZERO && l != Vec3::ZERO && d.dot(l) >= degrees.to_radians().cos()
}

/// One step of a pull from `her` toward `to` at `speed` m/s for `dt`
/// seconds: where she is, and whether she is within `min` metres of it.
pub fn reel(her: Vec3, to: Vec3, speed: f32, min: f32, dt: f32) -> (Vec3, bool) {
    let gap = to - her;
    let left = gap.length();
    if left <= min {
        return (her, true);
    }
    let step = (speed * dt).min(left - min);
    let at = her + gap / left * step;
    (at, left - step <= min + 1e-4)
}

impl Grappler {
    /// She is on the line (the hook out or pulling her).
    pub fn grappling(&self) -> bool {
        self.line != Line::Idle
    }

    /// Lets go of the line ("Stop grappling").
    pub fn release(&mut self) {
        self.line = Line::Idle;
    }

    /// Lets go of the vehicle that was in slot `i`: another has it now.
    pub fn forget_vehicle(&mut self, i: usize) {
        if let Line::Flying { vehicle, .. } | Line::Reeling { vehicle, .. } = self.line
            && vehicle == i
        {
            self.release();
        }
    }

    /// Picks the helicopter she aims at, on foot, between the line's least
    /// and farthest reach; `look` is where the camera looks.
    pub fn aim(&mut self, game: &Game, look: Vec3) {
        self.target = None;
        if !self.enabled || self.grappling() || !game.on_foot {
            return;
        }
        let Some(her) = game.scene.player.as_ref().filter(|p| p.driving.is_none()) else {
            return;
        };
        let from = her.character.position + Vec3::Y * SIGHT_FROM;
        let Some(physics) = game.scene.world.as_ref().map(|w| &w.physics) else {
            return;
        };
        self.target = (0..game.scene.vehicles.len())
            .filter_map(|i| Some((i, grapple_point(game, i)?)))
            .filter(|&(_, at)| {
                let d = at.distance(from);
                d > self.params.min && d <= self.params.max && in_sight(from, look, at, AIM_DEGREES)
            })
            .filter_map(|(i, at)| {
                let id = game.scene.vehicles[i].id?;
                let cast = |o: Vec3, to: Vec3| {
                    let d = to - o;
                    physics
                        .cast_ray_vehicle(o, d, d.length() + 0.5, None)
                        .map(|(t, hit)| (t, hit == Some(id)))
                };
                let hit = hooks_at(from, at, cast)?;
                let frame = physics.vehicle_transform(id)?;
                Some((i, hit, frame.inverse().transform_point3(hit)))
            })
            .min_by(|a, b| a.1.distance(from).total_cmp(&b.1.distance(from)))
            .map(|(i, _, local)| (i, local));
    }

    /// Fires the hook at the helicopter in her sights; true if it flies.
    pub fn fire(&mut self) -> bool {
        match self.target.take() {
            Some((vehicle, hook)) if !self.grappling() => {
                self.line = Line::Flying {
                    vehicle,
                    hook,
                    flown: 0.0,
                    time: 0.0,
                };
                true
            }
            _ => false,
        }
    }

    /// Moves the hook on, or pulls her in, by `dt` seconds.
    pub fn tick(&mut self, game: &mut Game, dt: f32) -> Option<Outcome> {
        let outcome = self.tick_line(game, dt);
        self.pose(game, dt);
        outcome
    }

    /// Her pose on the line (`AnimNodeA_Update` 0x82800308): while she is
    /// pulled in, the line's way from her chest, turned as she faces, to
    /// the hook picks and mixes the grapple clips; off it, none.
    ///
    /// From the 360 code: the angles, their targets, the following at 12
    /// a second, the weights and the difference clip's 0.75; she is in
    /// the air on the line, physics state 2 or 3 (`Function_8217C4A8`
    /// sets them for a proxy off the ground), so set B plays.
    /// Inferred: the line's two ends. The 360 measures between two of her
    /// own physics bodies (the grapple record's links at +0x8C and
    /// +0x84/+0x88, whose bones `Grapple_Start` picks in vector code that
    /// does not decompile); the rope pulls the second toward the hook,
    /// so here the way runs from her chest to the hook.
    fn pose(&mut self, game: &mut Game, dt: f32) {
        use m2_engine::grapple_aim::Smooth;
        let hook = match self.line {
            Line::Reeling { vehicle, .. } => entrance(game, vehicle),
            _ => None,
        };
        let Some(p) = game.scene.player.as_mut() else {
            return;
        };
        let clips = p.moves.grapple[1];
        let Some((_, rig)) = p.model.as_mut() else {
            return;
        };
        let (Some(hook), Some([a, b, c, d])) = (hook, clips) else {
            rig.grapple_blend = None;
            self.smooth = Smooth::default();
            self.wobble = 0.0;
            return;
        };
        let from = (
            p.character.position + Vec3::Y * CHEST,
            m2_math::glam::Quat::from_rotation_y(p.facing),
        );
        self.wobble += dt;
        rig.grapple_blend = Some(line_blend(
            [a, b, c, d],
            &mut self.smooth,
            self.wobble,
            (from, hook),
            dt,
        ));
    }

    fn tick_line(&mut self, game: &mut Game, dt: f32) -> Option<Outcome> {
        match self.line {
            Line::Idle => None,
            Line::Flying {
                vehicle,
                hook,
                flown,
                time,
            } => {
                let (Some(at), Some(her)) = (hook_place(game, vehicle, hook), her_chest(game))
                else {
                    self.line = Line::Idle;
                    return Some(Outcome::Missed);
                };
                let flown = flown + self.params.hook_speed * dt;
                let time = time + dt;
                let gap = at.distance(her);
                if flown >= gap {
                    let at = her - Vec3::Y * CHEST;
                    self.line = Line::Reeling {
                        vehicle,
                        time: 0.0,
                        at,
                    };
                    return Some(Outcome::Hooked {
                        seconds: time,
                        metres: gap,
                    });
                }
                if time >= self.params.hook_life {
                    self.line = Line::Idle;
                    return Some(Outcome::Missed);
                }
                self.line = Line::Flying {
                    vehicle,
                    hook,
                    flown,
                    time,
                };
                None
            }
            Line::Reeling {
                vehicle,
                time,
                at: from,
            } => {
                let Some(at) = entrance(game, vehicle) else {
                    self.line = Line::Idle;
                    return Some(Outcome::Missed);
                };
                let p = game.scene.player.as_mut()?;
                let feet = at - Vec3::Y * CHEST;
                let (to, there) = reel(from, feet, self.params.reel, self.params.min, dt);
                let time = time + dt;
                if there {
                    // Let go at the entrance: on the hull's side, where
                    // the hijack is started from.
                    p.character.position = feet;
                    p.character.velocity = Vec3::ZERO;
                    p.landed = false;
                    self.line = Line::Idle;
                    return Some(Outcome::Arrived { seconds: time });
                }
                p.character.position = to;
                p.character.velocity = Vec3::ZERO;
                self.line = Line::Reeling {
                    vehicle,
                    time,
                    at: to,
                };
                None
            }
        }
    }
}

/// The grapple pose for one step on the line: set B's `clips` (three
/// held, one difference) mixed by the way from `line.0` (her chest and
/// turn) to `line.1` (the hook), the numbers following by `smooth`, the
/// difference clip `wobble` seconds in.
pub fn line_blend(
    clips: [usize; 4],
    smooth: &mut m2_engine::grapple_aim::Smooth,
    wobble: f32,
    line: ((Vec3, m2_math::glam::Quat), Vec3),
    dt: f32,
) -> crate::scene::SeatBlend {
    use m2_engine::grapple_aim::{DIFFERENCE_WEIGHT, clip_set, line_angles, targets, weights};
    let mode = clip_set(2).mode;
    let (held, mix) = smooth.step(targets(line_angles(line.0, line.1), mode), dt);
    crate::scene::SeatBlend {
        aims: [clips[0], clips[1], clips[2]],
        weights: weights(mix),
        at: held,
        step: None,
        layers: [Some((clips[3], wobble, DIFFERENCE_WEIGHT)), None],
    }
}

/// Her chest, where the line leaves her.
fn her_chest(game: &Game) -> Option<Vec3> {
    game.scene
        .player
        .as_ref()
        .map(|p| p.character.position + Vec3::Y * CHEST)
}

/// Where helicopter `i`'s grapple hardpoint (`hp_grapple`) is, world
/// space; its door ([`entrance`]) if its model has none.
fn grapple_point(game: &Game, i: usize) -> Option<Vec3> {
    let door = entrance(game, i)?;
    let v = &game.scene.vehicles[i];
    let Some(node) = v
        .spec
        .node_names
        .iter()
        .position(|&n| n == GRAPPLE_HARDPOINT)
    else {
        return Some(door);
    };
    let local = v
        .spec
        .node_place(node, v.turret, &v.aims)?
        .w_axis
        .truncate();
    let at = game
        .scene
        .world
        .as_ref()?
        .physics
        .vehicle_transform(v.id?)?;
    Some(at.transform_point3(local))
}

/// Where the hook caught on helicopter `i` (`hook`, in its frame) is now,
/// world space; `None` once it is wrecked or gone.
fn hook_place(game: &Game, i: usize, hook: Vec3) -> Option<Vec3> {
    entrance(game, i)?;
    let id = game.scene.vehicles[i].id?;
    let at = game.scene.world.as_ref()?.physics.vehicle_transform(id)?;
    Some(at.transform_point3(hook))
}

/// Where helicopter `i` is got into, world space: its door's side (the
/// vehicle's `door`), else its middle; `None` for anything else, or one
/// wrecked or not in the world.
pub fn entrance(game: &Game, i: usize) -> Option<Vec3> {
    let v = game.scene.vehicles.get(i)?;
    if v.wrecked || !v.spec.is_helicopter() {
        return None;
    }
    let at = game
        .scene
        .world
        .as_ref()?
        .physics
        .vehicle_transform(v.id?)?;
    Some(at.transform_point3(v.spec.door.unwrap_or(Vec3::ZERO)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The line lets go once another vehicle has its helicopter's slot, not
    /// for another slot.
    #[test]
    fn the_line_lets_go_of_a_slot_another_vehicle_has() {
        let mut g = Grappler {
            line: Line::Flying {
                vehicle: 1,
                hook: Vec3::ZERO,
                flown: 0.0,
                time: 0.0,
            },
            ..Default::default()
        };
        g.forget_vehicle(0);
        assert!(g.grappling());
        g.forget_vehicle(1);
        assert!(!g.grappling());
    }

    #[test]
    fn she_is_reeled_at_the_reel_speed_and_let_go_short_of_it() {
        let p = Grapple::default();
        let to = Vec3::new(0.0, 20.0, 40.0);
        let mut her = Vec3::ZERO;
        let mut t = 0.0;
        loop {
            let (at, there) = reel(her, to, p.reel, p.min, 0.05);
            her = at;
            t += 0.05;
            if there {
                break;
            }
            assert!(t < 10.0, "never got there");
        }
        // 44.7 m, let go 3 m short, at 10 m/s.
        let want = (to.length() - p.min) / p.reel;
        assert!((t - want).abs() < 0.06, "{t} s, want {want}");
        assert!((her.distance(to) - p.min).abs() < 1e-3);
    }

    // 0x82171CE0: the first hit must be the target's, and the ray from it
    // on to the hardpoint must hit the target again.
    #[test]
    fn the_hook_catches_only_with_a_clear_line_to_the_target() {
        let from = Vec3::ZERO;
        let point = Vec3::new(0.0, 0.0, 30.0);
        // The hull 28 m off, the hardpoint 2 m inside it.
        let clear = |o: Vec3, _: Vec3| Some((28.0 - o.z, true));
        assert_eq!(
            hooks_at(from, point, clear),
            Some(Vec3::new(0.0, 0.0, 28.0))
        );
        // A wall at 10 m.
        let wall = |o: Vec3, _: Vec3| Some((10.0 - o.z, false));
        assert_eq!(hooks_at(from, point, wall), None);
        // Nothing hit at all (the hardpoint out in the open).
        assert_eq!(hooks_at(from, point, |_, _| None), None);
        // The target first, then something else in the way inside it.
        let then_else = |o: Vec3, _: Vec3| Some((28.0 - o.z, o.z < 1.0));
        assert_eq!(hooks_at(from, point, then_else), None);
        assert_eq!(super::GRAPPLE_HARDPOINT, m2_assets::name_hash("hp_grapple"));
    }

    #[test]
    fn on_the_line_a_hook_overhead_holds_the_middle_clip() {
        use m2_math::glam::Quat;
        let mut smooth = m2_engine::grapple_aim::Smooth::default();
        let chest = Vec3::new(0.0, 1.3, 0.0);
        let b = line_blend(
            [1, 2, 3, 4],
            &mut smooth,
            0.5,
            ((chest, Quat::IDENTITY), chest + Vec3::Y * 20.0),
            1.0 / 30.0,
        );
        // Straight up: square to both axes, so set B (mode 3) holds the
        // clips three quarters in and plays the middle one alone.
        assert_eq!(b.weights, [0.0, 1.0, 0.0]);
        assert!((b.at - 0.75).abs() < 1e-5);
        assert_eq!(b.layers[0], Some((4, 0.5, 0.75)));
        // Off to her side the mix moves, after the first step by 12 a second.
        let b = line_blend(
            [1, 2, 3, 4],
            &mut smooth,
            0.5,
            ((chest, Quat::IDENTITY), chest + Vec3::X * 20.0),
            1.0 / 30.0,
        );
        assert!(b.weights[2] > 0.0 && b.weights[1] < 1.0);
    }

    #[test]
    fn a_helicopter_is_in_sight_within_the_aim_cone_only() {
        let from = Vec3::ZERO;
        let look = Vec3::Z;
        assert!(in_sight(from, look, Vec3::new(5.0, 0.0, 40.0), AIM_DEGREES));
        assert!(!in_sight(
            from,
            look,
            Vec3::new(15.0, 0.0, 40.0),
            AIM_DEGREES
        ));
        assert!(!in_sight(
            from,
            look,
            Vec3::new(0.0, 0.0, -40.0),
            AIM_DEGREES
        ));
    }
}
