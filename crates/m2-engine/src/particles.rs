//! The game's own particle effects, run on the CPU: which effect each
//! template shows, and the particles its emitters give off, as sprites to
//! draw.
//!
//! [`Library`] holds every effect ([`m2_assets::effect`]), the particle
//! atlas, and each template's effects (its `RedEffectComponent` records'
//! `Name`, which is an effect's name hash: `Explosion (Grenade)` names the
//! grenade's fireball). [`Particles`] runs effects placed in the world and
//! hands back [`Sprite`]s: camera-facing squares cut from the atlas.
//!
//! # Provenance
//!
//! From samples: the effect format, the atlas, the template link (536
//! `RedEffectComponent` records name 312 of the 314 effects), colour keys
//! read blue-green-red-alpha, a flipbook of an emitter's textures, and keyed
//! settings' clocks (the size's keys run 0 to 99, a particle's life in
//! hundredths; the others' run up to 510, the effect's time in frames).
//!
//! Inferred from values and the reference footage, not checked against the
//! game's code:
//! - blending: a colour key's [`intensity`](m2_assets::effect::ColourKey)
//!   below zero is light the particle gives off (added to the scene,
//!   `|intensity|` times its colour: fire, glows, sparks); above zero a
//!   lit, alpha-blended particle (smoke, dust, dirt). The footage's
//!   fireballs blow out to yellow-white, as an added colour ten to twenty
//!   times over would. The atlas agrees: where their cells are clear
//!   (alpha under 0.1) the 182 emitters keyed below zero are painted black
//!   (median brightness 0.01), as added textures are, while the 638 keyed
//!   above zero carry colour there (median 0.37) that only blending hides;
//! - `Speed` in metres a second,
//!   `Spread` a cone's half angle in degrees about the emitter's up,
//!   `life` in seconds, each `var` a plus-or-minus spread.
//!
//! From the 360 code (its sprite fill, 0x821E3F38) and the particle vertex
//! shaders (the PC's 346; the 360's PgFXVP, whose only corner constants
//! are plus and minus 0.5): a sprite's width is its `Size` at its age
//! (keys over 0 to 99) plus its `sizevar` times its own draw, in metres;
//! its colour runs between neighbouring keys, its brightness factor that
//! of the key below. (The alpha had taken `Size` as half the width,
//! fitted to footage of small fires; drawn as the shaders have it, the
//! satellite bomb's fireball is about half the size of Brendan's footage
//! of one, which stays unexplained.)
//!
//! From the 360 code: how particles move once given off, by the effect's
//! forces and their emitter's mass and per-kind scales ([`ForceSpec`],
//! [`LiveForce`], [`push`]), and how an effect with a wind force takes the
//! nearest foliage-push sources and its particles are pushed by them
//! ([`pick_push_sources`], [`source_push`], [`push_sourced`]).
//!
//! From the 360 code: the particle budgets, 2,000 an emitter and 15,000
//! in the world (0x821DBE70), and where on its shape's triangle a
//! particle starts ([`Particles::on_shape`], 0x821D98B8).
//!
//! Invented (no data decides them yet): how long a constant-rate emitter runs in a one-off effect
//! ([`ONE_OFF`]). Inferred: a particle leaves its shape along its
//! patch's normal.

use std::collections::HashMap;
use std::io::{Read, Seek};

use m2_assets::effect::{
    self, ATLAS_DICT, ATLAS_TYPE, Atlas, Attr, ColourKey, EFFECT_TYPE, Effect, ForceHead,
    ForceKind, setting,
};
use m2_assets::{Layer, name_hash};
use m2_math::glam::{EulerRot, Quat, Vec3};

use crate::assets::{AssetError, AssetSource};
use crate::tuning::Table;

/// The clock an effect's keyed settings count in: frames a second. From
/// the 360 code: its curve reader (0x821DF920) takes the effect's time in
/// seconds times the constant 60.0 at 0x82B7D884 (read, never written).
pub const FRAME: f32 = 60.0;
/// How long a constant-rate emitter gives off particles when its effect is
/// set off once (an explosion's), seconds. Invented.
pub const ONE_OFF: f32 = 0.5;
/// How long a held effect runs past its source's last call, seconds
/// (sources call every 0.3 to 0.4 s). Invented.
pub const HOLD: f32 = 0.6;
/// Most particles one emitter gives off in one step, and most in the world.
/// From the 360 code (the spawn counts, 0x821DBE70 and 0x821DE7A0).
const EMITTER_BUDGET: usize = 2_000;
const BUDGET: usize = 15_000;

/// One patch of an emitter's shape ([`m2_assets::effect::Triangle`]),
/// where its particles start: its corners and normal in the emitter's
/// own space, and the shape's area up to and including it, for picking
/// a patch by area.
#[derive(Debug, Clone, PartialEq)]
pub struct Patch {
    pub corners: [Vec3; 3],
    pub normal: Vec3,
    pub up_to: f32,
}

/// A per-particle setting and its spread: each particle takes `value +
/// var x u`, `u` its own draw from -1 to 1 (from the 360 code: one random
/// byte a particle, `u = (0.5 - byte / 255) x 2`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Spread {
    pub value: f32,
    pub var: f32,
}

impl Spread {
    /// The setting for a particle whose draw is `u`.
    pub fn at(self, u: f32) -> f32 {
        self.value + self.var * u
    }
}

/// One emitter's settings, read once.
#[derive(Debug, Clone)]
pub struct EmitterSpec {
    /// Where it sits in the effect, metres.
    pub offset: Vec3,
    /// Its turn (`TRFM`'s rotation), which its shape and axis follow.
    pub pose: Quat,
    /// The way it points (its turn applied to up).
    pub axis: Vec3,
    /// `TRFM`'s scale, applied to its shape before its turn and place.
    pub scale3: Vec3,
    /// `TRFM`'s nine settings when any is keyed: then its place, turn and
    /// scale are read at the effect's age each time it gives off (from
    /// the 360 code, `Emitter_KeyedTransform` 0x821E0A88); `None` keeps
    /// `offset`, `pose` and `scale3`.
    pub keyed: Option<Box<[Attr; 9]>>,
    /// The shape its particles start on, as the effect's `EMTR` stores
    /// it (from samples); empty for the 9 emitters without one, which
    /// start at the emitter. That a particle flies out along its patch's
    /// normal is inferred: the normals are stored per patch, not derived.
    pub shape: Vec<Patch>,
    pub size: Attr,
    pub size_var: f32,
    pub life: Attr,
    pub life_var: f32,
    pub rate: Attr,
    pub rate_var: f32,
    pub speed: Attr,
    pub speed_var: f32,
    pub spread: Attr,
    pub spread_var: f32,
    /// How much of its effect's velocity a particle takes on, in
    /// hundredths (keyed; the emitter block's +0xFC). From the 360 code
    /// (0x821D7E50): velocity + effect velocity x inherited x 0.01.
    pub inherit: Attr,
    pub inherit_var: f32,
    /// A particle's mass and how much each kind of force moves it
    /// (`forcegravity`, `forcedrag`, `forcewind`, and the two unnamed
    /// attractor and vortex scales), each with its spread; none keyed in
    /// the PC data. Read where the 360 step reads them (from the 360 code,
    /// 0x827DD6A0: emitter +0x160 mass, +0x174 attractor, +0x188 vortex,
    /// +0x19c drag, +0x1b0 wind, +0x1c4 gravity, each spread 12 bytes on).
    pub mass: Spread,
    pub gravity: Spread,
    pub drag: Spread,
    pub wind: Spread,
    pub attract: Spread,
    pub swirl: Spread,
    /// Starting turn's spread and turning speed, degrees (inferred).
    pub turn: f32,
    pub spin: f32,
    /// Atlas rectangles, in flipbook order (textures not in the atlas
    /// left out).
    pub frames: Vec<[f32; 4]>,
    /// Texture hashes it lists, and how many of them the atlas has.
    pub textures: usize,
    pub found: usize,
    pub colour: Vec<ColourKey>,
}

/// A face a mesh effect gives off over, in its owner's space: a corner
/// and two edges, the area its count takes, and the face's normal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshFace {
    pub corner: Vec3,
    pub edges: [Vec3; 2],
    pub area: f32,
    pub normal: Vec3,
}

/// What a mesh effect gives off over (kinds 1, 4 and 5), as the 360 walks
/// it: a model's triangles (`Mesh`) or the sides of its box (`BBox4Sides`,
/// `BBox5Sides`).
#[derive(Clone, Debug, PartialEq)]
pub struct MeshSource {
    pub faces: Vec<MeshFace>,
    /// Box sides rather than triangles.
    pub boxed: bool,
    /// Particles a square metre: `ParticlesPerSqMeter` x the object's
    /// `ParticlesPerSqMeterScale` (slot +0x78C).
    pub density: f32,
    /// Box sides are lowered by this along the world's up
    /// (`BoxLowerExtension`, slot +0x790).
    pub lower: f32,
    pub continuous: bool,
}

/// The 360's frame, seconds, at which a mesh effect gives off its count:
/// `MeshEmit_Count` (0x821E9B98) works out density x area once a frame,
/// with no time in it (traced), and the 360 ran 30 frames a second
/// (inferred: the project's notes, not measured for this effect). The
/// port's 60 a second steps give it off every other step.
pub const MESH_FRAME: f32 = 1.0 / 30.0;

/// How long an effect with a run time of 0 goes on giving off, seconds:
/// from the 360 code (0x821DBE70), while its age is this or less.
pub const ZERO_RUN: f32 = 1.0;

/// Below this a face gives nothing (0x820F8BB8, 1e-5).
const MESH_FACE_MIN: f32 = 1.0e-5;

impl MeshSource {
    /// Over triangles, each three corners in the owner's space in the
    /// strip's winding order and the area the count takes
    /// ([`crate::model::mesh_triangles`]). From the 360 code (0x821E9D68):
    /// edges from the first corner, and the normal (e2 x e1) normalised.
    pub fn triangles(tris: &[([Vec3; 3], f32)], density: f32, continuous: bool) -> Self {
        let faces = tris
            .iter()
            .map(|&([a, b, c], area)| {
                let (e1, e2) = (b - a, c - a);
                MeshFace {
                    corner: a,
                    edges: [e1, e2],
                    area,
                    normal: e2.cross(e1).normalize_or_zero(),
                }
            })
            .collect();
        Self {
            faces,
            boxed: false,
            density,
            lower: 0.0,
            continuous,
        }
    }

    /// Over the sides of the box `min`..`max` (the owner's space): from
    /// the 360 code (0x821EA888's box pass, 0x821EB2A8 the same), four
    /// sides from the bottom up `(max.y - min.y) x upper`
    /// (`BoxUpperLimit`), and with `top` (kind 5) the top at that height;
    /// the whole lowered by `lower` (`BoxLowerExtension`).
    pub fn boxed(
        (min, max): (Vec3, Vec3),
        top: bool,
        lower: f32,
        upper: f32,
        density: f32,
        continuous: bool,
    ) -> Self {
        let size = max - min;
        let (x, y, z) = (Vec3::X * size.x, Vec3::Y * size.y * upper, Vec3::Z * size.z);
        let face = |corner: Vec3, edges: [Vec3; 2], normal: Vec3| MeshFace {
            corner,
            edges,
            area: edges[0].length() * edges[1].length(),
            normal,
        };
        let mut faces = vec![
            face(min, [y, x], Vec3::NEG_Z),
            face(min + z, [y, x], Vec3::Z),
            face(min, [y, z], Vec3::NEG_X),
            face(min + x, [y, z], Vec3::X),
        ];
        if top {
            faces.push(face(min + y, [x, z], Vec3::Y));
        }
        Self {
            faces,
            boxed: true,
            density,
            lower,
            continuous,
        }
    }

    /// How many it gives off this step, at most `limit`, at `strength`
    /// times its density (`Emit_CountForKind` 0x821D95F8 passes density
    /// x the slot's strength, +0x7F0): from the 360
    /// code (`MeshEmit_Count` 0x821E9B98, the walk 0x821EA888 read from its
    /// VMX128 code), for triangles the sum of density x area, each term
    /// only when above 0, truncated; for box sides (0x821E9C20) each
    /// side's density x area plus a random 0 to 1, summed and truncated.
    fn count(&self, strength: f32, random: &mut dyn FnMut() -> f32, limit: usize) -> usize {
        let density = self.density * strength;
        if !self.boxed {
            let mut sum = 0.0f32;
            for f in &self.faces {
                let v = density * f.area;
                if v > 0.0 {
                    sum += v;
                }
            }
            return (sum as usize).min(limit);
        }
        let mut sum = 0.0f32;
        for f in &self.faces {
            sum += f.area * density + random();
        }
        (sum.max(0.0) as usize).min(limit)
    }

    /// Where `n` of them start, with their faces' normals: from the 360
    /// code (`MeshEmit_Place` 0x821E9CB8; 0x821E9D68 for a triangle,
    /// 0x821EA008 for a box side), each face with more than 1e-5 of area
    /// gives trunc(density x area + a random 0 to 1) points, a corner plus
    /// the edges times two randoms (on a triangle, both taken from 1 when
    /// they sum past 1). They fill `n` places from the first; past the
    /// last the filling starts again from the first with a step two
    /// longer, so the later points take over some of the earlier places.
    /// No more than were given, nor than `n`.
    fn place(&self, strength: f32, random: &mut dyn FnMut() -> f32, n: usize) -> Vec<(Vec3, Vec3)> {
        let density = self.density * strength;
        let mut out: Vec<(Vec3, Vec3)> = Vec::with_capacity(n);
        if n == 0 {
            return out;
        }
        let (mut at, mut step) = (0usize, 1usize);
        for f in &self.faces {
            if f.area <= MESH_FACE_MIN {
                continue;
            }
            let k = (density * f.area + random()).max(0.0) as usize;
            for _ in 0..k {
                if at >= n {
                    at = 0;
                    step += 2;
                }
                let (mut u, mut v) = (random(), random());
                if !self.boxed && u + v > 1.0 {
                    (u, v) = (1.0 - u, 1.0 - v);
                }
                let point = (f.corner + f.edges[0] * u + f.edges[1] * v, f.normal);
                if at < out.len() {
                    out[at] = point;
                } else {
                    out.push(point);
                }
                at += step;
            }
        }
        out
    }
}

/// An object's surface under a hardpoint, for the mesh effects started
/// there: its triangles and box ([`crate::model::mesh_triangles`],
/// [`crate::model::mesh_box`]) without its hidden nodes and with them
/// (`UseInvisibleNodes`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Surface {
    pub shown: SurfacePart,
    pub all: SurfacePart,
}

/// Triangles (corners, area) and box of a [`Surface`].
pub type SurfacePart = (Vec<([Vec3; 3], f32)>, Option<(Vec3, Vec3)>);

impl Surface {
    /// `model`'s surface under `hardpoint` (a name hash, 0 for all), with
    /// `hidden` per node.
    pub fn of(model: &m2_assets::model::Model<'_>, hardpoint: u32, hidden: &[bool]) -> Self {
        let part = |all: bool| {
            let h = (!all).then_some(hidden);
            (
                crate::model::mesh_triangles(model, hardpoint, all, h),
                crate::model::mesh_box(model, hardpoint, all, h),
            )
        };
        Self {
            shown: part(false),
            all: part(true),
        }
    }

    /// What an effect of `run` gives off over here, on an object whose
    /// `ParticlesPerSqMeterScale` (`RedEffectTweak`, 1 without one) is
    /// `scale`: from the 360 code (0x8222FA68) its kind from
    /// `EmissionShape` (0 triangles, 1 four box sides, 2 five), at
    /// `ParticlesPerSqMeter` x `scale`, and a mesh effect only while that
    /// is above 0. `None` for another shape, a density of 0 or less, or
    /// nothing to give off over.
    pub fn source(&self, run: &MeshRun, scale: f32) -> Option<MeshSource> {
        let density = run.density * scale;
        if density.is_nan() || density <= 0.0 {
            return None;
        }
        let (tris, bounds) = if run.use_invisible {
            &self.all
        } else {
            &self.shown
        };
        match run.shape {
            0 if !tris.is_empty() => Some(MeshSource::triangles(tris, density, run.continuous)),
            1 | 2 => Some(MeshSource::boxed(
                (*bounds)?,
                run.shape == 2,
                run.box_lower,
                run.box_upper,
                density,
                run.continuous,
            )),
            _ => None,
        }
    }
}

impl EmitterSpec {
    /// Its place, turn and scale `frame` frames into the effect: keyed
    /// as `Emitter_KeyedTransform` (0x821E0A88) reads them, turns in
    /// degrees; else as read.
    pub fn place_at(&self, frame: f32) -> (Vec3, Quat, Vec3) {
        let Some(k) = &self.keyed else {
            return (self.offset, self.pose, self.scale3);
        };
        let v = |i: usize| k[i].at(frame);
        let turn = Quat::from_euler(
            EulerRot::YXZ,
            v(4).to_radians(),
            v(3).to_radians(),
            v(5).to_radians(),
        );
        (
            Vec3::new(v(0), v(1), v(2)),
            turn,
            Vec3::new(v(6), v(7), v(8)),
        )
    }

    fn read(e: &effect::Emitter, fx: &Effect, atlas: &Atlas) -> Self {
        let p = &e.particle;
        let mut up_to = 0.0;
        let shape: Vec<Patch> = e
            .shape()
            .and_then(|(index, _)| fx.shape_triangles(index))
            .unwrap_or_default()
            .iter()
            .map(|t| {
                up_to += t.area.max(0.0);
                Patch {
                    corners: t.corners.map(Vec3::from_array),
                    normal: Vec3::from_array(t.normal),
                    up_to,
                }
            })
            .collect();
        let attr = |name| effect::find(p, name).cloned().unwrap_or_else(|| zero(name));
        let num = |name| effect::find(p, name).map_or(0.0, |a| a.at(0.0));
        let spread = |name, var| Spread {
            value: num(name),
            var: num(var),
        };
        let t = &e.transform;
        let place = |name| effect::find(t, name).map_or(0.0, |a| a.at(0.0));
        let [.., sx, sy, sz] = effect::TRANSFORM_ORDER;
        let unit = |name| effect::find(t, name).map_or(1.0, |a| a.at(0.0));
        let scale3 = Vec3::new(unit(sx), unit(sy), unit(sz));
        let keyed = t.iter().any(Attr::keyed).then(|| {
            Box::new(effect::TRANSFORM_ORDER.map(|name| {
                effect::find(t, name).cloned().unwrap_or_else(|| {
                    let mut a = zero(name);
                    if [sx, sy, sz].contains(&name) {
                        a.value = 1.0f32.to_le_bytes();
                    }
                    a
                })
            }))
        });
        let turn = Quat::from_euler(
            EulerRot::YXZ,
            place(setting::ROT_Y).to_radians(),
            place(setting::ROT_X).to_radians(),
            place(setting::ROT_Z).to_radians(),
        );
        let frames: Vec<[f32; 4]> = e.textures.iter().filter_map(|&h| atlas.rect(h)).collect();
        Self {
            offset: Vec3::new(
                place(setting::POS_X),
                place(setting::POS_Y),
                place(setting::POS_Z),
            ),
            pose: turn,
            axis: turn * Vec3::Y,
            scale3,
            keyed,
            shape,
            size: attr(setting::SIZE),
            size_var: num(setting::SIZE_VAR),
            life: attr(setting::LIFE),
            life_var: num(setting::LIFE_VAR),
            rate: attr(setting::RATE),
            rate_var: num(setting::RATE_VAR),
            speed: attr(setting::SPEED),
            speed_var: num(setting::SPEED_VAR),
            spread: attr(setting::SPREAD),
            spread_var: num(setting::SPREAD_VAR),
            inherit: attr(setting::INHERIT_VEL),
            inherit_var: num(setting::INHERIT_VEL_VAR),
            mass: spread(setting::MASS, setting::MASS_VAR),
            gravity: spread(setting::FORCE_GRAVITY, setting::FORCE_GRAVITY_VAR),
            drag: spread(setting::FORCE_DRAG, setting::FORCE_DRAG_VAR),
            wind: spread(setting::FORCE_WIND, setting::FORCE_WIND_VAR),
            attract: spread(setting::UNKNOWN_10831673, setting::UNKNOWN_B6197EFE),
            swirl: spread(setting::UNKNOWN_720F22F8, setting::UNKNOWN_4712719F),
            turn: num(setting::UNKNOWN_1B878602),
            spin: num(setting::UNKNOWN_35ACBAB7),
            textures: e.textures.len(),
            found: frames.len(),
            frames,
            colour: e.colour.clone(),
        }
    }

