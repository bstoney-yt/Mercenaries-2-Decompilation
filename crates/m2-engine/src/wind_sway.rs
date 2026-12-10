//! How a pushed plant's swaying bones turn: the wind track's apply
//! (`WindTrack_Apply` 0x824146C0, vector code read by hand), with the
//! record its constructor reads (`WindTrack_Ctor` 0x824140D0) and the
//! seeds its binder draws (`WindTrack_BindBones` 0x82414218).
//!
//! From the 360 code:
//! - **The record** (`BoneCtrlWind`) names up to five bones, each with an
//!   angle in degrees; the track keeps each angle in radians (× 0.01745,
//!   0x820F8C74).
//! - **Seeds.** Binding, each bone of the model the record names gets a
//!   random point (x, y, z), each 0..1 (0x8215E160), in the order the
//!   model's bones are found; the angles are taken in that order too.
//! - **Clocks.** Two clocks start at random 0..1 s (+0x94, +0x98) and
//!   gain the step's time each update (`WindTrack_Update` 0x82414440).
//! - **The turn.** With `s` the bone's angle × the push the update summed
//!   (0..1, [`crate::foliage_push`]), each swaying bone is turned by two
//!   rotations, about x by
//!   `s × (cos((2π x + c1)(y + 6)) − 0.3 cos((c1 + 2π y)(z + 2)))`
//!   and about y by
//!   `s × (0.3 cos((2π z + c2)(y + 2)) − cos((c2 + 2π y)(x + 6)))`,
//!   each a quaternion of half that angle (0x825D93A8 × 0.5), the 360's
//!   cosines read off its 8192-entry sine table (the angle × 8192 / 2π,
//!   rounded, less a quarter turn).
//! - Only while the push is above 0 (the track's +0x9C, set when it shows
//!   the swaying part).
//!
//! Inferred: the product order (the bone's own turn, then x, then y; the
//! vector code multiplies them in that sequence, but which side each
//! goes on is not settled).
//!
//! From samples (`windparts` example): every one of the 1,031 pieces of
//! the swaying sets but 23 is skinned to the record's bones (1,008), so
//! the sway is drawn by skinning ([`Sway::pose`]).

use std::collections::HashMap;

use m2_assets::layer::Layer;
use m2_math::glam::{Quat, Vec3};

use crate::anim::{Pose, Skeleton};

/// Degrees to the track's radians (0x820F8C74).
pub const DEGREES: f32 = 0.01745;
/// The bones a record names at most (0x82414218 compares five).
pub const BONES: usize = 5;
/// The weaker term's share (0x820BAF0C).
pub const SECOND: f32 = 0.3;

/// The record's bones and angles: up to [`BONES`] (name hash, radians),
/// read from its words 1 to 10 (hash, then degrees; 0x824140D0). A hash
/// of 0 names no bone.
pub fn record(words: &[u32]) -> Vec<(u32, f32)> {
    (0..BONES)
        .filter_map(|k| {
            let hash = *words.get(1 + 2 * k)?;
            let degrees = f32::from_bits(*words.get(2 + 2 * k)?);
            (hash != 0).then_some((hash, degrees * DEGREES))
        })
        .collect()
}

/// The two angles, radians, a bone with seed `seed` turns by about x and
/// y, with angle `angle` (radians), the push `push` (0..1) and the clocks
/// `clocks` (seconds).
pub fn angles(seed: Vec3, angle: f32, push: f32, clocks: [f32; 2]) -> (f32, f32) {
    let tau = std::f32::consts::TAU;
    let (x, y, z) = (seed.x, seed.y, seed.z);
    let [c1, c2] = clocks;
    let s = angle * push;
    let about_x = s
        * (cos_table((tau * x + c1) * (y + 6.0)) - SECOND * cos_table((c1 + tau * y) * (z + 2.0)));
    let about_y = s
        * (SECOND * cos_table((tau * z + c2) * (y + 2.0)) - cos_table((c2 + tau * y) * (x + 6.0)));
    (about_x, about_y)
}

