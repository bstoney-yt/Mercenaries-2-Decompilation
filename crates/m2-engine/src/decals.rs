//! Decals: marks cut from an object's own triangles by the 360's decal
//! manager (0x82C2A56C): the marks of rounds, and a spawner's window decal.
//!
//! **Who makes them.** From the 360 code, the manager's only insert is
//! `Decal_Project` (0x821E59A8), with three callers:
//!
//! - `Projectile_HitTest` (0x82296940, at 0x82296F7C): every round, rifle
//!   bullet or rocket, that strikes anything but water asks for a mark
//!   where it struck ([`cut_marks`]). In the running 360 game 8 rifle
//!   shots added 8 entries to the small list, twice; the 6 whose places
//!   were read lay within 1 cm of a concrete wall, and all 8 were still
//!   there some 14 s later (the project's measurement in OilCon020,
//!   2026-12-31).
//! - `Explosion_GroundMarks` (0x82292AE8): a blast's own decal. Not ported.
//! - `Spawner_StartEffect` (0x82240118), see [`window_decal`].
//!
//! An older note here said that rounds leave none, and that 0x82296940 was
//! no projectile's hit. Both were wrong. It rested on a look in Xenia that
//! found the lists empty through five rifle bursts and a grenade; why they
//! were is not known.
//!
//! From the 360 code:
//!
//! - **Who takes none**: an object with a `DisableDecals` component
//!   (0x83655974), and one whose `DisableDamageEffect` record (0x83655A88)
//!   for the round's `DamageKey` says `DisableDecal` and not `Strict`
//!   ([`crate::durability::undecaled`]). Data: of the 810-odd templates
//!   with one nearly all name `Rocket`, one `Bullet`, and none is
//!   `Strict`. `DisableMaterialEffect` (0x83655A0C) can refuse one
//!   surface of an object; the data's two templates with it refuse only the
//!   flying pieces (`Disable3DDecal`), so it is not read here.
//! - **The kind** sets the reach, the box's half width and the list
//!   ([`kind_of`]): `Rocket`, `Explosion`, `RocketLarge` or
//!   `ExplosionLarge` 3.0 and 3.0 in the large list; `WindowSpawner`
//!   (0x9620FEB7) 0.9, large; anything else 0.2 (0x820B8054) and 0.16
//!   (0x820F9504) in the small list.
//! - **Which decal**: the surface's word (`CONCRETE`, `WOOD`, ...) by the
//!   kind in one of two surface-by-damage tables (reader 0x821AF2F0, lookup
//!   0x82398A20; a key the table lacks finds its first row or column): kind
//!   5 where the round does the part it struck any damage (the damage
//!   table's cell for the two is over 0), kind 6 where it does none, as a
//!   bullet on a `Building` wall ([`keys_for`]). The cell names a record
//!   of the decal table (`decaltable`, reader 0x821AD850, lookup
//!   0x821AD7C8), which gives the texture ([`DecalKeys`],
//!   [`DecalTable`]). A cell of 0 makes no decal.
//! - **At most 2 small decals a frame** (counter 0x82C2A5C0, cleared by
//!   `Decals_FrameReset` 0x821E7A30). A hit counts before its surface is
//!   looked up, so one that leaves no mark counts too.
//! - **Which triangles**: those of the struck object's model that meet a
//!   ball of the reach about the hit (0x821E7CB0, `Decal_ClipTri`
//!   0x821E9300), at most 500, each laid flat along its own plane and cut
//!   to the texture's square about the hit (`Decal_ClipMesh` 0x821E4A88).
//!   Each surface met makes a decal of its own.
//! - **The terrain takes none that can be seen**: for a `TerrainObject`
//!   `Decal_ProjectOnBody` (0x821E8608) gives one triangle with its three
//!   corners in the same place, the hit, so there is nothing to draw.
//! - **How many each list keeps** ([`Decals::frame`]): the manager
//!   (`DecalMgr_FrameUpdate` 0x821E6590) trims each list once a frame
//!   (`DecalMgr_Expire` 0x821E7960), oldest first: down to [`LIST_CAP`]
//!   decals, then on while its decals' total area is [`AREA_BUDGET`] m²
//!   or more or their total bytes [`BYTE_BUDGET`] or more. A decal's area
//!   is half the cross product of each of its triangles, summed, and its
//!   bytes 84 a triangle (three 28-byte vertices) (record +0x554, +0x558,
//!   set by 0x821EA1B0). Both lists take the same limits. Decals have no
//!   lifetime and no fade: a trimmed one goes at once.
//! - **A decal goes with its object**: as a model's buffers are freed
//!   (`ModelRenderable_FreeBuffers` 0x821C3FB0) its decals are flagged to
//!   go ([`Decals::keep_on`]).
//! - A switch (0x8313409A) turns all decals off; only the start-up ini's
//!   `DisableDecals` key sets it (0x822193D8). Not ported.
//!
//! From the data: the decal table's 33 records (21 small marks of 0.08 x
//! 0.08 x 0.02, 12 large of 3 x 3 x 0.3, each with its textures); the two
//! surface-by-damage tables (kind 5, 34 surfaces by 8 damage keys; kind
//! 6, 30 by 9).
//!
//! Inferred or invented here:
//!
//! - A mark is cut from the object's collision, not its drawn model
//!   (which isn't kept to cut from), and a model's shapes all have one
//!   surface ([`crate::surface`]). Where the two lie apart the mark does
//!   too.
//! - A cut lies [`LIFT`] off its surface, and a triangle the round came
//!   through the back of is turned to face it where it is the one struck
//!   ([`SAME_FACE`]): collision shapes don't keep to one winding.
//! - The 360 turns a texture left to right on every other triangle of a
//!   strip; here it is the same way round on all.
//! - A decal the trim flags is gone that frame (the 360 flags it and
//!   frees it at the next frame's `DecalMgr_Age`).
//! - The records' own sizes, their last three words (0 and two record
//!   keys) and their second texture are not used.
//! - Not ported: marks on vehicles, the 3D pieces and the decal's own
//!   effect (the cells' other words), and a blast's decal.