    /// Whether its particles give off light (added to the scene) rather
    /// than being blended over it: its keys' brightness is mostly below
    /// zero (inferred).
    pub fn glows(&self) -> bool {
        let below = self.colour.iter().filter(|k| k.intensity < 0.0).count();
        below * 2 > self.colour.len()
    }

    /// Whether its emission rate is keyed to the effect's time (an
    /// explosion's burst) rather than steady (a fire's).
    pub fn bursts(&self) -> bool {
        self.rate.keyed()
    }

    /// The effect's time, seconds, after which a burst gives off no more.
    fn burst_end(&self) -> f32 {
        self.rate.keys.last().map_or(0.0, |k| k.0 / FRAME)
    }
}

fn zero(name: u32) -> Attr {
    Attr {
        name: Some(name),
        kind: 1,
        flags: 0,
        value: [0; 4],
        keys: Vec::new(),
    }
}

/// An effect ready to run.
#[derive(Debug, Clone)]
pub struct EffectSpec {
    pub hash: u32,
    pub emitters: Vec<EmitterSpec>,
    /// Its forces ([`ForceSpec`]); none on 24 of the 314 effects, whose
    /// particles keep their velocity.
    pub forces: Vec<ForceSpec>,
    /// It follows its owner's place only, keeping its own turn (template
    /// flag 0x80, slot +0x94). From the 360 code (traced 2026-12-18): the
    /// flag is set at load when any emitter's `EmissionDir` setting is
    /// other than 0; the frame step (0x821DBE70) then takes only the
    /// owner's position. The car and helicopter fires have it, the boat
    /// fire not (PC data).
    pub position_only: bool,
}

impl EffectSpec {
    pub fn read(hash: u32, fx: &Effect, atlas: &Atlas) -> Self {
        let position_only = fx.emitters.iter().any(|e| {
            effect::find(&e.particle, setting::EMISSION_DIR)
                .is_some_and(|a| a.keyed() || a.at(0.0) != 0.0)
        });
        Self {
            hash,
            position_only,
            emitters: fx
                .emitters
                .iter()
                .map(|e| EmitterSpec::read(e, fx, atlas))
                .collect(),
            forces: fx
                .forces
                .iter()
                .enumerate()
                .map(|(i, f)| ForceSpec::read(f, fx.force_heads.get(i)))
                .collect(),
        }
    }
}

/// One of an effect's forces, its settings keyed over the effect's time.
///
/// From the 360 code (the per-frame setup, 0x821D9110): each frame every
/// setting is evaluated at the effect's time; the force's place is its
/// position and turn (degrees) on the effect's; a gravity pulls along its
/// turn applied to (0, -1, 0) (the constant at 0x82de896c), every other
/// kind points along its turn applied to up; a drag's strength is
/// strength x pi x radius squared; a wind ignores its own settings and
/// takes the world's wind (the alpha has none, so a wind does nothing).
/// The particle step then pulls a gravity straight down the world all the
/// same ([`LiveForce::add`]).
#[derive(Debug, Clone)]
pub struct ForceSpec {
    /// Its kind: from its tag ([`ForceHead`]; every force in the data has
    /// one), else guessed from its settings ([`ForceKind::infer`]).
    pub kind: ForceKind,
    /// Whether [`kind`](Self::kind) came from its tag.
    pub tagged: bool,
    pub strength: Attr,
    pub radius: Attr,
    pub range: Attr,
    pub decay: Attr,
    pub radial: Attr,
    pub local: Attr,
    pub position: [Attr; 3],
    pub turn: [Attr; 3],
}

/// A force as one frame has it ([`ForceSpec::live`]): kind, place, the
/// way it points, and its evaluated settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LiveForce {
    pub kind: ForceKind,
    pub at: Vec3,
    pub direction: Vec3,
    /// Its turn, the frame a local vortex works in.
    pub turn: Quat,
    pub strength: f32,
    pub range: f32,
    pub decay: f32,
    pub radial: f32,
    /// Whether it fades out at its range (its `local` setting; the 360
    /// step reads it so for attractors and vortices).
    pub local: bool,
}

impl ForceSpec {
    fn read(attrs: &[Attr], head: Option<&ForceHead>) -> Self {
        let tag = head.and_then(ForceHead::kind);
        let get = |name| {
            effect::find(attrs, name)
                .cloned()
                .unwrap_or_else(|| zero(name))
        };
        Self {
            kind: tag.unwrap_or_else(|| ForceKind::infer(attrs)),
            tagged: tag.is_some(),
            strength: get(setting::UNKNOWN_3DC3D9DF),
            radius: get(setting::DRAG_RADIUS),
            range: get(setting::RANGE),
            decay: get(setting::DECAY),
            radial: get(setting::RADIAL),
            local: get(setting::LOCAL),
            position: [setting::POS_X, setting::POS_Y, setting::POS_Z].map(get),
            turn: [setting::ROT_X, setting::ROT_Y, setting::ROT_Z].map(get),
        }
    }

    /// The force at `frame` (the effect's time in keyed frames), for an
    /// effect at `origin` drawn `scale` times its size.
    pub fn live(&self, frame: f32, origin: Vec3, scale: f32) -> LiveForce {
        let v = |a: &Attr| a.at(frame);
        let turn = Quat::from_euler(
            EulerRot::YXZ,
            v(&self.turn[1]).to_radians(),
            v(&self.turn[0]).to_radians(),
            v(&self.turn[2]).to_radians(),
        );
        let down = matches!(self.kind, ForceKind::Gravity);
        let direction = turn * if down { Vec3::NEG_Y } else { Vec3::Y };
        let mut strength = v(&self.strength);
        if self.kind == ForceKind::Drag {
            let r = v(&self.radius);
            strength *= std::f32::consts::PI * r * r;
        }
        if self.kind == ForceKind::Wind {
            strength = 0.0;
        }
        LiveForce {
            kind: self.kind,
            at: origin
                + Vec3::new(
                    v(&self.position[0]),
                    v(&self.position[1]),
                    v(&self.position[2]),
                ) * scale,
            direction,
            turn,
            strength,
            range: v(&self.range) * scale,
            decay: v(&self.decay),
            radial: v(&self.radial),
            local: v(&self.local) != 0.0,
        }
    }
}

impl LiveForce {
    /// What the force adds to the push on a particle of emitter `e` at
    /// `at` moving at `velocity`, its draw `u` and mass `mass`, and to the
    /// drag and wind sums the step keeps ([`push`]).
    ///
    /// From the 360 code (the particle step, 0x827DD6A0, VMX128 vector
    /// code read by hand), `r` the particle's place less the force's, `d`
    /// its length:
    /// - gravity: `(0, -1, 0) x forcegravity x strength x mass`;
    /// - wind: along the force's direction by `strength x forcewind`; it
    ///   also adds the square root of its strength to the wind sum;
    /// - drag: adds `forcedrag x strength` to the drag sum;
    /// - attractor: `r x strength x scale x fade / (d^3 + 1)` for a local
    ///   force, `r x strength x scale / (d^2 + 1)` otherwise; `fade` is
    ///   nothing past the range `R`, else `(1 - d/R)^decay` for a decay
    ///   above 0 and `(d/R)^-decay` otherwise (0 less the decay: the 360
    ///   code subtracts from its zero register, 0x827DE134);
    /// - vortex, not local: `(radial x r / d + r x v) x strength x scale /
    ///   (d^3 + 1)`; local, in the force's own frame: `5 x radial` along
    ///   the particle's way out from the frame's x axis, plus `w x v`,
    ///   turned back to the world and times its scale. `w` is meant to be
    ///   `(strength x fade, 0, 0)`, but the 360 code picks it with the
    ///   bits of the float 2^32 (0x4f800000, at 0x82B4D8A0) where a mask
    ///   of ones was surely meant; the same bits pick the place's x out of
    ///   the way out. Kept as the 360 code has it ([`masked`]).
    fn add(&self, e: &EmitterSpec, at: Vec3, velocity: Vec3, u: f32, mass: f32, sums: &mut Sums) {
        let fade = |d: f32| {
            if d > self.range {
                0.0
            } else if self.decay > 0.0 {
                (1.0 - d / self.range).powf(self.decay)
            } else {
                (d / self.range).powf(-self.decay)
            }
        };
        match self.kind {
            ForceKind::Gravity => {
                sums.push += Vec3::NEG_Y * e.gravity.at(u) * self.strength * mass;
            }
            ForceKind::Wind => {
                sums.push += self.direction * self.strength * e.wind.at(u);
                sums.wind += self.strength.sqrt();
            }
            ForceKind::Drag => sums.drag += e.drag.at(u) * self.strength,
            ForceKind::Attractor => {
                let r = at - self.at;
                let d2 = r.length_squared();
                let d = d2.sqrt();
                let s = self.strength * e.attract.at(u);
                sums.push += if self.local {
                    r * (s * fade(d)) / (d * d2 + 1.0)
                } else {
                    r * s / (d2 + 1.0)
                };
            }
            ForceKind::Vortex => {
                let r = at - self.at;
                let d2 = r.length_squared();
                let d = d2.sqrt();
                let scale = e.swirl.at(u);
                if self.local {
                    let back = self.turn.inverse();
                    let here = back * r;
                    let moving = back * velocity;
                    let out = Vec3::new(masked(here.x, false), here.y, here.z);
                    let out = out / out.length();
                    let w = Vec3::new(masked(self.strength * fade(d), true), 0.0, 0.0);
                    let local = out * (self.radial * 5.0) + w.cross(moving);
                    sums.push += self.turn * local * scale;
                } else {
                    let turn = r / d * self.radial + r.cross(velocity);
                    sums.push += turn * (self.strength * scale) / (d * d2 + 1.0);
                }
            }
        }
    }
}

/// The 360 vortex's select by the bits of 0x4f800000 ([`LiveForce::add`]):
/// with `keep`, only those bits of `x` (for most values a power of two
/// near it, tiny below 2); without, every other bit (for most values a
/// number near 0).
fn masked(x: f32, keep: bool) -> f32 {
    const BITS: u32 = 0x4f80_0000;
    f32::from_bits(if keep {
        x.to_bits() & BITS
    } else {
        x.to_bits() & !BITS
    })
}

/// What a particle's forces add up to in one step ([`LiveForce::add`]).
#[derive(Debug, Clone, Copy, Default)]
struct Sums {
    push: Vec3,
    drag: f32,
    wind: f32,
}

/// One step of `dt` seconds for a particle at `at` moving at `velocity`,
/// its emitter `e` and draw `u`, under `forces`: its new velocity and
/// place. From the 360 code (0x827DD6A0): with the forces' push `F`, mass
/// `m`, speed `s` and drag `k` (the drag sum, times the wind sum when
/// there is wind), cut to `m / (s dt)` where `k s dt` would pass `m`, the
/// new velocity is `v + (F - k s v) (dt / m) / (1 + k dt / m)` and the
/// new place `at + v' dt`. A particle without forces keeps its velocity.
pub fn push(
    forces: &[LiveForce],
    e: &EmitterSpec,
    at: Vec3,
    velocity: Vec3,
    u: f32,
    dt: f32,
) -> (Vec3, Vec3) {
    push_sourced(forces, e, at, velocity, u, dt, &[])
}

/// [`push`], with the push sources its effect took this frame
/// ([`pick_push_sources`]) adding their [`source_push`] to the forces'
/// push before the step. From the 360 code (0x827DE510, after the force
/// loop): the response is the emitter's `forcewind` at the particle's draw
/// (the value the loop's wind case leaves on the stack, 0x827DDD64), 0 for
/// an effect with no wind force.
pub fn push_sourced(
    forces: &[LiveForce],
    e: &EmitterSpec,
    at: Vec3,
    velocity: Vec3,
    u: f32,
    dt: f32,
    sources: &[PushSlot],
) -> (Vec3, Vec3) {
    let mass = e.mass.at(u);
    let mut sums = Sums::default();
    for f in forces {
        f.add(e, at, velocity, u, mass, &mut sums);
    }
    if !sources.is_empty() {
        let response = if forces.iter().any(|f| f.kind == ForceKind::Wind) {
            e.wind.at(u)
        } else {
            0.0
        };
        sums.push += source_push(sources, at, response);
    }
    let k = if sums.wind > 0.0 {
        sums.drag * sums.wind
    } else {
        sums.drag
    };
    let speed = velocity.length();
    let k = if k * speed * dt > mass {
        mass / (speed * dt)
    } else {
        k
    };
    let step = dt / mass;
    let v = velocity + (sums.push - velocity * (k * speed)) * step / (1.0 + k * step);
    (v, at + v * dt)
}

/// How many push sources an effect takes (0x821D8D28).
pub const PUSH_SLOTS: usize = 4;
/// A taken source's strength, cut to 1, is kept this many times over
/// (0x82DE8C2C).
pub const PUSH_SCALE: f32 = 1000.0;

/// A push source as an effect took it ([`pick_push_sources`]): the
/// effect's +0x620 + 0x14 x slot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PushSlot {
    pub at: Vec3,
    pub radius: f32,
    /// The source's strength cut to 1, times [`PUSH_SCALE`].
    pub strength: f32,
}

/// The push sources an effect whose box runs from `lo` to `hi` takes for a
/// frame, from the foliage-push pool's live `sources` in pool order.
///
/// From the 360 code (`Effect_CalcBounds` 0x821D8D28, called by
/// `Effect_UpdateBounds` 0x821D8F20 for every running effect before its
/// particles move): only for an effect with the start flag (+0x809 bit
/// 0x80, copied by `Effect_Start` 0x821D7B10 from its resource's +0x94 bit
/// 0x40, which the loader 0x821E0C00 sets for a wind force's chunk), and
/// only while the world's wind record exists. The box's middle and half
/// its diagonal: a source counts when its distance from that middle is
/// below its radius plus the half diagonal. The first [`PUSH_SLOTS`] that
/// count fill the slots; after that one goes into the first slot whose
/// source was farther, else it is left out. Each slot keeps the source's
/// place, its radius and its strength cut to 1 times [`PUSH_SCALE`]; how
/// many were taken is the effect's +0x804 bits 24-27.
pub fn pick_push_sources<'a>(
    sources: impl IntoIterator<Item = &'a crate::foliage_push::Slot>,
    lo: Vec3,
    hi: Vec3,
) -> Vec<PushSlot> {
    let half = (hi - lo) * 0.5;
    let middle = lo + half;
    let reach = half.length();
    let mut slots: Vec<PushSlot> = Vec::with_capacity(PUSH_SLOTS);
    let mut far = [0.0f32; PUSH_SLOTS];
    for s in sources {
        let d = middle.distance(s.position);
        if d >= s.radius + reach {
            continue;
        }
        let slot = PushSlot {
            at: s.position,
            radius: s.radius,
            strength: s.strength.min(1.0) * PUSH_SCALE,
        };
        let k = if slots.len() < PUSH_SLOTS {
            slots.push(slot);
            slots.len() - 1
        } else if let Some(k) = far.iter().position(|&f| f > d) {
            slots[k] = slot;
            k
        } else {
            continue;
        };
        far[k] = d;
    }
    slots
}

/// What an effect's push sources add to the push on one of its particles
/// at `at`, `response` its emitter's response ([`push_sourced`]).
///
/// From the 360 code (the particle step's last loop, 0x827DE510 to
/// 0x827DE59C, VMX128 read by hand): for each source, `r` the particle's
/// place less the source's and `d` its length (the 360 takes it as
/// `(r.r)^0.5`, 0x8206A260), `r x strength x fall x response / (1 + r.r)`
/// (the 1 at 0x8206A270), `fall` being `1 - d / radius`, nothing past the
/// radius. The 360 takes `1 / radius` and `1 / (1 + r.r)` by its
/// reciprocal estimate; here they are exact.
pub fn source_push(sources: &[PushSlot], at: Vec3, response: f32) -> Vec3 {
    sources
        .iter()
        .map(|s| {
            let r = at - s.at;
            let r2 = r.length_squared();
            let d = r2.sqrt();
            let fall = if d > s.radius {
                0.0
            } else {
                1.0 - d / s.radius
            };
            r * (s.strength * fall * response) / (1.0 + r2)
        })
        .sum()
}

/// Every effect, the atlas, and which effects each template shows.
#[derive(Debug, Clone, Default)]
pub struct Library {
    pub effects: HashMap<u32, EffectSpec>,
    pub atlas: Atlas,
    /// Template id to the effects its `RedEffectComponent`s name.
    pub by_template: HashMap<u32, Vec<u32>>,
    /// How long each of those runs, in the same order ([`template_runs`]);
    /// empty: each runs [`ONE_OFF`].
    pub runs: HashMap<u32, Vec<EffectRun>>,
    /// Objects' mesh density scales by (template, effect)
    /// ([`effect_tweaks`]); empty: all 1.
    pub tweaks: HashMap<(u32, u32), f32>,
}

impl Library {
    /// Reads every effect and the atlas dictionary; `by_template` is the
    /// template database's ([`template_effects`]).
    pub fn load<R: Read + Seek>(
        source: &mut AssetSource<R>,
        by_template: HashMap<u32, Vec<u32>>,
    ) -> Result<Self, AssetError> {
        let atlas_data = source.asset(ATLAS_DICT, ATLAS_TYPE)?;
        let atlas = Atlas::parse(&atlas_data).map_err(|e| AssetError::Effect {
            hash: ATLAS_DICT,
            source: e,
        })?;
        let index = source.archive().index();
        let mut hashes: Vec<u32> = index
            .assets()
            .iter()
            .filter(|a| index.type_hash(a) == EFFECT_TYPE)
            .map(|a| a.name_hash)
            .collect();
        hashes.sort_unstable();
        hashes.dedup();
        let mut effects = HashMap::new();
        for h in hashes {
            let data = source.asset(h, EFFECT_TYPE)?;
            match effect::parse(&data) {
                Ok(fx) => {
                    effects.insert(h, EffectSpec::read(h, &fx, &atlas));
                }
                Err(e) => eprintln!("effect {h:08x}: {e}"),
            }
        }
        Ok(Self {
            effects,
            atlas,
            by_template,
            runs: HashMap::new(),
            tweaks: HashMap::new(),
        })
    }

    /// The effects template `id` shows.
    pub fn of_template(&self, id: u32) -> &[u32] {
        self.by_template.get(&id).map_or(&[], Vec::as_slice)
    }

    /// How long the `k`th effect template `id` shows runs, if known.
    pub fn run(&self, id: u32, k: usize) -> Option<EffectRun> {
        self.runs.get(&id)?.get(k).copied()
    }
}

/// Each template's effects: the `Name` of its `RedEffectComponent`
/// records, by template id.
pub fn template_effects(db: &Layer<'_>) -> HashMap<u32, Vec<u32>> {
    let t = Table::new(db, "RedEffectComponent");
    let name = name_hash("Name");
    t.templates()
        .map(|id| {
            let fx: Vec<u32> = t
                .of_template(id)
                .iter()
                .filter_map(|r| t.word(r, name))
                .filter(|&h| h != 0)
                .collect();
            (id, fx)
        })
        .filter(|(_, fx)| !fx.is_empty())
        .collect()
}

/// An object put in a template's place while the camera is `start` metres
/// or more and under `end` from it (a `GenericLOD` record).
///
/// From the 360 code (docs/fidelity/lod.md): each frame
/// `GenericLOD_Update` (0x821DF2C8) spawns the template of the band the
/// camera is in where its owner stands, and deletes it as the camera
/// leaves; a stand-in that goes on its own (an effect whose time is up)
/// takes its owner with it (its proxy record's going, 0x82405538).
///
/// From the data: the burning tree tops' templates
/// (`global_particle_firetreecanopymedium`) show nothing themselves, only
/// through two bands, under 50 m and beyond.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LodBand {
    pub start: f32,
    pub end: f32,
    pub template: u32,
}

