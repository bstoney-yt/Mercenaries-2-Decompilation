//! Bone partitions, and how an action is laid over the locomotion: the
//! upper body aims or reloads while the legs walk.
//!
//! From the 360 code:
//!
//! - `AnimPartition_Find` (0x82412CE0) maps a partition's name hash to a
//!   static list of {bone name hash, weight} in the program's data; a bone
//!   not listed gets 0, and `FullBody` (no list) gives every bone 1. The
//!   lists are below ([`PARTITIONS`]).
//! - For a stance and action row that is not `FullBody`, the animation
//!   driver (0x82420A00) builds a two-track blend, both tracks at weight
//!   1: the action's clip on the row's `ActionMask` partition and the
//!   locomotion on its `LocomotionMask` partition. On the locomotion track
//!   the skeleton's root (0xCBC1EB51) is set to 0 when the row is driven,
//!   else 1.
//! - The blend (`AnimBlend_Evaluate`, 0x827F9C28) adds each track's bone
//!   at its weight × bone weight (above 0.0001) and divides each bone by
//!   its total; a bone whose total is 0.0001 or less takes the
//!   skeleton's reference pose. So a bone in one partition takes that
//!   track whole, one in both averages them by their weights, one in
//!   neither stands in its reference pose.
//!
//! From samples (the install's stance and action table, 1,019 rows):
//! `ActionMask` is `FullBody` in 964 rows and `UpperBody` in 55;
//! `LocomotionMask` is `LowerBody` in 48 and 0x7467CD6E in 7.
//!
//! Inferred: how the 360 sums rotations is vector code that is not
//! decoded; here the quaternions are summed by weight on one hemisphere
//! and normalised, translations and scales averaged.

use std::sync::Arc;

use crate::aim_sweep::{LOWER_BODY as LOWER_BONES, UPPER_BODY as UPPER_BONES};
use crate::anim::{Local, Pose, Skeleton};

/// `FullBody`: no list, every bone 1.
pub const FULL_BODY: u32 = 0x8D34_33B6;
/// `UpperBody` (0x82B76168): the spine, neck, head, arms, hands and
/// fingers, 48 bones at 1.
pub const UPPER_BODY: u32 = 0x7969_1A2F;
/// `LowerBody` (0x82B76110): the pelvis, hips, thighs, calves, feet and
/// toes, 10 bones at 1.
pub const LOWER_BODY: u32 = 0xDB9C_23DC;
/// Name open (0x82B762F0): the same 48 bones as `UpperBody`; the aim
/// graph uses it.
pub const AIM_UPPER: u32 = 0x2CA5_4698;
/// Name open (0x82B76478): those 48 and the hips, the two lowest spine
/// bones at 0.5.
pub const UPPER_AND_HIPS: u32 = 0x897F_6A17;
/// Name open (0x82B76608): the lower body with the first spine bones
/// weighted heavily (2.2, 2.4, 2.0) and a little of the shoulders.
pub const LOWER_AND_SPINE: u32 = 0x7467_CD6E;

/// The skeleton's root bone, which the locomotion track carries at 1, or
/// 0 when the row is driven.
pub const ROOT: u32 = 0xCBC1_EB51;

/// The hips bone (`LowerBody`'s second), added to [`UPPER_AND_HIPS`].
const HIPS: u32 = 0x24C5_009C;

/// [`LOWER_AND_SPINE`]'s list, as the program's data holds it.
const LOWER_AND_SPINE_BONES: [(u32, f32); 22] = [
    (0x5CA4_9BD8, 2.2),
    (0x66A2_6CFF, 2.4),
    (0x4C77_33ED, 2.0),
    (0xC187_105B, 1.0),
    (0x705C_4508, 1.0),
    (0xA3A5_094A, 0.6),
    (0xBEFC_09A2, 0.3),
    (0x0371_9EEF, 0.3),
    (0xBA8C_A3A8, 1.0),
    (0x23F6_F598, 1.0),
    (0x328C_1F25, 1.0),
    (0xFAEF_B386, 1.0),
    (0x24C5_009C, 1.0),
    (0xA840_AC45, 1.0),
    (0x7685_3D12, 1.0),
    (0xA76C_9842, 1.0),
    (0x1226_F58D, 1.0),
    (0x901F_6D22, 1.0),
    (0xC229_9AC4, 1.0),
    (0x0163_705C, 1.0),
    (0x3120_671B, 1.0),
    (0x9723_4644, 1.0),
];