use crate::physics::{StaticBody, StaticKey};
use m2_math::glam::{Quat, Vec3};

/// Triangles gathered from one part, at most.
pub const PER_PART: usize = 500;
/// Small decals started in one frame, at most.
pub const SMALL_PER_FRAME: u32 = 2;
/// Box half-extents: the large kinds, `WindowSpawner`'s, and the small
/// (0x820F9504).
pub const LARGE_DEPTH: f32 = 3.0;
pub const ODD_DEPTH: f32 = 0.9;
pub const SMALL_DEPTH: f32 = 0.16;
/// How far about a hit a small decal takes triangles from (0x820B8054);
/// the others' is their half-extent.
pub const SMALL_REACH: f32 = 0.2;
/// `WindowSpawner` (0x9620FEB7).
pub const ODD_KIND: u32 = 0x9620_feb7;
/// Decals a list keeps, at most (0x821E7960).
pub const LIST_CAP: usize = 50;
/// A list's decals' area kept under this, m² (0x820C77FC).
pub const AREA_BUDGET: f32 = 15_000.0;
/// A list's decals' vertex bytes kept under this (0x3E800).
pub const BYTE_BUDGET: usize = 256_000;
/// Vertex bytes a triangle takes: three 28-byte vertices (0x821EA1B0).
pub const TRIANGLE_BYTES: usize = 0x54;
/// How far a cut decal lies off its surface, metres (invented).
pub const LIFT: f32 = 0.01;
/// How far off a triangle's plane a round's hit still lies on it, metres
/// (invented; the ray's own error is far less).
pub const SAME_FACE: f32 = 0.02;

/// A decal's list, its box's half-extent (`depth`) and how far about the
/// hit its triangles are taken from (`reach`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Kind {
    pub large: bool,
    pub depth: f32,
    pub reach: f32,
}

/// The decal kind of a damage key (name hash): see the module notes.
pub fn kind_of(key: u32) -> Kind {
    let large = ["Rocket", "Explosion", "RocketLarge", "ExplosionLarge"]
        .iter()
        .any(|k| m2_assets::name_hash(k) == key);
    if key == ODD_KIND {
        Kind {
            large: true,
            depth: ODD_DEPTH,
            reach: ODD_DEPTH,
        }
    } else if large {
        Kind {
            large: true,
            depth: LARGE_DEPTH,
            reach: LARGE_DEPTH,
        }
    } else {
        Kind {
            large: false,
            depth: SMALL_DEPTH,
            reach: SMALL_REACH,
        }
    }
}

/// Where a spawner's start puts its `WindowSpawner` decal's centre, in
/// the spawner's frame: 0.25 across and 1.4 up (the floats at 0x820DABDC
/// and 0x820F8C94).
pub const WINDOW_OFFSET: Vec3 = Vec3::new(0.25, 1.4, 0.0);

/// A spawner's `WindowSpawner` decal ([`ODD_KIND`]) as its start places it:
/// the centre and the direction it is cast along, for a spawn place `at`
/// turned by `rotation`.
///
/// From the 360 code (`Spawner_StartEffect` 0x82240118, run when a
/// spawner's start delay ends): a spawner whose live flags byte +0x93
/// has bit 0x40 set casts one decal of kind 0x9620FEB7 through
/// `Decal_Project` 0x821E59A8, unless its owner object has the component
/// 0x9FA60C2C in store 0x83653C4C. The bit is the record's word at 104
/// being non-zero (`Spawner_InitFromRecord` 0x82242048), the field the
/// alpha reads as `rise_in`. The centre is the spawn place plus
/// [`WINDOW_OFFSET`] turned by its rotation (0x82855A48); the direction is
/// the rotation's own z axis (0x82855FB8).
pub fn window_decal(at: Vec3, rotation: Quat) -> (Vec3, Vec3) {
    (at + rotation * WINDOW_OFFSET, rotation * Vec3::Z)
}

