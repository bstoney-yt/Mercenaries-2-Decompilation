//! Animation runtime: clips sampled into node-space poses, crossfades,
//! root motion, and the skinning matrices the renderer needs.
//!
//! A [`Skeleton`] is a model's node hierarchy. Clips bind to it by node name
//! hash; a [`Pose`] holds every node's local transform, so poses from
//! different clips blend node by node regardless of their track order.
//!
//! Locomotion clips carry their travel on the root node's translation and
//! are otherwise in place. [`ClipInfo`] measures each clip's speed and
//! direction from that track, and [`Pose::strip_root_motion`] pins the root
//! horizontally so gameplay moves the character instead. Picking idle, walk,
//! run and sprint clips by measured speed follows the browser viewer.

use std::collections::HashMap;
use std::io::{Read, Seek};
use std::sync::{Arc, OnceLock};

use m2_assets::animation::ANIMATION_TYPE;
use m2_assets::model::Node;
use m2_assets::{BlockContents, Clip};
use m2_math::glam::{Mat4, Quat, Vec2, Vec3};

use crate::assets::{AssetError, AssetSource};
use crate::blend;
pub use crate::partition::Layering;
use crate::partition::mix;

/// One node's local transform.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Local {
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl Local {
    pub fn matrix(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.translation)
    }

    /// Blends toward `other` by `t` (0 keeps `self`).
    pub fn lerp(&self, other: &Self, t: f32) -> Self {
        Self {
            translation: self.translation.lerp(other.translation, t),
            rotation: self.rotation.slerp(other.rotation, t).normalize(),
            scale: self.scale.lerp(other.scale, t),
        }
    }

    /// `self` with the motion of `moved` from `reference` laid over it,
    /// by `w` (0 keeps `self`): an additive layer, as the 360's blend
    /// node adds an input of mode 1 (0x827F9C28), the motion made by its
    /// difference node (0x8280FC28: `moved` after `reference` undone).
    /// The motion goes before `self` (`motion * self`), its translation
    /// carried through it. Inferred: that order, as the 360's transform
    /// helpers there (0x82193E78, 0x82193548) are vector code not
    /// decoded. Scale is kept.
    pub fn layered(&self, moved: &Self, reference: &Self, w: f32) -> Self {
        let turn = (moved.rotation * reference.rotation.inverse()).normalize();
        let shift = moved.translation - turn * reference.translation;
        let full = Self {
            translation: turn * self.translation + shift,
            rotation: (turn * self.rotation).normalize(),
            scale: self.scale,
        };
        self.lerp(&full, w)
    }

    fn from_matrix(m: Mat4) -> Self {
        let (scale, rotation, translation) = m.to_scale_rotation_translation();
        Self {
            translation,
            rotation: if rotation.is_finite() {
                rotation.normalize()
            } else {
                Quat::IDENTITY
            },
            scale,
        }
    }

    fn from_track(t: &m2_assets::Transform) -> Self {
        let r = t.rotation;
        let rotation = Quat::from_xyzw(r.x, r.y, r.z, r.w);
        Self {
            translation: Vec3::new(t.translation.x, t.translation.y, t.translation.z),
            rotation: if rotation.is_finite() && rotation.length() > 0.0 {
                rotation.normalize()
            } else {
                Quat::IDENTITY
            },
            scale: Vec3::new(t.scale.x, t.scale.y, t.scale.z),
        }
    }
}

/// A model's node hierarchy.
#[derive(Clone, Debug)]
pub struct Skeleton {
    pub name_hashes: Vec<u32>,
    pub parents: Vec<Option<usize>>,
    /// Rest-pose locals.
    pub rest: Vec<Local>,
    /// Bind space to node space, column-vector convention.
    pub inverse_bind: Vec<Mat4>,
}

impl Skeleton {
    pub fn from_nodes(nodes: &[Node]) -> Self {
        let n = nodes.len();
        Self {
            name_hashes: nodes.iter().map(|n| n.name_hash).collect(),
            parents: nodes
                .iter()
                .map(|x| x.parent.map(usize::from).filter(|&p| p < n))
                .collect(),
            rest: nodes
                .iter()
                .map(|x| Local::from_matrix(Mat4::from(x.local)))
                .collect(),
            inverse_bind: nodes.iter().map(|x| Mat4::from(x.inverse_bind)).collect(),
        }
    }

    pub fn len(&self) -> usize {
        self.parents.len()
    }

    pub fn is_empty(&self) -> bool {
        self.parents.is_empty()
    }

    /// The nodes of the upper body (from the waist up: arms, head and the
    /// spine they hang on), found from the hands `a` and `b`. Climbing
    /// from the node both hands hang from (the chest) towards the root,
    /// the waist is the last node reached before one with a branch going
    /// down to the feet (a leg), whichever bone the legs hang from.
    pub fn upper_body(&self, a: usize, b: usize) -> Option<Arc<[bool]>> {
        let up = |mut n: usize| {
            let mut path = vec![n];
            while let Some(p) = self.parents.get(n).copied().flatten() {
                path.push(p);
                n = p;
            }
            path
        };
        let (pa, pb) = (up(a), up(b));
        // Chest first, root last.
        let shared: Vec<usize> = pa.iter().copied().filter(|n| pb.contains(n)).collect();
        let chest = *shared.first()?;
        let models = self.model_matrices(&self.rest_pose());
        let height = |n: usize| models[n].w_axis.y;
        let floor = (0..self.len()).map(height).fold(f32::INFINITY, f32::min);
        // Low: within a fifth of the chest's height off the floor.
        let low = floor + (height(chest) - floor) * 0.2;
        let reaches_low =
            |n: usize| (0..self.len()).any(|i| height(i) <= low && up(i).contains(&n));
        let mut waist = chest;
        for pair in shared.windows(2) {
            let (below, node) = (pair[0], pair[1]);
            let leg = (0..self.len())
                .any(|c| self.parents[c] == Some(node) && c != below && reaches_low(c));
            if leg || self.parents[node].is_none() {
                break;
            }
            waist = node;
        }
        let mask: Vec<bool> = (0..self.len()).map(|i| up(i).contains(&waist)).collect();
        Some(mask.into())
    }

    /// The nodes of the arm ending in `hand` (the other hand `other`
    /// finds the chest): everything from the bone below the chest on the
    /// way to the hand down.
    pub fn arm(&self, hand: usize, other: usize) -> Option<Arc<[bool]>> {
        let up = |mut n: usize| {
            let mut path = vec![n];
            while let Some(p) = self.parents.get(n).copied().flatten() {
                path.push(p);
                n = p;
            }
            path
        };
        let (ph, po) = (up(hand), up(other));
        let below = ph.windows(2).find(|w| po.contains(&w[1])).map(|w| w[0])?;
        let mask: Vec<bool> = (0..self.len()).map(|i| up(i).contains(&below)).collect();
        Some(mask.into())
    }

    /// The pelvis: the root's child that sits highest at rest (as
    /// [`ClipInfo::hips`] measures it).
    pub fn pelvis(&self) -> Option<usize> {
        let root = self.root();
        let models = self.model_matrices(&self.rest_pose());
        (0..self.len())
            .filter(|&i| self.parents[i] == Some(root))
            .max_by(|&a, &b| models[a].w_axis.y.total_cmp(&models[b].w_axis.y))
    }

    pub fn rest_pose(&self) -> Pose {
        Pose(self.rest.clone())
    }

    /// The root node: the first without a parent.
    pub fn root(&self) -> usize {
        self.parents.iter().position(Option::is_none).unwrap_or(0)
    }

    /// Each node's model-space matrix in `pose`.
    pub fn model_matrices(&self, pose: &Pose) -> Vec<Mat4> {
        let n = self.len();
        let mut out: Vec<Option<Mat4>> = vec![None; n];
        let mut chain = Vec::new();
        for i in 0..n {
            chain.clear();
            let mut at = Some(i);
            while let Some(j) = at {
                if out[j].is_some() || chain.len() > n {
                    break;
                }
                chain.push(j);
                at = self.parents[j];
            }
            for &j in chain.iter().rev() {
                let local = pose.0.get(j).map_or(Mat4::IDENTITY, Local::matrix);
                out[j] = Some(match self.parents[j].and_then(|p| out[p]) {
                    Some(parent) => parent * local,
                    None => local,
                });
            }
        }
        out.into_iter().map(Option::unwrap_or_default).collect()
    }

    /// Skinning matrices for `pose`: bind space to posed model space, per
    /// node.
    pub fn skin_matrices(&self, pose: &Pose) -> Vec<Mat4> {
        self.model_matrices(pose)
            .into_iter()
            .zip(&self.inverse_bind)
            .map(|(m, ib)| m * *ib)
            .collect()
    }
}

/// Every node's local transform.
#[derive(Clone, Debug, PartialEq)]
pub struct Pose(pub Vec<Local>);

impl Pose {
    /// Blends towards `other` by `t` (0 keeps `self`).
    pub fn blend(&mut self, other: &Pose, t: f32) {
        for (a, b) in self.0.iter_mut().zip(&other.0) {
            *a = a.lerp(b, t);
        }
    }