/// The stand-in of `bands` for a camera `away` metres off.
pub fn stand_in(bands: &[LodBand], away: f32) -> Option<u32> {
    bands
        .iter()
        .find(|b| (b.start..b.end).contains(&away))
        .map(|b| b.template)
}

/// Each template's `GenericLOD` bands.
pub fn lod_bands(db: &Layer<'_>) -> HashMap<u32, Vec<LodBand>> {
    let t = Table::new(db, "GenericLOD");
    let [start, end, template] = ["Start", "End", "Template"].map(name_hash);
    t.templates()
        .map(|id| {
            let bands = t
                .of_template(id)
                .iter()
                .filter_map(|r| {
                    Some(LodBand {
                        start: t.float(r, start)?,
                        end: t.float(r, end)?,
                        template: t.word(r, template)?,
                    })
                })
                .collect();
            (id, bands)
        })
        .collect()
}

/// How long one of a template's effects runs (its `RedEffectComponent`
/// record's `Duration`, `DurationVar` and `AutoDelete`). From the 360
/// code: an effect gives off particles while it is no older than its
/// `Duration` (0x821DA9D8, the component's tick), and one that deletes
/// itself lives `Duration` give or take up to `DurationVar`, evenly
/// (0x821D7B10: `Duration + (0.5 - rand) * 2 * DurationVar`), and goes
/// with the entity once that is up; one that doesn't stays, given off
/// no more. `global_particle_firelarge` 25 s +-10, `fx_CollapseBits`
/// 3 s, a wreck's `global_particle_blastdoors_ext_smoke` 100 s.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectRun {
    pub duration: f32,
    pub var: f32,
    pub auto_delete: bool,
    /// `ParticlesPerMeter`: particles a second more per metre a second of
    /// the effect's speed (from the 360 code, 0x821DBE70).
    pub per_metre: f32,
    /// Its surface emission, when `ParticlesPerSqMeter` is above 0
    /// ([`MeshRun`]).
    pub mesh: Option<MeshRun>,
}

/// How an effect gives off over its object's surface, from its
/// `RedEffectComponent`: from the 360 code, `Effect_StartOnHardpoint`
/// (0x8222FA68) makes it a mesh effect when `ParticlesPerSqMeter` (+0x1C)
/// times the object's `ParticlesPerSqMeterScale` is above 0, its kind from
/// `EmissionShape` (+0x24: 0 `Mesh` kind 1, 1 `BBox4Sides` kind 4,
/// 2 `BBox5Sides` kind 5).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshRun {
    /// `ParticlesPerSqMeter`.
    pub density: f32,
    /// `EmissionShape`: 0, 1 or 2.
    pub shape: u32,
    /// `UseInvisibleNodes`.
    pub use_invisible: bool,
    /// `EmissionDuration` is `Continuous` (1): it keeps giving off; else
    /// once only.
    pub continuous: bool,
    /// `BoxLowerExtension`, `BoxUpperLimit`.
    pub box_lower: f32,
    pub box_upper: f32,
}

/// Each template's effects' runs, in [`template_effects`]' order.
pub fn template_runs(db: &Layer<'_>) -> HashMap<u32, Vec<EffectRun>> {
    let t = Table::new(db, "RedEffectComponent");
    let (name, duration, var, auto, per_metre) = (
        name_hash("Name"),
        name_hash("Duration"),
        name_hash("DurationVar"),
        name_hash("AutoDelete"),
        name_hash("ParticlesPerMeter"),
    );
    let (density, shape, invisible, emission, lower, upper) = (
        name_hash("ParticlesPerSqMeter"),
        name_hash("EmissionShape"),
        name_hash("UseInvisibleNodes"),
        name_hash("EmissionDuration"),
        name_hash("BoxLowerExtension"),
        name_hash("BoxUpperLimit"),
    );
    t.templates()
        .map(|id| {
            let runs: Vec<EffectRun> = t
                .of_template(id)
                .iter()
                .filter(|r| t.word(r, name).is_some_and(|h| h != 0))
                .map(|r| EffectRun {
                    duration: t.float(r, duration).unwrap_or(0.0),
                    var: t.float(r, var).unwrap_or(0.0),
                    auto_delete: t.word(r, auto).is_some_and(|w| w != 0),
                    per_metre: t.float(r, per_metre).unwrap_or(0.0),
                    mesh: t
                        .float(r, density)
                        .filter(|d| *d > 0.0)
                        .map(|density| MeshRun {
                            density,
                            shape: t.word(r, shape).unwrap_or(0),
                            use_invisible: t.word(r, invisible).is_some_and(|w| w != 0),
                            continuous: t.word(r, emission) == Some(1),
                            box_lower: t.float(r, lower).unwrap_or(0.0),
                            box_upper: t.float(r, upper).unwrap_or(0.0),
                        }),
                })
                .collect();
            (id, runs)
        })
        .filter(|(_, runs)| !runs.is_empty())
        .collect()
}

/// Each object template's `ParticlesPerSqMeterScale` for each effect, from
/// its `RedEffectTweak` records, by (template id, effect name hash). From
/// the 360 code (`Effect_StartOnHardpoint` 0x8222FA68): a mesh effect
/// started on an object gives off at its `ParticlesPerSqMeter` times the
/// scale of the record whose `Name` (+0x00) is the effect's name, on the
/// object first and then its template; 1 without one; and it is a mesh
/// effect only while that product is above 0. From data: the 231 records
/// are all on structures (buildings, bridges), none on vehicles or people;
/// a template may carry several, one per effect.
pub fn effect_tweaks(db: &Layer<'_>) -> HashMap<(u32, u32), f32> {
    let t = Table::new(db, "RedEffectTweak");
    let (name, scale) = (name_hash("Name"), name_hash("ParticlesPerSqMeterScale"));
    let mut out = HashMap::new();
    for id in t.templates() {
        for r in t.of_template(id) {
            let Some(effect) = t.word(r, name) else {
                continue;
            };
            // The first record for an effect, as a lookup finds it.
            out.entry((id, effect))
                .or_insert_with(|| t.float(r, scale).unwrap_or(1.0));
        }
    }
    out
}

/// The `ParticlesPerSqMeterScale` an object of `template` gives effect
/// `effect`, among `tweaks` ([`effect_tweaks`]): 1 without a record.
pub fn density_scale(tweaks: &HashMap<(u32, u32), f32>, template: u32, effect: u32) -> f32 {
    tweaks.get(&(template, effect)).copied().unwrap_or(1.0)
}

/// How much of a particle shows at `depth` metres in front of the camera
/// (its offset from the camera along the camera's forward), given the three
/// constants `Graphics.Effect.CameraFade` sets: far, near and range.
///
/// From the 360 code (the particle sort pass, `0x821E3440`): the depth is
/// taken down to `far` and up to `near`, and `(depth - near) / range` is
/// kept in the particle's record as 16 bits (times 65535, truncated). With
/// the fade on (2.25, 1.25, 1.0) a particle fades out from 2.25 m to 1.25 m;
/// off (0.1, 0.0, 0.1), only within the last 0.1 m.
///
/// Assumed: the particle's shader multiplies its alpha by this value. The
/// shader isn't in the program, and that use wasn't read.
pub fn camera_fade(depth: f32, [far, near, range]: [f32; 3]) -> f32 {
    let d = depth.min(far).max(near);
    let stored = ((d - near) * (1.0 / range) * 65535.0) as u16;
    f32::from(stored) / 65535.0
}

/// One particle to draw: a square facing the camera.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sprite {
    pub at: Vec3,
    /// Its width, metres.
    pub size: f32,
    /// Turn about the view direction, radians.
    pub turn: f32,
    /// Atlas rectangle: left, top, width, height.
    pub uv: [f32; 4],
    /// Colour, brightness included, and alpha: linear light for a blended
    /// particle, display values for a glow (the renderer adds glows in
    /// display values, as the game does).
    pub colour: [f32; 4],
    /// Added to the scene rather than blended over it.
    pub glow: bool,
}

#[derive(Debug, Clone, Copy)]
struct Particle {
    at: Vec3,
    velocity: Vec3,
    age: f32,
    life: f32,
    /// Its effect's scale.
    scale: f32,
    turn: f32,
    spin: f32,
    emitter: u16,
    /// Its own draw, -1 to 1, which its spreads take ([`Spread`]).
    draw: f32,
}

#[derive(Debug, Clone)]
struct Instance {
    effect: u32,
    /// The source keeping it going, for a held one.
    key: Option<u64>,
    at: Vec3,
    scale: f32,
    age: f32,
    /// Constant-rate emitters give off particles until this age.
    until: f32,
    /// Each emitter's fraction of a particle owed.
    owed: Vec<f32>,
    particles: Vec<Particle>,
    /// Its turn in the world: the frame of what set it off (a launcher's
    /// muzzle, a rocket in flight), which its emitters' places and ways
    /// follow ([`Particles::turn_from`]); none for most.
    turn: Quat,
    /// Where its particles start: on its emitters' shapes, or about the
    /// camera for a record's ambient effect.
    placement: Placement,
    /// The ground under a terrain effect this frame
    /// ([`Particles::update_terrain`]).
    patch: Option<GroundPatch>,
    /// What it is attached to, and its place and turn on it
    /// ([`Particles::attach`]): each frame it takes the owner's transform
    /// ([`Particles::follow`]).
    owner: Option<(u64, Vec3, Quat)>,
    /// Where it was last step, and its velocity: its change of place over
    /// the step (the slot's +0x7B8).
    last_at: Option<Vec3>,
    velocity: Vec3,
    /// Its `ParticlesPerMeter` ([`EffectRun::per_metre`]).
    per_metre: f32,
    /// What it gives off over, for a mesh effect ([`Particles::spawn_mesh`]),
    /// and whether it still does (the slot's +0x7A5 bit 0x40).
    mesh: Option<(std::sync::Arc<MeshSource>, bool)>,
    /// The slot's strength (+0x7F0): 1 at start; a speed-gated effect's
    /// is set to 0 or 1 by its gate ([`Particles::set_strength`]). It
    /// scales the rate and a mesh effect's density.
    strength: f32,
    /// Its effect follows its owner's place only ([`EffectSpec::position_only`]).
    position_only: bool,
    /// Time since its mesh last gave off; it gives off once a
    /// [`MESH_FRAME`].
    mesh_clock: f32,
    /// The latest its emission may be kept up to by holding: its own run
    /// time for one that deletes itself ([`Particles::hold_mesh`]).
    cap: f32,
    /// The turn a mesh effect's faces take: its owner's whole turn, kept
    /// even when the effect itself follows the place only. From the 360
    /// code, `MeshEmit_Place` (0x821E9CB8) turns its points by the node
    /// and the object, not the slot's own transform.
    surface_turn: Quat,
}

/// Where an effect's particles start.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Placement {
    /// On its emitters' shapes about its place (the game's kind 0).
    Shape,
    /// About the camera, as a record's ambient effect (from the 360 code:
    /// kind 2, 0x821DA518, its starts at 0x821D9ED0): evenly over a disc of
    /// `radius` in the plane of the camera's right and forward ways,
    /// centred `height` along its down from the camera (the code offsets
    /// it by the cross of its first and third rows, right x forward, down
    /// in the game's left-handed frame), each particle flying out about
    /// the world's down as its emitter spreads it.
    AboutCamera { radius: f32, height: f32 },
    /// Over the ground about its place, as `Graphics.Effect.Terrain` asks
    /// (from the 360 code: kind 6, 0x821DA650): on a [`GroundPatch`] of
    /// half-size `radius`, each particle flying out about the ground's
    /// normal there, at most the patch's area times `density` a frame
    /// ([`GroundPatch::frame_count`]).
    Terrain { radius: f32, density: f32 },
    /// On the ground about the camera, as a record's ambient effect of
    /// type 1 (from the 360 code: kind 7, 0x821DA768, its starts at
    /// 0x821E6AD8): on a [`GroundPatch`] of half-size `radius` under the
    /// camera, `height` above the ground give or take `variance`, each
    /// particle flying out about the ground's normal there. The effect is
    /// moved to the camera every frame, as kind 2 is (0x821DA498).
    GroundAboutCamera {
        radius: f32,
        height: f32,
        variance: f32,
    },
}

/// `global_particle_rotorwash`, started over ground.
pub const ROTOR_WASH: u32 = 0xC782_04C1;
/// `global_particle_rotorwash_water`, started over water.
pub const ROTOR_WASH_WATER: u32 = 0xC05B_D005;
/// Below this height (+0x158 below 0x820B7B44) a helicopter blows up
/// a wash.
pub const ROTOR_WASH_HEIGHT: f32 = 15.0;
/// And only while its rotor value (vtable +100) is above this
/// (0x820BB468).
pub const ROTOR_WASH_SPIN: f32 = 0.1;
/// The wash's ground density (+0x78C, `ParticlesPerSqMeterScale`;
/// 0x820F9508).
pub const ROTOR_WASH_DENSITY: f32 = 0.04;

/// A helicopter's rotor wash this frame (from the 360 code: `HeliPhys`
/// vtable +0xC4, 0x8218C508, which the frame update 0x8221E340 calls
/// through 0x82272598 once a frame for every listener while dt > 0):
/// below [`ROTOR_WASH_HEIGHT`] with its rotor value above
/// [`ROTOR_WASH_SPIN`] it starts a new terrain effect (kind 6,
/// 0x821DA650) every frame, with no rate limit, of half-size
/// (h ÷ 15 × 0.6 + 0.4) × 30 and density [`ROTOR_WASH_DENSITY`]; the
/// water twin when its ground query found no ground (+0x15C, set in
/// 0x8218C7A0). Returns the template's name hash and the half-size.
///
/// Inferred: `height` (+0x158) is the height over the ground under it and
/// `spin` (vtable +100) the rotor's speed; what sets +0x158 is not read.
pub fn rotor_wash(height: f32, spin: f32, over_water: bool) -> Option<(u32, f32)> {
    if !(height < ROTOR_WASH_HEIGHT && spin > ROTOR_WASH_SPIN) {
        return None;
    }
    let size = (height / ROTOR_WASH_HEIGHT * 0.6 + 0.4) * 30.0;
    let template = if over_water {
        ROTOR_WASH_WATER
    } else {
        ROTOR_WASH
    };
    Some((template, size))
}

/// The ground under a terrain effect (from the 360 code, 0x821D9D40,
/// rebuilt every frame): the 12 points of a 4 by 4 grid without its
/// corners, over `[x - r, x + r]` by `[z - r, z + r]` in steps of `2r / 3`,
/// each the ground's height and normal there (the game's ground query,
/// 0x82194E20, gives both).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GroundPatch {
    /// Place and normal of each point, by [`GroundPatch::index`].
    pub points: [(Vec3, Vec3); 12],
}

impl GroundPatch {
    /// Point `(a, b)` of the grid (each 0..=3, not a corner): `a` along x
    /// (the outer loop of 0x821D9D40), `b` along z.
    pub fn index(a: usize, b: usize) -> usize {
        let skipped = match a {
            0 => 1,
            3 => 3,
            _ => 2,
        };
        a * 4 + b - skipped
    }

    /// The patch about `centre` of half-size `radius`, by `ground`: the
    /// height and normal at an (x, z). `None` if the query finds ground
    /// nowhere (the game marks such a patch unusable); a point it misses
    /// lies at the centre's height, facing up (invented: the game keeps
    /// whatever its query left there).
    pub fn build(
        centre: Vec3,
        radius: f32,
        ground: &dyn Fn(f32, f32) -> Option<(f32, Vec3)>,
    ) -> Option<Self> {
        let step = radius * 2.0 / 3.0;
        let mut points = [(Vec3::ZERO, Vec3::Y); 12];
        let mut any = false;
        for a in 0..4 {
            for b in 0..4 {
                if (a == 0 || a == 3) && (b == 0 || b == 3) {
                    continue;
                }
                let x = centre.x - radius + a as f32 * step;
                let z = centre.z - radius + b as f32 * step;
                let (y, n) = match ground(x, z) {
                    Some(hit) => {
                        any = true;
                        hit
                    }
                    None => (centre.y, Vec3::Y),
                };
                points[Self::index(a, b)] = (Vec3::new(x, y, z), n);
            }
        }
        any.then_some(Self { points })
    }

    /// The patch's 14 triangles, as 0x821E6EF8 walks them: a corner cell's
    /// one, and every other cell's two (split from `(a, b + 1)` to
    /// `(a + 1, b)`).
    pub fn triangles() -> Vec<[usize; 3]> {
        let i = Self::index;
        let mut out = Vec::with_capacity(14);
        for a in 0..3 {
            for b in 0..3 {
                match (a, b) {
                    (0, 0) => out.push([i(1, 1), i(0, 1), i(1, 0)]),
                    (0, 2) => out.push([i(1, 2), i(0, 2), i(1, 3)]),
                    (2, 0) => out.push([i(2, 1), i(2, 0), i(3, 1)]),
                    (2, 2) => out.push([i(2, 2), i(2, 3), i(3, 2)]),
                    _ => {
                        out.push([i(a + 1, b + 1), i(a, b + 1), i(a + 1, b)]);
                        out.push([i(a, b + 1), i(a, b), i(a + 1, b)]);
                    }
                }
            }
        }
        out
    }

    /// The size of the cross of triangle `t`'s two edges from its first
    /// point: twice its area, which is what the game counts by.
    fn weight(&self, t: [usize; 3]) -> f32 {
        let [p0, p1, p2] = t.map(|k| self.points[k].0);
        (p1 - p0).cross(p2 - p0).length()
    }

    /// The most particles a frame gives off over the patch (0x821E73A8):
    /// each triangle's weight times `density`, whole ones counted and the
    /// fraction carried on to the next triangle.
    pub fn frame_count(&self, density: f32) -> usize {
        let mut carry = 0.0f32;
        let mut count = 0;
        for t in Self::triangles() {
            carry += self.weight(t) * density;
            let whole = carry.floor();
            count += whole as usize;
            carry -= whole;
        }
        count
    }

    /// A start on the patch as kind 7 picks it (0x821E6AD8): cell `(a, b)`
    /// (each 0..=2) and its `second` or first triangle, then as
    /// [`start`](Self::start). `None` for the half a corner cell lacks,
    /// which the game draws again for (16 tries).
    pub fn start_in_cell(
        &self,
        a: usize,
        b: usize,
        second: bool,
        u: f32,
        v: f32,
    ) -> Option<(Vec3, Vec3)> {
        let i = Self::index;
        let t = match (a, b, second) {
            (0, 0, false) => [i(1, 1), i(0, 1), i(1, 0)],
            (0, 2, false) => [i(1, 2), i(0, 2), i(1, 3)],
            (2, 0, false) => [i(2, 1), i(2, 0), i(3, 1)],
            (2, 2, false) => [i(2, 2), i(2, 3), i(3, 2)],
            (0 | 2, 0 | 2, true) => return None,
            (_, _, false) => [i(a + 1, b + 1), i(a, b + 1), i(a + 1, b)],
            (_, _, true) => [i(a, b + 1), i(a, b), i(a + 1, b)],
        };
        Some(self.on_triangle(t, u, v))
    }

    /// `p0 + u e1 + v e2` on triangle `t`, `u` and `v` turned back into it
    /// when they add past 1, and the points' normals mixed the same way.
    fn on_triangle(&self, t: [usize; 3], u: f32, v: f32) -> (Vec3, Vec3) {
        let (u, v) = if u + v > 1.0 {
            (1.0 - u, 1.0 - v)
        } else {
            (u, v)
        };
        let [(p0, n0), (p1, n1), (p2, n2)] = t.map(|k| self.points[k]);
        (
            p0 + (p1 - p0) * u + (p2 - p0) * v,
            (n0 + (n1 - n0) * u + (n2 - n0) * v).normalize_or(Vec3::Y),
        )
    }