/// The partitions with a list.
pub const PARTITIONS: [u32; 5] = [
    UPPER_BODY,
    LOWER_BODY,
    AIM_UPPER,
    UPPER_AND_HIPS,
    LOWER_AND_SPINE,
];

/// The weight partition `hash` gives the bone named `bone`, or `None` for
/// a partition the 360 doesn't know (which drives nothing).
pub fn bone_weight(hash: u32, bone: u32) -> Option<f32> {
    let listed = |bones: &[u32]| if bones.contains(&bone) { 1.0 } else { 0.0 };
    Some(match hash {
        FULL_BODY => 1.0,
        UPPER_BODY | AIM_UPPER => listed(&UPPER_BONES),
        LOWER_BODY => listed(&LOWER_BONES),
        UPPER_AND_HIPS => match bone {
            0x5CA4_9BD8 | 0x66A2_6CFF => 0.5,
            HIPS => 1.0,
            _ => listed(&UPPER_BONES),
        },
        LOWER_AND_SPINE => LOWER_AND_SPINE_BONES
            .iter()
            .find(|(b, _)| *b == bone)
            .map_or(0.0, |(_, w)| *w),
        _ => return None,
    })
}

/// Each of `skeleton`'s bones' weight in partition `hash`.
pub fn weights(skeleton: &Skeleton, hash: u32) -> Option<Vec<f32>> {
    skeleton
        .name_hashes
        .iter()
        .map(|&b| bone_weight(hash, b))
        .collect()
}

/// The two tracks' bone weights for an action laid over the locomotion.
#[derive(Clone, Debug, PartialEq)]
pub struct Layering {
    /// The action clip's weight on each bone (its `ActionMask`).
    pub action: Arc<[f32]>,
    /// The locomotion's (its `LocomotionMask`), the root at 1 (0 driven).
    pub locomotion: Arc<[f32]>,
}

impl Layering {
    /// The row's two partitions on `skeleton`, or `None` when either is
    /// unknown or the skeleton has none of their bones (not a person's).
    pub fn new(skeleton: &Skeleton, action: u32, locomotion: u32, driven: bool) -> Option<Self> {
        let a = weights(skeleton, action)?;
        let mut l = weights(skeleton, locomotion)?;
        if a.iter().chain(&l).all(|w| *w <= 0.0) {
            return None;
        }
        if let Some(root) = skeleton.name_hashes.iter().position(|h| *h == ROOT) {
            l[root] = if driven { 0.0 } else { 1.0 };
        }
        Some(Self {
            action: a.into(),
            locomotion: l.into(),
        })
    }

    /// The common row: `UpperBody` over `LowerBody`, not driven.
    pub fn upper_over_lower(skeleton: &Skeleton) -> Option<Self> {
        Self::new(skeleton, UPPER_BODY, LOWER_BODY, false)
    }

    /// A hard switch: the action on the bones `mask` marks, the
    /// locomotion on the rest (for a skeleton without the partitions'
    /// bones).
    pub fn from_mask(mask: &[bool]) -> Self {
        let w = |on: bool| if on { 1.0 } else { 0.0 };
        Self {
            action: mask.iter().map(|&m| w(m)).collect(),
            locomotion: mask.iter().map(|&m| w(!m)).collect(),
        }
    }