    /// Pins `node`'s horizontal translation to `at` (x, z), leaving height.
    pub fn strip_root_motion(&mut self, node: usize, at: Vec2) {
        if let Some(l) = self.0.get_mut(node) {
            l.translation.x = at.x;
            l.translation.z = at.y;
        }
    }
}

/// A clip bound to a skeleton.
#[derive(Clone, Debug)]
pub struct BoundClip {
    pub hash: u32,
    pub clip: Clip,
    /// The track driving each node.
    node_tracks: Vec<Option<usize>>,
    pub info: ClipInfo,
    /// Every node's rotation on the first frame, to compare postures.
    first_rotations: Vec<Quat>,
}

/// What a clip does to the character as a whole.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipInfo {
    pub duration: f32,
    /// Metres per second the root travels, start to end.
    pub speed: f32,
    /// Horizontal travel direction (x, z), or zero.
    pub direction: Vec2,
    /// The root's horizontal position on the first frame.
    pub root_start: Vec2,
    /// Where to pin the root horizontally so the pelvis starts over the
    /// origin (clips may be authored away from it).
    pub pin: Vec2,
    /// The pelvis height on the first frame, metres.
    pub hips: f32,
    /// The most the pelvis turns about the vertical from its first frame
    /// at any time in the clip, radians: a turn on the spot (the root's
    /// turn isn't taken out of the pose as its travel is).
    pub turn: f32,
}

impl BoundClip {
    /// Binds `clip` to `skeleton`; `None` unless every track names a node.
    pub fn bind(hash: u32, clip: Clip, skeleton: &Skeleton) -> Option<Self> {
        if !clip
            .track_nodes
            .iter()
            .all(|h| skeleton.name_hashes.contains(h))
        {
            return None;
        }
        Self::bind_by_name(hash, clip, skeleton)
    }

    /// Binds `clip` to another `skeleton` of the same character family
    /// (people models differ from the player's in a few bones): tracks for
    /// bones it lacks are dropped, nodes no track names keep their rest
    /// pose. `None` unless most tracks find their bone.
    pub fn rebind(&self, skeleton: &Skeleton) -> Option<Self> {
        Self::bind_family(self.hash, self.clip.clone(), skeleton)
    }

    /// Binds `clip` to a `skeleton` of its character family, as
    /// [`rebind`](Self::rebind) does: `None` unless most tracks find
    /// their bone.
    pub fn bind_family(hash: u32, clip: Clip, skeleton: &Skeleton) -> Option<Self> {
        let (found, tracks) = Self::tracks_found(&clip, skeleton);
        if found * 10 < tracks * 8 {
            return None;
        }
        Self::bind_by_name(hash, clip, skeleton)
    }

    /// How many of `clip`'s tracks name a node of `skeleton`, and of how
    /// many tracks.
    pub fn tracks_found(clip: &Clip, skeleton: &Skeleton) -> (usize, usize) {
        let found = clip
            .track_nodes
            .iter()
            .filter(|h| skeleton.name_hashes.contains(h))
            .count();
        (found, clip.track_nodes.len())
    }

    fn bind_by_name(hash: u32, clip: Clip, skeleton: &Skeleton) -> Option<Self> {
        if clip.track_count() == 0 || clip.frame_count == 0 {
            return None;
        }
        let node_tracks = skeleton
            .name_hashes
            .iter()
            .map(|h| clip.track_nodes.iter().position(|t| t == h))
            .collect();
        let mut bound = Self {
            hash,
            clip,
            node_tracks,
            info: ClipInfo {
                duration: 0.0,
                speed: 0.0,
                direction: Vec2::ZERO,
                root_start: Vec2::ZERO,
                pin: Vec2::ZERO,
                hips: 0.0,
                turn: 0.0,
            },
            first_rotations: Vec::new(),
        };
        bound.info = bound.measure(skeleton);
        bound.first_rotations = bound
            .sample(skeleton, 0.0)
            .0
            .iter()
            .map(|l| l.rotation)
            .collect();
        Some(bound)
    }

    fn measure(&self, skeleton: &Skeleton) -> ClipInfo {
        let duration = self.clip.header.duration.max(0.0);
        let root = skeleton.root();
        let first = self.sample(skeleton, 0.0);
        let last = self.sample(skeleton, duration);
        let a = first.0[root].translation;
        let b = last.0[root].translation;
        let travel = Vec2::new(b.x - a.x, b.z - a.z);
        // The pelvis by the skeleton, not by which of the root's children
        // the clip starts highest: a cinematic's camera bone may stand
        // over it, and would be pinned to the origin in its place.
        let models = skeleton.model_matrices(&first);
        let pelvis = skeleton.pelvis();
        let hips = pelvis.map_or(f32::MIN, |i| models[i].w_axis.y);
        let pelvis_xz = pelvis.map_or(Vec2::new(a.x, a.z), |i| {
            Vec2::new(models[i].w_axis.x, models[i].w_axis.z)
        });
        // How far the pelvis turns about the vertical from its first
        // frame, ten looks a second (at least eight); only for clips that
        // stay put standing, which idle is chosen from.
        let still = travel.length() < 1e-3 && hips > 0.85 && hips < 1.3;
        let turn = pelvis.filter(|_| still).map_or(0.0, |i| {
            let start = models[i].to_scale_rotation_translation().1;
            let looks = ((duration * 10.0).ceil() as usize).max(8);
            (1..=looks)
                .map(|k| {
                    let pose = self.sample(skeleton, duration * k as f32 / looks as f32);
                    let now = skeleton.model_matrices(&pose)[i]
                        .to_scale_rotation_translation()
                        .1;
                    yaw_between(start, now)
                })
                .fold(0.0, f32::max)
        });
        ClipInfo {
            duration,
            speed: if duration > 0.0 {
                travel.length() / duration
            } else {
                0.0
            },
            direction: travel.normalize_or_zero(),
            root_start: Vec2::new(a.x, a.z),
            // Moving the root by -offset moves the pelvis to the origin.
            pin: Vec2::new(a.x, a.z) - pelvis_xz,
            hips: if hips.is_finite() { hips } else { 0.0 },
            turn,
        }
    }

    /// How differently its first frame holds the joints from `other`'s (0
    /// for the same posture): to find, of clips that do the same thing,
    /// the one that starts as another does (a rifle bash from the rifle
    /// held ready).
    pub fn posture_distance_to(&self, other: &BoundClip) -> f32 {
        posture_distance(&self.first_rotations, &other.first_rotations)
    }

    /// The pose at `time` (clamped); nodes no track drives keep their rest
    /// pose.
    /// How far the clip's root has moved by `time` from where it was on
    /// its first frame, in the character's own space: what a driven
    /// action moves the character by (+0x204, read by
    /// `HumanPhys_DrivenVelocity` 0x82179F40). Inferred: that the motion is
    /// the root node's translation (the graph's writes to +0x204 were not
    /// found as plain stores).
    pub fn root_motion(&self, skeleton: &Skeleton, time: f32) -> Vec3 {
        let root = skeleton.root();
        let at = |t: f32| {
            self.sample(skeleton, t.clamp(0.0, self.info.duration))
                .0
                .get(root)
                .map_or(Vec3::ZERO, |l| l.translation)
        };
        at(time) - at(0.0)
    }

    pub fn sample(&self, skeleton: &Skeleton, time: f32) -> Pose {
        let tracks = self.clip.sample(time);
        Pose(
            self.node_tracks
                .iter()
                .zip(&skeleton.rest)
                .map(|(t, rest)| match t.and_then(|t| tracks.get(t)) {
                    Some(tr) => Local::from_track(tr),
                    None => *rest,
                })
                .collect(),
        )
    }

    /// The pose at `time` looped over the clip's duration.
    pub fn sample_looped(&self, skeleton: &Skeleton, time: f32) -> Pose {
        let d = self.info.duration;
        let t = if d > 0.0 { time.rem_euclid(d) } else { 0.0 };
        self.sample(skeleton, t)
    }
}

/// Reads every clip in blocks whose path contains one of `filters` and
/// binds those that fit `skeleton`.
pub fn load_clips<R: Read + Seek>(
    source: &mut AssetSource<R>,
    skeleton: &Skeleton,
    filters: &[&str],
) -> Result<Vec<BoundClip>, AssetError> {
    load_clips_where(source, skeleton, |path| {
        filters.iter().any(|f| path.contains(f))
    })
}

/// Every clip that fits `skeleton` from the blocks whose path `keep`
/// takes, sorted by name hash.
pub fn load_clips_where<R: Read + Seek>(
    source: &mut AssetSource<R>,
    skeleton: &Skeleton,
    keep: impl Fn(&str) -> bool,
) -> Result<Vec<BoundClip>, AssetError> {
    let index = source.archive().index();
    let mut blocks: Vec<usize> = index
        .assets()
        .iter()
        .filter(|a| index.type_hash(a) == ANIMATION_TYPE)
        .map(|a| usize::from(a.block))
        .filter(|&b| keep(&index.blocks()[b].path))
        .collect();
    blocks.sort_unstable();
    blocks.dedup();
    let mut out = Vec::new();
    for b in blocks {
        let decoded = source.block(b)?;
        for (e, data) in BlockContents::parse(&decoded)?.iter() {
            if e.type_hash != ANIMATION_TYPE {
                continue;
            }
            if let Ok(clip) = Clip::parse(data)
                && let Some(bound) = BoundClip::bind(e.name_hash, clip, skeleton)
            {
                out.push(bound);
            }
        }
    }
    out.sort_by_key(|c| c.hash);
    Ok(out)
}

