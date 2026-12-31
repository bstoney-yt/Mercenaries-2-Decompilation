//! Collision: the `PHY2` section of model assets.
//!
//! About half the models (1,564 of 3,007 in `vz.wad`) carry a `PHY2`
//! section: a 0x30-byte header, a Havok 5.5 packfile (see
//! [`havok`](crate::havok)) holding the collision shapes, then records
//! that attach those shapes to the model's nodes and rigid bodies.
//!
//! ```text
//! header, 0x30 bytes:
//! 0x00  u32      version (0x39)
//! 0x04  u32      the model's name hash
//! 0x08  u32      part records
//! 0x0C  u32      body records
//! 0x10  u32      shape records (= the shapes in the packfile's WpArray)
//! 0x14  u32 x 3  unknown
//! 0x20  u32      packfile length
//! 0x24  u32 x 3  unknown (0)
//!
//! packfile: contents object `WpArray` {vtable, refcount, hkArray<shape *>}
//!   hkpBoxShape             +0x10 f32 radius, +0x20 f32x3 half extents
//!   hkpSphereShape          +0x10 f32 radius
//!   hkpCapsuleShape         +0x10 f32 radius, +0x20 f32x3 a, +0x30 f32x3 b
//!   hkpConvexVerticesShape  +0x10 f32 radius, +0x20 f32x3 AABB half extents,
//!                           +0x30 f32x3 AABB centre, +0x40 hkArray of blocks
//!                           of four transposed points {x[4], y[4], z[4]},
//!                           +0x4C u32 vertex count, +0x50 hkArray<f32x4>
//!                           planes (n, d)
//!   hkpMoppBvTreeShape      +0x10 hkpMoppCode *, +0x34 child shape *
//!   WpMeshShape16           +0x18 f32 radius, +0x1C hkArray of 0x30-byte
//!                           subparts {f32x4 origin, f32x4 scale,
//!                           hkArray<u16 a, b, c, flags> triangles (flags 0 on
//!                           all 1,040,652 triangles: no surface),
//!                           hkArray<u16> unknown (vertex subset)}
//!
//! then, offsets from the start of PHY2, 0xFFFFFFFF for none:
//! part, 0x44 bytes: u32 0xAAAAAAAA, f32x3 position, f32x4 rotation xyzw,
//!       u32 node name hash, u32 node index, u32 body, u32 shape, u32 ?,
//!       u32 parent, u32 first child, u32 next sibling, u32 0xBBBBBBBB
//! body, 0x6C bytes: u32 0xCCCCCCCC, f32x9 inertia (all FLT_MAX: fixed),
//!       f32x3 centre of mass, f32 mass, f32 ?, f32 friction, f32 ?,
//!       f32 angular damping, f32x3 linear and f32x3 angular velocity,
//!       u32 ?, u32 ?, u32 0xDDDDDDDD (see [`Body`])
//! shape, 0x6C bytes: u32 0xEEEEEEEE, then 26 words: 3 kind (2 mesh),
//!       4 collision class (see [`Shape::class`]), 5..10 f32x6 vertex pool bounds
//!       (meshes), 16 vertex count, 18 vertex pool offset (meshes),
//!       24 shape index, 25 0xFFFFFFFF
//! vertex pool: u16x3 per vertex, quantised; a vertex is
//!       origin + q * scale with its subpart's origin and scale
//! ```
//!
//! Mesh triangles index the vertex pool directly; several mesh shapes of
//! one model share a pool.
//!
//! A shape is placed in the space of its rigid body's node: the body is
//! the one on the shape's part or the nearest ancestor part, and its node
//! is the node of the part that holds that body. Fixed bodies sit on the
//! root, so most shapes are in model space.
//!
//! # Provenance
//!
//! Format-from-samples: inferred from the 1,564 `PHY2` sections in the
//! models of a legally installed copy. Every packfile parses with its
//! fixups in bounds, the record counts match the header, every link and
//! index resolves, every quantised vertex lands inside the pool bounds,
//! and 15,719 of 15,720 convex shapes on moved nodes fall inside the
//! model's bounds when placed by the rule above. No SDK code or headers
//! were used and no bytes from the archives are committed.

use crate::bytes::{OutOfBounds, Reader};
use crate::havok::{Packfile, PackfileError};

/// Version word of every `PHY2` header seen.
pub const VERSION: u32 = 0x39;

const HEADER_LEN: usize = 0x30;
const PART_LEN: usize = 0x44;
const BODY_LEN: usize = 0x6C;
const SHAPE_LEN: usize = 0x6C;
const NONE: u32 = 0xFFFF_FFFF;
/// A constraint record's length, and its first and last words.
const CONSTRAINT_LEN: usize = 0x118;
const CONSTRAINT_START: u32 = 0xAAAA_BBBB;
const CONSTRAINT_END: u32 = 0xAAAA_CCCC;
/// Mesh shapes keep at most this many vertices.
const MAX_VERTICES: u32 = 1 << 20;

/// Errors from parsing a `PHY2` section.
#[derive(Debug, Clone, thiserror::Error, PartialEq)]
pub enum PhysicsError {
    #[error("truncated: needed {len} bytes at {offset:#x}")]
    Truncated { offset: usize, len: usize },
    #[error("unsupported version {0:#x}")]
    Version(u32),
    #[error("packfile: {0}")]
    Packfile(#[from] PackfileError),
    #[error("expected record marker {expected:08x} at {offset:#x}")]
    Marker { offset: usize, expected: u32 },
    #[error("link {value:#x} at {offset:#x} is not a {what} record")]
    Link {
        offset: usize,
        value: u32,
        what: &'static str,
    },
    #[error("packfile object: {0}")]
    Object(&'static str),
    #[error("shape {shape}: {what}")]
    Shape { shape: usize, what: &'static str },
    #[error("shape {shape}: unhandled class {class}")]
    Class { shape: usize, class: String },
}

impl From<OutOfBounds> for PhysicsError {
    fn from(e: OutOfBounds) -> Self {
        Self::Truncated {
            offset: e.offset,
            len: e.len,
        }
    }
}

/// Attaches a body or a shape to a model node, in a tree.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Part {
    /// Where the part sits (rotation as x, y, z, w): a body's part at its
    /// node, in model space; a shape's part in its body's node space
    /// ([`Physics::shape_place`]). Identity on most parts.
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub node_hash: u32,
    pub node: u32,
    pub body: Option<usize>,
    pub shape: Option<usize>,
    pub unk_link: u32,
    pub parent: Option<usize>,
    pub first_child: Option<usize>,
    pub next_sibling: Option<usize>,
}

/// Rigid body properties.
///
/// From the 360 code (the body builder at 0x8216A290, reached from the
/// part walk at 0x8216BC08): record +0x28 centre of mass and +0x34 mass
/// go to the Havok body as they are; +0x3C ([`unk`](Self::unk)`[1]`) is
/// its friction and +0x44 (`unk[3]`) its angular damping; +0x38 and
/// +0x40 (`unk[0]`, `unk[2]`) aren't read there. Words 0..2 and 3..5 of
/// [`unk_words`](Self::unk_words) are, as floats, a starting linear and
/// angular velocity the part walk gives the body when either is non-zero;
/// bits 5..8 of word 6 pick an entry of a per-model table.
///
/// From samples: `unk` is 0.3 throughout on 16,070 of the 16,088 bodies
/// in `vz.wad`; a few have 0.7, 0.8 or 1.0 at +0x44.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Body {
    pub inertia: [f32; 9],
    pub centre_of_mass: [f32; 3],
    pub mass: f32,
    pub unk: [f32; 4],
    pub unk_words: [u32; 8],
}

impl Body {
    /// A body of no mass is fixed and never moves. From the 360 code: the
    /// body builder (0x8216A410) makes one whose mass isn't over 0 a fixed
    /// Havok body and any other a moving one; inertia all `f32::MAX` (on
    /// 3,370 records, 43 of them with mass) only has it work the inertia
    /// out from the shape (0x8216A500).
    pub fn is_fixed(&self) -> bool {
        self.mass.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater)
    }

