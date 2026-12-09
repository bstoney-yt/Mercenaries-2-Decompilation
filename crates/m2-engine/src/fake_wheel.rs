//! Fake wheels (`BoneCtrlFakeWheel`): drawn wheels that are not the
//! vehicle's physics wheels (a trailer's, whose springs are at its legs and
//! one axle, [`VehicleSpec::spring_wheels`]) each feel for the ground with
//! a ray of their own and hang their suspension bone down to it.
//!
//! From the 360 code:
//! - The record (0x18 bytes, `Comp_Load_BoneCtrlFakeWheel` 0x823A06E0,
//!   fields in `Comp_ReadSlow_BoneCtrlFakeWheel` 0x823E9390):
//!   `SuspensionStartBone`, `ControlledSuspensionBone`,
//!   `ControlledWheelBone`, `WheelRadius`, `SuspensionLength`,
//!   `MaxExpansionSpeed`.
//! - `FakeWheel_Init` 0x82184D60 takes the start bone's rest place and
//!   raises it along that bone's own y axis by half the suspension length:
//!   the top of the travel.
//! - `PhysActor_TeleportVmx` 0x82184EE8 casts from the top down that axis
//!   for length + radius. The extension is the hit's distance less the
//!   radius (the whole length with no hit, and 0 with no length), clamped
//!   to 0..length. With `MaxExpansionSpeed` 0, or while the wheel is
//!   pushed up, it eases: 0.7 x old + 0.3 x new. With it set, a wheel
//!   dropping away goes at a rate of frame time x 3.4e38 (0x820F8BFC),
//!   which is at once: the field only switches the easing off.
//! - It turns the wheel by its point's speed along the wheel / radius x
//!   frame time, kept within one turn either way (6.2831855).
//! - `FakeWheelTrack_Update` 0x82417400 stores per wheel the point top -
//!   axis x extension and the turn, and `FakeWheelTrack_Apply` 0x82417590
//!   moves the suspension bone to that point (its children with it) and
//!   turns the wheel bone about its x axis (the vector at 0x820F9340).
//! - The track probes every wheel each frame near the camera, one wheel a
//!   frame (round robin) at the next detail level, and none beyond
//!   (0x82181228, `Model_LodForDistance`).
//!
//! Inferred: the speed along the wheel is the vehicle's forward rolling
//! speed (the 360 takes its body's velocity at the point, in vector code
//! not decoded). Invented: every wheel is probed every frame (no detail
//! thinning).
//!
//! [`VehicleSpec::spring_wheels`]: crate::vehicle::VehicleSpec::spring_wheels

use std::collections::HashMap;
use std::f32::consts::TAU;

use m2_assets::{Layer, name_hash};
use m2_math::glam::{Mat4, Vec3};

use crate::tuning::Table;
use crate::vehicle::VehicleSpec;

/// One `BoneCtrlFakeWheel` record.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FakeWheelRecord {
    /// The bone the suspension hangs from (its name hash).
    pub start: u32,
    /// The bone moved up and down.
    pub suspension: u32,
    /// The bone turned as the wheel rolls.
    pub wheel: u32,
    pub radius: f32,
    pub length: f32,
    pub max_expansion_speed: f32,
}

/// Every template's `BoneCtrlFakeWheel` records, by template id, in
/// record order.
pub fn read(db: &Layer<'_>) -> HashMap<u32, Vec<FakeWheelRecord>> {
    let t = Table::new(db, "BoneCtrlFakeWheel");
    t.templates()
        .map(|id| {
            let wheels = t
                .of_template(id)
                .iter()
                .filter_map(|r| {
                    let word = |n: &str| t.word(r, name_hash(n));
                    let float = |n: &str| t.float(r, name_hash(n)).unwrap_or(0.0);
                    Some(FakeWheelRecord {
                        start: word("SuspensionStartBone")?,
                        suspension: word("ControlledSuspensionBone")?,
                        wheel: word("ControlledWheelBone")?,
                        radius: float("WheelRadius"),
                        length: float("SuspensionLength"),
                        max_expansion_speed: float("MaxExpansionSpeed"),
                    })
                })
                .collect();
            (id, wheels)
        })
        .collect()
}

/// The easing of the extension (0x82DE8C3C, 0x820BAF0C).
pub const KEEP: f32 = 0.7;
pub const TAKE: f32 = 0.3;

/// One fake wheel on a vehicle, model space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FakeWheel {
    /// The top of its travel: the start bone raised half the length.
    pub top: Vec3,
    /// Down its start bone's y axis (unit).
    pub down: Vec3,
    pub suspension: Option<usize>,
    pub wheel: Option<usize>,
    pub radius: f32,
    pub length: f32,
    /// Drops away at once (`MaxExpansionSpeed` not 0).
    pub drops: bool,
    /// How far below the top it hangs.
    pub extension: f32,
    /// Its turn, radians, within one turn either way.
    pub spin: f32,
}

impl FakeWheel {
    /// On `spec`'s model; `None` without its start bone.
    pub fn bind(r: &FakeWheelRecord, spec: &VehicleSpec) -> Option<Self> {
        let index = |h: u32| spec.node_names.iter().position(|&n| n == h);
        let start = spec.rest.get(index(r.start)?)?;
        let up = start.y_axis.truncate().normalize_or(Vec3::Y);
        Some(Self {
            top: start.w_axis.truncate() + up * 0.5 * r.length,
            down: -up,
            suspension: index(r.suspension),
            wheel: index(r.wheel),
            radius: r.radius,
            length: r.length,
            drops: r.max_expansion_speed != 0.0,
            extension: 0.0,
            spin: 0.0,
        })
    }

