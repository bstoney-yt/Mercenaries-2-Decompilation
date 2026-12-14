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
use std::sync::Arc;

use m2_assets::animation::ANIMATION_TYPE;
use m2_assets::model::Node;
use m2_assets::{BlockContents, Clip};
use m2_math::glam::{Mat4, Quat, Vec2, Vec3};

use crate::assets::{AssetError, AssetSource};
use crate::blend;
pub use crate::partition::Layering;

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
        // The pelvis: the root's child that sits highest.
        let models = skeleton.model_matrices(&first);
        let pelvis = (0..skeleton.len())
            .filter(|&i| skeleton.parents[i] == Some(root))
            .max_by(|&a, &b| models[a].w_axis.y.total_cmp(&models[b].w_axis.y));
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
    /// A gait of the locomotion node: its length, seconds. Gaits keep in
    /// step ([`Animator::play_gait`]).
    gait: Option<f32>,
}

impl Playing {
    /// How far through its stride a gait is, 0 to 1.
    fn phase(&self) -> Option<f32> {
        let length = self.gait.filter(|l| *l > 1e-3)?;
        Some((self.time / length).rem_euclid(1.0))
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
}

/// Plays one clip at a time with crossfades, pinning the root horizontally,
/// with optionally another on the upper body.
#[derive(Clone, Debug)]
pub struct Animator {
    current: Option<Playing>,
    previous: Option<Playing>,
    fade: f32,
    fade_time: f32,
    upper: Option<Upper>,
    /// The action (its name hash) the playing clip stands for, which the
    /// next blend time depends on ([`blend::time`]).
    action: Option<u32>,
    /// A blend time a script gave the next action change, used once.
    next_blend: Option<f32>,
    /// How far through its stride the last gait was, 0 to 1: the next
    /// gait starts there (the node keeps it, 0x82808018).
    stride: f32,
    /// Gait changes back to the clip it was still fading from (an A-B-A
    /// loop), since [`take_bounces`](Animator::take_bounces) last asked.
    bounces: u32,
}

impl Default for Animator {
    fn default() -> Self {
        Self {
            current: None,
            previous: None,
            fade: 1.0,
            fade_time: blend::DEFAULT,
            upper: None,
            action: None,
            next_blend: None,
            stride: 0.0,
            bounces: 0,
        }
    }
}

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

    /// Plays clip `index` for the original action `action` (its name
    /// hash, [`blend::action`]), looped or `once`, fading for as long as
    /// the original does between the two actions ([`blend::time`]).
    /// The action (its name hash) the playing clip stands for, if any.
    pub fn action(&self) -> Option<u32> {
        self.action
    }

    pub fn play_action(&mut self, index: usize, once: bool, action: u32) {
        self.start(index, once, action);
    }

    /// Plays clip `index`, `length` seconds long, looped as a gait of the locomotion
    /// node, in the `Idle` action: from another gait it fades over
    /// [`blend::GAIT`] and starts at the same point of its stride, and the
    /// two keep in step while they blend; from an action it fades as
    /// [`play`](Self::play) does. See [`blend`]'s locomotion.
    pub fn play_gait(&mut self, index: usize, length: f32) {
        if let Some(c) = self.current.as_mut()
            && c.clip == index
            && !c.once
        {
            c.gait = Some(length);
            return;
        }
        let from_gait = self.current.is_some_and(|c| c.gait.is_some())
            && self.action == Some(blend::action::IDLE);
        if let Some(p) = self.current.and_then(|c| c.phase()) {
            self.stride = p;
        }
        if !from_gait {
            self.start(index, false, blend::action::IDLE);
            if let Some(c) = self.current.as_mut() {
                c.gait = Some(length);
                c.time = self.stride * length;
            }
            return;
        }
        if self.fade < 1.0 && self.previous.is_some_and(|p| p.clip == index) {
            self.bounces += 1;
        }
        self.fade_time = blend::GAIT;
        // For play checks: gait changes, and the stride they carry over.
        eprintln!(
            "anim: gait {} -> {index} over {:.2} s at stride {:.2}",
            self.current.map_or(0, |c| c.clip),
            blend::GAIT,
            self.stride
        );
        self.previous = self.current;
        self.current = Some(Playing {
            clip: index,
            time: self.stride * length,
            once: false,
            gait: Some(length),
        });
        self.fade = 0.0;
    }

