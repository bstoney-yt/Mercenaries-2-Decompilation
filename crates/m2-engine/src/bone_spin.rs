//! Parts a script switches on an object (`Vehicle.SetParts`): lamps, whose
//! nodes are shown and hidden, and bones that turn on their own
//! (`BoneCtrlLocalRotation`). An alarm tower's script asks for both as its
//! alarm is raised (#1756). Inferred: that its template has both, and so that
//! its light turns this way; no tower's records have been seen, and the alarm
//! log line tells.
//!
//! From the 360 code:
//! - `Vehicle.SetParts` (0x82348AF8) goes to 0x82276828, which walks the
//!   object's `VehiclePart` records ([`crate::vehicle_parts`]) of the kind
//!   asked for.
//! - **Lamps** (kinds 1 to 3, 0x82276610): the record's node is shown or
//!   hidden by 0x821C4380. That drops every setting on the nodes under it
//!   and then sets it, and a node with no setting of its own takes its
//!   parent's (0x821C41C8): so the node goes with all that hangs on it.
//! - **`CtrlRotation`** (kind 4): the record's name word is not a node but
//!   a controller's `Name`. Each of the object's local rotation tracks so
//!   named has its on bit (+0x44, 0x40) set or cleared.
//! - The track is made by 0x82418E40 from the record, whose fields and
//!   defaults are in 0x823E9778: `Name`, `ControlledBone`, `LocalAxis`,
//!   `RotationSpeed` (3.1415927), `RotationAcceleration` (0),
//!   `RotationDeceleration` (0) and `Priority`. It starts off, at angle 0,
//!   and at speed 0 if both rates are set, else at its full speed.
//! - The apply (0x82412E60) turns the bone from its own pose by the
//!   track's angle about the axis.
//! - A gun with such a barrel (0x8227F958) fires only while the track is
//!   on and its present speed (+0x30) has reached `RotationSpeed` (+0x2C).
//!
//! Inferred: the track's step, which was not found in the listings. It is
//! taken as: on, the speed climbs to `RotationSpeed` at the acceleration;
//! off, it falls to 0 at the deceleration; the angle gains speed x time.
//! So the speed is read as radians a second. A track without both rates
//! turns at full speed while on and stands while off, keeping its angle.

use std::collections::HashMap;

use m2_assets::{Layer, name_hash};
use m2_math::glam::{Quat, Vec3};

use crate::anim::{Pose, Skeleton};
use crate::tuning::Table;
use crate::vehicle_parts::Part;

/// The part kind that turns a bone (`CtrlRotation`, 0x82348AF8).
pub const CTRL_ROTATION: u32 = 4;

/// One `BoneCtrlLocalRotation` record.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpinRecord {
    /// Its `Name`, which a `VehiclePart` calls it by.
    pub name: u32,
    /// The bone it turns, by name hash.
    pub bone: u32,
    /// The axis, in the bone's own frame.
    pub axis: Vec3,
    /// Radians a second.
    pub speed: f32,
    /// Radians a second, a second.
    pub up: f32,
    pub down: f32,
}

/// The `BoneCtrlLocalRotation` records of each template with an `Alarm`
/// (the alarm towers), by template id.
pub fn alarm_spins(db: &Layer<'_>) -> HashMap<u32, Vec<SpinRecord>> {
    let t = Table::new(db, "BoneCtrlLocalRotation");
    let read = |r: &[u8]| {
        let float = |n: &str, or: f32| t.float(r, name_hash(n)).unwrap_or(or);
        Some(SpinRecord {
            name: t.word(r, name_hash("Name")).unwrap_or(0),
            bone: t.word(r, name_hash("ControlledBone"))?,
            axis: Vec3::from(t.vector(r, name_hash("LocalAxis"))?),
            speed: float("RotationSpeed", std::f32::consts::PI),
            up: float("RotationAcceleration", 0.0),
            down: float("RotationDeceleration", 0.0),
        })
    };
    Table::new(db, "Alarm")
        .templates()
        .map(|id| {
            (
                id,
                t.of_template(id).iter().filter_map(|r| read(r)).collect(),
            )
        })
        .collect()
}