    /// A start on the patch for draws `pick`, `u` and `v` (each 0..1): a
    /// triangle by its weight, then `p0 + u e1 + v e2` with `u` and `v`
    /// turned back into the triangle when they add past 1, and the three
    /// points' normals mixed the same way, at unit length (0x821E6EF8).
    pub fn start(&self, pick: f32, u: f32, v: f32) -> (Vec3, Vec3) {
        let tris = Self::triangles();
        let total: f32 = tris.iter().map(|&t| self.weight(t)).sum();
        let mut left = pick * total;
        let mut chosen = tris[tris.len() - 1];
        for &t in &tris {
            let w = self.weight(t);
            if left <= w {
                chosen = t;
                break;
            }
            left -= w;
        }
        self.on_triangle(chosen, u, v)
    }
}

/// Effects running in the world.
#[derive(Debug, Clone, Default)]
pub struct Particles {
    instances: Vec<Instance>,
    seed: u32,
    /// Effects started, by hash, since the start.
    pub started: HashMap<u32, u32>,
    /// The camera's place and its right, up and forward ways, for the
    /// effects kept about it ([`Particles::set_camera`]).
    camera: Option<[Vec3; 4]>,
    /// The foliage-push pool's live sources this frame
    /// ([`Particles::set_push_sources`]), in pool order.
    push_sources: Vec<crate::foliage_push::Slot>,
    /// Held mesh effects that have run their life, by (key, effect), with
    /// the seconds since their source last asked ([`Particles::hold_mesh`]):
    /// not started again while it keeps asking.
    spent: HashMap<(u64, u32), f32>,
}

impl Particles {
    /// The foliage-push pool's sources for the next steps: the effects
    /// with a wind force take the nearest of them ([`pick_push_sources`])
    /// and their particles are pushed ([`source_push`]).
    pub fn set_push_sources(&mut self, pool: &crate::foliage_push::Pool) {
        self.push_sources.clear();
        self.push_sources.extend(pool.sources().copied());
    }

    /// Starts `effect` at `at`, `scale` times its size; constant-rate
    /// emitters run `seconds` ([`ONE_OFF`] if 0). False if the library
    /// has no such effect.
    pub fn spawn(
        &mut self,
        lib: &Library,
        effect: u32,
        at: Vec3,
        seconds: f32,
        scale: f32,
    ) -> bool {
        self.start(
            lib,
            effect,
            at,
            if seconds > 0.0 { seconds } else { ONE_OFF },
            scale,
        )
    }

    /// Starts `effect` at `at`, `scale` times its size, for as long as its
    /// template's record says ([`EffectRun`]): giving off particles for
    /// its `Duration`, and for one that deletes itself no longer than its
    /// own life, `Duration` give or take `DurationVar`.
    pub fn spawn_run(
        &mut self,
        lib: &Library,
        effect: u32,
        at: Vec3,
        run: EffectRun,
        scale: f32,
    ) -> bool {
        let until = if run.auto_delete {
            let life = run.duration + self.spread(run.var);
            life.min(run.duration)
        } else {
            run.duration
        };
        if !self.start(lib, effect, at, until.max(0.0), scale) {
            return false;
        }
        if let Some(i) = self.instances.last_mut() {
            i.per_metre = run.per_metre;
        }
        true
    }

    fn start(&mut self, lib: &Library, effect: u32, at: Vec3, until: f32, scale: f32) -> bool {
        let Some(spec) = lib.effects.get(&effect) else {
            return false;
        };
        *self.started.entry(effect).or_default() += 1;
        self.instances.push(Instance {
            effect,
            key: None,
            at,
            scale,
            age: 0.0,
            until,
            owed: vec![0.0; spec.emitters.len()],
            particles: Vec::new(),
            turn: Quat::IDENTITY,
            placement: Placement::Shape,
            patch: None,
            owner: None,
            last_at: None,
            velocity: Vec3::ZERO,
            per_metre: 0.0,
            mesh: None,
            strength: 1.0,
            position_only: spec.position_only,
            surface_turn: Quat::IDENTITY,
            cap: f32::INFINITY,
            mesh_clock: MESH_FRAME,
        });
        true
    }

    /// Turns the effects started since index `first` ([`running`]) to
    /// `turn`, the frame of what set them off: their emitters' places and
    /// ways are the effect's own, in that frame (a launcher's flash along
    /// its barrel, a rocket's smoke out of its tail). Left unturned, an
    /// effect's frame is the world's.
    ///
    /// [`running`]: Self::running
    pub fn turn_from(&mut self, first: usize, turn: Quat) {
        for i in self.instances.iter_mut().skip(first) {
            i.turn = turn;
        }
    }

    /// Turns held effect `key` of kind `effect` (as [`hold`](Self::hold)
    /// keeps it) to `turn`, as its source turns.
    pub fn turn_held(&mut self, key: u64, effect: u32, turn: Quat) {
        let held = |i: &&mut Instance| i.key == Some(key) && i.effect == effect;
        for i in self.instances.iter_mut().filter(held) {
            i.turn = turn;
        }
    }

    /// Attaches the effects started since index `first` ([`running`]) to
    /// `owner`, at `local` (place and turn on it): from the next
    /// [`follow`](Self::follow) on they take its whole transform, and a
    /// held one's later calls no longer place it. From the 360 code: an
    /// effect is linked to its object, hardpoint or bone (link table
    /// 0x83656008, `Effect_StartOnHardpoint` 0x8222FA68) and each frame
    /// takes its owner's world transform (0x821DBE70, 0x823F8370).
    ///
    /// [`running`]: Self::running
    pub fn attach(&mut self, first: usize, owner: u64, local: (Vec3, Quat)) {
        let (at, turn) = local;
        for i in self.instances.iter_mut().skip(first) {
            i.owner = Some((owner, at, turn));
        }
    }

    /// Stops the effects attached to `owner` that `effect` picks: they
    /// give off no more particles, and those living run out. From the 360
    /// code: `StopEmitter` (0x8222FD78) queues every effect linked to the
    /// object and made from the template for removal (kind 2, 0x822567D0);
    /// that its live particles run out rather than vanish is inferred.
    pub fn stop_owned(&mut self, owner: u64, effect: &dyn Fn(u32) -> bool) -> usize {
        let mut stopped = 0;
        for i in &mut self.instances {
            if i.owner.is_some_and(|(o, _, _)| o == owner) && effect(i.effect) {
                i.until = i.until.min(i.age);
                i.key = None;
                stopped += 1;
            }
        }
        stopped
    }

    /// Moves every attached effect to its owner's transform, where
    /// `place` gives it (world place and turn); one whose owner `place`
    /// doesn't know stays where it was. An effect that follows the place
    /// only ([`EffectSpec::position_only`], template flag 0x80) keeps its
    /// turn: a burning car's flames stay upright as it rolls over.
    pub fn follow(&mut self, place: &dyn Fn(u64) -> Option<(Vec3, Quat)>) {
        for i in &mut self.instances {
            let Some((owner, at, turn)) = i.owner else {
                continue;
            };
            if let Some((p, q)) = place(owner) {
                i.at = p + q * at;
                i.surface_turn = q * turn;
                if !i.position_only {
                    i.turn = i.surface_turn;
                }
            }
        }
    }

    /// Keeps `effect` going at `at` for source `key` (a fire, a smoking
    /// wreck): started on the first call, moved to `at` and kept up for
    /// [`HOLD`] more seconds on each later one. A held effect's keyed
    /// rates start over each time they run out.
    pub fn hold(&mut self, lib: &Library, key: u64, effect: u32, at: Vec3, scale: f32) -> bool {
        if let Some(i) = self
            .instances
            .iter_mut()
            .find(|i| i.key == Some(key) && i.effect == effect)
        {
            // An attached one is placed by its owner ([`Self::follow`]).
            if i.owner.is_none() {
                i.at = at;
            }
            i.until = i.age + HOLD;
            return true;
        }
        if !self.spawn(lib, effect, at, HOLD, scale) {
            return false;
        }
        if let Some(i) = self.instances.last_mut() {
            i.key = Some(key);
        }
        true
    }

    /// Starts every effect template `id` shows; how many it started. With
    /// `seconds` 0, each runs as long as the template's record says
    /// ([`spawn_run`](Self::spawn_run)), where the library knows it.
    pub fn spawn_template(
        &mut self,
        lib: &Library,
        id: u32,
        at: Vec3,
        seconds: f32,
        scale: f32,
    ) -> usize {
        let fx: Vec<u32> = lib.of_template(id).to_vec();
        fx.into_iter()
            .enumerate()
            .filter(|&(k, h)| match lib.run(id, k).filter(|_| seconds <= 0.0) {
                Some(run) => self.spawn_run(lib, h, at, run, scale),
                None => self.spawn(lib, h, at, seconds, scale),
            })
            .count()
    }

    /// Where the camera is and its right, up and forward ways, for the
    /// effects kept about it.
    pub fn set_camera(&mut self, eye: Vec3, right: Vec3, up: Vec3, forward: Vec3) {
        self.camera = Some([eye, right, up, forward]);
    }

    /// Starts template `id`'s effects at `at` as
    /// `Graphics.Effect.Terrain` does ([`Placement::Terrain`]); how many
    /// it started. Each runs as long as the template's record says.
    pub fn spawn_terrain(
        &mut self,
        lib: &Library,
        id: u32,
        at: Vec3,
        radius: f32,
        density: f32,
    ) -> usize {
        let n = self.spawn_template(lib, id, at, 0.0, 1.0);
        let from = self.instances.len() - n;
        for i in &mut self.instances[from..] {
            i.placement = Placement::Terrain {
                radius,
                density: density.max(0.0),
            };
        }
        n
    }

    /// Rebuilds the ground under every terrain effect, as the game does
    /// each frame (0x821DD6F0 calling 0x821D9D40), at most 64 a frame;
    /// `ground` gives the height and normal at an (x, z).
    pub fn update_terrain(&mut self, ground: &dyn Fn(f32, f32) -> Option<(f32, Vec3)>) {
        let mut built = 0;
        for i in &mut self.instances {
            // A terrain effect's about its place; an ambient one's under
            // the camera.
            let (centre, radius) = match (i.placement, self.camera) {
                (Placement::Terrain { radius, .. }, _) => (i.at, radius),
                (Placement::GroundAboutCamera { radius, .. }, Some([eye, ..])) => (eye, radius),
                _ => continue,
            };
            i.patch = if built < 64 {
                built += 1;
                GroundPatch::build(centre, radius, ground)
            } else {
                None
            };
        }
    }

    /// Starts `effect` about the camera for good, as a record's ambient
    /// effect ([`Placement::AboutCamera`]); false if the library has no
    /// such effect.
    pub fn spawn_about_camera(
        &mut self,
        lib: &Library,
        effect: u32,
        radius: f32,
        height: f32,
    ) -> bool {
        if !self.start(lib, effect, Vec3::ZERO, f32::INFINITY, 1.0) {
            return false;
        }
        if let Some(i) = self.instances.last_mut() {
            i.placement = Placement::AboutCamera { radius, height };
        }
        true
    }

    /// Starts `effect` on the ground about the camera for good, as a
    /// record's ambient effect of type 1
    /// ([`Placement::GroundAboutCamera`]); false if the library has no
    /// such effect.
    pub fn spawn_on_ground_about_camera(
        &mut self,
        lib: &Library,
        effect: u32,
        radius: f32,
        height: f32,
        variance: f32,
    ) -> bool {
        if !self.start(lib, effect, Vec3::ZERO, f32::INFINITY, 1.0) {
            return false;
        }
        if let Some(i) = self.instances.last_mut() {
            i.placement = Placement::GroundAboutCamera {
                radius,
                height,
                variance,
            };
        }
        true
    }

    /// Starts `effect` as a mesh effect over `source` (its owner's surface
    /// or box), placed and turned with its owner (`at`, `turn`), for as
    /// long as `run` says ([`Self::spawn_run`]). From the 360 code
    /// (0x8222FA68): such an effect gives off over the faces rather than
    /// its emitters' shapes.
    pub fn spawn_mesh(
        &mut self,
        lib: &Library,
        effect: u32,
        (at, turn): (Vec3, Quat),
        run: EffectRun,
        source: std::sync::Arc<MeshSource>,
    ) -> bool {
        if !self.spawn_run(lib, effect, at, run, 1.0) {
            return false;
        }
        if let Some(i) = self.instances.last_mut() {
            i.turn = turn;
            i.surface_turn = turn;
            i.mesh = Some((source, true));
            // A run time of 0 (no `AutoDelete`, `Duration` 0: the collapse
            // cover dust) keeps it giving off while it is 1 s old or less
            // (0x821DBE70, traced). Past that the 360 goes on while its
            // keep byte is set, which is inferred to mean live particles
            // and is not ported: it ends at 1 s.
            if !run.auto_delete && run.duration <= 0.0 {
                i.until = ZERO_RUN;
            }
        }
        true
    }

    /// Keeps mesh effect `effect` going over `source` for source `key`
    /// (a burning wreck's part state, a burning person): started on the
    /// first call as [`Self::spawn_mesh`] starts it, with its `run`; on
    /// each later one kept up for [`HOLD`] more seconds and given the
    /// surface as it now stands (parts shown or hidden since), without
    /// starting over. For a once-only effect (`EmissionDuration` not
    /// `Continuous`) a later call doesn't cover the surface again: the
    /// 360 code clears bit 0x40 once, and only a new start sets it.
    ///
    /// Holding never keeps it past its run: from the 360 code the part
    /// state's `StartEmitter` starts it once (0x8222FA68), and one with
    /// `AutoDelete` ends after `Duration` give or take `DurationVar`
    /// (0x821D7B10), whatever its state does after. Once run out it is not
    /// started again while its source goes on asking; a source that stops
    /// asking for [`HOLD`] seconds can start it afresh (a new state).
    pub fn hold_mesh(
        &mut self,
        lib: &Library,
        key: u64,
        effect: u32,
        place: (Vec3, Quat),
        run: EffectRun,
        source: std::sync::Arc<MeshSource>,
    ) -> bool {
        if let Some(i) = self
            .instances
            .iter_mut()
            .find(|i| i.key == Some(key) && i.effect == effect)
        {
            if i.owner.is_none() {
                (i.at, i.turn) = place;
                i.surface_turn = place.1;
            }
            i.until = (i.age + HOLD).min(i.cap);
            self.spent.insert((key, effect), 0.0);
            let live = i.mesh.as_ref().is_some_and(|(_, live)| *live);
            i.mesh = Some((source, live));
            return true;
        }
        if let Some(since) = self.spent.get_mut(&(key, effect)) {
            *since = 0.0;
            return true;
        }
        if !self.spawn_mesh(lib, effect, place, run, source) {
            return false;
        }
        if let Some(i) = self.instances.last_mut() {
            i.key = Some(key);
            // Its own run (with `AutoDelete`), or the first second of one
            // with a run time of 0 ([`ZERO_RUN`]): holding doesn't lift it.
            i.cap = if run.auto_delete || (run.duration <= 0.0) {
                i.until
            } else {
                f32::INFINITY
            };
            i.until = HOLD.min(i.cap);
        }
        self.spent.insert((key, effect), 0.0);
        true
    }

    /// Sets the strength (the slot's +0x7F0, 1 at start) of the effects
    /// attached to `owner` that `effect` picks; how many it set. From the
    /// 360 code: the speed gate (`Effects_RangeGatedStep` 0x82257B70)
    /// sets 1 inside its speeds and 0 outside; the rate (0x821DBE70) and a
    /// mesh effect's density (0x821D95F8) are multiplied by it, so at 0 an
    /// effect gives off nothing (bar `ParticlesPerMeter`'s share) and its
    /// particles live out their lives.
    pub fn set_strength(
        &mut self,
        owner: u64,
        effect: &dyn Fn(u32) -> bool,
        strength: f32,
    ) -> usize {
        let mut set = 0;
        for i in &mut self.instances {
            if i.owner.is_some_and(|(o, _, _)| o == owner) && effect(i.effect) {
                i.strength = strength.max(0.0);
                set += 1;
            }
        }
        set
    }

    /// Deletes every effect kept about the camera, its particles with it,
    /// as the game deletes a record's ambient effects on a change.
    pub fn clear_about_camera(&mut self) {
        self.instances.retain(|i| {
            !matches!(
                i.placement,
                Placement::AboutCamera { .. } | Placement::GroundAboutCamera { .. }
            )
        });
    }

    /// Drops every running effect, its particles with it: how many ran.
    /// A load resets the effects library so (from the 360 code: the reset
    /// 0x8230C740 calls the library's slot 9, 0x83133E7C; inferred: it
    /// drops the running effects).
    pub fn clear(&mut self) -> usize {
        let n = self.instances.len();
        self.instances.clear();
        n
    }

    /// Particles alive.
    pub fn live(&self) -> usize {
        self.instances.iter().map(|i| i.particles.len()).sum()
    }

    /// The mean velocity of effect `effect`'s live particles, m/s, and how
    /// many there are (for checks).
    pub fn drift(&self, effect: u32) -> (Vec3, usize) {
        let (sum, n) = self
            .instances
            .iter()
            .filter(|i| i.effect == effect)
            .flat_map(|i| &i.particles)
            .fold((Vec3::ZERO, 0), |(v, n), p| (v + p.velocity, n + 1));
        (sum / n.max(1) as f32, n)
    }

