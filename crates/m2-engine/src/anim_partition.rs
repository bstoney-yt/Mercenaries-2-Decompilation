//! Bone partitions, and the two tracks a layered action row plays.
//!
//! From the 360 code (`docs/fidelity/animation-events.md`):
//!
//! - `AnimPartition_Find` (0x82412CE0) maps a partition hash to a list of
//!   {bone name hash, weight}; a bone not listed weighs 0. `FullBody`
//!   (0x8D3433B6) has no list: the driver gives every bone 1.
//!   `UpperBody` (0x79691A2F) is the 48 bones of [`UPPER_BODY`] at 1, the
//!   same list as 0x2CA54698; `LowerBody` (0xDB9C23DC) is the 10 of
//!   [`LOWER_BODY`] at 1.
//! - A row whose `ActionMask` is not `FullBody` plays two tracks at weight
//!   1 (the driver, 0x82420A00): the action on its `ActionMask` bones and
//!   the locomotion on its `LocomotionMask` bones, with the skeleton's
//!   root (0xCBC1EB51) on the locomotion track at 0 when the row is
//!   driven and 1 otherwise.
//! - `AnimBlend_Evaluate` (0x827F9C28) sums the tracks bone by bone and
//!   divides by the bone's total weight; a bone whose total is 0.0001 or
//!   less takes the skeleton's reference pose ([`Layers::mix`]).
//!
//! Not here: partition 0x7467CD6E (22 bones, 7 rows; its bone list is
//! not read yet) and 0x897F6A17 (no row uses it).

use std::sync::Arc;

pub use crate::aim_sweep::{LOWER_BODY, UPPER_BODY};
use crate::anim::{Local, Pose, Skeleton};

pub const FULL_BODY: u32 = 0x8d34_33b6;
pub const UPPER_BODY_PARTITION: u32 = 0x7969_1a2f;
pub const LOWER_BODY_PARTITION: u32 = 0xdb9c_23dc;
/// The aim graph's upper body: the same bones as `UpperBody`.
pub const AIM_UPPER_PARTITION: u32 = 0x2ca5_4698;
/// The skeleton's root bone.
pub const ROOT: u32 = 0xcbc1_eb51;
/// Below this a weight counts as none (0x827F9C28).
pub const NONE: f32 = 1e-4;

/// Each of `skeleton`'s bones' weight in `partition`; `None` for a
/// partition not known here.
pub fn weights(skeleton: &Skeleton, partition: u32) -> Option<Vec<f32>> {
    let list: &[u32] = match partition {
        FULL_BODY => return Some(vec![1.0; skeleton.name_hashes.len()]),
        UPPER_BODY_PARTITION | AIM_UPPER_PARTITION => &UPPER_BODY,
        LOWER_BODY_PARTITION => &LOWER_BODY,
        _ => return None,
    };
    Some(
        skeleton
            .name_hashes
            .iter()
            .map(|h| if list.contains(h) { 1.0 } else { 0.0 })
            .collect(),
    )
}

/// The two tracks' bone weights of a layered row.
#[derive(Clone, Debug, PartialEq)]
pub struct Layers {
    pub action: Arc<[f32]>,
    pub locomotion: Arc<[f32]>,
}

impl Layers {
    /// The row's tracks: `action` and `locomotion` the partitions of its
    /// `ActionMask` and `LocomotionMask`, `driven` whether the row is
    /// driven. `None` when either partition is not known here, or the
    /// skeleton has none of the action's bones.
    pub fn of(skeleton: &Skeleton, action: u32, locomotion: u32, driven: bool) -> Option<Self> {
        let a = weights(skeleton, action)?;
        if a.iter().all(|w| *w <= NONE) {
            return None;
        }
        let mut l = weights(skeleton, locomotion)?;
        if let Some(r) = skeleton.name_hashes.iter().position(|h| *h == ROOT) {
            l[r] = if driven { 0.0 } else { 1.0 };
        }
        Some(Self {
            action: a.into(),
            locomotion: l.into(),
        })
    }

    /// Tracks from a node mask: the action where it is set, the
    /// locomotion elsewhere (a hard switch, for skeletons the partitions
    /// don't name).
    pub fn from_mask(mask: &[bool]) -> Self {
        Self {
            action: mask.iter().map(|&m| if m { 1.0 } else { 0.0 }).collect(),
            locomotion: mask.iter().map(|&m| if m { 0.0 } else { 1.0 }).collect(),
        }
    }

    /// The upper body over the legs: `UpperBody` on `LowerBody`, not
    /// driven (the rows that lay a reload or a weapon switch over the
    /// run, `held.rs`).
    pub fn upper_over_lower(skeleton: &Skeleton) -> Option<Self> {
        Self::of(skeleton, UPPER_BODY_PARTITION, LOWER_BODY_PARTITION, false)
    }

    /// The tracks' sum, bone by bone, divided by the bone's weight: the
    /// action pose over the locomotion pose; the reference pose where
    /// neither weighs anything.
    pub fn mix(&self, locomotion: &mut Pose, action: &Pose, reference: &Pose) {
        for (i, out) in locomotion.0.iter_mut().enumerate() {
            let a = self.action.get(i).copied().unwrap_or(0.0);
            let l = self.locomotion.get(i).copied().unwrap_or(0.0);
            let (a, l) = (
                if a > NONE { a } else { 0.0 },
                if l > NONE { l } else { 0.0 },
            );
            let total = a + l;
            *out = if total <= NONE {
                reference.0.get(i).copied().unwrap_or(*out)
            } else if let Some(act) = action.0.get(i) {
                sum(out, act, l / total, a / total)
            } else {
                *out
            };
        }
    }
}

/// Two transforms summed by share and normalised (the rotations' signs
/// made to agree first).
fn sum(x: &Local, y: &Local, wx: f32, wy: f32) -> Local {
    let ry = if x.rotation.dot(y.rotation) < 0.0 {
        -y.rotation
    } else {
        y.rotation
    };
    let r = x.rotation * wx + ry * wy;
    Local {
        translation: x.translation * wx + y.translation * wy,
        rotation: if r.length_squared() > 1e-12 {
            r.normalize()
        } else {
            x.rotation
        },
        scale: x.scale * wx + y.scale * wy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_math::glam::{Quat, Vec3};

    fn local(y: f32) -> Local {
        Local {
            translation: Vec3::new(0.0, y, 0.0),
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        }
    }

    // A spine bone takes the action, a thigh the locomotion, a bone in
    // both averages them, and one in neither takes the reference pose.
    #[test]
    fn layered_rows_sum_by_bone() {
        let layers = Layers {
            action: vec![1.0, 0.0, 1.0, 0.0].into(),
            locomotion: vec![0.0, 1.0, 1.0, 0.0].into(),
        };
        let mut pose = Pose(vec![local(1.0); 4]);
        let action = Pose(vec![local(3.0); 4]);
        let reference = Pose(vec![local(7.0); 4]);
        layers.mix(&mut pose, &action, &reference);
        let y: Vec<f32> = pose.0.iter().map(|l| l.translation.y).collect();
        assert_eq!(y, [3.0, 1.0, 2.0, 7.0]);
    }

    #[test]
    fn the_partitions_are_the_lists() {
        assert_eq!(UPPER_BODY.len(), 48);
        assert_eq!(LOWER_BODY.len(), 10);
        assert!(!UPPER_BODY.contains(&ROOT) && !LOWER_BODY.contains(&ROOT));
    }
}