/// The turn a swaying bone takes on top of its own ([`angles`]): about x,
/// then about y.
pub fn turn(seed: Vec3, angle: f32, push: f32, clocks: [f32; 2]) -> Quat {
    let (ax, ay) = angles(seed, angle, push, clocks);
    Quat::from_rotation_x(ax) * Quat::from_rotation_y(ay)
}

/// A cosine as the 360 reads it off its sine table: 8192 entries a turn,
/// the angle rounded to the nearest (toward zero after adding a half),
/// a quarter turn back, negated.
fn cos_table(a: f32) -> f32 {
    const N: i32 = 8192;
    let i = (a * (N as f32 / std::f32::consts::TAU) + 0.5) as i32;
    let k = (i - N / 4).rem_euclid(N);
    -(std::f32::consts::TAU * k as f32 / N as f32).sin()
}

/// The track's two clocks (+0x94, +0x98): each starts at a random 0..1 s
/// and gains the step's time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Clocks(pub [f32; 2]);

impl Clocks {
    pub fn new(r1: f32, r2: f32) -> Self {
        Self([r1, r2])
    }

    pub fn step(&mut self, dt: f32) {
        self.0[0] += dt;
        self.0[1] += dt;
    }
}

/// Each template's `BoneCtrlWind` record, read by [`record`], by id.
pub fn templates(db: &Layer<'_>) -> HashMap<u32, Vec<(u32, f32)>> {
    let t = crate::tuning::Table::new(db, "BoneCtrlWind");
    t.templates()
        .filter_map(|id| {
            let r = t.of_template(id).first()?;
            let words: Vec<u32> = r
                .chunks_exact(4)
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .collect();
            let bones = record(&words);
            (!bones.is_empty()).then_some((id, bones))
        })
        .collect()
}

/// One object's wind track bound to its model: each swaying bone (node,
/// angle in radians, seed) and the two clocks.
#[derive(Clone, Debug, PartialEq)]
pub struct Sway {
    pub bones: Vec<(usize, f32, Vec3)>,
    pub clocks: Clocks,
}

impl Sway {
    /// Binds `record` to the model whose node name hashes are `names`
    /// (0x82414218): the model's nodes are walked in order, and each one
    /// the record names takes the next angle and a seed of three of
    /// `random` (each 0..1, 0x8215E160); the clocks take two more
    /// (0x824140D0). `None` when the model has none of the bones.
    pub fn bind(
        names: &[u32],
        record: &[(u32, f32)],
        random: &mut impl FnMut() -> f32,
    ) -> Option<Self> {
        let angles: Vec<f32> = record.iter().map(|&(_, a)| a).collect();
        let mut bones = Vec::new();
        for (node, name) in names.iter().enumerate() {
            if bones.len() >= angles.len().min(BONES) {
                break;
            }
            if record.iter().any(|&(h, _)| h == *name) {
                let seed = Vec3::new(random(), random(), random());
                bones.push((node, angles[bones.len()], seed));
            }
        }
        if bones.is_empty() {
            return None;
        }
        let clocks = Clocks::new(random(), random());
        Some(Self { bones, clocks })
    }