    /// The friction the game gives its Havok body (record +0x3C).
    pub fn friction(&self) -> f32 {
        self.unk[1]
    }

    /// The angular damping the record asks for (+0x44), before the game's
    /// floor on it.
    pub fn angular_damping(&self) -> f32 {
        self.unk[3]
    }
}

/// A shape's geometry, in its body node's space.
#[derive(Debug, Clone, PartialEq)]
pub enum Geometry {
    Box {
        half_extents: [f32; 3],
    },
    Sphere,
    Capsule {
        a: [f32; 3],
        b: [f32; 3],
    },
    Convex {
        vertices: Vec<[f32; 3]>,
        /// Outward normal and offset: `n · v + d <= 0` inside (the planes
        /// sit `radius` outside the vertices).
        planes: Vec<[f32; 4]>,
    },
    Mesh {
        vertices: Vec<[f32; 3]>,
        triangles: Vec<[u32; 3]>,
        /// Each triangle's fourth `u16`, after its three indices.
        flags: Vec<u16>,
    },
}

/// One collision shape.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    /// Havok's convex radius: a shell this thick around the geometry.
    pub radius: f32,
    pub geometry: Geometry,
    /// The part that holds this shape.
    pub part: usize,
    /// The shape record's words, after the marker.
    pub record: [u32; 26],
}

/// The collision class of plants' and bushes' leafy hulls
/// ([`Shape::class`]). Over the 18,031 shapes of the island's 2,471
/// placed models with `PHY2`, 31 have it (record word 4 `0x28`), 19 of
/// them on models named as plants or bushes and none on a tree, rock,
/// wall or sign; 16,253 have class 7 (`0x27`), the rest 0, 3 or 5.
/// On a vehicle's body the same flag is its bumper's, which is solid
/// (layer 11, 0x8216C308).
pub const FOLIAGE: u32 = 8;

impl Shape {
    /// The low five bits of record word 4: the shape's collision class,
    /// where Havok's group filter keeps a layer (unconfirmed). Nearly
    /// every shape is class 7; leaves are [`FOLIAGE`].
    pub fn class(&self) -> u32 {
        self.record[4] & 0x1f
    }

    /// Record word 4 whole (the record's +0x14 in memory): the flags the
    /// 360 picks the shape's collision layer by (0x8216C308,
    /// `m2_engine::collision_layers`).
    pub fn flags(&self) -> u32 {
        self.record[4]
    }

    /// Record word 11 (the record's +0x30 in memory): what 0x8216C308
    /// tests against 4. Meaning inferred: the shape's geometry kind.
    pub fn kind(&self) -> u32 {
        self.record[11]
    }

    /// A plant's or bush's leaves ([`FOLIAGE`]).
    pub fn is_foliage(&self) -> bool {
        self.class() == FOLIAGE
    }

    /// Bit 0 of record word 3 (the record's +0x10 in memory): which of a
    /// body's two sets of shapes it is in. The 360 code gathers a body's
    /// shapes by it (0x82169B68, 0x82169E78: the bit equal to the one
    /// asked for), and a body built for a vehicle (its set-up's flag,
    /// +0x30 of the build, set by the car's, tank's, helicopter's and
    /// boat's) collides by those with it set, if it has any, keeping
    /// the rest aside (0x8216BC08). A car's set without it holds a shape
    /// on each wheel down to the ground.
    pub fn is_vehicle_hull(&self) -> bool {
        self.record[3] & 1 != 0
    }
}

/// A parsed `PHY2` section.
#[derive(Debug, Clone, PartialEq)]
pub struct Physics {
    pub version: u32,
    pub model: u32,
    pub unk_0x14: [u32; 3],
    pub parts: Vec<Part>,
    pub bodies: Vec<Body>,
    pub shapes: Vec<Shape>,
    /// The joints between its bodies (a gate's leaves on their hinges),
    /// as [`Constraint`] reads them; empty where none, or where they
    /// don't read as the gates' do.
    pub constraints: Vec<Constraint>,
}

/// A joint between two of a model's bodies: a gate's leaf on its hinge.
///
/// From samples (`_pmcoutpost_gate`'s model 6307d65b, two leaves) and the
/// 360 code: the header's word at 0x14 counts them, and their records
/// follow the shapes, 0x118 bytes each, from `0xAAAABBBB` to
/// `0xAAAACCCC`. A body's part points at the first of its list
/// ([`Part::unk_link`]) and each at the next at +0x10C, as the 360's
/// gate builder (0x82160FF8) walks them. That builder (0x82160EA8) reads
/// the other part at +4 and the kind at +8: 4 a hinge, opened to the
/// angle at +0x64 from 0; 7 a slide, shut at +0x98 and open at minus
/// +0x9C. The pivot (+0x0C) and the hinge's axis (+0x68) are read from
/// samples alone: on the gate, pivots on each leaf's hinge post, axes
/// straight up and down (one leaf's mirrored), so both leaves open the
/// same way.
#[derive(Debug, Clone, PartialEq)]
pub struct Constraint {
    /// The part whose body it hangs from (whose list holds it), and the
    /// part of the body it holds (+4).
    pub owner: usize,
    pub part: usize,
    /// 4 a hinge, 7 a slide (+8).
    pub kind: u32,
    /// Where it holds, model space (+0x0C).
    pub pivot: [f32; 3],
    /// A hinge's open angle, degrees (+0x64), and the limit before it
    /// (+0x60, 180 on the gate).
    pub open: f32,
    pub limit: f32,
    /// A hinge's axis (+0x68).
    pub axis: [f32; 3],
    /// A slide's shut and open places (+0x98, minus +0x9C).
    pub slide: (f32, f32),
    /// A slide's axis, model space (+0xA0). From samples: its leaf goes
    /// along it as its place goes down (the places are the owner's seen
    /// from the leaf): the double doors `_mountain_bld_bunkerdestroyed`
    /// and 78C1A4E0 have each leaf's axis pointing away from the middle.
    pub slide_axis: [f32; 3],
    /// A hinge is limited (+0x5C non-zero): it turns from `open - limit`
    /// to `open` degrees (the 360's hinge builder 0x8216A5D8, which makes
    /// a plain hinge when the word is 0).
    pub limited: bool,
    /// The joint's friction (+0x58): the limited hinge's and the ragdoll
    /// joint's most friction torque.
    pub friction: f32,
    /// A ragdoll joint's ([`RAGDOLL`]) two axes, model space: +0x40 and
    /// +0x4C.
    pub ragdoll_axes: [[f32; 3]; 2],
    /// A ragdoll joint's six angles, degrees, by offset: +0x28 and +0x2C,
    /// +0x30 and +0x34, +0x38 and +0x3C ([`Constraint::twist`],
    /// [`Constraint::cone`], [`Constraint::plane`]).
    pub ragdoll_angles: [f32; 6],
}

