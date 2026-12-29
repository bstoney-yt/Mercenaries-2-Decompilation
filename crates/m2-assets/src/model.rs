//! Model assets: node hierarchy, materials, level-of-detail segments and
//! the vertex and index data of every primitive group.
//!
//! A model (asset type hash `5b724250`, after the engine's `PgModel`) is a
//! `UCFX` container with these top-level sections, in this order:
//!
//! ```text
//! INFO  0x48 bytes                      header, below
//! HIER  0xB0 bytes per node             node hierarchy
//! MTRL  variable records                materials
//! TINY  u32 n + u32 * n                (optional) per sub-object, the layer entity it is
//! BSHP  8 bytes per blend shape         (optional) {u32 name hash, u32 0}
//! SEGM  4 bytes per segment             {u16 node, u8 geometry slot, u8 LOD mask}
//! PHY2, STAM/                          (optional) collision and state machine
//! MIXR/                                (optional) the parts a person model
//!                                       mixes into looks ([`mixer`](crate::mixer))
//! GEOM/ INFO   u32 geometry count
//!       INDX   u16 geometry slot per geometry
//!       MESH/ | SKIN/ | TINY/  one per geometry:
//!             INFO   u32 primitive group count
//!             PRMG/  one per group:
//!                    INFO   group header, below
//!                    STRM/  info {u32 declaration records, u32 stride, u32 vertices}
//!                           decl D3DVERTEXELEMENT9 records (see [`vertex`](crate::vertex))
//!                           data stream 0 vertices
//!                    AREA/  (MESH only) info {u32 n}, data f16 per strip triangle
//!                    IBUF/  info {u32 n}, data u16 indices (a triangle strip)
//!                    PRMT   16 bytes per draw range, below
//!                    BSHP/  (SKIN, one per morph target) info {1, 8, vertices},
//!                           decl (end record only), data f16x4 position deltas
//!                    BSHI   (with morph targets) opaque
//! ```
//!
//! Top-level `INFO`:
//!
//! ```text
//! 0x00  u32      version (0x39)
//! 0x04  f32 x 3  bounding box minimum, model space
//! 0x10  f32 x 3  bounding box maximum
//! 0x1C  u32      flags (0x800 on skinned models, 0x400 on TINY models)
//! 0x20  u32      node count
//! 0x24  u32      material count
//! 0x28  u32      segment count
//! 0x2C  u32      geometry slot count
//! 0x30  u32      blend shape count
//! 0x34  u32      LOD count
//! 0x38  f32      probably a draw or LOD distance
//! 0x3C  f32      unknown (always 5.0)
//! 0x40  u16 x 2  unknown
//! 0x44  u16      LOD mask that needs streamed chunks (approximate)
//! 0x46  u16      LOD mask drawable from the resident asset (approximate)
//! ```
//!
//! `HIER` node:
//!
//! ```text
//! 0x00  u32       name hash (the root's is the asset's name hash)
//! 0x04  u16       flags
//! 0x06  i16 x 3   first child, parent, next sibling (-1 = none)
//! 0x0C  u32       unknown (0)
//! 0x10  f32 x 16  local transform, D3DX layout (row vectors)
//! 0x50  f32 x 16  inverse bind transform, D3DX layout
//! 0x90  f32 x 4   bounding box minimum (w = 1)
//! 0xA0  f32 x 4   bounding box maximum (w = 1)
//! ```
//!
//! `MTRL` record:
//!
//! ```text
//! 0x00  u32       name hash
//! 0x04  f32 x 25  shader constants (layout unknown)
//! 0x68  u16       flags
//! 0x6A  u16       texture count n
//! 0x6C  u32 x n   texture asset name hashes (0 = none)
//!       u32       probably a shader or technique id
//!       u32       surface: the name hash of what it is made of (`GENERIC`, `METAL`, ...)
//! ```
//!
//! Group `INFO` (0x3C bytes on MESH and TINY, 0x38 on SKIN):
//!
//! ```text
//! 0x00  u32       material range count
//! 0x04  u32       full range count
//! 0x08  u32       morph target count (SKIN)
//! 0x0C  u32       unknown hash, probably a shader id
//! 0x10  u32       unknown hash, follows the vertex format
//! MESH/TINY:
//! 0x14  f32 x 4   bounding sphere centre and radius
//! 0x24  f32 x 6   bounding box minimum and maximum
//! SKIN:
//! 0x14  u32       bone palette range count (up to 8)
//! 0x18  {u16 first node, u16 count} x 8   bone palette as node ranges
//! ```
//!
//! `PRMT` range, one `DrawIndexedPrimitive(TRIANGLESTRIP, 0, min, vertices,
//! start, primitives)` each:
//!
//! ```text
//! 0x00  u32  material index
//! 0x04  u32  first index
//! 0x08  u16  primitive count (strip triangles, degenerates included)
//! 0x0A  u16  minimum vertex index
//! 0x0C  u16  maximum vertex index
//! 0x0E  u16  vertex count
//! ```
//!
//! The material ranges come first and draw the group's index runs back to
//! back with their materials; the full ranges then draw the whole group with
//! no particular material, probably for depth or shadow passes.
//!
//! # Geometry slots and streaming
//!
//! Each segment places one geometry slot at one node for the levels of
//! detail in its mask (bit 0 is the finest); slots can be placed at several
//! nodes. `GEOM/INDX` says which slot each geometry fills. The resident asset
//! (in a block whose path ends in `_P000_Q3`) holds the coarse slots; the
//! finer slots are separate assets with the same name and type hash holding
//! only a `GEOM` container, in the asset's alternative blocks (paths ending
//! `_P001_Q2` and `_P002_Q1`). Add them with [`Model::add_streamed`]. Across
//! all chunks every slot appears exactly once.
//!
//! # Provenance
//!
//! Format-from-samples: inferred from all 3,007 models and 1,400 streamed
//! chunks in the archives of a legally installed copy (57,083 primitive
//! groups), with the counts, lengths, index ranges, bounds and links checked
//! on every one. The vertex declarations are public Direct3D 9 structures.
//! No bytes from the archives are committed.

use m2_math::RawMatrix44;
use m2_math::glam::Mat4;
use m2_render::{BufferUsage, VertexBufferDesc, VertexLayout};
use m2_render::{Geometry as Draw, IndexBufferDesc, IndexBufferHandle, IndexFormat, Topology};

use crate::bytes::{OutOfBounds, Reader};
use crate::mixer::Mixer;
use crate::ucfx::{Ucfx, UcfxError};
use crate::vertex::{VertexDecl, VertexError, VertexStream};

/// Asset type hash of models.
pub const MODEL_TYPE: u32 = 0x5b72_4250;
/// The only header version seen.
pub const VERSION: u32 = 0x39;
/// Length of the top-level `INFO` section.
pub const INFO_LEN: usize = 0x48;
/// Length of one `HIER` node.
pub const NODE_LEN: usize = 0xB0;
/// Length of one `SEGM` entry.
pub const SEGMENT_LEN: usize = 4;
/// Length of one `PRMT` range.
pub const RANGE_LEN: usize = 16;
/// Length of a MESH or TINY group's `INFO`.
pub const GROUP_INFO_LEN: usize = 0x3C;
/// Length of a SKIN group's `INFO`.
pub const SKIN_GROUP_INFO_LEN: usize = 0x38;
/// Bone palette ranges a SKIN group's `INFO` has room for.
pub const PALETTE_SLOTS: usize = 8;
/// Most geometry slots a model can use; segments name slots with a byte.
pub const MAX_SLOTS: u32 = 256;
/// Floats in a material's constant block.
pub const MATERIAL_CONSTANTS: usize = 25;
/// Bytes per morph target vertex (an f16x4 position delta).
pub const MORPH_STRIDE: u32 = 8;

const MATERIAL_FIXED_LEN: usize = 0x74;
const BLEND_SHAPE_LEN: usize = 8;

/// A section path, for errors.
pub type SectionName = [u8; 4];

/// Errors from parsing a model.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum ModelError {
    #[error("container: {0}")]
    Ucfx(#[from] UcfxError),
    #[error("model has no {} section", fourcc(.0))]
    MissingSection(SectionName),
    #[error("unexpected {} section in {}", fourcc(.found), fourcc(.parent))]
    UnexpectedSection {
        parent: SectionName,
        found: SectionName,
    },
    #[error("{} section is {len:#x} bytes, expected {expected:#x}", fourcc(.section))]
    SectionLength {
        section: SectionName,
        len: usize,
        expected: u64,
    },
    #[error("unsupported model version {0:#x}")]
    Version(u32),
    #[error("node {node} links to node {link}, outside the {count} nodes")]
    NodeLink {
        node: usize,
        link: i16,
        count: usize,
    },
    #[error("node {0} is its own ancestor")]
    NodeCycle(usize),
    #[error("MTRL holds {found} records, header says {expected}")]
    MaterialCount { found: usize, expected: u32 },
    #[error("segment {segment} uses node {node} of {count}")]
    SegmentNode {
        segment: usize,
        node: u16,
        count: u32,
    },
    #[error("segment {segment} uses geometry slot {slot} of {count}")]
    SegmentSlot {
        segment: usize,
        slot: u8,
        count: u32,
    },
    #[error("{0} geometry slots, but segments can only name {MAX_SLOTS}")]
    SlotCount(u32),
    #[error("GEOM says {expected} geometries, found {found}")]
    GeometryCount { expected: u32, found: usize },
    #[error("geometry slot {slot} is outside the model's {count} slots")]
    SlotOutOfRange { slot: u16, count: u32 },
    #[error("geometry slot {0} appears more than once")]
    DuplicateSlot(u16),
    #[error("geometry {geometry} says {expected} primitive groups, found {found}")]
    GroupCount {
        geometry: usize,
        expected: u32,
        found: usize,
    },
    #[error("group {group}: {source}")]
    Vertex { group: usize, source: VertexError },
    #[error("group {group}: STRM says {expected} declaration records, decl holds {found:#x} bytes")]
    DeclCount {
        group: usize,
        expected: u32,
        found: usize,
    },
    #[error("group {group}: index {value} at {at} is past the {vertices} vertices")]
    IndexOutOfRange {
        group: usize,
        at: usize,
        value: u16,
        vertices: u32,
    },
    #[error("group {group}: PRMT holds {found} ranges, INFO says {expected}")]
    RangeCount {
        group: usize,
        expected: u64,
        found: usize,
    },
    #[error("group {group}: range {range} uses material {material} of {count}")]
    RangeMaterial {
        group: usize,
        range: usize,
        material: u32,
        count: u32,
    },
    #[error("group {group}: range {range} reads past the {indices} indices")]
    RangeIndices {
        group: usize,
        range: usize,
        indices: usize,
    },
    #[error("group {group}: range {range} has vertices {min}..={max} of {vertices}")]
    RangeVertices {
        group: usize,
        range: usize,
        min: u16,
        max: u16,
        vertices: u32,
    },
    #[error("group {group}: {found} morph targets, INFO says {expected}")]
    MorphCount {
        group: usize,
        expected: u32,
        found: usize,
    },
    #[error("group {group}: morph target {morph} is malformed")]
    BadMorph { group: usize, morph: usize },
    #[error("group {group}: {count} bone palette ranges, at most {PALETTE_SLOTS}")]
    PaletteCount { group: usize, count: u32 },
}

impl From<OutOfBounds> for ModelError {
    fn from(e: OutOfBounds) -> Self {
        Self::Ucfx(UcfxError::Truncated {
            offset: e.offset,
            len: e.len,
        })
    }
}

fn fourcc(cc: &[u8; 4]) -> String {
    String::from_utf8_lossy(cc).into_owned()
}

/// An axis-aligned box.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Aabb {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl Aabb {
    pub fn contains(&self, p: [f32; 3]) -> bool {
        (0..3).all(|i| self.min[i] <= p[i] && p[i] <= self.max[i])
    }
}

/// A bounding sphere.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Sphere {
    pub center: [f32; 3],
    pub radius: f32,
}

/// The top-level `INFO` section.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelInfo {
    pub version: u32,
    pub bounds: Aabb,
    pub flags: u32,
    pub node_count: u32,
    pub material_count: u32,
    pub segment_count: u32,
    pub slot_count: u32,
    pub blend_shape_count: u32,
    pub lod_count: u32,
    /// Field at 0x38; probably a draw or LOD distance.
    pub lod_distance: f32,
    /// Field at 0x3C; always 5.0 so far.
    pub unk_0x3c: f32,
    pub unk_0x40: u16,
    pub unk_0x42: u16,
    /// Field at 0x44: LOD bits that need streamed chunks. Matches the
    /// segments in most but not all models; [`Model::missing_slots`] is
    /// authoritative.
    pub streamed_lods: u16,
    /// Field at 0x46: LOD bits drawable from the resident asset (likewise
    /// approximate).
    pub resident_lods: u16,
}

impl ModelInfo {
    /// Set on skinned (character) models.
    pub const FLAG_SKINNED: u32 = 0x800;
    /// Set on models made of TINY geometry.
    pub const FLAG_TINY: u32 = 0x400;

    pub fn parse(info: &[u8]) -> Result<Self, ModelError> {
        check_len(*b"INFO", info, INFO_LEN as u64)?;
        let mut r = Reader::at(info, 0);
        let version = r.u32()?;
        if version != VERSION {
            return Err(ModelError::Version(version));
        }
        Ok(Self {
            version,
            bounds: Aabb {
                min: f32x3(&mut r)?,
                max: f32x3(&mut r)?,
            },
            flags: r.u32()?,
            node_count: r.u32()?,
            material_count: r.u32()?,
            segment_count: r.u32()?,
            slot_count: r.u32()?,
            blend_shape_count: r.u32()?,
            lod_count: r.u32()?,
            lod_distance: f32(&mut r)?,
            unk_0x3c: f32(&mut r)?,
            unk_0x40: r.u16()?,
            unk_0x42: r.u16()?,
            streamed_lods: r.u16()?,
            resident_lods: r.u16()?,
        })
    }
}

/// One `HIER` node.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Node {
    pub name_hash: u32,
    pub flags: u16,
    pub first_child: Option<u16>,
    pub parent: Option<u16>,
    pub next_sibling: Option<u16>,
    pub unk_0x0c: u32,
    /// Transform from this node to its parent, D3DX layout.
    pub local: RawMatrix44,
    /// Inverse bind transform, D3DX layout. Identity on most rigid nodes.
    pub inverse_bind: RawMatrix44,
    /// Field at 0x90; `w` is 1.
    pub bounds_min: [f32; 4],
    /// Field at 0xA0; `w` is 1.
    pub bounds_max: [f32; 4],
}

/// One `MTRL` record.
#[derive(Debug, Clone, PartialEq)]
pub struct Material {
    pub name_hash: u32,
    pub constants: [f32; MATERIAL_CONSTANTS],
    pub flags: u16,
    /// Name hashes of texture assets; 0 for an empty slot.
    pub textures: Vec<u32>,
    /// Probably a shader or technique id.
    pub technique: u32,
    /// What the surface is made of, as the name hash of an upper-case word
    /// (`GENERIC` 0x959d8470, `METAL`, `CONCRETE`, `WOOD`, `TERRAIN_DIRT`,
    /// ...): what a round striking it throws up
    /// (`m2_engine::surface`).
    ///
    /// From samples: over the 16,161 materials of `vz.wad`'s 3,007 models
    /// the word takes 31 values; 18 hash to such words (13 unnamed); the
    /// template database's `DamageChunks` records key
    /// their decals by the same hashes (`3ddecal_dirt` for `DIRT`,
    /// `SAND`, `GRASS` and the three `TERRAIN_` grounds). Terrain cells'
    /// materials carry it too.
    pub surface: u32,
}