/// A vertex of a cut decal: where, and where on its texture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DecalVertex {
    pub at: Vec3,
    pub uv: [f32; 2],
}

/// Cuts a decal from `triangles`: the box centred on `at`, facing
/// `normal`, `size` across and `depth` deep; triangles facing away are
/// left. A triangle list (three vertices a triangle).
pub fn cut(
    triangles: &[[Vec3; 3]],
    at: Vec3,
    normal: Vec3,
    size: f32,
    depth: f32,
) -> Vec<DecalVertex> {
    let n = normal.normalize_or(Vec3::Y);
    let u = if n.y.abs() < 0.9 {
        Vec3::Y.cross(n).normalize()
    } else {
        n.cross(Vec3::X).normalize()
    };
    let v = n.cross(u);
    let half = size * 0.5;
    let mut out = Vec::new();
    for t in triangles {
        let face = (t[1] - t[0]).cross(t[2] - t[0]);
        if face.length_squared() < 1e-12 || face.normalize().dot(n) < 0.1 {
            continue;
        }
        // Into the box's space: across, up, along the normal.
        let local = t.map(|p| {
            let d = p - at;
            Vec3::new(d.dot(u), d.dot(v), d.dot(n))
        });
        let mut poly = local.to_vec();
        for (axis, limit) in [(0, half), (1, half), (2, depth * 0.5)] {
            poly = clip(&poly, axis, limit, 1.0);
            poly = clip(&poly, axis, limit, -1.0);
            if poly.len() < 3 {
                break;
            }
        }
        if poly.len() < 3 {
            continue;
        }
        let vert = |p: Vec3| DecalVertex {
            at: at + u * p.x + v * p.y + n * (p.z + LIFT),
            uv: [p.x / size + 0.5, 0.5 - p.y / size],
        };
        for k in 1..poly.len() - 1 {
            out.extend([vert(poly[0]), vert(poly[k]), vert(poly[k + 1])]);
        }
    }
    out
}

/// Whether triangle `t` meets the ball of radius `reach` about `at`: what
/// `Decal_ClipTri` (0x821E9300) tests. One of no area doesn't.
fn meets_ball(t: &[Vec3; 3], at: Vec3, reach: f32) -> bool {
    let Some(n) = (t[1] - t[0]).cross(t[2] - t[0]).try_normalize() else {
        return false;
    };
    let off = (at - t[0]).dot(n);
    if off.abs() > reach {
        return false;
    }
    let foot = at - n * off;
    let edges = [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])];
    edges
        .iter()
        .all(|&(a, b)| (b - a).cross(foot - a).dot(n) >= 0.0)
        || edges.iter().any(|&(a, b)| {
            let along = b - a;
            let s = ((at - a).dot(along) / along.length_squared()).clamp(0.0, 1.0);
            at.distance(a + along * s) < reach
        })
}

/// The marks a round of `kind` flying `along` leaves where it struck at
/// `at`, from the struck object's triangles near there, each with its
/// surface: a triangle list for each surface met, in the order met.
///
/// From the 360 code (`Decal_Project` 0x821E59A8): each triangle that
/// meets the ball about the hit ([`Kind::reach`]) takes the texture flat
/// along its own plane, whichever way it faces: across by its normal
/// crossed with up (with x where it lies level), down by the normal
/// crossed with that, the hit in the texture's middle and its edge the
/// box's half-extent away; it is cut to the texture's edges, and at most
/// [`PER_PART`] triangles are left.
pub fn cut_marks(
    found: &[(u32, [Vec3; 3])],
    at: Vec3,
    along: Vec3,
    kind: Kind,
) -> Vec<(u32, Vec<DecalVertex>)> {
    let mut out: Vec<(u32, Vec<DecalVertex>)> = Vec::new();
    let half = kind.depth;
    let mut left = PER_PART;
    for (surface, t) in found {
        if left == 0 {
            break;
        }
        if !meets_ball(t, at, kind.reach) {
            continue;
        }
        let mut t = *t;
        let mut n = (t[1] - t[0]).cross(t[2] - t[0]).normalize();
        if n.dot(along) > 0.0 && (at - t[0]).dot(n).abs() < SAME_FACE {
            t.swap(1, 2);
            n = -n;
        }
        let u = n
            .cross(Vec3::Y)
            .try_normalize()
            .unwrap_or_else(|| n.cross(Vec3::X).normalize_or(Vec3::Z));
        let v = n.cross(u);
        let mut poly = t
            .map(|p| {
                let d = p - at;
                Vec3::new(d.dot(u), d.dot(v), d.dot(n))
            })
            .to_vec();
        for axis in [0, 1] {
            for side in [1.0, -1.0] {
                poly = clip(&poly, axis, half, side);
            }
        }
        if poly.len() < 3 {
            continue;
        }
        let vert = |p: Vec3| DecalVertex {
            at: at + u * p.x + v * p.y + n * (p.z + LIFT),
            uv: [0.5 + p.x * 0.5 / half, 0.5 + p.y * 0.5 / half],
        };
        let k = out.iter().position(|m| m.0 == *surface).unwrap_or_else(|| {
            out.push((*surface, Vec::new()));
            out.len() - 1
        });
        for i in 1..poly.len() - 1 {
            if left == 0 {
                break;
            }
            left -= 1;
            out[k]
                .1
                .extend([vert(poly[0]), vert(poly[i]), vert(poly[i + 1])]);
        }
    }
    out
}