    /// Each running effect within `reach` metres of `at`: which, whether a
    /// source holds it, and how long ago it started, s (for checks).
    pub fn near(&self, at: Vec3, reach: f32) -> impl Iterator<Item = (u32, bool, f32)> + '_ {
        self.instances
            .iter()
            .filter(move |i| i.at.distance(at) <= reach)
            .map(|i| (i.effect, i.key.is_some() && i.age < i.until, i.age))
    }

    /// Effects still running.
    pub fn running(&self) -> usize {
        self.instances.len()
    }

    fn random(&mut self) -> f32 {
        // xorshift: cheap, and the same run to run.
        let mut x = self.seed.wrapping_add(0x9e37_79b9);
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.seed = x;
        (x >> 8) as f32 / (1u32 << 24) as f32
    }

    /// Plus or minus `var`.
    fn spread(&mut self, var: f32) -> f32 {
        (self.random() * 2.0 - 1.0) * var
    }

    /// Runs every effect `dt` seconds on.
    pub fn step(&mut self, lib: &Library, dt: f32) {
        self.spent.retain(|_, since| {
            *since += dt;
            *since <= HOLD
        });
        let mut total = self.live();
        let mut instances = std::mem::take(&mut self.instances);
        for inst in &mut instances {
            let Some(spec) = lib.effects.get(&inst.effect) else {
                inst.particles.clear();
                continue;
            };
            inst.age += dt;
            // Its velocity, its change of place since the last step
            // (0x821DBE70; the 360 divides by the mean of its last two
            // frame times).
            if dt > 0.0 {
                inst.velocity = inst.last_at.map_or(Vec3::ZERO, |l| (inst.at - l) / dt);
            }
            inst.last_at = Some(inst.at);
            // An effect kept about the camera moves with it (0x821DA498).
            if let (
                Placement::AboutCamera { .. } | Placement::GroundAboutCamera { .. },
                Some([eye, ..]),
            ) = (inst.placement, self.camera)
            {
                inst.at = eye;
            }
            let frame = inst.age * FRAME;
            // The effect's forces this frame ([`ForceSpec::live`]).
            let live: Vec<LiveForce> = spec
                .forces
                .iter()
                .map(|f| f.live(frame, inst.at, inst.scale))
                .collect();
            // The push sources it takes, from its box as its particles
            // left it last step, with its own place (0x821D8F20: the box
            // starts at the effect's place and its particles widen it as
            // they move); only with a wind force ([`pick_push_sources`]).
            let sources = if !self.push_sources.is_empty()
                && live.iter().any(|f| f.kind == ForceKind::Wind)
            {
                let (lo, hi) = inst
                    .particles
                    .iter()
                    .fold((inst.at, inst.at), |(lo, hi), p| {
                        (lo.min(p.at), hi.max(p.at))
                    });
                pick_push_sources(&self.push_sources, lo, hi)
            } else {
                Vec::new()
            };
            // Move and age what is there, by the effect's forces and push
            // sources ([`push_sourced`]).
            for p in &mut inst.particles {
                let e = &spec.emitters[usize::from(p.emitter)];
                p.age += dt;
                (p.velocity, p.at) = push_sourced(&live, e, p.at, p.velocity, p.draw, dt, &sources);
                p.turn += p.spin * dt;
            }
            inst.particles.retain(|p| p.age < p.life);
            // Give off new ones.
            let mut mesh_gave = false;
            // A mesh gives off once a 360 frame ([`MESH_FRAME`]); a step
            // short of one carries over (tolerance for the step's float).
            // At most once a step: the game steps at a fixed 1/60 s, so a
            // step longer than a 360 frame (which would lose counts) only
            // comes from a caller stepping coarser than that.
            let mesh_frame = inst.mesh_clock >= MESH_FRAME - 1e-4;
            if mesh_frame {
                inst.mesh_clock = (inst.mesh_clock - MESH_FRAME).max(0.0);
            }
            inst.mesh_clock = (inst.mesh_clock + dt).min(MESH_FRAME * 2.0);
            for (k, e) in spec.emitters.iter().enumerate() {
                let held = inst.key.is_some();
                let giving = if e.bursts() && !held {
                    inst.age <= e.burst_end()
                } else {
                    inst.age <= inst.until
                };
                if !giving || e.frames.is_empty() {
                    continue;
                }
                let clock = match (held, e.burst_end() * FRAME) {
                    (true, end) if end > 0.0 => frame % end,
                    _ => frame,
                };
                // owed += (rate x strength + ParticlesPerMeter x speed) x
                // dt, never below 0 (0x821DBE70; the strength is the
                // slot's, 1 unless a gate set it).
                let rate = (e.rate.at(clock) + self.spread(e.rate_var)).max(0.0);
                let rate = rate * inst.strength + inst.per_metre * inst.velocity.length();
                inst.owed[k] = (inst.owed[k] + rate * dt).max(0.0);
                // Over the ground (0x821D98B8, kind 6): only with more
                // than one owed and a patch, at most the patch's count a
                // frame, and what isn't given stays owed.
                if let Placement::Terrain { density, .. } = inst.placement {
                    let cap = inst
                        .patch
                        .map_or(0, |p| p.frame_count(density * inst.scale));
                    if inst.owed[k] > 1.0 {
                        let n = (inst.owed[k] as usize)
                            .min(cap)
                            .min(EMITTER_BUDGET)
                            .min(BUDGET.saturating_sub(total));
                        for _ in 0..n {
                            let mut p = self.emit(
                                e,
                                k as u16,
                                (inst.at, inst.turn),
                                inst.scale,
                                frame,
                                inst.placement,
                            );
                            if let Some(patch) = &inst.patch {
                                let (pick, u, v) = (self.random(), self.random(), self.random());
                                let (at, normal) = patch.start(pick, u, v);
                                // The effect's own height is added to the
                                // ground's (see `onto_ground`).
                                self.onto_ground(&mut p, e, at + Vec3::Y * inst.at.y, normal);
                            }
                            self.inherit(&mut p, e, frame, inst.velocity);
                            inst.particles.push(p);
                        }
                        total += n;
                        inst.owed[k] -= n as f32;
                    }
                    // Not without end: what a frame can't give is not
                    // kept past a budget's worth (invented bound).
                    inst.owed[k] = inst.owed[k].min(EMITTER_BUDGET as f32);
                    continue;
                }
                // On the ground about the camera (0x821D98B8, kind 7): the
                // whole particles owed, none without a patch; one height
                // for the emitter's frame, `height` give or take
                // `variance`; a cell and half of the patch drawn for each,
                // again (16 tries) on the half a corner cell lacks, the
                // frame's giving ended where all 16 miss.
                if let Placement::GroundAboutCamera {
                    height, variance, ..
                } = inst.placement
                {
                    let Some(patch) = inst.patch else {
                        inst.owed[k] = inst.owed[k].min(EMITTER_BUDGET as f32);
                        continue;
                    };
                    let lift = height + (self.random() - 0.5) * 2.0 * variance;
                    let n = (inst.owed[k] as usize)
                        .min(EMITTER_BUDGET)
                        .min(BUDGET.saturating_sub(total));
                    inst.owed[k] -= (inst.owed[k] as usize) as f32;
                    'giving: for _ in 0..n {
                        let mut tries = 16;
                        let (at, normal) = loop {
                            let a = ((self.random() * 3.0) as usize).min(2);
                            let b = ((self.random() * 3.0) as usize).min(2);
                            let second = self.random() >= 0.5;
                            let (u, v) = (self.random(), self.random());
                            if let Some(start) = patch.start_in_cell(a, b, second, u, v) {
                                break start;
                            }
                            tries -= 1;
                            if tries == 0 {
                                break 'giving;
                            }
                        };
                        let mut p = self.emit(
                            e,
                            k as u16,
                            (inst.at, inst.turn),
                            inst.scale,
                            frame,
                            inst.placement,
                        );
                        self.onto_ground(&mut p, e, at + Vec3::Y * lift, normal);
                        self.inherit(&mut p, e, frame, inst.velocity);
                        inst.particles.push(p);
                        total += 1;
                    }
                    continue;
                }
                // Over its object's surface (0x821D95F8, kinds 1, 4, 5):
                // only while it still gives off and more than nothing is
                // owed; what was given is taken off what is owed.
                if let Some((source, live)) = inst.mesh.clone() {
                    if live && mesh_frame && inst.owed[k] > 0.0 {
                        let limit = EMITTER_BUDGET.min(BUDGET.saturating_sub(total));
                        let strength = inst.strength;
                        let n = source.count(strength, &mut || self.random(), limit);
                        let points = source.place(strength, &mut || self.random(), n);
                        for &(at, normal) in &points {
                            let mut p = self.emit(
                                e,
                                k as u16,
                                (inst.at, inst.turn),
                                inst.scale,
                                frame,
                                inst.placement,
                            );
                            let mut world = inst.at + inst.surface_turn * at;
                            if source.boxed {
                                world.y -= source.lower;
                            }
                            self.onto_ground(&mut p, e, world, inst.surface_turn * normal);
                            self.inherit(&mut p, e, frame, inst.velocity);
                            inst.particles.push(p);
                        }
                        total += points.len();
                        mesh_gave |= !points.is_empty();
                        inst.owed[k] = (inst.owed[k] - points.len() as f32).max(0.0);
                    }
                    continue;
                }
                // One off its emitter's shape (kind 0) starts back along the
                // way the effect came since the last step, by a random part
                // of it: 0x821D98B8 takes `random x` the move its caller
                // (0x821D7E50) kept before turning it into the velocity.
                // Without it a moving fire leaves a clump a frame.
                let moved = match inst.placement {
                    Placement::AboutCamera { .. } => Vec3::ZERO,
                    _ => inst.velocity * dt,
                };
                let mut given = 0;
                while inst.owed[k] >= 1.0 {
                    inst.owed[k] -= 1.0;
                    if given >= EMITTER_BUDGET || total >= BUDGET {
                        continue;
                    }
                    given += 1;
                    let mut p = self.emit(
                        e,
                        k as u16,
                        (inst.at, inst.turn),
                        inst.scale,
                        frame,
                        inst.placement,
                    );
                    if moved != Vec3::ZERO {
                        p.at -= moved * self.random();
                    }
                    self.inherit(&mut p, e, frame, inst.velocity);
                    inst.particles.push(p);
                    total += 1;
                }
            }
            // A mesh effect given once (`EmissionDuration` not
            // `Continuous`) stops after the first step that gave any
            // (0x821DBE70 clears bit 0x40).
            if mesh_gave
                && let Some((source, live)) = &mut inst.mesh
                && !source.continuous
            {
                *live = false;
            }
        }
        // Done once nothing more will come and nothing is left.
        instances.retain(|inst| {
            let Some(spec) = lib.effects.get(&inst.effect) else {
                return false;
            };
            let more = spec.emitters.iter().any(|e| {
                if inst.key.is_some() {
                    inst.age <= inst.until
                } else if e.bursts() {
                    inst.age <= e.burst_end()
                } else {
                    inst.age <= inst.until && e.rate.at(0.0) > 0.0
                }
            });
            more || !inst.particles.is_empty()
        });
        self.instances = instances;
    }

    fn emit(
        &mut self,
        e: &EmitterSpec,
        emitter: u16,
        (at, turn): (Vec3, Quat),
        scale: f32,
        frame: f32,
        placement: Placement,
    ) -> Particle {
        let half = (e.spread.at(frame) + self.spread(e.spread_var)).to_radians();
        // A direction tilted from the axis by an angle even in 0 to `half`
        // (so crowding the axis, not even over the cap), then turned about
        // it by an even angle. From the 360 code (0x821D7880: two
        // quaternions from its sine table, the tilt `random x spread`, the
        // turn `random x 2 pi`).
        let tilt = self.random() * half;
        let (sin, cos) = tilt.sin_cos();
        let around = self.random() * std::f32::consts::TAU;
        let local = Vec3::new(sin * around.cos(), cos, sin * around.sin());
        // On its shape, flying out along the patch's normal (the patch's
        // own space turned as the emitter is); with no shape, at the
        // emitter, along its axis.
        // About the camera: a start on its disc, in the world, flying out
        // about the world's down.
        let about = match (placement, self.camera) {
            (Placement::AboutCamera { radius, height }, Some([eye, right, up, forward])) => {
                let r = self.random().sqrt() * radius;
                let (sin, cos) = (self.random() * std::f32::consts::TAU).sin_cos();
                Some(eye - up * height + (right * cos + forward * sin) * r)
            }
            _ => None,
        };
        // Its place, turn and scale at the effect's age (0x821E0A88: scale,
        // then turn, then place).
        let (offset, pose, scale3) = e.place_at(frame);
        let (start, axis) = match (about, self.on_shape(e)) {
            (Some(_), _) => (Vec3::ZERO, Vec3::NEG_Y),
            (None, Some((p, n))) => (pose * (p * scale3), pose * n),
            (None, None) => (Vec3::ZERO, pose * Vec3::Y),
        };
        // An effect set off in its source's frame is turned with it (not
        // one about the camera, whose start is the world's).
        let turn = if about.is_some() {
            Quat::IDENTITY
        } else {
            turn
        };
        let dir = turn * Quat::from_rotation_arc(Vec3::Y, axis.normalize_or(Vec3::Y)) * local;
        // Each a fresh draw on its spread, a speed not held above zero, a
        // life held at or above zero (from the 360 code: 0x821DF920,
        // 0x821DAE60).
        let speed = e.speed.at(frame) + self.spread(e.speed_var);
        let life = (e.life.at(frame) + self.spread(e.life_var)).max(0.0);
        Particle {
            at: about.unwrap_or(at + turn * (offset + start) * scale),
            velocity: dir * speed * scale,
            age: 0.0,
            life,
            scale,
            turn: self.spread(e.turn * 0.5).to_radians(),
            spin: e.spin.to_radians(),
            emitter,
            draw: (0.5 - (self.random() * 256.0).floor().min(255.0) / 255.0) * 2.0,
        }
    }

    /// Adds its effect's `velocity` times its emitter's inherited share
    /// (keyed at the effect's age, hundredths) to a fresh particle's
    /// velocity. From the 360 code (0x821D7E50). Inferred: the share is a
    /// percentage (the 0.01).
    fn inherit(&mut self, p: &mut Particle, e: &EmitterSpec, frame: f32, velocity: Vec3) {
        if velocity == Vec3::ZERO {
            return;
        }
        let share = e.inherit.at(frame) + self.spread(e.inherit_var);
        p.velocity += velocity * share * 0.01;
    }

    /// Puts a fresh particle at `at` on a ground patch, flying out about
    /// the ground's `normal` there as its emitter spreads it (0x821E6EF8,
    /// 0x821E6AD8: both store the start and the mixed normal as the
    /// particle's direction).
    ///
    /// `at`'s height is the ground's plus what the game adds. For kind 7
    /// that is the record's height (the code computes it in place). For
    /// kind 6 it is the fourth number the caller passes, read as the y of
    /// the effect's own place: the dust fall's script gives its point a y
    /// of 8, a height to fall from (inferred: the decompiler shows the
    /// value as the matrix's y, and which matrix isn't established).
    fn onto_ground(&mut self, p: &mut Particle, e: &EmitterSpec, at: Vec3, normal: Vec3) {
        let speed = p.velocity.length();
        let half = (e.spread.at(0.0)).to_radians();
        let tilt = self.random() * half;
        let (sin, cos) = tilt.sin_cos();
        let around = self.random() * std::f32::consts::TAU;
        let local = Vec3::new(sin * around.cos(), cos, sin * around.sin());
        p.at = at;
        p.velocity = Quat::from_rotation_arc(Vec3::Y, normal) * local * speed;
    }

    /// A point on emitter `e`'s shape, in the shape's own space, and the
    /// normal of the patch it is on: patches by their area, then a point
    /// within one as the game picks it. `None` for an emitter without a shape.
    fn on_shape(&mut self, e: &EmitterSpec) -> Option<(Vec3, Vec3)> {
        let total = e.shape.last()?.up_to;
        let pick = self.random() * total;
        let patch = e
            .shape
            .iter()
            .find(|p| p.up_to >= pick)
            .or(e.shape.last())?;
        // From the 360 code (`Emit_PlaceForKind` 0x821D98B8, kind 0): the
        // corner plus u along the first edge and v along the second, with
        // u = rand and v = rand x (1 - u). Not even over the triangle:
        // points crowd the far end of the second edge, as the game's do.
        let u = self.random();
        let v = self.random() * (1.0 - u);
        let [a, b, c] = patch.corners;
        Some((a + (b - a) * u + (c - a) * v, patch.normal))
    }

    /// Every live particle's position, for measurements.
    pub fn positions(&self) -> Vec<Vec3> {
        self.instances
            .iter()
            .flat_map(|i| i.particles.iter().map(|p| p.at))
            .collect()
    }
    /// How far the particles sit from `centre` on average, metres (0 with
    /// none): a measure of an effect's spread, for the logs.
    pub fn mean_distance(&self, centre: Vec3) -> f32 {
        let all: Vec<f32> = self
            .instances
            .iter()
            .flat_map(|i| i.particles.iter().map(|p| p.at.distance(centre)))
            .collect();
        if all.is_empty() {
            0.0
        } else {
            all.iter().sum::<f32>() / all.len() as f32
        }
    }

    /// Every particle as a sprite.
    pub fn sprites(&self, lib: &Library, out: &mut Vec<Sprite>) {
        for inst in &self.instances {
            let Some(spec) = lib.effects.get(&inst.effect) else {
                continue;
            };
            for p in &inst.particles {
                let e = &spec.emitters[usize::from(p.emitter)];
                if let Some(s) = sprite(e, p.at, p.age / p.life, p.scale, p.draw, p.turn) {
                    out.push(s);
                }
            }
        }
    }
}