/// How differently two poses hold their joints: 0 for the same rotations,
/// growing with each joint turned away.
fn posture_distance(a: &[Quat], b: &[Quat]) -> f32 {
    a.iter().zip(b).map(|(x, y)| 1.0 - x.dot(*y).abs()).sum()
}

/// How far `to` is turned from `from` about the vertical (y), radians,
/// 0 to pi: the twist of their difference about y.
fn yaw_between(from: Quat, to: Quat) -> f32 {
    let d = to * from.inverse();
    let twist = 2.0 * d.y.atan2(d.w);
    ((twist + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI).abs()
}

/// The most a clip chosen for standing idle may turn about the vertical,
/// radians (20 degrees: a shift of weight, not a turn; invented).
pub const IDLE_TURN: f32 = 0.35;

/// Movement speeds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Gait {
    Idle,
    Walk,
    Run,
    Sprint,
    /// Faster than [`Sprint`](Self::Sprint): the 360's sprint
    /// (`Upright_Sprint_Forward`, handle `5cc77d41`), where the alpha's
    /// own run and sprint play the 360's jog and run. Its clip comes from
    /// the on-foot table where a character has one; otherwise it is the
    /// sprint's ([`Locomotion::choose`]).
    FullSprint,
}

impl Gait {
    /// Root speed bands (m/s) the clips for each moving gait fall in, from
    /// the viewer's measurements of the game's locomotion clips.
    fn band(self) -> (f32, f32) {
        match self {
            Self::Idle => (0.0, 0.0),
            Self::Walk => (0.9, 1.9),
            Self::Run => (4.5, 5.6),
            Self::Sprint | Self::FullSprint => (5.6, 7.5),
        }
    }
}

/// One clip per gait, chosen from a character's clips.
#[derive(Clone, Debug, PartialEq)]
pub struct Locomotion {
    /// Index into the clip list per gait.
    pub clips: HashMap<Gait, usize>,
    /// The character's forward direction in its own space (x, z).
    pub forward: Vec2,
}

impl Locomotion {
    /// Picks idle, walk, run and sprint clips: forward the way the fast
    /// clips travel, the pelvis upright, the longest still clip as idle.
    /// `None` if any gait has no clip.
    pub fn choose(clips: &[BoundClip]) -> Option<Self> {
        Self::choose_where(clips, |_| true)
    }

    /// As [`choose`](Self::choose), from the clips `keep` takes (by
    /// index) only.
    pub fn choose_where(clips: &[BoundClip], keep: impl Fn(usize) -> bool) -> Option<Self> {
        Self::choose_turning(clips, keep, IDLE_TURN)
    }

    /// As [`choose_where`](Self::choose_where), with an idle clip that
    /// turns up to `idle_turn` radians (for checking what was chosen
    /// before [`IDLE_TURN`]: `f32::INFINITY`).
    pub fn choose_turning(
        clips: &[BoundClip],
        keep: impl Fn(usize) -> bool,
        idle_turn: f32,
    ) -> Option<Self> {
        let movers: Vec<&ClipInfo> = clips
            .iter()
            .enumerate()
            .filter(|(i, _)| keep(*i))
            .map(|(_, c)| &c.info)
            .filter(|i| i.speed > 4.0)
            .collect();
        let forward = movers
            .iter()
            .fold(Vec2::ZERO, |a, i| a + i.direction)
            .normalize_or_zero();
        if forward == Vec2::ZERO {
            return None;
        }
        let standing = |i: &ClipInfo| i.hips > 0.85;
        let mut chosen = HashMap::new();
        for gait in [Gait::Walk, Gait::Run, Gait::Sprint] {
            let (lo, hi) = gait.band();
            let (i, _) = clips.iter().enumerate().find(|&(n, c)| {
                let i = &c.info;
                keep(n)
                    && standing(i)
                    && i.direction.dot(forward) > 0.95
                    && i.speed >= lo
                    && i.speed < hi
            })?;
            chosen.insert(gait, i);
        }
        // The 360's sprint plays the sprint's clip until a character's own
        // is put in (the on-foot table's, by handle).
        chosen.insert(Gait::FullSprint, chosen[&Gait::Sprint]);
        // Idle: of the clips that stay put and hold the pelvis at standing
        // height, the one whose first frame looks most like the walk's
        // (many still clips are sitting, lying or scripted poses).
        let walk = &clips[chosen[&Gait::Walk]];
        // Not one that turns on the spot: the pose keeps the root's turn,
        // so standing about they would spin round and snap back (playtest
        // 8; inferred from the clips).
        let idle = clips
            .iter()
            .enumerate()
            .filter(|&(i, _)| keep(i))
            .filter(|(_, c)| c.info.speed * c.info.duration < 1e-3 && c.info.duration >= 1.0)
            .filter(|(_, c)| c.info.hips > 0.85 && c.info.hips < 1.3)
            .filter(|(_, c)| c.info.turn < idle_turn)
            .map(|(i, c)| {
                (
                    i,
                    posture_distance(&walk.first_rotations, &c.first_rotations),
                )
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))?;
        chosen.insert(Gait::Idle, idle.0);
        Some(Self {
            clips: chosen,
            forward,
        })
    }
}

/// A clip playing: which, how far in, and whether it holds its last frame
/// rather than looping.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Playing {
    clip: usize,
    time: f32,
    once: bool,
    /// A clip of the locomotion node, if it is one.
    gait: Option<GaitKind>,
}

/// What kind of clip of the locomotion node one is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum GaitKind {
    /// A moving gait, its length in seconds: gaits keep in step
    /// ([`Animator::play_gait`]).
    Moving(f32),
    /// A clip of the standing mode, on its own clock.
    Standing,
}

impl Playing {
    /// How far through its stride a moving gait is, 0 to 1.
    fn phase(&self) -> Option<f32> {
        match self.gait {
            Some(GaitKind::Moving(l)) if l > 1e-3 => Some((self.time / l).rem_euclid(1.0)),
            _ => None,
        }
    }

    /// Its pose, root pinned; `from_start` at its first frame.
    fn pose(&self, skeleton: &Skeleton, clips: &[BoundClip], from_start: bool) -> Option<Pose> {
        let c = clips.get(self.clip)?;
        let time = if from_start { 0.0 } else { self.time };
        let mut pose = if self.once {
            c.sample(skeleton, time.min(c.info.duration))
        } else {
            c.sample_looped(skeleton, time)
        };
        pose.strip_root_motion(skeleton.root(), c.info.pin);
        Some(pose)
    }
}

/// A clip the upper body plays over the rest (a rifle held while the legs
/// run): which, how far in, each bone's share of it and of the rest
/// ([`Layering`], the 360's partitions), and whether it plays once and
/// holds its last frame (a throw) rather than looping.
#[derive(Clone, Debug)]
struct Upper {
    clip: usize,
    time: f32,
    layers: Arc<Layering>,
    once: bool,
    /// Its share of the pose, 0 to 1: a looped one is the locomotion
    /// node's and fades over [`blend::LAYER`]; a once one is an action's.
    weight: f32,
}

impl Upper {
    fn is(&self, other: &Self) -> bool {
        self.clip == other.clip && self.once == other.once
    }
}

/// A clip of the locomotion node fading out: its weight, falling at
/// `rate` a second.
#[derive(Clone, Copy, Debug)]
struct Leaving {
    playing: Playing,
    weight: f32,
    rate: f32,
}

/// Everything playing at once, before any action change's blend.
#[derive(Clone, Debug, Default)]
struct Live {
    current: Option<Playing>,
    /// The weight of the locomotion node's `current` clip, rising at
    /// `rate` a second.
    weight: f32,
    rate: f32,
    /// The node's other clips still fading out.
    leaving: Vec<Leaving>,
    upper: Option<Upper>,
    /// Looped clips over the upper body still fading out.
    uppers_leaving: Vec<Upper>,
}

impl Live {
    fn pose(
        &self,
        skeleton: &Skeleton,
        clips: &[BoundClip],
        from_start: bool,
        with_upper: bool,
    ) -> Pose {
        let Some(mut pose) = self
            .current
            .and_then(|c| c.pose(skeleton, clips, from_start))
        else {
            return skeleton.rest_pose();
        };
        let others: Vec<(Pose, f32)> = self
            .leaving
            .iter()
            .filter_map(|l| Some((l.playing.pose(skeleton, clips, from_start)?, l.weight)))
            .collect();
        if !others.is_empty() {
            let mut parts = vec![(&pose, self.weight)];
            parts.extend(others.iter().map(|(p, w)| (p, *w)));
            pose = mix(&parts);
        }
        if !with_upper {
            return pose;
        }
        let rest = skeleton.rest_pose();
        let mut layers = Vec::new();
        let mut base = 1.0;
        for u in self.upper.iter().chain(&self.uppers_leaving) {
            let Some(c) = clips.get(u.clip) else {
                continue;
            };
            let over = if u.once {
                c.sample(skeleton, u.time.min(c.info.duration))
            } else {
                c.sample_looped(skeleton, u.time)
            };
            // The 360's two-track blend: each bone by its partitions'
            // weights, the reference pose where neither drives it.
            layers.push((u.layers.blend(&pose, &over, &rest), u.weight));
            base -= u.weight;
        }
        match &mut layers[..] {
            [] => pose,
            [(only, w)] if *w >= 1.0 => std::mem::replace(only, Pose(Vec::new())),
            _ => {
                let mut parts = vec![(&pose, base.max(0.0))];
                parts.extend(layers.iter().map(|(p, w)| (p, *w)));
                mix(&parts)
            }
        }
    }
}