impl Constraint {
    /// A ragdoll joint's twist limits, degrees (+0x28, +0x2C): the 360's
    /// builder (0x8216AD30) stores them in radians at its Havok
    /// constraint's +0x104 and +0x108. Naming as twist, cone and plane is
    /// inferred (the order of a Havok ragdoll constraint's limits).
    pub fn twist(&self) -> (f32, f32) {
        (self.ragdoll_angles[0], self.ragdoll_angles[1])
    }

    /// A ragdoll joint's cone pair, degrees (+0x30, +0x34): the builder
    /// passes them negated, in radians, to 0x8262FDF0.
    pub fn cone(&self) -> (f32, f32) {
        (self.ragdoll_angles[2], self.ragdoll_angles[3])
    }

    /// A ragdoll joint's plane limits, degrees (+0x38, +0x3C): stored in
    /// radians at +0x12C and +0x130.
    pub fn plane(&self) -> (f32, f32) {
        (self.ragdoll_angles[4], self.ragdoll_angles[5])
    }

    /// A limited hinge's range, degrees: `open - limit` to `open`.
    pub fn hinge_range(&self) -> (f32, f32) {
        (self.open - self.limit, self.open)
    }
}

/// The hinge kind of [`Constraint::kind`].
pub const HINGE: u32 = 4;
/// The ragdoll joint kind (the 360's builder 0x8216B350 makes it with
/// 0x8216AD30): the human ragdoll's shoulders, hips, neck and spine.
pub const RAGDOLL: u32 = 5;
/// The slide kind.
pub const SLIDE: u32 = 7;

fn f32s<const N: usize>(r: &mut Reader) -> Result<[f32; N], OutOfBounds> {
    let mut out = [0.0; N];
    for v in &mut out {
        *v = f32::from_bits(r.u32()?);
    }
    Ok(out)
}

fn marker(data: &[u8], offset: usize, expected: u32) -> Result<(), PhysicsError> {
    if Reader::at(data, offset).u32()? != expected {
        return Err(PhysicsError::Marker { offset, expected });
    }
    Ok(())
}

/// A pointer field: a local fixup in the same section or a global one.
fn pointer(p: &Packfile, section: u32, field: u32) -> Result<Option<(u32, u32)>, PhysicsError> {
    let s = p.section(section)?;
    Ok(s.local(field)
        .map(|t| (section, t))
        .or_else(|| s.global(field)))
}

/// An `hkArray` at `field`: (section, data offset, count).
fn array(
    p: &Packfile,
    section: u32,
    field: u32,
    elem: usize,
) -> Result<(u32, usize, usize), PhysicsError> {
    let data = p.section(section)?.data;
    let n = Reader::at(data, (field as usize).saturating_add(4)).u32()? as usize;
    if n == 0 {
        return Ok((section, 0, 0));
    }
    let (s, at) = pointer(p, section, field)?.ok_or(PhysicsError::Object("array without data"))?;
    let len = n
        .checked_mul(elem)
        .ok_or(PhysicsError::Object("array too long"))?;
    Reader::at(p.section(s)?.data, at as usize).take(len)?;
    Ok((s, at as usize, n))
}

/// The `count` constraint records from `at` (see [`Constraint`]), each
/// with the part whose list holds it; `None` if any doesn't read so.
fn constraints(
    phy2: &[u8],
    parts: &[Part],
    parts_at: usize,
    at: usize,
    count: usize,
) -> Option<Vec<Constraint>> {
    // As many as the bytes left hold, no more (a count read from a
    // damaged header).
    if count > phy2.len().saturating_sub(at) / CONSTRAINT_LEN {
        return None;
    }
    let word = |o: usize| Reader::at(phy2, o).u32().ok();
    let float = |o: usize| word(o).map(f32::from_bits);
    let part_at = |v: u32| {
        let v = (v as usize).checked_sub(parts_at)?;
        (v.is_multiple_of(PART_LEN) && v / PART_LEN < parts.len()).then_some(v / PART_LEN)
    };
    // Each record's owner: the part whose list reaches it.
    let mut owner = std::collections::HashMap::new();
    for (i, p) in parts.iter().enumerate() {
        let mut next = p.unk_link;
        let mut steps = 0;
        while next != NONE && steps <= count {
            owner.insert(next as usize, i);
            next = word((next as usize).checked_add(0x10C)?)?;
            steps += 1;
        }
    }
    let mut out = Vec::with_capacity(count);
    for k in 0..count {
        let o = at + k * CONSTRAINT_LEN;
        if word(o)? != CONSTRAINT_START || word(o + CONSTRAINT_LEN - 4)? != CONSTRAINT_END {
            return None;
        }
        let v3 = |o: usize| Some([float(o)?, float(o + 4)?, float(o + 8)?]);
        out.push(Constraint {
            owner: *owner.get(&o)?,
            part: part_at(word(o + 4)?)?,
            kind: word(o + 8)?,
            pivot: v3(o + 0x0C)?,
            limit: float(o + 0x60)?,
            open: float(o + 0x64)?,
            axis: v3(o + 0x68)?,
            slide: (float(o + 0x98)?, -float(o + 0x9C)?),
            slide_axis: v3(o + 0xA0)?,
            limited: word(o + 0x5C)? != 0,
            friction: float(o + 0x58)?,
            ragdoll_axes: [v3(o + 0x40)?, v3(o + 0x4C)?],
            ragdoll_angles: [
                float(o + 0x28)?,
                float(o + 0x2C)?,
                float(o + 0x30)?,
                float(o + 0x34)?,
                float(o + 0x38)?,
                float(o + 0x3C)?,
            ],
        });
    }
    Some(out)
}