/// Keeps the side of `side * p[axis] <= limit`.
fn clip(poly: &[Vec3], axis: usize, limit: f32, side: f32) -> Vec<Vec3> {
    let inside = |p: &Vec3| side * p[axis] <= limit;
    let mut out = Vec::with_capacity(poly.len() + 2);
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        match (inside(&a), inside(&b)) {
            (true, true) => out.push(b),
            (true, false) | (false, true) => {
                let t = (limit - side * a[axis]) / (side * (b[axis] - a[axis]));
                let cross = a + (b - a) * t;
                out.push(cross);
                if inside(&b) {
                    out.push(b);
                }
            }
            (false, false) => {}
        }
    }
    out
}

/// A record of the decal table: its key, its own sizes, its two
/// textures, and its last three words (unused).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DecalRecord {
    pub key: u32,
    pub size: [f32; 3],
    pub textures: [u32; 2],
    pub tail: [u32; 3],
}

/// The decal table (`decaltable`, type 0x3B0AABF8): its `DECL` chunk, a
/// word of count (high half) and version, then nine words a record.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DecalTable {
    pub records: Vec<DecalRecord>,
}

/// The decal table's asset type.
pub const DECAL_TABLE_TYPE: u32 = 0x3b0a_abf8;

fn word(data: &[u8], at: usize) -> Option<u32> {
    let b = data.get(at..at + 4)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

impl DecalTable {
    pub fn parse(data: &[u8]) -> Option<Self> {
        let tag = data.windows(4).position(|w| w == b"DECL")?;
        let count = (word(data, tag + 0x14)? >> 16) as usize;
        let first = tag + 0x18;
        let records = (0..count)
            .map(|i| {
                let at = first + 36 * i;
                let w = |k: usize| word(data, at + 4 * k);
                Some(DecalRecord {
                    key: w(0)?,
                    size: [
                        f32::from_bits(w(1)?),
                        f32::from_bits(w(2)?),
                        f32::from_bits(w(3)?),
                    ],
                    textures: [w(4)?, w(5)?],
                    tail: [w(6)?, w(7)?, w(8)?],
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self { records })
    }

    pub fn get(&self, key: u32) -> Option<&DecalRecord> {
        self.records.iter().find(|r| r.key == key)
    }
}

/// A surface-by-damage table of decal keys (the key tables' kinds 5 and
/// 6, type 0xDE982D61): rows of surface words, columns of damage keys,
/// each cell's first word a decal record's key.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DecalKeys {
    /// Its `INFO` kind (5 or 6).
    pub kind: u32,
    rows: Vec<u32>,
    columns: Vec<u32>,
    cells: Vec<u32>,
}

impl DecalKeys {
    /// Its `INFO` kind is the word at +0x44; rows and columns at +0x48
    /// and +0x4c, their keys from +0x50, then the cells (20 bytes each
    /// in both of the game's).
    pub fn parse(data: &[u8]) -> Option<Self> {
        let kind = word(data, 0x44)?;
        let (rows, columns) = (word(data, 0x48)? as usize, word(data, 0x4c)? as usize);
        if rows == 0 || columns == 0 || rows * columns > 1 << 16 {
            return None;
        }
        let keys = |from: usize, n: usize| {
            (0..n)
                .map(|i| word(data, from + 4 * i))
                .collect::<Option<Vec<_>>>()
        };
        let start = 0x50 + 4 * (rows + columns);
        let stride = data.len().checked_sub(start)? / (rows * columns);
        if stride < 4 {
            return None;
        }
        Some(Self {
            kind,
            rows: keys(0x50, rows)?,
            columns: keys(0x50 + 4 * rows, columns)?,
            cells: (0..rows * columns)
                .map(|i| word(data, start + stride * i))
                .collect::<Option<Vec<_>>>()?,
        })
    }

    /// A table of `rows` by `columns`, its `cells` row by row (for tests).
    pub fn from_cells(kind: u32, rows: Vec<u32>, columns: Vec<u32>, cells: Vec<u32>) -> Self {
        Self {
            kind,
            rows,
            columns,
            cells,
        }
    }

    /// The decal key for `surface` struck by `damage`; missing keys find
    /// the first row or column; `None` for 0.
    pub fn get(&self, surface: u32, damage: u32) -> Option<u32> {
        let r = self.rows.iter().position(|&k| k == surface).unwrap_or(0);
        let c = self.columns.iter().position(|&k| k == damage).unwrap_or(0);
        self.cells
            .get(r * self.columns.len() + c)
            .copied()
            .filter(|&k| k != 0)
    }
}

/// Which of the two surface-by-damage tables a hit is looked up in: kind 5
/// (`harming`) where it `harms` what it struck, else kind 6 (`harmless`).
/// From the 360 code (`Interaction_LookupDecal` 0x82398A20: its flag picks
/// 0x82DE4A40, kind 5, or 0x82DE4A64, kind 6; `Projectile_HitTest`
/// 0x82296940 sets it where the damage table's cell is over 0).
pub fn keys_for<'a, T>(harms: bool, harming: &'a T, harmless: &'a T) -> &'a T {
    if harms { harming } else { harmless }
}

/// The texture of the decal for `surface` struck by `damage`.
pub fn texture_for(keys: &DecalKeys, table: &DecalTable, surface: u32, damage: u32) -> Option<u32> {
    let key = keys.get(surface, damage)?;
    table.get(key).map(|r| r.textures[0]).filter(|&t| t != 0)
}

/// A decal in a list: its triangles, its opacity now, and its time left
/// (none: until pushed out).
#[derive(Clone, Debug, PartialEq)]
pub struct Decal {
    /// The fixed object it was cut into, and its body there
    /// ([`crate::Physics::static_body`]): it goes with it.
    pub on: Option<(StaticKey, StaticBody)>,
    /// Its texture (name hash).
    pub texture: u32,
    pub vertices: Vec<DecalVertex>,
    pub strength: f32,
    pub fade: Option<(f32, f32)>,
}

impl Decal {
    /// Its surface area, m²: half the cross product of each triangle's
    /// edges, summed (record +0x554, 0x821EA1B0).
    pub fn area(&self) -> f32 {
        self.vertices
            .chunks_exact(3)
            .map(|t| 0.5 * (t[1].at - t[0].at).cross(t[2].at - t[0].at).length())
            .sum()
    }

    /// Its vertex bytes: 84 a triangle (record +0x558).
    pub fn bytes(&self) -> usize {
        self.vertices.len() / 3 * TRIANGLE_BYTES
    }

    /// Its opacity now.
    pub fn alpha(&self) -> f32 {
        match self.fade {
            Some((left, all)) if all > 0.0 => self.strength * (left / all).clamp(0.0, 1.0),
            _ => self.strength,
        }
    }
}

/// The two lists.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Decals {
    pub small: Vec<Decal>,
    pub large: Vec<Decal>,
    small_this_frame: u32,
    /// Asked for and cut, and refused (by the frame's limit or a
    /// `DisableDecals`), for the log.
    pub made: u32,
    pub refused: u32,
}

impl Decals {
    /// Drops the decals of objects that are gone. From the 360 code: a
    /// model whose buffers are freed flags its decals (0x821C3FB0).
    ///
    /// The port puts an object's body up anew as a part of it breaks off,
    /// under another key where `moved` gives one: a decal stays while
    /// there is still a face of it where it lies, so those on the part
    /// that broke go (inferred).
    pub fn keep_on(
        &mut self,
        physics: &crate::Physics,
        moved: impl Fn(StaticKey) -> Option<StaticKey>,
    ) {
        let now = |d: &Decal, key: StaticKey| {
            let body = physics.static_body(key)?;
            let t = d.vertices.first_chunk::<3>()?.map(|v| v.at);
            let at = (t[0] + t[1] + t[2]) / 3.0;
            let reach = LIFT + SAME_FACE;
            physics
                .triangles_of(key, at, reach, PER_PART)
                .iter()
                .any(|f| meets_ball(&f.1, at, reach))
                .then_some((key, body))
        };
        for list in [&mut self.small, &mut self.large] {
            list.retain_mut(|d| {
                let Some((key, body)) = d.on else {
                    return true;
                };
                if physics.static_body(key) == Some(body) {
                    return true;
                }
                d.on = now(d, key).or_else(|| now(d, moved(key)?));
                d.on.is_some()
            });
        }
    }

    /// A new frame: the small limit starts over, timed decals age, and
    /// each list is trimmed ([`trim`]).
    pub fn frame(&mut self, dt: f32) {
        self.small_this_frame = 0;
        for list in [&mut self.small, &mut self.large] {
            list.retain_mut(|d| match &mut d.fade {
                Some((left, _)) => {
                    *left -= dt;
                    *left > 0.0
                }
                None => true,
            });
            trim(list);
        }
    }

    /// Whether a decal of `kind` may be made now (the small list's
    /// per-frame limit), counting it if so.
    pub fn may(&mut self, kind: Kind) -> bool {
        if kind.large {
            return true;
        }
        if self.small_this_frame >= SMALL_PER_FRAME {
            self.refused += 1;
            return false;
        }
        self.small_this_frame += 1;
        true
    }

    /// Keeps `decal` at the end of its list (trimmed at the next frame).
    pub fn keep(&mut self, kind: Kind, decal: Decal) {
        if decal.vertices.is_empty() {
            return;
        }
        if kind.large {
            self.large.push(decal);
        } else {
            self.small.push(decal);
        }
        self.made += 1;
    }
}

/// Drops a list's oldest decals as `DecalMgr_Expire` (0x821E7960) flags
/// them: first all but [`LIST_CAP`], then more while the rest's area is
/// [`AREA_BUDGET`] or more or their bytes [`BYTE_BUDGET`] or more.
pub fn trim(list: &mut Vec<Decal>) {
    let mut drop = list.len().saturating_sub(LIST_CAP);
    let mut area: f32 = list[drop..].iter().map(Decal::area).sum();
    let mut bytes: usize = list[drop..].iter().map(Decal::bytes).sum();
    while drop < list.len() && (area >= AREA_BUDGET || bytes >= BYTE_BUDGET) {
        area -= list[drop].area();
        bytes -= list[drop].bytes();
        drop += 1;
    }
    list.drain(..drop);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_take_the_360s_depths_and_lists() {
        let h = m2_assets::name_hash;
        assert_eq!(
            kind_of(h("Rocket")),
            Kind {
                large: true,
                depth: 3.0,
                reach: 3.0
            }
        );
        assert_eq!(kind_of(h("ExplosionLarge")).depth, 3.0);
        assert_eq!(kind_of(ODD_KIND).depth, 0.9);
        assert_eq!(m2_assets::name_hash("WindowSpawner"), ODD_KIND);
        assert!(kind_of(ODD_KIND).large);
        assert_eq!(
            kind_of(h("Bullet")),
            Kind {
                large: false,
                depth: 0.16,
                reach: 0.2
            }
        );
        assert_eq!(h("Rocket"), 0x5434_c7ed);
        assert_eq!(h("Explosion"), 0x1693_0afe);
    }

    #[test]
    fn two_small_decals_a_frame_and_the_lists_keep_their_newest() {
        let mut d = Decals::default();
        let small = kind_of(0);
        let large = kind_of(m2_assets::name_hash("Explosion"));
        assert!(d.may(small) && d.may(small));
        assert!(!d.may(small));
        assert!(d.may(large));
        d.frame(0.016);
        assert!(d.may(small));
        let mark = |s| Decal {
            vertices: vec![
                DecalVertex {
                    at: Vec3::ZERO,
                    uv: [0.0; 2]
                };
                3
            ],
            on: None,
            texture: 0,
            strength: s,
            fade: None,
        };
        // 0x821E7960: at most 50 a list, the oldest going, at the frame.
        for i in 0..LIST_CAP + 3 {
            d.keep(large, mark(i as f32));
        }
        assert_eq!(d.large.len(), LIST_CAP + 3);
        d.frame(0.0);
        assert_eq!(d.large.len(), LIST_CAP);
        assert_eq!(d.large[0].strength, 3.0);
        // No lifetime: a minute on, all still there at full strength.
        d.frame(60.0);
        assert_eq!(d.large.len(), LIST_CAP);
        assert_eq!(d.large[0].alpha(), 3.0);
    }

    // A mark on the floor: the triangle under it cut to the box, lifted
    // off it, its texture across the box; a wall facing away is left.
    #[test]
    fn a_decal_is_cut_from_the_triangles_facing_it() {
        let floor = [
            Vec3::new(-5.0, 0.0, -5.0),
            Vec3::new(5.0, 0.0, 5.0),
            Vec3::new(5.0, 0.0, -5.0),
        ];
        let cut_floor = cut(&[floor], Vec3::ZERO, Vec3::Y, 1.0, 0.2);
        assert!(!cut_floor.is_empty());
        for v in &cut_floor {
            assert!(
                v.at.x.abs() <= 0.5 + 1e-4 && v.at.z.abs() <= 0.5 + 1e-4,
                "{v:?}"
            );
            assert!((v.at.y - LIFT).abs() < 1e-5);
            assert!((0.0..=1.0).contains(&v.uv[0]) && (0.0..=1.0).contains(&v.uv[1]));
        }
        let away = [floor[0], floor[2], floor[1]];
        assert!(cut(&[away], Vec3::ZERO, Vec3::Y, 1.0, 0.2).is_empty());
        // Beyond the box's depth: nothing.
        let deep = floor.map(|p| p - Vec3::Y * 0.5);
        assert!(cut(&[deep], Vec3::ZERO, Vec3::Y, 1.0, 0.2).is_empty());
    }

    /// A square `side` across of two triangles, `n` times over
    /// (`2n` triangles).
    fn squares(side: f32, n: usize) -> Decal {
        let v = |x: f32, z: f32| DecalVertex {
            at: Vec3::new(x, 0.0, z),
            uv: [0.0; 2],
        };
        let mut vertices = Vec::new();
        for _ in 0..n {
            vertices.extend([v(0.0, 0.0), v(side, 0.0), v(side, side)]);
            vertices.extend([v(0.0, 0.0), v(side, side), v(0.0, side)]);
        }
        Decal {
            on: None,
            texture: 0,
            vertices,
            strength: 1.0,
            fade: None,
        }
    }

    // 0x821E7960 and the record's +0x554 / +0x558 (0x821EA1B0): a list
    // is trimmed, oldest first, until its area is under 15,000 m² and its
    // bytes under 256,000, at 84 bytes a triangle.
    #[test]
    fn a_list_keeps_under_its_area_and_byte_budgets() {
        let d = squares(2.0, 3);
        assert!((d.area() - 12.0).abs() < 1e-4);
        assert_eq!(d.bytes(), 6 * 84);
        // Area: blast marks of 3,600 m² (60 m across): 5 make 18,000, so
        // the oldest go until 4 (14,400) are left.
        let mut list: Vec<Decal> = (0..5).map(|_| squares(60.0, 1)).collect();
        list[4].strength = 0.5;
        trim(&mut list);
        assert_eq!(list.len(), 4);
        assert_eq!(list[3].strength, 0.5);
        // Exactly the budget is too much.
        let mut list: Vec<Decal> = (0..2).map(|_| squares(7500f32.sqrt(), 1)).collect();
        trim(&mut list);
        assert_eq!(list.len(), 1);
        // Bytes: 1,000 triangles (84,000 bytes) of small area each; 4
        // make 336,000, so the oldest goes and 3 (252,000) are left.
        let mut list: Vec<Decal> = (0..4).map(|_| squares(0.01, 500)).collect();
        trim(&mut list);
        assert_eq!(list.len(), 3);
    }

    /// A 4 m wall across z at `z`, facing -z (or +z turned), 4 m high.
    fn wall(z: f32, turned: bool) -> Vec<[Vec3; 3]> {
        let p = |x: f32, y: f32| Vec3::new(x, y, z);
        let t = [
            [p(-2.0, 0.0), p(-2.0, 4.0), p(2.0, 4.0)],
            [p(-2.0, 0.0), p(2.0, 4.0), p(2.0, 0.0)],
        ];
        t.into_iter()
            .map(|[a, b, c]| if turned { [a, c, b] } else { [a, b, c] })
            .collect()
    }

    fn of(surface: u32, t: Vec<[Vec3; 3]>) -> Vec<(u32, [Vec3; 3])> {
        t.into_iter().map(|t| (surface, t)).collect()
    }

    // 0x821E59A8: a bullet's mark is the texture's square, 0.32 m across,
    // upright about the hit, on the side the round came from however the
    // wall is wound.
    #[test]
    fn a_rounds_mark_is_a_square_about_its_hit_on_the_side_struck() {
        let small = kind_of(m2_assets::name_hash("Bullet"));
        let at = Vec3::new(0.3, 1.5, 5.0);
        for turned in [false, true] {
            let marks = cut_marks(&of(7, wall(5.0, turned)), at, Vec3::Z, small);
            assert_eq!(marks.len(), 1, "one surface, one mark");
            assert_eq!(marks[0].0, 7);
            let (mut lo, mut hi) = (Vec3::MAX, Vec3::MIN);
            for v in &marks[0].1 {
                (lo, hi) = (lo.min(v.at), hi.max(v.at));
                assert!((v.at.z - (5.0 - LIFT)).abs() < 1e-5, "{v:?}");
                // Its top is the texture's top.
                let down = (at.y - v.at.y) / 0.32 + 0.5;
                assert!((v.uv[1] - down).abs() < 1e-4, "{v:?}");
            }
            let size = hi - lo;
            assert!((size.x - 0.32).abs() < 1e-4 && (size.y - 0.32).abs() < 1e-4);
            assert!(((hi + lo) * 0.5 - at).truncate().length() < 1e-4);
            for t in marks[0].1.chunks_exact(3) {
                let n = (t[1].at - t[0].at).cross(t[2].at - t[0].at);
                assert!(n.z < 0.0, "turned {turned}: it faces the shooter");
            }
        }
    }

    // 0x821E9300: triangles are taken within 0.2 m of the hit, whichever
    // way they face, and each surface has a mark of its own.
    #[test]
    fn a_mark_takes_what_is_within_its_reach_and_one_a_surface() {
        let small = kind_of(0);
        let at = Vec3::new(0.0, 1.5, 5.0);
        let both = |z| [of(7, wall(5.0, false)), of(9, wall(z, true))].concat();
        let marks = cut_marks(&both(5.15), at, Vec3::Z, small);
        assert_eq!(marks.iter().map(|m| m.0).collect::<Vec<_>>(), [7, 9]);
        // The far side of a thin wall keeps facing away.
        assert!(marks[1].1.iter().all(|v| v.at.z > 5.15));
        let marks = cut_marks(&both(5.25), at, Vec3::Z, small);
        assert_eq!(marks.iter().map(|m| m.0).collect::<Vec<_>>(), [7]);
        // A box round a long triangle can hold the hit, the triangle not.
        let slope = [
            Vec3::new(-9.0, 0.0, 5.0),
            Vec3::new(9.0, 20.0, 5.0),
            Vec3::new(9.0, 0.0, 5.0),
        ];
        assert!(cut_marks(&[(7, slope)], Vec3::new(-5.0, 9.0, 5.0), Vec3::Z, small).is_empty());
    }

    // 0x82398A20 and 0x82296F7C: a round that does the wall no damage is
    // looked up in the other table.
    #[test]
    fn a_harmless_hit_has_a_table_of_its_own() {
        assert_eq!(*keys_for(true, &5, &6), 5);
        assert_eq!(*keys_for(false, &5, &6), 6);
    }

    // 0x821C3FB0: a mark goes as its object does. An object put up anew,
    // under its own key or another, keeps those still on a face of it.
    #[test]
    fn a_mark_goes_with_its_object() {
        use crate::{CollisionShape, Physics};
        let corners = wall(-1.0, false).concat();
        let shape = CollisionShape::mesh(&corners, &[[0, 1, 2], [3, 4, 5]]).unwrap();
        let put = |p: &mut Physics, key, x: f32| {
            p.add_static(key, &shape, Vec3::X * x, Quat::IDENTITY);
        };
        let marked = |p: &Physics, key, x: f32| {
            let at = Vec3::new(x, 0.1, -1.0);
            let found = p.triangles_of(key, at, 0.2, PER_PART);
            let mark = cut_marks(&found, at, Vec3::Z, kind_of(0)).remove(0);
            Decal {
                on: Some((key, p.static_body(key).unwrap())),
                vertices: mark.1,
                ..squares(0.3, 1)
            }
        };
        let (a, b, c) = (
            StaticKey::Object(1),
            StaticKey::Entity(2),
            StaticKey::Entity(3),
        );
        let mut p = Physics::new();
        put(&mut p, a, 0.0);
        put(&mut p, b, 9.0);
        let mut d = Decals {
            small: vec![marked(&p, a, 0.0), marked(&p, b, 9.0), squares(0.3, 1)],
            ..Default::default()
        };
        let on = |d: &Decals| {
            d.small
                .iter()
                .map(|d| d.on.map(|o| o.0))
                .collect::<Vec<_>>()
        };
        d.keep_on(&p, |_| None);
        assert_eq!(on(&d), [Some(a), Some(b), None]);
        // Put up anew as it was: kept.
        p.remove_static(a);
        put(&mut p, a, 0.0);
        d.keep_on(&p, |_| None);
        assert_eq!(on(&d), [Some(a), Some(b), None]);
        // Under another key: kept, as that one's.
        p.remove_static(a);
        put(&mut p, c, 0.0);
        d.keep_on(&p, |k| (k == a).then_some(c));
        assert_eq!(on(&d), [Some(c), Some(b), None]);
        // Anew without the face the mark is on, and gone altogether.
        p.remove_static(c);
        put(&mut p, c, 3.0);
        p.remove_static(b);
        d.keep_on(&p, |_| None);
        assert_eq!(on(&d), [None]);
    }

    #[test]
    fn a_window_spawner_casts_its_decal_from_over_its_spawn_place() {
        // Unturned: 0.25 across and 1.4 up, cast along +z.
        let (at, dir) = window_decal(Vec3::new(10.0, 2.0, -3.0), Quat::IDENTITY);
        assert!((at - Vec3::new(10.25, 3.4, -3.0)).length() < 1e-5, "{at}");
        assert!((dir - Vec3::Z).length() < 1e-6);
        // A quarter turn about up carries the offset and the direction
        // round with it.
        let turn = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let (at, dir) = window_decal(Vec3::ZERO, turn);
        assert!((at - Vec3::new(0.0, 1.4, -0.25)).length() < 1e-5, "{at}");
        assert!((dir - Vec3::X).length() < 1e-5, "{dir}");
    }

    #[test]
    fn the_tables_name_a_texture_by_surface_and_damage() {
        let mut d = vec![0u8; 0x28];
        d.extend_from_slice(b"DECL");
        d.extend_from_slice(&[0; 16]);
        d.extend_from_slice(&0x0001_0001u32.to_le_bytes());
        for w in [
            7u32,
            0x3da3_d70a,
            0x3da3_d70a,
            0x3ca3_d70a,
            0xabcd,
            0,
            0,
            0,
            0,
        ] {
            d.extend_from_slice(&w.to_le_bytes());
        }
        let table = DecalTable::parse(&d).unwrap();
        assert_eq!(table.records.len(), 1);
        assert!((table.records[0].size[0] - 0.08).abs() < 1e-6);
        let mut k = vec![0u8; 0x44];
        for w in [5u32, 2, 2, 10, 11, 20, 21] {
            k.extend_from_slice(&w.to_le_bytes());
        }
        for cell in [0u32, 7, 0, 0] {
            k.extend_from_slice(&cell.to_le_bytes());
            k.extend_from_slice(&[0; 16]);
        }
        let keys = DecalKeys::parse(&k).unwrap();
        assert_eq!(keys.kind, 5);
        assert_eq!(texture_for(&keys, &table, 10, 21), Some(0xabcd));
        assert_eq!(
            texture_for(&keys, &table, 99, 21),
            Some(0xabcd),
            "first row"
        );
        assert_eq!(texture_for(&keys, &table, 11, 21), None);
        assert_eq!(texture_for(&keys, &table, 10, 20), None);
    }
}