/// What was on screen as an action changed: what played, frozen, under
/// whatever was still fading then.
#[derive(Clone, Debug)]
struct Shown {
    live: Live,
    into: f32,
    held: f32,
    under: Option<Arc<Snapshot>>,
}

/// The pose on screen as an action changed, which the next one fades in
/// over (0x8280E548 copies the character's bones as they stand).
#[derive(Debug)]
struct Snapshot {
    from: Shown,
    /// Its pose whole, without the upper body's clip, and that with each
    /// clip at its start, each worked out when first asked for.
    poses: [OnceLock<Pose>; 3],
    /// How many snapshots lie under it.
    depth: usize,
}

/// The most snapshots kept one under another (a guard: the fades are far
/// shorter than it takes to pile this many up in play).
const DEEPEST: usize = 8;

impl Snapshot {
    fn new(mut from: Shown) -> Self {
        if from.held <= 0.0 || from.under.as_ref().is_some_and(|s| s.depth >= DEEPEST) {
            from.under = None;
        }
        let depth = from.under.as_ref().map_or(0, |s| s.depth + 1);
        Self {
            from,
            poses: Default::default(),
            depth,
        }
    }

    fn pose(
        &self,
        skeleton: &Skeleton,
        clips: &[BoundClip],
        from_start: bool,
        with_upper: bool,
    ) -> &Pose {
        let which = if with_upper {
            0
        } else {
            1 + usize::from(from_start)
        };
        self.poses[which].get_or_init(|| self.from.pose(skeleton, clips, from_start, with_upper))
    }
}

impl Shown {
    fn pose(
        &self,
        skeleton: &Skeleton,
        clips: &[BoundClip],
        from_start: bool,
        with_upper: bool,
    ) -> Pose {
        let pose = self.live.pose(skeleton, clips, from_start, with_upper);
        match &self.under {
            Some(s) if self.held > 0.0 => {
                let old = s.pose(skeleton, clips, from_start, with_upper);
                mix(&[(&pose, self.into), (old, self.held)])
            }
            _ => pose,
        }
    }
}

/// Plays a character's clips as the 360's animation driver blends them
/// (0x82420A00, 0x8241F878; see [`blend`]):
///
/// - The **locomotion node**'s clips ([`play_gait`](Self::play_gait),
///   [`play_standing`](Self::play_standing)) each have a weight of their
///   own, moving at `1 / `[`blend::GAIT`] a second from wherever it is, up
///   for the one picked and down for the others, so a gait picked while
///   the last still fades in changes the pose no more suddenly than any
///   other.
/// - An **action** (any other clip, and one played once over the upper
///   body) fades in over the pose on screen as it started, held still
///   ([`Snapshot`]), each weight moving at `1 / `[`blend::time`] a second.
/// - The weights are summed and divided out bone by bone (0x827F9C28).
#[derive(Clone, Debug)]
pub struct Animator {
    live: Live,
    /// The action's (or the node's) weight over the snapshot, 0 to 1,
    /// rising at `into_rate` a second.
    into: f32,
    into_rate: f32,
    /// The snapshot's weights and the rates they fall at, one for each
    /// action change still fading (they all show the latest, as the 360's
    /// share one buffer).
    held: Vec<(f32, f32)>,
    snapshot: Option<Arc<Snapshot>>,
    /// The state last shown, kept from the first change since.
    shown: Option<Box<Shown>>,
    /// An action began since the last [`advance`](Self::advance).
    began: bool,
    fade_time: f32,
    /// [`holds`](Self::holds).
    holds: u32,
    /// The action (its name hash) the playing clip stands for, which the
    /// next blend time depends on ([`blend::time`]).
    action: Option<u32>,
    /// A blend time a script gave the next action change, used once.
    next_blend: Option<f32>,
    /// The stance whose locomotion node plays ([`stance`](Self::stance)).
    stance: u32,
    /// A new stance's node starts with the next gait.
    new_node: bool,
    /// How far through its stride the last gait was, 0 to 1: the next
    /// gait starts there (the node keeps it, 0x82808018).
    stride: f32,
    /// The standing clip last played and how far in it was left: the node
    /// goes on from there.
    stood: Option<(usize, f32)>,
    /// Gait changes back to the clip it was still fading from (an A-B-A
    /// loop), since [`take_bounces`](Animator::take_bounces) last asked.
    bounces: u32,
}

impl Default for Animator {
    fn default() -> Self {
        Self {
            live: Live::default(),
            into: 1.0,
            into_rate: 0.0,
            held: Vec::new(),
            snapshot: None,
            shown: None,
            began: false,
            fade_time: blend::DEFAULT,
            holds: 0,
            action: None,
            next_blend: None,
            stance: 0,
            new_node: false,
            stride: 0.0,
            stood: None,
            bounces: 0,
        }
    }
}

/// The most action changes fading at once: a fourth takes no snapshot
/// (0x82421C80 asks the snapshot node whether it has over three users, its
/// maker among them, 0x827FC228).
const FADES: usize = 3;

impl Animator {
    /// Switches to clip `index`, looped (no-op if it is already playing),
    /// fading from the current one: locomotion, in the `Idle` action.
    pub fn play(&mut self, index: usize) {
        self.start(index, false, blend::action::IDLE);
    }

    /// Plays clip `index` once from the start and holds its last frame
    /// (a reaction, a pickup), fading from the current one as into an
    /// action with no special blend.
    pub fn play_once(&mut self, index: usize) {
        self.start(index, true, blend::action::UNNAMED);
    }

    /// The action (its name hash) the playing clip stands for, if any.
    pub fn action(&self) -> Option<u32> {
        self.action
    }

    /// Plays clip `index` for the original action `action` (its name
    /// hash, [`blend::action`]), looped or `once`, fading for as long as
    /// the original does between the two actions ([`blend::time`]).
    pub fn play_action(&mut self, index: usize, once: bool, action: u32) {
        self.start(index, once, action);
    }

    /// As [`play_action`](Self::play_action) once, from the clip's start
    /// even if it is the one playing: the action begun again.
    pub fn replay_action(&mut self, index: usize, action: u32) {
        self.begin(index, true, action);
    }

    /// Whose locomotion node plays, by the stance's name hash: another
    /// stance's is a new node, its first gait faded in over the pose on
    /// screen as an action is, over [`blend::DEFAULT`] (0x8241F878).
    pub fn stance(&mut self, stance: u32) {
        if self.stance != stance {
            self.stance = stance;
            self.new_node = true;
        }
    }

    /// Plays clip `index`, `length` seconds long, looped as a moving gait
    /// of the locomotion node, in the `Idle` action: from another of the
    /// node's clips it fades over [`blend::GAIT`] and starts at the same
    /// point of its stride, and the gaits keep in step while they blend;
    /// from an action it fades as [`play`](Self::play) does. See
    /// [`blend`]'s locomotion.
    pub fn play_gait(&mut self, index: usize, length: f32) {
        self.node_clip(index, GaitKind::Moving(length), false, blend::GAIT);
    }

    /// Plays clip `index` looped as one of the locomotion node's standing
    /// mode's: faded as a gait, but on its own clock, going on from where
    /// it was left (entering the mode, 0x82809B98, sets no clip's time).
    pub fn play_standing(&mut self, index: usize) {
        self.node_clip(index, GaitKind::Standing, false, blend::GAIT);
    }

    /// Plays clip `index` once from its start as the standing mode's turn
    /// round on the spot, faded in over [`blend::TURN`] (0x82809D60, into
    /// its states 1 and 2).
    pub fn play_turn(&mut self, index: usize) {
        self.node_clip(index, GaitKind::Standing, true, blend::TURN);
    }