/// A local rotation track.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spin {
    pub record: SpinRecord,
    pub on: bool,
    /// Its present speed, radians a second.
    pub speed: f32,
    /// Radians, within a turn.
    pub angle: f32,
}

impl Spin {
    pub fn new(record: SpinRecord) -> Self {
        let speed = if Self::ramps(&record) {
            0.0
        } else {
            record.speed
        };
        Self {
            record,
            on: false,
            speed,
            angle: 0.0,
        }
    }

    /// Whether it runs up and down: both its rates are set.
    fn ramps(r: &SpinRecord) -> bool {
        r.up != 0.0 && r.down != 0.0
    }

    /// `dt` seconds on (inferred, see the module's head).
    pub fn step(&mut self, dt: f32) {
        if Self::ramps(&self.record) {
            let (to, rate) = if self.on {
                (self.record.speed, self.record.up)
            } else {
                (0.0, self.record.down)
            };
            let most = rate.abs() * dt;
            self.speed += (to - self.speed).clamp(-most, most);
        } else if !self.on {
            return;
        }
        self.angle = (self.angle + self.speed * dt) % std::f32::consts::TAU;
    }

    /// The bone's turn on top of its own pose.
    pub fn turn(&self) -> Quat {
        self.record
            .axis
            .try_normalize()
            .map_or(Quat::IDENTITY, |a| Quat::from_axis_angle(a, self.angle))
    }
}

/// The switched parts of one object.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Switched {
    /// Lamp nodes switched, by name hash, the last switched last.
    pub lamps: Vec<(u32, bool)>,
    pub spins: Vec<Spin>,
}

impl Switched {
    pub fn new(spins: &[SpinRecord]) -> Self {
        Self {
            lamps: Vec::new(),
            spins: spins.iter().copied().map(Spin::new).collect(),
        }
    }

    /// The parts of `kind` among the object's `parts` go on or off. Kinds
    /// above [`CTRL_ROTATION`] (gear, exhausts) are not kept here.
    pub fn set(&mut self, parts: &[Part], kind: u32, on: bool) {
        for p in parts.iter().filter(|p| p.kind == kind) {
            match kind {
                1..=3 => {
                    self.lamps.retain(|l| l.0 != p.node);
                    self.lamps.push((p.node, on));
                }
                CTRL_ROTATION => {
                    for s in self.spins.iter_mut().filter(|s| s.record.name == p.node) {
                        s.on = on;
                    }
                }
                _ => {}
            }
        }
    }

    pub fn step(&mut self, dt: f32) {
        for s in &mut self.spins {
            s.step(dt);
        }
    }

    /// `hidden` (per node) with the lamps switched so far as they are:
    /// each node and all under it shown or hidden, the last switched last.
    pub fn hide(&self, skeleton: &Skeleton, hidden: &mut Vec<bool>) {
        hidden.resize(hidden.len().max(skeleton.len()), false);
        for &(name, on) in &self.lamps {
            let Some(top) = skeleton.name_hashes.iter().position(|&n| n == name) else {
                continue;
            };
            for (k, h) in hidden.iter_mut().enumerate().take(skeleton.len()) {
                let mut at = Some(k);
                for _ in 0..skeleton.len() {
                    if at.is_none() || at == Some(top) {
                        break;
                    }
                    at = at.and_then(|c| skeleton.parents[c]);
                }
                if at == Some(top) {
                    *h = !on;
                }
            }
        }
    }