/// Emitter `e`'s particle `t` (0 to 1) through its life, its draw `draw`,
/// its effect drawn `scale` times its size.
///
/// From the 360 code (its sprite fill, 0x821E3F38): the width is the size
/// keys at `99 t` plus the size spread times the particle's draw
/// (0x821DFEF0); the colour runs between the key at `99 t` and the next
/// by the fraction between, in steps of 1/255, the brightness factor
/// that of the lower key (0x821E2C98).
fn sprite(e: &EmitterSpec, at: Vec3, t: f32, scale: f32, draw: f32, turn: f32) -> Option<Sprite> {
    let t = t.clamp(0.0, 1.0);
    let n = e.frames.len();
    let uv = *e
        .frames
        .get(((t * n as f32) as usize).min(n.checked_sub(1)?))?;
    let size = (e.size.at(t * 99.0) + draw * e.size_var) * scale;
    let last = e.colour.len().checked_sub(1)?;
    let at99 = t * 99.0;
    let i = (at99 as usize).min(last);
    let key = e.colour.get(i)?;
    let next = e.colour.get((i + 1).min(last))?;
    let step = ((at99 - i as f32) * 255.0) as i32;
    let blend = |a: u8, b: u8| ((((i32::from(b) - i32::from(a)) * step) >> 8) + i32::from(a)) as u8;
    let ([r0, g0, b0, a0], [r1, g1, b1, a1]) = (key.rgba(), next.rgba());
    let [r, g, b, a] = [blend(r0, r1), blend(g0, g1), blend(b0, b1), blend(a0, a1)];
    let gain = key.intensity.abs();
    // A glow's colour stays a display value, as the game's particle shader
    // takes it (346: the key's colour times its brightness factor): the
    // renderer adds glows in display values (its glow layer).
    let glow = key.intensity < 0.0;
    let lin = |c: u8| {
        if glow {
            f32::from(c) / 255.0 * gain
        } else {
            srgb_to_linear(f32::from(c) / 255.0) * gain
        }
    };
    Some(Sprite {
        at,
        size,
        turn,
        uv,
        colour: [lin(r), lin(g), lin(b), f32::from(a) / 255.0],
        glow,
    })
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Flat ground at height 2.
    fn flat(_: f32, _: f32) -> Option<(f32, Vec3)> {
        Some((2.0, Vec3::Y))
    }

    #[test]
    fn a_ground_patch_is_a_grid_without_its_corners() {
        // 0x821D9D40: 12 points over [x - r, x + r] in steps of 2r / 3.
        let p = GroundPatch::build(Vec3::new(10.0, 0.0, -5.0), 3.0, &flat).unwrap();
        let idx: Vec<usize> = (0..4)
            .flat_map(|a| (0..4).map(move |b| (a, b)))
            .filter(|&(a, b)| !((a == 0 || a == 3) && (b == 0 || b == 3)))
            .map(|(a, b)| GroundPatch::index(a, b))
            .collect();
        assert_eq!(idx, (0..12).collect::<Vec<_>>());
        assert_eq!(
            p.points[GroundPatch::index(0, 1)].0,
            Vec3::new(7.0, 2.0, -6.0)
        );
        assert_eq!(
            p.points[GroundPatch::index(3, 2)].0,
            Vec3::new(13.0, 2.0, -4.0)
        );
        // No ground anywhere: no patch.
        assert!(GroundPatch::build(Vec3::ZERO, 3.0, &|_, _| None).is_none());
    }

    #[test]
    fn a_ground_patch_counts_by_its_triangles_cross_products() {
        // 0x821E73A8: 14 triangles, each counted by the cross of its
        // edges (twice its area). Flat, r = 3: cells of 2 by 2, so each
        // triangle weighs 4 and the patch 56.
        let p = GroundPatch::build(Vec3::ZERO, 3.0, &flat).unwrap();
        assert_eq!(GroundPatch::triangles().len(), 14);
        assert_eq!(p.frame_count(1.0), 56);
        // The fraction carries from triangle to triangle: 14 x 0.4 = 5.6.
        assert_eq!(p.frame_count(0.1), 5);
        // The dust fall's call: radius 20, density 0.005.
        let dust = GroundPatch::build(Vec3::ZERO, 20.0, &flat).unwrap();
        assert_eq!(dust.frame_count(0.005), 12);
    }

    #[test]
    fn a_start_on_the_patch_lies_on_it_with_the_grounds_normal() {
        let slope = |x: f32, _: f32| Some((x * 0.5, Vec3::new(-0.5, 1.0, 0.0).normalize()));
        let p = GroundPatch::build(Vec3::ZERO, 3.0, &slope).unwrap();
        for k in 0..50 {
            let f = k as f32 / 50.0;
            let (at, n) = p.start(f, (f * 7.0).fract(), (f * 13.0).fract());
            assert!(at.x.abs() <= 3.0 + 1e-4 && at.z.abs() <= 3.0 + 1e-4);
            assert!((at.y - at.x * 0.5).abs() < 1e-4);
            assert!((n - Vec3::new(-0.5, 1.0, 0.0).normalize()).length() < 1e-4);
        }
    }

    #[test]
    fn the_camera_fade_runs_from_far_to_near() {
        let on = [2.25, 1.25, 1.0];
        assert_eq!(camera_fade(10.0, on), 1.0);
        assert_eq!(camera_fade(2.25, on), 1.0);
        assert!((camera_fade(1.75, on) - 0.5).abs() < 1e-4);
        assert_eq!(camera_fade(1.25, on), 0.0);
        assert_eq!(camera_fade(-3.0, on), 0.0);
        // Off: whole to within 0.1 m of the camera.
        let off = [0.1, 0.0, 0.1];
        assert_eq!(camera_fade(1.3, off), 1.0);
        assert!((camera_fade(0.05, off) - 0.5).abs() < 1e-4);
        assert_eq!(camera_fade(0.0, off), 0.0);
        // Kept as 16 bits: steps of 1/65535.
        let v = camera_fade(1.25 + 0.3, on) * 65535.0;
        assert_eq!(v, v.trunc());
    }

    fn keyed(keys: &[(f32, f32)]) -> Attr {
        Attr {
            keys: keys.to_vec(),
            ..zero(0)
        }
    }

    fn plain(v: f32) -> Attr {
        Attr {
            value: v.to_le_bytes(),
            ..zero(0)
        }
    }

    fn key(rgba: [u8; 4], intensity: f32) -> ColourKey {
        let [r, g, b, a] = rgba;
        ColourKey {
            bgra: [b, g, r, a],
            intensity,
            unknown_6: 0.0,
        }
    }

    /// A grenade-like burst: 300 a second for the first 6 frames (0.1 s at
    /// [`FRAME`]), then none; particles live 1 s.
    fn burst() -> EmitterSpec {
        EmitterSpec {
            offset: Vec3::Y,
            pose: Quat::IDENTITY,
            axis: Vec3::Y,
            scale3: Vec3::ONE,
            keyed: None,
            shape: Vec::new(),
            size: keyed(&[(0.0, 1.0), (99.0, 3.0)]),
            size_var: 0.0,
            life: plain(1.0),
            life_var: 0.0,
            rate: keyed(&[(0.0, 300.0), (6.0, 300.0), (6.0, 0.0)]),
            rate_var: 0.0,
            speed: plain(0.0),
            speed_var: 0.0,
            spread: plain(0.0),
            spread_var: 0.0,
            inherit: plain(0.0),
            inherit_var: 0.0,
            mass: Spread {
                value: 1.0,
                var: 0.0,
            },
            gravity: Spread::default(),
            drag: Spread::default(),
            wind: Spread::default(),
            attract: Spread::default(),
            swirl: Spread::default(),
            turn: 0.0,
            spin: 0.0,
            frames: vec![[0.0, 0.0, 0.5, 0.5], [0.5, 0.0, 0.5, 0.5]],
            textures: 2,
            found: 2,
            colour: (0..100).map(|_| key([255, 128, 0, 255], -10.0)).collect(),
        }
    }

    fn library(e: EmitterSpec) -> Library {
        library_with(e, Vec::new())
    }

    fn force(kind: ForceKind, strength: f32) -> ForceSpec {
        ForceSpec {
            kind,
            tagged: true,
            strength: plain(strength),
            radius: plain(0.0),
            range: plain(0.0),
            decay: plain(0.0),
            radial: plain(0.0),
            local: plain(0.0),
            position: [plain(0.0), plain(0.0), plain(0.0)],
            turn: [plain(0.0), plain(0.0), plain(0.0)],
        }
    }

    /// The per-frame setup as the 360 code has it: a gravity points down
    /// its frame (turned 90 degrees about z, along +x), others up; a drag's
    /// strength is strength x pi x radius squared; a wind takes the
    /// world's wind, of which the alpha has none.
    #[test]
    fn each_kinds_frame_setup_follows_the_360_code() {
        let mut g = force(ForceKind::Gravity, 4.0);
        let live = g.live(0.0, Vec3::new(1.0, 2.0, 3.0), 1.0);
        assert!(live.direction.abs_diff_eq(Vec3::NEG_Y, 1e-5));
        assert_eq!(live.at, Vec3::new(1.0, 2.0, 3.0));
        g.turn[2] = plain(90.0);
        assert!(
            g.live(0.0, Vec3::ZERO, 1.0)
                .direction
                .abs_diff_eq(Vec3::X, 1e-5)
        );
        let up = force(ForceKind::Attractor, 1.0).live(0.0, Vec3::ZERO, 1.0);
        assert!(up.direction.abs_diff_eq(Vec3::Y, 1e-5));
        let mut d = force(ForceKind::Drag, 20.0);
        d.radius = plain(0.1);
        let k = d.live(0.0, Vec3::ZERO, 1.0).strength;
        assert!((k - 20.0 * std::f32::consts::PI * 0.01).abs() < 1e-5, "{k}");
        assert_eq!(
            force(ForceKind::Wind, 5.0)
                .live(0.0, Vec3::ZERO, 1.0)
                .strength,
            0.0
        );
        // Keyed settings are read at the effect's time.
        let mut timed = force(ForceKind::Gravity, 0.0);
        timed.strength = keyed(&[(0.0, 0.0), (10.0, 10.0)]);
        assert!((timed.live(5.0, Vec3::ZERO, 1.0).strength - 5.0).abs() < 1e-5);
    }

    fn spread(value: f32) -> Spread {
        Spread { value, var: 0.0 }
    }

    /// The 360 particle step (0x827DD6A0) for each kind, worked by hand:
    /// mass 2, `dt` 0.1, a particle 2 m out along x moving 4 m/s along z.
    #[test]
    fn each_kind_moves_a_particle_as_the_360_step_does() {
        let mut e = burst();
        e.mass = spread(2.0);
        e.gravity = spread(0.5);
        e.drag = spread(1.0);
        e.wind = spread(0.5);
        e.attract = spread(1.0);
        e.swirl = spread(1.0);
        let dt = 0.1;
        let at = Vec3::new(2.0, 0.0, 0.0);
        let v = Vec3::new(0.0, 0.0, 4.0);
        let live = |f: ForceSpec| f.live(0.0, Vec3::ZERO, 1.0);
        let step = |f: &[LiveForce], at: Vec3| push(f, &e, at, v, 0.0, dt).0;
        let near = |a: Vec3, b: Vec3| a.abs_diff_eq(b, 1e-4);
        // No forces: unchanged, and the place moves on by v dt.
        assert_eq!(push(&[], &e, at, v, 0.0, dt), (v, at + v * dt));
        // Gravity: down x 0.5 x 10 x mass 2 = 10 N on 2 kg.
        let g = step(&[live(force(ForceKind::Gravity, 10.0))], at);
        assert!(near(g, Vec3::new(0.0, -0.5, 4.0)), "{g}");
        // Drag 20 pi (radius 1) would stop it past still: cut to m / (s dt)
        // = 5, so v + (-5 x 4 x v) x 0.05 / 1.25 = v / 5.
        let mut drag = force(ForceKind::Drag, 20.0);
        drag.radius = plain(1.0);
        assert!(near(step(&[live(drag)], at), v * 0.2));
        // A light drag: k = 0.01 pi, uncut.
        let mut light = force(ForceKind::Drag, 1.0);
        light.radius = plain(0.1);
        let k = 0.01 * std::f32::consts::PI;
        let want = v + (-v * k * 4.0) * 0.05 / (1.0 + k * 0.05);
        assert!(near(step(&[live(light.clone())], at), want));
        // Wind: along its way by strength 4 x 0.5 = 2 N; its square root
        // (2) doubles the light drag.
        let mut wind = live(force(ForceKind::Wind, 0.0));
        wind.direction = Vec3::X;
        wind.strength = 4.0;
        assert!(near(step(&[wind], at), v + Vec3::X * 0.1));
        let k2 = 2.0 * k;
        let want = v + (Vec3::X * 2.0 - v * k2 * 4.0) * 0.05 / (1.0 + k2 * 0.05);
        assert!(near(step(&[wind, live(light)], at), want));
        // A local attractor, strength 3, range 4, decay 1, 2 m off: pushed
        // out by r x 3 x (1 - 2/4) / (2^3 + 1); nothing past its range; a
        // decay of -1 fades by (d/R)^1 = 0.5 instead (0 less the decay).
        let mut pull = force(ForceKind::Attractor, 3.0);
        pull.range = plain(4.0);
        pull.decay = plain(1.0);
        pull.local = plain(1.0);
        let a = step(&[live(pull.clone())], at);
        assert!(near(a, v + Vec3::X * (2.0 * 1.5 / 9.0 * 0.05)), "{a}");
        assert_eq!(step(&[live(pull.clone())], Vec3::X * 5.0), v);
        pull.decay = plain(-1.0);
        let a = step(&[live(pull.clone())], at);
        assert!(near(a, v + Vec3::X * (2.0 * 3.0 * 0.5 / 9.0 * 0.05)), "{a}");
        // Not local: r x 3 / (d^2 + 1), no range.
        pull.local = plain(0.0);
        let a = step(&[live(pull)], at);
        assert!(near(a, v + Vec3::X * (2.0 * 3.0 / 5.0 * 0.05)), "{a}");
        // A vortex, not local: (radial r/d + r x v) x 3 / 9; r x v =
        // (0, -8, 0).
        let mut swirl = force(ForceKind::Vortex, 3.0);
        swirl.radial = plain(1.0);
        let s = step(&[live(swirl.clone())], at);
        assert!(near(s, v + Vec3::new(1.0, -8.0, 0.0) / 3.0 * 0.05), "{s}");
        // Local, range 4, decay 1, the particle 2 m up y: strength 8 x
        // fade 0.5 = 4 turns v about x, w x v = (4, 0, 0) x (0, 0, 4) =
        // (0, -16, 0); radial 1 pushes out along y by 5.
        swirl.local = plain(1.0);
        swirl.range = plain(4.0);
        swirl.decay = plain(1.0);
        swirl.strength = plain(8.0);
        let up = Vec3::new(0.0, 2.0, 0.0);
        let s = step(&[live(swirl.clone())], up);
        assert!(near(s, v + Vec3::new(0.0, 5.0 - 16.0, 0.0) * 0.05), "{s}");
        // Strength x fade 1.5: the 360 select by the bits of 2^32 leaves
        // about 1e-29, so no turn, only the push out.
        swirl.strength = plain(3.0);
        let s = step(&[live(swirl)], up);
        assert!(near(s, v + Vec3::new(0.0, 5.0, 0.0) * 0.05), "{s}");
        assert_eq!(masked(4.0, true), 4.0);
        assert!(masked(1.5, true) < 1e-20);
        assert!(masked(2.0, false).abs() < 1e-20);
    }

    /// Each particle takes its own draw on every spread.
    #[test]
    fn spreads_take_the_particle_s_draw() {
        let s = Spread {
            value: 2.0,
            var: 0.5,
        };
        assert_eq!(s.at(1.0), 2.5);
        assert_eq!(s.at(-1.0), 1.5);
        let lib = library(burst());
        let mut p = Particles::default();
        p.spawn(&lib, 7, Vec3::ZERO, 0.0, 1.0);
        p.step(&lib, 0.1);
        let draws: Vec<f32> = p.instances[0].particles.iter().map(|q| q.draw).collect();
        assert!(draws.iter().all(|d| (-1.0..=1.0).contains(d)));
        assert!(draws.iter().any(|d| *d > 0.2) && draws.iter().any(|d| *d < -0.2));
    }

    /// An effect with forces moves by them.
    #[test]
    fn an_effect_with_forces_moves_by_them() {
        let mut e = burst();
        e.gravity = Spread {
            value: 1.0,
            var: 0.0,
        };
        e.speed = plain(0.0);
        let lib = library_with(e.clone(), vec![force(ForceKind::Gravity, -2.0)]);
        let mut p = Particles::default();
        p.spawn(&lib, 7, Vec3::ZERO, 0.0, 1.0);
        for _ in 0..10 {
            p.step(&lib, 0.05);
        }
        // Strength -2 along down: up at 2 m/s2.
        let q = &p.instances[0].particles[0];
        assert!(
            q.velocity.y > 0.0 && (q.velocity.y - 2.0 * 0.5).abs() < 0.11,
            "{:?}",
            q.velocity
        );
    }

    fn source(x: f32, strength: f32, radius: f32) -> crate::foliage_push::Slot {
        crate::foliage_push::Slot {
            position: Vec3::new(x, 1.0, 1.0),
            strength,
            radius,
            id: 0,
            held: false,
        }
    }

    /// `Effect_CalcBounds` (0x821D8D28): a box from 0 to 2 has its middle
    /// at 1 and reaches 3^0.5. Sources past their radius plus that are
    /// left out; the first four fill the slots, strength cut to 1 x 1000;
    /// a nearer one then takes the first slot holding a farther one, not
    /// the farthest; one farther than all is left out.
    #[test]
    fn an_effect_takes_its_push_sources_as_the_360_does() {
        let reach = 3.0f32.sqrt();
        let mut pool = vec![
            source(1.0 + reach + 2.0, 1.0, 1.9), // just out of reach
            source(5.0, 0.5, 5.0),               // 4 m: slot 0
            source(3.0, 2.0, 5.0),               // 2 m: slot 1, cut to 1
            source(7.0, 1.0, 9.0),               // 6 m: slot 2
            source(4.0, 1.0, 5.0),               // 3 m: slot 3
        ];
        let picked = pick_push_sources(&pool, Vec3::ZERO, Vec3::splat(2.0));
        let xs: Vec<f32> = picked.iter().map(|s| s.at.x).collect();
        assert_eq!(xs, [5.0, 3.0, 7.0, 4.0]);
        assert_eq!(picked[0].strength, 500.0);
        assert_eq!(picked[1].strength, PUSH_SCALE);
        assert_eq!(picked[0].radius, 5.0);
        // 2.5 m: slot 0 (4 m) is the first farther, though slot 2 (6 m) is
        // the farthest.
        pool.push(source(3.5, 1.0, 5.0));
        // 10 m: farther than all, left out.
        pool.push(source(11.0, 1.0, 20.0));
        let picked = pick_push_sources(&pool, Vec3::ZERO, Vec3::splat(2.0));
        let xs: Vec<f32> = picked.iter().map(|s| s.at.x).collect();
        assert_eq!(xs, [3.5, 3.0, 7.0, 4.0]);
    }

    /// The particle step's source loop (0x827DE510): 2 m from a source of
    /// strength 1000 and radius 4, response 0.5: 2 x 1000 x (1 - 2/4) x
    /// 0.5 / (1 + 4) = 100 along the way out; nothing past the radius.
    #[test]
    fn a_push_source_pushes_a_particle_as_the_360_step_does() {
        let s = PushSlot {
            at: Vec3::ZERO,
            radius: 4.0,
            strength: PUSH_SCALE,
        };
        let f = source_push(&[s], Vec3::new(2.0, 0.0, 0.0), 0.5);
        assert!(f.abs_diff_eq(Vec3::new(100.0, 0.0, 0.0), 1e-3), "{f}");
        assert_eq!(source_push(&[s], Vec3::new(0.0, 4.5, 0.0), 0.5), Vec3::ZERO);
        // Two sources add up.
        let both = source_push(&[s, s], Vec3::new(2.0, 0.0, 0.0), 0.5);
        assert!(both.abs_diff_eq(f * 2.0, 1e-3));
        // In the step: mass 2, dt 0.1, still: 100 N gives 5 m/s. Only an
        // effect with a wind force responds (the wind case sets the
        // response), even with the world's wind at 0 as the alpha has it.
        let mut e = burst();
        e.mass = spread(2.0);
        e.wind = spread(0.5);
        let at = Vec3::new(2.0, 0.0, 0.0);
        let wind = force(ForceKind::Wind, 1.0).live(0.0, Vec3::ZERO, 1.0);
        let (v, _) = push_sourced(&[wind], &e, at, Vec3::ZERO, 0.0, 0.1, &[s]);
        assert!(v.abs_diff_eq(Vec3::new(5.0, 0.0, 0.0), 1e-3), "{v}");
        let gravity = force(ForceKind::Gravity, 0.0).live(0.0, Vec3::ZERO, 1.0);
        let (v, _) = push_sourced(&[gravity], &e, at, Vec3::ZERO, 0.0, 0.1, &[s]);
        assert_eq!(v, Vec3::ZERO);
    }

    /// In [`Particles::step`]: a source beside a running effect pushes the
    /// particles of an effect with a wind force away from it, and not
    /// those of one without.
    #[test]
    fn push_sources_move_only_wind_carried_particles() {
        let mut e = burst();
        e.speed = plain(0.0);
        e.wind = spread(1.0);
        let run = |forces: Vec<ForceSpec>| {
            let lib = library_with(e.clone(), forces);
            let mut p = Particles::default();
            let mut pool = crate::foliage_push::Pool::default();
            pool.add(Vec3::new(-1.0, 0.0, 0.0), 1.0, 5.0, false);
            p.set_push_sources(&pool);
            p.spawn(&lib, 7, Vec3::ZERO, 0.0, 1.0);
            for _ in 0..5 {
                p.step(&lib, 0.05);
            }
            p.instances[0].particles[0].velocity
        };
        let pushed = run(vec![force(ForceKind::Wind, 0.0)]);
        assert!(pushed.x > 1.0, "{pushed}");
        let still = run(vec![force(ForceKind::Drag, 0.0)]);
        assert_eq!(still, Vec3::ZERO);
    }

    fn library_with(e: EmitterSpec, forces: Vec<ForceSpec>) -> Library {
        Library {
            effects: HashMap::from([(
                7,
                EffectSpec {
                    hash: 7,
                    emitters: vec![e],
                    forces,
                    position_only: false,
                },
            )]),
            by_template: HashMap::from([(0x8000_0001, vec![7, 99])]),
            ..Library::default()
        }
    }

    /// A keyed `TRFM` is read at the effect's age, as 0x821E0A88 reads it
    /// each time it gives off: rising 10 m over its first second (60
    /// frames) and turning a quarter about up, with a scale of 2 along x,
    /// the shape's point (1, 0, 0) starts 2 m out along -z and 10 m up
    /// at frame 60, and at the origin's place at frame 0.
    #[test]
    fn a_keyed_emitter_transform_is_read_at_the_effects_age() {
        let mut nine: [Attr; 9] = std::array::from_fn(|_| plain(0.0));
        nine[1] = keyed(&[(0.0, 0.0), (60.0, 10.0)]);
        nine[4] = keyed(&[(0.0, 0.0), (60.0, 90.0)]);
        nine[6] = plain(2.0);
        nine[7] = plain(1.0);
        nine[8] = plain(1.0);
        let mut e = burst();
        e.keyed = Some(Box::new(nine));
        let (at, turn, scale) = e.place_at(60.0);
        assert!(at.abs_diff_eq(Vec3::new(0.0, 10.0, 0.0), 1e-4), "{at:?}");
        let point = turn * (Vec3::X * scale);
        assert!(
            point.abs_diff_eq(Vec3::new(0.0, 0.0, -2.0), 1e-4),
            "{point:?}"
        );
        let (at0, turn0, _) = e.place_at(0.0);
        assert_eq!(at0, Vec3::ZERO);
        assert!(turn0.abs_diff_eq(Quat::IDENTITY, 1e-6));
        // Unkeyed: as read.
        e.keyed = None;
        assert_eq!(e.place_at(60.0), (Vec3::Y, Quat::IDENTITY, Vec3::ONE));
    }

    /// Where on its triangle a particle starts, as the 360 picks it
    /// (0x821D98B8): u = rand along the first edge, v = rand x (1 - u)
    /// along the second. On the triangle (0, X, Z) the mean point is
    /// (1/2, 0, 1/4), where an even pick's would be (1/3, 0, 1/3); every
    /// point stays on the triangle.
    #[test]
    fn a_shape_point_is_picked_as_the_game_picks_it() {
        let mut e = burst();
        e.shape = vec![Patch {
            corners: [Vec3::ZERO, Vec3::X, Vec3::Z],
            normal: Vec3::Y,
            up_to: 0.5,
        }];
        let mut p = Particles::default();
        let n = 20_000;
        let mut sum = Vec3::ZERO;
        for _ in 0..n {
            let (at, normal) = p.on_shape(&e).expect("a shape");
            assert_eq!(normal, Vec3::Y);
            assert!(
                at.x >= 0.0 && at.z >= 0.0 && at.x + at.z <= 1.0 + 1e-5,
                "{at:?}"
            );
            sum += at;
        }
        let mean = sum / n as f32;
        assert!((mean.x - 0.5).abs() < 0.01, "{mean:?}");
        assert!((mean.z - 0.25).abs() < 0.01, "{mean:?}");
        assert_eq!(mean.y, 0.0);
    }

    /// An emitter with a shape of two patches, one four times the other's
    /// area and 10 m up, turned a quarter about Y: particles start on the
    /// patches (turned), four in five on the big one, and fly out along
    /// the patch's turned normal.
    #[test]
    fn particles_start_on_their_shape_by_area_and_leave_along_its_normal() {
        let mut e = burst();
        e.offset = Vec3::ZERO;
        e.speed = plain(2.0);
        e.pose = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        // The small patch lies in the XZ plane at the origin, normal +Y;
        // the big one in the XY plane 10 m up, normal +Z.
        e.shape = vec![
            Patch {
                corners: [Vec3::ZERO, Vec3::X, Vec3::Z],
                normal: Vec3::Y,
                up_to: 0.5,
            },
            Patch {
                corners: [
                    Vec3::new(0.0, 10.0, 0.0),
                    Vec3::new(2.0, 10.0, 0.0),
                    Vec3::new(0.0, 12.0, 0.0),
                ],
                normal: Vec3::Z,
                up_to: 2.5,
            },
        ];
        let lib = library(e);
        let mut p = Particles::default();
        p.spawn(&lib, 7, Vec3::new(100.0, 0.0, 0.0), 0.0, 1.0);
        p.step(&lib, 0.1);
        let (mut small, mut big) = (0, 0);
        for q in &p.instances[0].particles {
            let local = Vec3::new(100.0, 0.0, 0.0) - q.at;
            if q.at.y < 1.0 {
                small += 1;
                // Turned a quarter about Y, the XZ patch stays in XZ,
                // within its triangle's reach, flying up.
                assert!(local.length() <= 1.0 + 1e-3, "{:?}", q.at);
                assert!(
                    q.velocity.abs_diff_eq(Vec3::Y * 2.0, 1e-3),
                    "{:?}",
                    q.velocity
                );
            } else {
                big += 1;
                // X turned onto -Z: the patch spans z in -2..0 and y in
                // 10..12, and its +Z normal turned onto +X.
                assert!((10.0..=12.0).contains(&q.at.y), "{:?}", q.at);
                assert!((-2.0 - 1e-3..=1e-3).contains(&(q.at.z)), "{:?}", q.at);
                assert!(
                    q.velocity.abs_diff_eq(Vec3::X * 2.0, 1e-3),
                    "{:?}",
                    q.velocity
                );
            }
        }
        assert_eq!(small + big, 30);
        assert!(big > 18 && small > 1, "{small} small, {big} big");
        assert!(p.mean_distance(Vec3::new(100.0, 0.0, 0.0)) > 7.0);
    }

    /// The 360 cone: the tilt from the axis is even in 0 to the spread, so
    /// over a 90-degree spread it averages 45 degrees (even over the cap
    /// it would average 57).
    #[test]
    fn particles_tilt_evenly_up_to_their_spread() {
        let mut e = burst();
        e.speed = plain(1.0);
        e.spread = plain(90.0);
        let mut p = Particles::default();
        let n = 4000;
        let mean: f32 = (0..n)
            .map(|_| {
                p.emit(
                    &e,
                    0,
                    (Vec3::ZERO, Quat::IDENTITY),
                    1.0,
                    0.0,
                    Placement::Shape,
                )
                .velocity
                .angle_between(Vec3::Y)
            })
            .sum::<f32>()
            / n as f32;
        assert!(
            (mean.to_degrees() - 45.0).abs() < 1.5,
            "{}",
            mean.to_degrees()
        );
    }

    #[test]
    fn a_burst_gives_off_its_keyed_rate_then_ends() {
        let lib = library(burst());
        let mut p = Particles::default();
        assert!(p.spawn(&lib, 7, Vec3::ZERO, 0.0, 1.0));
        assert!(!p.spawn(&lib, 8, Vec3::ZERO, 0.0, 1.0));
        let dt = 1.0 / 60.0;
        for _ in 0..12 {
            p.step(&lib, dt);
        }
        // 300 a second over 6 frames (0.1 s), with one step's rounding.
        assert!((29..=31).contains(&p.live()), "{}", p.live());
        for _ in 0..80 {
            p.step(&lib, dt);
        }
        assert_eq!(p.live(), 0);
        assert_eq!(p.running(), 0);
    }

    /// As the 360 fills a sprite (0x821E3F38): the size spread adds its
    /// draw in metres; the colour runs between neighbouring keys, the
    /// brightness factor that of the lower key.
    #[test]
    fn sprites_take_their_spread_in_metres_and_blend_their_keys() {
        let mut e = burst();
        e.size = plain(7.0);
        e.size_var = 2.0;
        e.colour = (0..100)
            .map(|i| {
                key(
                    [if i % 2 == 0 { 0 } else { 200 }, 0, 0, 255],
                    -(i as f32) - 1.0,
                )
            })
            .collect();
        let at = |t: f32, draw: f32| sprite(&e, Vec3::ZERO, t, 1.0, draw, 0.0).unwrap();
        assert_eq!(at(0.0, 1.0).size, 9.0);
        assert_eq!(at(0.0, -1.0).size, 5.0);
        assert_eq!(at(0.0, 0.5).size, 8.0);
        // Half-way from key 10 (red 0) to key 11 (red 200): 127 / 256 of
        // the way, the factor key 10's (11).
        let s = at(10.5 / 99.0, 0.0);
        let red = (200 * 127 / 256) as f32 / 255.0 * 11.0;
        assert!((s.colour[0] - red).abs() < 0.05, "{:?}", s.colour);
    }

    #[test]
    fn sprites_flip_through_frames_and_follow_the_keys() {
        let e = burst();
        let start = sprite(&e, Vec3::ZERO, 0.0, 1.0, 0.0, 0.0).unwrap();
        let end = sprite(&e, Vec3::ZERO, 0.99, 1.0, 0.0, 0.0).unwrap();
        assert_eq!(start.uv, [0.0, 0.0, 0.5, 0.5]);
        assert_eq!(end.uv, [0.5, 0.0, 0.5, 0.5]);
        assert_eq!(start.size, 1.0);
        assert!((end.size - 2.98).abs() < 0.01);
        // Negative brightness: a glow, its colour ten times over, kept in
        // display values.
        assert!(start.glow);
        assert!((start.colour[0] - 10.0).abs() < 1e-4);
        assert!((start.colour[1] - 10.0 * 128.0 / 255.0).abs() < 1e-4);
        assert_eq!(start.colour[3], 1.0);
        assert!(e.glows());
    }

    #[test]
    fn steady_emitters_run_as_long_as_asked_and_their_forces_lift_them() {
        let mut e = burst();
        e.rate = plain(20.0);
        e.life = plain(4.0);
        e.gravity = Spread {
            value: 1.0,
            var: 0.0,
        };
        e.colour = (0..100).map(|_| key([40, 40, 40, 150], 1.0)).collect();
        assert!(!e.glows());
        // A gravity of strength -1.5 lifts at 1.5 m/s2.
        let lib = library_with(e, vec![force(ForceKind::Gravity, -1.5)]);
        let mut p = Particles::default();
        p.spawn(&lib, 7, Vec3::ZERO, 2.0, 1.0);
        let dt = 0.05;
        for _ in 0..40 {
            p.step(&lib, dt);
        }
        // Given off for 2 s at 20 a second; none has lived out its 4 s.
        assert!((39..=41).contains(&p.live()), "{}", p.live());
        let mut s = Vec::new();
        p.sprites(&lib, &mut s);
        assert!(s.iter().all(|s| !s.glow && s.at.y >= 1.0));
        assert!(s.iter().any(|s| s.at.y > 1.5));
        for _ in 0..100 {
            p.step(&lib, dt);
        }
        assert_eq!(p.running(), 0);
    }

    #[test]
    fn a_terrain_effect_gives_off_over_its_ground_patch() {
        // 0x821D98B8 kind 6: at most the patch's count a frame, each on
        // the ground; nothing without a patch, and what isn't given stays
        // owed.
        let mut e = burst();
        e.rate = plain(2000.0);
        e.life = plain(10.0);
        let lib = library(e);
        let mut p = Particles::default();
        let at = Vec3::new(50.0, 8.0, 50.0);
        assert!(p.spawn(&lib, 7, at, 100.0, 1.0));
        p.instances[0].placement = Placement::Terrain {
            radius: 3.0,
            density: 0.1,
        };
        // No ground yet: none given.
        p.step(&lib, 0.1);
        assert_eq!(p.live(), 0);
        // Flat ground at 2: the patch gives 5 a frame at this density.
        p.update_terrain(&flat);
        p.step(&lib, 0.1);
        assert_eq!(p.live(), 5);
        for q in p.positions() {
            assert!((q.x - at.x).abs() <= 3.0 + 1e-3 && (q.z - at.z).abs() <= 3.0 + 1e-3);
            // The ground's height (2) plus the effect's own (8).
            assert!((q.y - 10.0).abs() < 0.5, "{q}");
        }
        p.step(&lib, 0.1);
        assert_eq!(p.live(), 10);
    }

    /// 0x8218C508: below 15 m with the rotor above 0.1, a wash of
    /// half-size (h / 15 x 0.6 + 0.4) x 30; the water twin over water.
    #[test]
    fn a_helicopter_blows_up_a_wash_only_low_with_its_rotor_turning() {
        assert_eq!(rotor_wash(0.0, 1.0, false), Some((ROTOR_WASH, 12.0)));
        let (t, size) = rotor_wash(7.5, 1.0, true).unwrap();
        assert_eq!(t, ROTOR_WASH_WATER);
        assert!((size - 21.0).abs() < 1e-4, "{size}");
        assert_eq!(rotor_wash(15.0, 1.0, false), None);
        assert_eq!(rotor_wash(5.0, 0.1, false), None);
        assert!(rotor_wash(14.99, 0.11, false).is_some());
    }

    /// Measured: hovering 5 m up at 60 frames a second, a new wash every
    /// frame (the 360's cadence) with the template's 10 s run. The live
    /// count levels off at about 660 effects (10 s x 60, plus each one's
    /// last particles dying), under the 768-slot pool, and holds there;
    /// only 64 of them get a ground patch each frame (0x821DD6F0).
    #[test]
    fn a_hovering_helicopters_wash_levels_off() {
        let mut e = burst();
        e.rate = plain(100.0);
        e.life = plain(2.0);
        let mut lib = library(e);
        lib.runs.insert(
            0x8000_0001,
            vec![EffectRun {
                duration: 10.0,
                var: 0.0,
                auto_delete: true,
                per_metre: 0.0,
                mesh: None,
            }],
        );
        let mut p = Particles::default();
        let dt = 1.0 / 60.0;
        let (_, size) = rotor_wash(5.0, 1.0, false).unwrap();
        let mut at_13 = 0;
        let mut most = 0;
        for frame in 0..(20 * 60) {
            p.spawn_terrain(&lib, 0x8000_0001, Vec3::ZERO, size, ROTOR_WASH_DENSITY);
            p.update_terrain(&flat);
            p.step(&lib, dt);
            if frame == 13 * 60 {
                at_13 = p.running();
            }
            if frame >= 13 * 60 {
                most = most.max(p.running());
            }
        }
        assert!(most < 768, "{most}");
        assert!(most - at_13 <= 10, "{at_13} then {most}");
        eprintln!("hovering 5 m: {at_13} effects at 13 s, at most {most} to 20 s");
    }

    #[test]
    fn a_type_1_ambient_effect_starts_on_the_ground_about_the_camera() {
        // 0x821E6AD8 (kind 7): on the camera's ground patch, the record's
        // height above the ground, following the camera.
        let mut e = burst();
        e.rate = plain(200.0);
        e.life = plain(10.0);
        e.speed = plain(0.0);
        let lib = library(e);
        let mut p = Particles::default();
        let eye = Vec3::new(100.0, 20.0, -50.0);
        p.set_camera(eye, Vec3::X, Vec3::Y, Vec3::NEG_Z);
        assert!(p.spawn_on_ground_about_camera(&lib, 7, 25.0, 0.5, 0.25));
        // No ground yet: none given.
        p.step(&lib, 0.5);
        assert_eq!(p.live(), 0);
        p.update_terrain(&flat);
        p.step(&lib, 0.5);
        let at = p.positions();
        assert!(at.len() > 50, "{}", at.len());
        for q in &at {
            assert!((q.x - eye.x).abs() <= 25.0 + 1e-3 && (q.z - eye.z).abs() <= 25.0 + 1e-3);
            // Ground 2, height 0.5 give or take 0.25.
            assert!((q.y - 2.5).abs() <= 0.25 + 0.3, "{q}");
        }
        // The patch has no corners: none starts in a corner cell's far half.
        let corner = at
            .iter()
            .filter(|q| (q.x - eye.x) + (q.z - eye.z) > 25.0 * 4.0 / 3.0 + 1e-2)
            .count();
        assert_eq!(corner, 0);
        // It goes with the light, like the other ambient effects.
        p.clear_about_camera();
        assert_eq!((p.running(), p.live()), (0, 0));
    }

    #[test]
    fn ambient_effects_start_on_a_disc_about_the_camera() {
        // 0x821D9ED0: evenly over a disc of the record's radius in the
        // camera's right and forward plane, `height` down from it.
        let mut e = burst();
        e.rate = plain(200.0);
        e.life = plain(10.0);
        let lib = library(e);
        let mut p = Particles::default();
        let eye = Vec3::new(100.0, 20.0, -50.0);
        p.set_camera(eye, Vec3::X, Vec3::Y, Vec3::NEG_Z);
        assert!(p.spawn_about_camera(&lib, 7, 25.0, 3.0));
        p.step(&lib, 0.5);
        let at = p.positions();
        assert!(at.len() > 50, "{}", at.len());
        for q in &at {
            let flat = Vec3::new(q.x - eye.x, 0.0, q.z - eye.z).length();
            assert!(flat <= 25.0 + 1e-3, "{q}");
        }
        // Spread over the disc, not crowding its middle.
        let far = at
            .iter()
            .filter(|q| Vec3::new(q.x - eye.x, 0.0, q.z - eye.z).length() > 12.5)
            .count();
        assert!(far * 2 > at.len() / 2, "{far} of {}", at.len());
        // It runs until the light changes, then goes with its particles.
        for _ in 0..40 {
            p.step(&lib, 0.5);
        }
        assert_eq!(p.running(), 1);
        p.clear_about_camera();
        assert_eq!((p.running(), p.live()), (0, 0));
    }

    /// An effect turned to its source's frame gives off along the turned
    /// axis, from its turned offset: one pointing up (+Y, 1 m up),
    /// turned a quarter about X so its +Y lies along the world's +Z,
    /// flies along +Z from 1 m along +Z; a held one turns with its
    /// source. Unturned, it keeps the world's frame.
    #[test]
    fn a_turned_effect_gives_off_in_its_sources_frame() {
        let mut e = burst();
        e.speed = plain(5.0);
        let lib = library(e);
        let quarter = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
        let ways = |p: &Particles| -> Vec<(Vec3, Vec3)> {
            p.instances
                .iter()
                .flat_map(|i| &i.particles)
                .map(|q| (q.at, q.velocity.normalize()))
                .collect()
        };
        let mut p = Particles::default();
        let first = p.running();
        assert!(p.spawn(&lib, 7, Vec3::ZERO, 0.0, 1.0));
        p.turn_from(first, quarter);
        p.step(&lib, 0.01);
        let given = ways(&p);
        assert!(!given.is_empty());
        for (at, way) in given {
            assert!(way.distance(Vec3::Z) < 1e-3, "{way}");
            assert!(at.z > 0.9 && at.y.abs() < 0.2, "{at}");
        }
        // Unturned: up, from 1 m up.
        let mut p = Particles::default();
        assert!(p.spawn(&lib, 7, Vec3::ZERO, 0.0, 1.0));
        p.step(&lib, 0.01);
        assert!(ways(&p).iter().all(|(_, w)| w.distance(Vec3::Y) < 1e-3));
        // Held, turned as its source turns.
        let mut p = Particles::default();
        assert!(p.hold(&lib, 3, 7, Vec3::ZERO, 1.0));
        p.turn_held(3, 7, quarter);
        p.step(&lib, 0.01);
        assert!(ways(&p).iter().all(|(_, w)| w.distance(Vec3::Z) < 1e-3));
    }

    #[test]
    fn a_held_effect_follows_its_source_until_it_stops_calling() {
        let mut e = burst();
        e.rate = plain(10.0);
        let lib = library(e);
        let mut p = Particles::default();
        let dt = 0.1;
        for k in 0..30 {
            assert!(p.hold(&lib, 5, 7, Vec3::X * k as f32, 1.0));
            p.step(&lib, dt);
        }
        assert_eq!(p.running(), 1);
        // It gave off all along, from where its source last was.
        assert!(p.live() >= 9, "{}", p.live());
        let mut s = Vec::new();
        p.sprites(&lib, &mut s);
        assert!(s.iter().any(|s| s.at.x > 28.0));
        // Once the calls stop, it runs down.
        for _ in 0..40 {
            p.step(&lib, dt);
        }
        assert_eq!(p.running(), 0);
    }

    #[test]
    fn a_template_starts_its_known_effects() {
        let lib = library(burst());
        let mut p = Particles::default();
        assert_eq!(p.spawn_template(&lib, 0x8000_0001, Vec3::ZERO, 0.0, 1.0), 1);
        assert_eq!(p.spawn_template(&lib, 0x8000_0002, Vec3::ZERO, 0.0, 1.0), 0);
        assert_eq!(p.started.get(&7), Some(&1));
    }

    // A template's effect gives off for its `Duration`; one that deletes
    // itself for no longer than its life, `Duration` give or take its
    // `DurationVar`.
    #[test]
    fn a_templates_effect_runs_as_long_as_its_record_says() {
        let mut lib = library(burst());
        let run = |duration, var, auto_delete| EffectRun {
            duration,
            var,
            auto_delete,
            per_metre: 0.0,
            mesh: None,
        };
        lib.runs = HashMap::from([(0x8000_0001, vec![run(25.0, 10.0, true)])]);
        let mut p = Particles::default();
        assert_eq!(lib.run(0x8000_0001, 0), Some(run(25.0, 10.0, true)));
        for _ in 0..50 {
            assert_eq!(p.spawn_template(&lib, 0x8000_0001, Vec3::ZERO, 0.0, 1.0), 1);
        }
        assert!(p.instances.iter().all(|i| (15.0..=25.0).contains(&i.until)));
        assert!(p.instances.iter().any(|i| i.until < 24.0), "some die early");
        // Kept, not deleting itself: its whole `Duration`.
        assert!(p.spawn_run(&lib, 7, Vec3::ZERO, run(100.0, 0.0, false), 1.0));
        assert_eq!(p.instances.last().map(|i| i.until), Some(100.0));
        // Asked for a time, that time.
        p.spawn_template(&lib, 0x8000_0001, Vec3::ZERO, 2.0, 1.0);
        assert_eq!(p.instances.last().map(|i| i.until), Some(2.0));
    }

    #[test]
    fn an_emitter_without_atlas_frames_draws_nothing() {
        let mut e = burst();
        e.frames.clear();
        assert!(sprite(&e, Vec3::ZERO, 0.5, 1.0, 0.0, 0.0).is_none());
    }

    // The handoff's measure: 1 s at 60 steps. ParticlesPerMeter 0 gives
    // trunc(rate); 2 with the effect moving at 10 m/s gives 20 more;
    // inherited 50 at (10, 0, 0) adds 5 m/s along x to every particle.
    #[test]
    fn speed_adds_to_the_rate_and_particles_inherit_the_effects_velocity() {
        let mut e = burst();
        e.rate = plain(30.0);
        e.life = plain(5.0);
        e.inherit = plain(50.0);
        let lib = library(e);
        let run = |per_metre| EffectRun {
            duration: 10.0,
            var: 0.0,
            auto_delete: false,
            per_metre,
            mesh: None,
        };
        let dt = 1.0 / 60.0;
        let count = |per_metre: f32, speed: f32| {
            let mut p = Particles::default();
            assert!(p.spawn_run(&lib, 7, Vec3::ZERO, run(per_metre), 1.0));
            p.attach(0, 1, (Vec3::ZERO, Quat::IDENTITY));
            let mut x = 0.0;
            // A first step to know where it was.
            p.follow(&|_| Some((Vec3::X * x, Quat::IDENTITY)));
            p.step(&lib, dt);
            let before = p.live();
            for _ in 0..60 {
                x += speed * dt;
                p.follow(&|_| Some((Vec3::X * x, Quat::IDENTITY)));
                p.step(&lib, dt);
            }
            (p.live() - before, p)
        };
        let (still, _) = count(0.0, 0.0);
        assert!((29..=30).contains(&still), "{still}");
        let (moving_no_ppm, _) = count(0.0, 10.0);
        assert!((29..=30).contains(&moving_no_ppm), "{moving_no_ppm}");
        let (moving, p) = count(2.0, 10.0);
        assert!((49..=50).contains(&moving), "{moving}");
        // Speed 0 of their own: each one's velocity is the inherited 5 m/s.
        let v: Vec<Vec3> = p.instances[0]
            .particles
            .iter()
            .skip(1)
            .map(|q| q.velocity)
            .collect();
        assert!(!v.is_empty());
        assert!(
            v.iter()
                .all(|v| (v.x - 5.0).abs() < 1e-3 && v.y.abs() < 1e-3),
            "{v:?}"
        );
    }

    // A wreck's fire thrown at 30 m/s, drawn at 20 frames a second (#1552):
    // the particles of one frame start all along the 1.5 m it moved, not
    // in one place; standing still they start at the emitter.
    #[test]
    fn a_frames_particles_start_along_the_way_the_effect_moved() {
        let mut e = burst();
        e.rate = plain(2000.0);
        e.life = plain(5.0);
        let lib = library(e);
        let run = EffectRun {
            duration: 10.0,
            var: 0.0,
            auto_delete: false,
            per_metre: 0.0,
            mesh: None,
        };
        let dt = 1.0 / 20.0;
        let starts = |step: f32| {
            let mut p = Particles::default();
            assert!(p.spawn_run(&lib, 7, Vec3::ZERO, run, 1.0));
            p.attach(0, 1, (Vec3::ZERO, Quat::IDENTITY));
            p.follow(&|_| Some((Vec3::ZERO, Quat::IDENTITY)));
            p.step(&lib, dt);
            let before = p.live();
            p.follow(&|_| Some((Vec3::X * step, Quat::IDENTITY)));
            p.step(&lib, dt);
            let new = p.instances[0].particles.iter().skip(before);
            let mut x: Vec<f32> = new.map(|q| q.at.x).collect();
            x.sort_by(f32::total_cmp);
            x
        };
        let still = starts(0.0);
        let moved = starts(1.5);
        assert!(still.len() > 50 && moved.len() == still.len());
        assert!(still.iter().all(|x| x.abs() < 1e-3), "{still:?}");
        let (lo, hi) = (moved[0], moved[moved.len() - 1]);
        assert!(
            (-1e-3..0.15).contains(&lo) && (1.35..1.501).contains(&hi),
            "{lo} {hi}"
        );
        let gap = moved.windows(2).map(|w| w[1] - w[0]).fold(0.0, f32::max);
        assert!(gap < 0.2, "{gap}");
    }

    // An attached effect takes its owner's whole transform each frame:
    // its place on the owner turned with it.
    #[test]
    fn an_attached_effect_takes_its_owners_transform() {
        let lib = library(burst());
        let mut p = Particles::default();
        p.hold(&lib, 9, 7, Vec3::ZERO, 1.0);
        p.attach(0, 4, (Vec3::Z, Quat::IDENTITY));
        let turn = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        p.follow(&|o| (o == 4).then_some((Vec3::new(10.0, 0.0, 0.0), turn)));
        let i = &p.instances[0];
        assert!(
            (i.at - Vec3::new(11.0, 0.0, 0.0)).length() < 1e-5,
            "{:?}",
            i.at
        );
        assert!(i.turn.abs_diff_eq(turn, 1e-6));
        // A later call of its source doesn't move it; its owner does.
        p.hold(&lib, 9, 7, Vec3::splat(50.0), 1.0);
        assert!((p.instances[0].at - Vec3::new(11.0, 0.0, 0.0)).length() < 1e-5);
        // An owner no longer known leaves it where it was.
        p.follow(&|_| None);
        assert!((p.instances[0].at - Vec3::new(11.0, 0.0, 0.0)).length() < 1e-5);
    }

    fn quad() -> Vec<([Vec3; 3], f32)> {
        vec![
            ([Vec3::ZERO, Vec3::X, Vec3::new(1.0, 0.0, 1.0)], 0.5),
            ([Vec3::ZERO, Vec3::new(1.0, 0.0, 1.0), Vec3::Z], 0.5),
        ]
    }

    #[test]
    fn a_mesh_gives_density_times_area_capped() {
        let mut zero = || 0.0;
        // 1 m^2 at 3 a square metre.
        let m = MeshSource::triangles(&quad(), 3.0, true);
        assert_eq!(m.count(1.0, &mut zero, 2000), 3);
        // Truncated, not rounded: 2.5 m^2 x 1.
        let big = MeshSource::triangles(&[([Vec3::ZERO; 3], 2.5)], 1.0, true);
        assert_eq!(big.count(1.0, &mut zero, 2000), 2);
        // Capped at the emitter's limit; nothing below zero.
        assert_eq!(
            MeshSource::triangles(&quad(), 3000.0, true).count(1.0, &mut zero, 2000),
            2000
        );
        assert_eq!(
            MeshSource::triangles(&quad(), -3.0, true).count(1.0, &mut zero, 2000),
            0
        );
    }

    #[test]
    fn mesh_points_lie_on_their_faces_and_refill_from_the_first() {
        let m = MeshSource::triangles(&quad(), 4.0, true);
        let mut r = [0.9f32, 0.2, 0.7, 0.6, 0.1, 0.3].into_iter().cycle();
        let mut random = || r.next().unwrap_or(0.0);
        let n = m.count(1.0, &mut random, 2000);
        assert_eq!(n, 4);
        let points = m.place(1.0, &mut random, n);
        assert_eq!(points.len(), 4);
        for (at, normal) in &points {
            assert!(
                at.y.abs() < 1e-6 && (0.0..=1.0).contains(&at.x) && (0.0..=1.0).contains(&at.z)
            );
            // e2 x e1 of a strip triangle in its winding order.
            assert!((normal.y.abs() - 1.0).abs() < 1e-6);
        }
        // More points than places: the later ones take some over.
        let few = m.place(1.0, &mut random, 1);
        assert_eq!(few.len(), 1);
    }

    #[test]
    fn a_box_gives_off_from_four_sides_or_five() {
        let b = MeshSource::boxed(
            (Vec3::ZERO, Vec3::new(2.0, 4.0, 3.0)),
            false,
            0.5,
            0.5,
            1.0,
            true,
        );
        assert_eq!(b.faces.len(), 4);
        // Sides 2 m high (half of 4), 2 and 3 m wide.
        let areas: Vec<f32> = b.faces.iter().map(|f| f.area).collect();
        assert_eq!(areas, vec![4.0, 4.0, 6.0, 6.0]);
        assert_eq!(b.count(1.0, &mut || 0.0, 2000), 20);
        let top = MeshSource::boxed(
            (Vec3::ZERO, Vec3::new(2.0, 4.0, 3.0)),
            true,
            0.5,
            0.5,
            1.0,
            true,
        );
        assert_eq!(top.faces.len(), 5);
        assert_eq!(top.faces[4].corner, Vec3::new(0.0, 2.0, 0.0));
        assert_eq!(top.faces[4].normal, Vec3::Y);
    }

    #[test]
    fn a_mesh_effect_given_once_covers_its_surface_one_step() {
        let lib = library(burst());
        let mut p = Particles::default();
        let run = EffectRun {
            duration: 10.0,
            var: 0.0,
            auto_delete: false,
            per_metre: 0.0,
            mesh: None,
        };
        let source = std::sync::Arc::new(MeshSource::triangles(&quad(), 4.0, false));
        let at = Vec3::new(100.0, 0.0, 0.0);
        assert!(p.spawn_mesh(&lib, 7, (at, Quat::IDENTITY), run, source));
        p.step(&lib, 1.0 / 60.0);
        let first = p.live();
        assert_eq!(first, 4, "1 m^2 at density 4");
        // On the face, carried to the effect's place.
        assert!(
            p.positions()
                .iter()
                .all(|q| (q.x - 100.0) >= -1e-4 && (q.x - 100.0) <= 1.0001)
        );
        p.step(&lib, 1.0 / 60.0);
        assert_eq!(p.live(), first, "once only");
    }

    fn mesh_run(continuous: bool) -> EffectRun {
        EffectRun {
            duration: 0.0,
            var: 0.0,
            auto_delete: false,
            per_metre: 0.0,
            mesh: Some(MeshRun {
                density: 4.0,
                shape: 0,
                use_invisible: false,
                continuous,
                box_lower: 0.0,
                box_upper: 0.0,
            }),
        }
    }

    #[test]
    fn an_objects_density_scale_multiplies_its_mesh_density() {
        let surface = Surface {
            shown: (quad(), Some((Vec3::ZERO, Vec3::ONE))),
            all: (quad(), Some((Vec3::ZERO, Vec3::ONE))),
        };
        let m = mesh_run(true).mesh.unwrap();
        // ParticlesPerSqMeter 4 x ParticlesPerSqMeterScale 0.5.
        let half = surface.source(&m, 0.5).unwrap();
        assert_eq!(half.density, 2.0);
        assert_eq!(half.count(1.0, &mut || 0.0, 2000), 2);
        // A scale of 0 (or below) makes it no mesh effect (0x8222FA68).
        assert!(surface.source(&m, 0.0).is_none());
        assert!(surface.source(&m, -1.0).is_none());
        // Without a record the scale is 1.
        let tweaks: HashMap<(u32, u32), f32> = [((9, 7), 0.25), ((9, 8), 0.0)].into();
        assert_eq!(density_scale(&tweaks, 9, 7), 0.25);
        assert_eq!(density_scale(&tweaks, 9, 8), 0.0, "per effect");
        assert_eq!(density_scale(&tweaks, 10, 7), 1.0);
    }

    #[test]
    fn a_strength_of_zero_stops_a_mesh_effect_giving_off() {
        let lib = library(burst());
        let mut p = Particles::default();
        let source = std::sync::Arc::new(MeshSource::triangles(&quad(), 4.0, true));
        assert!(p.spawn_mesh(
            &lib,
            7,
            (Vec3::ZERO, Quat::IDENTITY),
            mesh_run(true),
            source
        ));
        p.attach(0, 3, (Vec3::ZERO, Quat::IDENTITY));
        assert_eq!(p.set_strength(3, &|e| e == 7, 0.0), 1);
        p.step(&lib, 1.0 / 60.0);
        assert_eq!(p.live(), 0, "density x strength 0");
        assert_eq!(p.set_strength(3, &|e| e == 7, 1.0), 1);
        // The next 360 frame (two 60 Hz steps on, [`MESH_FRAME`]).
        p.step(&lib, 1.0 / 60.0);
        p.step(&lib, 1.0 / 60.0);
        assert_eq!(p.live(), 4, "back on at full density");
        // Another owner's is left alone.
        assert_eq!(p.set_strength(4, &|_| true, 0.0), 0);
    }

    #[test]
    fn a_held_mesh_effect_keeps_one_instance_and_its_once_only_cover() {
        let lib = library(burst());
        let mut p = Particles::default();
        let source = std::sync::Arc::new(MeshSource::triangles(&quad(), 4.0, false));
        let place = (Vec3::ZERO, Quat::IDENTITY);
        assert!(p.hold_mesh(&lib, 11, 7, place, mesh_run(false), source.clone()));
        p.step(&lib, 1.0 / 60.0);
        assert_eq!(p.live(), 4);
        // Asked again: the same one, not covering the surface again.
        assert!(p.hold_mesh(&lib, 11, 7, place, mesh_run(false), source.clone()));
        assert_eq!(p.running(), 1);
        p.step(&lib, 1.0 / 60.0);
        assert_eq!(p.live(), 4, "once only, not restarted by holding");
        // No longer asked for: it ends once its particles are gone.
        for _ in 0..(60.0 * (HOLD + 30.0)) as usize {
            p.step(&lib, 1.0 / 60.0);
        }
        assert_eq!(p.running(), 0, "goes once its source stops asking");
    }

    #[test]
    fn holding_never_keeps_a_self_deleting_mesh_effect_past_its_run() {
        let lib = library(burst());
        let mut p = Particles::default();
        let source = std::sync::Arc::new(MeshSource::triangles(&quad(), 4.0, true));
        let place = (Vec3::ZERO, Quat::IDENTITY);
        // 2 s with AutoDelete (the vehicle fires: 15 s give or take 5).
        let mut run = mesh_run(true);
        run.duration = 2.0;
        run.auto_delete = true;
        let dt = 1.0 / 60.0;
        let mut gave_late = 0;
        let mut restarted = false;
        for f in 0..(60 * 8) {
            assert!(p.hold_mesh(&lib, 21, 7, place, run, source.clone()));
            let before = p.live();
            p.step(&lib, dt);
            if f > 60 * 3 && p.live() > before {
                gave_late += 1;
            }
            restarted |= *p.started.get(&7).unwrap_or(&0) > 1;
        }
        assert_eq!(gave_late, 0, "no emission past its run while held");
        assert!(!restarted, "not started again while still asked for");
        // Its source stops asking: after HOLD it may start afresh.
        for _ in 0..(60.0 * (HOLD + 2.0)) as usize {
            p.step(&lib, dt);
        }
        assert!(p.hold_mesh(&lib, 21, 7, place, run, source));
        assert_eq!(p.started.get(&7), Some(&2));
    }

    #[test]
    fn a_held_continuous_mesh_effect_gives_off_while_asked_for() {
        let lib = library(burst());
        let mut p = Particles::default();
        let source = std::sync::Arc::new(MeshSource::triangles(&quad(), 4.0, true));
        let place = (Vec3::ZERO, Quat::IDENTITY);
        assert!(p.hold_mesh(&lib, 12, 7, place, mesh_run(true), source.clone()));
        for _ in 0..4 {
            p.step(&lib, 1.0 / 60.0);
        }
        // Once a 360 frame (1/30 s): every other 60 Hz step.
        assert_eq!(p.live(), 8, "every 360 frame while held");
        // At 30 Hz, every step.
        let mut q = Particles::default();
        assert!(q.hold_mesh(&lib, 12, 7, place, mesh_run(true), source));
        q.step(&lib, MESH_FRAME);
        q.step(&lib, MESH_FRAME);
        assert_eq!(q.live(), 8);
    }

    #[test]
    fn a_position_only_effect_keeps_its_turn_as_its_owner_turns() {
        let mut lib = library(burst());
        let mut p = Particles::default();
        let turned = Quat::from_rotation_z(std::f32::consts::PI);
        let local = (Vec3::X, Quat::IDENTITY);
        p.spawn(&lib, 7, Vec3::ZERO, 10.0, 1.0);
        p.attach(0, 1, local);
        p.follow(&|_| Some((Vec3::ZERO, turned)));
        assert!(
            p.instances[0].turn.angle_between(turned) < 1e-5,
            "whole transform"
        );
        if let Some(spec) = lib.effects.get_mut(&7) {
            spec.position_only = true;
        }
        p.spawn(&lib, 7, Vec3::ZERO, 10.0, 1.0);
        p.attach(1, 1, local);
        p.follow(&|_| Some((Vec3::Y, turned)));
        // Moved with the owner, its place on it turned with it...
        assert!((p.instances[1].at - (Vec3::Y - Vec3::X)).length() < 1e-5);
        // ...but its own turn kept.
        assert_eq!(p.instances[1].turn, Quat::IDENTITY);
    }

    #[test]
    fn a_position_only_mesh_effect_still_gives_off_over_its_turned_owner() {
        let mut lib = library(burst());
        if let Some(spec) = lib.effects.get_mut(&7) {
            spec.position_only = true;
        }
        let mut p = Particles::default();
        let source = std::sync::Arc::new(MeshSource::triangles(&quad(), 4.0, true));
        assert!(p.spawn_mesh(
            &lib,
            7,
            (Vec3::ZERO, Quat::IDENTITY),
            mesh_run(true),
            source
        ));
        p.attach(0, 1, (Vec3::ZERO, Quat::IDENTITY));
        // The owner rolled onto its side: the quad (in x-z) stands in x-y.
        let rolled = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
        p.follow(&|_| Some((Vec3::ZERO, rolled)));
        assert_eq!(p.instances[0].turn, Quat::IDENTITY, "its own turn kept");
        p.step(&lib, 1.0 / 60.0);
        assert_eq!(p.live(), 4);
        for q in p.positions() {
            assert!(q.z.abs() < 1e-4 && q.y <= 1e-4, "on the turned face: {q}");
        }
    }

    #[test]
    fn a_held_mesh_effect_with_no_run_time_still_ends_at_one_second() {
        let lib = library(burst());
        let mut p = Particles::default();
        let source = std::sync::Arc::new(MeshSource::triangles(&quad(), 4.0, true));
        let place = (Vec3::ZERO, Quat::IDENTITY);
        let dt = 1.0 / 60.0;
        let mut later = 0;
        for f in 0..240 {
            assert!(p.hold_mesh(&lib, 31, 7, place, mesh_run(true), source.clone()));
            let before = p.live();
            p.step(&lib, dt);
            if (f as f32) * dt > ZERO_RUN + 2.0 * dt {
                later += p.live().saturating_sub(before);
            }
        }
        assert_eq!(later, 0, "holding doesn't lift the 1 s");
    }

    #[test]
    fn a_mesh_effect_with_no_run_time_gives_off_for_its_first_second() {
        let lib = library(burst());
        let mut p = Particles::default();
        let source = std::sync::Arc::new(MeshSource::triangles(&quad(), 4.0, true));
        // `Duration` 0, no `AutoDelete` (the collapse cover dust).
        let run = mesh_run(true);
        assert!(p.spawn_mesh(&lib, 7, (Vec3::ZERO, Quat::IDENTITY), run, source));
        let dt = 1.0 / 60.0;
        let (mut first, mut later) = (0, 0);
        for f in 0..180 {
            let before = p.live();
            p.step(&lib, dt);
            let gave = p.live().saturating_sub(before);
            if (f as f32) * dt < ZERO_RUN - dt {
                first += gave;
            } else if (f as f32) * dt > ZERO_RUN + dt {
                later += gave;
            }
        }
        assert!(first > 0, "gives off in its first second");
        assert_eq!(later, 0, "and no longer");
    }

    #[test]
    fn stopping_an_owners_effect_ends_its_emission_only() {
        let lib = library(burst());
        let mut p = Particles::default();
        p.spawn(&lib, 7, Vec3::ZERO, 100.0, 1.0);
        p.attach(0, 4, (Vec3::ZERO, Quat::IDENTITY));
        p.spawn(&lib, 7, Vec3::ZERO, 100.0, 1.0);
        p.attach(1, 5, (Vec3::ZERO, Quat::IDENTITY));
        p.instances[0].age = 3.0;
        // Another owner's, or another effect, is left alone.
        assert_eq!(p.stop_owned(4, &|e| e == 8), 0);
        assert_eq!(p.stop_owned(4, &|e| e == 7), 1);
        assert_eq!(p.instances[0].until, 3.0);
        assert_eq!(p.instances[1].until, 100.0);
    }
}