    fn node_clip(&mut self, index: usize, kind: GaitKind, once: bool, over: f32) {
        if let Some(c) = self.live.current.as_mut()
            && c.clip == index
            && !(c.once || once)
            && !self.new_node
        {
            c.gait = Some(kind);
            return;
        }
        let from_gait = self.live.current.is_some_and(|c| c.gait.is_some())
            && self.action == Some(blend::action::IDLE)
            && !self.new_node;
        match self.live.current {
            Some(c) if c.gait == Some(GaitKind::Standing) && !c.once => {
                self.stood = Some((c.clip, c.time));
            }
            Some(c) => self.stride = c.phase().unwrap_or(self.stride),
            None => {}
        }
        if std::mem::take(&mut self.new_node) {
            (self.stride, self.stood) = (0.0, None);
        }
        let time = match kind {
            GaitKind::Moving(length) => self.stride * length,
            GaitKind::Standing if once => 0.0,
            GaitKind::Standing => self.stood.filter(|s| s.0 == index).map_or(0.0, |s| s.1),
        };
        if !from_gait {
            self.begin(index, once, blend::action::IDLE);
            if let Some(c) = self.live.current.as_mut() {
                (c.gait, c.time) = (Some(kind), time);
            }
            return;
        }
        self.touch();
        self.fade_time = over;
        // For play checks: gait changes, and the stride they carry over.
        eprintln!(
            "anim: gait {} -> {index} over {over:.2} s at stride {:.2}",
            self.live.current.map_or(0, |c| c.clip),
            self.stride
        );
        let (live, rate) = (&mut self.live, 1.0 / over);
        // One still fading out turns round from the weight it has.
        let back = live.leaving.iter().position(|l| l.playing.clip == index);
        let weight = back.map_or(0.0, |i| live.leaving.remove(i).weight);
        self.bounces += u32::from(back.is_some());
        if let Some(playing) = live.current.take() {
            live.leaving.push(Leaving {
                playing,
                weight: live.weight,
                rate,
            });
        }
        live.current = Some(Playing {
            clip: index,
            time,
            once,
            gait: Some(kind),
        });
        (live.weight, live.rate) = (weight, rate);
    }

    /// How many times the gait went back to a clip still fading out since
    /// the last call: each is an A-B-A loop, a change undone before its
    /// blend was through. For play checks.
    pub fn take_bounces(&mut self) -> u32 {
        std::mem::take(&mut self.bounces)
    }

    /// Makes the next clip change fade over `seconds` instead of the
    /// original's time between the two actions, once (the original's
    /// script override; see [`blend`]).
    pub fn override_next_blend(&mut self, seconds: f32) {
        self.next_blend = Some(seconds);
    }

    /// The fade time of the last clip change, seconds (0 for a snap).
    pub fn fade_time(&self) -> f32 {
        self.fade_time
    }

    fn start(&mut self, clip: usize, once: bool, action: u32) {
        if self
            .live
            .current
            .is_none_or(|c| c.clip != clip || c.once != once)
        {
            self.begin(clip, once, action);
        }
    }

    fn begin(&mut self, clip: usize, once: bool, action: u32) {
        let previous = self.live.current.and(self.action);
        let fade_time = self
            .next_blend
            .take()
            .filter(|t| *t >= 0.0)
            .unwrap_or_else(|| blend::time(previous, action));
        // The changes the original blends specially, for play checks.
        if fade_time != blend::DEFAULT && previous.is_some() {
            eprintln!(
                "anim: blend {:08x} -> {action:08x} over {fade_time:.4} s (clip {clip})",
                previous.unwrap_or_default(),
            );
        }
        self.touch();
        self.action = Some(action);
        let fresh = self.live.current.is_none();
        self.live.current = Some(Playing {
            clip,
            time: 0.0,
            once,
            gait: None,
        });
        self.live.weight = 1.0;
        self.live.leaving.clear();
        self.hold(if fresh { 0.0 } else { fade_time });
        self.fade_time = fade_time;
    }

    /// Keeps the state last shown, before the first change to it.
    fn touch(&mut self) {
        if self.shown.is_none() {
            self.shown = Some(Box::new(Shown {
                live: self.live.clone(),
                into: self.into,
                held: self.held_weight(),
                under: self.snapshot.clone(),
            }));
        }
    }

    fn held_weight(&self) -> f32 {
        self.held.iter().map(|(w, _)| w).sum()
    }

    /// An action change: what plays now fades in over `seconds` against
    /// the pose last shown.
    fn hold(&mut self, seconds: f32) {
        let Some(shown) = &self.shown else { return };
        self.holds = self.holds.wrapping_add(1);
        if shown.live.current.is_none() {
            (self.into, self.snapshot) = (1.0, None);
            self.held.clear();
            return;
        }
        // A second change before the next picture: one fade, the last's.
        if std::mem::replace(&mut self.began, true) && !self.held.is_empty() {
            self.held.pop();
        }
        if self.held.len() < FADES {
            self.snapshot = Some(Arc::new(Snapshot::new((**shown).clone())));
            if seconds >= blend::INSTANT {
                self.held.push((1.0, 1.0 / seconds));
            }
        }
        (self.into, self.into_rate) = if seconds < blend::INSTANT {
            (1.0, 0.0)
        } else {
            (0.0, 1.0 / seconds)
        };
    }

    /// A count that goes up with each fade over a snapshot (an action's, a
    /// new node's), and each such change that snaps: whoever lays more
    /// over the pose asks whether one began ([`crate::screen_fade`]).
    pub fn holds(&self) -> u32 {
        self.holds
    }

    /// The clip playing and how far in it is, seconds.
    pub fn current(&self) -> Option<(usize, f32)> {
        self.live.current.map(|c| (c.clip, c.time))
    }

    /// The clip the upper body plays over the rest, if any.
    pub fn upper(&self) -> Option<usize> {
        self.live.upper.as_ref().map(|u| u.clip)
    }

    /// Plays clip `index` looped over whatever plays, laid on by `layers`
    /// (the action's and the locomotion's partitions); `None` stops.
    pub fn set_upper(&mut self, clip: Option<(usize, Arc<Layering>)>) {
        let now = self.live.upper.as_ref();
        match clip {
            Some((c, _)) if now.is_some_and(|u| u.clip == c && !u.once) => {}
            None if now.is_none() => {}
            _ => {
                self.touch();
                self.live.upper = clip.map(|(clip, layers)| Upper {
                    clip,
                    time: 0.0,
                    layers,
                    once: false,
                    weight: 1.0,
                });
            }
        }
    }

    /// Plays clip `clip` laid on by `layers` over whatever plays, `time`
    /// seconds in, holding its last frame past its end: a throw on the
    /// run, timed by the one throwing (until the next
    /// [`set_upper`](Self::set_upper)).
    pub fn upper_at(&mut self, clip: usize, layers: Arc<Layering>, time: f32) {
        self.touch();
        self.live.upper = Some(Upper {
            clip,
            time,
            layers,
            once: true,
            weight: 1.0,
        });
    }

    /// Starts the clip playing again from its beginning, keeping the fade
    /// it is in (the locomotion node's second idle and fidget start from
    /// 0 as they fade in, where a gait starts in step with the last).
    pub fn restart(&mut self) {
        if let Some(c) = &mut self.live.current {
            c.time = 0.0;
        }
    }

    /// Jumps the clip playing to `time` seconds in, done fading (for
    /// pictures of a moment of a clip).
    pub fn seek(&mut self, time: f32) {
        if let Some(c) = &mut self.live.current {
            c.time = time;
        }
        self.live.weight = 1.0;
        self.live.leaving.clear();
        self.live.uppers_leaving.clear();
        self.held.clear();
        self.snapshot = None;
        self.into = 1.0;
    }

    /// The events met in the next `dt` seconds of play, as (clip, event)
    /// indices (ask before [`advance`](Self::advance) with the same `dt`):
    /// the playing clip's, each time round for a looped one, and those of
    /// a clip played once over the upper body (a throw). A clip faded
    /// from is no longer heard.
    pub fn events_ahead(&self, dt: f32, clips: &[BoundClip], out: &mut Vec<(usize, usize)>) {
        self.events_ahead_at(dt, 1.0, clips, out);
    }

    /// [`events_ahead`](Self::events_ahead) of an
    /// [`advance_at`](Self::advance_at) with the same `dt` and `rate`.
    pub fn events_ahead_at(
        &self,
        dt: f32,
        rate: f32,
        clips: &[BoundClip],
        out: &mut Vec<(usize, usize)>,
    ) {
        let mut take = |clip: usize, time: f32, dt: f32, looped: bool| {
            let Some(c) = clips.get(clip) else {
                return;
            };
            let times: Vec<f32> = c.clip.events.iter().map(|e| e.time).collect();
            for i in collect_events(&times, c.info.duration, time, dt, looped) {
                out.push((clip, i));
            }
        };
        if let Some(c) = self.live.current {
            take(c.clip, c.time, dt * rate, !c.once);
        }
        if let Some(u) = self.live.upper.as_ref().filter(|u| u.once) {
            take(u.clip, u.time, dt, false);
        }
    }

    /// Whether the clip playing ends within the next `dt` seconds: one
    /// played once reaching its end (`AnimSampler_WillEnd` 0x8280F5D0).
    /// The driver posts `Complete` then (0x82420A00); a looped clip never
    /// completes. Ask before [`advance`](Self::advance) with the same `dt`.
    pub fn completes_within(&self, dt: f32, clips: &[BoundClip]) -> bool {
        self.live.current.is_some_and(|c| {
            clips
                .get(c.clip)
                .is_some_and(|b| completes(c.once, c.time, b.info.duration, dt))
        })
    }

    /// Moves everything on by `dt` seconds.
    pub fn advance(&mut self, dt: f32) {
        self.advance_at(dt, 1.0);
    }