/// One `SEGM` entry: a geometry slot placed at a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Segment {
    pub node: u16,
    pub slot: u8,
    /// Bit `k` set = drawn at LOD `k`; bit 0 is the finest.
    pub lod_mask: u8,
}

impl Segment {
    pub fn in_lod(&self, lod: u32) -> bool {
        lod < 8 && self.lod_mask & (1 << lod) != 0
    }
}

/// The kind of a geometry, from its container's fourcc.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GeometryKind {
    /// Rigid mesh.
    Mesh,
    /// Skinned mesh with a bone palette.
    Skin,
    /// Small pieces drawn together; position `w` holds a sub-object index.
    Tiny,
}

impl GeometryKind {
    fn from_fourcc(cc: [u8; 4]) -> Option<Self> {
        match &cc {
            b"MESH" => Some(Self::Mesh),
            b"SKIN" => Some(Self::Skin),
            b"TINY" => Some(Self::Tiny),
            _ => None,
        }
    }
}

/// A run of nodes in a SKIN group's bone palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PaletteRange {
    pub first_node: u16,
    pub count: u16,
}

/// Bounds or bones, depending on the geometry kind.
#[derive(Debug, Clone, PartialEq)]
pub enum GroupExtra {
    Bounds { sphere: Sphere, aabb: Aabb },
    Palette(Vec<PaletteRange>),
}

/// A primitive group's `INFO`.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupInfo {
    pub material_ranges: u32,
    pub full_ranges: u32,
    pub morph_count: u32,
    /// Field at 0x0C; probably a shader id.
    pub effect_hash: u32,
    /// Field at 0x10; follows the vertex format.
    pub format_hash: u32,
    pub extra: GroupExtra,
}

impl GroupInfo {
    fn parse(kind: GeometryKind, info: &[u8], group: usize) -> Result<Self, ModelError> {
        let expected = match kind {
            GeometryKind::Skin => SKIN_GROUP_INFO_LEN,
            _ => GROUP_INFO_LEN,
        };
        check_len(*b"INFO", info, expected as u64)?;
        let mut r = Reader::at(info, 0);
        let material_ranges = r.u32()?;
        let full_ranges = r.u32()?;
        let morph_count = r.u32()?;
        let effect_hash = r.u32()?;
        let format_hash = r.u32()?;
        let extra = if kind == GeometryKind::Skin {
            let count = r.u32()?;
            if count as usize > PALETTE_SLOTS {
                return Err(ModelError::PaletteCount { group, count });
            }
            // Unused slots hold stale bytes; read only the live ones.
            let ranges = (0..count)
                .map(|_| {
                    Ok(PaletteRange {
                        first_node: r.u16()?,
                        count: r.u16()?,
                    })
                })
                .collect::<Result<_, OutOfBounds>>()?;
            GroupExtra::Palette(ranges)
        } else {
            let center = f32x3(&mut r)?;
            let radius = f32(&mut r)?;
            GroupExtra::Bounds {
                sphere: Sphere { center, radius },
                aabb: Aabb {
                    min: f32x3(&mut r)?,
                    max: f32x3(&mut r)?,
                },
            }
        };
        Ok(Self {
            material_ranges,
            full_ranges,
            morph_count,
            effect_hash,
            format_hash,
            extra,
        })
    }

    /// The nodes blend index `b` refers to, in order (SKIN only).
    pub fn bone_nodes(&self) -> Vec<u16> {
        match &self.extra {
            GroupExtra::Palette(p) => p
                .iter()
                .flat_map(|r| (0..r.count).map(move |i| r.first_node.wrapping_add(i)))
                .collect(),
            GroupExtra::Bounds { .. } => Vec::new(),
        }
    }
}

/// One `PRMT` record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Range {
    pub material: u32,
    pub start_index: u32,
    pub primitive_count: u16,
    pub min_vertex: u16,
    pub max_vertex: u16,
    pub vertex_count: u16,
}

impl Range {
    /// Indices the strip reads: two more than its triangles.
    pub fn index_count(&self) -> u32 {
        u32::from(self.primitive_count) + 2
    }

    /// The renderer draw for this range from `buffer`, which holds the
    /// group's indices.
    pub fn draw(&self, buffer: IndexBufferHandle) -> Draw {
        Draw::Indexed {
            buffer,
            first: self.start_index,
            count: self.index_count(),
            base_vertex: 0,
        }
    }
}

/// Topology of every model draw.
pub const TOPOLOGY: Topology = Topology::TriangleStrip;

/// A primitive group: one vertex buffer, one index buffer and its draws.
#[derive(Debug, Clone, PartialEq)]
pub struct PrimitiveGroup<'a> {
    pub info: GroupInfo,
    pub decl: VertexDecl,
    /// Stream 0.
    pub vertices: VertexStream<'a>,
    /// Triangle strip indices.
    pub indices: Vec<u16>,
    /// Draws with materials, back to back over the index buffer.
    pub material_ranges: Vec<Range>,
    /// Draws of the whole group without a particular material.
    pub full_ranges: Vec<Range>,
    /// `AREA` data: one f16 per strip triangle (0 on degenerates). Its
    /// meaning is not known; it matches triangle areas only sometimes.
    pub area: Option<&'a [u8]>,
    /// Morph targets: f16x4 position deltas, one per vertex.
    pub morphs: Vec<VertexStream<'a>>,
    /// `BSHI` data, opaque.
    pub morph_index: Option<&'a [u8]>,
}

impl<'a> PrimitiveGroup<'a> {
    /// The renderer layout of the vertex data.
    pub fn layout(&self) -> Result<VertexLayout, VertexError> {
        self.decl.layout(0, self.vertices.stride)
    }

    pub fn vertex_buffer_desc(&self) -> Result<VertexBufferDesc, VertexError> {
        Ok(VertexBufferDesc {
            layout: self.layout()?,
            vertex_count: self.vertices.count,
            usage: BufferUsage::Static,
        })
    }

    pub fn index_buffer_desc(&self) -> IndexBufferDesc {
        IndexBufferDesc {
            format: IndexFormat::U16,
            index_count: self.indices.len() as u32,
            usage: BufferUsage::Static,
        }
    }

    /// The indices as bytes, ready for upload.
    pub fn index_bytes(&self) -> Vec<u8> {
        self.indices.iter().flat_map(|i| i.to_le_bytes()).collect()
    }

    /// Converts `range`'s strip to a triangle list, dropping degenerate
    /// triangles and flipping every other one so all keep the strip's
    /// winding. Returns nothing for a range outside the index buffer.
    pub fn triangles(&self, range: &Range) -> Vec<[u16; 3]> {
        strip_triangles(&self.indices, range.start_index, range.index_count())
    }

    fn parse(
        u: &Ucfx<'a>,
        kind: GeometryKind,
        prmg: usize,
        group: usize,
        material_count: u32,
    ) -> Result<Self, ModelError> {
        let s = u.sections();
        let mut info = None;
        let mut strm = None;
        let mut area = None;
        let mut ibuf = None;
        let mut prmt = None;
        let mut morphs = Vec::new();
        let mut morph_index = None;
        for c in u.children(Some(prmg)) {
            match (&s[c].fourcc, s[c].data) {
                (b"INFO", Some(d)) => info = Some(d),
                (b"STRM", None) => strm = Some(c),
                (b"AREA", None) => area = Some(c),
                (b"IBUF", None) => ibuf = Some(c),
                (b"PRMT", Some(d)) => prmt = Some(d),
                (b"BSHP", None) => morphs.push(c),
                (b"BSHI", Some(d)) => morph_index = Some(d),
                (found, _) => {
                    return Err(ModelError::UnexpectedSection {
                        parent: *b"PRMG",
                        found: *found,
                    });
                }
            }
        }
        let missing = ModelError::MissingSection;
        let info = GroupInfo::parse(kind, info.ok_or(missing(*b"INFO"))?, group)?;

        let vtx = |source| ModelError::Vertex { group, source };
        let (decl, vertices) = stream(u, strm.ok_or(missing(*b"STRM"))?, group)?;
        let decl = VertexDecl::parse(decl).map_err(vtx)?;

        let [ibuf_info, ibuf_data] = info_data(u, ibuf.ok_or(missing(*b"IBUF"))?, *b"IBUF")?;
        let count = Reader::at(ibuf_info, 0).u32()?;
        check_len(*b"IBUF", ibuf_info, 4)?;
        check_len(*b"IBUF", ibuf_data, u64::from(count) * 2)?;
        let indices: Vec<u16> = ibuf_data
            .chunks_exact(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect();
        if let Some((at, &value)) = indices
            .iter()
            .enumerate()
            .find(|&(_, &i)| u32::from(i) >= vertices.count)
        {
            return Err(ModelError::IndexOutOfRange {
                group,
                at,
                value,
                vertices: vertices.count,
            });
        }

        let area = match area {
            Some(c) => {
                let [a_info, a_data] = info_data(u, c, *b"AREA")?;
                check_len(*b"AREA", a_info, 4)?;
                let n = Reader::at(a_info, 0).u32()?;
                check_len(*b"AREA", a_data, u64::from(n) * 2)?;
                Some(a_data)
            }
            None => None,
        };

        let prmt = prmt.ok_or(missing(*b"PRMT"))?;
        let expected = u64::from(info.material_ranges) + u64::from(info.full_ranges);
        if prmt.len() as u64 != expected * RANGE_LEN as u64 {
            return Err(ModelError::RangeCount {
                group,
                expected,
                found: prmt.len() / RANGE_LEN,
            });
        }
        let mut r = Reader::at(prmt, 0);
        let mut ranges = Vec::with_capacity(expected as usize);
        for range in 0..expected as usize {
            let rg = Range {
                material: r.u32()?,
                start_index: r.u32()?,
                primitive_count: r.u16()?,
                min_vertex: r.u16()?,
                max_vertex: r.u16()?,
                vertex_count: r.u16()?,
            };
            if rg.material >= material_count {
                return Err(ModelError::RangeMaterial {
                    group,
                    range,
                    material: rg.material,
                    count: material_count,
                });
            }
            let end = u64::from(rg.start_index) + u64::from(rg.index_count());
            if end > indices.len() as u64 {
                return Err(ModelError::RangeIndices {
                    group,
                    range,
                    indices: indices.len(),
                });
            }
            if rg.min_vertex > rg.max_vertex || u32::from(rg.max_vertex) >= vertices.count {
                return Err(ModelError::RangeVertices {
                    group,
                    range,
                    min: rg.min_vertex,
                    max: rg.max_vertex,
                    vertices: vertices.count,
                });
            }
            ranges.push(rg);
        }
        let full_ranges = ranges.split_off(info.material_ranges as usize);

        if morphs.len() != info.morph_count as usize {
            return Err(ModelError::MorphCount {
                group,
                expected: info.morph_count,
                found: morphs.len(),
            });
        }
        let morphs = morphs
            .into_iter()
            .enumerate()
            .map(|(morph, c)| {
                let bad = ModelError::BadMorph { group, morph };
                let [m_info, decl, data] = leaves(u, c, *b"BSHP", [b"info", b"decl", b"data"])?;
                let mut r = Reader::at(m_info, 0);
                let fields = [r.u32()?, r.u32()?, r.u32()?];
                if m_info.len() != 12
                    || fields != [1, MORPH_STRIDE, vertices.count]
                    || VertexDecl::parse(decl).map_or(true, |d| !d.elements().is_empty())
                {
                    return Err(bad);
                }
                VertexStream::new(data, MORPH_STRIDE, vertices.count).map_err(|_| bad)
            })
            .collect::<Result<_, _>>()?;

        Ok(Self {
            info,
            decl,
            vertices,
            indices,
            material_ranges: ranges,
            full_ranges,
            area,
            morphs,
            morph_index,
        })
    }
}

/// One geometry slot's contents.
#[derive(Debug, Clone, PartialEq)]
pub struct Geometry<'a> {
    pub kind: GeometryKind,
    pub groups: Vec<PrimitiveGroup<'a>>,
}

/// The parts of a model its state machine (`STAM`) switches: a vehicle
/// holds its intact and its wrecked parts (body, turret, hatches) side by
/// side, and its states show one or the other.
///
/// `STAM` holds `INFO`, then `SWIT` (the name hash of each switchable
/// node), then per part a `NODE` record (the part's node, its state count)
/// followed by its states: `STAT` (the state's name hash), then `CHDR`
/// (handler kind: on enter or on exit, and length) and `CEXE` (commands)
/// pairs. A `CEXE` is a token stream: 1 then an operand, 2 then a verb
/// applying to the operands before it, 3 to end. Nodes are named by name
/// hash; verbs include `show` and `hide`. Switchable nodes start hidden.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PartStates {
    /// The switchable nodes (`SWIT`).
    pub switchable: Vec<u16>,
    /// Each part's state machine.
    pub machines: Vec<PartMachine>,
    /// Nodes named on entering a state other than by `show` and `hide`
    /// (a `SetState`'s part, the points a gate's break-up does something
    /// at: its fires perhaps): (state name hash, node), each once a state,
    /// in order.
    pub points: Vec<(u32, u16)>,
    /// Nodes a state starts the building collapse animation on
    /// (`StartAnim` naming `CollapseAnim`: the template's
    /// `BuildingCollapseAnim` sinks them, leaning, into the ground while
    /// the wreck shows underneath), each once.
    pub collapsing: Vec<u16>,
}

/// One part's states: what entering each shows and hides.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PartMachine {
    /// The part's node (`NODE`), if named.
    pub node: Option<u16>,
    /// (state name hash, on entering it: (node, shown) in order).
    pub states: Vec<(u32, Vec<(u16, bool)>)>,
    /// The states its `InitState` and `InitDestroyedState` put it in
    /// (their `SetState`), when they do: where it starts intact, and
    /// where it starts when loaded destroyed. A gate's leaf has a
    /// machine of its own whose destroyed start is a state that shows
    /// nothing, not `DestroyedState` (`pmcoutpost_gate`, round 8).
    pub starts: [Option<u32>; 2],
    /// Per state, in the order of [`states`](Self::states): what entering
    /// it does besides showing and hiding.
    pub acts: Vec<StateActs>,
}

