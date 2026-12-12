//! Decals: bullet marks and scorches cut from the world's own triangles.
//!
//! From the 360 code (the research thread's vfx map, `docs/fidelity/vfx.md`,
//! and its decal-table answer):
//!
//! - **The box** (`Decal_Project` 0x821E59A8): built from the hit point
//!   and the surface's normal. Nothing is cut where the struck object has
//!   a `DisableDecals` component.
//! - **The kind** sets the box's half-extent and its list ([`kind_of`]):
//!   `Rocket`, `Explosion`, `RocketLarge` or `ExplosionLarge` 3.0 in the
//!   large list; `WindowSpawner` (0x9620FEB7) 0.9, large; anything else
//!   (a bullet) 0.16 in the small list. The box's size comes from these,
//!   not from the decal record's own numbers.
//! - **Which decal**: the struck surface's word (`CONCRETE`, `WOOD`, ...)
//!   by the hit's damage key in the surface-by-damage table (the key
//!   tables' kind 5, reader 0x821AF2F0, lookup 0x82398A20; a surface or
//!   damage key the table lacks finds its first row or column) names a
//!   record of the decal table (`decaltable`, reader 0x821AD850, lookup
//!   0x821AD7C8), which gives the texture ([`DecalKeys`], [`DecalTable`]).
//!   A cell of 0 makes no decal.
//! - **At most 2 small decals a frame** (counter 0x82C2A5C0).
//! - **How many each list keeps** ([`Decals::frame`]): the manager
//!   (0x82C2A56C, `DecalMgr_FrameUpdate` 0x821E6590) trims each list
//!   once a frame (`DecalMgr_Expire` 0x821E7960), oldest first: down to
//!   [`LIST_CAP`] decals, then on while its decals' total area is
//!   [`AREA_BUDGET`] m² or more or their total bytes [`BYTE_BUDGET`] or
//!   more. A decal's area is half the cross product of each of its
//!   triangles, summed, and its bytes 84 a triangle (three 28-byte
//!   vertices) (record +0x554, +0x558, set by 0x821EA1B0). Both lists
//!   take the same limits. Decals have no lifetime and no fade: a trimmed
//!   one goes at once. Only a low blast's ground marks are timed.
//! - **At most 500 triangles a part** (`Decal_ClipToPart` 0x821E4F40).
//! - **Ground marks under a low blast** (`Explosion_GroundMarks`
//!   0x82292AE8): within its size of what is under it, three marks with
//!   `k = 1 - min(1, 0.25 height / size)`: 0.4 for 10 s over 8k m, 0.2
//!   for 5 s over 6k m, 0.1 for 2.5 s over 4k m ([`ground_marks`]).
//!   Higher, the explosion's own decal kind is cut where it struck.
//!
//! From the data: the decal table's 33 records (21 bullet marks of
//! 0.08 x 0.08 x 0.02, 12 large of 3 x 3 x 0.3, each with its textures);
//! the two surface-by-damage tables (kind 5, 34 surfaces by 8 damage
//! keys; kind 6, 30 by 9, naming the bullet marks' second textures).
//!
//! Inferred or invented here:
//!
//! - Only the kind 5 table is used; what picks kind 6 instead is open.
//! - A ground mark takes the `Explosion` cell for the surface under it,
//!   and its radius for its half-extent.
//! - Inferred: a decal the trim flags is gone that frame (the 360 flags
//!   it and frees it at the next frame's `DecalMgr_Age`). A
//!   ground mark's first number is taken as its opacity, fading out over
//!   its seconds.
//! - Only triangles facing the decal's normal are cut, and the cut lies
//!   [`LIFT`] off them.
//! - The records' own sizes, their last three words (0 and two record
//!   keys) and their second texture are not used.

use m2_math::glam::Vec3;

/// Triangles gathered from one part, at most.
pub const PER_PART: usize = 500;
/// Small decals started in one frame, at most.
pub const SMALL_PER_FRAME: u32 = 2;
/// Box half-extents: the large kinds, `WindowSpawner`'s, and the small.
pub const LARGE_DEPTH: f32 = 3.0;
pub const ODD_DEPTH: f32 = 0.9;
pub const SMALL_DEPTH: f32 = 0.16;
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

/// A decal's list and its box's half-extent (`depth`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Kind {
    pub large: bool,
    pub depth: f32,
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
        }
    } else if large {
        Kind {
            large: true,
            depth: LARGE_DEPTH,
        }
    } else {
        Kind {
            large: false,
            depth: SMALL_DEPTH,
        }
    }
}

/// A ground mark under a blast: its opacity, seconds and radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundMark {
    pub strength: f32,
    pub seconds: f32,
    pub radius: f32,
}

/// The three ground marks of a blast `height` metres over what is under
/// it, of size `size`; none when it is as high as its size or higher.
pub fn ground_marks(height: f32, size: f32) -> Option<[GroundMark; 3]> {
    if size <= 0.0 || height >= size {
        return None;
    }
    let k = 1.0 - (0.25 * height.max(0.0) / size).min(1.0);
    let mark = |strength, seconds, r: f32| GroundMark {
        strength,
        seconds,
        radius: r * k,
    };
    Some([
        mark(0.4, 10.0, 8.0),
        mark(0.2, 5.0, 6.0),
        mark(0.1, 2.5, 4.0),
    ])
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

/// The texture of the decal for `surface` struck by `damage`.
pub fn texture_for(keys: &DecalKeys, table: &DecalTable, surface: u32, damage: u32) -> Option<u32> {
    let key = keys.get(surface, damage)?;
    table.get(key).map(|r| r.textures[0]).filter(|&t| t != 0)
}

/// A decal in a list: its triangles, its opacity now, and its time left
/// (none: until pushed out).
#[derive(Clone, Debug, PartialEq)]
pub struct Decal {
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
    /// A new frame: the small limit starts over, timed decals (a blast's
    /// ground marks) age, and each list is trimmed ([`trim`]).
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
                depth: 3.0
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
                depth: 0.16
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

    #[test]
    fn a_low_blast_leaves_three_ground_marks() {
        let m = ground_marks(0.0, 4.0).unwrap();
        assert_eq!((m[0].strength, m[0].seconds, m[0].radius), (0.4, 10.0, 8.0));
        assert_eq!((m[2].seconds, m[2].radius), (2.5, 4.0));
        let half = ground_marks(2.0, 4.0).unwrap();
        assert!((half[0].radius - 8.0 * 0.875).abs() < 1e-5);
        assert!(ground_marks(4.0, 4.0).is_none());
        let mut d = Decals::default();
        d.keep(
            kind_of(m2_assets::name_hash("Explosion")),
            Decal {
                vertices: vec![
                    DecalVertex {
                        at: Vec3::ZERO,
                        uv: [0.0; 2]
                    };
                    3
                ],
                texture: 0,
                strength: 0.4,
                fade: Some((10.0, 10.0)),
            },
        );
        d.frame(5.0);
        assert!((d.large[0].alpha() - 0.2).abs() < 1e-5);
        d.frame(5.1);
        assert!(d.large.is_empty());
    }
    // The tables' layouts: a decal table of one record and a 2 x 2
    // surface-by-damage table, its first row and column the stand-ins.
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