    /// The model's pose with each swaying bone turned on top of its rest
    /// ([`turn`]) by push `push`.
    pub fn pose(&self, skeleton: &Skeleton, push: f32) -> Pose {
        let mut pose = skeleton.rest_pose();
        for &(node, angle, seed) in &self.bones {
            if let Some(l) = pose.0.get_mut(node) {
                l.rotation = (l.rotation * turn(seed, angle, push, self.clocks.0)).normalize();
            }
        }
        pose
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The model's nodes in order take the record's angles in order
    // (0x82414218); a node not named is left alone, and with no push the
    // pose is the rest pose.
    #[test]
    fn binding_takes_the_models_bones_in_order() {
        let record = [(0xa, 0.1), (0xb, 0.2), (0xc, 0.3)];
        let names = [0x1, 0xb, 0x2, 0xa];
        let mut n = 0.0;
        let mut random = || {
            n += 0.1;
            n
        };
        let s = Sway::bind(&names, &record, &mut random).unwrap();
        assert_eq!(s.bones.len(), 2);
        assert_eq!((s.bones[0].0, s.bones[0].1), (1, 0.1));
        assert_eq!((s.bones[1].0, s.bones[1].1), (3, 0.2));
        assert!((s.bones[0].2.x - 0.1).abs() < 1e-6);
        assert!((s.clocks.0[0] - 0.7).abs() < 1e-6);
        assert_eq!(Sway::bind(&[0x1], &record, &mut || 0.5), None);
        let rest = crate::anim::Local {
            translation: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        };
        let skeleton = Skeleton {
            name_hashes: names.to_vec(),
            parents: vec![None, Some(0), Some(0), Some(0)],
            rest: vec![rest; 4],
            inverse_bind: vec![m2_math::glam::Mat4::IDENTITY; 4],
        };
        // No push: the rest pose.
        assert_eq!(s.pose(&skeleton, 0.0), skeleton.rest_pose());
        // Pushed: the named bones turn by their own turn, the rest stay.
        let pose = s.pose(&skeleton, 1.0);
        let want = turn(s.bones[0].2, 0.1, 1.0, s.clocks.0);
        assert!(pose.0[1].rotation.angle_between(want) < 1e-5);
        assert_eq!(pose.0[0].rotation, Quat::IDENTITY);
        assert_eq!(pose.0[2].rotation, Quat::IDENTITY);
        assert_ne!(pose.0[3].rotation, Quat::IDENTITY);
    }

    // At seed 0 and clocks 0 every phase is 0, so the turns are 0.7 s
    // about x and -0.7 s about y (cos 0 = 1).
    #[test]
    fn at_rest_phase_the_turns_are_seven_tenths() {
        let (ax, ay) = angles(Vec3::ZERO, 0.2, 0.5, [0.0, 0.0]);
        assert!((ax - 0.7 * 0.1).abs() < 1e-6, "{ax}");
        assert!((ay + 0.7 * 0.1).abs() < 1e-6, "{ay}");
        // No push, no turn.
        assert_eq!(angles(Vec3::ONE, 0.2, 0.0, [3.0, 1.0]), (0.0, 0.0));
        assert_eq!(turn(Vec3::ONE, 0.2, 0.0, [3.0, 1.0]), Quat::IDENTITY);
    }

    // The table's cosine is within a step and a half of the true one (a\n    // negative angle rounds toward zero after the half is added).
    #[test]
    fn the_table_cosine_follows_the_cosine() {
        for i in 0..200 {
            let a = i as f32 * 0.137 - 9.0;
            assert!((cos_table(a) - a.cos()).abs() < 1.5e-3, "{a}");
        }
    }

    // A record's words: hash, degrees, five times; empty slots name no
    // bone; degrees become radians (0x824140D0).
    #[test]
    fn a_record_names_bones_and_their_angles() {
        let words = [
            0,
            0x1234,
            10f32.to_bits(),
            0,
            5f32.to_bits(),
            0x5678,
            2f32.to_bits(),
            0,
            0,
            0,
            0,
        ];
        let r = record(&words);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].0, 0x1234);
        assert!((r[0].1 - 0.1745).abs() < 1e-6);
        assert_eq!(r[1].0, 0x5678);
    }

    // The clocks gain the step's time; a bone's turn moves with them.
    #[test]
    fn the_turn_moves_with_the_clocks() {
        let mut c = Clocks::new(0.25, 0.5);
        let seed = Vec3::new(0.3, 0.6, 0.1);
        let a = angles(seed, 0.2, 1.0, c.0);
        c.step(0.1);
        assert_eq!(c.0, [0.35, 0.6]);
        let b = angles(seed, 0.2, 1.0, c.0);
        assert_ne!(a, b);
        // Never more than 1.3 x the angle about either axis.
        assert!(a.0.abs() <= 1.3 * 0.2 && a.1.abs() <= 1.3 * 0.2);
    }
}