impl Physics {
    /// Parses a model's `PHY2` section.
    pub fn parse(phy2: &[u8]) -> Result<Self, PhysicsError> {
        let mut r = Reader::at(phy2, 0);
        let mut hdr = [0u32; 12];
        for w in &mut hdr {
            *w = r.u32()?;
        }
        if hdr[0] != VERSION {
            return Err(PhysicsError::Version(hdr[0]));
        }
        let (nparts, nbodies, nshapes) = (hdr[2] as usize, hdr[3] as usize, hdr[4] as usize);
        let pack_len = hdr[8] as usize;
        let pack = Reader::at(phy2, HEADER_LEN).take(pack_len)?;
        let p = Packfile::parse(pack)?;

        // Records, in order, after the packfile.
        // Counts from a bad header can pass the address space (a 32-bit
        // build's): too long for the file, as any length past its end.
        let parts_at = HEADER_LEN + pack_len;
        let too_long = PhysicsError::Truncated {
            offset: parts_at,
            len: usize::MAX,
        };
        let parts_len = nparts.checked_mul(PART_LEN).ok_or(too_long.clone())?;
        let bodies_len = nbodies.checked_mul(BODY_LEN).ok_or(too_long.clone())?;
        let shapes_len = nshapes.checked_mul(SHAPE_LEN).ok_or(too_long.clone())?;
        let records = parts_len
            .checked_add(bodies_len)
            .and_then(|n| n.checked_add(shapes_len))
            .ok_or(too_long)?;
        Reader::at(phy2, parts_at).take(records)?;
        let bodies_at = parts_at + parts_len;
        let shapes_at = bodies_at + bodies_len;
        let link = |offset: usize, base: usize, len: usize, n: usize, what| {
            let value = Reader::at(phy2, offset).u32()?;
            if value == NONE {
                return Ok(None);
            }
            let v = value as usize;
            if v < base || !(v - base).is_multiple_of(len) || (v - base) / len >= n {
                return Err(PhysicsError::Link {
                    offset,
                    value,
                    what,
                });
            }
            Ok(Some((v - base) / len))
        };

        let mut parts = Vec::with_capacity(nparts);
        for i in 0..nparts {
            let at = parts_at + i * PART_LEN;
            marker(phy2, at, 0xAAAA_AAAA)?;
            marker(phy2, at + PART_LEN - 4, 0xBBBB_BBBB)?;
            let mut r = Reader::at(phy2, at + 4);
            let position = f32s::<3>(&mut r)?;
            let rotation = f32s::<4>(&mut r)?;
            let (node_hash, node) = (r.u32()?, r.u32()?);
            let l = at + 0x28;
            parts.push(Part {
                position,
                rotation,
                node_hash,
                node,
                body: link(l, bodies_at, BODY_LEN, nbodies, "body")?,
                shape: link(l + 4, shapes_at, SHAPE_LEN, nshapes, "shape")?,
                unk_link: Reader::at(phy2, l + 8).u32()?,
                parent: link(l + 12, parts_at, PART_LEN, nparts, "part")?,
                first_child: link(l + 16, parts_at, PART_LEN, nparts, "part")?,
                next_sibling: link(l + 20, parts_at, PART_LEN, nparts, "part")?,
            });
        }

        let mut bodies = Vec::with_capacity(nbodies);
        for i in 0..nbodies {
            let at = bodies_at + i * BODY_LEN;
            marker(phy2, at, 0xCCCC_CCCC)?;
            marker(phy2, at + BODY_LEN - 4, 0xDDDD_DDDD)?;
            let mut r = Reader::at(phy2, at + 4);
            let inertia = f32s::<9>(&mut r)?;
            let centre_of_mass = f32s::<3>(&mut r)?;
            let [mass] = f32s::<1>(&mut r)?;
            let unk = f32s::<4>(&mut r)?;
            let mut unk_words = [0; 8];
            for w in &mut unk_words {
                *w = r.u32()?;
            }
            bodies.push(Body {
                inertia,
                centre_of_mass,
                mass,
                unk,
                unk_words,
            });
        }

        // The packfile's shapes.
        let cs = p.header.contents_section;
        let co = p.header.contents_offset;
        if p.class_of(cs, co)? != Some("WpArray") {
            return Err(PhysicsError::Object("contents is not a WpArray"));
        }
        let (asec, aat, n) = array(&p, cs, co + 8, 4)?;
        if n != nshapes {
            return Err(PhysicsError::Object(
                "WpArray length differs from the header",
            ));
        }

        let mut shapes = Vec::with_capacity(nshapes);
        for k in 0..nshapes {
            let at = shapes_at + k * SHAPE_LEN;
            marker(phy2, at, 0xEEEE_EEEE)?;
            let mut r = Reader::at(phy2, at + 4);
            let mut record = [0; 26];
            for w in &mut record {
                *w = r.u32()?;
            }
            if record[24] as usize != k || record[25] != NONE {
                return Err(PhysicsError::Shape {
                    shape: k,
                    what: "record out of order",
                });
            }
            let part =
                parts
                    .iter()
                    .position(|p| p.shape == Some(k))
                    .ok_or(PhysicsError::Shape {
                        shape: k,
                        what: "no part holds it",
                    })?;
            let bad = |what| PhysicsError::Shape { shape: k, what };
            let (ss, so) =
                pointer(&p, asec, (aat + 4 * k) as u32)?.ok_or(bad("null shape pointer"))?;
            let class = p.class_of(ss, so)?.ok_or(bad("shape has no class"))?;
            let data = p.section(ss)?.data;
            let o = so as usize;
            let vec3 = |off: usize| -> Result<[f32; 3], OutOfBounds> {
                f32s::<3>(&mut Reader::at(data, o + off))
            };
            let radius = f32::from_bits(Reader::at(data, o + 0x10).u32()?);
            let (radius, geometry) = match class {
                "hkpBoxShape" => (
                    radius,
                    Geometry::Box {
                        half_extents: vec3(0x20)?,
                    },
                ),
                "hkpSphereShape" => (radius, Geometry::Sphere),
                "hkpCapsuleShape" => (
                    radius,
                    Geometry::Capsule {
                        a: vec3(0x20)?,
                        b: vec3(0x30)?,
                    },
                ),
                "hkpConvexVerticesShape" => {
                    let (vs, va, blocks) = array(&p, ss, so + 0x40, 48)?;
                    let count = Reader::at(data, o + 0x4C).u32()? as usize;
                    if count > blocks * 4 {
                        return Err(bad("more vertices than blocks hold"));
                    }
                    let vdata = p.section(vs)?.data;
                    let mut vertices = Vec::with_capacity(count);
                    for i in 0..count {
                        let b = va + 48 * (i / 4) + 4 * (i % 4);
                        let c = |axis: usize| -> Result<f32, OutOfBounds> {
                            Ok(f32::from_bits(Reader::at(vdata, b + 16 * axis).u32()?))
                        };
                        vertices.push([c(0)?, c(1)?, c(2)?]);
                    }
                    let (ps, pa, np) = array(&p, ss, so + 0x50, 16)?;
                    let mut r = Reader::at(p.section(ps)?.data, pa);
                    let planes = (0..np)
                        .map(|_| f32s::<4>(&mut r))
                        .collect::<Result<_, _>>()?;
                    (radius, Geometry::Convex { vertices, planes })
                }
                "hkpMoppBvTreeShape" => {
                    let (ms, mo) =
                        pointer(&p, ss, so + 0x34)?.ok_or(bad("MOPP without a child"))?;
                    if p.class_of(ms, mo)? != Some("WpMeshShape16") {
                        return Err(bad("MOPP child is not a WpMeshShape16"));
                    }
                    let mdata = p.section(ms)?.data;
                    let radius = f32::from_bits(
                        Reader::at(mdata, (mo as usize).saturating_add(0x18)).u32()?,
                    );
                    let (pool_n, pool_at) = (record[16], record[18] as usize);
                    if pool_n > MAX_VERTICES {
                        return Err(bad("vertex pool too large"));
                    }
                    let pool = Reader::at(phy2, pool_at).take(6 * pool_n as usize)?;
                    let (subs, sub_at, nsub) = array(&p, ms, mo + 0x1C, 0x30)?;
                    let sdata = p.section(subs)?.data;
                    let mut vertices = Vec::new();
                    let mut triangles = Vec::new();
                    let mut flags = Vec::new();
                    for j in 0..nsub {
                        let sp = sub_at + 0x30 * j;
                        let mut r = Reader::at(sdata, sp);
                        let origin = f32s::<4>(&mut r)?;
                        let scale = f32s::<4>(&mut r)?;
                        let (ts, ta, nt) = array(&p, subs, sp as u32 + 0x20, 8)?;
                        // Compact the pool to the vertices this subpart uses.
                        let mut remap = std::collections::HashMap::new();
                        let mut r = Reader::at(p.section(ts)?.data, ta);
                        for _ in 0..nt {
                            let t = [r.u16()?, r.u16()?, r.u16()?];
                            flags.push(r.u16()?);
                            let mut tri = [0u32; 3];
                            for (out, &q) in tri.iter_mut().zip(&t) {
                                if u32::from(q) >= pool_n {
                                    return Err(bad("triangle index past the vertex pool"));
                                }
                                *out = *remap.entry(q).or_insert_with(|| {
                                    let v = &pool[6 * usize::from(q)..6 * usize::from(q) + 6];
                                    let c = |a: usize| {
                                        origin[a]
                                            + f32::from(u16::from_le_bytes([
                                                v[2 * a],
                                                v[2 * a + 1],
                                            ])) * scale[a]
                                    };
                                    vertices.push([c(0), c(1), c(2)]);
                                    (vertices.len() - 1) as u32
                                });
                            }
                            triangles.push(tri);
                        }
                    }
                    (
                        radius,
                        Geometry::Mesh {
                            vertices,
                            triangles,
                            flags,
                        },
                    )
                }
                other => {
                    return Err(PhysicsError::Class {
                        shape: k,
                        class: other.to_owned(),
                    });
                }
            };
            shapes.push(Shape {
                radius,
                geometry,
                part,
                record,
            });
        }
        let constraints = constraints(
            phy2,
            &parts,
            parts_at,
            shapes_at + nshapes * SHAPE_LEN,
            hdr[5] as usize,
        )
        .unwrap_or_default();
        Ok(Self {
            version: hdr[0],
            model: hdr[1],
            unk_0x14: [hdr[5], hdr[6], hdr[7]],
            parts,
            bodies,
            shapes,
            constraints,
        })
    }