/// What entering a state does besides showing and hiding (a vehicle's
/// parts: a door that dents at half its health and comes off at none,
/// the hood that catches fire, the body that smokes as a wreck).
///
/// Read from samples (`global_veh_68valiant`, `civ_veh_car_r90`, round
/// 14): the verbs are named by name hash, and their meaning is read off
/// what they name and where they stand.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StateActs {
    /// Where a message sends the part from this state: (message, state).
    /// A state of 0 drops the message (`DamageMsg` in the dented door's
    /// own state). Verb [`ON_MESSAGE`], whose name is unknown.
    pub on: Vec<(u32, u32)>,
    /// The states it puts other parts in (`SetState` naming another
    /// part's node: a wreck's body sends its glass to the state that
    /// shows nothing), as (state, part node).
    pub sets: Vec<(u32, u16)>,
    /// The effects it starts (`StartEmitter`), as (effect name hash,
    /// where): a node of the model, or a hash naming none (a locator the
    /// model doesn't carry).
    pub emitters: Vec<(u32, Result<u16, u32>)>,
    /// The nodes it throws off as loose objects of their own
    /// (`CreateObject` naming `DetachState`: a door, the hood).
    pub detaches: Vec<u16>,
    /// The damage it passes on to other parts (`SendDamage`), as
    /// (amount, the part's node name hash): a lamp's breaking hurts the
    /// hood.
    pub sends: Vec<(f32, u32)>,
    /// The effects leaving it stops (`StopEmitter` on exit: the hood's
    /// fire as the burning body becomes a wreck), by name hash. Effects a
    /// state starts run on until a state stops them (the wreck's smoke,
    /// started on the way to `DestroyedState`).
    pub stops: Vec<u32>,
    /// The messages it sends (`SendMessage`, verb 0xBA20F82C), as
    /// (message, its second operand): a building's collapse sends
    /// `de60c8e2` (186 commands with `5e3bcf7b`), which the 360's sound
    /// system turns into its sound set's rumble. From the 360 code: the
    /// verb's handler (0x8222F6E0) posts the object event queue
    /// (0x83232DB0), whose sound handler (0x8235FCE8) reads the message
    /// at word 2 and the second operand at word 1.
    pub messages: Vec<(u32, u32)>,
    /// The messages it sends to another part of its own model
    /// (`SendMessage` naming a node: a canopy's trunk tells its crown,
    /// `Slice00`, to come down), as (message, the part's node).
    pub told: Vec<(u32, u16)>,
    /// The parts it sends off as objects of their own (`CreateObject`:
    /// a burning palm's leaves as its [`DEBRIS_TEMPLATE`], a gate's bars as
    /// its `PropTemplate`), each with the state its machine starts in
    /// there (`FireDebrisState`, embers; or `DebrisState`): (state, the
    /// part's node, the template key, the other node it is made at).
    ///
    /// From the 360 code (`StateOp_CreateObject` 0x82230030, the verb
    /// 0xC6E8AFA8 in the state machine's verb map 0x83567F88): the verb's
    /// five operands are a flag, another bone to place it at (0: the
    /// part's), a template key, the state and the part; the key is looked
    /// up in the object's `OSMParameter`s (store 0x83655494) and, if it
    /// has none of that name, taken as a template's name (the template
    /// database has a `DebrisTemplate` and a `PropTemplate`); whatever the
    /// key, the template is made at the bone with that state. From
    /// samples: of the install's 13,829 `CreateObject`s, 12,042 name
    /// `DebrisTemplate`, 1,686 `PropTemplate` (1,266 to `DetachState`),
    /// and 101 three keys only a few objects' `OSMParameter`s name
    /// (`TowerDestructTemplate`'s and the like). The other bone, when one
    /// is given, is where the new object is placed and turned (its
    /// transform; the part's node is still the one sent).
    pub creates: Vec<(u32, u16, u32, Option<u16>)>,
    /// The states it puts parts in later (verb `0xBD3403A0`): (state,
    /// part's node, and the seconds between which the delay falls). From
    /// the 360 code (0x82231C58): the delay is `a + r (b - a)`, `r` a
    /// random fraction, for the two numbers before the state; posted to
    /// the timed queue 0x83568398.
    pub delayed: Vec<(u32, u16, f32, f32)>,
    /// The messages leaving it sends, as [`messages`](Self::messages):
    /// a building's leaving its `CollapseState` sends `73aa04b8`, which
    /// stops the rumble and plays its set's `0519d48b`.
    pub exit_messages: Vec<(u32, u32)>,
}

/// The message a part takes when its health falls to its `NodeHealth`
/// threshold (`DamageMsg`).
pub const DAMAGE_MSG: u32 = 0xc650_7ee1;
/// The message a part takes when its health is gone (`DestroyMsg`).
pub const DESTROY_MSG: u32 = 0x1ed7_ad78;
/// The verb that sends a part to a state on a message: operands (state,
/// message, part node). Its name is not in the dictionary.
pub const ON_MESSAGE: u32 = 0xe114_2510;

/// The state a part is in when intact.
pub const STATE_INTACT: u32 = 0xacb5_1200;
/// And when wrecked.
pub const STATE_WRECKED: u32 = 0x7687_df41;
/// `CHDR` kind of the commands run on entering a state.
const ON_ENTER: u32 = 0x9da9_7065;
/// `InitState` and `InitDestroyedState`: the states a part's machine
/// starts in, intact and loaded destroyed, which put it in another
/// (`PristineState`, `DestroyedState`) with a `SetState`.
const START_STATES: [u32; 2] = [STATE_INIT, 0x5d30_8f4f];
/// `InitState`. A part whose `InitState` sets no other state stays in it
/// (the island fortress's whole, node `cf37044a`, which takes its
/// `DestroyMsg` there; from samples).
pub const STATE_INIT: u32 = 0x0ace_072a;
/// The verb `SetState`.
const SET_STATE: u32 = 0x9b31_491a;
/// The verbs `StartEmitter`, `CreateObject` and `SendDamage`, and the
/// state `DetachState` a `CreateObject` names for a part thrown off.
const START_EMITTER: u32 = 0x3347_914f;
const CREATE_OBJECT: u32 = 0xc6e8_afa8;
const SEND_DAMAGE: u32 = 0x82d1_e93c;
const SEND_MESSAGE: u32 = 0xba20_f82c;
const STOP_EMITTER: u32 = 0x687c_78c5;
const DETACH_STATE: u32 = 0xa530_b827;
/// `DebrisTemplate`: the template field a `CreateObject` names for the
/// object a part goes off as (a palm's leaves).
pub const DEBRIS_TEMPLATE: u32 = 0x31eb_7ea2;
/// The verb that puts a part in a state after a random delay
/// (`StateActs::delayed`); its name is not in the dictionary.
pub const SET_STATE_LATER: u32 = 0xbd34_03a0;

impl PartStates {
    /// About how many bytes of heap it takes, for the memory log.
    pub fn heap_bytes(&self) -> usize {
        fn vec<T>(v: &Vec<T>) -> usize {
            v.capacity() * size_of::<T>()
        }
        let acts = |a: &StateActs| {
            vec(&a.on)
                + vec(&a.sets)
                + vec(&a.emitters)
                + vec(&a.detaches)
                + vec(&a.sends)
                + vec(&a.stops)
                + vec(&a.messages)
                + vec(&a.told)
        };
        let machine = |m: &PartMachine| {
            vec(&m.states)
                + m.states.iter().map(|s| vec(&s.1)).sum::<usize>()
                + vec(&m.acts)
                + m.acts.iter().map(acts).sum::<usize>()
        };
        vec(&self.switchable)
            + vec(&self.machines)
            + vec(&self.points)
            + vec(&self.collapsing)
            + self.machines.iter().map(machine).sum::<usize>()
    }

    fn parse(u: &Ucfx<'_>, stam: usize, nodes: &[Node]) -> Self {
        let (show, hide) = (crate::name_hash("show"), crate::name_hash("hide"));
        let (start_anim, collapse_anim) = (
            crate::name_hash("StartAnim"),
            crate::name_hash("CollapseAnim"),
        );
        let words = |d: &[u8]| -> Vec<u32> {
            d.chunks_exact(4)
                .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect()
        };
        // Nodes are named by their name hashes.
        let named = |h: u32| {
            nodes
                .iter()
                .enumerate()
                .filter(move |(_, n)| n.name_hash == h)
                .map(|(i, _)| i as u16)
        };
        let mut states = Self::default();
        let sections = u.sections();
        let last = (stam + sections[stam].descendants as usize).min(sections.len() - 1);
        let mut entering = false;
        for sec in &sections[stam + 1..=last] {
            let Some(data) = sec.data else { continue };
            let w = words(data);
            match &sec.fourcc {
                b"SWIT" => states.switchable = w.into_iter().flat_map(named).collect(),
                b"NODE" => states.machines.push(PartMachine {
                    node: w.first().and_then(|&h| named(h).next()),
                    ..PartMachine::default()
                }),
                b"STAT" => {
                    if states.machines.is_empty() {
                        states.machines.push(PartMachine::default());
                    }
                    if let (Some(m), Some(&name)) = (states.machines.last_mut(), w.first()) {
                        m.states.push((name, Vec::new()));
                        m.acts.push(StateActs::default());
                    }
                }
                b"CHDR" => entering = w.first() == Some(&ON_ENTER),
                // On leaving a state: the effects it stops.
                b"CEXE" if !entering => {
                    let Some(a) = states.machines.last_mut().and_then(|m| m.acts.last_mut()) else {
                        continue;
                    };
                    let mut operands = Vec::new();
                    for pair in w.chunks_exact(2) {
                        match (pair[0], pair[1]) {
                            (1, x) => operands.push(x),
                            (2, verb) => {
                                if verb == STOP_EMITTER {
                                    a.stops.extend(operands.first());
                                }
                                if verb == SEND_MESSAGE
                                    && let Some(&message) = operands.first()
                                {
                                    a.exit_messages
                                        .push((message, operands.get(1).copied().unwrap_or(0)));
                                }
                                operands.clear();
                            }
                            _ => break,
                        }
                    }
                }
                b"CEXE" if entering => {
                    let Some((state, commands)) =
                        states.machines.last_mut().and_then(|m| m.states.last_mut())
                    else {
                        continue;
                    };
                    let state = *state;
                    let mut acts = StateActs::default();
                    let first = |h: u32| named(h).next();
                    let float = |x: u32| f32::from_bits(x);
                    // The words a show or hide applies to, by position.
                    let mut switched = vec![false; w.len()];
                    let mut operands = Vec::new();
                    // Where an `InitState` or `InitDestroyedState` puts its
                    // part (its `SetState`'s first operand).
                    let mut start = None;
                    for (k, pair) in w.chunks_exact(2).enumerate() {
                        match (pair[0], pair[1]) {
                            (1, _) => operands.push(2 * k + 1),
                            (2, verb) => {
                                if verb == SET_STATE
                                    && START_STATES.contains(&state)
                                    && let Some(&at) = operands.first()
                                {
                                    start = Some(w[at]);
                                }
                                if verb == show || verb == hide {
                                    for &at in &operands {
                                        commands.extend(named(w[at]).map(|n| (n, verb == show)));
                                        switched[at] = true;
                                    }
                                }
                                let op = |i: usize| operands.get(i).map(|&at| w[at]);
                                match verb {
                                    ON_MESSAGE => {
                                        if let (Some(to), Some(msg)) = (op(0), op(1)) {
                                            acts.on.push((msg, to));
                                        }
                                    }
                                    SET_STATE => {
                                        if let (Some(to), Some(n)) = (op(0), op(1).and_then(first))
                                        {
                                            acts.sets.push((to, n));
                                        }
                                    }
                                    START_EMITTER => {
                                        if let (Some(fx), Some(at)) = (op(0), op(1)) {
                                            acts.emitters.push((fx, first(at).ok_or(at)));
                                        }
                                    }
                                    CREATE_OBJECT => {
                                        if operands.iter().any(|&at| w[at] == DETACH_STATE) {
                                            acts.detaches.extend(op(1).and_then(first));
                                        }
                                        // (flag, other bone, template key, state,
                                        // part): the part goes off as an object of
                                        // the template the key names (the
                                        // object's `OSMParameter` of that name,
                                        // else the template so named:
                                        // `DebrisTemplate`, `PropTemplate`, ...),
                                        // its machine starting in that state. One
                                        // going to `DetachState` is a detach
                                        // (above).
                                        if let (Some(key), Some(to), Some(n)) =
                                            (op(2), op(3), op(4).and_then(first))
                                            && to != DETACH_STATE
                                        {
                                            let at = op(1).filter(|&b| b != 0).and_then(first);
                                            acts.creates.push((to, n, key, at));
                                        }
                                    }
                                    SEND_DAMAGE => {
                                        if let (Some(amount), Some(to)) = (op(0), op(1)) {
                                            acts.sends.push((float(amount), to));
                                        }
                                    }
                                    SEND_MESSAGE => {
                                        if let Some(message) = op(0) {
                                            acts.messages.push((message, op(1).unwrap_or(0)));
                                            if let Some(n) = op(1).and_then(first) {
                                                acts.told.push((message, n));
                                            }
                                        }
                                    }
                                    SET_STATE_LATER => {
                                        if let (Some(a), Some(b), Some(to), Some(n)) =
                                            (op(0), op(1), op(2), op(3).and_then(first))
                                        {
                                            acts.delayed.push((to, n, float(b), float(a)));
                                        }
                                    }
                                    _ => {}
                                }
                                if verb == start_anim
                                    && operands.iter().any(|&at| w[at] == collapse_anim)
                                {
                                    for &at in &operands {
                                        for n in named(w[at]) {
                                            if !states.collapsing.contains(&n) {
                                                states.collapsing.push(n);
                                            }
                                        }
                                    }
                                }
                                operands.clear();
                            }
                            _ => break,
                        }
                    }
                    // Every other word naming a node, whatever names it: a
                    // `SetState`, an effect at a locator, or a token this
                    // reader doesn't know (a gate's break-up names its
                    // locators after such, round 97).
                    for (at, &x) in w.iter().enumerate() {
                        for n in named(x) {
                            if !switched[at] && !states.points.contains(&(state, n)) {
                                states.points.push((state, n));
                            }
                        }
                    }
                    if let (Some(to), Some(m)) = (start, states.machines.last_mut()) {
                        let k = usize::from(state == START_STATES[1]);
                        m.starts[k].get_or_insert(to);
                    }
                    if let Some(a) = states.machines.last_mut().and_then(|m| m.acts.last_mut()) {
                        let StateActs {
                            on,
                            sets,
                            emitters,
                            detaches,
                            sends,
                            messages,
                            told,
                            delayed,
                            creates,
                            ..
                        } = acts;
                        a.on.extend(on);
                        a.sets.extend(sets);
                        a.emitters.extend(emitters);
                        a.detaches.extend(detaches);
                        a.sends.extend(sends);
                        a.messages.extend(messages);
                        a.told.extend(told);
                        a.delayed.extend(delayed);
                        a.creates.extend(creates);
                    }
                }
                _ => {}
            }
        }
        states
    }

    /// The pieces the model breaks into as it is destroyed: nodes a state
    /// shows (a gate's as the bomb falls on it) that it hides both intact
    /// and wrecked, each once.
    pub fn chunks(&self, nodes: &[Node]) -> Vec<u16> {
        let (intact, wrecked) = (self.hidden(nodes, false), self.hidden(nodes, true));
        let off = |n: u16| {
            let n = usize::from(n);
            intact.get(n).copied().unwrap_or(false) && wrecked.get(n).copied().unwrap_or(false)
        };
        let mut chunks: Vec<u16> = self
            .machines
            .iter()
            .flat_map(|m| &m.states)
            .flat_map(|(_, commands)| commands)
            .filter(|&&(n, shown)| shown && off(n))
            .map(|&(n, _)| n)
            .collect();
        chunks.sort_unstable();
        chunks.dedup();
        chunks
    }

    /// The [`points`](Self::points) named by the states that show or name
    /// any of `chunks` (as the model breaks up: a gate's destroy state
    /// shows them, or puts each in the state that shows it), but for the
    /// chunks themselves: each once, in order.
    pub fn breaking_points(&self, chunks: &[u16]) -> Vec<u16> {
        let mut breaking: Vec<u32> = self
            .machines
            .iter()
            .flat_map(|m| &m.states)
            .filter(|(_, commands)| {
                commands
                    .iter()
                    .any(|&(n, shown)| shown && chunks.contains(&n))
            })
            .map(|&(name, _)| name)
            .collect();
        breaking.extend(
            self.points
                .iter()
                .filter(|(_, n)| chunks.contains(n))
                .map(|&(state, _)| state),
        );
        let mut points = Vec::new();
        for &(state, n) in &self.points {
            if breaking.contains(&state) && !chunks.contains(&n) && !points.contains(&n) {
                points.push(n);
            }
        }
        points
    }