    /// `locomotion` and `action` blended bone by bone (see the module);
    /// a bone neither drives takes `reference`'s.
    pub fn blend(&self, locomotion: &Pose, action: &Pose, reference: &Pose) -> Pose {
        let n = locomotion.0.len();
        Pose(
            (0..n)
                .map(|i| {
                    let get = |w: &[f32]| w.get(i).copied().unwrap_or(0.0);
                    let (wl, wa) = (get(&self.locomotion), get(&self.action));
                    let r = reference.0.get(i).unwrap_or(&locomotion.0[i]);
                    let a = action.0.get(i).unwrap_or(&locomotion.0[i]);
                    sum([(locomotion.0[i], wl), (*a, wa)].into_iter(), r)
                })
                .collect(),
        )
    }
}

/// Whole poses summed at their weights and divided by the total, bone by
/// bone, as the 360's blend node does (0x827F9C28); the first when no
/// weight is over 0.0001. Poses shorter than the first are the first's
/// past their end.
pub fn mix(parts: &[(&Pose, f32)]) -> Pose {
    let Some((first, _)) = parts.first() else {
        return Pose(Vec::new());
    };
    let bones = first.0.iter().enumerate();
    Pose(
        bones
            .map(|(i, own)| {
                let part = |(p, w): &(&Pose, f32)| (*p.0.get(i).unwrap_or(own), *w);
                sum(parts.iter().map(part), own)
            })
            .collect(),
    )
}