    /// The body that moves shape `shape`: on its part or the nearest
    /// ancestor.
    pub fn body_of(&self, shape: usize) -> Option<usize> {
        let mut at = Some(self.shapes.get(shape)?.part);
        // Bounded: a malformed tree could loop.
        for _ in 0..=self.parts.len() {
            let part = self.parts.get(at?)?;
            if part.body.is_some() {
                return part.body;
            }
            at = part.parent;
        }
        None
    }

    /// Where shape `shape` sits in its body node's space
    /// ([`shape_node`](Self::shape_node)): its own part's place, position
    /// and rotation (x, y, z, w). A gantry's sign panel hangs 14 m up on a
    /// part of its own; across the archive's models this puts 720 of 724
    /// boxes inside their model's bounds, against 698 by the body node
    /// alone (convex shapes and meshes fit either way).
    pub fn shape_place(&self, shape: usize) -> Option<([f32; 3], [f32; 4])> {
        let part = self.parts.get(self.shapes.get(shape)?.part)?;
        Some((part.position, part.rotation))
    }

    /// The model node whose space shape `shape` is in.
    pub fn shape_node(&self, shape: usize) -> Option<u32> {
        let body = self.body_of(shape)?;
        self.parts
            .iter()
            .find(|p| p.body == Some(body))
            .map(|p| p.node)
    }

    /// The nodes shape `shape` goes by: the one its own part is of, and the
    /// one whose space it is in ([`shape_node`](Self::shape_node)), its
    /// body's. The two differ where one body carries the shapes of several
    /// nodes: a guard tower's small parts have shapes on nodes of their own
    /// and one body, on a node above them both.
    ///
    /// From the 360 code: loading a model's shapes (0x82167970) marks each
    /// with the part record that holds it, and a hit reads the node's name
    /// off that record (0x8216F090, for the health at 0x82288868 and the
    /// damage table's row at 0x82398B18).
    pub fn shape_nodes(&self, shape: usize) -> Option<[u32; 2]> {
        let own = self.parts.get(self.shapes.get(shape)?.part)?.node;
        Some([own, self.shape_node(shape)?])
    }
}

impl Geometry {
    /// A triangle mesh of the shape with its convex radius, as Havok
    /// collides with it: a box's half extents and a hull's vertices sit
    /// `radius` inside its surface (the hull's planes sit there). Positions
    /// and triangles wound counter-clockwise seen from outside (right-handed
    /// axes) for the closed shapes, as stored for meshes (their thin shell
    /// left out). Spheres and capsules are approximated, and a box's or a
    /// hull's corners are sharp where Havok's are rounded.
    pub fn triangles(&self, radius: f32) -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
        let pad = if radius.is_finite() {
            radius.max(0.0)
        } else {
            0.0
        };
        match self {
            Self::Box { half_extents } => {
                let h = half_extents.map(|e| e + pad);
                let v: Vec<[f32; 3]> = (0..8)
                    .map(|i| {
                        let s = |bit: usize, e: f32| if i >> bit & 1 == 1 { e } else { -e };
                        [s(0, h[0]), s(1, h[1]), s(2, h[2])]
                    })
                    .collect();
                let planes = [
                    [1.0, 0.0, 0.0, -h[0]],
                    [-1.0, 0.0, 0.0, -h[0]],
                    [0.0, 1.0, 0.0, -h[1]],
                    [0.0, -1.0, 0.0, -h[1]],
                    [0.0, 0.0, 1.0, -h[2]],
                    [0.0, 0.0, -1.0, -h[2]],
                ];
                (v.clone(), hull_faces(&v, &planes))
            }
            Self::Convex { vertices, planes } => {
                (inflate(vertices, planes, pad), hull_faces(vertices, planes))
            }
            Self::Mesh {
                vertices,
                triangles,
                ..
            } => (vertices.clone(), triangles.clone()),
            Self::Sphere => capsule([0.0; 3], [0.0; 3], radius),
            Self::Capsule { a, b } => capsule(*a, *b, radius),
        }
    }
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn normalise(a: [f32; 3]) -> [f32; 3] {
    let l = dot(a, a).sqrt();
    if l > 0.0 {
        [a[0] / l, a[1] / l, a[2] / l]
    } else {
        a
    }
}