    /// Which of `nodes` the collapse animation sinks: those
    /// [`collapsing`](Self::collapsing) names and everything under them.
    pub fn sinking(&self, nodes: &[Node]) -> Vec<bool> {
        (0..nodes.len())
            .map(|i| {
                let mut at = Some(i as u16);
                let mut steps = 0;
                while let Some(n) = at {
                    if self.collapsing.contains(&n) {
                        return true;
                    }
                    steps += 1;
                    if steps > nodes.len() {
                        break;
                    }
                    at = nodes.get(usize::from(n)).and_then(|x| x.parent);
                }
                false
            })
            .collect()
    }

    /// Which of `nodes` are hidden (with everything under them) intact,
    /// or `wrecked`: switchable nodes start hidden, then each part enters
    /// its intact or wrecked state (intact if it has no wrecked one).
    ///
    /// A wreck whose states show nothing of their own, where intact ones
    /// do and other states show pieces (nodes neither shows), leaves every
    /// switchable node hidden: it has gone to its pieces, made objects of
    /// their own ([`chunks`](Self::chunks); `pmcoutpost_gate`, Solano's
    /// villa gate: each leaf's destroyed state is empty and its collapse
    /// makes its debris leaf a `CreateObject`). Read as "nothing read", as
    /// a model whose states show nothing either way is, it drew whole:
    /// the closed gate stood after a car had broken both leaves
    /// (playtest 8). 41 of the archive's 1,344 models with part states
    /// read so, each now breaking into pieces. From the model data; that
    /// the game draws nothing of their switchable nodes is inferred.
    pub fn hidden(&self, nodes: &[Node], wrecked: bool) -> Vec<bool> {
        let (mask, any) = self.hidden_raw(nodes, |_, m| Self::entered(m, wrecked));
        if any {
            return mask;
        }
        let (intact, intact_shows) = self.hidden_raw(nodes, |_, m| Self::entered(m, false));
        // Gone to pieces: a node some state shows that neither the intact
        // nor this wreck does (the gate's debris leaves).
        let off = |v: &[bool], n: u16| v.get(usize::from(n)).copied().unwrap_or(false);
        let pieces = self
            .machines
            .iter()
            .flat_map(|m| &m.states)
            .flat_map(|(_, commands)| commands)
            .any(|&(n, shown)| shown && off(&intact, n) && off(&mask, n));
        if wrecked && intact_shows && pieces {
            mask
        } else {
            vec![false; nodes.len()]
        }
    }

    /// The state part `m` enters intact or `wrecked`: where its start
    /// puts it, else the usual states. A part whose destroyed start shows
    /// nothing (a gate's leaf, gone to its pieces) is hidden on the
    /// wreck, not left up intact.
    ///
    /// Intact, a part whose `InitState` puts it in no other state and that
    /// has no `PristineState` shows what `InitState` shows. From the 360
    /// code: an object's machines start in `InitState` (0x8222D850) and run
    /// its commands on entering it, as any state's (0x82231078, 0x82231380).
    /// Of the archive's models only the island fortress has such a part that
    /// shows anything: its core, `cf37044a`, which was never solid, and
    /// not drawn until another part was hit.
    fn entered(m: &PartMachine, wrecked: bool) -> Option<usize> {
        let state = |name: u32| m.states.iter().position(|s| s.0 == name);
        let started = |k: usize| m.starts[k].and_then(state);
        if wrecked {
            started(1)
                .or_else(|| state(STATE_WRECKED))
                .or_else(|| state(STATE_INTACT))
        } else {
            started(0)
                .or_else(|| state(STATE_INTACT))
                .or_else(|| state(STATE_INIT))
        }
    }

    /// The part (index into [`machines`](Self::machines)) a node belongs
    /// to: the part it is the node of, else the one whose intact state
    /// shows it (a hedge section's leaves).
    pub fn part_of(&self, node: u16) -> Option<usize> {
        self.machines
            .iter()
            .position(|m| m.node == Some(node))
            .or_else(|| {
                self.machines.iter().position(|m| {
                    let intact = m.starts[0]
                        .and_then(|s| m.states.iter().find(|x| x.0 == s))
                        .or_else(|| m.states.iter().find(|x| x.0 == STATE_INTACT));
                    intact.is_some_and(|s| s.1.contains(&(node, true)))
                })
            })
    }

    /// As [`hidden`](Self::hidden), each part intact or wrecked as
    /// `wrecked` says of its index: a hedge one of whose sections a
    /// vehicle flattened, the others standing.
    pub fn hidden_parts(&self, nodes: &[Node], wrecked: impl Fn(usize) -> bool) -> Vec<bool> {
        self.hidden_in(nodes, |k, m| Self::entered(m, wrecked(k)))
    }

    /// The state part `m` is in at the start, intact: where its
    /// `InitState` puts it, else `PristineState` (an index into its
    /// [`states`](PartMachine::states)).
    pub fn intact_state(m: &PartMachine) -> Option<usize> {
        let state = |name: u32| m.states.iter().position(|s| s.0 == name);
        m.starts[0].and_then(state).or_else(|| state(STATE_INTACT))
    }

    /// As [`hidden`](Self::hidden), each part in the state `state` picks
    /// for it (an index into its [`states`](PartMachine::states); `None`
    /// leaves it as switchable nodes start, hidden): a car's dented door
    /// shown, the door thrown off hidden, the rest intact.
    pub fn hidden_in(
        &self,
        nodes: &[Node],
        state: impl Fn(usize, &PartMachine) -> Option<usize>,
    ) -> Vec<bool> {
        match self.hidden_raw(nodes, state) {
            (mask, true) => mask,
            // Nothing read as shown: draw everything rather than nothing.
            (_, false) => vec![false; nodes.len()],
        }
    }

    /// As [`hidden_in`](Self::hidden_in), and whether any state entered
    /// shows a node: if none does, the mask leaves every switchable node
    /// hidden.
    fn hidden_raw(
        &self,
        nodes: &[Node],
        state: impl Fn(usize, &PartMachine) -> Option<usize>,
    ) -> (Vec<bool>, bool) {
        let mut off = vec![false; nodes.len()];
        let mut any = false;
        for &n in &self.switchable {
            if let Some(o) = off.get_mut(usize::from(n)) {
                *o = true;
            }
        }
        for (k, m) in self.machines.iter().enumerate() {
            let entered = state(k, m).and_then(|s| m.states.get(s));
            for &(n, shown) in entered.map_or(&[][..], |s| &s.1) {
                if let Some(o) = off.get_mut(usize::from(n)) {
                    *o = !shown;
                    any |= shown;
                }
            }
        }
        let parent = |n: u16| nodes.get(usize::from(n)).and_then(|x| x.parent);
        // A node goes with the nearest switchable node at or above it: a
        // hidden turret takes its barrel, but a wheel shown on a wreck
        // shows though the intact body it hangs from is hidden.
        let mask = (0..nodes.len())
            .map(|i| {
                let mut at = Some(i as u16);
                let mut steps = 0;
                while let Some(n) = at {
                    if self.switchable.contains(&n) {
                        return off.get(usize::from(n)).copied().unwrap_or(false);
                    }
                    at = parent(n);
                    steps += 1;
                    if steps > nodes.len() {
                        break;
                    }
                }
                false
            })
            .collect();
        (mask, any)
    }
}

/// A parsed model, with whichever streamed chunks have been added.
#[derive(Debug, Clone, PartialEq)]
pub struct Model<'a> {
    pub info: ModelInfo,
    pub nodes: Vec<Node>,
    pub materials: Vec<Material>,
    pub segments: Vec<Segment>,
    /// Name hashes of the blend shape channels (top-level `BSHP`).
    pub blend_shapes: Vec<u32>,
    /// Top-level `TINY` data: see [`tiny_members`](Self::tiny_members).
    pub tiny: Option<&'a [u8]>,
    /// The parts the state machine (`STAM`) shows and hides, if any.
    pub states: Option<PartStates>,
    /// The parts it mixes into looks (`MIXR`), if any.
    pub mixer: Option<Mixer>,
    /// Indexed by geometry slot; `None` until its chunk is added.
    slots: Vec<Option<Geometry<'a>>>,
}

impl<'a> Model<'a> {
    /// Parses the resident asset.
    pub fn parse(asset: &'a [u8]) -> Result<Self, ModelError> {
        let u = Ucfx::parse(asset)?;
        let mut sections: [Option<&'a [u8]>; 6] = [None; 6];
        const NAMES: [[u8; 4]; 6] = [*b"INFO", *b"HIER", *b"MTRL", *b"SEGM", *b"BSHP", *b"TINY"];
        let mut geom = None;
        let mut stam = None;
        let mut mixr = None;
        for c in u.children(None) {
            let sec = &u.sections()[c];
            match (sec.fourcc, sec.data) {
                (cc, Some(d)) if NAMES.contains(&cc) => {
                    let i = NAMES.iter().position(|n| *n == cc).unwrap_or_default();
                    sections[i] = Some(d);
                }
                (cc, None) if &cc == b"GEOM" => geom = Some(c),
                (cc, None) if &cc == b"STAM" => stam = Some(c),
                (cc, None) if &cc == b"MIXR" => mixr = Some(c),
                // Collision is decoded on its own ([`physics`](crate::physics)).
                (cc, _) if [*b"PHY2", *b"STAM", *b"MIXR"].contains(&cc) => {}
                (found, _) => {
                    return Err(ModelError::UnexpectedSection {
                        parent: *b"UCFX",
                        found,
                    });
                }
            }
        }
        let need = |i: usize| sections[i].ok_or(ModelError::MissingSection(NAMES[i]));
        let info = ModelInfo::parse(need(0)?)?;
        if info.slot_count > MAX_SLOTS {
            return Err(ModelError::SlotCount(info.slot_count));
        }
        let nodes = parse_nodes(need(1)?, info.node_count)?;
        let materials = parse_materials(need(2)?, info.material_count)?;
        let segments = parse_segments(need(3)?, &info)?;
        let bshp = sections[4].unwrap_or_default();
        check_len(
            *b"BSHP",
            bshp,
            u64::from(info.blend_shape_count) * BLEND_SHAPE_LEN as u64,
        )?;
        let blend_shapes = bshp
            .chunks_exact(BLEND_SHAPE_LEN)
            .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect();

        let states = stam.map(|c| PartStates::parse(&u, c, &nodes));
        let mixer = mixr.and_then(|c| Mixer::parse(&u, c, &nodes));
        let mut model = Self {
            info,
            nodes,
            materials,
            segments,
            blend_shapes,
            tiny: sections[5],
            states,
            mixer,
            slots: vec![None; info.slot_count as usize],
        };
        model.add_geom(&u, geom.ok_or(ModelError::MissingSection(*b"GEOM"))?)?;
        Ok(model)
    }

    /// The sub-objects of a merged batch (a `TINY` model): the id of the
    /// layer entity each one is (its own building, placed in the static
    /// layers), indexed by the `w` of the batch's vertex positions. Empty
    /// on other models.
    pub fn tiny_members(&self) -> Vec<u32> {
        tiny_members(self.tiny.unwrap_or_default())
    }

    /// Adds a streamed chunk: an asset with the same name and type hash
    /// whose container holds only `GEOM`.
    pub fn add_streamed(&mut self, chunk: &'a [u8]) -> Result<(), ModelError> {
        let u = Ucfx::parse(chunk)?;
        let mut geom = None;
        for c in u.children(None) {
            match &u.sections()[c] {
                s if &s.fourcc == b"GEOM" && s.data.is_none() && geom.is_none() => geom = Some(c),
                s => {
                    return Err(ModelError::UnexpectedSection {
                        parent: *b"UCFX",
                        found: s.fourcc,
                    });
                }
            }
        }
        self.add_geom(&u, geom.ok_or(ModelError::MissingSection(*b"GEOM"))?)
    }

    fn add_geom(&mut self, u: &Ucfx<'a>, geom: usize) -> Result<(), ModelError> {
        let s = u.sections();
        let children: Vec<usize> = u.children(Some(geom)).collect();
        let (info, indx, kinds) = match children.as_slice() {
            [i, x, rest @ ..] if &s[*i].fourcc == b"INFO" && &s[*x].fourcc == b"INDX" => {
                let leaf = |c: usize| s[c].data.ok_or(ModelError::MissingSection(s[c].fourcc));
                (leaf(*i)?, leaf(*x)?, rest)
            }
            _ => return Err(ModelError::MissingSection(*b"INDX")),
        };
        check_len(*b"INFO", info, 4)?;
        let expected = Reader::at(info, 0).u32()?;
        if expected as usize != kinds.len() {
            return Err(ModelError::GeometryCount {
                expected,
                found: kinds.len(),
            });
        }
        check_len(*b"INDX", indx, kinds.len() as u64 * 2)?;

        // Parse everything before touching `self`, so a bad chunk adds nothing.
        let mut parsed = Vec::with_capacity(kinds.len());
        let mut group = 0;
        for (geometry, (&c, slot)) in kinds.iter().zip(indx.chunks_exact(2)).enumerate() {
            let slot = u16::from_le_bytes([slot[0], slot[1]]);
            let slot_count = self.info.slot_count;
            if u32::from(slot) >= slot_count {
                return Err(ModelError::SlotOutOfRange {
                    slot,
                    count: slot_count,
                });
            }
            if self.slots[usize::from(slot)].is_some() || parsed.iter().any(|(s, _)| *s == slot) {
                return Err(ModelError::DuplicateSlot(slot));
            }
            let sec = &s[c];
            let kind = GeometryKind::from_fourcc(sec.fourcc).filter(|_| sec.data.is_none());
            let kind = kind.ok_or(ModelError::UnexpectedSection {
                parent: *b"GEOM",
                found: sec.fourcc,
            })?;
            let mut parts = u.children(Some(c));
            let count_info = parts
                .next()
                .filter(|&i| &s[i].fourcc == b"INFO")
                .and_then(|i| s[i].data)
                .ok_or(ModelError::MissingSection(*b"INFO"))?;
            check_len(*b"INFO", count_info, 4)?;
            let expected = Reader::at(count_info, 0).u32()?;
            let prmgs: Vec<usize> = parts.collect();
            if let Some(&bad) = prmgs.iter().find(|&&p| &s[p].fourcc != b"PRMG") {
                return Err(ModelError::UnexpectedSection {
                    parent: sec.fourcc,
                    found: s[bad].fourcc,
                });
            }
            if expected as usize != prmgs.len() {
                return Err(ModelError::GroupCount {
                    geometry,
                    expected,
                    found: prmgs.len(),
                });
            }
            let groups = prmgs
                .into_iter()
                .map(|p| {
                    group += 1;
                    PrimitiveGroup::parse(u, kind, p, group - 1, self.info.material_count)
                })
                .collect::<Result<_, _>>()?;
            parsed.push((slot, Geometry { kind, groups }));
        }
        for (slot, g) in parsed {
            self.slots[usize::from(slot)] = Some(g);
        }
        Ok(())
    }

    /// The geometry in `slot`, if its chunk has been added.
    pub fn geometry(&self, slot: u8) -> Option<&Geometry<'a>> {
        self.slots.get(usize::from(slot))?.as_ref()
    }

    /// Slots whose chunk has not been added yet.
    pub fn missing_slots(&self) -> Vec<u8> {
        (0..self.slots.len())
            .filter(|&i| self.slots[i].is_none())
            .map(|i| i as u8)
            .collect()
    }

    /// Whether every LOD can be drawn.
    pub fn is_complete(&self) -> bool {
        self.slots.iter().all(Option::is_some)
    }