    /// Moves everything on by `dt` seconds, the clips at `rate` times
    /// their speed: the fades, and a clip played once over the upper
    /// body, keep to the clock (the 360 scales a gait's own step alone,
    /// 0x82808468).
    pub fn advance_at(&mut self, dt: f32, rate: f32) {
        self.settle_upper();
        (self.shown, self.began) = (None, false);
        let (play, live) = (dt * rate, &mut self.live);
        for u in live.upper.iter_mut().chain(&mut live.uppers_leaving) {
            u.time += if u.once { dt } else { play };
        }
        if let Some(c) = &mut live.current {
            c.time += play;
        }
        // The gaits keep in step: the others are set to the point of
        // their stride the one playing is at (0x82808468). Standing, they
        // wait where they were.
        if let Some(p) = live.current.and_then(|c| c.phase()) {
            self.stride = p;
            for l in &mut live.leaving {
                if let Some(GaitKind::Moving(length)) = l.playing.gait {
                    l.playing.time = p * length;
                }
            }
        }
        live.weight = (live.weight + dt * live.rate).min(1.0);
        live.leaving.retain_mut(|l| {
            l.weight -= dt * l.rate;
            l.weight > 1e-4
        });
        let step = dt / blend::LAYER;
        if let Some(u) = live.upper.as_mut().filter(|u| !u.once) {
            u.weight = (u.weight + step).min(1.0);
        }
        live.uppers_leaving.retain_mut(|u| {
            u.weight -= step;
            u.weight > 0.0
        });
        self.into = (self.into + dt * self.into_rate).min(1.0);
        self.held.retain_mut(|(w, rate)| {
            *w -= dt * *rate;
            *w > 1e-4
        });
        if self.held.is_empty() {
            self.snapshot = None;
        }
    }

    /// What became of the upper body's clip since the last picture: an
    /// action's coming or going is an action change, and the locomotion
    /// node's own fades in and out.
    fn settle_upper(&mut self) {
        let Some(shown) = &self.shown else { return };
        let before = shown.live.upper.clone();
        let same = match (&before, &self.live.upper) {
            (None, None) => true,
            (Some(a), Some(b)) => a.is(b),
            _ => false,
        };
        if same {
            // Put back within the step: it goes on as it was.
            if let (Some(a), Some(b)) = (before, &mut self.live.upper)
                && !b.once
            {
                *b = a;
            }
            return;
        }
        let action = |u: &Option<Upper>| u.as_ref().is_some_and(|u| u.once);
        if self.began || shown.live.current.is_none() {
            self.live.uppers_leaving.clear();
        } else if action(&before) || action(&self.live.upper) {
            self.live.uppers_leaving.clear();
            self.fade_time = blend::DEFAULT;
            self.hold(blend::DEFAULT);
        } else {
            if let Some(u) = &mut self.live.upper {
                let back = self.live.uppers_leaving.iter().position(|l| l.is(u));
                u.weight = back.map_or(0.0, |i| self.live.uppers_leaving.remove(i).weight);
            }
            self.live.uppers_leaving.extend(before);
        }
    }

    /// The blended pose, root pinned.
    pub fn pose(&self, skeleton: &Skeleton, clips: &[BoundClip]) -> Pose {
        self.mixed(skeleton, clips, false, true)
    }

    /// The gait's pose alone (the clip playing, blended from the ones
    /// before), without the clip over the upper body, root pinned. With
    /// `from_start`, each clip at its start, blended alike: the 360's aim
    /// reference (`AimReferenceNodes`, 0x82802B10), the aim movement's
    /// clips bound again (0x82804AE8) and never moved on from their start
    /// (the movement's steps, 0x82808468 and 0x82809D60, time the
    /// movement's nodes and only the two shuffles' references).
    pub fn gait_pose(&self, skeleton: &Skeleton, clips: &[BoundClip], from_start: bool) -> Pose {
        self.mixed(skeleton, clips, from_start, false)
    }

    /// As [`pose`](Self::pose) and [`gait_pose`](Self::gait_pose), the
    /// snapshots it is fading from left out: for a fade from the drawn
    /// pose, which has them in it ([`crate::screen_fade`]).
    pub fn live_pose(&self, skeleton: &Skeleton, clips: &[BoundClip]) -> Pose {
        self.live.pose(skeleton, clips, false, true)
    }

    /// See [`live_pose`](Self::live_pose).
    pub fn live_gait_pose(
        &self,
        skeleton: &Skeleton,
        clips: &[BoundClip],
        from_start: bool,
    ) -> Pose {
        self.live.pose(skeleton, clips, from_start, false)
    }

    fn mixed(
        &self,
        skeleton: &Skeleton,
        clips: &[BoundClip],
        from_start: bool,
        with_upper: bool,
    ) -> Pose {
        let pose = self.live.pose(skeleton, clips, from_start, with_upper);
        match &self.snapshot {
            Some(s) if !self.held.is_empty() => {
                let old = s.pose(skeleton, clips, from_start, with_upper);
                mix(&[(&pose, self.into), (old, self.held_weight())])
            }
            _ => pose,
        }
    }
}

/// Whether a clip `duration` long, `time` in, ends in the next `dt`
/// seconds: only one played `once`, and only the step that reaches its end.
fn completes(once: bool, time: f32, duration: f32, dt: f32) -> bool {
    once && time < duration && time + dt >= duration
}

/// The most events a clip player posts in one step (0x8240EE60).
pub const EVENTS_PER_STEP: usize = 16;

/// The events (indices into `times`) a clip `duration` long posts in the
/// `dt` seconds of play from `from` (`Anim_CollectEvents` 0x8240EE60):
/// those with `from <= time < from + dt`, the window wrapped into a looped
/// clip and running on into its next lap; a looped clip stepped a whole
/// lap or more posts each event once. At most [`EVENTS_PER_STEP`].
pub fn collect_events(
    times: &[f32],
    duration: f32,
    from: f32,
    dt: f32,
    looped: bool,
) -> Vec<usize> {
    let all = looped && duration > 1e-3 && dt >= duration;
    times
        .iter()
        .enumerate()
        .filter(|&(_, &at)| dt > 0.0 && (all || passes(at, duration, from, dt, looped)))
        .map(|(i, _)| i)
        .take(EVENTS_PER_STEP)
        .collect()
}

/// Whether an event `at` seconds into a clip `duration` long falls in the
/// `dt` seconds of play from `from`: in any round of a looped clip.
fn passes(at: f32, duration: f32, from: f32, dt: f32, looped: bool) -> bool {
    if dt <= 0.0 {
        return false;
    }
    if !looped || duration <= 1e-3 {
        return from <= at && at < from + dt;
    }
    let at = at.rem_euclid(duration);
    // The first time it comes round at or after `from`.
    let next = at + ((from - at) / duration).ceil() * duration;
    next < from + dt
}

#[cfg(test)]
mod tests {

    // The handoff's measure: an event at 0.5 s of a 1 s looped clip fires
    // in the step from 0.5 (not the one ending there), and again a lap on.
    #[test]
    fn an_event_fires_from_its_time_and_again_next_lap() {
        let e = [0.5f32];
        assert!(collect_events(&e, 1.0, 0.4, 0.1, true).is_empty());
        assert_eq!(collect_events(&e, 1.0, 0.5, 0.1, true), [0]);
        assert_eq!(collect_events(&e, 1.0, 1.5, 0.1, true), [0]);
        // At most sixteen a step, each once for a whole lap.
        let many: Vec<f32> = (0..20).map(|k| k as f32 * 0.04).collect();
        assert_eq!(
            collect_events(&many, 1.0, 0.0, 2.5, true).len(),
            EVENTS_PER_STEP
        );
        // Not looped: nothing past its end.
        assert!(collect_events(&e, 1.0, 1.2, 0.5, false).is_empty());
    }

    #[test]
    fn a_clip_played_once_completes_at_its_end_and_a_looped_one_never() {
        assert!(!completes(true, 0.0, 1.0, 0.5));
        assert!(completes(true, 0.5, 1.0, 0.5));
        assert!(!completes(true, 1.0, 1.0, 0.5), "once only");
        assert!(!completes(false, 0.9, 1.0, 0.5), "a looped clip never");
    }

    use super::*;

    #[test]
    fn events_are_met_once_each_time_round() {
        // A 1 s clip with an event at 0 and one at 0.5, played in ticks
        // (time adding up as the animator's does).
        let ticks = |looped: bool, at: f32| {
            let (mut t, mut met) = (0.0f32, 0);
            for _ in 0..260 {
                met += usize::from(passes(at, 1.0, t, 0.01, looped));
                t += 0.01;
            }
            met
        };
        // 2.6 s: round three times looped, once played once.
        assert_eq!(ticks(true, 0.0), 3);
        assert_eq!(ticks(true, 0.5), 3);
        assert_eq!(ticks(false, 0.5), 1);
        // A tick longer than the clip still meets it, once.
        assert!(passes(0.5, 1.0, 0.7, 1.5, true));
        assert!(!passes(0.5, 1.0, 0.0, 0.0, true));
        // An event just past the end comes at the start of the next round.
        assert!(passes(1.02, 1.0, 1.01, 0.02, true));
    }