    /// The model's pose with its bones turned; `None` while none is.
    pub fn pose(&self, skeleton: &Skeleton) -> Option<Pose> {
        let mut pose = None;
        for s in self.spins.iter().filter(|s| s.angle != 0.0) {
            let node = skeleton
                .name_hashes
                .iter()
                .position(|&n| n == s.record.bone);
            if let Some(node) = node {
                let pose = pose.get_or_insert_with(|| skeleton.rest_pose());
                let l = &mut pose.0[node];
                l.rotation = (l.rotation * s.turn()).normalize();
            }
        }
        pose
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::Local;
    use m2_math::glam::Mat4;

    const RECORD: SpinRecord = SpinRecord {
        name: 0x51,
        bone: 0xb,
        axis: Vec3::new(0.0, 2.0, 0.0),
        speed: 3.0,
        up: 0.0,
        down: 0.0,
    };

    /// A made-up tower: a root, a turning bone with a lamp on it, a mast.
    fn skeleton() -> Skeleton {
        let rest = Local {
            translation: Vec3::X,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        };
        Skeleton {
            name_hashes: vec![0xa, 0xb, 0xc, 0xd],
            parents: vec![None, Some(0), Some(1), Some(0)],
            rest: vec![rest; 4],
            inverse_bind: vec![Mat4::IDENTITY; 4],
        }
    }

    fn part(kind: u32, node: u32) -> Part {
        Part {
            kind,
            node,
            effect: 0,
        }
    }

    #[test]
    fn a_raised_towers_lamp_shows_and_turns_and_a_lowered_ones_does_not() {
        let parts = [part(3, 0xb), part(CTRL_ROTATION, 0x51)];
        let other = SpinRecord {
            name: 0x52,
            bone: 0xd,
            ..RECORD
        };
        let mut s = Switched::new(&[RECORD, other]);
        let hidden = |s: &Switched| {
            let mut h = Vec::new();
            s.hide(&skeleton(), &mut h);
            h
        };
        // As it wakes the script puts the lamp out.
        s.set(&parts, 3, false);
        s.step(1.0);
        assert_eq!(hidden(&s), [false, true, true, false]);
        assert_eq!(s.pose(&skeleton()), None);
        // Raised.
        s.set(&parts, 3, true);
        s.set(&parts, CTRL_ROTATION, true);
        assert_eq!(hidden(&s), [false; 4]);
        s.step(0.25);
        let pose = s.pose(&skeleton()).unwrap();
        let want = Quat::from_rotation_y(0.75);
        assert!(pose.0[1].rotation.angle_between(want) < 1e-5);
        // A controller no part names stands still.
        assert_eq!(pose.0[3], skeleton().rest[3]);
        // What hangs on the bone is carried round with it.
        let at = skeleton().model_matrices(&pose)[2].w_axis.truncate();
        assert!(at.distance(Vec3::X * 2.0 + want * Vec3::X) < 1e-5, "{at}");
        // Lowered: out, and it turns no further.
        s.set(&parts, 3, false);
        s.set(&parts, CTRL_ROTATION, false);
        let angle = s.spins[0].angle;
        s.step(0.25);
        assert_eq!(hidden(&s), [false, true, true, false]);
        assert_eq!(s.spins[0].angle, angle);
    }

    #[test]
    fn a_track_with_both_rates_runs_up_and_down() {
        let mut s = Spin::new(SpinRecord {
            up: 6.0,
            down: 3.0,
            ..RECORD
        });
        assert_eq!(s.speed, 0.0);
        s.on = true;
        s.step(0.25);
        assert_eq!(s.speed, 1.5);
        s.step(1.0);
        assert_eq!(s.speed, 3.0);
        s.on = false;
        s.step(0.5);
        assert_eq!(s.speed, 1.5);
        s.step(1.0);
        assert_eq!(s.speed, 0.0);
        // With one rate alone it is at full speed at once.
        assert_eq!(Spin::new(SpinRecord { up: 6.0, ..RECORD }).speed, 3.0);
    }

    #[test]
    fn a_lamp_switched_over_a_node_above_another_takes_that_one_too() {
        let mut s = Switched::default();
        let parts = [part(1, 0xc), part(3, 0xb)];
        s.set(&parts, 1, true);
        s.set(&parts, 3, false);
        let mut h = vec![false; 4];
        s.hide(&skeleton(), &mut h);
        assert_eq!(h, [false, true, true, false]);
        // And one under it switched later is shown by itself.
        s.set(&parts, 1, true);
        s.hide(&skeleton(), &mut h);
        assert_eq!(h, [false, true, false, false]);
    }
}