/// Faces of a convex hull: for each plane, the vertices that reach it,
/// sorted around the plane's normal and fanned.
fn hull_faces(vertices: &[[f32; 3]], planes: &[[f32; 4]]) -> Vec<[u32; 3]> {
    let extent = vertices
        .iter()
        .flatten()
        .fold(0.0f32, |m, &c| m.max(c.abs()));
    let eps = 1e-3 * extent.max(1.0);
    let mut tris = Vec::new();
    for pl in planes {
        let n = normalise([pl[0], pl[1], pl[2]]);
        if !n.iter().all(|c| c.is_finite()) || dot(n, n) == 0.0 {
            continue;
        }
        let top = vertices
            .iter()
            .map(|&v| dot(n, v))
            .fold(f32::NEG_INFINITY, f32::max);
        let face: Vec<u32> = (0..vertices.len() as u32)
            .filter(|&i| dot(n, vertices[i as usize]) >= top - eps)
            .collect();
        if face.len() < 3 {
            continue;
        }
        let mut c = [0.0; 3];
        for &i in &face {
            for a in 0..3 {
                c[a] += vertices[i as usize][a] / face.len() as f32;
            }
        }
        // An in-plane basis (u, w) with u × w = n.
        let helper = if n[0].abs() < 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let u = normalise(cross(helper, n));
        let w = cross(n, u);
        let mut sorted: Vec<(f32, u32)> = face
            .iter()
            .map(|&i| {
                let d = sub(vertices[i as usize], c);
                (dot(d, w).atan2(dot(d, u)), i)
            })
            .collect();
        sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
        for k in 1..sorted.len() - 1 {
            tris.push([sorted[0].1, sorted[k].1, sorted[k + 1].1]);
        }
    }
    tris
}

/// A convex hull's `vertices` pushed out `pad` across the faces (of
/// `planes`) each lies on, to where those faces meet once moved out by
/// `pad`: at a corner where more than three meet, the nearest point to
/// all of them. None goes further than a box's corner does (`pad` times
/// the square root of 3), so a sharp edge grows no spike.
fn inflate(vertices: &[[f32; 3]], planes: &[[f32; 4]], pad: f32) -> Vec<[f32; 3]> {
    if pad <= 0.0 {
        return vertices.to_vec();
    }
    let extent = vertices
        .iter()
        .flatten()
        .fold(0.0f32, |m, &c| m.max(c.abs()));
    let eps = 1e-3 * extent.max(1.0);
    // Each face's normal and how far out along it the hull reaches.
    let faces: Vec<([f32; 3], f32)> = planes
        .iter()
        .map(|pl| normalise([pl[0], pl[1], pl[2]]))
        .filter(|n| n.iter().all(|c| c.is_finite()) && dot(*n, *n) > 0.0)
        .map(|n| {
            let top = vertices
                .iter()
                .map(|&v| dot(n, v))
                .fold(f32::NEG_INFINITY, f32::max);
            (n, top)
        })
        .collect();
    let most = pad * 3.0f32.sqrt();
    vertices
        .iter()
        .map(|&v| {
            // Least squares over the faces it lies on: the offset `o` with
            // n · o as near `pad` as can be for each face's normal n.
            let (mut m, mut s) = ([[0.0f32; 3]; 3], [0.0f32; 3]);
            for &(n, top) in &faces {
                if dot(n, v) < top - eps {
                    continue;
                }
                for a in 0..3 {
                    s[a] += n[a];
                    for b in 0..3 {
                        m[a][b] += n[a] * n[b];
                    }
                }
            }
            let o = solve(m, s.map(|x| x * pad)).unwrap_or_else(|| {
                let d = normalise(s);
                d.map(|x| x * pad)
            });
            let length = dot(o, o).sqrt();
            let o = if length > most {
                o.map(|x| x * most / length)
            } else {
                o
            };
            if o.iter().all(|c| c.is_finite()) {
                [v[0] + o[0], v[1] + o[1], v[2] + o[2]]
            } else {
                v
            }
        })
        .collect()
}

/// `x` with `m x = b` for a 3 x 3 `m`, by Cramer's rule; `None` when `m`
/// is near singular (the faces at a vertex don't pin it).
fn solve(m: [[f32; 3]; 3], b: [f32; 3]) -> Option<[f32; 3]> {
    let det3 = |c: [[f32; 3]; 3]| dot(c[0], cross(c[1], c[2]));
    let det = det3(m);
    if det.abs() < 1e-4 || !det.is_finite() {
        return None;
    }
    // m is symmetric: its rows are its columns.
    Some(std::array::from_fn(|k| {
        let mut c = m;
        c[k] = b;
        det3(c) / det
    }))
}

/// A low-polygon capsule between `a` and `b` (a sphere when they meet).
fn capsule(a: [f32; 3], b: [f32; 3], r: f32) -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
    const SIDES: u32 = 8;
    const RINGS: u32 = 2; // per hemisphere, plus the pole
    let axis = sub(b, a);
    let up = if dot(axis, axis) > 0.0 {
        normalise(axis)
    } else {
        [0.0, 1.0, 0.0]
    };
    let helper = if up[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let u = normalise(cross(helper, up));
    let w = cross(up, u);
    let mut v = Vec::new();
    // Rings from the bottom pole of `a` to the top pole of `b`.
    let mut rings: Vec<([f32; 3], f32, f32)> = Vec::new(); // centre, height, ring radius
    for k in 0..=RINGS {
        let t = std::f32::consts::FRAC_PI_2 * k as f32 / RINGS as f32;
        rings.push((a, -r * t.cos(), r * t.sin()));
    }
    for k in (0..=RINGS).rev() {
        let t = std::f32::consts::FRAC_PI_2 * k as f32 / RINGS as f32;
        rings.push((b, r * t.cos(), r * t.sin()));
    }
    for &(c, h, rr) in &rings {
        for s in 0..SIDES {
            let t = std::f32::consts::TAU * s as f32 / SIDES as f32;
            let (cs, sn) = (t.cos() * rr, t.sin() * rr);
            v.push([
                c[0] + up[0] * h + u[0] * cs + w[0] * sn,
                c[1] + up[1] * h + u[1] * cs + w[1] * sn,
                c[2] + up[2] * h + u[2] * cs + w[2] * sn,
            ]);
        }
    }
    let mut t = Vec::new();
    for ring in 0..rings.len() as u32 - 1 {
        for s in 0..SIDES {
            let (i0, i1) = (ring * SIDES + s, ring * SIDES + (s + 1) % SIDES);
            let (j0, j1) = (i0 + SIDES, i1 + SIDES);
            t.push([i0, i1, j1]);
            t.push([i0, j1, j0]);
        }
    }
    (v, t)
}

#[cfg(test)]
mod tests {