    /// Whether every segment drawn at `lod` has its geometry.
    pub fn has_lod(&self, lod: u32) -> bool {
        self.segments
            .iter()
            .filter(|s| s.in_lod(lod))
            .all(|s| self.geometry(s.slot).is_some())
    }

    /// The segments drawn at `lod` with their geometry; segments whose chunk
    /// is missing are skipped.
    pub fn lod(&self, lod: u32) -> impl Iterator<Item = (&Segment, &Geometry<'a>)> + '_ {
        self.segments
            .iter()
            .filter(move |s| s.in_lod(lod))
            .filter_map(|s| Some((s, self.geometry(s.slot)?)))
    }

    /// Transform from `node` to model space, in glam's column-vector
    /// convention. `None` for an out-of-range node.
    pub fn node_to_model(&self, node: u16) -> Option<Mat4> {
        let mut m = Mat4::IDENTITY;
        let mut at = Some(node);
        // Parsing rejected cycles, so this walk ends within `nodes.len()`.
        while let Some(n) = at {
            let node = self.nodes.get(usize::from(n))?;
            m = Mat4::from(node.local) * m;
            at = node.parent;
        }
        Some(m)
    }
}

fn check_len(section: SectionName, data: &[u8], expected: u64) -> Result<(), ModelError> {
    if data.len() as u64 != expected {
        return Err(ModelError::SectionLength {
            section,
            len: data.len(),
            expected,
        });
    }
    Ok(())
}

fn f32(r: &mut Reader<'_>) -> Result<f32, OutOfBounds> {
    r.u32().map(f32::from_bits)
}

fn f32x3(r: &mut Reader<'_>) -> Result<[f32; 3], OutOfBounds> {
    Ok([f32(r)?, f32(r)?, f32(r)?])
}

fn f32x4(r: &mut Reader<'_>) -> Result<[f32; 4], OutOfBounds> {
    Ok([f32(r)?, f32(r)?, f32(r)?, f32(r)?])
}

fn matrix(r: &mut Reader<'_>) -> Result<RawMatrix44, OutOfBounds> {
    Ok(RawMatrix44 {
        m: [f32x4(r)?, f32x4(r)?, f32x4(r)?, f32x4(r)?],
    })
}

/// The leaf children of container `c`, which must be exactly `N` leaves with
/// the given fourccs.
fn leaves<'a, const N: usize>(
    u: &Ucfx<'a>,
    c: usize,
    parent: SectionName,
    names: [&[u8; 4]; N],
) -> Result<[&'a [u8]; N], ModelError> {
    let s = u.sections();
    let kids: Vec<usize> = u.children(Some(c)).collect();
    let mut out = [&[][..]; N];
    for (i, name) in names.iter().enumerate() {
        let k = *kids.get(i).ok_or(ModelError::MissingSection(**name))?;
        match (&s[k].fourcc, s[k].data) {
            (cc, Some(d)) if cc == *name => out[i] = d,
            (found, _) => {
                return Err(ModelError::UnexpectedSection {
                    parent,
                    found: *found,
                });
            }
        }
    }
    if let Some(&extra) = kids.get(N) {
        return Err(ModelError::UnexpectedSection {
            parent,
            found: s[extra].fourcc,
        });
    }
    Ok(out)
}

fn info_data<'a>(u: &Ucfx<'a>, c: usize, parent: SectionName) -> Result<[&'a [u8]; 2], ModelError> {
    leaves(u, c, parent, [b"info", b"data"])
}

/// Reads a `STRM` container: the declaration bytes and checked stream 0.
fn stream<'a>(
    u: &Ucfx<'a>,
    c: usize,
    group: usize,
) -> Result<(&'a [u8], VertexStream<'a>), ModelError> {
    let [info, decl, data] = leaves(u, c, *b"STRM", [b"info", b"decl", b"data"])?;
    check_len(*b"STRM", info, 12)?;
    let mut r = Reader::at(info, 0);
    let (records, stride, count) = (r.u32()?, r.u32()?, r.u32()?);
    if decl.len() as u64 != u64::from(records) * 8 {
        return Err(ModelError::DeclCount {
            group,
            expected: records,
            found: decl.len(),
        });
    }
    let vertices = VertexStream::new(data, stride, count)
        .map_err(|source| ModelError::Vertex { group, source })?;
    Ok((decl, vertices))
}

fn parse_nodes(hier: &[u8], count: u32) -> Result<Vec<Node>, ModelError> {
    check_len(*b"HIER", hier, u64::from(count) * NODE_LEN as u64)?;
    let n = count as usize;
    let mut r = Reader::at(hier, 0);
    let mut nodes = Vec::with_capacity(n);
    for node in 0..n {
        let name_hash = r.u32()?;
        let flags = r.u16()?;
        let mut link = || -> Result<Option<u16>, ModelError> {
            let v = r.u16()? as i16;
            match v {
                -1 => Ok(None),
                v if v >= 0 && (v as usize) < n => Ok(Some(v as u16)),
                link => Err(ModelError::NodeLink {
                    node,
                    link,
                    count: n,
                }),
            }
        };
        let (first_child, parent, next_sibling) = (link()?, link()?, link()?);
        nodes.push(Node {
            name_hash,
            flags,
            first_child,
            parent,
            next_sibling,
            unk_0x0c: r.u32()?,
            local: matrix(&mut r)?,
            inverse_bind: matrix(&mut r)?,
            bounds_min: f32x4(&mut r)?,
            bounds_max: f32x4(&mut r)?,
        });
    }
    // Every parent chain must reach a root within `n` steps.
    for start in 0..n {
        let mut at = nodes[start].parent;
        for _ in 0..=n {
            match at {
                Some(p) => at = nodes[usize::from(p)].parent,
                None => break,
            }
        }
        if at.is_some() {
            return Err(ModelError::NodeCycle(start));
        }
    }
    Ok(nodes)
}

/// The triangles of the strip `indices[start..start + count]`, skipping
/// degenerates and alternating winding as strips do. Empty if the range is
/// outside `indices`.
pub fn strip_triangles(indices: &[u16], start: u32, count: u32) -> Vec<[u16; 3]> {
    let start = start as usize;
    let Some(strip) = indices.get(start..start + count as usize) else {
        return Vec::new();
    };
    strip
        .windows(3)
        .enumerate()
        .filter(|(_, t)| t[0] != t[1] && t[1] != t[2] && t[0] != t[2])
        .map(|(i, t)| {
            if i % 2 == 0 {
                [t[0], t[1], t[2]]
            } else {
                [t[1], t[0], t[2]]
            }
        })
        .collect()
}

/// Reads one `MTRL` record.
pub(crate) fn read_material(r: &mut Reader<'_>) -> Result<Material, OutOfBounds> {
    let name_hash = r.u32()?;
    let mut constants = [0.0; MATERIAL_CONSTANTS];
    for c in &mut constants {
        *c = f32(r)?;
    }
    let flags = r.u16()?;
    let ntex = r.u16()?;
    let textures = (0..ntex).map(|_| r.u32()).collect::<Result<_, _>>()?;
    Ok(Material {
        name_hash,
        constants,
        flags,
        textures,
        technique: r.u32()?,
        surface: r.u32()?,
    })
}

fn parse_materials(mtrl: &[u8], count: u32) -> Result<Vec<Material>, ModelError> {
    let mut r = Reader::at(mtrl, 0);
    // Each record is at least MATERIAL_FIXED_LEN bytes, which bounds the
    // allocation by the section's size.
    let mut out = Vec::with_capacity((count as usize).min(mtrl.len() / MATERIAL_FIXED_LEN));
    let short = |found| ModelError::MaterialCount {
        found,
        expected: count,
    };
    for i in 0..count as usize {
        out.push(read_material(&mut r).map_err(|_| short(i))?);
    }
    if r.pos() != mtrl.len() {
        return Err(short(count as usize + 1));
    }
    Ok(out)
}

fn parse_segments(segm: &[u8], info: &ModelInfo) -> Result<Vec<Segment>, ModelError> {
    check_len(
        *b"SEGM",
        segm,
        u64::from(info.segment_count) * SEGMENT_LEN as u64,
    )?;
    segm.chunks_exact(SEGMENT_LEN)
        .enumerate()
        .map(|(segment, c)| {
            let s = Segment {
                node: u16::from_le_bytes([c[0], c[1]]),
                slot: c[2],
                lod_mask: c[3],
            };
            if u32::from(s.node) >= info.node_count {
                return Err(ModelError::SegmentNode {
                    segment,
                    node: s.node,
                    count: info.node_count,
                });
            }
            if u32::from(s.slot) >= info.slot_count {
                return Err(ModelError::SegmentSlot {
                    segment,
                    slot: s.slot,
                    count: info.slot_count,
                });
            }
            Ok(s)
        })
        .collect()
}