    fn skeleton() -> Skeleton {
        // root -> hips (1 m up) -> spine (0.5 m up)
        let local = |y: f32| Local {
            translation: Vec3::new(0.0, y, 0.0),
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        };
        Skeleton {
            name_hashes: vec![10, 11, 12],
            parents: vec![None, Some(0), Some(1)],
            rest: vec![local(0.0), local(1.0), local(0.5)],
            inverse_bind: vec![
                Mat4::IDENTITY,
                Mat4::from_translation(Vec3::new(0.0, -1.0, 0.0)),
                Mat4::from_translation(Vec3::new(0.0, -1.5, 0.0)),
            ],
        }
    }

    #[test]
    fn a_layer_adds_the_motion_from_its_reference() {
        let at = |y: f32, turn: f32| Local {
            translation: Vec3::new(0.0, y, 0.0),
            rotation: Quat::from_rotation_x(turn),
            scale: Vec3::ONE,
        };
        let base = at(0.5, 0.3);
        let (reference, moved) = (at(1.0, 0.1), at(0.9, 0.25));
        // No motion: the base kept, whatever the weight.
        let same = base.layered(&reference, &reference, 1.0);
        assert!(same.rotation.abs_diff_eq(base.rotation, 1e-6));
        assert!(same.translation.abs_diff_eq(base.translation, 1e-6));
        // Over the reference itself, all of it gives the moved pose.
        let full = reference.layered(&moved, &reference, 1.0);
        assert!(full.rotation.abs_diff_eq(moved.rotation, 1e-5));
        assert!(full.translation.abs_diff_eq(moved.translation, 1e-5));
        // Half of it turns the base half the motion's turn (0.15).
        let half = base.layered(&moved, &reference, 0.5);
        assert!((half.rotation.angle_between(base.rotation) - 0.075).abs() < 1e-4);
        assert!(
            base.layered(&moved, &reference, 0.0)
                .rotation
                .abs_diff_eq(base.rotation, 1e-6)
        );
    }

    #[test]
    fn rest_pose_skins_to_identity() {
        let s = skeleton();
        let models = s.model_matrices(&s.rest_pose());
        assert!((models[2].w_axis.y - 1.5).abs() < 1e-6);
        assert_eq!(s.pelvis(), Some(1));
        for m in s.skin_matrices(&s.rest_pose()) {
            assert!(m.abs_diff_eq(Mat4::IDENTITY, 1e-6), "{m}");
        }
    }

    #[test]
    fn blends_and_pins_the_root() {
        let s = skeleton();
        let mut a = s.rest_pose();
        let mut b = s.rest_pose();
        b.0[0].translation = Vec3::new(2.0, 0.0, 4.0);
        a.blend(&b, 0.5);
        assert_eq!(a.0[0].translation, Vec3::new(1.0, 0.0, 2.0));
        a.strip_root_motion(0, Vec2::ZERO);
        assert_eq!(a.0[0].translation, Vec3::ZERO);
    }

    /// A briefing's clip carries its camera on a bone of its own: placed
    /// off to the side and over the hips, it must not be taken for them
    /// (that put the camera over her feet, and her off to the side).
    #[test]
    fn a_camera_bone_over_the_hips_is_not_pinned_for_them() {
        let mut s = skeleton();
        s.name_hashes.push(13);
        s.parents.push(Some(0));
        s.rest.push(s.rest[0]);
        s.inverse_bind.push(Mat4::IDENTITY);
        let at = |x: f32, y: f32, z: f32| {
            let mut t = m2_assets::Transform::default();
            (t.translation.x, t.translation.y, t.translation.z) = (x, y, z);
            t
        };
        // The hips 0.1 m off the root, the camera 3 m to the side of it.
        let frame = vec![at(0.1, 1.0, 0.0), at(3.0, 1.6, -2.0)];
        let clip = Clip::from_frames(1.0, vec![11, 13], &[frame.clone(), frame]);
        let clip = BoundClip::bind(1, clip, &s).expect("binds");
        let mut pose = clip.sample(&s, 0.0);
        pose.strip_root_motion(s.root(), clip.info.pin);
        let models = s.model_matrices(&pose);
        let (hips, camera) = (models[1].w_axis.truncate(), models[3].w_axis.truncate());
        assert!(hips.distance(Vec3::new(0.0, 1.0, 0.0)) < 1e-5, "{hips}");
        assert!(
            camera.distance(Vec3::new(2.9, 1.6, -2.0)) < 1e-5,
            "{camera}"
        );
        assert_eq!(clip.info.hips, 1.0);
    }

    /// Clips that hold the spine turned by each of `turns`, 1 s long.
    fn held_turns(turns: &[f32]) -> Vec<BoundClip> {
        let s = skeleton();
        let clip = |(i, turn): (usize, &f32)| {
            let mut t = m2_assets::Transform::default();
            t.translation.y = 0.5;
            (t.rotation.x, t.rotation.w) = (turn * 0.5).sin_cos();
            let clip = Clip::from_frames(1.0, vec![12], &[vec![t], vec![t]]);
            BoundClip::bind(i as u32, clip, &s).expect("binds")
        };
        turns.iter().enumerate().map(clip).collect()
    }

    /// How far the spine is turned on screen.
    fn turned(anim: &Animator, clips: &[BoundClip]) -> f32 {
        let q = anim.pose(&skeleton(), clips).0[2].rotation;
        2.0 * q.x.atan2(q.w)
    }

    #[test]
    fn animator_fades_between_clips() {
        let clips = held_turns(&[0.0, 0.4]);
        let mut anim = Animator::default();
        anim.play(0);
        assert_eq!((anim.into, turned(&anim, &clips)), (1.0, 0.0));
        anim.advance(0.01);
        anim.play(1);
        // Nothing moves as it starts; the original's 0.2 s, linear.
        assert_eq!((anim.into, turned(&anim, &clips)), (0.0, 0.0));
        assert_eq!(anim.fade_time(), 0.2);
        anim.advance(0.1);
        assert!((anim.into - 0.5).abs() < 1e-6);
        assert!((turned(&anim, &clips) - 0.2).abs() < 1e-3);
        anim.advance(0.11);
        assert!(anim.held.is_empty());
        assert!((turned(&anim, &clips) - 0.4).abs() < 1e-5);
        // Without clips the rest pose comes back.
        assert_eq!(anim.pose(&skeleton(), &[]), skeleton().rest_pose());
    }

    // Whatever changes, and however soon after the last change, the pose
    // goes on from the one on screen: no bone turns faster than the
    // steepest fade. (Up to three actions fade at once: a fourth takes no
    // snapshot, [`FADES`].)
    #[test]
    fn no_change_makes_the_pose_jump() {
        let clips = held_turns(&[0.0, 0.3, 0.6, 0.9, -0.4, 0.5]);
        let mut anim = Animator::default();
        anim.play_standing(0);
        let dt = 1.0 / 60.0;
        let mut last = 0.0;
        // From standing she is through a walk and a jog to a sprint within
        // 0.05 s; then stops, goes again, swings, and swings once more.
        type Change = fn(&mut Animator);
        let changes: [(usize, Change); 9] = [
            (10, |a| a.play_gait(1, 1.0)),
            (11, |a| a.play_gait(2, 1.0)),
            (13, |a| a.play_gait(3, 1.0)),
            (20, |a| a.replay_action(4, blend::action::RUN_STOP)),
            (24, |a| a.play_gait(2, 1.0)),
            (29, |a| a.play_once(5)),
            (37, |a| a.replay_action(5, blend::action::UNNAMED)),
            (42, |a| a.play_turn(1)),
            (44, |a| a.play_standing(0)),
        ];
        for frame in 0..80 {
            for (_, change) in changes.iter().filter(|c| c.0 == frame) {
                change(&mut anim);
            }
            assert!((turned(&anim, &clips) - last).abs() < 1e-4, "at {frame}");
            anim.advance(dt);
            let now = turned(&anim, &clips);
            assert!((now - last).abs() < 1.5 * dt / 0.1, "{last} to {now}");
            last = now;
        }
        assert!(last.abs() < 1e-5, "{last}");
    }

    #[test]
    fn the_upper_body_fades_in_and_out() {
        let clips = held_turns(&[0.0, 0.4]);
        let all = Arc::new(Layering::from_mask(&[true; 3]));
        let mut anim = Animator::default();
        anim.play(0);
        anim.advance(0.1);
        for once in [false, true] {
            // A looped one is the locomotion node's layer; one played once
            // an action's. Both take 0.2 s in and out.
            for i in 1..=4 {
                if once {
                    anim.upper_at(1, all.clone(), 0.05 * i as f32);
                } else {
                    anim.set_upper(Some((1, all.clone())));
                }
                anim.advance(0.05);
                let t = turned(&anim, &clips);
                assert!((t - 0.1 * i as f32).abs() < 2e-3, "{once} {i} {t}");
            }
            anim.advance(0.01);
            for i in 1..=4 {
                anim.set_upper(None);
                anim.advance(0.05);
                let t = turned(&anim, &clips);
                assert!((t - 0.4 + 0.1 * i as f32).abs() < 2e-3, "{once} {i} {t}");
            }
            anim.advance(0.01);
        }
        // Taken off and put back within a step, as the hero's update does.
        anim.set_upper(Some((1, all.clone())));
        anim.advance(0.5);
        anim.set_upper(None);
        anim.set_upper(Some((1, all)));
        anim.advance(0.01);
        assert_eq!(anim.live.upper.as_ref().map(|u| u.weight), Some(1.0));
        assert!((anim.live.upper.as_ref().unwrap().time - 0.51).abs() < 1e-5);
    }