    /// A gate's hinge record (as `_pmcoutpost_gate`'s): found from the
    /// list of the part whose body it hangs from, its leaf's part by the
    /// offset at +4, its kind, pivot, angles and axis; one whose end
    /// marker is wrong reads as none.
    #[test]
    fn constraints_read_as_the_gates_hinges() {
        let part = |unk_link: u32| Part {
            position: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            node_hash: 0,
            node: 0,
            body: None,
            shape: None,
            unk_link,
            parent: None,
            first_child: None,
            next_sibling: None,
        };
        let (parts_at, at) = (0x10, 0x200);
        let mut b = vec![0u8; at + CONSTRAINT_LEN];
        let put = |b: &mut Vec<u8>, o: usize, w: u32| b[o..o + 4].copy_from_slice(&w.to_le_bytes());
        put(&mut b, at, CONSTRAINT_START);
        put(&mut b, at + 4, (parts_at + 2 * PART_LEN) as u32);
        put(&mut b, at + 8, HINGE);
        for (k, v) in [-6.57f32, 0.89, 0.0].into_iter().enumerate() {
            put(&mut b, at + 0x0C + 4 * k, v.to_bits());
        }
        put(&mut b, at + 0x60, 180f32.to_bits());
        put(&mut b, at + 0x64, 90f32.to_bits());
        put(&mut b, at + 0x6C, (-1f32).to_bits());
        // A slide's, as `_vzoutpost_wallgate` has them.
        put(&mut b, at + 0x9C, 7f32.to_bits());
        put(&mut b, at + 0xA4, 1f32.to_bits());
        put(&mut b, at + 0x10C, NONE);
        put(&mut b, at + CONSTRAINT_LEN - 4, CONSTRAINT_END);
        let parts = [part(at as u32), part(NONE), part(NONE)];
        let c = constraints(&b, &parts, parts_at, at, 1).expect("read");
        assert_eq!(
            c,
            [Constraint {
                owner: 0,
                part: 2,
                kind: HINGE,
                pivot: [-6.57, 0.89, 0.0],
                open: 90.0,
                limit: 180.0,
                axis: [0.0, -1.0, 0.0],
                slide: (0.0, -7.0),
                slide_axis: [0.0, 1.0, 0.0],
                limited: false,
                friction: 0.0,
                ragdoll_axes: [[0.0; 3]; 2],
                ragdoll_angles: [0.0; 6],
            }]
        );
        put(&mut b, at + CONSTRAINT_LEN - 4, 0);
        assert!(constraints(&b, &parts, parts_at, at, 1).is_none());
        assert_eq!(constraints(&b, &parts, parts_at, at, 0), Some(Vec::new()));
        // A count past the bytes there reads as none.
        assert!(constraints(&b, &parts, parts_at, at, usize::MAX / 2).is_none());
    }
    use super::*;
    use crate::havok::tests::PackBuilder;

    #[test]
    fn a_shape_is_in_the_vehicle_hull_set_by_bit_0_of_word_3() {
        let shape = |word3| Shape {
            radius: 0.0,
            geometry: Geometry::Sphere,
            part: 0,
            record: {
                let mut r = [0; 26];
                r[3] = word3;
                r
            },
        };
        // The M151's chassis: its hull's are 1, its wheels' 0, and its
        // class-5 shapes 2.
        assert!(shape(1).is_vehicle_hull());
        assert!(!shape(0).is_vehicle_hull());
        assert!(!shape(2).is_vehicle_hull());
    }

    fn le(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }
    fn lef(v: &[f32]) -> Vec<u8> {
        v.iter().flat_map(|f| f.to_le_bytes()).collect()
    }

    /// A packfile with a box, a convex cube and a mesh, and its PHY2 tail.
    fn section() -> Vec<u8> {
        let mut b = PackBuilder::new();
        let mut d = vec![0u8; 0x400];
        let put = |d: &mut Vec<u8>, at: usize, bytes: &[u8]| {
            d[at..at + bytes.len()].copy_from_slice(bytes)
        };
        // WpArray at 0: array of 3 pointers at 0x20.
        b.object(0, "WpArray");
        b.contents = 0;
        put(&mut d, 0x0C, &le(&[3, 0x8000_0000]));
        b.local.push((0x08, 0x20));
        b.local.push((0x20, 0x40));
        b.global.push((0x24, 2, 0x80));
        b.local.push((0x28, 0x200));
        // Box at 0x40.
        b.object(0x40, "hkpBoxShape");
        put(&mut d, 0x50, &lef(&[0.05]));
        put(&mut d, 0x60, &lef(&[1.0, 2.0, 3.0]));
        // Convex cube (±1) at 0x80: 8 vertices in 2 blocks at 0xE0, 6 planes at 0x140.
        b.object(0x80, "hkpConvexVerticesShape");
        put(&mut d, 0x90, &lef(&[0.05]));
        put(&mut d, 0xC4, &le(&[2, 0x8000_0000, 8]));
        b.local.push((0xC0, 0xE0));
        put(&mut d, 0xD4, &le(&[6, 0x8000_0000]));
        b.local.push((0xD0, 0x140));
        for blk in 0..2 {
            let ids: Vec<usize> = (4 * blk..4 * blk + 4).collect();
            for axis in 0..3 {
                let vals: Vec<f32> = ids
                    .iter()
                    .map(|&i| if i >> axis & 1 == 1 { 1.0 } else { -1.0 })
                    .collect();
                put(&mut d, 0xE0 + 48 * blk + 16 * axis, &lef(&vals));
            }
        }
        let planes = [
            [1.0, 0.0, 0.0, -1.05],
            [-1.0, 0.0, 0.0, -1.05],
            [0.0, 1.0, 0.0, -1.05],
            [0.0, -1.0, 0.0, -1.05],
            [0.0, 0.0, 1.0, -1.05],
            [0.0, 0.0, -1.0, -1.05],
        ];
        for (i, p) in planes.iter().enumerate() {
            put(&mut d, 0x140 + 16 * i, &lef(p));
        }
        // MOPP at 0x200 with its mesh at 0x240: one subpart at 0x280,
        // two triangles at 0x2C0.
        b.object(0x200, "hkpMoppBvTreeShape");
        b.local.push((0x234, 0x240));
        b.object(0x240, "WpMeshShape16");
        put(&mut d, 0x258, &lef(&[0.01]));
        put(&mut d, 0x260, &le(&[1, 0x8000_0000]));
        b.local.push((0x25C, 0x280));
        put(
            &mut d,
            0x280,
            &lef(&[10.0, 0.0, -5.0, 0.0, 0.5, 0.25, 1.0, 1.0]),
        );
        put(&mut d, 0x2A4, &le(&[2, 0x8000_0000]));
        b.local.push((0x2A0, 0x2C0));
        for (i, t) in [[0u16, 1, 2, 0], [2, 1, 3, 0]].iter().enumerate() {
            put(
                &mut d,
                0x2C0 + 8 * i,
                &t.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>(),
            );
        }
        b.data = d;
        let pack = b.build();

        let mut s = le(&[
            VERSION,
            0x1234_5678,
            3,
            2,
            3,
            0,
            0,
            0,
            pack.len() as u32,
            0,
            0,
            0,
        ]);
        s.extend(&pack);
        let parts_at = s.len() as u32;
        let bodies_at = parts_at + 3 * PART_LEN as u32;
        let shapes_at = bodies_at + 2 * BODY_LEN as u32;
        let pool_at = shapes_at + 3 * SHAPE_LEN as u32;
        let part = |node: u32, body: u32, shape: u32, parent: u32| {
            let mut p = le(&[0xAAAA_AAAA]);
            p.extend(lef(&[0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0]));
            p.extend(le(&[
                0xABCD,
                node,
                body,
                shape,
                NONE,
                parent,
                NONE,
                NONE,
                0xBBBB_BBBB,
            ]));
            p
        };
        // Part 0: the root, fixed body 0, the mesh. Part 1: node 2, dynamic
        // body 1, the box. Part 2: node 3, under part 1, the convex.
        let shape = |k: u32| shapes_at + k * SHAPE_LEN as u32;
        s.extend(part(0, bodies_at, shape(2), NONE));
        s.extend(part(2, bodies_at + BODY_LEN as u32, shape(0), parts_at));
        s.extend(part(3, NONE, shape(1), parts_at + PART_LEN as u32));
        for fixed in [true, false] {
            let mut b = le(&[0xCCCC_CCCC]);
            let (i, kg) = if fixed { (f32::MAX, 0.0) } else { (1.0, 10.0) };
            b.extend(lef(&[
                i, 0.0, 0.0, 0.0, i, 0.0, 0.0, 0.0, i, 0.0, 0.0, 0.0, kg, 0.3, 0.3, 0.3, 0.3,
            ]));
            b.extend(le(&[0; 8]));
            b.extend(le(&[0xDDDD_DDDD]));
            s.extend(b);
        }
        for k in 0..3u32 {
            let mut w = [0u32; 26];
            if k == 2 {
                w[3] = 2;
                w[16] = 4;
                w[18] = pool_at;
            }
            w[24] = k;
            w[25] = NONE;
            s.extend(le(&[0xEEEE_EEEE]));
            s.extend(le(&w));
        }
        // The mesh's vertex pool.
        for q in [[0u16, 0, 0], [2, 0, 0], [0, 4, 0], [2, 4, 4]] {
            s.extend(q.iter().flat_map(|v| v.to_le_bytes()));
        }
        s
    }