    /// Its ray, model space: from, direction and length.
    pub fn ray(&self) -> (Vec3, Vec3, f32) {
        (self.top, self.down, self.length + self.radius)
    }

    /// Takes its ray's hit (distance along it, `None` for none) and the
    /// vehicle's forward rolling speed over `dt`.
    pub fn settle(&mut self, hit: Option<f32>, speed: f32, dt: f32) {
        let reach = if self.length == 0.0 {
            0.0
        } else {
            hit.map_or(self.length, |d| d - self.radius)
        };
        let reach = reach.min(self.length).max(0.0);
        self.extension = if self.drops && reach > self.extension {
            reach
        } else {
            KEEP * self.extension + TAKE * reach
        };
        if self.radius > 0.0 {
            self.spin += speed / self.radius * dt;
            if self.spin > TAU {
                self.spin -= TAU;
            }
            if self.spin < -TAU {
                self.spin += TAU;
            }
        }
    }

    /// Where its suspension bone goes, model space.
    pub fn point(&self) -> Vec3 {
        self.top + self.down * self.extension
    }
}

/// Binds every record that `spec`'s model has the start bone of.
pub fn bind_all(records: &[FakeWheelRecord], spec: &VehicleSpec) -> Vec<FakeWheel> {
    records
        .iter()
        .filter_map(|r| FakeWheel::bind(r, spec))
        .collect()
}

/// Poses `wheels` on `nodes` (model space, from
/// [`VehicleSpec::posed_nodes_aimed`]): each suspension bone moved to its
/// point and each wheel bone turned about its own x axis, the bones under
/// them going with them. A wheel bone that is one of the model's own
/// wheels already rolls ([`VehicleSpec::node_wheel`]) and is not turned
/// again.
pub fn pose(spec: &VehicleSpec, wheels: &[FakeWheel], nodes: &mut [Mat4]) {
    let count = nodes.len();
    let under = |k: usize, top: usize| {
        let mut at = Some(k as u16);
        for _ in 0..=count {
            match at {
                Some(c) if usize::from(c) == top => return true,
                Some(c) => at = spec.node_parents.get(usize::from(c)).copied().flatten(),
                None => break,
            }
        }
        false
    };
    let carry = |nodes: &mut [Mat4], top: usize, by: Mat4| {
        for (k, n) in nodes.iter_mut().enumerate() {
            if under(k, top) {
                *n = by * *n;
            }
        }
    };
    for w in wheels {
        if let Some(s) = w.suspension
            && let Some(at) = nodes.get(s)
        {
            let by = Mat4::from_translation(w.point() - at.w_axis.truncate());
            carry(nodes, s, by);
        }
        if let Some(k) = w.wheel
            && spec.node_wheel.get(k).copied().flatten().is_none()
            && let Some(&at) = nodes.get(k)
        {
            let by = at * Mat4::from_rotation_x(w.spin) * at.inverse();
            carry(nodes, k, by);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wheel(drops: bool) -> FakeWheel {
        FakeWheel {
            top: Vec3::new(0.0, 0.6, 0.0),
            down: Vec3::NEG_Y,
            suspension: None,
            wheel: None,
            radius: 0.5,
            length: 0.4,
            drops,
            extension: 0.2,
            spin: 0.0,
        }
    }

    #[test]
    fn a_fake_wheel_hangs_to_the_ground_within_its_travel() {
        // Ground as authored: the ray meets it half the length plus the
        // radius down, and the wheel sits at its bone (0.4 up).
        let mut w = wheel(true);
        for _ in 0..60 {
            w.settle(Some(0.2 + 0.5), 0.0, 1.0 / 30.0);
        }
        assert!((w.point().y - 0.4).abs() < 1e-4, "{}", w.point());
        // A 0.15 m bump pushes it up, easing 0.3 a frame.
        w.settle(Some(0.05 + 0.5), 0.0, 1.0 / 30.0);
        assert!((w.extension - (0.7 * 0.2 + 0.3 * 0.05)).abs() < 1e-5);
        for _ in 0..60 {
            w.settle(Some(0.05 + 0.5), 0.0, 1.0 / 30.0);
        }
        assert!((w.point().y - 0.55).abs() < 1e-4, "{}", w.point());
        // Higher than its travel: it stops at the top.
        w.settle(Some(0.1), 0.0, 1.0 / 30.0);
        for _ in 0..60 {
            w.settle(Some(0.1), 0.0, 1.0 / 30.0);
        }
        assert!(w.extension.abs() < 1e-4);
        // Nothing under it: it drops the whole length at once.
        w.settle(None, 0.0, 1.0 / 30.0);
        assert_eq!(w.extension, 0.4);
    }

    #[test]
    fn without_max_expansion_speed_it_eases_down_too() {
        let mut w = wheel(false);
        w.settle(None, 0.0, 1.0 / 30.0);
        assert!((w.extension - (0.7 * 0.2 + 0.3 * 0.4)).abs() < 1e-5);
        // No length: it stays at the top.
        let mut w = FakeWheel {
            length: 0.0,
            ..wheel(false)
        };
        for _ in 0..60 {
            w.settle(None, 0.0, 1.0 / 30.0);
        }
        assert!(w.extension.abs() < 1e-4);
    }

    #[test]
    fn it_turns_by_speed_over_radius_within_a_turn() {
        let mut w = wheel(true);
        w.settle(Some(0.7), 1.0, 0.5);
        assert!((w.spin - 1.0).abs() < 1e-5);
        for _ in 0..20 {
            w.settle(Some(0.7), 10.0, 0.1);
        }
        assert!(w.spin.abs() <= TAU);
        for _ in 0..40 {
            w.settle(Some(0.7), -10.0, 0.1);
        }
        assert!(w.spin.abs() <= TAU);
    }
}