    #[test]
    fn a_new_stance_fades_in_over_the_pose_on_screen() {
        use crate::blend::stance::*;
        let mut anim = Animator::default();
        anim.stance(UPRIGHT);
        anim.play_gait(0, 1.0);
        anim.advance(1.0);
        // The same stance's gait takes 0.3 s, another's 0.2 s.
        anim.stance(UPRIGHT);
        anim.play_gait(1, 1.0);
        assert_eq!((anim.fade_time(), anim.held.len()), (blend::GAIT, 0));
        anim.stance(CROUCHED);
        anim.play_gait(2, 1.0);
        assert_eq!((anim.fade_time(), anim.held.len()), (blend::DEFAULT, 1));
    }

    #[test]
    fn fades_keep_to_the_clock_whatever_the_clips_rate() {
        let mut anim = Animator::default();
        anim.play(0);
        anim.advance(0.01);
        anim.play(1);
        anim.advance_at(0.1, 2.0);
        assert!((anim.into - 0.5).abs() < 1e-6);
        assert_eq!(anim.current(), Some((1, 0.2)));
    }

    #[test]
    fn animator_blends_by_action() {
        use crate::blend::action::*;
        let mut anim = Animator::default();
        // The first clip snaps in.
        anim.play_action(0, false, IDLE);
        assert_eq!((anim.into, anim.fade_time()), (1.0, 0.0));
        // A one-shot fades as long as a loop (the beta's was 0.1 s).
        anim.advance(0.01);
        anim.play_once(1);
        assert_eq!((anim.into, anim.fade_time()), (0.0, 0.2));
        // A jump snaps in, over whatever still fades.
        anim.advance(1.0);
        anim.play_action(2, true, JUMP);
        assert_eq!(anim.into, 1.0);
        assert!(anim.held.is_empty());
        // So does the landing, and Idle then settles in quickly.
        anim.advance(0.01);
        anim.play_action(3, true, JUMP_LAND_MOVING);
        assert_eq!(anim.into, 1.0);
        anim.advance(0.01);
        anim.play(0);
        assert_eq!((anim.into, anim.fade_time()), (0.0, crate::blend::QUICK));
        anim.advance(crate::blend::QUICK / 2.0);
        assert!((anim.into - 0.5).abs() < 1e-4);
        // A stagger blends quickly too.
        anim.play_action(4, true, STAGGER_SHORT);
        assert_eq!(anim.fade_time(), crate::blend::QUICK);
        // Advancing a snap stays done.
        anim.play_action(5, true, GETUP);
        anim.advance(0.01);
        assert_eq!(anim.into, 1.0);
    }

    #[test]
    fn a_script_overrides_the_next_blend_once() {
        let mut anim = Animator::default();
        anim.play(0);
        anim.override_next_blend(0.5);
        anim.play_once(1);
        assert_eq!(anim.fade_time(), 0.5);
        anim.play(0);
        assert_eq!(anim.fade_time(), 0.2);
        // A negative time is "none", as the original's -1.
        anim.override_next_blend(-1.0);
        anim.play_once(1);
        assert_eq!(anim.fade_time(), 0.2);
    }

    #[test]
    fn the_upper_body_starts_above_the_pelvis() {
        // root 0 -> pelvis 1 -> {thigh 2 -> calf 10 -> foot 11, thigh 3 ->
        // calf 12 -> foot 13, spine 4 -> chest 5 -> {arm 6 -> hand 7,
        // arm 8 -> hand 9, neck 14 -> head 15}}; markers 16, 17 on the root.
        let parents = vec![
            None,
            Some(0),
            Some(1),
            Some(1),
            Some(1),
            Some(4),
            Some(5),
            Some(6),
            Some(5),
            Some(8),
            Some(2),
            Some(10),
            Some(3),
            Some(12),
            Some(5),
            Some(14),
            Some(0),
            Some(0),
        ];
        // Each node's height above its parent.
        let rise = [
            0.0, 1.0, -0.1, -0.1, 0.2, 0.3, 0.1, -0.3, 0.1, -0.3, -0.4, -0.4, -0.4, -0.4, 0.2, 0.1,
            0.0, 0.0,
        ];
        let skeleton = |parents: Vec<Option<usize>>, rise: &[f32]| {
            let n = parents.len();
            Skeleton {
                name_hashes: (0..n as u32).collect(),
                parents,
                rest: rise
                    .iter()
                    .map(|&y| Local::from_matrix(Mat4::from_translation(Vec3::Y * y)))
                    .collect(),
                inverse_bind: vec![Mat4::IDENTITY; n],
            }
        };
        let upper = |s: &Skeleton| {
            let mask = s.upper_body(7, 9).expect("an upper body");
            (0..s.len()).filter(|&i| mask[i]).collect::<Vec<_>>()
        };
        let s = skeleton(parents.clone(), &rise);
        assert_eq!(upper(&s), vec![4, 5, 6, 7, 8, 9, 14, 15]);
        let arm = |s: &Skeleton, hand: usize, other: usize| {
            let mask = s.arm(hand, other).expect("an arm");
            (0..mask.len()).filter(|&i| mask[i]).collect::<Vec<_>>()
        };
        let (a, b) = (arm(&s, 7, 9), arm(&s, 9, 7));
        assert!(a.contains(&7) && !a.contains(&9) && !b.contains(&7) && b.contains(&9));
        // Thighs on the spine instead (as some rigs have them): the upper
        // body starts at the chest.
        let mut biped = parents;
        biped[2] = Some(4);
        biped[3] = Some(4);
        let mut low = rise;
        low[2] = -0.3;
        low[3] = -0.3;
        let b = skeleton(biped, &low);
        assert_eq!(upper(&b), vec![5, 6, 7, 8, 9, 14, 15]);
        let mask = s.upper_body(7, 9).unwrap();
        let mask = Arc::new(Layering::from_mask(&mask));
        let mut anim = Animator::default();
        anim.set_upper(Some((3, mask.clone())));
        anim.advance(0.5);
        // Setting the same clip again keeps its place.
        anim.set_upper(Some((3, mask)));
        assert_eq!(anim.live.upper.as_ref().map(|u| u.time), Some(0.5));
        anim.set_upper(None);
        assert!(anim.upper().is_none());
    }

    #[test]
    fn gaits_keep_in_step_through_their_blend() {
        use crate::blend::{GAIT, QUICK, action::JUMP_LAND_MOVING};
        let mut anim = Animator::default();
        // A walk 1.2 s long, 0.3 s in: a quarter of its stride.
        anim.play_gait(0, 1.2);
        anim.advance(0.3);
        // Into the jog (0.8 s long): 0.3 s, starting a quarter in.
        anim.play_gait(1, 0.8);
        assert_eq!((anim.live.weight, anim.fade_time()), (0.0, GAIT));
        let (clip, t) = anim.current().unwrap();
        assert_eq!(clip, 1);
        assert!((t - 0.2).abs() < 1e-5, "{t}");
        // The walk follows the jog's stride while it fades out.
        anim.advance(0.16);
        let walk = anim.live.leaving[0];
        assert!((walk.playing.time - 0.54).abs() < 1e-4);
        assert!((anim.live.weight - 0.16 / GAIT).abs() < 1e-5);
        assert!((walk.weight - 1.0 + 0.16 / GAIT).abs() < 1e-5);
        anim.advance(0.15);
        assert!(anim.live.leaving.is_empty());
        // The same gait again changes nothing.
        anim.play_gait(1, 0.8);
        assert_eq!(anim.live.weight, 1.0);
        // From an action the action's blend holds, and the gait picks up
        // the stride it left.
        anim.play_action(5, true, JUMP_LAND_MOVING);
        anim.play_gait(0, 1.2);
        assert_eq!(anim.fade_time(), QUICK);
        let (_, t) = anim.current().unwrap();
        // The jog stopped 0.51 s in, 0.6375 of its stride.
        assert!((t - 0.6375 * 1.2).abs() < 1e-4, "{t}");
    }

    #[test]
    fn a_gait_change_undone_mid_blend_counts_as_a_bounce() {
        let mut anim = Animator::default();
        anim.play_gait(0, 1.0);
        anim.play_gait(1, 1.0);
        assert_eq!(anim.take_bounces(), 0);
        // Back to the walk before the fade to the jog is through.
        anim.advance(0.1);
        anim.play_gait(0, 1.0);
        anim.advance(0.05);
        anim.play_gait(1, 1.0);
        assert_eq!(anim.take_bounces(), 2);
        assert_eq!(anim.take_bounces(), 0);
        // Once the blend is through, going back is a change of its own.
        anim.advance(1.0);
        anim.play_gait(0, 1.0);
        assert_eq!(anim.take_bounces(), 0);
    }

    #[test]
    fn gaits_fall_in_their_bands() {
        assert!(Gait::Walk.band().1 <= Gait::Run.band().0);
        assert_eq!(Gait::Run.band().1, Gait::Sprint.band().0);
    }
}