    /// The section and the offset of its first part record.
    fn fixture() -> (Vec<u8>, usize) {
        let s = section();
        let pack_len = u32::from_le_bytes(s[0x20..0x24].try_into().unwrap()) as usize;
        (s, HEADER_LEN + pack_len)
    }

    #[test]
    fn parses_shapes_and_attachments() {
        let (s, _) = fixture();
        let p = Physics::parse(&s).unwrap();
        assert_eq!(
            (p.model, p.parts.len(), p.bodies.len()),
            (0x1234_5678, 3, 2)
        );
        assert!(p.bodies[0].is_fixed() && !p.bodies[1].is_fixed());
        assert_eq!(
            p.shapes[0].geometry,
            Geometry::Box {
                half_extents: [1.0, 2.0, 3.0]
            }
        );
        assert_eq!(p.shapes[0].radius, 0.05);
        let Geometry::Convex { vertices, planes } = &p.shapes[1].geometry else {
            panic!()
        };
        assert_eq!((vertices.len(), planes.len()), (8, 6));
        assert_eq!(vertices[7], [1.0, 1.0, 1.0]);
        let Geometry::Mesh {
            vertices,
            triangles,
            flags,
        } = &p.shapes[2].geometry
        else {
            panic!()
        };
        assert_eq!(triangles, &[[0, 1, 2], [2, 1, 3]]);
        assert_eq!(flags.len(), triangles.len());
        assert_eq!(vertices[1], [11.0, 0.0, -5.0]);
        assert_eq!(vertices[3], [11.0, 1.0, -1.0]);
        assert_eq!(p.shapes[2].radius, 0.01);
        // The box sits on part 1 (dynamic body 1, node 2); the convex on
        // part 2, whose parent holds body 1; the mesh on the root.
        assert_eq!((p.body_of(0), p.shape_node(0)), (Some(1), Some(2)));
        assert_eq!((p.body_of(1), p.shape_node(1)), (Some(1), Some(2)));
        assert_eq!((p.body_of(2), p.shape_node(2)), (Some(0), Some(0)));
        // The convex is on a node of its own, which a hit on it goes by.
        assert_eq!(p.shape_nodes(1), Some([3, 2]));
        assert_eq!(p.shape_nodes(0), Some([2, 2]));
        assert_eq!(p.shape_nodes(3), None);
        // Each shape sits where its own part puts it.
        for k in 0..3 {
            let part = &p.parts[p.shapes[k].part];
            assert_eq!(p.shape_place(k), Some((part.position, part.rotation)));
        }
        assert_eq!(p.shape_place(3), None);
    }

    #[test]
    fn rejects_broken_links_and_records() {
        let (s, parts_at) = fixture();
        let mut bad = s.clone();
        bad[parts_at + 0x2C..parts_at + 0x30].copy_from_slice(&NONE.to_le_bytes());
        assert_eq!(
            Physics::parse(&bad).unwrap_err(),
            PhysicsError::Shape {
                shape: 2,
                what: "no part holds it"
            }
        );
        let mut bad = s.clone();
        bad[parts_at + 0x28] ^= 4; // body link off its record
        assert!(matches!(
            Physics::parse(&bad),
            Err(PhysicsError::Link { .. })
        ));
        let mut bad = s.clone();
        bad[parts_at] = 0; // part marker
        assert!(matches!(
            Physics::parse(&bad),
            Err(PhysicsError::Marker { .. })
        ));
        let mut bad = s;
        bad[0] = 0x38;
        assert_eq!(
            Physics::parse(&bad).unwrap_err(),
            PhysicsError::Version(0x38)
        );
    }

    #[test]
    fn triangulates_closed_shapes() {
        let cube = Geometry::Box {
            half_extents: [1.0, 2.0, 3.0],
        };
        let (v, t) = cube.triangles(0.0);
        assert_eq!((v.len(), t.len()), (8, 12));
        // Every face points away from the centre.
        for tri in &t {
            let [a, b, c] = tri.map(|i| v[i as usize]);
            let n = cross(sub(b, a), sub(c, a));
            assert!(dot(n, a) > 0.0, "{tri:?}");
        }
        let (v, t) = Geometry::Sphere.triangles(0.5);
        assert!(!t.is_empty() && v.iter().all(|p| (dot(*p, *p).sqrt() - 0.5).abs() < 1e-4));
    }

    #[test]
    fn closed_shapes_take_their_convex_radius() {
        let cube = Geometry::Box {
            half_extents: [1.0, 2.0, 3.0],
        };
        let (v, _) = cube.triangles(0.05);
        for p in &v {
            for (c, h) in p.iter().zip([1.05, 2.05, 3.05]) {
                assert!((c.abs() - h).abs() < 1e-5, "{p:?}");
            }
        }
        // The fixture's hull: a cube of ±1 inside planes at ±1.05.
        let (s, _) = fixture();
        let p = Physics::parse(&s).unwrap();
        let hull = &p.shapes[1];
        let Geometry::Convex { planes, .. } = &hull.geometry else {
            panic!()
        };
        let (v, t) = hull.geometry.triangles(hull.radius);
        assert_eq!((v.len(), t.len()), (8, 12));
        for p in &v {
            assert!(p.iter().all(|c| (c.abs() - 1.05).abs() < 1e-5), "{p:?}");
            // On or inside every plane.
            for pl in planes {
                assert!(dot([pl[0], pl[1], pl[2]], *p) + pl[3] < 1e-5, "{p:?}");
            }
        }
    }

    #[test]
    fn byte_flips_never_panic() {
        let (s, _) = fixture();
        for at in 0..s.len() {
            for v in [0, 1, 0x7f, 0xff] {
                let mut b = s.clone();
                b[at] = v;
                if let Ok(p) = Physics::parse(&b) {
                    for (k, sh) in p.shapes.iter().enumerate() {
                        let _ = (sh.geometry.triangles(sh.radius), p.shape_node(k));
                    }
                }
            }
        }
    }
}