    /// How many times the gait went back to the clip it was still fading
    /// from since the last call: each is an A-B-A loop, a change undone
    /// before its blend was through. For play checks.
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
            .current
            .is_some_and(|c| c.clip == clip && c.once == once)
        {
            return;
        }
        let previous = if self.current.is_some() {
            self.action
        } else {
            None
        };
        self.fade_time = self
            .next_blend
            .take()
            .filter(|t| *t >= 0.0)
            .unwrap_or_else(|| blend::time(previous, action));
        // The changes the original blends specially, for play checks.
        if self.fade_time != blend::DEFAULT && previous.is_some() {
            eprintln!(
                "anim: blend {:08x} -> {action:08x} over {:.4} s (clip {clip})",
                previous.unwrap_or_default(),
                self.fade_time
            );
        }
        self.action = Some(action);
        self.previous = self.current;
        self.current = Some(Playing {
            clip,
            time: 0.0,
            once,
            gait: None,
        });
        self.fade = if self.previous.is_some() && self.fade_time >= blend::INSTANT {
            0.0
        } else {
            self.previous = None;
            1.0
        };
    }

    /// The clip playing and how far in it is, seconds.
    pub fn current(&self) -> Option<(usize, f32)> {
        self.current.map(|c| (c.clip, c.time))
    }

    /// The clip the upper body plays over the rest, if any.
    pub fn upper(&self) -> Option<usize> {
        self.upper.as_ref().map(|u| u.clip)
    }

    /// Plays clip `index` looped over whatever plays, laid on by `layers`
    /// (the action's and the locomotion's partitions); `None` stops.
    pub fn set_upper(&mut self, clip: Option<(usize, Arc<Layering>)>) {
        match clip {
            Some((c, _)) if self.upper.as_ref().is_some_and(|u| u.clip == c && !u.once) => {}
            Some((clip, layers)) => {
                self.upper = Some(Upper {
                    clip,
                    time: 0.0,
                    layers,
                    once: false,
                })
            }
            None => self.upper = None,
        }
    }

    /// Plays clip `clip` laid on by `layers` over whatever plays, `time`
    /// seconds in, holding its last frame past its end: a throw on the
    /// run, timed by the one throwing (until the next
    /// [`set_upper`](Self::set_upper)).
    pub fn upper_at(&mut self, clip: usize, layers: Arc<Layering>, time: f32) {
        self.upper = Some(Upper {
            clip,
            time,
            layers,
            once: true,
        });
    }

    /// Starts the clip playing again from its beginning, keeping the fade
    /// it is in (the locomotion node's second idle and fidget start from
    /// 0 as they fade in, where a gait starts in step with the last).
    pub fn restart(&mut self) {
        if let Some(c) = &mut self.current {
            c.time = 0.0;
        }
    }

    /// Jumps the clip playing to `time` seconds in, done fading (for
    /// pictures of a moment of a clip).
    pub fn seek(&mut self, time: f32) {
        if let Some(c) = &mut self.current {
            c.time = time;
        }
        self.previous = None;
        self.fade = 1.0;
    }

    /// The events met in the next `dt` seconds of play, as (clip, event)
    /// indices (ask before [`advance`](Self::advance) with the same `dt`):
    /// the playing clip's, each time round for a looped one, and those of
    /// a clip played once over the upper body (a throw). A clip faded
    /// from is no longer heard.
    pub fn events_ahead(&self, dt: f32, clips: &[BoundClip], out: &mut Vec<(usize, usize)>) {
        let mut take = |clip: usize, time: f32, looped: bool| {
            let Some(c) = clips.get(clip) else {
                return;
            };
            let times: Vec<f32> = c.clip.events.iter().map(|e| e.time).collect();
            for i in collect_events(&times, c.info.duration, time, dt, looped) {
                out.push((clip, i));
            }
        };
        if let Some(c) = self.current {
            take(c.clip, c.time, !c.once);
        }
        if let Some(u) = self.upper.as_ref().filter(|u| u.once) {
            take(u.clip, u.time, false);
        }
    }

    /// Whether the clip playing ends within the next `dt` seconds: one
    /// played once reaching its end (`AnimSampler_WillEnd` 0x8280F5D0).
    /// The driver posts `Complete` then (0x82420A00); a looped clip never
    /// completes. Ask before [`advance`](Self::advance) with the same `dt`.
    pub fn completes_within(&self, dt: f32, clips: &[BoundClip]) -> bool {
        self.current.is_some_and(|c| {
            clips
                .get(c.clip)
                .is_some_and(|b| completes(c.once, c.time, b.info.duration, dt))
        })
    }

    pub fn advance(&mut self, dt: f32) {
        if let Some(u) = &mut self.upper {
            u.time += dt;
        }
        for c in [&mut self.current, &mut self.previous]
            .into_iter()
            .flatten()
        {
            c.time += dt;
        }
        // Gaits blending keep in step: the one fading out is set to the
        // point of its stride the one playing is at (0x82808468).
        if let (Some(p), Some(prev)) = (self.current.and_then(|c| c.phase()), &mut self.previous)
            && let Some(length) = prev.gait
        {
            prev.time = p * length;
        }
        if let Some(p) = self.current.and_then(|c| c.phase()) {
            self.stride = p;
        }
        self.fade = if self.fade_time < blend::INSTANT {
            1.0
        } else {
            (self.fade + dt / self.fade_time).min(1.0)
        };
        if self.fade >= 1.0 {
            self.previous = None;
        }
    }

    /// The blended pose, root pinned.
    pub fn pose(&self, skeleton: &Skeleton, clips: &[BoundClip]) -> Pose {
        let mut pose = self.gait_pose(skeleton, clips, false);
        if let Some(u) = &self.upper
            && let Some(c) = clips.get(u.clip)
        {
            let over = if u.once {
                c.sample(skeleton, u.time.min(c.info.duration))
            } else {
                c.sample_looped(skeleton, u.time)
            };
            // The 360's two-track blend: each bone by its partitions'
            // weights, the reference pose where neither drives it.
            pose = u.layers.blend(&pose, &over, &skeleton.rest_pose());
        }
        pose
    }

    /// The gait's pose alone (the clip playing, blended from the one
    /// before), without the clip over the upper body, root pinned. With
    /// `from_start`, each clip at its start, blended alike: the 360's aim
    /// reference (`AimReferenceNodes`, 0x82802B10), the aim movement's
    /// clips bound again (0x82804AE8) and never moved on from their start
    /// (the movement's steps, 0x82808468 and 0x82809D60, time the
    /// movement's nodes and only the two shuffles' references).
    pub fn gait_pose(&self, skeleton: &Skeleton, clips: &[BoundClip], from_start: bool) -> Pose {
        let sample = |p: Playing| {
            clips.get(p.clip).map(|c| {
                let time = if from_start { 0.0 } else { p.time };
                let mut pose = if p.once {
                    c.sample(skeleton, time.min(c.info.duration))
                } else {
                    c.sample_looped(skeleton, time)
                };
                pose.strip_root_motion(skeleton.root(), c.info.pin);
                pose
            })
        };
        let Some(mut pose) = self.current.and_then(sample) else {
            return skeleton.rest_pose();
        };
        if let Some(mut from) = self.previous.and_then(sample) {
            from.blend(&pose, self.fade);
            pose = from;
        }
        pose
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

    #[test]
    fn animator_fades_between_clips() {
        let mut anim = Animator::default();
        anim.play(0);
        assert_eq!(anim.fade, 1.0);
        anim.play(1);
        assert_eq!(anim.fade, 0.0);
        // The original's 0.2 s, linear (the beta's was 0.25 s).
        assert_eq!(anim.fade_time(), 0.2);
        anim.advance(0.1);
        assert!((anim.fade - 0.5).abs() < 1e-6);
        anim.advance(0.1);
        assert!(anim.previous.is_none());
        // Without clips the rest pose comes back.
        assert_eq!(anim.pose(&skeleton(), &[]), skeleton().rest_pose());
    }

    #[test]
    fn animator_blends_by_action() {
        use crate::blend::action::*;
        let mut anim = Animator::default();
        // The first clip snaps in.
        anim.play_action(0, false, IDLE);
        assert_eq!((anim.fade, anim.fade_time()), (1.0, 0.0));
        // A one-shot fades as long as a loop (the beta's was 0.1 s).
        anim.play_once(1);
        assert_eq!((anim.fade, anim.fade_time()), (0.0, 0.2));
        // A jump snaps: nothing left to fade from.
        anim.play_action(2, true, JUMP);
        assert_eq!(anim.fade, 1.0);
        assert!(anim.previous.is_none());
        // So does the landing, and Idle then settles in quickly.
        anim.play_action(3, true, JUMP_LAND_MOVING);
        assert_eq!(anim.fade, 1.0);
        anim.play(0);
        assert_eq!((anim.fade, anim.fade_time()), (0.0, crate::blend::QUICK));
        anim.advance(crate::blend::QUICK / 2.0);
        assert!((anim.fade - 0.5).abs() < 1e-4);
        // A stagger blends quickly too.
        anim.play_action(4, true, STAGGER_SHORT);
        assert_eq!(anim.fade_time(), crate::blend::QUICK);
        // Advancing a snap stays done.
        anim.play_action(5, true, GETUP);
        anim.advance(0.01);
        assert_eq!(anim.fade, 1.0);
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
        assert_eq!(anim.upper.as_ref().map(|u| u.time), Some(0.5));
        anim.set_upper(None);
        assert!(anim.upper.is_none());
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
        assert_eq!((anim.fade, anim.fade_time()), (0.0, GAIT));
        let (clip, t) = anim.current().unwrap();
        assert_eq!(clip, 1);
        assert!((t - 0.2).abs() < 1e-5, "{t}");
        // The walk follows the jog's stride while it fades out.
        anim.advance(0.16);
        let walk = anim.previous.unwrap();
        assert!((walk.time - 0.54).abs() < 1e-4, "{}", walk.time);
        assert!((anim.fade - 0.16 / GAIT).abs() < 1e-5);
        anim.advance(0.15);
        assert!(anim.previous.is_none());
        // The same gait again changes nothing.
        anim.play_gait(1, 0.8);
        assert_eq!(anim.fade, 1.0);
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
        anim.advance(0.05);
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