/// The records of a `TINY` section: a count, then that many entity ids.
fn tiny_members(tiny: &[u8]) -> Vec<u32> {
    let Some(count) = tiny.get(..4) else {
        return Vec::new();
    };
    let count = u32::from_le_bytes([count[0], count[1], count[2], count[3]]) as usize;
    tiny[4..]
        .chunks_exact(4)
        .take(count)
        .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiny_records_are_entity_ids() {
        let mut tiny = 2u32.to_le_bytes().to_vec();
        tiny.extend(0x0001_0419u32.to_le_bytes());
        tiny.extend(0x0013_84ebu32.to_le_bytes());
        tiny.extend([7, 7]);
        assert_eq!(tiny_members(&tiny), [0x0001_0419, 0x0013_84eb]);
        assert_eq!(tiny_members(&[]), []);
        assert_eq!(tiny_members(&9u32.to_le_bytes()), []);
    }
    use crate::testutil::{UcfxNode, ucfx};
    use crate::vertex::tests::{decl, f32_to_half};
    use crate::vertex::{DeclType::*, DeclUsage::*};
    use m2_render::{VertexFormat, VertexSemantic};

    fn leaf(cc: &[u8; 4], data: Vec<u8>) -> UcfxNode {
        UcfxNode::Leaf(*cc, data)
    }

    fn node(cc: &[u8; 4], children: Vec<UcfxNode>) -> UcfxNode {
        UcfxNode::Container(*cc, children)
    }

    fn le(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    fn floats(v: &[f32]) -> Vec<u8> {
        v.iter().flat_map(|f| f.to_le_bytes()).collect()
    }

    fn halves(v: &[f32]) -> Vec<u8> {
        v.iter()
            .flat_map(|&f| f32_to_half(f).to_le_bytes())
            .collect()
    }

    fn range(material: u32, start: u32, prims: u16, min: u16, max: u16) -> Vec<u8> {
        let mut out = le(&[material, start]);
        for v in [prims, min, max, max - min + 1] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }

    /// A quad as a 4-vertex strip with a MESH vertex format.
    fn mesh_group() -> UcfxNode {
        let mut verts = Vec::new();
        for (x, z) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
            verts.extend(halves(&[x, 0.0, z, 1.0, x, z, 0.0, 1.0, 0.0, 0.0]));
        }
        let declaration = decl(&[
            (0, 0, Float16x4, Position, 0),
            (0, 8, Float16x2, TexCoord, 0),
            (0, 12, Float16x4, Normal, 0),
        ]);
        let mut info = le(&[1, 1, 0, 0x79f4_ccb3, 0xa9ea_4cf7]);
        info.extend(floats(&[0.5, 0.0, 0.5, 0.75, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0]));
        let indices: Vec<u8> = [0u16, 1, 2, 3]
            .iter()
            .flat_map(|i| i.to_le_bytes())
            .collect();
        let mut prmt = range(1, 0, 2, 0, 3);
        prmt.extend(range(0, 0, 2, 0, 3));
        node(
            b"PRMG",
            vec![
                leaf(b"INFO", info),
                node(
                    b"STRM",
                    vec![
                        leaf(b"info", le(&[4, 0x14, 4])),
                        leaf(b"decl", declaration),
                        leaf(b"data", verts),
                    ],
                ),
                node(
                    b"AREA",
                    vec![leaf(b"info", le(&[2])), leaf(b"data", halves(&[0.5, 0.5]))],
                ),
                node(
                    b"IBUF",
                    vec![leaf(b"info", le(&[4])), leaf(b"data", indices)],
                ),
                leaf(b"PRMT", prmt),
            ],
        )
    }

    /// A skinned triangle with one morph target.
    fn skin_group() -> UcfxNode {
        let mut verts = Vec::new();
        for (x, bone) in [(0.0, 0u8), (1.0, 1), (2.0, 0)] {
            verts.extend(halves(&[x, 1.0, 0.0, 1.0]));
            verts.extend([bone, 0, 0, 0, 255, 0, 0, 0]);
        }
        let declaration = decl(&[
            (0, 0, Float16x4, Position, 0),
            (0, 8, UByte4, BlendIndices, 0),
            (0, 12, UByte4N, BlendWeight, 0),
            (1, 0, Float16x4, TexCoord, 1),
        ]);
        let mut info = le(&[1, 0, 1, 1, 2, 2]);
        for v in [1u16, 1, 0, 1, 0xAAAA, 0xAAAA] {
            info.extend(v.to_le_bytes());
        }
        info.resize(SKIN_GROUP_INFO_LEN, 0xCD);
        node(
            b"PRMG",
            vec![
                leaf(b"INFO", info),
                node(
                    b"STRM",
                    vec![
                        leaf(b"info", le(&[5, 16, 3])),
                        leaf(b"decl", declaration),
                        leaf(b"data", verts),
                    ],
                ),
                node(
                    b"IBUF",
                    vec![
                        leaf(b"info", le(&[3])),
                        leaf(
                            b"data",
                            [0u16, 1, 2].iter().flat_map(|i| i.to_le_bytes()).collect(),
                        ),
                    ],
                ),
                leaf(b"PRMT", range(0, 0, 1, 0, 2)),
                node(
                    b"BSHP",
                    vec![
                        leaf(b"info", le(&[1, 8, 3])),
                        leaf(b"decl", decl(&[])),
                        leaf(b"data", halves(&[0.0, 0.5, 0.0, 0.0].repeat(3))),
                    ],
                ),
                leaf(b"BSHI", vec![0; 8]),
            ],
        )
    }

    fn geom(slots: &[u16], kinds: Vec<UcfxNode>) -> UcfxNode {
        let mut children = vec![
            leaf(b"INFO", le(&[kinds.len() as u32])),
            leaf(
                b"INDX",
                slots.iter().flat_map(|s| s.to_le_bytes()).collect(),
            ),
        ];
        children.extend(kinds);
        node(b"GEOM", children)
    }

    fn kind(cc: &[u8; 4], groups: Vec<UcfxNode>) -> UcfxNode {
        let mut children = vec![leaf(b"INFO", le(&[groups.len() as u32]))];
        children.extend(groups);
        node(cc, children)
    }

    fn matrix(translate: [f32; 3]) -> Vec<f32> {
        let [x, y, z] = translate;
        vec![
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, x, y, z, 1.0,
        ]
    }

    fn hier() -> Vec<u8> {
        let mut out = Vec::new();
        // Root 0 with child 1.
        for (hash, child, parent, t) in [
            (0x1111_1111u32, 1i16, -1i16, [0.0, 0.0, 10.0]),
            (0x2222_2222, -1, 0, [5.0, 0.0, 0.0]),
        ] {
            out.extend(hash.to_le_bytes());
            out.extend(0u16.to_le_bytes());
            for l in [child, parent, -1] {
                out.extend(l.to_le_bytes());
            }
            out.extend(0u32.to_le_bytes());
            out.extend(floats(&matrix(t)));
            out.extend(floats(&matrix([0.0; 3])));
            out.extend(floats(&[-1.0, -1.0, -1.0, 1.0, 1.0, 1.0, 1.0, 1.0]));
        }
        out
    }

    fn material(hash: u32, textures: &[u32]) -> Vec<u8> {
        let mut out = le(&[hash]);
        out.extend(floats(&[1.0; MATERIAL_CONSTANTS]));
        out.extend(0x80u16.to_le_bytes());
        out.extend((textures.len() as u16).to_le_bytes());
        out.extend(le(textures));
        out.extend(le(&[0x3e9a_1b40, 0x959d_8470]));
        out
    }

    fn info(slots: u32) -> Vec<u8> {
        let mut out = le(&[VERSION]);
        out.extend(floats(&[-1.0, -1.0, -1.0, 10.0, 10.0, 20.0]));
        out.extend(le(&[0x890, 2, 2, 2, slots, 1, 2]));
        out.extend(floats(&[30.0, 5.0]));
        out.extend(le(&[0, 0x0001_0002]));
        out
    }

    /// Slot 0 (LOD 1, node 0) is resident; slot 1 (LOD 0, node 1) streams.
    fn model_parts() -> (Vec<u8>, Vec<u8>) {
        let mut mtrl = material(0xAAAA_0001, &[0xf00d_0001]);
        mtrl.extend(material(0xAAAA_0002, &[0xf00d_0002, 0, 0xf00d_0003]));
        let base = ucfx(&[
            leaf(b"INFO", info(2)),
            leaf(b"HIER", hier()),
            leaf(b"MTRL", mtrl),
            leaf(b"BSHP", le(&[0x5151_5151, 0])),
            leaf(b"SEGM", vec![0, 0, 0, 2, 1, 0, 1, 1]),
            leaf(b"PHY2", vec![1, 2, 3]),
            geom(&[0], vec![kind(b"MESH", vec![mesh_group()])]),
        ]);
        let chunk = ucfx(&[geom(&[1], vec![kind(b"SKIN", vec![skin_group()])])]);
        (base, chunk)
    }

    #[test]
    fn wrecks_swap_switchable_parts() {
        let (show, hide) = (crate::name_hash("show"), crate::name_hash("hide"));
        // Root 0 holds the intact body 1 and the wrecked body 2; the intact
        // body holds a glow 3 (never shown) and a turret 4.
        let enter = || leaf(b"CHDR", le(&[ON_ENTER, 0]));
        let exit = || leaf(b"CHDR", le(&[0xdb41_017d, 0]));
        let data = ucfx(&[node(
            b"STAM",
            vec![
                leaf(b"INFO", le(&[5, 15, 7])),
                leaf(b"SWIT", le(&[101, 102, 103, 105])),
                leaf(b"NODE", le(&[100, 3])),
                leaf(b"STAT", le(&[0x0ace_072a])),
                enter(),
                leaf(b"CEXE", le(&[1, STATE_INTACT, 1, 100, 2, 0x9b31_491a, 3])),
                leaf(b"STAT", le(&[STATE_INTACT])),
                enter(),
                leaf(b"CEXE", le(&[1, 101, 2, show, 1, 103, 2, hide, 3])),
                exit(),
                leaf(b"CEXE", le(&[1, 101, 2, hide, 3])),
                leaf(b"STAT", le(&[STATE_WRECKED])),
                enter(),
                leaf(b"CEXE", le(&[1, 102, 2, show, 1, 105, 2, show, 3])),
            ],
        )]);
        let u = Ucfx::parse(&data).unwrap();
        let stam = u.children(None).next().unwrap();
        let n = |name: u32, parent: Option<u16>| Node {
            name_hash: name,
            flags: 0,
            first_child: None,
            parent,
            next_sibling: None,
            unk_0x0c: 0,
            local: Default::default(),
            inverse_bind: Default::default(),
            bounds_min: [0.0; 4],
            bounds_max: [0.0; 4],
        };
        let nodes = [
            n(100, None),
            n(101, Some(0)),
            n(102, Some(0)),
            n(103, Some(1)),
            n(104, Some(1)),
            n(105, Some(1)),
        ];
        let states = PartStates::parse(&u, stam, &nodes);
        assert_eq!(states.switchable, vec![1, 2, 3, 5]);
        assert_eq!(states.machines.len(), 1);
        assert_eq!(states.machines[0].node, Some(0));
        // The first state's other verb names the part's node.
        assert_eq!(states.points, vec![(0x0ace_072a, 0)]);
        assert!(states.chunks(&nodes).is_empty());
        assert_eq!(
            states.hidden(&nodes, false),
            vec![false, false, true, true, false, true]
        );
        assert_eq!(
            states.hidden(&nodes, true),
            vec![false, true, false, true, true, false]
        );
    }

    #[test]
    fn a_collapse_state_sends_its_messages() {
        // As `_merida_bld_plazachurch`: its `CollapseState` sends
        // `de60c8e2` with `5e3bcf7b`; on leaving it, `73aa04b8`.
        let enter = || leaf(b"CHDR", le(&[ON_ENTER, 0]));
        let exit = || leaf(b"CHDR", le(&[0xdb41_017d, 0]));
        let collapse = 0x6946_83eb;
        let data = ucfx(&[node(
            b"STAM",
            vec![
                leaf(b"INFO", le(&[5, 15, 7])),
                leaf(b"NODE", le(&[100, 2])),
                leaf(b"STAT", le(&[collapse])),
                enter(),
                leaf(
                    b"CEXE",
                    le(&[1, 0xde60_c8e2, 1, 0x5e3b_cf7b, 2, SEND_MESSAGE, 3]),
                ),
                exit(),
                leaf(
                    b"CEXE",
                    le(&[1, 0x73aa_04b8, 1, 0x5e3b_cf7b, 2, SEND_MESSAGE, 3]),
                ),
            ],
        )]);
        let u = Ucfx::parse(&data).unwrap();
        let stam = u.children(None).next().unwrap();
        let nodes = [Node {
            name_hash: 100,
            flags: 0,
            first_child: None,
            parent: None,
            next_sibling: None,
            unk_0x0c: 0,
            local: Default::default(),
            inverse_bind: Default::default(),
            bounds_min: [0.0; 4],
            bounds_max: [0.0; 4],
        }];
        let states = PartStates::parse(&u, stam, &nodes);
        assert_eq!(states.machines[0].states[0].0, collapse);
        assert_eq!(
            states.machines[0].acts[0].messages,
            vec![(0xde60_c8e2, 0x5e3b_cf7b)]
        );
        assert_eq!(
            states.machines[0].acts[0].exit_messages,
            vec![(0x73aa_04b8, 0x5e3b_cf7b)]
        );
    }

    #[test]
    fn a_state_tells_another_part_and_sets_a_state_later() {
        // As `jungle_env_largecanopy01`'s trunk (100) in
        // `CollapseFireState`: it tells the crown (101, `Slice00`)
        // `1b071983`, and goes to `3cc4e770` 2.5 to 3 s later.
        let enter = || leaf(b"CHDR", le(&[ON_ENTER, 0]));
        let (three, two_and_a_half) = (3.0f32.to_bits(), 2.5f32.to_bits());
        let data = ucfx(&[node(
            b"STAM",
            vec![
                leaf(b"INFO", le(&[5, 15, 7])),
                leaf(b"NODE", le(&[100, 1])),
                leaf(b"STAT", le(&[0x0753_c8f7])),
                enter(),
                leaf(
                    b"CEXE",
                    le(&[
                        1,
                        three,
                        1,
                        two_and_a_half,
                        1,
                        0x3cc4_e770,
                        1,
                        100,
                        2,
                        SET_STATE_LATER,
                        1,
                        0x1b07_1983,
                        1,
                        101,
                        2,
                        SEND_MESSAGE,
                        1,
                        1,
                        1,
                        0,
                        1,
                        DEBRIS_TEMPLATE,
                        1,
                        0x4c88_281b,
                        1,
                        101,
                        2,
                        CREATE_OBJECT,
                        // A gate's bars off as its `PropTemplate`, placed
                        // at another bone; and a part detached the same way.
                        1,
                        1,
                        1,
                        101,
                        1,
                        0x6a5c_2678,
                        1,
                        0x37a6_05ff,
                        1,
                        100,
                        2,
                        CREATE_OBJECT,
                        1,
                        1,
                        1,
                        0,
                        1,
                        0x6a5c_2678,
                        1,
                        DETACH_STATE,
                        1,
                        101,
                        2,
                        CREATE_OBJECT,
                        3,
                    ]),
                ),
            ],
        )]);
        let u = Ucfx::parse(&data).unwrap();
        let stam = u.children(None).next().unwrap();
        let node = |name_hash| Node {
            name_hash,
            flags: 0,
            first_child: None,
            parent: None,
            next_sibling: None,
            unk_0x0c: 0,
            local: Default::default(),
            inverse_bind: Default::default(),
            bounds_min: [0.0; 4],
            bounds_max: [0.0; 4],
        };
        let states = PartStates::parse(&u, stam, &[node(100), node(101)]);
        let acts = &states.machines[0].acts[0];
        assert_eq!(acts.delayed, vec![(0x3cc4_e770, 0, 2.5, 3.0)]);
        assert_eq!(acts.told, vec![(0x1b07_1983, 1)]);
        // And, as a burning palm's trunk, sends the part off burning.
        assert_eq!(
            acts.creates,
            vec![
                (0x4c88_281b, 1, DEBRIS_TEMPLATE, None),
                (0x37a6_05ff, 0, 0x6a5c_2678, Some(1))
            ]
        );
        // The detach is not sent off as an object.
    }

    #[test]
    fn a_part_whose_destroyed_start_shows_nothing_is_hidden_on_the_wreck() {
        // As `pmcoutpost_gate` (round 8): the root 0 has its own machine
        // (intact and wrecked states); the leaf 1 has another, which shows
        // it pristine, and whose `InitDestroyedState` sets a state that
        // shows nothing (its pieces were thrown). It has no
        // `DestroyedState`, so the old reading left the leaf up on the
        // wreck.
        let (show, hide) = (crate::name_hash("show"), crate::name_hash("hide"));
        let enter = || leaf(b"CHDR", le(&[ON_ENTER, 0]));
        let exit = || leaf(b"CHDR", le(&[0xdb41_017d, 0]));
        let gone = 0xca26_1e5b;
        let data = ucfx(&[node(
            b"STAM",
            vec![
                leaf(b"INFO", le(&[5, 15, 7])),
                leaf(b"SWIT", le(&[101, 102])),
                leaf(b"NODE", le(&[100, 3])),
                leaf(b"STAT", le(&[START_STATES[0]])),
                enter(),
                leaf(b"CEXE", le(&[1, STATE_INTACT, 1, 100, 2, SET_STATE, 3])),
                leaf(b"STAT", le(&[START_STATES[1]])),
                enter(),
                leaf(b"CEXE", le(&[1, STATE_WRECKED, 1, 100, 2, SET_STATE, 3])),
                leaf(b"STAT", le(&[STATE_INTACT])),
                leaf(b"STAT", le(&[STATE_WRECKED])),
                enter(),
                leaf(b"CEXE", le(&[1, 102, 2, show, 3])),
                leaf(b"NODE", le(&[101, 4])),
                leaf(b"STAT", le(&[START_STATES[0]])),
                enter(),
                leaf(b"CEXE", le(&[1, STATE_INTACT, 1, 101, 2, SET_STATE, 3])),
                leaf(b"STAT", le(&[START_STATES[1]])),
                enter(),
                leaf(b"CEXE", le(&[1, gone, 1, 101, 2, SET_STATE, 3])),
                leaf(b"STAT", le(&[STATE_INTACT])),
                enter(),
                leaf(b"CEXE", le(&[1, 101, 2, show, 3])),
                exit(),
                leaf(b"CEXE", le(&[1, 101, 2, hide, 3])),
                leaf(b"STAT", le(&[gone])),
            ],
        )]);
        let u = Ucfx::parse(&data).unwrap();
        let stam = u.children(None).next().unwrap();
        let n = |name: u32, parent: Option<u16>| Node {
            name_hash: name,
            flags: 0,
            first_child: None,
            parent,
            next_sibling: None,
            unk_0x0c: 0,
            local: Default::default(),
            inverse_bind: Default::default(),
            bounds_min: [0.0; 4],
            bounds_max: [0.0; 4],
        };
        let nodes = [n(100, None), n(101, Some(0)), n(102, Some(0))];
        let states = PartStates::parse(&u, stam, &nodes);
        assert_eq!(states.machines[1].starts, [Some(STATE_INTACT), Some(gone)]);
        // Intact: the leaf up, the wreck hidden.
        assert_eq!(states.hidden(&nodes, false), vec![false, false, true]);
        // Wrecked: the wreck shows and the leaf is gone with it.
        assert_eq!(states.hidden(&nodes, true), vec![false, true, false]);
    }

    #[test]
    fn a_part_that_stays_in_its_init_state_shows_what_that_shows() {
        // As the island fortress: a slice whose `InitState` puts it in
        // `PristineState`, and a core that stays in its `InitState`,
        // which shows it.
        let machine = |node, states, starts| PartMachine {
            node: Some(node),
            states,
            starts,
            acts: Vec::new(),
        };
        let slice = machine(
            1,
            vec![
                (STATE_INIT, vec![]),
                (STATE_INTACT, vec![(1, true)]),
                (STATE_WRECKED, vec![(2, true)]),
            ],
            [Some(STATE_INTACT), Some(STATE_WRECKED)],
        );
        let core = machine(
            3,
            vec![
                (STATE_INIT, vec![(3, true)]),
                (STATE_WRECKED, vec![(3, true)]),
            ],
            [None, Some(STATE_WRECKED)],
        );
        let states = PartStates {
            switchable: vec![1, 2, 3],
            machines: vec![slice, core],
            ..Default::default()
        };
        let nodes = vec![Node::default(); 4];
        assert_eq!(states.hidden(&nodes, false), [false, false, true, false]);
        // The slice fallen, the core still stands.
        let fallen = states.hidden_parts(&nodes, |k| k == 0);
        assert_eq!(fallen, [false, true, false, false]);
    }

    #[test]
    fn a_wreck_that_shows_nothing_but_has_pieces_is_gone_to_them() {
        // As `pmcoutpost_gate`, Solano's villa gate (playtest 8): the
        // root's destroyed state shows nothing, the leaf's destroyed start
        // shows nothing, and the leaf's debris shows only in a state of
        // its own (`DebrisState`, made an object by the collapse). Read
        // as "nothing shown", the wreck drew whole: the closed gate stood.
        let show = crate::name_hash("show");
        let hide = crate::name_hash("hide");
        let enter = || leaf(b"CHDR", le(&[ON_ENTER, 0]));
        let exit = || leaf(b"CHDR", le(&[0xdb41_017d, 0]));
        let (gone, debris) = (0xca26_1e5b, 0x37a6_05ff);
        let start = |part: u32, intact: u32, wrecked: Option<u32>| {
            let mut v = vec![
                leaf(b"STAT", le(&[START_STATES[0]])),
                enter(),
                leaf(b"CEXE", le(&[1, intact, 1, part, 2, SET_STATE, 3])),
            ];
            if let Some(w) = wrecked {
                v.push(leaf(b"STAT", le(&[START_STATES[1]])));
                v.push(enter());
                v.push(leaf(b"CEXE", le(&[1, w, 1, part, 2, SET_STATE, 3])));
            }
            v
        };
        let mut stam = vec![
            leaf(b"INFO", le(&[5, 15, 7])),
            leaf(b"SWIT", le(&[101, 102])),
            leaf(b"NODE", le(&[100, 3])),
        ];
        stam.extend(start(100, STATE_INTACT, Some(STATE_WRECKED)));
        stam.extend([
            leaf(b"STAT", le(&[STATE_INTACT])),
            leaf(b"STAT", le(&[STATE_WRECKED])),
            leaf(b"NODE", le(&[101, 4])),
        ]);
        stam.extend(start(101, STATE_INTACT, Some(gone)));
        stam.extend([
            leaf(b"STAT", le(&[STATE_INTACT])),
            enter(),
            leaf(b"CEXE", le(&[1, 101, 2, show, 3])),
            exit(),
            leaf(b"CEXE", le(&[1, 101, 2, hide, 3])),
            leaf(b"STAT", le(&[gone])),
            leaf(b"NODE", le(&[102, 3])),
        ]);
        stam.extend(start(102, STATE_INTACT, None));
        stam.extend([
            leaf(b"STAT", le(&[STATE_INTACT])),
            leaf(b"STAT", le(&[debris])),
            enter(),
            leaf(b"CEXE", le(&[1, 102, 2, show, 3])),
        ]);
        let data = ucfx(&[node(b"STAM", stam)]);
        let u = Ucfx::parse(&data).unwrap();
        let stam = u.children(None).next().unwrap();
        let n = |name: u32, parent: Option<u16>| Node {
            name_hash: name,
            flags: 0,
            first_child: None,
            parent,
            next_sibling: None,
            unk_0x0c: 0,
            local: Default::default(),
            inverse_bind: Default::default(),
            bounds_min: [0.0; 4],
            bounds_max: [0.0; 4],
        };
        let nodes = [n(100, None), n(101, Some(0)), n(102, Some(0))];
        let states = PartStates::parse(&u, stam, &nodes);
        // Intact: the leaf up, its debris hidden.
        assert_eq!(states.hidden(&nodes, false), vec![false, false, true]);
        // Wrecked: the leaf and its debris both hidden, not all drawn.
        assert_eq!(states.hidden(&nodes, true), vec![false, true, true]);
        // So the debris is a piece the gate breaks into.
        assert_eq!(states.chunks(&nodes), vec![2]);
    }

    #[test]
    fn a_wreck_that_shows_nothing_and_has_no_pieces_still_draws_whole() {
        // A part whose states show nothing either way: as before, drawn
        // whole intact and wrecked rather than not at all.
        let enter = || leaf(b"CHDR", le(&[ON_ENTER, 0]));
        let data = ucfx(&[node(
            b"STAM",
            vec![
                leaf(b"INFO", le(&[5, 15, 7])),
                leaf(b"SWIT", le(&[101])),
                leaf(b"NODE", le(&[100, 3])),
                leaf(b"STAT", le(&[START_STATES[0]])),
                enter(),
                leaf(b"CEXE", le(&[1, STATE_INTACT, 1, 100, 2, SET_STATE, 3])),
                leaf(b"STAT", le(&[STATE_INTACT])),
                leaf(b"STAT", le(&[STATE_WRECKED])),
            ],
        )]);
        let u = Ucfx::parse(&data).unwrap();
        let stam = u.children(None).next().unwrap();
        let n = |name: u32, parent: Option<u16>| Node {
            name_hash: name,
            flags: 0,
            first_child: None,
            parent,
            next_sibling: None,
            unk_0x0c: 0,
            local: Default::default(),
            inverse_bind: Default::default(),
            bounds_min: [0.0; 4],
            bounds_max: [0.0; 4],
        };
        let nodes = [n(100, None), n(101, Some(0))];
        let states = PartStates::parse(&u, stam, &nodes);
        assert_eq!(states.hidden(&nodes, false), vec![false, false]);
        assert_eq!(states.hidden(&nodes, true), vec![false, false]);
    }

    #[test]
    fn a_door_states_say_where_messages_send_it_and_what_it_throws_off() {
        // As the Valiant's front door (round 14): part node 0 shows its
        // whole door 1 pristine; `DamageMsg` sends it to the dented door
        // 2's state, `DestroyMsg` to the state that throws the dented door
        // off and passes 0.2 damage to the hood (name 200, not a node
        // here); the dented state starts an effect at 1 and stops it on
        // leaving.
        let show = crate::name_hash("show");
        let enter = || leaf(b"CHDR", le(&[ON_ENTER, 0]));
        let exit = || leaf(b"CHDR", le(&[0xdb41_017d, 0]));
        let (dented, thrown, fire) = (0x381b_e6a4, 0xce60_3754, 0x5151_0001);
        let data = ucfx(&[node(
            b"STAM",
            vec![
                leaf(b"INFO", le(&[5, 15, 7])),
                leaf(b"SWIT", le(&[101, 102])),
                leaf(b"NODE", le(&[100, 3])),
                leaf(b"STAT", le(&[STATE_INTACT])),
                enter(),
                leaf(
                    b"CEXE",
                    le(&[
                        1,
                        101,
                        2,
                        show,
                        1,
                        dented,
                        1,
                        DAMAGE_MSG,
                        1,
                        100,
                        2,
                        ON_MESSAGE,
                        1,
                        thrown,
                        1,
                        DESTROY_MSG,
                        1,
                        100,
                        2,
                        ON_MESSAGE,
                        3,
                    ]),
                ),
                leaf(b"STAT", le(&[dented])),
                enter(),
                leaf(
                    b"CEXE",
                    le(&[
                        1,
                        102,
                        2,
                        show,
                        1,
                        0,
                        1,
                        DAMAGE_MSG,
                        1,
                        100,
                        2,
                        ON_MESSAGE,
                        1,
                        fire,
                        1,
                        101,
                        2,
                        START_EMITTER,
                        3,
                    ]),
                ),
                exit(),
                leaf(b"CEXE", le(&[1, fire, 1, 101, 2, STOP_EMITTER, 3])),
                leaf(b"STAT", le(&[thrown])),
                enter(),
                leaf(
                    b"CEXE",
                    le(&[
                        1,
                        1,
                        1,
                        102,
                        1,
                        0x1234_5678,
                        1,
                        DETACH_STATE,
                        1,
                        100,
                        2,
                        CREATE_OBJECT,
                        1,
                        0.2f32.to_bits(),
                        1,
                        200,
                        2,
                        SEND_DAMAGE,
                        1,
                        0xca26_1e5b,
                        1,
                        100,
                        2,
                        SET_STATE,
                        3,
                    ]),
                ),
            ],
        )]);
        let u = Ucfx::parse(&data).unwrap();
        let stam = u.children(None).next().unwrap();
        let n = |name: u32, parent: Option<u16>| Node {
            name_hash: name,
            flags: 0,
            first_child: None,
            parent,
            next_sibling: None,
            unk_0x0c: 0,
            local: Default::default(),
            inverse_bind: Default::default(),
            bounds_min: [0.0; 4],
            bounds_max: [0.0; 4],
        };
        let nodes = [n(100, None), n(101, Some(0)), n(102, Some(0))];
        let states = PartStates::parse(&u, stam, &nodes);
        let m = &states.machines[0];
        assert_eq!(m.acts.len(), m.states.len());
        assert_eq!(m.acts[0].on, [(DAMAGE_MSG, dented), (DESTROY_MSG, thrown)]);
        assert_eq!(m.acts[1].on, [(DAMAGE_MSG, 0)]);
        assert_eq!(m.acts[1].emitters, [(fire, Ok(1))]);
        assert_eq!(m.acts[1].stops, [fire]);
        assert_eq!(m.acts[2].detaches, [2]);
        assert_eq!(m.acts[2].sends, [(0.2, 200)]);
        assert_eq!(m.acts[2].sets, [(0xca26_1e5b, 0)]);
        // The dented state shows the dented door alone.
        let dented_look = states.hidden_in(&nodes, |_, _| Some(1));
        assert_eq!(dented_look, [false, true, false]);
        assert_eq!(PartStates::intact_state(m), Some(0));
    }

    #[test]
    fn a_hedge_breaks_a_section_at_a_time() {
        // As `global_env_hedgelong` (round 8): two sections, each its own
        // machine (nodes 1 and 2) showing its hedge (3, 4) intact and its
        // stumps (5, 6) wrecked.
        let show = crate::name_hash("show");
        let enter = || leaf(b"CHDR", le(&[ON_ENTER, 0]));
        let section = |machine: u32, hedge: u32, stumps: u32| {
            vec![
                leaf(b"NODE", le(&[machine, 2])),
                leaf(b"STAT", le(&[STATE_INTACT])),
                enter(),
                leaf(b"CEXE", le(&[1, hedge, 2, show, 3])),
                leaf(b"STAT", le(&[STATE_WRECKED])),
                enter(),
                leaf(b"CEXE", le(&[1, stumps, 2, show, 3])),
            ]
        };
        let mut records = vec![
            leaf(b"INFO", le(&[5, 15, 7])),
            leaf(b"SWIT", le(&[103, 104, 105, 106])),
        ];
        records.extend(section(101, 103, 105));
        records.extend(section(102, 104, 106));
        let data = ucfx(&[node(b"STAM", records)]);
        let u = Ucfx::parse(&data).unwrap();
        let stam = u.children(None).next().unwrap();
        let n = |name: u32, parent: Option<u16>| Node {
            name_hash: name,
            flags: 0,
            first_child: None,
            parent,
            next_sibling: None,
            unk_0x0c: 0,
            local: Default::default(),
            inverse_bind: Default::default(),
            bounds_min: [0.0; 4],
            bounds_max: [0.0; 4],
        };
        let nodes = [
            n(100, None),
            n(101, Some(0)),
            n(102, Some(0)),
            n(103, Some(1)),
            n(104, Some(2)),
            n(105, Some(1)),
            n(106, Some(2)),
        ];
        let states = PartStates::parse(&u, stam, &nodes);
        // A section is the machine's own node, or what its intact state shows.
        assert_eq!(states.part_of(1), Some(0));
        assert_eq!(states.part_of(4), Some(1));
        assert_eq!(states.part_of(6), None);
        // The first section run into: its stumps, the second still whole.
        assert_eq!(
            states.hidden_parts(&nodes, |k| k == 0),
            vec![false, false, false, true, false, false, true]
        );
        assert_eq!(
            states.hidden_parts(&nodes, |_| true),
            states.hidden(&nodes, true)
        );
    }

    #[test]
    fn a_break_up_shows_chunks_and_names_points() {
        let (show, hide) = (crate::name_hash("show"), crate::name_hash("hide"));
        let enter = || leaf(b"CHDR", le(&[ON_ENTER, 0]));
        // Root 0 holds the intact wall 1 (with a locator 4) and the wreck
        // 2, which holds a chunk 3: breaking, the wall shows the wreck and
        // the chunk, and does something (`flare`) at the locator; the
        // chunk's own state shows it after another verb (`loose`).
        let flare = crate::name_hash("flare");
        let loose = crate::name_hash("loose");
        let data = ucfx(&[node(
            b"STAM",
            vec![
                leaf(b"INFO", le(&[5, 15, 7])),
                leaf(b"SWIT", le(&[101, 102, 103])),
                leaf(b"NODE", le(&[101, 3])),
                leaf(b"STAT", le(&[STATE_INTACT])),
                enter(),
                leaf(b"CEXE", le(&[1, 101, 2, show, 3])),
                leaf(b"STAT", le(&[0x6946_83eb])),
                enter(),
                leaf(
                    b"CEXE",
                    le(&[
                        1, 101, 2, hide, 1, 102, 1, 103, 2, show, 1, 104, 2, flare, 3,
                    ]),
                ),
                leaf(b"STAT", le(&[STATE_WRECKED])),
                enter(),
                leaf(b"CEXE", le(&[1, 102, 2, show, 1, 101, 2, hide, 3])),
                leaf(b"NODE", le(&[103, 2])),
                leaf(b"STAT", le(&[STATE_INTACT])),
                leaf(b"STAT", le(&[0x37a6_05ff])),
                enter(),
                leaf(b"CEXE", le(&[1, 103, 2, loose, 1, 103, 2, show, 3])),
            ],
        )]);
        let u = Ucfx::parse(&data).unwrap();
        let stam = u.children(None).next().unwrap();
        let n = |name: u32, parent: Option<u16>| Node {
            name_hash: name,
            flags: 0,
            first_child: None,
            parent,
            next_sibling: None,
            unk_0x0c: 0,
            local: Default::default(),
            inverse_bind: Default::default(),
            bounds_min: [0.0; 4],
            bounds_max: [0.0; 4],
        };
        let nodes = [
            n(100, None),
            n(101, Some(0)),
            n(102, Some(0)),
            n(103, Some(2)),
            n(104, Some(1)),
        ];
        let states = PartStates::parse(&u, stam, &nodes);
        assert_eq!(
            states.hidden(&nodes, false),
            vec![false, false, true, true, false]
        );
        assert_eq!(
            states.hidden(&nodes, true),
            vec![false, true, false, true, true]
        );
        assert_eq!(states.points, vec![(0x6946_83eb, 4), (0x37a6_05ff, 3)]);
        let chunks = states.chunks(&nodes);
        assert_eq!(chunks, vec![3]);
        assert_eq!(states.breaking_points(&chunks), vec![4]);
    }

    #[test]
    fn a_break_up_that_sets_its_chunks_states_names_its_points() {
        let show = crate::name_hash("show");
        let set_state = 0x9b31_491a;
        let enter = || leaf(b"CHDR", le(&[ON_ENTER, 0]));
        // As the gate's (round 97): breaking, the wall shows the wreck 2,
        // puts its chunk 3 in the state that shows it, and names its
        // locators 4 and 5 twice each after a token this reader doesn't
        // know.
        let breaking = [
            [1, 102, 2, show],
            [1, 0x37a6_05ff, 1, 103],
            [2, set_state, 7, 104],
            [7, 105, 7, 104],
            [7, 105, 3, 0],
        ]
        .concat();
        let data = ucfx(&[node(
            b"STAM",
            vec![
                leaf(b"INFO", le(&[5, 15, 7])),
                leaf(b"SWIT", le(&[101, 102, 103])),
                leaf(b"NODE", le(&[101, 3])),
                leaf(b"STAT", le(&[STATE_INTACT])),
                enter(),
                leaf(b"CEXE", le(&[1, 101, 2, show, 3])),
                leaf(b"STAT", le(&[0x6946_83eb])),
                enter(),
                leaf(b"CEXE", le(&breaking)),
                leaf(b"STAT", le(&[STATE_WRECKED])),
                enter(),
                leaf(b"CEXE", le(&[1, 102, 2, show, 3])),
                leaf(b"NODE", le(&[103, 2])),
                leaf(b"STAT", le(&[STATE_INTACT])),
                leaf(b"STAT", le(&[0x37a6_05ff])),
                enter(),
                leaf(b"CEXE", le(&[1, 103, 2, show, 3])),
            ],
        )]);
        let u = Ucfx::parse(&data).unwrap();
        let stam = u.children(None).next().unwrap();
        let n = |name: u32, parent: Option<u16>| Node {
            name_hash: name,
            flags: 0,
            first_child: None,
            parent,
            next_sibling: None,
            unk_0x0c: 0,
            local: Default::default(),
            inverse_bind: Default::default(),
            bounds_min: [0.0; 4],
            bounds_max: [0.0; 4],
        };
        let nodes = [
            n(100, None),
            n(101, Some(0)),
            n(102, Some(0)),
            n(103, Some(2)),
            n(104, Some(1)),
            n(105, Some(1)),
        ];
        let states = PartStates::parse(&u, stam, &nodes);
        assert_eq!(
            states.points,
            vec![(0x6946_83eb, 3), (0x6946_83eb, 4), (0x6946_83eb, 5)]
        );
        let chunks = states.chunks(&nodes);
        assert_eq!(chunks, vec![3]);
        assert_eq!(states.breaking_points(&chunks), vec![4, 5]);
    }

    #[test]
    fn parses_resident_model() {
        let (base, _) = model_parts();
        let m = Model::parse(&base).unwrap();
        assert_eq!(m.info.node_count, 2);
        assert_eq!(m.info.lod_distance, 30.0);
        assert_eq!((m.info.streamed_lods, m.info.resident_lods), (2, 1));
        assert_eq!(m.nodes[1].parent, Some(0));
        assert_eq!(m.nodes[0].first_child, Some(1));
        assert_eq!(m.materials[1].textures, vec![0xf00d_0002, 0, 0xf00d_0003]);
        assert_eq!(m.materials[1].technique, 0x3e9a_1b40);
        assert_eq!(m.blend_shapes, vec![0x5151_5151]);
        assert_eq!(m.missing_slots(), vec![1]);
        assert!(m.has_lod(1) && !m.has_lod(0));

        let (seg, g) = m.lod(1).next().unwrap();
        assert_eq!((seg.node, g.kind), (0, GeometryKind::Mesh));
        let group = &g.groups[0];
        assert_eq!(group.vertices.count, 4);
        assert_eq!(group.material_ranges.len(), 1);
        assert_eq!(group.full_ranges.len(), 1);
        assert_eq!(group.material_ranges[0].material, 1);
        assert!(matches!(
            group.info.extra,
            GroupExtra::Bounds {
                sphere: Sphere { radius: 0.75, .. },
                ..
            }
        ));

        let layout = group.layout().unwrap();
        assert_eq!(layout.stride(), 0x14);
        assert_eq!(
            layout.find(VertexSemantic::Normal).unwrap().format,
            VertexFormat::Half4
        );
        assert_eq!(group.vertex_buffer_desc().unwrap().size_in_bytes(), 0x50);
        assert_eq!(group.index_buffer_desc().size_in_bytes(), 8);
        assert_eq!(group.index_bytes(), vec![0, 0, 1, 0, 2, 0, 3, 0]);

        let pos = group
            .vertices
            .read(group.decl.find(Position, 0).unwrap())
            .unwrap();
        assert_eq!(pos[3], [1.0, 0.0, 1.0, 1.0]);
        let tris = group.triangles(&group.material_ranges[0]);
        assert_eq!(tris, vec![[0, 1, 2], [2, 1, 3]]);
    }

    // A damaged state is nodes of the same model, so it is drawn at the
    // model's own level of detail: LOD 1 from the resident chunk alone, LOD
    // 0 once the streamed ones are in. With one of them missing
    // `has_lod` turns LOD 0 down for the whole model, both states.
    #[test]
    fn a_damaged_state_follows_its_models_level_of_detail() {
        // Node 0 stands intact, node 1 damaged; slots 0 and 1 are their
        // LOD 1, resident, and 2 and 3 their LOD 0, streamed.
        let mesh = || kind(b"MESH", vec![mesh_group()]);
        let mut four = info(4);
        // Its segment count, 2 as `info` gives it.
        four[0x28..0x2c].copy_from_slice(&4u32.to_le_bytes());
        let base = ucfx(&[
            leaf(b"INFO", four),
            leaf(b"HIER", hier()),
            leaf(b"MTRL", {
                let mut m = material(1, &[7]);
                m.extend(material(2, &[8]));
                m
            }),
            leaf(
                b"SEGM",
                vec![0, 0, 0, 2, 1, 0, 1, 2, 0, 0, 2, 1, 1, 0, 3, 1],
            ),
            leaf(b"BSHP", le(&[0x5151_5151, 0])),
            geom(&[0, 1], vec![mesh(), mesh()]),
        ]);
        let intact = ucfx(&[geom(&[2], vec![mesh()])]);
        let damaged = ucfx(&[geom(&[3], vec![mesh()])]);

        let mut m = Model::parse(&base).unwrap();
        let nodes = |m: &Model<'_>, lod| m.lod(lod).map(|(s, _)| s.node).collect::<Vec<_>>();
        assert!(!m.has_lod(0) && m.has_lod(1));
        assert_eq!(nodes(&m, 1), [0, 1]);
        m.add_streamed(&intact).unwrap();
        assert!(!m.has_lod(0));
        m.add_streamed(&damaged).unwrap();
        assert!(m.has_lod(0));
        assert_eq!(nodes(&m, 0), [0, 1]);
    }

    #[test]
    fn adds_streamed_geometry() {
        let (base, chunk) = model_parts();
        let mut m = Model::parse(&base).unwrap();
        m.add_streamed(&chunk).unwrap();
        assert!(m.is_complete() && m.has_lod(0));
        let (seg, g) = m.lod(0).next().unwrap();
        assert_eq!((seg.node, g.kind), (1, GeometryKind::Skin));
        let group = &g.groups[0];
        assert_eq!(group.info.bone_nodes(), vec![1, 0]);
        assert_eq!(group.morphs.len(), 1);
        assert_eq!(group.morphs[0].count, 3);
        assert_eq!(group.morph_index, Some(&[0u8; 8][..]));
        // Stream 1 belongs to the morph data, not stream 0's layout.
        assert!(
            group
                .layout()
                .unwrap()
                .find(VertexSemantic::TexCoord(1))
                .is_none()
        );

        // Node 1 sits at (5, 0, 10) in model space.
        let t = m.node_to_model(seg.node).unwrap().w_axis;
        assert_eq!(t.to_array(), [5.0, 0.0, 10.0, 1.0]);

        // The same slot cannot be filled twice.
        assert_eq!(m.add_streamed(&chunk), Err(ModelError::DuplicateSlot(1)));
    }

    #[test]
    fn strip_conversion_skips_degenerates() {
        let (base, _) = model_parts();
        let m = Model::parse(&base).unwrap();
        let mut g = m.geometry(0).unwrap().groups[0].clone();
        g.indices = vec![0, 1, 2, 2, 3, 3, 0, 1, 2];
        let r = Range {
            material: 0,
            start_index: 0,
            primitive_count: 7,
            min_vertex: 0,
            max_vertex: 3,
            vertex_count: 4,
        };
        assert_eq!(g.triangles(&r), vec![[0, 1, 2], [0, 3, 1], [0, 1, 2]]);
        let past = Range {
            start_index: 5,
            ..r
        };
        assert!(g.triangles(&past).is_empty());
    }

    /// Rebuilds the base model with one section replaced.
    fn base_with(f: impl Fn(&mut Vec<UcfxNode>)) -> Vec<u8> {
        let mut mtrl = material(1, &[2]);
        mtrl.extend(material(3, &[4]));
        let mut nodes = vec![
            leaf(b"INFO", info(2)),
            leaf(b"HIER", hier()),
            leaf(b"MTRL", mtrl),
            leaf(b"BSHP", le(&[0x5151_5151, 0])),
            leaf(b"SEGM", vec![0, 0, 0, 2, 1, 0, 1, 1]),
            geom(&[0], vec![kind(b"MESH", vec![mesh_group()])]),
        ];
        f(&mut nodes);
        ucfx(&nodes)
    }

    #[test]
    fn rejects_inconsistent_models() {
        assert!(Model::parse(&base_with(|_| {})).is_ok());

        let bad = base_with(|n| n[0] = leaf(b"INFO", info(300)));
        assert_eq!(Model::parse(&bad), Err(ModelError::SlotCount(300)));

        let bad = base_with(|n| {
            n[4] = leaf(b"SEGM", vec![0, 0, 5, 2, 1, 0, 1, 1]);
        });
        assert!(matches!(
            Model::parse(&bad),
            Err(ModelError::SegmentSlot { slot: 5, .. })
        ));

        let bad = base_with(|n| {
            n[4] = leaf(b"SEGM", vec![9, 0, 0, 2, 1, 0, 1, 1]);
        });
        assert!(matches!(
            Model::parse(&bad),
            Err(ModelError::SegmentNode { node: 9, .. })
        ));

        let bad = base_with(|n| {
            let mut h = hier();
            // Node 0's parent becomes node 1: a cycle.
            h[8..10].copy_from_slice(&1i16.to_le_bytes());
            n[1] = leaf(b"HIER", h);
        });
        assert!(matches!(Model::parse(&bad), Err(ModelError::NodeCycle(_))));

        let bad = base_with(|n| {
            let mut h = hier();
            h[6..8].copy_from_slice(&7i16.to_le_bytes());
            n[1] = leaf(b"HIER", h);
        });
        assert!(matches!(
            Model::parse(&bad),
            Err(ModelError::NodeLink { link: 7, .. })
        ));

        let bad = base_with(|n| n[2] = leaf(b"MTRL", material(1, &[2])));
        assert!(matches!(
            Model::parse(&bad),
            Err(ModelError::MaterialCount { .. })
        ));

        let bad = base_with(|n| {
            let mut m = material(1, &[2]);
            m.extend(material(3, &[4]));
            m.push(0);
            n[2] = leaf(b"MTRL", m);
        });
        assert!(matches!(
            Model::parse(&bad),
            Err(ModelError::MaterialCount { .. })
        ));

        let bad = base_with(|n| {
            n.pop();
        });
        assert_eq!(
            Model::parse(&bad),
            Err(ModelError::MissingSection(*b"GEOM"))
        );

        let bad = base_with(|n| n.push(leaf(b"WHAT", vec![])));
        assert!(matches!(
            Model::parse(&bad),
            Err(ModelError::UnexpectedSection { .. })
        ));

        let bad = base_with(|n| {
            n[5] = geom(
                &[0, 0],
                vec![
                    kind(b"MESH", vec![mesh_group()]),
                    kind(b"MESH", vec![mesh_group()]),
                ],
            );
        });
        assert_eq!(Model::parse(&bad), Err(ModelError::DuplicateSlot(0)));

        let mut v = info(2);
        v[0] = 0x3A;
        let bad = base_with(|n| n[0] = leaf(b"INFO", v.clone()));
        assert_eq!(Model::parse(&bad), Err(ModelError::Version(0x3A)));
    }

    /// Replaces one leaf of the mesh group, found by its path.
    fn group_with(path: &[&[u8; 4]], data: Vec<u8>) -> Vec<u8> {
        fn edit(nodes: &mut [UcfxNode], path: &[&[u8; 4]], data: &[u8]) {
            for n in nodes {
                match n {
                    UcfxNode::Leaf(cc, d) if path.len() == 1 && cc == path[0] => {
                        *d = data.to_vec();
                    }
                    UcfxNode::Container(cc, kids) if cc == path[0] => edit(kids, &path[1..], data),
                    _ => {}
                }
            }
        }
        base_with(|n| {
            let mut g = vec![mesh_group()];
            edit(&mut g, path, &data);
            n[5] = geom(&[0], vec![kind(b"MESH", g)]);
        })
    }

    #[test]
    fn rejects_inconsistent_groups() {
        let parse = |b: Vec<u8>| Model::parse(&b).map(|_| ());
        let bad = group_with(
            &[b"PRMG", b"IBUF", b"data"],
            le(&[0x0004_0000, 0x0003_0002]),
        );
        assert!(matches!(
            parse(bad),
            Err(ModelError::IndexOutOfRange { value: 4, .. })
        ));
        let bad = group_with(&[b"PRMG", b"IBUF", b"info"], le(&[5]));
        assert!(matches!(parse(bad), Err(ModelError::SectionLength { .. })));
        let bad = group_with(&[b"PRMG", b"STRM", b"info"], le(&[4, 0x14, 5]));
        assert!(matches!(
            parse(bad),
            Err(ModelError::Vertex {
                source: VertexError::StreamLength { .. },
                ..
            })
        ));
        let bad = group_with(&[b"PRMG", b"STRM", b"info"], le(&[3, 0x14, 4]));
        assert!(matches!(parse(bad), Err(ModelError::DeclCount { .. })));
        let bad = group_with(&[b"PRMG", b"PRMT"], range(1, 0, 2, 0, 3));
        assert!(matches!(parse(bad), Err(ModelError::RangeCount { .. })));
        let mut prmt = range(2, 0, 2, 0, 3);
        prmt.extend(range(0, 0, 2, 0, 3));
        let bad = group_with(&[b"PRMG", b"PRMT"], prmt);
        assert!(matches!(
            parse(bad),
            Err(ModelError::RangeMaterial { material: 2, .. })
        ));
        let mut prmt = range(1, 1, 2, 0, 3);
        prmt.extend(range(0, 0, 2, 0, 3));
        let bad = group_with(&[b"PRMG", b"PRMT"], prmt);
        assert!(matches!(parse(bad), Err(ModelError::RangeIndices { .. })));
        let mut prmt = range(1, 0, 2, 0, 4);
        prmt.extend(range(0, 0, 2, 0, 3));
        let bad = group_with(&[b"PRMG", b"PRMT"], prmt);
        assert!(matches!(parse(bad), Err(ModelError::RangeVertices { .. })));
        let bad = group_with(&[b"PRMG", b"AREA", b"info"], le(&[3]));
        assert!(matches!(parse(bad), Err(ModelError::SectionLength { .. })));
        let bad = group_with(&[b"PRMG", b"INFO"], vec![0; 0x38]);
        assert!(matches!(parse(bad), Err(ModelError::SectionLength { .. })));
    }

    #[test]
    fn rejects_bad_morphs_and_chunks() {
        let (base, chunk) = model_parts();
        let mut m = Model::parse(&base).unwrap();
        // A chunk filling a slot past the header's count.
        let bad = ucfx(&[geom(&[2], vec![kind(b"SKIN", vec![skin_group()])])]);
        assert!(matches!(
            m.add_streamed(&bad),
            Err(ModelError::SlotOutOfRange { slot: 2, .. })
        ));
        // A chunk with anything besides GEOM.
        let bad = ucfx(&[leaf(b"INFO", vec![]), geom(&[1], vec![])]);
        assert!(matches!(
            m.add_streamed(&bad),
            Err(ModelError::UnexpectedSection { .. })
        ));
        // A failed chunk leaves the model unchanged.
        assert_eq!(m.missing_slots(), vec![1]);
        m.add_streamed(&chunk).unwrap();

        // Morph count mismatch: drop the morph target but keep INFO's count.
        let mut g = skin_group();
        if let UcfxNode::Container(_, kids) = &mut g {
            kids.retain(|k| !matches!(k, UcfxNode::Container(cc, _) if cc == b"BSHP"));
        }
        let bad = ucfx(&[geom(&[1], vec![kind(b"SKIN", vec![g])])]);
        let mut m = Model::parse(&base).unwrap();
        assert!(matches!(
            m.add_streamed(&bad),
            Err(ModelError::MorphCount {
                expected: 1,
                found: 0,
                ..
            })
        ));
    }

    #[test]
    fn byte_flips_never_panic() {
        let (base, chunk) = model_parts();
        for at in 0..base.len() {
            for v in [0, 1, 0x7f, 0xff] {
                let mut a = base.clone();
                a[at] = v;
                if let Ok(mut m) = Model::parse(&a) {
                    let _ = m.add_streamed(&chunk);
                    for g in m.lod(0).chain(m.lod(1)).flat_map(|(_, g)| &g.groups) {
                        let _ = g.layout();
                        for r in g.material_ranges.iter().chain(&g.full_ranges) {
                            let _ = g.triangles(r);
                        }
                    }
                    let _ = m.node_to_model(1);
                }
            }
        }
        for at in 0..chunk.len() {
            let mut a = chunk.clone();
            a[at] ^= 0xFF;
            let mut m = Model::parse(&base).unwrap();
            let _ = m.add_streamed(&a);
        }
    }
}