/// The 360's per-bone sum: each part at its weight (over 0.0001),
/// divided by the total; `reference` when the total is 0.0001 or less.
fn sum(parts: impl Iterator<Item = (Local, f32)>, reference: &Local) -> Local {
    use m2_math::glam::{Quat, Vec3, Vec4};
    const LEAST: f32 = 0.0001;
    let mut used = parts.filter(|(_, w)| *w > LEAST);
    let Some((first, w)) = used.next() else {
        return *reference;
    };
    let mut total = w;
    let mut translation: Vec3 = first.translation * w;
    let mut scale: Vec3 = first.scale * w;
    let mut q = Vec4::from(first.rotation) * w;
    let mut alone = true;
    for (l, w) in used {
        alone = false;
        total += w;
        translation += l.translation * w;
        scale += l.scale * w;
        // The same turn's nearer quaternion.
        let near = if first.rotation.dot(l.rotation) < 0.0 {
            -w
        } else {
            w
        };
        q += Vec4::from(l.rotation) * near;
    }
    if alone {
        return first;
    }
    Local {
        translation: translation / total,
        rotation: Quat::from_vec4(q).normalize(),
        scale: scale / total,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_math::glam::{Mat4, Quat, Vec3};

    /// A skeleton of a root, the pelvis, a thigh, a spine bone, the head
    /// and a face bone in no partition.
    fn skeleton() -> Skeleton {
        let names = [
            ROOT,
            0xFAEF_B386,
            0x7685_3D12,
            0x5CA4_9BD8,
            UPPER_BONES[10],
            0x1234_5678,
        ];
        Skeleton {
            name_hashes: names.to_vec(),
            parents: vec![None, Some(0), Some(1), Some(1), Some(3), Some(4)],
            rest: vec![still(); names.len()],
            inverse_bind: vec![Mat4::IDENTITY; names.len()],
        }
    }

    fn still() -> Local {
        Local {
            translation: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        }
    }

    fn pose(angle: f32) -> Pose {
        Pose(
            (0..6)
                .map(|i| Local {
                    translation: Vec3::X * i as f32,
                    rotation: Quat::from_rotation_y(angle),
                    scale: Vec3::ONE,
                })
                .collect(),
        )
    }

    #[test]
    fn the_partition_lists_hold_the_360s_counts() {
        let count = |h| {
            UPPER_BONES
                .iter()
                .chain(&LOWER_BONES)
                .chain(LOWER_AND_SPINE_BONES.iter().map(|(b, _)| b))
                .chain([&0xA840_AC45])
                .filter(|&&b| bone_weight(h, b).unwrap() > 0.0)
                .collect::<std::collections::BTreeSet<_>>()
                .len()
        };
        assert_eq!(count(UPPER_BODY), 48);
        assert_eq!(count(LOWER_BODY), 10);
        assert_eq!(count(AIM_UPPER), 48);
        assert_eq!(count(UPPER_AND_HIPS), 49);
        assert_eq!(count(LOWER_AND_SPINE), 22);
        assert_eq!(bone_weight(UPPER_AND_HIPS, 0x66A2_6CFF), Some(0.5));
        assert_eq!(bone_weight(LOWER_AND_SPINE, 0x66A2_6CFF), Some(2.4));
        assert_eq!(bone_weight(FULL_BODY, 0x1234_5678), Some(1.0));
        assert_eq!(bone_weight(0xDEAD_BEEF, 0x5CA4_9BD8), None);
    }

    /// `UpperBody` over `LowerBody`: the spine and head take the action,
    /// the pelvis and thigh the locomotion, the root the locomotion (not
    /// driven), and the face bone in neither its reference pose.
    #[test]
    fn each_bone_takes_its_partitions_track_and_the_rest_stand() {
        let s = skeleton();
        let layers = Layering::upper_over_lower(&s).unwrap();
        let (walk, aim) = (pose(0.0), pose(1.0));
        let mut reference = pose(0.0);
        reference.0[5].translation = Vec3::splat(9.0);
        let out = layers.blend(&walk, &aim, &reference);
        for (i, wanted) in [(0, &walk), (1, &walk), (2, &walk), (3, &aim), (4, &aim)] {
            assert!(
                out.0[i].rotation.abs_diff_eq(wanted.0[i].rotation, 1e-6),
                "bone {i}"
            );
        }
        assert_eq!(out.0[5].translation, Vec3::splat(9.0));
        // Driven: the root drops out of the locomotion and stands.
        let driven = Layering::new(&s, UPPER_BODY, LOWER_BODY, true).unwrap();
        assert_eq!(driven.locomotion[0], 0.0);
        let out = driven.blend(&walk, &aim, &reference);
        assert_eq!(out.0[0], reference.0[0]);
    }

    /// A bone both partitions hold averages the two by their weights:
    /// the first spine bone, 1 in `UpperBody` and 2.2 in 0x7467CD6E,
    /// turns 1/3.2 of the way to the action.
    #[test]
    fn a_bone_in_both_averages_by_weight() {
        let s = skeleton();
        let layers = Layering::new(&s, UPPER_BODY, LOWER_AND_SPINE, false).unwrap();
        let out = layers.blend(&pose(0.0), &pose(1.0), &pose(0.0));
        let (axis, angle) = out.0[3].rotation.to_axis_angle();
        assert!(axis.y > 0.99);
        // The normalised sum of two unit quaternions sits between them;
        // its angle is close to (not exactly) the linear share.
        assert!((angle - 1.0 / 3.2).abs() < 0.02, "{angle}");
        // The head is only in the action's.
        assert!(
            out.0[4]
                .rotation
                .abs_diff_eq(Quat::from_rotation_y(1.0), 1e-6)
        );
    }

    #[test]
    fn a_skeleton_without_the_bones_gets_none_and_a_mask_switches_hard() {
        let other = Skeleton {
            name_hashes: vec![1, 2, 3],
            parents: vec![None, Some(0), Some(1)],
            rest: vec![still(); 3],
            inverse_bind: vec![Mat4::IDENTITY; 3],
        };
        assert_eq!(Layering::upper_over_lower(&other), None);
        let hard = Layering::from_mask(&[false, true, true]);
        let out = hard.blend(&pose(0.0), &pose(1.0), &pose(0.0));
        assert_eq!(out.0[0].rotation, Quat::IDENTITY);
        assert!(
            out.0[2]
                .rotation
                .abs_diff_eq(Quat::from_rotation_y(1.0), 1e-6)
        );
    }
}
