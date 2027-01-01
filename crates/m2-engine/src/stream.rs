//! Streaming the island around the camera.
//!
//! A [`Loader`] thread owns its own handle on the archive and decodes
//! terrain, models and textures into CPU-side data; [`World`] decides what
//! is wanted around the camera each frame, keeps a few requests in flight
//! (nearest first, so priorities follow the camera), and uploads finished
//! loads within a per-frame byte budget so loading never stalls a frame for
//! long.
//!
//! What is drawn: the low-resolution tiles everywhere (the whole island is
//! always visible), full-detail cells near the camera in place of their
//! tiles, placed models within the object distance, the trees' far
//! stand-ins past their fade distance, and a sea plane.
//!
//! A town is drawn as merged batches (`TINY` models), but collides
//! building by building: each batch names the layer entity of each of its
//! buildings, that entity names its own model, and that model's `PHY2`
//! goes where the entity stands. A building whose model isn't found
//! collides through its own triangles of the batch.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use m2_render::fasthash::{FastMap, FastSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

use m2_math::glam::{Mat4, Quat, Vec3};
use m2_render::{
    BackendError, BlendMode, BufferUsage, DepthFade, DetailMap, DrawCall, DrawQueue, Geometry,
    IndexBufferDesc, IndexBufferHandle, IndexFormat, Layer, MaterialDesc, MaterialId, Primitive,
    Reflection, RenderBackend, Specular, TerrainLayer, Topology, VertexBufferDesc,
    VertexBufferHandle,
};

use m2_assets::model::ModelInfo;
use m2_assets::water::{WATER_TYPE, WaterHeights};
use m2_assets::{Model, Ucfx};

use m2_assets::model::MODEL_TYPE;

use crate::assets::{AssetError, DecodedTexture, Install};
use crate::close_foliage::{self, Close, Kind};
use crate::coarse_log::{self, Coarse};
use crate::memory::{Held, Seen, map, vec};
use crate::model::{CpuModel, GpuModel, MaterialCache, MemberShape, flags};
use crate::physics::{CollisionShape, DebrisId, Loose, Physics, StaticKey};
use crate::population::{QualityDistances, quality_band, quality_level};
use crate::scatter::{self, CellScatter};
use crate::world::{self, ObjectPlacement, TerrainMesh, TerrainSurface, WorldIndex};

/// Something for the loader to read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Request {
    Cell(u32),
    Tile(u32),
    Model(u32),
    /// A terrain cell's ground scatter.
    Scatter(u32),
}

/// What the loader sends back.
#[derive(Debug)]
pub enum Loaded {
    Terrain(Request, Result<Box<TerrainMesh>, AssetError>),
    Model(u32, Result<Box<CpuModel>, AssetError>),
    Scatter(u32, Result<CellScatter, AssetError>),
    /// Sent before the terrain or model that first uses it.
    Texture(u32, Option<DecodedTexture>),
}

impl Loaded {
    /// Rough size in bytes, for the upload budget.
    fn size(&self) -> usize {
        match self {
            Self::Terrain(_, Ok(m)) => m.vertices.len() + m.indices.len() * 4,
            Self::Model(_, Ok(m)) => m
                .pieces
                .iter()
                .map(|p| p.vertices.len() + p.indices.len())
                .sum(),
            Self::Texture(_, Some(t)) => t.mips.iter().map(Vec::len).sum(),
            Self::Scatter(_, Ok(s)) => s.size(),
            _ => 0,
        }
    }
}

/// Texture widths the loader reads.
#[derive(Clone, Copy, Debug)]
pub struct TextureLimits {
    pub models: u32,
    pub terrain: u32,
    pub scatter: u32,
}

impl Default for TextureLimits {
    fn default() -> Self {
        Self {
            models: 2048,
            terrain: 2048,
            scatter: 256,
        }
    }
}

/// A loaded model is kept while one of its placed objects is within its
/// reach plus this, metres, and freed (with the materials and textures
/// only it used) once none is, after [`MODEL_KEEP_FOR`].
///
/// From the 360 code: its assets stream through a request list
/// (0x82846BD0 adds a request and counts it, +0x20/+0x24; 0x82846768 runs
/// the list by priority within a byte budget, +0x4C350) and an asset is
/// let go as soon as both its counts are 0 (0x82846768 unlinks it,
/// 0x82845560, 0x8284A040): released by count, not after a time, so the
/// time here is 0. What sets and clears the counts for a placed object's
/// model, and at what distance, is not traced: the margin is invented,
/// to keep a model at the edge of its reach from loading and freeing by
/// turns.
pub const MODEL_KEEP_MARGIN: f32 = 100.0;
pub const MODEL_KEEP_FOR: std::time::Duration = std::time::Duration::ZERO;

/// The scan of the placed objects for models to load and free costs half
/// a millisecond at the island's densest, so it runs every this many
/// updates, or once the eye has gone [`MODEL_SCAN_STEP`] metres: a model
/// is asked for at most three frames late. Not the 360's (a saving of
/// ours).
const MODEL_SCAN_EVERY: u32 = 4;
const MODEL_SCAN_STEP: f32 = 4.0;

/// The loader thread.
#[derive(Debug)]
pub struct Loader {
    /// The textures the thread has sent: each is sent once, until
    /// [`forget_textures`](Self::forget_textures) says it was freed.
    sent_textures: Arc<std::sync::Mutex<HashSet<u32>>>,
    requests: Option<Sender<Request>>,
    results: Receiver<Loaded>,
    thread: Option<JoinHandle<()>>,
}

impl Loader {
    pub fn spawn(
        install: &Install,
        index: Arc<WorldIndex>,
        limits: TextureLimits,
    ) -> Result<Self, AssetError> {
        let mut source = install.open_loader()?;
        let (req_tx, req_rx) = channel::<Request>();
        let (res_tx, res_rx) = channel::<Loaded>();
        let sent_textures: Arc<std::sync::Mutex<HashSet<u32>>> = Arc::default();
        let sent = sent_textures.clone();
        let thread = std::thread::Builder::new()
            .name("asset loader".into())
            .spawn(move || {
                let mut building_shapes = HashMap::new();
                let texture =
                    |source: &mut crate::AssetSource<_>, hash: u32, max: u32, linear: bool| {
                        let fresh = sent.lock().map_or(true, |mut s| s.insert(hash));
                        if fresh {
                            let t = match source.texture(hash, max) {
                                Ok(mut t) => {
                                    t.linear = linear;
                                    // Its mips filtered here, not on the
                                    // main thread at upload.
                                    crate::model::complete_mips(&mut t);
                                    Some(t)
                                }
                                Err(e) => {
                                    eprintln!("texture {hash:08x}: {e}");
                                    None
                                }
                            };
                            res_tx.send(Loaded::Texture(hash, t)).is_ok()
                        } else {
                            true
                        }
                    };
                for request in req_rx {
                    let loaded = match request {
                        Request::Cell(h) | Request::Tile(h) => {
                            let centre = match request {
                                Request::Cell(_) => index.cells.get(&h),
                                _ => index.tiles.get(&h),
                            }
                            .copied()
                            .unwrap_or_default();
                            let mesh = match request {
                                Request::Cell(_) => world::terrain_cell(&mut source, h, centre)
                                    .map(|mut m| {
                                        let fade = index.cell_fades.get(&h).copied();
                                        m.fade = Some(fade.unwrap_or_default());
                                        let quality = index.cell_quality.get(&h).copied();
                                        m.quality = quality.unwrap_or_default();
                                        m
                                    }),
                                _ => world::low_res_tile(&mut source, h, centre),
                            };
                            if let Ok(m) = &mesh {
                                for s in &m.surfaces {
                                    for (t, linear, map) in s.textures() {
                                        let max = if map { limits.terrain } else { limits.models };
                                        if !texture(&mut source, t, max, linear) {
                                            return;
                                        }
                                    }
                                }
                            }
                            Loaded::Terrain(request, mesh.map(Box::new))
                        }
                        Request::Model(h) => {
                            let model = source.model(h).and_then(|d| {
                                let mut m = CpuModel::from_data(&d, 0)?;
                                let parsed = d.parse()?;
                                if parsed.info.flags & ModelInfo::FLAG_TINY != 0 {
                                    m.collision = None;
                                    m.members = batch_members(
                                        &mut source,
                                        &index,
                                        &parsed,
                                        &mut building_shapes,
                                    );
                                }
                                Ok(m)
                            });
                            if let Ok(m) = &model {
                                for (t, linear) in m.texture_requests() {
                                    if !texture(&mut source, t, limits.models, linear) {
                                        return;
                                    }
                                }
                            }
                            Loaded::Model(h, model.map(Box::new))
                        }
                        Request::Scatter(h) => {
                            let centre = index.cells.get(&h).copied().unwrap_or_default();
                            if logging_foliage() {
                                log_census(&mut source, &index, h);
                            }
                            let found = scatter::cell_scatter(&mut source, h, centre);
                            if let Ok(s) = &found {
                                for t in s.meshes.iter().filter_map(|m| m.texture()) {
                                    if !texture(&mut source, t, limits.scatter, false) {
                                        return;
                                    }
                                }
                            }
                            Loaded::Scatter(h, found)
                        }
                    };
                    if res_tx.send(loaded).is_err() {
                        return;
                    }
                }
            })
            .map_err(|source| AssetError::Io {
                path: "asset loader thread".into(),
                source,
            })?;
        Ok(Self {
            sent_textures,
            requests: Some(req_tx),
            results: res_rx,
            thread: Some(thread),
        })
    }

    pub fn request(&self, r: Request) {
        if let Some(tx) = &self.requests {
            let _ = tx.send(r);
        }
    }

    /// Has the thread send `hashes` again when next asked for them: the
    /// textures were freed.
    pub fn forget_textures(&self, hashes: &[u32]) {
        if let Ok(mut s) = self.sent_textures.lock() {
            for h in hashes {
                s.remove(h);
            }
        }
    }

    pub fn try_recv(&self) -> Option<Loaded> {
        self.results.try_recv().ok()
    }
}

/// The collision of a merged batch's buildings: each building's own
/// model's shape at the building's place, else its triangles of the
/// batch. `shapes` caches the buildings' models' shapes between batches.
fn batch_members<R: std::io::Read + std::io::Seek>(
    source: &mut crate::AssetSource<R>,
    index: &WorldIndex,
    batch: &Model<'_>,
    shapes: &mut HashMap<u32, Option<CollisionShape>>,
) -> Vec<MemberShape> {
    let mut out = Vec::new();
    for (i, entity) in batch.tiny_members().into_iter().enumerate() {
        let own = index.members.get(&entity).and_then(|member| {
            member.models.iter().find_map(|&model| {
                let shape = shapes
                    .entry(model)
                    .or_insert_with(|| building_shape(source, model))
                    .clone()?;
                Some(MemberShape {
                    shape,
                    placed: Some((member.position, member.rotation)),
                    entity,
                })
            })
        });
        let shape = own.or_else(|| {
            CollisionShape::for_sub_object(batch, i as u32, 0).map(|shape| MemberShape {
                shape,
                placed: None,
                entity,
            })
        });
        out.extend(shape);
    }
    out
}

/// The collision of a building's own model, from its resident asset.
fn building_shape<R: std::io::Read + std::io::Seek>(
    source: &mut crate::AssetSource<R>,
    model: u32,
) -> Option<CollisionShape> {
    let base = source.asset(model, MODEL_TYPE).ok()?;
    let parsed = Model::parse(&base).ok()?;
    let phy2 = Ucfx::parse(&base).ok().and_then(|u| u.top_level(*b"PHY2"));
    CollisionShape::for_model(&parsed, phy2, 0)
}

impl Drop for Loader {
    fn drop(&mut self) {
        // Closing the request channel ends the thread's loop.
        self.requests = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// How much of the world to keep loaded and drawn.
#[derive(Clone, Copy, Debug)]
pub struct WorldSettings {
    /// Full-detail terrain within this many metres.
    pub detail_radius: f32,
    /// Placed models within this many metres.
    pub object_distance: f32,
    /// Bytes uploaded to the GPU per frame at most (at least one load
    /// always goes through).
    pub upload_budget: usize,
    /// Requests the loader works on at once; fewer keeps priorities fresh.
    pub in_flight: usize,
    /// Decoded bytes the loader works on at once, at most (the 360's byte
    /// budget, `+0x4C350`; this value is invented,
    /// [`crate::read_order::Caps`]).
    pub read_bytes: u64,
    /// The order reads start in ([`ReadOrderKind`]).
    pub read_order: ReadOrderKind,
    /// Sea surface height. The game's water vertex shaders place the sea
    /// at -36 m (a constant in every one of them), where the layers' water
    /// mines and boats float too.
    pub sea_level: f32,
    /// Grass and other ground scatter within this many metres (each clump
    /// mesh also stops at its own fade distance).
    pub scatter_distance: f32,
    /// Props placed by name (rocks, plants, fences, sandbags: tens of
    /// thousands) within this many metres at most; each is also drawn no
    /// further than [`PROP_SIZES`] times its size.
    pub prop_distance: f32,
}

/// The order streaming reads start in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadOrderKind {
    /// The blocks' authored priority first (the 360's), then nearest
    /// first (the port's; invented). The default: the 360's own tie,
    /// forward through the archive, made her surroundings the last of
    /// ~400 reads with the port's wanted set (`streamorder`; which code
    /// asks for what, and how far out, is not traced).
    Priority,
    /// The 360's whole rule ([`crate::read_order`]): priority, then
    /// forward through the archive (`M2_STREAM_ORDER=archive`).
    Archive,
    /// The port's before: nearest first only (`M2_STREAM_ORDER=nearest`).
    Nearest,
}

impl ReadOrderKind {
    /// From `M2_STREAM_ORDER` (`archive`, `nearest`); else
    /// [`Self::Priority`].
    pub fn from_env() -> Self {
        match std::env::var("M2_STREAM_ORDER").map(|v| v.to_ascii_lowercase()) {
            Ok(v) if v == "nearest" => Self::Nearest,
            Ok(v) if v == "archive" => Self::Archive,
            _ => Self::Priority,
        }
    }
}

/// What [`World::update`] asks the loader for at `eye` with nothing yet
/// loaded: the full-detail cells within the detail radius, their scatter
/// within its distance, and the models of the placed objects within
/// their reach, each with its distance (the scatter's 50 m later, as
/// there). For measuring the read order offline.
pub fn first_requests(
    index: &WorldIndex,
    settings: &WorldSettings,
    eye: Vec3,
) -> Vec<(f32, Request)> {
    let mut out: Vec<(f32, Request)> = index
        .cells_near(eye.x, eye.z, settings.detail_radius)
        .into_iter()
        .map(|(h, c)| (world::square_distance(c, eye.x, eye.z), Request::Cell(h)))
        .collect();
    out.extend(
        index
            .cells_near(eye.x, eye.z, settings.scatter_distance)
            .into_iter()
            .map(|(h, c)| {
                (
                    world::square_distance(c, eye.x, eye.z) + 50.0,
                    Request::Scatter(h),
                )
            }),
    );
    out.extend(index.objects.iter().filter_map(|o| {
        let d = o.position.distance(eye);
        (d <= settings.reach_limit(o)).then_some((d, Request::Model(o.model)))
    }));
    out
}

/// Seconds between the streaming reads' log lines.
const READ_LOG_EVERY: f32 = 5.0;

/// A prop placed by name is drawn within this many times its size, so a
/// 2 m rock stops at 160 m and a 10 m fence at 800 m.
pub const PROP_SIZES: f32 = 80.0;

/// How far a prop with `bounds` is drawn, at most `limit`.
fn draw_reach(bounds: (Vec3, Vec3), limit: f32) -> f32 {
    ((bounds.1 - bounds.0).length() * PROP_SIZES).min(limit)
}

impl WorldSettings {
    /// How far placed object `o` may be drawn, before its model's size is
    /// known.
    fn reach_limit(&self, o: &ObjectPlacement) -> f32 {
        match (o.fade, o.named) {
            (Some(fade), _) => fade,
            (None, true) => self.prop_distance,
            (None, false) => self.object_distance,
        }
    }

    /// How far placed object `o` is drawn, its model's box being `bounds`.
    /// A tree stops at its species' fade distance (150-250 m), not by its
    /// size; beyond it, out to the prop distance, its species' far
    /// stand-in draws instead ([FarTreeGpu]).
    fn reach(&self, o: &ObjectPlacement, bounds: (Vec3, Vec3)) -> f32 {
        match (o.fade, o.named) {
            (Some(fade), _) => fade,
            (None, true) => draw_reach(bounds, self.prop_distance),
            (None, false) => self.object_distance,
        }
    }
}

impl Default for WorldSettings {
    fn default() -> Self {
        Self {
            // Models reach past the full-detail ground, so the skyline
            // (towers, bridges, pylons) stays in view.
            detail_radius: 1000.0,
            object_distance: 2000.0,
            upload_budget: 24 << 20,
            in_flight: 6,
            read_bytes: crate::read_order::Caps::default().bytes,
            read_order: ReadOrderKind::from_env(),
            sea_level: -36.0,
            scatter_distance: 150.0,
            prop_distance: 800.0,
        }
    }
}

#[derive(Debug)]
struct TerrainGpu {
    vertex_buffer: VertexBufferHandle,
    index_buffer: IndexBufferHandle,
    /// First index, index count, material, and whether it blends.
    ranges: Vec<(u32, u32, MaterialId, bool)>,
    origin: Vec3,
    /// The materials it holds, one hold each, given back when it goes
    /// ([`World::free_terrain`]).
    held: Vec<MaterialId>,
    /// The level a cell's road shading maps are held at.
    level: CellLevel,
}

/// The quality level of a terrain cell, and the textures it holds at it.
///
/// On the 360 each of a cell's 16 patches is an object of its own
/// (`TerrainObject_Create` 0x82402200) with a quality band by the distance
/// to its bounding sphere's centre (`Hib_GetBounds` 0x82278A50,
/// `HibGrid_TestCellSlots` 0x8285B030). Each asks for the cell at level
/// 4 - band (`ObjModel_SetLevelTree` 0x8226D6B0), the cell is kept at the
/// finest (`Res_AddLevelRef` 0x82847D98), and its materials' textures follow
/// it (`ResParts_SetLevel` 0x8256E970).
///
/// Ours: only the specular and normal maps of roads and pavements follow
/// it. The 360 lowers the cell's other textures too; ours stay whole.
#[derive(Debug, Default)]
struct CellLevel {
    /// Each patch's sphere in the world (centre, radius) and its band.
    patches: Vec<(Vec3, f32, u8)>,
    quality: QualityDistances,
    textures: Vec<u32>,
    /// What they are held at; `None` before the first [`Self::update`].
    held: Option<u8>,
}

impl CellLevel {
    fn of(mesh: &TerrainMesh) -> Self {
        Self {
            patches: (mesh.patches.iter())
                .map(|&(c, r)| (mesh.origin + c, r, 0))
                .collect(),
            quality: mesh.quality,
            textures: mesh.textures_by_use().1,
            held: None,
        }
    }

    /// Holds its textures at the level for a player at `eye`.
    fn update(&mut self, materials: &mut MaterialCache, eye: Vec3) {
        if self.textures.is_empty() {
            return;
        }
        let mut finest = 1;
        for (centre, radius, band) in &mut self.patches {
            let to = *centre - eye;
            let flat = to.with_y(0.0).length();
            // Awake while it is loaded: the 360's terrain wakes within
            // 10,000 m (`HibGrid_InsertObject` 0x82279920).
            let next = quality_band(
                *band,
                flat,
                to.length(),
                f32::INFINITY,
                *radius,
                self.quality,
            );
            *band = next;
            finest = finest.max(next);
        }
        let level = quality_level(finest).unwrap_or(3);
        if self.held != Some(level) {
            materials.hold_levels(&self.textures, level);
            self.let_go(materials);
            self.held = Some(level);
        }
    }

    /// Gives back its hold.
    fn let_go(&mut self, materials: &mut MaterialCache) {
        if let Some(level) = self.held.take() {
            materials.drop_levels(&self.textures, level);
        }
    }
}

#[derive(Debug)]
struct ClumpGpu {
    vertex_buffer: VertexBufferHandle,
    index_buffer: IndexBufferHandle,
    count: u32,
    material: MaterialId,
    translucent: bool,
    /// Its material is a cut-out: grass, a bush.
    cut_out: bool,
    /// How it goes with view depth ([`scatter::ClumpMesh::depth_fade`]).
    fade: Option<DepthFade>,
    /// What an opaque mesh's instances are drawn with where they fade:
    /// blended. A cut-out's `material` thins out by itself.
    fading: Option<MaterialId>,
    /// The mesh's box, in its own space, for the log of foliage close by
    /// ([`World::close_foliage`]).
    size: (Vec3, Vec3),
    instances: Vec<Mat4>,
    /// A sphere round the places of each [`CLUMP_RUN`] instances in turn:
    /// centre, radius.
    bounds: Vec<(Vec3, f32)>,
}

/// Where a tree's stand-in starts to show, as a share of its fade
/// distance: from there to the fade distance it fades in, whole beyond.
/// From the 360 code: `Trees_CellFade` (0x821EF2C0) draws a tree's
/// billboard where (d - start) / (fade - start) is above 0 (0x820baf14),
/// with that, at most 1 (0x820baee8), as its opacity, and the start is
/// the fade times 0.75 (0x820caf1c, in `Trees_UpdateVisible` 0x821F0938).
pub const STAND_IN_FROM: f32 = 0.75;
/// How a tree's fade distance grows each frame after its model comes in,
/// from [`STAND_IN_FROM`] times the eye's distance from that tree then, up
/// to its species' own: 360 code, `Trees_UpdateVisible` (0x821F0938, 1.01
/// at 0x820f96dc), once a frame. Its records are one a tree, not one a cell
/// of trees: `0x821EFF60` makes one with the tree's own object, and the
/// distance is to that object's place. So any tree swaps its stand-in for
/// its model 29 frames after the model comes in, however near it is.
pub const TREE_FADE_GROWTH: f32 = 1.01;

/// A tree's stand-in's opacity at `d` metres, its fade distance being
/// `fade`; 0 draws none.
pub fn stand_in_opacity(d: f32, fade: f32) -> f32 {
    let start = fade * STAND_IN_FROM;
    if fade <= start {
        return 1.0;
    }
    ((d - start) / (fade - start)).clamp(0.0, 1.0)
}

/// A tree's fade distance when its model comes in with the tree `d` metres
/// from the eye ([`TREE_FADE_GROWTH`]).
pub fn tree_fade_start(d: f32) -> f32 {
    d * STAND_IN_FROM
}

/// A tree's fade distance a frame after `fade`, at most `most`.
pub fn tree_fade_grown(fade: f32, most: f32) -> f32 {
    (fade * TREE_FADE_GROWTH).min(most)
}

/// A species' far stand-in on the GPU ([`world::FarTree`]): its parts,
/// then its cap, in one buffer.
#[derive(Debug)]
struct FarTreeGpu {
    vertex_buffer: VertexBufferHandle,
    index_buffer: IndexBufferHandle,
    /// First index, index count, material, whether it blends: the parts,
    /// then the cap if it has one.
    ranges: Vec<(u32, u32, MaterialId, bool)>,
    /// Height of the parts' middle, and the radius that holds them, for
    /// culling.
    middle: f32,
    radius: f32,
    /// How far its parts and cap reach to a side, and up or down from the
    /// middle.
    half: (f32, f32),
}

impl FarTreeGpu {
    /// Uploads `tree`, reading its materials' textures from `source`.
    fn upload<R: std::io::Read + std::io::Seek>(
        backend: &mut dyn RenderBackend,
        materials: &mut MaterialCache,
        source: &mut crate::AssetSource<R>,
        tree: &world::FarTree,
    ) -> Result<Option<Self>, BackendError> {
        let cap = tree.cap.as_ref().filter(|c| !c.1.is_empty());
        for m in std::iter::once(&tree.material).chain(cap.map(|c| &c.2)) {
            for (t, linear) in crate::model::material_textures(m) {
                if materials.has_texture(t) {
                    continue;
                }
                let texture = match source.texture(t, TextureLimits::default().models) {
                    Ok(mut t) => {
                        t.linear = linear;
                        Some(t)
                    }
                    Err(e) => {
                        eprintln!("texture {t:08x}: {e}");
                        None
                    }
                };
                materials.add_texture(backend, t, texture.as_ref())?;
            }
        }
        let mut vertices: Vec<u8> = Vec::new();
        let mut indices: Vec<u32> = Vec::new();
        let vertex = |vertices: &mut Vec<u8>, p: [f32; 3], n: [f32; 3], uv: [f32; 2]| {
            for f in p.into_iter().chain(n).chain(uv) {
                vertices.extend(f.to_le_bytes());
            }
        };
        // Both windings: a part always faces the eye, and the cap is seen
        // from above and below.
        let both = |indices: &mut Vec<u32>, t: [u32; 3]| {
            indices.extend(t);
            indices.extend([t[0], t[2], t[1]]);
        };
        // Parts: upright in x, y, facing +z, which turns to the eye.
        let (mut lo, mut hi, mut reach) = (f32::MAX, f32::MIN, 0.0f32);
        for (k, &([x0, y0, x1, y1], [u0, v0, u1, v1])) in tree.parts.iter().enumerate() {
            if !(x0 < x1 && y0 < y1) {
                continue;
            }
            let z = [0.0, 0.0, 1.0];
            vertex(&mut vertices, [x0, y0, 0.0], z, [u0, v0]);
            vertex(&mut vertices, [x1, y0, 0.0], z, [u1, v0]);
            vertex(&mut vertices, [x1, y1, 0.0], z, [u1, v1]);
            vertex(&mut vertices, [x0, y1, 0.0], z, [u0, v1]);
            let b = 4 * k as u32;
            both(&mut indices, [b, b + 1, b + 2]);
            both(&mut indices, [b, b + 2, b + 3]);
            (lo, hi) = (lo.min(y0), hi.max(y1));
            reach = reach.max(x0.abs()).max(x1.abs());
        }
        if indices.is_empty() {
            return Ok(None);
        }
        let material = materials.material(backend, &tree.material)?;
        let mut ranges = vec![(
            0,
            indices.len() as u32,
            material,
            materials.is_translucent(material),
        )];
        if let Some((cap_vertices, cap_indices, cap_material)) = cap {
            let first = (vertices.len() / world::SIMPLE_STRIDE) as u32;
            let n = cap_vertices.len() as u32;
            let start = indices.len() as u32;
            for v in cap_vertices {
                vertex(&mut vertices, v.position, [0.0, 1.0, 0.0], v.uv);
                (lo, hi) = (lo.min(v.position[1]), hi.max(v.position[1]));
                reach = reach.max(v.position[0].hypot(v.position[2]));
            }
            for t in cap_indices.chunks_exact(3) {
                if t.iter().all(|&i| u32::from(i) < n) {
                    both(&mut indices, [0, 1, 2].map(|k| first + u32::from(t[k])));
                }
            }
            let material = materials.material(backend, cap_material)?;
            ranges.push((
                start,
                indices.len() as u32 - start,
                material,
                materials.is_translucent(material),
            ));
        }
        let vertex_buffer = backend.create_vertex_buffer(
            &VertexBufferDesc {
                layout: world::simple_layout(),
                vertex_count: (vertices.len() / world::SIMPLE_STRIDE) as u32,
                usage: BufferUsage::Static,
            },
            Some(&vertices),
        )?;
        let index_buffer = backend.create_index_buffer(
            &IndexBufferDesc {
                format: IndexFormat::U32,
                index_count: indices.len() as u32,
                usage: BufferUsage::Static,
            },
            Some(
                &indices
                    .iter()
                    .flat_map(|i| i.to_le_bytes())
                    .collect::<Vec<u8>>(),
            ),
        )?;
        Ok(Some(Self {
            vertex_buffer,
            index_buffer,
            ranges,
            middle: (lo + hi) / 2.0,
            radius: reach.hypot((hi - lo) / 2.0),
            half: (reach, (hi - lo) / 2.0),
        }))
    }
}

#[derive(Debug)]
enum Slot<T> {
    Loading,
    Ready(T),
    Failed,
}

/// Metres per repeat of the detail texture on low-resolution tiles, which
/// have no `TerrainFade`. Invented; cells take their own
/// ([`world::TerrainFade::tiling`]).
const DETAIL_TILE: f32 = 6.0;

/// Grid cell size for finding placed models near the camera.
const BUCKET: f32 = 200.0;

fn bucket(x: f32, z: f32) -> (i32, i32) {
    ((x / BUCKET).floor() as i32, (z / BUCKET).floor() as i32)
}

/// Load and draw counts, for the HUD and logs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorldStats {
    pub tiles: usize,
    pub cells: usize,
    pub models: usize,
    pub objects_drawn: usize,
    /// Scatter instances loaded, and drawn last frame.
    pub scatter_loaded: usize,
    pub scatter_drawn: usize,
    /// Trees drawn as their far stand-ins last frame.
    pub far_trees_drawn: usize,
    pub pending: usize,
    pub failed: usize,
}

/// The streamed island.
#[derive(Debug)]
pub struct World {
    /// Leave the ground's cut-out clumps (grass, bushes) out of the
    /// picture, for a check that compares it with and without them.
    pub hide_grass: bool,
    /// Whether the island's placed objects that come loose whole are put
    /// up as sleeping bodies of their own (gap P7; on unless turned off),
    /// as the 360's props are
    /// (a prop's physics object is made with its bodies: 0x821831B0,
    /// 0x8216A290), instead of fixed collision until knocked.
    pub bodies_on: bool,
    /// Those that are ([`bodies_on`](Self::bodies_on)): their bodies are
    /// their [`knocked`](Self::knocked) pieces.
    as_body: std::collections::BTreeSet<usize>,
    /// Placed objects whose models came in this update that are to be put
    /// up as bodies of their own, made at the update's end in object
    /// order ([`raise_bodies`](Self::raise_bodies)).
    to_raise: Vec<usize>,
    /// Each model asked for, by the order it was asked in, and the next
    /// one to be taken in: models are taken in the order they were asked
    /// for, not the order the loader threads finish them, so what is made
    /// of them (bodies, and their physics handles) comes in the same order
    /// every run (q764: the body order differed run to run).
    model_asked: HashMap<u32, u64>,
    models_asked: u64,
    next_model: u64,
    /// Models in from the loader before an earlier-asked one.
    held_models: Vec<Loaded>,
    pub index: Arc<WorldIndex>,
    /// The bytes the index took as it was built, for the memory log.
    index_bytes: u64,
    pub settings: WorldSettings,
    loader: Loader,
    pending: Vec<Loaded>,
    in_flight: HashSet<Request>,
    /// Each archive asset's read key ([`crate::read_order::keys`]).
    read_keys: HashMap<(u32, u32), crate::read_order::ReadKey>,
    read_order: crate::read_order::ReadOrder,
    /// The decoded bytes of each read in flight.
    flight_bytes: HashMap<Request, u64>,
    /// Reads started since the last log line, by priority 0-3 and other;
    /// and when that line was.
    reads_started: [usize; 5],
    /// Each model's quality band (1 to 4), the finest any of its objects
    /// in range is in ([`crate::read_order::band`]): the level the 360
    /// would hold it at. The port's loaders read only the base entries,
    /// so it is counted, not read.
    model_band: FastMap<u32, u8>,
    /// The models the last scan of the placed objects wanted and had not
    /// loaded, with their distances; where the eye was then, and the
    /// updates left until the next ([`MODEL_SCAN_EVERY`]).
    model_wanted: Vec<(f32, u32)>,
    scanned_at: Option<Vec3>,
    scan_wait: u32,
    reads_total: usize,
    reads_logged: std::time::Instant,
    tiles: HashMap<u32, Slot<TerrainGpu>>,
    cells: HashMap<u32, Slot<TerrainGpu>>,
    models: FastMap<u32, Slot<GpuModel>>,
    /// When each loaded model last had a placed object near enough to
    /// keep it ([`MODEL_KEEP_MARGIN`]); one left out longer than
    /// [`MODEL_KEEP_FOR`] is freed with what only it uses.
    model_seen: FastMap<u32, std::time::Instant>,
    /// Models whose objects' collision is already in the world: loaded
    /// again after being freed, it is not added again.
    collided: HashSet<u32>,
    scatter: HashMap<u32, Slot<Vec<ClumpGpu>>>,
    /// Each tree species' far stand-in, by species.
    far_trees: Vec<Option<FarTreeGpu>>,
    /// The trees that went to their stand-ins last frame, in view or not,
    /// and each stand-in's opacity, by species.
    stood_in: Vec<Vec<(usize, f32)>>,
    /// The fade distance now of each tree whose model is in and which is
    /// within its species' own ([`TREE_FADE_GROWTH`]), by object.
    tree_fades: FastMap<usize, f32>,
    objects: FastMap<(i32, i32), Vec<usize>>,
    /// Placed objects by model hash.
    by_model: HashMap<u32, Vec<usize>>,
    /// Placed objects by the entity placing them, for the members of
    /// merged batches.
    by_entity: HashMap<u32, usize>,
    /// Ground materials by their textures and layer coordinates
    /// ([`ground_key`]).
    terrain_materials: HashMap<Vec<u32>, MaterialId>,
    sea: (VertexBufferHandle, IndexBufferHandle, MaterialId),
    /// The sea with the water heights' dry cells left out
    /// ([`sea_with_gaps`]), and its index count: drawn in place of the
    /// plane where the heights have such cells.
    sea_gaps: Option<(VertexBufferHandle, IndexBufferHandle, u32)>,
    /// The rivers, pools and lakes above the sea, from the game's water
    /// heights ([`inland_water`]), and their index count.
    inland: Option<(VertexBufferHandle, IndexBufferHandle, u32)>,
    /// The sky's cloud noise, if it loaded.
    pub cloud_noise: Option<m2_render::TextureHandle>,
    /// The sun flare's texture (`radial_flare`), as the game's post pass
    /// loads it (0x821BB010).
    pub sun_flare: Option<m2_render::TextureHandle>,
    /// The textures of the dark patches under people and vehicles, by
    /// hash, those that loaded ([`crate::blob_shadow`]).
    pub blob_textures: FastMap<u32, m2_render::TextureHandle>,
    /// The screen overlay's texture (`global_rain`), if it loaded.
    pub screen_rain: Option<m2_render::TextureHandle>,
    stats: WorldStats,
    /// Placed objects (index into the index's `objects`) blown up: drawn
    /// as their wrecks, or not at all without one.
    pub destroyed: HashSet<usize>,
    /// The models of placed objects that come loose when knocked, by hash.
    loose: HashMap<u32, Arc<Loose>>,
    /// Placed objects knocked loose: their pieces, in [`Loose`] order.
    knocked: FastMap<usize, Vec<DebrisId>>,
    /// Placed objects taken off the island ([`take`](Self::take)): what is
    /// left of them is drawn elsewhere (a building that came down).
    taken: FastSet<usize>,
    /// Placed objects whose standing collision was taken away
    /// ([`take_static`](Self::take_static)): destroyed, in nobody's way.
    felled: HashSet<usize>,
    /// Placed objects that are also a building of a merged batch, with
    /// the batch's placed object and the building's place in it: its
    /// collision there ([`StaticKey::Member`]) goes with its own.
    member_of: HashMap<usize, (usize, usize)>,
    /// The other way: each such building's placed object.
    member_object: HashMap<(usize, usize), usize>,
    /// Full-detail cells and placed models as static colliders. Step it
    /// each tick; colliders added by [`update`](Self::update) join scene
    /// queries on the next step.
    pub physics: Physics,
    /// When the foliage log last printed.
    foliage_logged: std::time::Instant,
    /// `M2_HIDE=<model>,<model>...`: placed models by these names aren't
    /// drawn, to find which model a stray shape on screen is.
    hidden: FastSet<u32>,
}

/// The foliage log's census of terrain cell `cell`'s blocks: each asset
/// type's count and bytes, and the models stored there that no layer
/// places.
fn log_census<R: std::io::Read + std::io::Seek>(
    source: &mut crate::assets::AssetSource<R>,
    index: &WorldIndex,
    cell: u32,
) {
    let assets = match source.census(cell) {
        Ok(a) => a,
        Err(e) => return eprintln!("foliage census {cell:08x}: {e}"),
    };
    let mut types: HashMap<u32, (usize, usize)> = HashMap::new();
    for &(t, _, len) in &assets {
        let e = types.entry(t).or_default();
        e.0 += 1;
        e.1 += len;
    }
    let mut types: Vec<_> = types.into_iter().collect();
    types.sort_unstable();
    let placed: HashSet<u32> = index
        .objects
        .iter()
        .chain(index.state_objects.values())
        .map(|o| o.model)
        .collect();
    let unplaced: Vec<u32> = assets
        .iter()
        .filter(|&&(t, n, _)| t == MODEL_TYPE && !placed.contains(&n) && n != cell)
        .map(|&(_, n, _)| n)
        .collect();
    eprintln!(
        "foliage census {cell:08x}: types (type, count, bytes) {:08x?}; {} models stored here that no layer places: {:08x?}",
        types,
        unplaced.len(),
        &unplaced[..unplaced.len().min(40)]
    );
}

/// `M2_LOG_FOLIAGE=on`: logs the scatter meshes as they load and, every
/// 5 seconds, the placed objects and unplaced names near the camera.
fn logging_foliage() -> bool {
    std::env::var("M2_LOG_FOLIAGE").as_deref() == Ok("on")
}

impl World {
    /// Indexes the island and starts the loader. Reading the layers takes a
    /// few seconds.
    pub fn open(
        install: &Install,
        backend: &mut dyn RenderBackend,
        materials: &mut MaterialCache,
        settings: WorldSettings,
    ) -> Result<Self, AssetError> {
        let mut source = install.open_world()?;
        let building = crate::memory::Building::start();
        let cached = source.cached_bytes();
        let index = Arc::new(WorldIndex::build(&mut source)?);
        // Less the blocks its reading left in the reader's cache.
        let read = source.cached_bytes().saturating_sub(cached) as u64;
        let index_bytes = building.kept().saturating_sub(read);
        let read_keys = crate::read_order::keys(source.archive().index());
        // The sea's shore foam, the one texture the game's water shader
        // takes.
        let foam = m2_assets::name_hash("global_seafoam01");
        match source.texture(foam, 512) {
            Ok(t) => materials.add_texture(backend, foam, Some(&t))?,
            Err(e) => eprintln!("sea foam texture {foam:08x}: {e}"),
        }
        // What every shiny surface mirrors, wherever it is: the game binds
        // this one cube for all its model draws (0x8256BBA8, sampler 13).
        let cube = m2_assets::name_hash("global_defaultcubemap");
        match source.cube(cube) {
            Ok((size, faces)) => {
                if let Err(e) = backend.set_reflection_map(size, &faces) {
                    eprintln!("reflection cube {cube:08x}: {e}");
                }
            }
            Err(e) => eprintln!("reflection cube {cube:08x}: {e}"),
        }
        // The noise the game's cloud shaders build the sky's clouds from.
        let noise = m2_assets::name_hash("cloud_noise");
        match source.texture(noise, 512) {
            Ok(mut t) => {
                t.linear = true;
                materials.add_texture(backend, noise, Some(&t))?;
            }
            Err(e) => eprintln!("cloud noise texture {noise:08x}: {e}"),
        }
        materials.pin(noise);
        let cloud_noise = materials.texture(noise).map(|(t, _)| t);
        // The sun flare's texture, which the game's post pass loads by
        // name (0x821BB010).
        let flare = m2_assets::name_hash("radial_flare");
        match source.texture(flare, 512) {
            Ok(t) => materials.add_texture(backend, flare, Some(&t))?,
            Err(e) => eprintln!("sun flare texture {flare:08x}: {e}"),
        }
        materials.pin(flare);
        let sun_flare = materials.texture(flare).map(|(t, _)| t);
        // The screen overlay's texture, which the game's rain object
        // starts with (0x821BF458) and every record names: sampled as
        // stored, like the game's shader.
        let rain = m2_assets::name_hash("global_rain");
        match source.texture(rain, 512) {
            Ok(mut t) => {
                t.linear = true;
                materials.add_texture(backend, rain, Some(&t))?;
            }
            Err(e) => eprintln!("screen overlay texture {rain:08x}: {e}"),
        }
        materials.pin(rain);
        let screen_rain = materials.texture(rain).map(|(t, _)| t);
        // The dark patches under people and vehicles: ten small textures in
        // the game's data, sampled as stored, like the game's shader.
        let mut blob_textures = FastMap::default();
        let blobs = &index.template_db;
        for hash in blobs
            .blob_shadows
            .values()
            .chain(&blobs.person_blob)
            .map(|b| b.texture)
            .collect::<std::collections::BTreeSet<_>>()
        {
            match source.texture(hash, 512) {
                Ok(mut t) => {
                    t.linear = true;
                    materials.add_texture(backend, hash, Some(&t))?;
                }
                Err(e) => eprintln!("blob shadow texture {hash:08x}: {e}"),
            }
            materials.pin(hash);
            if let Some((t, _)) = materials.texture(hash) {
                blob_textures.insert(hash, t);
            }
        }
        // The trees' far stand-ins, ready from the start: few, and small.
        let mut far_trees = Vec::with_capacity(index.far_trees.len());
        for tree in &index.far_trees {
            far_trees.push(match tree {
                Some(t) => FarTreeGpu::upload(backend, materials, &mut source, t)?,
                None => None,
            });
        }
        let heights = water_heights(&mut source);
        let inland = inland_water(backend, heights.as_ref(), settings.sea_level)?;
        let ragdoll = human_ragdoll(&mut source);
        drop(source);
        let loader = Loader::spawn(install, index.clone(), TextureLimits::default())?;
        materials.pin(foam);
        let foam = materials.texture(foam).map(|(t, _)| t);
        let sea = sea_plane(backend, materials, settings.sea_level, foam)?;
        let sea_gaps = sea_gaps(backend, heights.as_ref(), settings.sea_level)?;
        let mut world = Self {
            read_keys,
            far_trees,
            sea_gaps,
            inland,
            cloud_noise,
            sun_flare,
            screen_rain,
            blob_textures,
            ..Self::of(index, index_bytes, settings, loader, sea)
        };
        // People keep out of the deep water the heights give (pools,
        // rivers), as out of the sea's.
        if let Some(h) = heights {
            world.physics.set_inland(std::sync::Arc::new(h));
        }
        // Everyone goes limp on the game's own ragdoll.
        if let Some(r) = ragdoll {
            world.physics.set_human_ragdoll(std::sync::Arc::new(r));
        }
        // Every tile, so the whole island shows from the start.
        let mut tiles: Vec<u32> = world.index.tiles.keys().copied().collect();
        tiles.sort_unstable();
        for t in tiles {
            world.tiles.insert(t, Slot::Loading);
            world.loader.request(Request::Tile(t));
        }
        Ok(world)
    }

    /// The island of `index`, which took `index_bytes` as it was built, with
    /// nothing loaded yet.
    fn of(
        index: Arc<WorldIndex>,
        index_bytes: u64,
        settings: WorldSettings,
        loader: Loader,
        sea: (VertexBufferHandle, IndexBufferHandle, MaterialId),
    ) -> Self {
        let mut objects: FastMap<(i32, i32), Vec<usize>> = FastMap::default();
        let mut by_model: HashMap<u32, Vec<usize>> = HashMap::new();
        let mut by_entity: HashMap<u32, usize> = HashMap::new();
        for (i, o) in index.objects.iter().enumerate() {
            by_entity.insert(o.entity, i);
            objects
                .entry(bucket(o.position.x, o.position.z))
                .or_default()
                .push(i);
            by_model.entry(o.model).or_default().push(i);
        }
        let mut physics = Physics::new();
        // A point's height is not taken from the water alone over a cell
        // still to come in.
        physics.set_terrain_cells(index.cells.iter().map(|(&h, &c)| (h, c)));
        Self {
            index,
            settings,
            loader,
            pending: Vec::new(),
            in_flight: HashSet::new(),
            read_keys: HashMap::new(),
            read_order: crate::read_order::ReadOrder::default(),
            flight_bytes: HashMap::new(),
            reads_started: [0; 5],
            model_band: FastMap::default(),
            model_wanted: Vec::new(),
            scanned_at: None,
            scan_wait: 0,
            reads_total: 0,
            reads_logged: std::time::Instant::now(),
            tiles: HashMap::new(),
            cells: HashMap::new(),
            models: FastMap::default(),
            model_seen: FastMap::default(),
            collided: HashSet::new(),
            scatter: HashMap::new(),
            far_trees: Vec::new(),
            stood_in: Vec::new(),
            tree_fades: FastMap::default(),
            index_bytes,
            objects,
            by_model,
            by_entity,
            terrain_materials: HashMap::new(),
            sea,
            sea_gaps: None,
            inland: None,
            cloud_noise: None,
            sun_flare: None,
            blob_textures: FastMap::default(),
            screen_rain: None,
            hide_grass: false,
            stats: WorldStats::default(),
            destroyed: HashSet::new(),
            loose: HashMap::new(),
            knocked: FastMap::default(),
            bodies_on: true,
            as_body: std::collections::BTreeSet::new(),
            to_raise: Vec::new(),
            model_asked: HashMap::new(),
            models_asked: 0,
            next_model: 0,
            held_models: Vec::new(),
            taken: FastSet::default(),
            felled: HashSet::new(),
            member_of: HashMap::new(),
            member_object: HashMap::new(),
            physics,
            foliage_logged: std::time::Instant::now(),
            hidden: std::env::var("M2_HIDE")
                .unwrap_or_default()
                .split(',')
                .filter(|n| !n.is_empty())
                .map(m2_assets::name_hash)
                .collect(),
        }
    }

    /// A world of `index` with no game files behind it (nothing it asks
    /// for loads), for other crates' tests.
    #[doc(hidden)]
    pub fn by_hand(index: WorldIndex) -> Result<Self, AssetError> {
        let mut backend = m2_render::NullBackend::default();
        let settings = WorldSettings::default();
        let mut materials = MaterialCache::new();
        let sea = sea_plane(&mut backend, &mut materials, settings.sea_level, None)?;
        let loader = Loader {
            sent_textures: Arc::default(),
            requests: None,
            results: channel().1,
            thread: None,
        };
        Ok(Self::of(Arc::new(index), 0, settings, loader, sea))
    }

    /// Placed objects of model `model` come loose as `loose`, in a world
    /// made [`by_hand`](Self::by_hand).
    pub fn loose_by_hand(&mut self, model: u32, loose: Loose) {
        self.loose.insert(model, Arc::new(loose));
    }

    /// What the island holds besides its physics, for the memory log
    /// ([`crate::memory`]).
    pub fn memory(&self, seen: &mut Seen) -> Vec<Held> {
        let waiting = || self.pending.iter().chain(&self.held_models);
        let loose = self.loose.values().map(|l| l.memory(seen)).sum();
        let models = self.gpu_models().map(|m| m.memory(seen)).sum();
        let cell = |s: &Slot<TerrainGpu>| match s {
            Slot::Ready(t) => {
                vec(&t.ranges) + vec(&t.held) + vec(&t.level.patches) + vec(&t.level.textures)
            }
            Slot::Loading | Slot::Failed => 0,
        };
        let ground = self.cells.values().chain(self.tiles.values());
        let ground = ground.map(cell).sum::<u64>() + map(&self.cells) + map(&self.tiles);
        let clumps = |s: &Slot<Vec<ClumpGpu>>| match s {
            Slot::Ready(c) => {
                let own = c.iter().map(|c| vec(&c.instances) + vec(&c.bounds));
                vec(c) + own.sum::<u64>()
            }
            Slot::Loading | Slot::Failed => 0,
        };
        let scatter = self.scatter.values().map(clumps).sum::<u64>() + map(&self.scatter);
        let tables = map(&self.objects)
            + self.objects.values().map(vec).sum::<u64>()
            + map(&self.by_model)
            + self.by_model.values().map(vec).sum::<u64>()
            + map(&self.by_entity)
            + map(&self.read_keys)
            + map(&self.member_of)
            + map(&self.member_object)
            + map(&self.tree_fades);
        vec![
            Held::new(
                "read, not yet uploaded",
                waiting().count(),
                waiting().map(|l| l.size() as u64).sum(),
            ),
            // Not its bytes now: what the reads will come to.
            Held::new("reads asked for", self.in_flight.len(), 0),
            Held::new("models that come loose", self.loose.len(), loose),
            Held::new("models up", self.gpu_models().count(), models),
            Held::new(
                "ground cells and tiles",
                self.cells.len() + self.tiles.len(),
                ground,
            ),
            Held::new("scatter cells", self.scatter.len(), scatter),
            Held::new("world index", self.index.objects.len(), self.index_bytes),
            Held::new("tables of placed objects", self.by_entity.len(), tables),
        ]
    }

    pub fn stats(&self) -> WorldStats {
        self.stats
    }

    /// The island's placed objects' models on the GPU.
    pub fn gpu_models(&self) -> impl Iterator<Item = &GpuModel> {
        self.models.values().filter_map(|s| match s {
            Slot::Ready(m) => Some(m),
            Slot::Loading | Slot::Failed => None,
        })
    }

    /// The mass to shift (kg) to knock placed object `i` loose; `None`
    /// unless its model comes loose ([`Loose`]) and it stands (with
    /// standing collision or not: a crate whose every shape is on its
    /// one moving body has none, and vehicles must still shove it).
    pub fn loose_mass(&self, i: usize) -> Option<f32> {
        if self.knocked.contains_key(&i) || self.taken.contains(&i) || self.destroyed.contains(&i) {
            return None;
        }
        self.loose
            .get(&self.index.objects.get(i)?.model)
            .map(|l| l.mass)
    }

    /// Knocks placed object `i` loose: its standing collision goes and its
    /// pieces fly off at `velocity` (m/s), turning at `spin` (radians a
    /// second about each axis). False unless it came loose.
    pub fn knock(&mut self, i: usize, velocity: Vec3, spin: Vec3) -> bool {
        if self.loose_mass(i).is_none() {
            return false;
        }
        let o = &self.index.objects[i];
        let Some(loose) = self.loose.get(&o.model).cloned() else {
            return false;
        };
        let placed = Mat4::from_rotation_translation(o.rotation, o.position);
        self.remove_object_static(i);
        let pieces = loose
            .pieces
            .iter()
            .zip(loose.starts(placed))
            .map(|(piece, at)| self.physics.add_debris(piece, at, velocity, spin))
            .collect::<Vec<_>>();
        let template = self.index.objects[i].template;
        self.scale_gravity(&pieces, template);
        self.physics.group_debris(&pieces, placed);
        self.knocked.insert(i, pieces);
        true
    }

    /// Gives placed object bodies `pieces` their template's gravity scale
    /// ([`crate::physics::Physics::set_debris_gravity`]) and, for a fake
    /// physics prop, its give ([`crate::physics::Physics::set_debris_fake`]).
    fn scale_gravity(&mut self, pieces: &[crate::physics::DebrisId], template: u32) {
        if let Some(&g) = self.index.template_db.gravity_scales.get(&template) {
            for &d in pieces {
                self.physics.set_debris_gravity(d, g);
            }
        }
        // A fake physics prop gives way to real bodies
        // ([`crate::physics::Physics::set_debris_fake`]).
        if self
            .index
            .template_db
            .fake_masses
            .get(&template)
            .is_some_and(|f| f.fake)
        {
            for &d in pieces {
                self.physics.set_debris_fake(d);
            }
        }
    }

    /// The `_PropPhysics` of the first placed object of model `model`
    /// whose template has one.
    fn physics_prop(&self, model: u32) -> Option<crate::durability::PropPhysics> {
        let db = &self.index.template_db;
        self.by_model.get(&model)?.iter().find_map(|&i| {
            db.prop_physics
                .get(&self.index.objects[i].template)
                .copied()
        })
    }

    /// Whether placed object `i` was knocked loose (`None` if not):
    /// broken into its pieces, its model's [`Loose::breaks`], or gone as
    /// one.
    pub fn knocked_loose(&self, i: usize) -> Option<bool> {
        let o = self.index.objects.get(i)?;
        // A body of its own from the start was knocked by nothing.
        (self.knocked.contains_key(&i) && !self.as_body.contains(&i))
            .then(|| self.loose.get(&o.model).is_some_and(|l| l.breaks))
    }

    /// Turns [`bodies_on`](Self::bodies_on) on: those already standing
    /// as fixed collision that come loose whole are put up as sleeping
    /// bodies of their own where they stand (those to come are as their
    /// models load). Returns how many.
    pub fn make_bodies(&mut self) -> usize {
        self.bodies_on = true;
        let models = self
            .loose
            .iter()
            .filter(|(_, l)| !l.breaks && !l.pieces.is_empty())
            .map(|(h, _)| h);
        let standing: Vec<usize> = in_object_order(models, &self.by_model)
            .into_iter()
            .filter(|&i| self.physics.has_static(StaticKey::Object(i)))
            .collect();
        self.raise_bodies(standing)
    }

    /// Puts placed objects `objects` up as sleeping bodies of their own
    /// where they stand, in the order given, their fixed collision (if
    /// up) taken down: those not taken, destroyed or knocked loose whose
    /// model comes loose whole. Returns how many.
    ///
    /// Port infrastructure, not the game's behaviour: the bodies are made
    /// in object order so that their physics handles, and with them the
    /// solver's order, are the same in every run from the same start
    /// (the standing ones' order came from a `HashMap`'s per-process seed,
    /// and those streamed in from the loader threads' timing: q740f and
    /// q740g, the same start, shoved a prop 0.0 and 1.0 m).
    fn raise_bodies(&mut self, objects: impl IntoIterator<Item = usize>) -> usize {
        let mut made = 0;
        for i in objects {
            if self.taken.contains(&i)
                || self.destroyed.contains(&i)
                || self.knocked.contains_key(&i)
            {
                continue;
            }
            let o = self.index.objects[i];
            let Some(l) = self
                .loose
                .get(&o.model)
                .filter(|l| !l.breaks && !l.pieces.is_empty())
                .cloned()
            else {
                continue;
            };
            let at = Mat4::from_rotation_translation(o.rotation, o.position);
            if self.physics.has_static(StaticKey::Object(i)) {
                self.remove_object_static(i);
            }
            let pieces: Vec<_> = l
                .pieces
                .iter()
                .zip(l.starts(at))
                .map(|(piece, start)| self.physics.add_prop_body(piece, start, true))
                .collect();
            self.scale_gravity(&pieces, o.template);
            self.physics.group_debris(&pieces, at);
            self.knocked.insert(i, pieces);
            self.as_body.insert(i);
            made += 1;
        }
        made
    }

    /// Takes placed object `i`, a body of its own, away: its bodies go and
    /// it is no longer drawn (the disposer took it, [`crate::disposer`]).
    pub fn dispose(&mut self, i: usize) {
        for d in self.knocked.remove(&i).into_iter().flatten() {
            self.physics.remove_debris(d);
        }
        self.as_body.remove(&i);
        self.taken.insert(i);
    }

    /// The placed objects that are bodies of their own from the start
    /// ([`bodies_on`](Self::bodies_on)): each object and its bodies.
    pub fn as_bodies(&self) -> impl Iterator<Item = (usize, &[DebrisId])> + '_ {
        self.as_body
            .iter()
            .filter_map(|i| Some((*i, self.knocked.get(i)?.as_slice())))
    }

    /// Placed objects standing that come loose with any of their model
    /// within `reach` metres of `at` (as far as its box's middle less
    /// half its size), with how far.
    pub fn loose_near(&self, at: Vec3, reach: f32) -> Vec<(usize, f32)> {
        self.near(at, reach)
            .into_iter()
            .filter(|&(i, _)| self.loose_mass(i).is_some())
            .collect()
    }

    /// Takes placed object `i` off the island: no longer drawn, in the
    /// way or knocked loose (what is left of it is drawn elsewhere).
    pub fn take(&mut self, i: usize) {
        if self.taken.insert(i) {
            self.remove_object_static(i);
        }
    }

    /// Takes placed object `i`'s standing collision away (it was
    /// destroyed; what is left of it is in nobody's way).
    pub fn take_static(&mut self, i: usize) {
        self.felled.insert(i);
        self.remove_object_static(i);
    }

    /// Placed object `i`'s standing collision, and its collision as a
    /// building of a merged batch if it is one (a shanty town's shack:
    /// broken, it would otherwise still stand in the batch's).
    fn remove_object_static(&mut self, i: usize) {
        self.physics.remove_static(StaticKey::Object(i));
        if let Some(&(batch, k)) = self.member_of.get(&i) {
            self.physics.remove_static(StaticKey::Member(batch, k));
        }
    }

    /// Placed object `i`'s collision as a building of a merged batch, if
    /// it is one.
    pub fn member_key(&self, i: usize) -> Option<StaticKey> {
        self.member_of
            .get(&i)
            .map(|&(batch, k)| StaticKey::Member(batch, k))
    }

    /// What `key` stands for as a placed object: a building of a merged
    /// batch that is placed by its own model too is that object; anything
    /// else is itself.
    pub fn as_object(&self, key: StaticKey) -> StaticKey {
        match key {
            StaticKey::Member(batch, k) => self
                .member_object
                .get(&(batch, k))
                .map_or(key, |&j| StaticKey::Object(j)),
            _ => key,
        }
    }

    /// Whether placed object `i` was [taken](Self::take).
    pub fn is_taken(&self, i: usize) -> bool {
        self.taken.contains(&i)
    }

    /// The placed objects that are loose bodies (knocked loose, or bodies
    /// of their own from the start), which [`near`](Self::near) leaves
    /// out, lying within `reach` metres of `at` now.
    pub fn knocked_near(&self, at: Vec3, reach: f32) -> Vec<usize> {
        knocked_within(&self.knocked, &self.physics, at, reach, |i| {
            self.object_model(i)
                .map_or(0.0, |m| (m.bounds.1 - m.bounds.0).length() * 0.5)
        })
    }

    /// Where placed object `i`'s first loose piece lies, if it has been
    /// knocked loose.
    pub fn knocked_at(&self, i: usize) -> Option<Vec3> {
        let id = *self.knocked.get(&i)?.first()?;
        self.physics.debris_place(id).map(|m| m.w_axis.truncate())
    }

    /// Where placed object `i` stands now: as authored, or, once a loose
    /// body in one piece, where that has taken it.
    pub fn object_place(&self, i: usize) -> Option<Mat4> {
        let o = self.index.objects.get(i)?;
        let moved = (|| {
            let body = *self.knocked.get(&i)?.first()?;
            let loose = self.loose.get(&o.model).filter(|l| !l.breaks)?;
            Some(self.physics.debris_place(body)? * loose.pieces.first()?.from_model)
        })();
        Some(moved.unwrap_or_else(|| Mat4::from_rotation_translation(o.rotation, o.position)))
    }

    /// Placed object `i`'s model, once loaded.
    /// The placed object entity `e` places, by index.
    pub fn object_of_entity(&self, e: u32) -> Option<usize> {
        self.by_entity.get(&e).copied()
    }

    /// Its placed objects' model `model` is in, as `gpu`, for other
    /// crates' tests.
    #[doc(hidden)]
    pub fn load_by_hand(&mut self, model: u32, gpu: GpuModel) {
        self.models.insert(model, Slot::Ready(gpu));
    }

    pub fn object_model(&self, i: usize) -> Option<&GpuModel> {
        match self.models.get(&self.index.objects.get(i)?.model) {
            Some(Slot::Ready(m)) => Some(m),
            _ => None,
        }
    }

    /// Placed objects loaded and standing (not knocked loose or taken)
    /// with any of their model within `reach` metres of `at` (as far as
    /// its box's middle less half its size), with how far.
    pub fn near(&self, at: Vec3, reach: f32) -> Vec<(usize, f32)> {
        let far = reach + BUCKET;
        let (b0, b1) = (
            bucket(at.x - far, at.z - far),
            bucket(at.x + far, at.z + far),
        );
        let mut out = Vec::new();
        for bx in b0.0..=b1.0 {
            for bz in b0.1..=b1.1 {
                for &i in self.objects.get(&(bx, bz)).map_or(&[][..], Vec::as_slice) {
                    let o = &self.index.objects[i];
                    let Some(Slot::Ready(m)) = self.models.get(&o.model) else {
                        continue;
                    };
                    if self.knocked.contains_key(&i) || self.taken.contains(&i) {
                        continue;
                    }
                    let (lo, hi) = m.bounds;
                    let centre = o.position + o.rotation * ((lo + hi) * 0.5);
                    let d = (centre.distance(at) - (hi - lo).length() * 0.5).max(0.0);
                    if d <= reach {
                        out.push((i, d));
                    }
                }
            }
        }
        out
    }

    /// What the island draws below its finest level close to `at`: its
    /// placed objects' models and textures, and its ground scatter's
    /// textures ([`crate::coarse_log`]).
    pub fn coarse_near(&self, materials: &MaterialCache, at: Vec3) -> Vec<Coarse> {
        let mut out = Vec::new();
        for (i, d) in self.near(at, coarse_log::CLOSE) {
            let o = &self.index.objects[i];
            let Some(m) = self.object_model(i) else {
                continue;
            };
            let destroyed = self.destroyed.contains(&i);
            if self.hidden.contains(&o.model) || destroyed && !m.has_wreck() {
                continue;
            }
            // A merged batch whose members all draw by their own models.
            if !m.tiny_members.is_empty()
                && (m.tiny_members.iter()).all(|e| {
                    (self.by_entity.get(e)).is_some_and(|&j| j != i && self.member_drawn(j, at))
                })
            {
                continue;
            }
            let owner = format!(
                "placed object {:08x}{} at [{:.0}, {:.0}] {d:.0} m off, read whole",
                o.entity,
                if destroyed { " (destroyed)" } else { "" },
                o.position.x,
                o.position.z
            );
            let template = self.index.template_db.names.get(&o.template);
            out.extend(coarse_log::of_model(
                &owner,
                template.map(String::as_str),
                m,
                materials,
            ));
        }
        // Those that are loose bodies, from the start or knocked loose,
        // where they lie, as `draw` has them.
        for i in self.knocked_near(at, coarse_log::CLOSE + BUCKET) {
            let o = &self.index.objects[i];
            let (Some(m), Some(loose), Some(pieces)) = (
                self.object_model(i),
                self.loose.get(&o.model),
                self.knocked.get(&i),
            ) else {
                continue;
            };
            let destroyed = self.destroyed.contains(&i);
            let places: Vec<Mat4> = (pieces.iter())
                .filter_map(|&d| self.physics.debris_place(d))
                .collect();
            if destroyed && !m.has_wreck() || places.len() != pieces.len() {
                continue;
            }
            let placed = Mat4::from_rotation_translation(o.rotation, o.position);
            let nearest = m.nearest_piece(
                at,
                placed,
                &loose.posed(placed, &places),
                m.hidden_as(loose.breaks || destroyed),
                loose.flying(),
            );
            let Some((d, lies)) = nearest.filter(|n| n.0 <= coarse_log::CLOSE) else {
                continue;
            };
            let owner = format!(
                "placed object {:08x} (a loose body{}) at [{:.0}, {:.0}] {d:.0} m off, read whole",
                o.entity,
                if destroyed { ", destroyed" } else { "" },
                lies.x,
                lies.z
            );
            let template = self.index.template_db.names.get(&o.template);
            out.extend(coarse_log::of_model(
                &owner,
                template.map(String::as_str),
                m,
                materials,
            ));
        }
        for (&cell, slot) in &self.scatter {
            let Slot::Ready(clumps) = slot else { continue };
            for c in clumps {
                if self.hide_grass && c.cut_out {
                    continue;
                }
                let runs = c.instances.chunks(CLUMP_RUN).zip(&c.bounds);
                let close = runs
                    .filter(|(_, (centre, r))| centre.distance(at) <= coarse_log::CLOSE + r)
                    .flat_map(|(run, _)| run)
                    .any(|m| m.w_axis.truncate().distance(at) <= coarse_log::CLOSE);
                if close {
                    out.extend(coarse_log::of_textures(
                        &format!("ground scatter of cell {cell:08x}"),
                        None,
                        materials.material_textures_held(c.material),
                        materials,
                    ));
                }
            }
        }
        out
    }

    /// Placed objects loaded and standing that a blast at `at` reaching
    /// `reach` metres hits, with how far each is from it
    /// ([`crate::durability::blast_distance`]).
    pub fn reached(&self, at: Vec3, reach: f32) -> Vec<(usize, f32)> {
        self.near(at, reach)
            .into_iter()
            .filter_map(|(i, _)| {
                let o = &self.index.objects[i];
                let (lo, hi) = self.object_model(i)?.bounds;
                let d = crate::durability::blast_distance(at, o.position, o.rotation, lo, hi);
                (d <= reach).then_some((i, d))
            })
            .collect()
    }

    /// How many loads (tiles, models, textures, scatter) are asked for
    /// and not yet taken in: 0 once streaming has settled here.
    pub fn loads_pending(&self) -> usize {
        self.in_flight.len() + self.pending.len()
    }

    /// How many placed objects have been knocked loose.
    pub fn knocked(&self) -> usize {
        self.knocked.len()
    }

    /// The placed objects drawn from `eye` (in range, loaded, as they
    /// stand) whose model's box covers `spot` from above, give or take
    /// `pad` metres: each one's model, place and box size. What stands at
    /// a mission's gate besides the gate (round 99's broken gates still
    /// showed an arch and doors).
    pub fn covering(&self, spot: Vec3, eye: Vec3, pad: f32) -> Vec<(u32, Vec3, Vec3)> {
        let mut out = Vec::new();
        for (i, o) in self.index.objects.iter().enumerate() {
            let d = o.position.distance(eye);
            let Some(Slot::Ready(m)) = self.models.get(&o.model) else {
                continue;
            };
            if d > self.settings.reach(o, m.bounds)
                || self.knocked.contains_key(&i)
                || self.taken.contains(&i)
                || (self.destroyed.contains(&i) && !m.has_wreck())
            {
                continue;
            }
            let local = o.rotation.inverse() * (spot - o.position);
            let (lo, hi) = m.bounds;
            if local.x >= lo.x - pad
                && local.x <= hi.x + pad
                && local.z >= lo.z - pad
                && local.z <= hi.z + pad
            {
                out.push((o.model, o.position, hi - lo));
            }
        }
        out
    }

    /// Requests what `eye` needs, drops what it no longer does, and uploads
    /// finished loads.
    pub fn update(
        &mut self,
        backend: &mut dyn RenderBackend,
        materials: &mut MaterialCache,
        eye: Vec3,
    ) -> Result<(), BackendError> {
        self.receive(backend, materials)?;
        for slot in self.cells.values_mut() {
            if let Slot::Ready(t) = slot {
                t.level.update(materials, eye);
            }
        }
        if logging_foliage() && self.foliage_logged.elapsed().as_secs_f32() >= 5.0 {
            self.foliage_logged = std::time::Instant::now();
            self.log_foliage(eye);
        }

        // Cells: nearest first, a few at a time.
        let wanted = self
            .index
            .cells_near(eye.x, eye.z, self.settings.detail_radius);
        let wanted_set: HashSet<u32> = wanted.iter().map(|c| c.0).collect();
        let keep = self.settings.detail_radius + 300.0;
        let far: Vec<u32> = self
            .cells
            .keys()
            .copied()
            .filter(|h| {
                !wanted_set.contains(h)
                    && self
                        .index
                        .cells
                        .get(h)
                        .is_none_or(|&c| world::square_distance(c, eye.x, eye.z) > keep)
            })
            .collect();
        for h in far {
            self.physics.remove_static(StaticKey::Cell(h));
            if let Some(Slot::Ready(t)) = self.cells.remove(&h) {
                self.free_terrain(backend, materials, t)?;
            }
        }
        let mut requests: Vec<(f32, Request)> = wanted
            .iter()
            .filter(|(h, _)| !self.cells.contains_key(h))
            .map(|&(h, c)| (world::square_distance(c, eye.x, eye.z), Request::Cell(h)))
            .collect();

        // Scatter, nearer still.
        let reach = self.settings.scatter_distance;
        let near = self.index.cells_near(eye.x, eye.z, reach);
        let far: Vec<u32> = self
            .scatter
            .keys()
            .copied()
            .filter(|h| {
                self.index
                    .cells
                    .get(h)
                    .is_none_or(|&c| world::square_distance(c, eye.x, eye.z) > reach + 100.0)
            })
            .collect();
        for h in far {
            if let Some(Slot::Ready(clumps)) = self.scatter.remove(&h) {
                self.free_clumps(backend, materials, clumps)?;
            }
        }
        requests.extend(
            near.iter()
                .filter(|(h, _)| !self.scatter.contains_key(h))
                .map(|&(h, c)| {
                    // After the ground under it.
                    let d = world::square_distance(c, eye.x, eye.z) + 50.0;
                    (d, Request::Scatter(h))
                }),
        );

        let due = self.scan_wait == 0
            || self
                .scanned_at
                .is_none_or(|p| p.distance(eye) >= MODEL_SCAN_STEP);
        if due {
            self.scanned_at = Some(eye);
            self.scan_wait = MODEL_SCAN_EVERY;
            self.model_wanted.clear();
            // Models of placed objects in range; those loaded kept while one
            // of their objects is a little further.
            let now = std::time::Instant::now();
            let mut bands: FastMap<u32, u8> = FastMap::default();
            let reach = self.settings.object_distance + MODEL_KEEP_MARGIN;
            let (b0, b1) = (
                bucket(eye.x - reach, eye.z - reach),
                bucket(eye.x + reach, eye.z + reach),
            );
            for bx in b0.0..=b1.0 {
                for bz in b0.1..=b1.1 {
                    for &i in self.objects.get(&(bx, bz)).map_or(&[][..], Vec::as_slice) {
                        let o = &self.index.objects[i];
                        let d = o.position.distance(eye);
                        let limit = self.settings.reach_limit(o);
                        // Its band, from its model's radius once loaded (the
                        // 360 reads it from the model's record; Q distances
                        // at their defaults, the templates' not being read
                        // here).
                        if d <= limit {
                            let radius = match self.models.get(&o.model) {
                                Some(Slot::Ready(m)) => (m.bounds.1 - m.bounds.0).length() * 0.5,
                                _ => 0.0,
                            };
                            let previous = self.model_band.get(&o.model).copied().unwrap_or(0);
                            let b = crate::read_order::band(
                                d,
                                radius,
                                crate::read_order::Q_DISTANCES,
                                previous,
                            );
                            let e = bands.entry(o.model).or_insert(1);
                            *e = (*e).max(b);
                        }
                        if self.models.contains_key(&o.model) {
                            if d <= limit + MODEL_KEEP_MARGIN {
                                self.model_seen.insert(o.model, now);
                            }
                            continue;
                        }
                        if d <= limit {
                            self.model_wanted.push((d, o.model));
                        }
                    }
                }
            }
            self.model_band = bands;
            self.free_unseen_models(backend, materials, now)?;
        }
        self.scan_wait -= 1;
        requests.extend(
            self.model_wanted
                .iter()
                .filter(|(_, m)| !self.models.contains_key(m))
                .map(|&(d, m)| (d, Request::Model(m))),
        );
        requests.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut seen = HashSet::new();
        requests.retain(|(_, r)| !self.in_flight.contains(r) && seen.insert(*r));
        self.flight_bytes.retain(|r, _| self.in_flight.contains(r));
        let caps = crate::read_order::Caps {
            reads: self.settings.in_flight,
            bytes: self.settings.read_bytes,
        };
        let started: Vec<(crate::read_order::ReadKey, Request)> = match self.settings.read_order {
            ReadOrderKind::Nearest => requests
                .into_iter()
                .take(caps.reads.saturating_sub(self.in_flight.len()))
                .map(|(_, r)| (self.read_key(r), r))
                .collect(),
            kind => {
                let tie = if kind == ReadOrderKind::Archive {
                    crate::read_order::Tie::Archive
                } else {
                    crate::read_order::Tie::Listed
                };
                let mut pending: Vec<_> = requests
                    .into_iter()
                    .map(|(_, r)| (self.read_key(r), r))
                    .collect();
                let bytes = self.flight_bytes.values().sum();
                self.read_order
                    .start(&mut pending, self.in_flight.len(), bytes, caps, tie)
            }
        };
        for (key, r) in started {
            self.flight_bytes.insert(r, key.bytes);
            self.reads_started[usize::from(key.priority.min(4))] += 1;
            self.reads_total += 1;
            if self.in_flight.insert(r) {
                match r {
                    Request::Cell(h) => drop(self.cells.insert(h, Slot::Loading)),
                    Request::Model(h) => {
                        self.models.insert(h, Slot::Loading);
                        self.model_asked.insert(h, self.models_asked);
                        self.models_asked += 1;
                    }
                    Request::Tile(h) => drop(self.tiles.insert(h, Slot::Loading)),
                    Request::Scatter(h) => drop(self.scatter.insert(h, Slot::Loading)),
                }
                self.loader.request(r);
            }
        }
        if self.reads_started.iter().any(|&n| n > 0)
            && self.reads_logged.elapsed().as_secs_f32() >= READ_LOG_EVERY
        {
            self.reads_logged = std::time::Instant::now();
            let [p0, p1, p2, p3, other] = std::mem::take(&mut self.reads_started);
            let mut levels = [0usize; 4];
            for &b in self.model_band.values() {
                levels[usize::from(crate::read_order::band_level(b))] += 1;
            }
            eprintln!(
                "stream: reads started {} ({:?} order): P0 {p0}, P1 {p1}, P2 {p2}, P3 {p3}, other {other}; {} in flight, {:.1} MB; model bands Q0 {}, Q1 {}, Q2 {}, Q3 {}",
                self.reads_total,
                self.settings.read_order,
                self.in_flight.len(),
                self.flight_bytes.values().sum::<u64>() as f64 / f64::from(1 << 20),
                levels[0],
                levels[1],
                levels[2],
                levels[3],
            );
        }
        self.stats.pending = self.in_flight.len()
            + self.pending.len()
            + self
                .tiles
                .values()
                .filter(|t| matches!(t, Slot::Loading))
                .count();
        Ok(())
    }

    /// Frees a cell's or tile's ground: its buffers, and its holds on its
    /// materials, so materials and textures nothing else holds go too (the
    /// loader sends those textures again when next asked).
    fn free_terrain(
        &mut self,
        backend: &mut dyn RenderBackend,
        materials: &mut MaterialCache,
        mut t: TerrainGpu,
    ) -> Result<(), BackendError> {
        t.level.let_go(materials);
        backend.destroy_vertex_buffer(t.vertex_buffer)?;
        backend.destroy_index_buffer(t.index_buffer)?;
        self.give_back(backend, materials, t.held)
    }

    /// Frees a cell's scatter: its buffers, and its holds on its materials.
    fn free_clumps(
        &mut self,
        backend: &mut dyn RenderBackend,
        materials: &mut MaterialCache,
        clumps: Vec<ClumpGpu>,
    ) -> Result<(), BackendError> {
        let held = clumps
            .iter()
            .flat_map(|c| std::iter::once(c.material).chain(c.fading))
            .collect();
        destroy_clumps(backend, clumps)?;
        self.give_back(backend, materials, held)
    }

    /// Gives back one hold on each of `held` ([`MaterialCache::release`]).
    fn give_back(
        &mut self,
        backend: &mut dyn RenderBackend,
        materials: &mut MaterialCache,
        held: Vec<MaterialId>,
    ) -> Result<(), BackendError> {
        let freed = release_held(&mut self.terrain_materials, backend, materials, held)?;
        if !freed.is_empty() {
            self.loader.forget_textures(&freed);
        }
        Ok(())
    }

    /// Request `r`'s read key: its asset's block in the archive tables
    /// ([`crate::read_order::keys`]); a scatter read is its cell's.
    fn read_key(&self, r: Request) -> crate::read_order::ReadKey {
        let key = match r {
            Request::Cell(h) | Request::Scatter(h) => (h, m2_assets::terrain::TERRAIN_TYPE),
            Request::Tile(h) => (h, m2_assets::terrain::LOW_RES_TYPE),
            Request::Model(h) => (h, MODEL_TYPE),
        };
        self.read_keys
            .get(&key)
            .copied()
            .unwrap_or(crate::read_order::ReadKey::UNKNOWN)
    }

    /// Frees the loaded models no placed object has kept for longer than
    /// [`MODEL_KEEP_FOR`], and the materials and textures only they used;
    /// the loader sends those textures again when next asked.
    fn free_unseen_models(
        &mut self,
        backend: &mut dyn RenderBackend,
        materials: &mut MaterialCache,
        now: std::time::Instant,
    ) -> Result<(), BackendError> {
        let stale: Vec<u32> = self
            .models
            .iter()
            .filter(|(_, slot)| matches!(slot, Slot::Ready(_)))
            .map(|(&h, _)| h)
            .filter(|h| {
                self.model_seen
                    .get(h)
                    .is_none_or(|&t| now.duration_since(t) > MODEL_KEEP_FOR)
            })
            .collect();
        let mut freed = Vec::new();
        for h in stale {
            self.model_seen.remove(&h);
            if let Some(Slot::Ready(m)) = self.models.remove(&h) {
                freed.extend(m.release(backend, materials)?);
            }
        }
        if !freed.is_empty() {
            self.loader.forget_textures(&freed);
        }
        Ok(())
    }

    /// Uploads finished loads within the frame's budget.
    fn receive(
        &mut self,
        backend: &mut dyn RenderBackend,
        materials: &mut MaterialCache,
    ) -> Result<(), BackendError> {
        while let Some(l) = self.loader.try_recv() {
            match l {
                Loaded::Model(..) => self.held_models.push(l),
                l => self.pending.push(l),
            }
        }
        // Models in the order they were asked for: each waits for those
        // asked before it.
        let mut held: Vec<(u64, Loaded)> = std::mem::take(&mut self.held_models)
            .into_iter()
            .map(|l| {
                let n = match &l {
                    Loaded::Model(h, _) => self.model_asked.get(h).copied().unwrap_or(u64::MAX),
                    _ => u64::MAX,
                };
                (n, l)
            })
            .collect();
        held.sort_by_key(|(n, _)| *n);
        let mut next = self.next_model;
        for (n, l) in held {
            // One asked for that was never numbered (none should be) is
            // taken as it comes.
            if n == next || n == u64::MAX {
                if n == next {
                    next += 1;
                }
                if let Loaded::Model(h, _) = &l {
                    self.model_asked.remove(h);
                }
                self.pending.push(l);
            } else {
                self.held_models.push(l);
            }
        }
        self.next_model = next;
        let mut spent = 0;
        let mut taken = 0;
        for l in &self.pending {
            if taken > 0 && spent + l.size() > self.settings.upload_budget {
                break;
            }
            spent += l.size();
            taken += 1;
        }
        let batch: Vec<Loaded> = self.pending.drain(..taken).collect();
        for l in batch {
            match l {
                // Read whole; what draws with it comes after it, and says
                // whether it is to stay so.
                Loaded::Texture(hash, t) => {
                    materials.add_texture_at(backend, hash, t.as_ref(), 0)?;
                }
                Loaded::Terrain(request, mesh) => {
                    if let Ok(m) = &mesh {
                        let (whole, levelled) = m.textures_by_use();
                        let drawn = whole.iter().chain(&levelled).copied();
                        if self.read_again_if_freed(materials, request, drawn) {
                            continue;
                        }
                        materials.want_whole(whole);
                    }
                    self.in_flight.remove(&request);
                    let collision = mesh
                        .as_ref()
                        .ok()
                        .and_then(|m| m.collision.clone().map(|c| (c, m.origin)));
                    let slot = match mesh {
                        Ok(m) if !m.indices.is_empty() => {
                            let (Request::Cell(h)
                            | Request::Tile(h)
                            | Request::Model(h)
                            | Request::Scatter(h)) = request;
                            let gpu = self.upload_terrain(backend, materials, &m)?;
                            log_terrain(h, &m, &gpu, materials);
                            for line in suspect_pieces(h, &m, &gpu.held, materials) {
                                eprintln!("{line}");
                            }
                            Slot::Ready(gpu)
                        }
                        Ok(_) => Slot::Failed,
                        Err(e) => {
                            eprintln!("terrain: {e}");
                            Slot::Failed
                        }
                    };
                    let table = match request {
                        Request::Cell(_) => &mut self.cells,
                        _ => &mut self.tiles,
                    };
                    let (Request::Cell(h)
                    | Request::Tile(h)
                    | Request::Model(h)
                    | Request::Scatter(h)) = request;
                    // A cell dropped while loading is not wanted any more.
                    let mut unwanted = None;
                    match (table.get(&h), slot) {
                        (Some(Slot::Loading), slot) => {
                            if let (Request::Cell(_), Slot::Ready(_), Some((shape, origin))) =
                                (request, &slot, &collision)
                            {
                                self.physics.add_static(
                                    StaticKey::Cell(h),
                                    shape,
                                    *origin,
                                    Quat::IDENTITY,
                                );
                            }
                            table.insert(h, slot);
                        }
                        (_, Slot::Ready(t)) => unwanted = Some(t),
                        _ => {}
                    }
                    if let Some(t) = unwanted {
                        self.free_terrain(backend, materials, t)?;
                    }
                }
                Loaded::Model(hash, model) => {
                    self.in_flight.remove(&Request::Model(hash));
                    // A texture freed after the loader took it as sent is
                    // missing: asked for again, with the model.
                    if let Ok(m) = &model {
                        let missing: Vec<u32> = m
                            .texture_requests()
                            .iter()
                            .map(|&(t, _)| t)
                            .filter(|&t| !materials.has_texture(t))
                            .collect();
                        if !missing.is_empty() {
                            self.loader.forget_textures(&missing);
                            self.models.remove(&hash);
                            continue;
                        }
                        // One sent before, freed and read again by a prop
                        // at a coarser level did not come with it (#1754).
                        materials.want_whole(m.texture_requests().iter().map(|&(t, _)| t));
                    }
                    let collide = self.collided.insert(hash);
                    self.model_seen.insert(hash, std::time::Instant::now());
                    let slot = match model {
                        Ok(m) if !m.pieces.is_empty() => {
                            if let Some(loose) = m.collision.as_ref().and_then(|c| c.loose.clone())
                            {
                                self.loose.insert(hash, loose);
                            } else if let Some(whole) =
                                m.collision.as_ref().and_then(|c| c.whole.as_ref())
                                && let Some(prop) = self.physics_prop(hash)
                            {
                                // A physics prop (`_PropPhysics`) whose
                                // model has no body that moves comes loose
                                // as one, of its template's mass.
                                self.loose.insert(hash, Arc::new(whole.weighing(prop.kg())));
                            }
                            let placed: &[usize] = if collide {
                                self.by_model.get(&hash).map_or(&[][..], Vec::as_slice)
                            } else {
                                &[]
                            };
                            for &i in placed {
                                let o = &self.index.objects[i];
                                // One that comes loose whole is put up as
                                // sleeping bodies of its own, not fixed
                                // collision ([`World::bodies_on`]).
                                if self.bodies_on
                                    && !self.taken.contains(&i)
                                    && !self.destroyed.contains(&i)
                                    && !self.knocked.contains_key(&i)
                                    && self
                                        .loose
                                        .get(&hash)
                                        .is_some_and(|l| !l.breaks && !l.pieces.is_empty())
                                {
                                    // Made at the update's end, in object
                                    // order ([`raise_bodies`](Self::raise_bodies)).
                                    self.to_raise.push(i);
                                    continue;
                                }
                                // A prop placed by name with no collision
                                // of its own (a bush, a plant) has none:
                                // vehicles and people go through it. Nor
                                // has a blocker for the AI alone
                                // ([`crate::world::ai_collision`]).
                                let ai_only = self
                                    .index
                                    .template_db
                                    .names
                                    .get(&o.template)
                                    .is_some_and(|n| crate::world::ai_collision(n));
                                if ai_only && m.collision.is_some() {
                                    eprintln!(
                                        "collision: object {i} at {:.0?}: the AI's alone, not in her way",
                                        o.position
                                    );
                                }
                                if let Some(shape) = m.collision.as_ref().filter(|s| {
                                    !(o.named && s.stand_in) && !self.taken.contains(&i) && !ai_only
                                }) {
                                    let preset = self
                                        .index
                                        .template_db
                                        .presets
                                        .get(&o.template)
                                        .copied()
                                        .unwrap_or_default();
                                    self.physics.add_static_as(
                                        StaticKey::Object(i),
                                        shape,
                                        o.position,
                                        o.rotation,
                                        preset,
                                    );
                                }
                                for (k, member) in m.members.iter().enumerate() {
                                    let (position, rotation) =
                                        member.placed.unwrap_or((o.position, o.rotation));
                                    // A building placed by its own model
                                    // too stands in the batch's collision
                                    // only while it stands itself.
                                    if let Some(&j) = self.by_entity.get(&member.entity)
                                        && j != i
                                    {
                                        self.member_of.insert(j, (i, k));
                                        self.member_object.insert((i, k), j);
                                        if self.destroyed.contains(&j)
                                            || self.taken.contains(&j)
                                            || self.knocked.contains_key(&j)
                                            || self.felled.contains(&j)
                                        {
                                            continue;
                                        }
                                    }
                                    self.physics.add_static(
                                        StaticKey::Member(i, k),
                                        &member.shape,
                                        position,
                                        rotation,
                                    );
                                }
                            }
                            if !m.tiny_members.is_empty()
                                && std::env::var_os("M2_LOG_BATCHES").is_some()
                            {
                                let own = m
                                    .tiny_members
                                    .iter()
                                    .filter(|e| self.by_entity.contains_key(e))
                                    .count();
                                eprintln!(
                                    "batch {hash:08x}: {} members, {own} placed by their own models",
                                    m.tiny_members.len()
                                );
                            }
                            let mut gpu = GpuModel::upload(backend, materials, &m)?;
                            // A tree's or plant's swaying leaves show only
                            // while something pushes them (0x82414218).
                            gpu.hide(&m.wind_rest);
                            Slot::Ready(gpu)
                        }
                        Ok(_) => Slot::Failed,
                        Err(e) => {
                            eprintln!("model {hash:08x}: {e}");
                            Slot::Failed
                        }
                    };
                    self.models.insert(hash, slot);
                }
                Loaded::Scatter(cell, found) => {
                    let request = Request::Scatter(cell);
                    if let Ok(s) = &found {
                        let drawn = s
                            .meshes
                            .iter()
                            .filter(|m| m.material.flags & flags::HIDDEN == 0);
                        let drawn: Vec<u32> = drawn.filter_map(|m| m.texture()).collect();
                        if self.read_again_if_freed(materials, request, drawn.iter().copied()) {
                            continue;
                        }
                        materials.want_whole(drawn);
                    }
                    self.in_flight.remove(&request);
                    let slot = match found {
                        Ok(s) if !s.meshes.is_empty() => {
                            let mut clumps = Vec::with_capacity(s.meshes.len());
                            for m in s.meshes {
                                if logging_foliage() {
                                    let ys = m
                                        .vertices
                                        .chunks_exact(32)
                                        .map(|v| f32::from_le_bytes([v[4], v[5], v[6], v[7]]));
                                    let (lo, hi) = ys.fold((f32::MAX, f32::MIN), |(lo, hi), y| {
                                        (lo.min(y), hi.max(y))
                                    });
                                    let scale = m
                                        .instances
                                        .first()
                                        .map_or(1.0, |w| w.x_axis.truncate().length());
                                    eprintln!(
                                        "foliage scatter {cell:08x}: texture {:08x?} flags {:04x} fade {:?} instances {} height {:.1}..{:.1} m scale {scale:.2} triangles {}",
                                        m.texture(),
                                        m.material.flags,
                                        m.fade,
                                        m.instances.len(),
                                        lo,
                                        hi,
                                        m.indices.len() / 3
                                    );
                                }
                                if m.material.flags & flags::HIDDEN != 0 {
                                    continue;
                                }
                                let fade = m.depth_fade();
                                // A cut-out thins out; anything else is
                                // blended where it fades and whole before
                                // (the 360's draw states 0x821F8878 picks).
                                let (material, fading) = match fade {
                                    Some(f) => {
                                        let near = materials.fading_material(
                                            backend,
                                            &m.material,
                                            f,
                                            false,
                                        )?;
                                        let fading = if materials.is_opaque(near) {
                                            Some(materials.fading_material(
                                                backend,
                                                &m.material,
                                                f,
                                                true,
                                            )?)
                                        } else {
                                            None
                                        };
                                        (near, fading)
                                    }
                                    None => (materials.material(backend, &m.material)?, None),
                                };
                                clumps.push(ClumpGpu {
                                    vertex_buffer: backend.create_vertex_buffer(
                                        &m.vertex_desc(),
                                        Some(&m.vertices),
                                    )?,
                                    index_buffer: backend.create_index_buffer(
                                        &m.index_desc(),
                                        Some(&m.index_bytes()),
                                    )?,
                                    count: m.indices.len() as u32,
                                    material,
                                    translucent: materials.is_translucent(material),
                                    cut_out: m.material.flags & flags::CUT_OUT != 0,
                                    fade,
                                    fading,
                                    size: simple_bounds(&m.vertices),
                                    bounds: m
                                        .instances
                                        .chunks(CLUMP_RUN)
                                        .map(places_bounds)
                                        .collect(),
                                    instances: m.instances,
                                });
                            }
                            Slot::Ready(clumps)
                        }
                        Ok(_) => Slot::Failed,
                        Err(e) => {
                            eprintln!("scatter {cell:08x}: {e}");
                            Slot::Failed
                        }
                    };
                    // Dropped while loading: not wanted any more.
                    match (self.scatter.get(&cell), slot) {
                        (Some(Slot::Loading), slot) => drop(self.scatter.insert(cell, slot)),
                        (_, Slot::Ready(clumps)) => self.free_clumps(backend, materials, clumps)?,
                        _ => {}
                    }
                }
            }
        }
        let raise = std::mem::take(&mut self.to_raise);
        self.raise_bodies(raise);
        fn ready<T, S>(slots: &HashMap<u32, Slot<T>, S>) -> usize {
            slots
                .values()
                .filter(|s| matches!(s, Slot::Ready(_)))
                .count()
        }
        fn failed<T, S>(slots: &HashMap<u32, Slot<T>, S>) -> usize {
            slots.values().filter(|s| matches!(s, Slot::Failed)).count()
        }
        self.stats.tiles = ready(&self.tiles);
        self.stats.cells = ready(&self.cells);
        self.stats.models = ready(&self.models);
        self.stats.scatter_loaded = self
            .scatter
            .values()
            .map(|s| match s {
                Slot::Ready(c) => c.iter().map(|c| c.instances.len()).sum(),
                _ => 0,
            })
            .sum();
        self.stats.failed = failed(&self.tiles) + failed(&self.cells) + failed(&self.models);
        Ok(())
    }

    /// Whether `request`'s load, drawing with `textures`, is to be left
    /// because one of them isn't in `materials`. The loader sends each
    /// texture once and only the world's own frees are passed back to it,
    /// so one freed by another holder (a prop's or a vehicle's model), or
    /// while this load was on its way, didn't come with it, and ground put
    /// up without it stays plain grey. The loader is told to send it again,
    /// and asked for the load again if it is still wanted.
    fn read_again_if_freed(
        &mut self,
        materials: &MaterialCache,
        request: Request,
        textures: impl Iterator<Item = u32>,
    ) -> bool {
        let mut missing: Vec<u32> = textures.filter(|&t| !materials.has_texture(t)).collect();
        if missing.is_empty() {
            return false;
        }
        missing.sort_unstable();
        missing.dedup();
        self.loader.forget_textures(&missing);
        let wanted = match request {
            Request::Cell(h) => matches!(self.cells.get(&h), Some(Slot::Loading)),
            Request::Tile(h) => matches!(self.tiles.get(&h), Some(Slot::Loading)),
            Request::Scatter(h) => matches!(self.scatter.get(&h), Some(Slot::Loading)),
            Request::Model(h) => matches!(self.models.get(&h), Some(Slot::Loading)),
        };
        if wanted {
            eprintln!(
                "stream: {request:08x?}: textures {missing:08x?} were freed since they were sent; reading it again"
            );
            self.loader.request(request);
        } else {
            self.in_flight.remove(&request);
        }
        true
    }

    fn upload_terrain(
        &mut self,
        backend: &mut dyn RenderBackend,
        materials: &mut MaterialCache,
        mesh: &TerrainMesh,
    ) -> Result<TerrainGpu, BackendError> {
        let mut ids = Vec::with_capacity(mesh.surfaces.len());
        for surface in &mesh.surfaces {
            ids.push(match surface {
                TerrainSurface::Surface(m) => materials.overlay_material(backend, m)?,
                TerrainSurface::Ground { .. } => ground_id(
                    &mut self.terrain_materials,
                    backend,
                    materials,
                    surface,
                    mesh.fade,
                )?,
            });
        }
        Ok(TerrainGpu {
            vertex_buffer: backend
                .create_vertex_buffer(&mesh.vertex_desc(), Some(&mesh.vertices))?,
            index_buffer: backend
                .create_index_buffer(&mesh.index_desc(), Some(&mesh.index_bytes()))?,
            // Pieces whose material is never drawn (water masks and the
            // like, as in models) are left out.
            ranges: mesh
                .ranges
                .iter()
                .filter(|&&(_, _, s)| {
                    !matches!(&mesh.surfaces[s],
                        TerrainSurface::Surface(m) if m.flags & flags::HIDDEN != 0)
                })
                .map(|&(first, count, s)| (first, count, ids[s], materials.is_translucent(ids[s])))
                .collect(),
            origin: mesh.origin,
            held: ids,
            level: CellLevel::of(mesh),
        })
    }

    /// The dark patch under an object drawn at `at` with model `model`
    /// (`bounds` in its space), if its record names a texture that loaded.
    /// A person whose model no template names has everyone's
    /// ([`crate::blob_shadow::person`]).
    pub fn blob_box(
        &self,
        model: u32,
        bounds: (Vec3, Vec3),
        at: Mat4,
        person: bool,
    ) -> Option<m2_render::BlobBox> {
        let db = &self.index.template_db;
        let blob = db
            .blob_shadows
            .get(&model)
            .or(db.person_blob.as_ref().filter(|_| person))?;
        Some(m2_render::BlobBox {
            to_world: at * blob.place(bounds),
            texture: *self.blob_textures.get(&blob.texture)?,
            darkness: blob.darkness,
        })
    }

    /// Queues terrain, scatter, sea and the placed models in range of
    /// `eye`. Call inside the backend's frame: scatter stores its instance
    /// transforms on it.
    pub fn draw(
        &mut self,
        backend: &mut dyn RenderBackend,
        queue: &mut DrawQueue,
        eye: Vec3,
        frustum: &Frustum,
    ) -> Result<(), BackendError> {
        let terrain = |t: &TerrainGpu, queue: &mut DrawQueue| {
            for &(first, count, material, translucent) in &t.ranges {
                queue.push(Primitive {
                    call: DrawCall {
                        material,
                        topology: Topology::TriangleList,
                        vertex_buffer: t.vertex_buffer,
                        geometry: Geometry::Indexed {
                            buffer: t.index_buffer,
                            first,
                            count,
                            base_vertex: 0,
                        },
                        world: Mat4::from_translation(t.origin),
                        skin: None,
                        instances: None,
                        uv_offset: [0.0; 2],
                        tint: [1.0; 4],
                        beams_lit: false,
                        moved: false,
                        surface: m2_render::SurfaceOverride::NONE,
                    },
                    layer: Layer::WORLD,
                    translucent,
                    sort_origin: t.origin,
                    user: 0,
                });
            }
        };
        let detailed: Vec<Vec3> = self
            .cells
            .values()
            .filter_map(|s| match s {
                Slot::Ready(t) => {
                    terrain(t, queue);
                    Some(t.origin)
                }
                _ => None,
            })
            .collect();
        for slot in self.tiles.values() {
            if let Slot::Ready(t) = slot {
                let covered = detailed
                    .iter()
                    .any(|c| (c.x - t.origin.x).abs() < 1.0 && (c.z - t.origin.z).abs() < 1.0);
                // `M2_TILES_UNDER=1` draws them under full-detail cells too,
                // to see what a cell leaves open.
                if !covered || tiles_under() {
                    terrain(t, queue);
                }
            }
        }

        let reach = self.settings.object_distance;
        let (b0, b1) = (
            bucket(eye.x - reach, eye.z - reach),
            bucket(eye.x + reach, eye.z + reach),
        );
        let mut drawn = 0;
        // Trees past their fade (or whose model hasn't loaded) within the
        // prop distance, by species.
        let mut far: Vec<Vec<(usize, f32)>> = vec![Vec::new(); self.far_trees.len()];
        // A tree out of reach comes in afresh: the 360 lets its object go
        // and shows its billboard again (0x821F0D30).
        let (index, settings) = (&self.index, &self.settings);
        self.tree_fades.retain(|&i, _| {
            let o = &index.objects[i];
            o.position.distance(eye) <= settings.reach_limit(o)
        });
        for bx in b0.0..=b1.0 {
            for bz in b0.1..=b1.1 {
                let placed = self.objects.get(&(bx, bz)).map_or(&[][..], Vec::as_slice);
                for &i in placed {
                    let o = &self.index.objects[i];
                    let d = o.position.distance(eye);
                    if let Some(species) = world::tree_species(o.entity)
                        && d <= self.settings.prop_distance
                        && !self.hidden.contains(&o.model)
                    {
                        let limit = self.settings.reach_limit(o);
                        let ready = matches!(self.models.get(&o.model), Some(Slot::Ready(_)));
                        let fade = if !ready {
                            self.tree_fades.remove(&i);
                            limit
                        } else if d > limit {
                            limit
                        } else {
                            match self.tree_fades.entry(i) {
                                Entry::Occupied(mut f) => {
                                    *f.get_mut() = tree_fade_grown(*f.get(), limit);
                                    *f.get()
                                }
                                Entry::Vacant(f) => *f.insert(tree_fade_start(d)),
                            }
                        };
                        // Its stand-in fades in as it nears its fade
                        // distance, over the model; whole where the model
                        // isn't drawn. One brought down has none, near or
                        // far: the 360 takes its billboard away with its
                        // health and gives it none back (0x821F1038,
                        // 0x821F0938, 0x821F0D30).
                        let opacity = if self.felled_tree(i) {
                            0.0
                        } else if !ready || d > fade {
                            1.0
                        } else {
                            stand_in_opacity(d, fade)
                        };
                        if opacity > 0.0
                            && let Some(list) = far.get_mut(species)
                        {
                            list.push((i, opacity));
                        }
                        if !ready || d > fade {
                            continue;
                        }
                    }
                    if d > self.settings.reach_limit(o)
                        || self.knocked.contains_key(&i)
                        || self.hidden.contains(&o.model)
                        || self.taken.contains(&i)
                    {
                        continue;
                    }
                    if let Some(Slot::Ready(m)) = self.models.get(&o.model)
                        && d <= self.settings.reach(o, m.bounds)
                        && {
                            // Out of view: not drawn.
                            let (lo, hi) = m.bounds;
                            let centre = o.position + o.rotation * ((lo + hi) * 0.5);
                            frustum.sees(centre, (hi - lo).length() * 0.5)
                        }
                    {
                        let at = Mat4::from_rotation_translation(o.rotation, o.position);
                        if !m.tiny_members.is_empty() {
                            // A merged batch stands in for its members
                            // until their own models draw.
                            let own = |k: u16| {
                                m.tiny_members
                                    .get(usize::from(k))
                                    .and_then(|e| self.by_entity.get(e))
                                    .is_some_and(|&j| j != i && self.member_drawn(j, eye))
                            };
                            m.draw_batch(queue, at, &own);
                            drawn += 1;
                            continue;
                        }
                        let destroyed = self.destroyed.contains(&i);
                        if destroyed && !m.has_wreck() {
                            continue;
                        }
                        m.draw_as(
                            queue,
                            Mat4::from_rotation_translation(o.rotation, o.position),
                            destroyed,
                        );
                        drawn += 1;
                    }
                }
            }
        }
        // Those knocked loose, their pieces where they flew.
        for (&i, pieces) in &self.knocked {
            let o = &self.index.objects[i];
            let (Some(Slot::Ready(m)), Some(loose)) =
                (self.models.get(&o.model), self.loose.get(&o.model))
            else {
                continue;
            };
            let destroyed = self.destroyed.contains(&i);
            if destroyed && !m.has_wreck() {
                continue;
            }
            let places: Vec<Mat4> = pieces
                .iter()
                .filter_map(|&d| self.physics.debris_place(d))
                .collect();
            if places.len() != pieces.len()
                || places
                    .iter()
                    .all(|p| p.w_axis.truncate().distance(eye) > self.settings.prop_distance)
            {
                continue;
            }
            let placed = Mat4::from_rotation_translation(o.rotation, o.position);
            queue.place("object", i as u64, &places);
            m.draw_moved(
                queue,
                placed,
                &loose.posed(placed, &places),
                loose.breaks || destroyed,
                loose.flying(),
            );
            drawn += 1;
        }
        queue.moved(false);
        self.stats.objects_drawn = drawn;
        self.stats.far_trees_drawn = self.draw_far_trees(backend, queue, eye, frustum, &far)?;
        self.stood_in = far;
        self.stats.scatter_drawn = self.draw_scatter(backend, queue, eye, frustum)?;

        let (vb, ib, material) = self.sea;
        // Follows the camera so its edge is never in view.
        let centre = Vec3::new(eye.x, self.settings.sea_level, eye.z);
        // With gaps it stays where the gaps are, wide enough past the map.
        let (vb, ib, count, world) = match self.sea_gaps {
            Some((vb, ib, count)) => (vb, ib, count, Mat4::IDENTITY),
            None => (
                vb,
                ib,
                6,
                Mat4::from_translation(Vec3::new(eye.x, 0.0, eye.z)),
            ),
        };
        queue.push(Primitive {
            call: DrawCall {
                material,
                topology: Topology::TriangleList,
                vertex_buffer: vb,
                geometry: Geometry::Indexed {
                    buffer: ib,
                    first: 0,
                    count,
                    base_vertex: 0,
                },
                world,
                skin: None,
                instances: None,
                uv_offset: [0.0; 2],
                tint: [1.0; 4],
                beams_lit: false,
                moved: false,
                surface: m2_render::SurfaceOverride::NONE,
            },
            layer: Layer::WORLD,
            translucent: true,
            sort_origin: centre,
            user: 0,
        });
        if let Some((vb, ib, count)) = self.inland {
            queue.push(Primitive {
                call: DrawCall {
                    material,
                    topology: Topology::TriangleList,
                    vertex_buffer: vb,
                    geometry: Geometry::Indexed {
                        buffer: ib,
                        first: 0,
                        count,
                        base_vertex: 0,
                    },
                    world: Mat4::IDENTITY,
                    skin: None,
                    instances: None,
                    uv_offset: [0.0; 2],
                    tint: [1.0; 4],
                    beams_lit: false,
                    moved: false,
                    surface: m2_render::SurfaceOverride::NONE,
                },
                layer: Layer::WORLD,
                translucent: true,
                sort_origin: eye,
                user: 0,
            });
        }
        Ok(())
    }

    /// The foliage log ([`logging_foliage`]): within 300 m of `eye`, the
    /// placed objects by name stem (how many, loaded, failed, drawn by
    /// range, nearest), then the named entities that place nothing.
    fn log_foliage(&self, eye: Vec3) {
        let near_env = std::env::var("M2_LOG_FOLIAGE_NEAR")
            .ok()
            .and_then(|v| v.parse().ok());
        let radius: f32 = near_env.unwrap_or(300.0);
        let names = &self.index.names;
        // A tree by its model, an entity by its name.
        let stem = |o: &ObjectPlacement| {
            if o.entity & world::TREE_ENTITIES == world::TREE_ENTITIES {
                return format!("tree {:08x}", o.model);
            }
            names.get(&o.entity).map_or("?".to_owned(), |(n, _, _)| {
                crate::world::member_stem(n).to_lowercase()
            })
        };
        // stem -> count, ready, failed, in reach, nearest, size
        let mut placed: HashMap<String, (usize, usize, usize, usize, f32, f32)> = HashMap::new();
        let mut shapes: HashMap<String, (u32, (Vec3, Vec3))> = HashMap::new();
        for o in &self.index.objects {
            let d = o.position.distance(eye);
            if d > radius {
                continue;
            }
            if let Some(Slot::Ready(m)) = self.models.get(&o.model) {
                shapes.insert(stem(o), (o.model, m.bounds));
            }
            let e = placed.entry(stem(o)).or_insert((0, 0, 0, 0, f32::MAX, 0.0));
            e.0 += 1;
            e.4 = e.4.min(d);
            match self.models.get(&o.model) {
                Some(Slot::Ready(m)) => {
                    e.1 += 1;
                    e.5 = (m.bounds.1 - m.bounds.0).length();
                    if d <= self.settings.reach(o, m.bounds) {
                        e.3 += 1;
                    }
                }
                Some(Slot::Failed) => e.2 += 1,
                _ => {}
            }
        }
        // The trees' heights over the terrain cells under them (only cells
        // loaded with collision answer).
        let mut rise: Vec<f32> = self
            .index
            .objects
            .iter()
            .filter(|o| {
                o.entity & world::TREE_ENTITIES == world::TREE_ENTITIES
                    && o.position.distance(eye) <= radius
            })
            .filter_map(|o| {
                let from = o.position + Vec3::Y * 100.0;
                let cell = |k| !matches!(k, crate::physics::StaticKey::Cell(_));
                let (t, _) = self
                    .physics
                    .cast_ray_skipping(from, Vec3::NEG_Y, 300.0, cell)?;
                Some(o.position.y - (from.y - t))
            })
            .collect();
        rise.sort_by(f32::total_cmp);
        if !rise.is_empty() {
            let n = rise.len();
            let mut abs: Vec<f32> = rise.iter().map(|r| r.abs()).collect();
            abs.sort_by(f32::total_cmp);
            eprintln!(
                "foliage trees over the ground: {n} measured, |rise| median {:.1} p90 {:.1} m; above 1 m {}, below -1 m {}; lowest {:.1}, highest {:.1}",
                abs[n / 2],
                abs[n * 9 / 10],
                rise.iter().filter(|&&r| r > 1.0).count(),
                rise.iter().filter(|&&r| r < -1.0).count(),
                rise[0],
                rise[n - 1]
            );
        }
        let mut placed: Vec<_> = placed.into_iter().collect();
        placed.sort_by_key(|p| std::cmp::Reverse(p.1.0));
        eprintln!(
            "foliage at {:.0},{:.0},{:.0}: {} stems placed within {radius} m",
            eye.x,
            eye.y,
            eye.z,
            placed.len()
        );
        for (s, (n, ready, failed, reach, near, size)) in placed.iter().take(60) {
            let (model, bounds) = shapes.get(s).copied().unwrap_or_default();
            eprintln!(
                "foliage placed {s}: {n} (ready {ready}, failed {failed}, in reach {reach}) nearest {near:.0} m size {size:.1} m model {model:08x} bounds {bounds:.1?}"
            );
        }
        // stem, how -> count, nearest, asset type
        let mut unplaced: HashMap<(String, char), (usize, f32, u32)> = HashMap::new();
        for (e, (n, how, kind)) in names {
            if matches!(how, 'm' | 'p') {
                continue;
            }
            let Some(m) = self.index.members.get(e) else {
                continue;
            };
            let d = m.position.distance(eye);
            if d > radius {
                continue;
            }
            let u = unplaced
                .entry((crate::world::member_stem(n).to_lowercase(), *how))
                .or_insert((0, f32::MAX, *kind));
            u.0 += 1;
            u.1 = u.1.min(d);
        }
        let mut unplaced: Vec<_> = unplaced.into_iter().collect();
        unplaced.sort_by_key(|p| std::cmp::Reverse(p.1.0));
        for ((s, how), (n, near, kind)) in unplaced.iter().take(60) {
            eprintln!(
                "foliage unplaced {s} [{how}]: {n} nearest {near:.0} m asset type {kind:08x}"
            );
        }
    }

    /// The foliage last [drawn](Self::draw) from `eye` that is large close
    /// to it ([`crate::close_foliage`]): the trees' stand-ins, the ground
    /// scatter (all of it: which is leaves is not known here, so the line
    /// says whether it is a cut-out) and the trees' and plants' own models.
    /// Those knocked loose, the merged batches, and placed plants neither
    /// labelled as trees nor with both sets of leaves are left out.
    pub fn close_foliage(
        &self,
        materials: &MaterialCache,
        eye: Vec3,
        frustum: &Frustum,
    ) -> Vec<Close> {
        let mut out = Vec::new();
        for (trees, gpu) in self.stood_in.iter().zip(&self.far_trees) {
            let Some(gpu) = gpu else { continue };
            for &(i, opacity) in trees {
                let o = &self.index.objects[i];
                let middle = o.position + Vec3::Y * gpu.middle;
                // Its card faces the eye, upright through its base.
                let side = (eye.x - middle.x).hypot(eye.z - middle.z);
                let up = ((eye.y - middle.y).abs() - gpu.half.1).max(0.0);
                let d = side.hypot(up);
                let fill = close_foliage::fill(2.0 * gpu.half.0.max(gpu.half.1), d);
                if fill < close_foliage::LARGE || !frustum.sees(middle, gpu.radius) {
                    continue;
                }
                let model = match self.models.get(&o.model) {
                    Some(Slot::Ready(_)) => "loaded",
                    Some(Slot::Loading) => "loading",
                    Some(Slot::Failed) => "failed to load",
                    None => "not asked for",
                };
                out.push(Close {
                    kind: Kind::StandIn,
                    id: o.entity.into(),
                    fill,
                    line: format!(
                        "foliage close: tree stand-in (a flat card facing the camera) of {:08x} at [{:.0}, {:.0}] {d:.1} m off, {:.1} m wide, {:.1} m high, opacity {opacity:.2}; its model {:08x} is {model}, its fade distance {:.0} m now of {:.0} m",
                        o.entity,
                        o.position.x,
                        o.position.z,
                        2.0 * gpu.half.0,
                        2.0 * gpu.half.1,
                        o.model,
                        self.tree_fade(i),
                        self.settings.reach_limit(o),
                    ),
                });
            }
        }
        for (cell, slot) in &self.scatter {
            let Slot::Ready(clumps) = slot else { continue };
            for c in clumps {
                if self.hide_grass && c.cut_out {
                    continue;
                }
                let texture = (materials.material_textures_held(c.material).first())
                    .copied()
                    .unwrap_or(0);
                let large = (c.instances.chunks(CLUMP_RUN).zip(&c.bounds))
                    .filter(|(_, (centre, r))| centre.distance(eye) <= close_foliage::REACH + r)
                    .flat_map(|(run, _)| run)
                    .filter(|m| {
                        let at = m.w_axis.truncate();
                        at.distance(eye) <= self.settings.scatter_distance
                            && frustum.sees(at, CLUMP_RADIUS)
                            && clump_fades(frustum.depth(at), c.fade).is_some()
                    })
                    .map(|m| {
                        let (d, size) = close_foliage::box_from(*m, c.size, eye);
                        (close_foliage::fill(size, d), d, size, m)
                    })
                    .filter(|l| l.0 >= close_foliage::LARGE);
                out.extend(large.map(|(fill, d, size, m)| Close {
                    kind: Kind::Scatter,
                    id: close_foliage::place_id(m.w_axis.truncate()),
                    fill,
                    line: format!(
                        "foliage close: ground scatter of cell {cell:08x}, texture {texture:08x} ({}), at [{:.0}, {:.0}] {d:.1} m off, {size:.1} m across at scale {:.2}",
                        if c.cut_out { "a cut-out" } else { "not a cut-out" },
                        m.w_axis.x,
                        m.w_axis.z,
                        m.x_axis.truncate().length(),
                    ),
                }));
            }
        }
        for (i, _) in self.near(eye, close_foliage::REACH) {
            let o = &self.index.objects[i];
            let Some(m) = self.object_model(i) else {
                continue;
            };
            let tree = world::tree_species(o.entity).is_some();
            let sets = close_foliage::has_wind_sets(m);
            let destroyed = self.destroyed.contains(&i);
            if !(tree || sets || self.index.is_tree(StaticKey::Object(i)))
                || self.hidden.contains(&o.model)
                || destroyed && !m.has_wreck()
                || !m.tiny_members.is_empty()
                || tree && o.position.distance(eye) > self.tree_fade(i)
            {
                continue;
            }
            let at = Mat4::from_rotation_translation(o.rotation, o.position);
            let (lo, hi) = m.bounds;
            let (d, size) = close_foliage::box_from(at, m.bounds, eye);
            let fill = close_foliage::fill(size, d);
            if fill < close_foliage::LARGE
                || !frustum.sees(
                    at.transform_point3((lo + hi) * 0.5),
                    (hi - lo).length() * 0.5,
                )
            {
                continue;
            }
            out.push(Close {
                kind: Kind::Model,
                id: o.entity.into(),
                fill,
                line: format!(
                    "foliage close: model {:08x} of placed object {:08x}{} at [{:.0}, {:.0}] {d:.1} m off its box, {size:.1} m across{}",
                    o.model,
                    o.entity,
                    if destroyed { " (destroyed)" } else { "" },
                    o.position.x,
                    o.position.z,
                    // By its nodes' names: which pieces hang on them is
                    // not looked at. A wreck is other pieces.
                    if sets && !destroyed {
                        ", its swaying leaves hidden"
                    } else {
                        ""
                    },
                ),
            });
        }
        out
    }

    /// The fade distance tree `i` is drawn by now: its species', or its
    /// own while that grows in ([`TREE_FADE_GROWTH`]).
    fn tree_fade(&self, i: usize) -> f32 {
        (self.tree_fades.get(&i).copied())
            .unwrap_or_else(|| self.settings.reach_limit(&self.index.objects[i]))
    }

    /// Whether tree `i` was brought down: knocked loose, destroyed, or what
    /// was left of it taken away.
    fn felled_tree(&self, i: usize) -> bool {
        self.knocked.contains_key(&i) || self.taken.contains(&i) || self.destroyed.contains(&i)
    }

    /// Whether placed object `i` is drawn by its own model from `eye` (in
    /// range and loaded), whether or not it is in view.
    fn member_drawn(&self, i: usize, eye: Vec3) -> bool {
        let o = &self.index.objects[i];
        let d = o.position.distance(eye);
        match self.models.get(&o.model) {
            Some(Slot::Ready(m)) if m.tiny_members.is_empty() => {
                d <= self.settings.reach(o, m.bounds)
            }
            _ => false,
        }
    }

    /// The place of the loaded clump of grass (a cut-out mesh, not litter
    /// or stones) nearest `eye` of those `from` to `to` metres off.
    pub fn grass_near(&self, eye: Vec3, from: f32, to: f32) -> Option<Vec3> {
        self.scatter
            .values()
            .filter_map(|s| match s {
                Slot::Ready(clumps) => Some(clumps),
                _ => None,
            })
            .flatten()
            .filter(|c| c.cut_out)
            .flat_map(|c| &c.instances)
            .map(|m| m.w_axis.truncate())
            .filter(|at| (from..=to).contains(&at.distance(eye)))
            .min_by(|a, b| a.distance(eye).total_cmp(&b.distance(eye)))
    }

    /// Queues each clump mesh once, instanced at its instances in range
    /// and in view. Returns the instances drawn.
    fn draw_scatter(
        &self,
        backend: &mut dyn RenderBackend,
        queue: &mut DrawQueue,
        eye: Vec3,
        frustum: &Frustum,
    ) -> Result<usize, BackendError> {
        let mut drawn = 0;
        let mut near: Vec<Mat4> = Vec::new();
        for slot in self.scatter.values() {
            let Slot::Ready(clumps) = slot else { continue };
            for c in clumps {
                if self.hide_grass && c.cut_out {
                    continue;
                }
                // Each mesh's instances stop where it has faded away (50 m
                // of depth for most of the grass, 30-40 m for the rest),
                // within the scatter reach.
                let reach = self.settings.scatter_distance;
                let reach2 = reach * reach;
                let in_view = |m: &&Mat4| {
                    let at = m.w_axis.truncate();
                    at.distance_squared(eye) <= reach2 && frustum.sees(at, CLUMP_RADIUS)
                };
                // Whole, then where an opaque mesh is blended away.
                let turns = [
                    Some((c.material, c.translucent)),
                    c.fading.map(|m| (m, true)),
                ];
                for (turn, (material, translucent)) in turns.into_iter().flatten().enumerate() {
                    near.clear();
                    // Most runs of instances have none to draw: they are
                    // left without looking at each one.
                    let runs = c.instances.chunks(CLUMP_RUN).zip(&c.bounds);
                    for (run, &bounds) in runs {
                        if clumps_out(bounds, eye, reach, frustum, c.fade) {
                            continue;
                        }
                        near.extend(run.iter().filter(in_view).filter(|m| {
                            match clump_fades(frustum.depth(m.w_axis.truncate()), c.fade) {
                                Some(fades) => c.fading.is_none() || fades == (turn == 1),
                                None => false,
                            }
                        }));
                    }
                    if near.is_empty() {
                        continue;
                    }
                    drawn += near.len();
                    let instances = backend.set_skin(&near)?;
                    queue.push(Primitive {
                        call: DrawCall {
                            material,
                            topology: Topology::TriangleList,
                            vertex_buffer: c.vertex_buffer,
                            geometry: Geometry::Indexed {
                                buffer: c.index_buffer,
                                first: 0,
                                count: c.count,
                                base_vertex: 0,
                            },
                            world: Mat4::IDENTITY,
                            skin: None,
                            instances: Some(instances),
                            uv_offset: [0.0; 2],
                            tint: [1.0; 4],
                            beams_lit: false,
                            moved: false,
                            surface: m2_render::SurfaceOverride::NONE,
                        },
                        layer: Layer::WORLD,
                        translucent,
                        sort_origin: near[0].w_axis.truncate(),
                        user: 0,
                    });
                }
            }
        }
        Ok(drawn)
    }
}

impl World {
    /// Queues each species' far stand-in once per range, instanced at its
    /// trees in `far` (object indices and the stand-in's opacity there
    /// ([`stand_in_opacity`]), by species) that are in view: the parts
    /// turned about the vertical to face `eye`, the cap turned with its
    /// tree. Returns the trees drawn.
    fn draw_far_trees(
        &self,
        backend: &mut dyn RenderBackend,
        queue: &mut DrawQueue,
        eye: Vec3,
        frustum: &Frustum,
        far: &[Vec<(usize, f32)>],
    ) -> Result<usize, BackendError> {
        let mut drawn = 0;
        let mut facing: Vec<Mat4> = Vec::new();
        let mut placed: Vec<Mat4> = Vec::new();
        for (trees, gpu) in far.iter().zip(&self.far_trees) {
            let Some(gpu) = gpu else { continue };
            facing.clear();
            placed.clear();
            for &(i, opacity) in trees {
                let o = &self.index.objects[i];
                if !frustum.sees(o.position + Vec3::Y * gpu.middle, gpu.radius) {
                    continue;
                }
                let to_eye = eye - o.position;
                let turn = Quat::from_rotation_y(to_eye.x.atan2(to_eye.z));
                facing.push(m2_render::instance_with_opacity(
                    Mat4::from_rotation_translation(turn, o.position),
                    opacity,
                ));
                placed.push(m2_render::instance_with_opacity(
                    Mat4::from_rotation_translation(o.rotation, o.position),
                    opacity,
                ));
            }
            if facing.is_empty() {
                continue;
            }
            drawn += facing.len();
            for (k, &(first, count, material, translucent)) in gpu.ranges.iter().enumerate() {
                let at = if k == 0 { &facing } else { &placed };
                let instances = backend.set_skin(at)?;
                queue.push(Primitive {
                    call: DrawCall {
                        material,
                        topology: Topology::TriangleList,
                        vertex_buffer: gpu.vertex_buffer,
                        geometry: Geometry::Indexed {
                            buffer: gpu.index_buffer,
                            first,
                            count,
                            base_vertex: 0,
                        },
                        world: Mat4::IDENTITY,
                        skin: None,
                        instances: Some(instances),
                        uv_offset: [0.0; 2],
                        tint: [1.0; 4],
                        beams_lit: false,
                        moved: false,
                        surface: m2_render::SurfaceOverride::NONE,
                    },
                    layer: Layer::WORLD,
                    translucent,
                    sort_origin: at[0].w_axis.truncate(),
                    user: 0,
                });
            }
        }
        Ok(drawn)
    }
}

/// The box of `vertices` in the simple layout (position first).
fn simple_bounds(vertices: &[u8]) -> (Vec3, Vec3) {
    let at = |v: &[u8]| {
        let f = |k: usize| f32::from_le_bytes([v[k], v[k + 1], v[k + 2], v[k + 3]]);
        Vec3::new(f(0), f(4), f(8))
    };
    vertices
        .chunks_exact(world::SIMPLE_STRIDE)
        .map(at)
        .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), p| {
            (lo.min(p), hi.max(p))
        })
}

/// How many of a clump mesh's instances are culled together.
const CLUMP_RUN: usize = 32;

/// The sphere round the middle of the box of `instances`' places.
fn places_bounds(instances: &[Mat4]) -> (Vec3, f32) {
    let places = || instances.iter().map(|m| m.w_axis.truncate());
    let lo = places().fold(Vec3::INFINITY, Vec3::min);
    let hi = places().fold(Vec3::NEG_INFINITY, Vec3::max);
    let centre = (lo + hi) * 0.5;
    let radius = places().fold(0.0, |r: f32, p| r.max(p.distance(centre)));
    (centre, radius)
}

/// Whether no instance within `bounds` can be drawn: all past `reach`, all
/// out of view, or all faded away.
fn clumps_out(
    bounds: (Vec3, f32),
    eye: Vec3,
    reach: f32,
    frustum: &Frustum,
    fade: Option<DepthFade>,
) -> bool {
    let (centre, radius) = bounds;
    // A metre over, against rounding.
    let radius = radius + 1.0;
    centre.distance(eye) - radius > reach
        || !frustum.sees(centre, radius + CLUMP_RADIUS)
        || clump_fades(frustum.depth(centre) - radius, fade).is_none()
}

/// How far a scatter clump reaches from its origin, metres, for culling
/// (grass and bushes; generous so nothing pops at the screen's edge).
const CLUMP_RADIUS: f32 = 4.0;

/// Whether a clump `depth` ahead of the eye is fading by any of it; `None`
/// once all of it is gone.
fn clump_fades(depth: f32, fade: Option<DepthFade>) -> Option<bool> {
    let Some(f) = fade else { return Some(false) };
    (depth - CLUMP_RADIUS < f.gone).then_some(depth + CLUMP_RADIUS > f.whole)
}

fn destroy_clumps(
    backend: &mut dyn RenderBackend,
    clumps: Vec<ClumpGpu>,
) -> Result<(), BackendError> {
    for c in clumps {
        backend.destroy_vertex_buffer(c.vertex_buffer)?;
        backend.destroy_index_buffer(c.index_buffer)?;
    }
    Ok(())
}

/// A ground material's cache key: its textures and the bits of its layer
/// coordinates.
fn ground_key(
    colour_map: Option<u32>,
    detail_map: Option<u32>,
    layers: &[(u32, [[f32; 4]; 2])],
    fade: Option<world::TerrainFade>,
) -> Vec<u32> {
    let mut key = vec![colour_map.unwrap_or(0), detail_map.unwrap_or(0)];
    for (t, rows) in layers {
        key.push(*t);
        key.extend(rows.iter().flatten().map(|f| f.to_bits()));
    }
    if let Some(f) = fade {
        key.extend(
            [
                f.global_start,
                f.global_end,
                f.detail_start,
                f.detail_end,
                f.tiling,
            ]
            .map(f32::to_bits),
        );
    }
    key
}

/// The material for ground `surface` fading by `fade`, with one hold on
/// it: the one in `cache` for the same textures and coordinates, else one
/// newly defined, kept there once every texture is known.
fn ground_id(
    cache: &mut HashMap<Vec<u32>, MaterialId>,
    backend: &mut dyn RenderBackend,
    materials: &mut MaterialCache,
    surface: &TerrainSurface,
    fade: Option<world::TerrainFade>,
) -> Result<MaterialId, BackendError> {
    let TerrainSurface::Ground {
        colour_map,
        detail_map,
        layers,
    } = surface
    else {
        unreachable!("only ground is made here");
    };
    let key = ground_key(*colour_map, *detail_map, layers, fade);
    if let Some(&m) = cache.get(&key)
        && materials.hold(m)
    {
        return Ok(m);
    }
    cache.remove(&key);
    let textures: Vec<u32> = surface.textures().iter().map(|&(t, _, _)| t).collect();
    let m = materials.define_held(
        backend,
        &ground_material(materials, *colour_map, *detail_map, layers, fade),
        &textures,
    )?;
    if textures.iter().all(|&t| materials.has_texture(t)) {
        cache.insert(key, m);
    }
    Ok(m)
}

/// Gives back one hold on each of `held`, returning the textures freed.
/// Ground whose material goes is dropped from `cache`: its id is handed to
/// the next material defined, which `hold` would take for it (#1645).
fn release_held(
    cache: &mut HashMap<Vec<u32>, MaterialId>,
    backend: &mut dyn RenderBackend,
    materials: &mut MaterialCache,
    held: Vec<MaterialId>,
) -> Result<Vec<u32>, BackendError> {
    let mut freed = Vec::new();
    for id in held {
        freed.extend(materials.release(backend, id)?);
    }
    cache.retain(|_, &mut m| materials.is_held(m));
    Ok(freed)
}

/// How ground is drawn (see [`MaterialDesc::ground`]): the cell's colour
/// map clamped over the cell, the detail map tiled up close, and the tiled
/// layers. Textures not yet loaded are left out. A cell's `fade` sets
/// where the map takes over, where the grain fades and how often it
/// repeats; without one (low-resolution tiles) the renderer's own and
/// [`DETAIL_TILE`] are used.
fn ground_material(
    materials: &MaterialCache,
    colour_map: Option<u32>,
    detail_map: Option<u32>,
    layers: &[(u32, [[f32; 4]; 2])],
    fade: Option<world::TerrainFade>,
) -> MaterialDesc {
    // `M2_GROUND=map` draws the colour map alone, `=nodetail` leaves the
    // detail grain out, `=nolayers` leaves the tiled layers out (to see
    // which of them speckles the ground).
    let mode = std::env::var("M2_GROUND").unwrap_or_default();
    let texture = colour_map.and_then(|t| materials.texture(t));
    let detail = detail_map
        .filter(|_| mode != "map" && mode != "nodetail")
        .and_then(|t| materials.texture(t));
    let layers = if mode == "map" || mode == "nolayers" {
        &layers[..0]
    } else {
        layers
    };
    let mut out = [None; 4];
    // A layer that failed to load would shift the weights onto the wrong
    // textures, so the layers stop at the first missing one.
    for (slot, (t, rows)) in out.iter_mut().zip(layers) {
        match materials.texture(*t) {
            Some((handle, _)) => {
                *slot = Some(TerrainLayer {
                    texture: handle,
                    uv: *rows,
                })
            }
            None => break,
        }
    }
    MaterialDesc {
        texture: texture.map(|t| t.0),
        color: if texture.is_some() {
            [1.0; 4]
        } else {
            [0.32, 0.42, 0.22, 1.0]
        },
        clamp: true,
        detail: detail.map(|(texture, _)| DetailMap {
            texture,
            // `M2_DETAIL_TILE=<metres>` tries another repeat.
            tile: std::env::var("M2_DETAIL_TILE")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(fade.map_or(DETAIL_TILE, |f| f.tiling)),
        }),
        layers: out,
        ground: true,
        ground_fade: fade.map(|f| f.ground()),
        ..MaterialDesc::default()
    }
}

fn tiles_under() -> bool {
    static UNDER: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *UNDER.get_or_init(|| std::env::var_os("M2_TILES_UNDER").is_some())
}

/// Names each piece of cell or tile `hash`, drawn with the materials
/// `ids` (one per surface), that is put up without one of its textures (one
/// that could not be read), a road or pavement piece with no base texture at
/// all or without the map its highlight goes by (issue 1646), or whose ground
/// draws with a material that doesn't hold its textures (an id freed and
/// taken by another material, issue 1645), so a wrong patch of ground seen in
/// play can be found in the log.
fn suspect_pieces(
    hash: u32,
    mesh: &TerrainMesh,
    ids: &[MaterialId],
    materials: &MaterialCache,
) -> Vec<String> {
    let mut out = Vec::new();
    for (i, (surface, &id)) in mesh.surfaces.iter().zip(ids).enumerate() {
        // A cell repeats records; the repeats draw nothing.
        if !mesh.ranges.iter().any(|r| r.2 == i) {
            continue;
        }
        let at = format!(
            "terrain {hash:08x} at [{:.0}, {:.0}]: piece {i}",
            mesh.origin.x, mesh.origin.z
        );
        let (what, wanted) = match surface {
            TerrainSurface::Surface(m) if m.flags & flags::HIDDEN != 0 => continue,
            // Its base colour; the other maps don't turn it grey.
            TerrainSurface::Surface(m) => (
                format!("road or pavement material {:08x}", m.name_hash),
                m.textures.iter().take(1).copied().collect::<Vec<_>>(),
            ),
            TerrainSurface::Ground { .. } => {
                let wanted: Vec<u32> = surface.textures().iter().map(|t| t.0).collect();
                let held = materials.material_textures_held(id);
                if wanted.iter().any(|t| !held.contains(t)) {
                    out.push(format!(
                        "{at} (ground) draws with material {}, which holds {held:08x?} and not its textures {wanted:08x?}",
                        id.0
                    ));
                }
                ("ground".to_owned(), wanted)
            }
        };
        let missing: Vec<u32> = wanted
            .into_iter()
            .filter(|&t| t != 0 && materials.texture(t).is_none())
            .collect();
        if !missing.is_empty() {
            out.push(format!(
                "{at} ({what}) draws without textures {missing:08x?}"
            ));
        }
        let (TerrainSurface::Surface(m), Some(drawn)) = (surface, materials.desc(id)) else {
            continue;
        };
        // By its record: a debug tint draws a textured one without its own.
        if crate::model::base_texture(m).is_none() {
            out.push(format!(
                "{at} ({what}) draws with no base texture; its record names {:08x?}",
                m.textures
            ));
        }
        // Without its map its highlight and reflection, if it has any, are
        // unmasked.
        let shines = drawn.reflection.is_some()
            || drawn
                .specular
                .is_some_and(|s| s.color.iter().any(|&c| c != 0.0));
        if shines
            && let Some(&map) = m.textures.get(1).filter(|&&t| t != 0)
            && drawn.specular.is_some_and(|s| s.map.is_none())
            && materials.texture(map).is_none()
        {
            out.push(format!(
                "{at} ({what}) draws without its highlight map {map:08x}"
            ));
        }
    }
    out
}

/// With `M2_LOG_TERRAIN=<hex hash>,...`, prints what a cell or tile
/// draws: each range's surface, material, whether it blends, triangles and
/// height span.
fn log_terrain(hash: u32, mesh: &TerrainMesh, gpu: &TerrainGpu, materials: &MaterialCache) {
    static WANTED: std::sync::OnceLock<HashSet<u32>> = std::sync::OnceLock::new();
    let wanted = WANTED.get_or_init(|| {
        std::env::var("M2_LOG_TERRAIN")
            .map(|v| {
                v.split(',')
                    .filter_map(|h| u32::from_str_radix(h.trim().trim_start_matches("0x"), 16).ok())
                    .collect()
            })
            .unwrap_or_default()
    });
    if !wanted.contains(&hash) {
        return;
    }
    let y = |v: u32| {
        let at = v as usize * world::TERRAIN_STRIDE + 4;
        f32::from_le_bytes(mesh.vertices[at..at + 4].try_into().expect("4 bytes"))
    };
    eprintln!(
        "terrain {hash:08x} at {:?}: {} ranges drawn of {}, {} triangles turned round",
        mesh.origin,
        gpu.ranges.len(),
        mesh.ranges.len(),
        mesh.flipped
    );
    for &(first, count, s) in &mesh.ranges {
        let tris = &mesh.indices[first as usize..(first + count) as usize];
        let (lo, hi) = tris
            .iter()
            .map(|&v| y(v) + mesh.origin.y)
            .fold((f32::MAX, f32::MIN), |(lo, hi), y| (lo.min(y), hi.max(y)));
        let drawn = gpu.ranges.iter().find(|r| r.0 == first);
        let what = match &mesh.surfaces[s] {
            TerrainSurface::Ground {
                colour_map, layers, ..
            } => format!(
                "ground (colour map {colour_map:08x?}, {} layers{})",
                layers.len(),
                colour_map
                    .filter(|&t| !materials.has_texture(t))
                    .map_or("", |_| ", colour map not loaded")
            ),
            TerrainSurface::Surface(m) => format!(
                "surface {:08x} flags {:04x} textures {:08x?}",
                m.name_hash, m.flags, m.textures
            ),
        };
        eprintln!(
            "  {} triangles, y {lo:.1}..{hi:.1}: {what}: {}",
            count / 3,
            drawn.map_or("not drawn".to_string(), |r| format!(
                "material {:?}{}",
                r.2,
                if r.3 { ", blends" } else { "" }
            ))
        );
    }
}

/// A 20 km square of translucent water at `level`, centred on the origin,
/// with `foam` along its shores.
/// The sea material's constants the game's water shader takes:
/// `constant0.x` (reflection strength), `R0` (reflectance facing the eye),
/// `constant0.z` (glint exponent) and the specular colour (taken grey).
/// The game's water material is not in its archives (PC round L), so
/// these are set from code there; fitted to footage of the night start
/// and a sunset ride (PC round K: the near and far night sea 59 and 13
/// against 52 and 9, the sunset glare 152 against 120 to 190, a dimmer
/// mirrored sky darkening the far sea as the game's does). Against the PC
/// clip's night bay the open sea already matched but the far sea was a
/// third too dark: the mirrored sky raised it 2.4 per 0.1 (PC round Y,
/// 21.5 at 0.3, 28.7 at 0.6, against 31.9), so it is 0.7.
/// The glint is tighter and stronger (power 150, strength 2.5) than the
/// earlier 40 and 1, which drew one smooth band: so it breaks into the
/// hard-edged glitter of the clip's moonlit and sunset sea (PC round V:
/// spread 59 and 76 against 64 and 80, its share of bright patches .23
/// against .21). `M2_SEA` sets
/// them as
/// `reflection,r0,power,glint[,body[,sky[,waves[,fade]]]]`, `body`
/// scaling the diffuse and ambient colours, `sky` the sky mirrored,
/// `waves` the waves' heights (the game's are set from code too) and
/// `fade` how soon short waves fade with distance (8 drawn so far; 1 if
/// the game's OOWavelengthScale is one over the wavelength).
#[derive(Clone, Copy, Debug, PartialEq)]
struct SeaConstants {
    reflection: f32,
    r0: f32,
    power: f32,
    glint: f32,
    body: f32,
    sky: f32,
    waves: f32,
    fade: f32,
}

impl SeaConstants {
    fn get() -> Self {
        let mut c = Self {
            reflection: 1.0,
            r0: 0.02,
            power: 150.0,
            glint: 2.5,
            body: 0.7,
            sky: 0.7,
            waves: 1.0,
            fade: 8.0,
        };
        if let Ok(v) = std::env::var("M2_SEA") {
            let f: Vec<f32> = v.split(',').filter_map(|s| s.trim().parse().ok()).collect();
            if f.len() >= 4 {
                c.reflection = f[0];
                c.r0 = f[1];
                c.power = f[2];
                c.glint = f[3];
            }
            if let Some(&b) = f.get(4) {
                c.body = b;
            }
            if let Some(&s) = f.get(5) {
                c.sky = s;
            }
            if let Some(&w) = f.get(6) {
                c.waves = w;
            }
            if let Some(&d) = f.get(7) {
                c.fade = d;
            }
        }
        c
    }
}

/// The game's water heights (its one `watr` asset), if it reads.
/// The game's human ragdoll ([`m2_assets::ragdoll`]): its model asset's
/// bones and joints, as the 360 builds every person's from it
/// (0x8218F980); `None`, logged, where it does not read.
pub fn human_ragdoll<R: std::io::Read + std::io::Seek>(
    source: &mut crate::assets::AssetSource<R>,
) -> Option<m2_assets::ragdoll::HumanRagdoll> {
    use m2_assets::ragdoll::{HumanRagdoll, RAGDOLL};
    let read = |data: &[u8]| -> Result<HumanRagdoll, String> {
        let u = m2_assets::Ucfx::parse(data).map_err(|e| e.to_string())?;
        let model = m2_assets::Model::parse(data).map_err(|e| e.to_string())?;
        let phy2 = u.top_level(*b"PHY2").ok_or("no PHY2")?;
        let p = m2_assets::Physics::parse(phy2).map_err(|e| e.to_string())?;
        HumanRagdoll::from_model(&model, &p).map_err(|e| e.to_string())
    };
    match source
        .asset(RAGDOLL, m2_assets::model::MODEL_TYPE)
        .map_err(|e| e.to_string())
        .and_then(|d| read(&d))
    {
        Ok(r) => {
            eprintln!(
                "ragdoll {RAGDOLL:08x}: {} bones, {:.1} kg ({:.1} kg built, the spine link's {} kg), {} joints",
                r.bones.len(),
                r.mass(),
                r.built_mass(),
                m2_assets::ragdoll::SPINE_LINK_MASS,
                r.joints.len()
            );
            Some(r)
        }
        Err(e) => {
            eprintln!("ragdoll {RAGDOLL:08x}: {e}; people go limp on their skeletons");
            None
        }
    }
}

fn water_heights<R: std::io::Read + std::io::Seek>(
    source: &mut crate::assets::AssetSource<R>,
) -> Option<WaterHeights> {
    let index = source.archive().index();
    let hash = index
        .assets()
        .iter()
        .find(|a| index.type_hash(a) == WATER_TYPE)
        .map(|a| a.name_hash)?;
    match source
        .asset(hash, WATER_TYPE)
        .map(|d| WaterHeights::parse(&d))
    {
        Ok(Ok(w)) => Some(w),
        Ok(Err(e)) => {
            eprintln!("water heights {hash:08x}: {e}");
            None
        }
        Err(e) => {
            eprintln!("water heights {hash:08x}: {e}");
            None
        }
    }
}

/// The water above the sea: a flat square at each point of the game's
/// water heights ([`WaterHeights`]) whose surface lies above the sea,
/// drawn as the sea is. Rivers, pools and lakes; the ground hides what
/// lies under it. `None` without the heights.
fn inland_water(
    backend: &mut dyn RenderBackend,
    water: Option<&WaterHeights>,
    sea_level: f32,
) -> Result<Option<(VertexBufferHandle, IndexBufferHandle, u32)>, BackendError> {
    let Some(water) = water else {
        return Ok(None);
    };
    let mut vertices: Vec<f32> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    for row in 0..water.rows {
        for column in 0..water.columns {
            let Some(corners) = water.corners(column, row) else {
                continue;
            };
            // The sea (and the land it lies under) reads the sea level;
            // cells with no water read far below it. A cell none of whose
            // corners rises above the sea is the sea's.
            if corners.iter().all(|&h| h <= sea_level + 0.5) {
                continue;
            }
            // The points are the corners of a surface running between
            // them ([`WaterHeights::surface`]): beside a dry point or the
            // sea it dives under the ground. Playtest 5 drew each point as
            // a flat square from it on towards +x and +z, which stood the
            // villa terrace's -17.6 over its walkway (ground under the
            // water there, `waterfit` example: 181 terrain vertices
            // against 13 between points). Inferred.
            let x = water.origin[0] + column as f32 * water.cell;
            let z = water.origin[1] + row as f32 * water.cell;
            water_cell(
                &mut vertices,
                &mut indices,
                [x, z, x + water.cell, z + water.cell],
                corners,
            );
        }
    }
    for (bounds, h) in missing_water() {
        water_square(&mut vertices, &mut indices, bounds, h);
    }
    if indices.is_empty() {
        return Ok(None);
    }
    water_mesh(backend, &vertices, &indices).map(Some)
}

/// Uploads a water surface in the simple layout, and its index count.
fn water_mesh(
    backend: &mut dyn RenderBackend,
    vertices: &[f32],
    indices: &[u32],
) -> Result<(VertexBufferHandle, IndexBufferHandle, u32), BackendError> {
    let vertex_count = (vertices.len() / 8) as u32;
    let bytes: Vec<u8> = vertices.iter().flat_map(|v| v.to_le_bytes()).collect();
    let vb = backend.create_vertex_buffer(
        &VertexBufferDesc {
            layout: world::simple_layout(),
            vertex_count,
            usage: BufferUsage::Static,
        },
        Some(&bytes),
    )?;
    let count = indices.len() as u32;
    let bytes: Vec<u8> = indices.iter().flat_map(|i| i.to_le_bytes()).collect();
    let ib = backend.create_index_buffer(
        &IndexBufferDesc {
            format: IndexFormat::U32,
            index_count: count,
            usage: BufferUsage::Static,
        },
        Some(&bytes),
    )?;
    Ok((vb, ib, count))
}

/// How far the sea reaches past the water heights' edge, metres: as far as
/// the plane that follows the camera reaches ([`sea_plane`]).
const SEA_REACH: f32 = 10_000.0;

/// The sea without the cells the water heights call dry
/// ([`WaterHeights::cell_dry`]), as points (x, z) and triangles wound as
/// [`sea_plane`]'s; `None` where no cell is dry (the plane does). A cell
/// with any wet point keeps its whole square of sea, and past the grid it
/// is all sea ([`Physics::sea_at`] holds the same for swimmers and boats).
///
/// Every edge is shared by whole triangles, round the grid too, so no
/// cracks show between them.
fn sea_with_gaps(water: &WaterHeights) -> Option<(Vec<[f32; 2]>, Vec<u32>)> {
    let (columns, rows) = (water.columns, water.rows);
    let cells = || (0..rows.saturating_sub(1)).flat_map(|r| (0..columns - 1).map(move |c| (c, r)));
    if !cells().any(|(c, r)| water.cell_dry(c, r)) {
        return None;
    }
    let place = |c: usize, r: usize| {
        [
            water.origin[0] + c as f32 * water.cell,
            water.origin[1] + r as f32 * water.cell,
        ]
    };
    let mut points: Vec<[f32; 2]> = (0..rows)
        .flat_map(|r| (0..columns).map(move |c| place(c, r)))
        .collect();
    let at = |c: usize, r: usize| (r * columns + c) as u32;
    let mut indices = Vec::new();
    for (c, r) in cells().filter(|&(c, r)| !water.cell_dry(c, r)) {
        let [a, b, d, e] = [at(c, r), at(c, r + 1), at(c + 1, r + 1), at(c + 1, r)];
        indices.extend([a, b, d, a, d, e]);
    }
    // Round the grid: from each outer corner a fan to the side after it,
    // and one triangle on to the next corner.
    let (low, high) = (place(0, 0), place(columns - 1, rows - 1));
    let first = points.len() as u32;
    points.extend([
        [low[0] - SEA_REACH, low[1] - SEA_REACH],
        [low[0] - SEA_REACH, high[1] + SEA_REACH],
        [high[0] + SEA_REACH, high[1] + SEA_REACH],
        [high[0] + SEA_REACH, low[1] - SEA_REACH],
    ]);
    let sides: [Vec<u32>; 4] = [
        (0..rows).map(|r| at(0, r)).collect(),
        (0..columns).map(|c| at(c, rows - 1)).collect(),
        (0..rows).rev().map(|r| at(columns - 1, r)).collect(),
        (0..columns).rev().map(|c| at(c, 0)).collect(),
    ];
    for (i, side) in sides.iter().enumerate() {
        let (corner, next) = (first + i as u32, first + (i as u32 + 1) % 4);
        for edge in side.windows(2) {
            indices.extend([corner, edge[1], edge[0]]);
        }
        indices.extend([corner, next, side[side.len() - 1]]);
    }
    Some((points, indices))
}

/// Uploads [`sea_with_gaps`] at `level`, and its index count; `None`
/// without the heights or a dry cell in them.
fn sea_gaps(
    backend: &mut dyn RenderBackend,
    water: Option<&WaterHeights>,
    level: f32,
) -> Result<Option<(VertexBufferHandle, IndexBufferHandle, u32)>, BackendError> {
    let Some(water) = water else {
        eprintln!("sea: no water heights read: drawn everywhere at {level:.1}");
        return Ok(None);
    };
    let Some((points, indices)) = sea_with_gaps(water) else {
        eprintln!("sea: no dry cell in the water heights: drawn everywhere at {level:.1}");
        return Ok(None);
    };
    let cells = (water.columns - 1) * (water.rows - 1);
    // The triangles round the grid: one a side's edge, and four.
    let round = 2 * (water.columns + water.rows - 2) + 4;
    eprintln!(
        "sea: at {level:.1}, left out of the {} of {cells} cells the water heights call dry",
        cells - (indices.len() / 3 - round) / 2
    );
    let vertices: Vec<f32> = points
        .iter()
        .flat_map(|&[x, z]| [x, level, z, 0.0, 1.0, 0.0, 0.0, 0.0])
        .collect();
    water_mesh(backend, &vertices, &indices).map(Some)
}

/// Water once added by hand where the grid, read two points early, had
/// none: the moat under the villa's bridge (VzaCon001), height and bounds
/// fitted by eye (round EA). Read right, the grid's own points there say
/// 17.51 at x -1536..-1472, z 3008..3104, the surface between them
/// spanning just that, so it is no longer added.
/// `M2_MOAT=x0,z0,x1,z1,h` still adds a square of water, for trying
/// spots by eye. As (x0, z0, x1, z1) bounds and height.
fn missing_water() -> Vec<([f32; 4], f32)> {
    match std::env::var("M2_MOAT").as_deref() {
        Ok("off") | Ok("") => Vec::new(),
        Ok(v) => {
            let f: Vec<f32> = v.split(',').filter_map(|p| p.trim().parse().ok()).collect();
            match f[..] {
                [x0, z0, x1, z1, h] => vec![([x0, z0, x1, z1], h)],
                _ => {
                    eprintln!("M2_MOAT: expected x0,z0,x1,z1,h");
                    Vec::new()
                }
            }
        }
        Err(_) => Vec::new(),
    }
}

/// A flat square of water over `bounds` (x0, z0, x1, z1) at height `h`,
/// in the simple layout (position, normal up, uv 0).
fn water_square(vertices: &mut Vec<f32>, indices: &mut Vec<u32>, bounds: [f32; 4], h: f32) {
    water_cell(vertices, indices, bounds, [h; 4]);
}

/// A cell of water over `bounds` (x0, z0, x1, z1) whose corners (x0, z0),
/// (x1, z0), (x1, z1), (x0, z1) stand at `heights`, in the simple layout
/// (position, normal up as the sea's, uv 0).
fn water_cell(
    vertices: &mut Vec<f32>,
    indices: &mut Vec<u32>,
    bounds: [f32; 4],
    heights: [f32; 4],
) {
    let [x0, z0, x1, z1] = bounds;
    let first = (vertices.len() / 8) as u32;
    for ((x, z), h) in [(x0, z0), (x1, z0), (x1, z1), (x0, z1)]
        .into_iter()
        .zip(heights)
    {
        vertices.extend([x, h, z, 0.0, 1.0, 0.0, 0.0, 0.0]);
    }
    indices.extend([first, first + 1, first + 2, first, first + 2, first + 3]);
}

pub fn sea_plane(
    backend: &mut dyn RenderBackend,
    materials: &mut MaterialCache,
    level: f32,
    foam: Option<m2_render::TextureHandle>,
) -> Result<(VertexBufferHandle, IndexBufferHandle, MaterialId), BackendError> {
    let sea = SeaConstants::get();
    let h = 10_000.0f32;
    let vertices: Vec<u8> = [(-h, h), (h, h), (h, -h), (-h, -h)]
        .iter()
        .flat_map(|&(x, z)| [x, level, z, 0.0, 1.0, 0.0, 0.0, 0.0])
        .flat_map(f32::to_le_bytes)
        .collect();
    let vb = backend.create_vertex_buffer(
        &VertexBufferDesc {
            layout: world::simple_layout(),
            vertex_count: 4,
            usage: BufferUsage::Static,
        },
        Some(&vertices),
    )?;
    let indices: Vec<u8> = [0u16, 1, 2, 0, 2, 3]
        .iter()
        .flat_map(|i| i.to_le_bytes())
        .collect();
    let ib = backend.create_index_buffer(
        &IndexBufferDesc {
            format: IndexFormat::U16,
            index_count: 6,
            usage: BufferUsage::Static,
        },
        Some(&indices),
    )?;
    let material = materials.define(
        backend,
        &MaterialDesc {
            // Deep blue-green; shallows are paler and show the bed.
            color: [0.05, 0.20, 0.30, 1.0],
            texture: foam,
            blend: BlendMode::Translucent,
            double_sided: true,
            water: true,
            specular: Some(Specular {
                color: [sea.glint; 3],
                power: sea.power,
                map: None,
            }),
            reflection: Some(Reflection {
                strength: sea.reflection,
                fresnel: Some(sea.r0),
            }),
            direct: [sea.body; 3],
            ambient: [sea.body; 3],
            water_sky: sea.sky,
            water_waves: sea.waves,
            water_fade: sea.fade,
            ..MaterialDesc::default()
        },
    )?;
    Ok((vb, ib, material))
}

pub use m2_render::Frustum;

/// The placed objects of models `models` (by `by_model`), in object
/// order whatever order the models come in: a `HashMap`'s iteration
/// order changes from run to run (its seed is per process), object order
/// doesn't.
fn in_object_order<'a, S: std::hash::BuildHasher>(
    models: impl Iterator<Item = &'a u32>,
    by_model: &HashMap<u32, Vec<usize>, S>,
) -> Vec<usize> {
    let mut out: Vec<usize> = models
        .flat_map(|h| by_model.get(h).into_iter().flatten().copied())
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Those of `knocked` with a piece within `reach` metres of `at`, less
/// `half` the object's size, in order.
fn knocked_within(
    knocked: &FastMap<usize, Vec<DebrisId>>,
    physics: &Physics,
    at: Vec3,
    reach: f32,
    half: impl Fn(usize) -> f32,
) -> Vec<usize> {
    let mut near: Vec<usize> = knocked
        .iter()
        .filter(|&(&i, pieces)| {
            pieces
                .iter()
                .filter_map(|&d| physics.debris_place(d))
                .any(|p| p.w_axis.truncate().distance(at) - half(i) <= reach)
        })
        .map(|(&i, _)| i)
        .collect();
    near.sort_unstable();
    near
}

#[cfg(test)]
mod tests {
    // The island tells its physics every terrain cell, so a point over one
    // still to come in is not taken for open sea.
    #[test]
    fn a_cell_not_yet_in_is_known_as_land_to_come() {
        use super::*;
        let mut index = WorldIndex::default();
        index.cells.insert(7, Vec3::new(400.0, 0.0, 0.0));
        let world = World::by_hand(index).unwrap();
        let ground = world.physics.ground_snapshot();
        assert!(ground.cell_unloaded(400.0, 0.0));
        assert!(!ground.cell_unloaded(0.0, 0.0));
    }

    // Issue 1645: a freed ground material's id is handed to the next
    // material, so the cache must not give it out for the old ground again.
    #[test]
    fn a_freed_ground_material_is_not_reused_for_its_old_ground() {
        use super::{ground_id, release_held};
        let mut backend = m2_render::NullBackend::new();
        let mut materials = crate::model::MaterialCache::new();
        let mut cache = std::collections::HashMap::new();
        let ground = |map| crate::world::TerrainSurface::Ground {
            colour_map: Some(map),
            detail_map: None,
            layers: Vec::new(),
        };
        let texture = crate::assets::DecodedTexture {
            width: 1,
            height: 1,
            finest: (1, 1),
            mips: vec![vec![1, 2, 3, 255]],
            alpha: false,
            linear: false,
            lod_bias: 0.0,
            flags: 0,
            solid: false,
        };
        let (mountain, other) = (ground(10), ground(11));

        // A cell loads, then is dropped: its material and texture go.
        materials
            .add_texture(&mut backend, 10, Some(&texture))
            .unwrap();
        let first = ground_id(&mut cache, &mut backend, &mut materials, &mountain, None).unwrap();
        let freed = release_held(&mut cache, &mut backend, &mut materials, vec![first]).unwrap();
        assert_eq!(freed, vec![10]);
        // Other ground takes the free id.
        materials
            .add_texture(&mut backend, 11, Some(&texture))
            .unwrap();
        let taken = ground_id(&mut cache, &mut backend, &mut materials, &other, None).unwrap();
        assert_eq!(taken, first);
        // The first cell loads again: a material of its own, holding its
        // own texture.
        materials
            .add_texture(&mut backend, 10, Some(&texture))
            .unwrap();
        let again = ground_id(&mut cache, &mut backend, &mut materials, &mountain, None).unwrap();
        assert_ne!(again, taken);
        let freed = release_held(&mut cache, &mut backend, &mut materials, vec![again]).unwrap();
        assert_eq!(freed, vec![10]);
    }

    // 0x821EF2C0: a 200 m tree's stand-in starts at 150 m, is half there
    // at 175 m and whole from 200 m.
    #[test]
    fn a_trees_stand_in_fades_in_over_the_last_quarter_of_its_fade() {
        use super::stand_in_opacity;
        assert_eq!(stand_in_opacity(100.0, 200.0), 0.0);
        assert_eq!(stand_in_opacity(150.0, 200.0), 0.0);
        assert!((stand_in_opacity(175.0, 200.0) - 0.5).abs() < 1e-6);
        assert_eq!(stand_in_opacity(200.0, 200.0), 1.0);
        assert_eq!(stand_in_opacity(400.0, 200.0), 1.0);
    }

    // 0x821F0938: a tree coming in 120 m off starts at 90 m and grows 1%
    // a frame, to its species' own distance and no further.
    #[test]
    fn a_trees_fade_grows_in_from_three_quarters_of_its_distance() {
        use super::{tree_fade_grown, tree_fade_start};
        let mut f = tree_fade_start(120.0);
        assert_eq!(f, 90.0);
        f = tree_fade_grown(f, 200.0);
        assert!((f - 90.9).abs() < 1e-4);
        let mut frames = 1;
        while f < 200.0 {
            f = tree_fade_grown(f, 200.0);
            frames += 1;
        }
        assert_eq!(f, 200.0);
        // ln(200 / 90) / ln(1.01): about 81 frames.
        assert_eq!(frames, 81);
    }
    use super::*;
    use m2_render::null::NullBackend;

    /// A world with nothing on the island, its loader thread played by the
    /// test: what it asks for comes out of the receiver, and what is sent
    /// into the sender arrives.
    fn bare_world(
        backend: &mut NullBackend,
        materials: &mut MaterialCache,
    ) -> (World, Receiver<Request>, Sender<Loaded>) {
        let (ask, asked) = channel();
        let (send, results) = channel();
        let loader = Loader {
            sent_textures: Arc::default(),
            requests: Some(ask),
            results,
            thread: None,
        };
        let sea = sea_plane(backend, materials, -36.0, None).unwrap();
        let world = World::of(Arc::default(), 0, WorldSettings::default(), loader, sea);
        (world, asked, send)
    }

    // The world made for tests goes through the memory log like one opened:
    // its objects counted, no bytes measured for an index not read.
    #[test]
    fn a_world_made_by_hand_is_in_the_memory_log() {
        let mut index = WorldIndex::default();
        index.objects.push(ObjectPlacement {
            entity: 7,
            model: 0,
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            named: false,
            fade: None,
            template: 0,
        });
        let world = World::by_hand(index).unwrap();
        assert_eq!(world.object_of_entity(7), Some(0));
        let all = world.memory(&mut Seen::default());
        let held = |name: &str| all.iter().find(|h| h.name == name).unwrap();
        let index = held("world index");
        assert_eq!((index.count, index.bytes), (1, 0));
        let tables = held("tables of placed objects");
        assert!(tables.count == 1 && tables.bytes > 0, "{tables:?}");
    }

    /// `World::open` measures what the index took and hands it on: it is
    /// what the memory log says of it.
    #[test]
    fn a_world_made_keeps_what_its_index_took_for_the_memory_log() {
        let mut backend = NullBackend::default();
        let mut materials = MaterialCache::new();
        let (bare, _asked, _send) = bare_world(&mut backend, &mut materials);
        let World { loader, sea, .. } = bare;
        let world = World::of(Arc::default(), 4096, WorldSettings::default(), loader, sea);
        let all = world.memory(&mut Seen::default());
        let index = all.iter().find(|h| h.name == "world index").unwrap();
        assert_eq!((index.count, index.bytes), (0, 4096));
    }

    #[test]
    fn the_memory_log_has_the_grounds_and_scatters_bytes() {
        let mut backend = NullBackend::default();
        let mut materials = MaterialCache::new();
        let (mut world, _asked, _send) = bare_world(&mut backend, &mut materials);
        let held = |world: &World, name: &str| {
            let all = world.memory(&mut Seen::default());
            let h = all.into_iter().find(|h| h.name == name).unwrap();
            (h.count, h.bytes)
        };
        let (vertex_buffer, index_buffer, material) = world.sea;
        assert_eq!(held(&world, "scatter cells"), (0, 0));
        let clump = ClumpGpu {
            vertex_buffer,
            index_buffer,
            count: 3,
            material,
            translucent: false,
            cut_out: true,
            fade: None,
            fading: None,
            size: (Vec3::ZERO, Vec3::ONE),
            instances: vec![Mat4::IDENTITY; 1000],
            bounds: Vec::new(),
        };
        world.scatter.insert(1, Slot::Ready(vec![clump]));
        let (n, bytes) = held(&world, "scatter cells");
        assert!(n == 1 && bytes > 64_000, "{bytes}");
        let ground = TerrainGpu {
            vertex_buffer,
            index_buffer,
            ranges: vec![(0, 3, material, false); 100],
            origin: Vec3::ZERO,
            held: vec![material; 100],
            level: CellLevel::default(),
        };
        world.cells.insert(2, Slot::Ready(ground));
        let (n, bytes) = held(&world, "ground cells and tiles");
        assert!(n == 1 && bytes > 1600, "{bytes}");
        // The patches and shading maps a cell goes by for its level.
        let Some(Slot::Ready(ground)) = world.cells.get_mut(&2) else {
            panic!("it is up");
        };
        ground.level.patches = vec![(Vec3::ZERO, 70.0, 0); 100];
        ground.level.textures = vec![11; 100];
        let more = (100 * size_of::<(Vec3, f32, u8)>() + 400) as u64;
        assert_eq!(held(&world, "ground cells and tiles"), (1, bytes + more));
        // Each tree whose model is in has a fade distance of its own.
        let (_, bytes) = held(&world, "tables of placed objects");
        world.tree_fades.extend((0..1000).map(|i| (i, 90.0)));
        let (_, grown) = held(&world, "tables of placed objects");
        assert!(grown >= bytes + 12_000, "{bytes}, then {grown}");
    }

    fn heights(columns: usize, rows: usize, dry: &[(usize, usize)]) -> WaterHeights {
        let mut heights = vec![-36.0; columns * rows];
        for &(c, r) in dry {
            heights[r * columns + c] = m2_assets::water::NO_WATER;
        }
        WaterHeights {
            columns,
            rows,
            cell: 32.0,
            origin: [-64.0, -48.0],
            heights,
            wet: Vec::new(),
        }
    }

    #[test]
    fn the_sea_is_drawn_once_everywhere_but_in_the_dry_cells() {
        // Five points by four; the four round cell (1, 1) are dry, and one
        // more, which alone dries no cell.
        let w = heights(5, 4, &[(1, 1), (2, 1), (1, 2), (2, 2), (4, 0)]);
        let (points, indices) = sea_with_gaps(&w).unwrap();
        let twice_area = |[a, b, c]: [[f32; 2]; 3]| {
            f64::from(b[0] - a[0]) * f64::from(c[1] - a[1])
                - f64::from(b[1] - a[1]) * f64::from(c[0] - a[0])
        };
        let triangles: Vec<[[f32; 2]; 3]> = indices
            .chunks(3)
            .map(|t| [t[0], t[1], t[2]].map(|i| points[i as usize]))
            .collect();
        // Wound as the sea plane's own two: (-h, h), (h, h), (h, -h).
        assert!(twice_area([[-1.0, 1.0], [1.0, 1.0], [1.0, -1.0]]) < 0.0);
        assert!(triangles.iter().all(|&t| twice_area(t) < 0.0));
        // As much as the whole square less the one dry cell.
        let sum: f64 = triangles.iter().map(|&t| -twice_area(t) / 2.0).sum();
        let whole = (128.0 + 20_000.0) * (96.0 + 20_000.0) - 32.0 * 32.0;
        assert!((sum - whole).abs() < 1.0, "{sum} {whole}");
        // And each place under just one triangle, or none where dry.
        let mut p = Physics::new();
        p.set_water(-36.0);
        p.set_inland(Arc::new(w));
        for (x, z) in [
            (-15.0, 1.3),
            (-31.0, -15.0),
            (-33.0, 1.3),
            (1.7, 1.3),
            (60.3, -47.1),
            (-63.1, 47.3),
            (70.3, 5.1),
            (-500.3, 41.7),
            (3.1, 900.7),
            (9_000.3, -9_500.7),
        ] {
            let over = triangles
                .iter()
                .filter(|&&[a, b, c]| {
                    let q = [x, z];
                    [[a, b, q], [b, c, q], [c, a, q]]
                        .iter()
                        .all(|&t| twice_area(t) < 0.0)
                })
                .count();
            let dry = (-32.0..0.0).contains(&x) && (-16.0..16.0).contains(&z);
            assert_eq!(over, usize::from(!dry), "at {x}, {z}");
            // Swimmers and boats go by the same.
            assert_eq!(p.sea_at(x, z), (!dry).then_some(-36.0), "at {x}, {z}");
        }
    }

    #[test]
    fn without_a_dry_cell_the_sea_stays_the_plane() {
        let mut backend = NullBackend::default();
        assert!(sea_with_gaps(&heights(3, 3, &[(1, 1)])).is_none());
        for w in [None, Some(&heights(3, 3, &[(1, 1)]))] {
            assert!(sea_gaps(&mut backend, w, -36.0).unwrap().is_none());
        }
        let all: Vec<_> = (0..9).map(|i| (i % 3, i / 3)).collect();
        let (_, _, count) = sea_gaps(&mut backend, Some(&heights(3, 3, &all)), -36.0)
            .unwrap()
            .unwrap();
        // Only what lies round the grid: 8 edges and 4 corners.
        assert_eq!(count, 12 * 3);
    }

    fn plain_texture() -> crate::assets::DecodedTexture {
        crate::assets::DecodedTexture {
            width: 1,
            height: 1,
            finest: (1, 1),
            mips: vec![vec![255; 4]],
            alpha: false,
            linear: false,
            lod_bias: 0.0,
            flags: 0,
            solid: false,
        }
    }

    fn road_material(texture: u32) -> m2_assets::model::Material {
        m2_assets::model::Material {
            name_hash: 1,
            constants: Default::default(),
            flags: 0,
            textures: vec![texture],
            technique: 0,
            surface: 0,
        }
    }

    /// A cell of one road piece drawn with texture `road` and one patch of
    /// ground coloured by `ground`.
    fn road_and_ground(road: u32, ground: u32) -> Box<TerrainMesh> {
        Box::new(TerrainMesh {
            vertices: vec![0; 3 * world::TERRAIN_STRIDE],
            indices: vec![0, 1, 2],
            surfaces: vec![
                TerrainSurface::Surface(road_material(road)),
                TerrainSurface::Ground {
                    colour_map: Some(ground),
                    detail_map: None,
                    layers: Vec::new(),
                },
            ],
            ranges: vec![(0, 3, 0), (0, 3, 1)],
            ..TerrainMesh::default()
        })
    }

    /// Has a prop's model alone hold `textures` as the loader has sent them,
    /// then lets it go, as the props' far models are freed: the world is not
    /// told.
    fn free_as_a_prop_does(
        world: &World,
        backend: &mut NullBackend,
        materials: &mut MaterialCache,
        textures: &[u32],
    ) {
        for &t in textures {
            world.loader.sent_textures.lock().unwrap().insert(t);
            materials
                .add_texture(backend, t, Some(&plain_texture()))
                .unwrap();
            let id = materials.material(backend, &road_material(t)).unwrap();
            assert_eq!(materials.release(backend, id).unwrap(), [t]);
        }
    }

    // The white street: a texture the loader had sent is freed by a prop's
    // model while the cell that draws with it is being read, so the loader
    // does not send it with the cell. The cell must not be put up without
    // it: the texture is read again.
    #[test]
    fn a_cell_waits_for_a_texture_freed_since_the_loader_sent_it() {
        let mut backend = NullBackend::new();
        let mut materials = MaterialCache::new();
        let (mut world, asked, send) = bare_world(&mut backend, &mut materials);
        let request = Request::Cell(5);
        world.cells.insert(5, Slot::Loading);
        world.in_flight.insert(request);
        free_as_a_prop_does(&world, &mut backend, &mut materials, &[7, 8]);

        send.send(Loaded::Terrain(request, Ok(road_and_ground(7, 8))))
            .unwrap();
        world.receive(&mut backend, &mut materials).unwrap();

        assert!(matches!(world.cells.get(&5), Some(Slot::Loading)));
        assert!(world.in_flight.contains(&request));
        assert_eq!(asked.try_iter().collect::<Vec<_>>(), [request]);
        assert!(world.loader.sent_textures.lock().unwrap().is_empty());

        // The loader's answer: the textures, then the cell.
        for t in [7, 8] {
            send.send(Loaded::Texture(t, Some(plain_texture())))
                .unwrap();
        }
        send.send(Loaded::Terrain(request, Ok(road_and_ground(7, 8))))
            .unwrap();
        world.receive(&mut backend, &mut materials).unwrap();

        let Some(Slot::Ready(cell)) = world.cells.get(&5) else {
            panic!("the cell is not up");
        };
        for (&(_, _, material, _), t) in cell.ranges.iter().zip([7, 8]) {
            let drawn = backend.material(material).texture;
            assert!(drawn.is_some());
            assert_eq!(drawn, materials.texture(t).map(|t| t.0));
        }
        assert!(!world.in_flight.contains(&request));
    }

    // A tile is asked for outside the reads in flight, and a cell dropped
    // while it was read is not asked for again.
    #[test]
    fn only_wanted_ground_is_read_again_for_a_freed_texture() {
        let mut backend = NullBackend::new();
        let mut materials = MaterialCache::new();
        let (mut world, asked, send) = bare_world(&mut backend, &mut materials);
        world.tiles.insert(3, Slot::Loading);
        world.in_flight.insert(Request::Cell(5));
        free_as_a_prop_does(&world, &mut backend, &mut materials, &[7, 8]);

        send.send(Loaded::Terrain(Request::Cell(5), Ok(road_and_ground(7, 8))))
            .unwrap();
        send.send(Loaded::Terrain(Request::Tile(3), Ok(road_and_ground(7, 8))))
            .unwrap();
        world.receive(&mut backend, &mut materials).unwrap();

        assert_eq!(asked.try_iter().collect::<Vec<_>>(), [Request::Tile(3)]);
        assert!(!world.cells.contains_key(&5));
        assert!(world.in_flight.is_empty());
        assert!(matches!(world.tiles.get(&3), Some(Slot::Loading)));
    }

    #[test]
    fn scatter_waits_for_a_texture_freed_since_the_loader_sent_it() {
        let mut backend = NullBackend::new();
        let mut materials = MaterialCache::new();
        let (mut world, asked, send) = bare_world(&mut backend, &mut materials);
        let request = Request::Scatter(5);
        world.scatter.insert(5, Slot::Loading);
        world.in_flight.insert(request);
        free_as_a_prop_does(&world, &mut backend, &mut materials, &[7]);

        let found = crate::scatter::CellScatter {
            meshes: vec![crate::scatter::ClumpMesh {
                vertices: vec![0; 3 * world::SIMPLE_STRIDE],
                indices: vec![0, 1, 2],
                material: road_material(7),
                fade: [0.0; 2],
                instances: vec![Mat4::IDENTITY],
            }],
        };
        send.send(Loaded::Scatter(5, Ok(found))).unwrap();
        world.receive(&mut backend, &mut materials).unwrap();

        assert!(matches!(world.scatter.get(&5), Some(Slot::Loading)));
        assert_eq!(asked.try_iter().collect::<Vec<_>>(), [request]);
        assert!(world.loader.sent_textures.lock().unwrap().is_empty());
    }

    // What the log names: ground drawing with a material that isn't its
    // own (issue 1645), and a piece whose texture could not be read.
    #[test]
    fn ground_drawing_another_materials_textures_is_named() {
        let mut backend = NullBackend::new();
        let mut materials = MaterialCache::new();
        for t in [7, 8, 9] {
            materials
                .add_texture(&mut backend, t, Some(&plain_texture()))
                .unwrap();
        }
        let mesh = road_and_ground(7, 8);
        let road = materials.material(&mut backend, &road_material(7)).unwrap();
        let own = materials
            .define_held(&mut backend, &Default::default(), &[8])
            .unwrap();
        assert!(suspect_pieces(5, &mesh, &[road, own], &materials).is_empty());

        let other = materials.material(&mut backend, &road_material(9)).unwrap();
        let lines = suspect_pieces(5, &mesh, &[road, other], &materials);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("piece 1 (ground)"), "{lines:?}");

        materials.add_texture(&mut backend, 10, None).unwrap();
        let mesh = road_and_ground(10, 8);
        let lines = suspect_pieces(5, &mesh, &[road, own], &materials);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("draws without textures"), "{lines:?}");
    }

    // A road can still be put up pale (issue 1646): one whose texture could
    // not be read is not read again, and draws the flat grey at any distance.
    #[test]
    fn a_road_whose_texture_cannot_be_read_draws_flat_grey_and_is_named() {
        let mut backend = NullBackend::new();
        let mut materials = MaterialCache::new();
        let (mut world, asked, send) = bare_world(&mut backend, &mut materials);
        let request = Request::Cell(5);
        world.cells.insert(5, Slot::Loading);
        world.in_flight.insert(request);
        send.send(Loaded::Texture(7, None)).unwrap();
        send.send(Loaded::Texture(8, Some(plain_texture())))
            .unwrap();
        send.send(Loaded::Terrain(request, Ok(road_and_ground(7, 8))))
            .unwrap();
        world.receive(&mut backend, &mut materials).unwrap();

        assert_eq!(asked.try_iter().count(), 0);
        let Some(Slot::Ready(cell)) = world.cells.get(&5) else {
            panic!("the cell is not up");
        };
        let road = backend.material(cell.ranges[0].2);
        assert!(road.texture.is_none());
        assert_eq!(road.color[..3], [0.6; 3]);
        let lines = suspect_pieces(5, &road_and_ground(7, 8), &cell.held, &materials);
        assert_eq!(
            lines,
            [
                "terrain 00000005 at [0, 0]: piece 0 (road or pavement material 00000001) draws without textures [00000007]"
            ]
        );
    }

    // Two pale roads the log used to pass over: a record that names no base
    // texture, and one whose highlight map could not be read.
    #[test]
    fn a_road_with_no_base_texture_or_highlight_map_is_named() {
        let mut backend = NullBackend::new();
        let mut materials = MaterialCache::new();
        materials
            .add_texture(&mut backend, 7, Some(&plain_texture()))
            .unwrap();
        materials.add_texture(&mut backend, 9, None).unwrap();
        let mut lines = |record: &m2_assets::model::Material| {
            let id = materials.overlay_material(&mut backend, record).unwrap();
            let mesh = TerrainMesh {
                surfaces: vec![TerrainSurface::Surface(record.clone())],
                ranges: vec![(0, 3, 0)],
                ..TerrainMesh::default()
            };
            suspect_pieces(5, &mesh, &[id], &materials)
        };

        let mut bare = road_material(0);
        for textures in [vec![], vec![0, 7]] {
            bare.textures = textures;
            let named = lines(&bare);
            assert_eq!(named.len(), 1, "{named:?}");
            assert!(named[0].contains("draws with no base texture"), "{named:?}");
        }

        let mut shiny = road_material(7);
        shiny.technique = m2_assets::name_hash("PgDiffSpecFP");
        shiny.textures = vec![7, 9];
        shiny.constants[3] = 1.0;
        let named = lines(&shiny);
        assert_eq!(named.len(), 1, "{named:?}");
        assert!(
            named[0].contains("draws without its highlight map 00000009"),
            "{named:?}"
        );

        // Nor is one with its maps, that names none for its highlight, or
        // whose highlight is black.
        for textures in [vec![7, 7], vec![7]] {
            shiny.textures = textures;
            assert!(lines(&shiny).is_empty());
        }
        shiny.textures = vec![7, 9];
        shiny.constants[3] = 0.0;
        assert!(lines(&shiny).is_empty());
        // But its reflection goes by the map too.
        shiny.technique = m2_assets::name_hash("PgDiffSpecReflFP");
        shiny.constants[14] = 0.5;
        assert_eq!(lines(&shiny).len(), 1);
    }

    /// A road with a highlight: base 7, specular 11, normal 12, over ground
    /// coloured by 8. Its one patch is 70 m round, at the origin.
    fn shiny_road() -> (m2_assets::model::Material, Box<TerrainMesh>) {
        let mut road = road_material(7);
        road.technique = m2_assets::name_hash("PgDiffSpecNormFP");
        road.textures = vec![7, 11, 12];
        road.constants[3] = 1.0;
        let mut mesh = road_and_ground(7, 8);
        mesh.surfaces[0] = TerrainSurface::Surface(road.clone());
        mesh.patches = vec![(Vec3::ZERO, 70.0)];
        (road, mesh)
    }

    /// A shading map read at `level`: one black colour at level 3, as
    /// `Texture::solid_at` gives it, else pixels of its own.
    fn shading_map(level: u8) -> crate::assets::DecodedTexture {
        let solid = level == 3;
        crate::assets::DecodedTexture {
            mips: vec![vec![if solid { 0 } else { 99 }; 4]],
            solid,
            linear: true,
            ..plain_texture()
        }
    }

    /// A world with [`shiny_road`]'s cell, 5, at the origin, sent with its
    /// textures but not yet received.
    fn world_with_a_shiny_road(
        backend: &mut NullBackend,
        materials: &mut MaterialCache,
    ) -> (World, Sender<Loaded>) {
        let (mut world, _, send) = bare_world(backend, materials);
        world.index = Arc::new(WorldIndex {
            cells: HashMap::from([(5, Vec3::ZERO)]),
            ..WorldIndex::default()
        });
        world.cells.insert(5, Slot::Loading);
        world.in_flight.insert(Request::Cell(5));
        for t in [7, 8] {
            (send.send(Loaded::Texture(t, Some(plain_texture())))).unwrap();
        }
        for t in [11, 12] {
            (send.send(Loaded::Texture(t, Some(shading_map(0))))).unwrap();
        }
        send.send(Loaded::Terrain(Request::Cell(5), Ok(shiny_road().1)))
            .unwrap();
        (world, send)
    }

    fn road_of(world: &World, backend: &NullBackend) -> MaterialDesc {
        let Some(Slot::Ready(cell)) = world.cells.get(&5) else {
            panic!("the cell is not up");
        };
        backend.material(cell.ranges[0].2)
    }

    // Distant roads (issue 1646): a road's specular and normal maps go by
    // the quality level of its cell, solid at the coarsest, and are its own
    // again up close. Its picture and the ground's stay whole.
    #[test]
    fn a_far_roads_shading_maps_go_solid_and_come_back() {
        let mut backend = NullBackend::new();
        let mut materials = MaterialCache::new();
        let (mut world, _send) = world_with_a_shiny_road(&mut backend, &mut materials);
        // Q2, Q1 and Q0 (160, 60 and 20 m) plus the patch's 70 m, and 7 m
        // more to go coarser.
        for (x, level, read) in [
            (900.0, 3, true),
            (231.0, 3, false),
            (229.0, 2, true),
            (236.0, 2, false),
            (129.0, 1, true),
            (89.0, 0, true),
            (96.0, 0, false),
            (98.0, 1, true),
            (238.0, 3, true),
        ] {
            let eye = Vec3::new(x, 0.0, 0.0);
            world.update(&mut backend, &mut materials, eye).unwrap();
            let mut asked = materials.relevel_with(&mut backend, shading_map);
            asked.sort_unstable();
            let expected: &[_] = &[(11, level), (12, level)];
            assert_eq!(asked, if read { expected } else { &[] }, "at {x} m");

            let road = road_of(&world, &backend);
            let map = materials.uploaded(11).unwrap();
            assert_eq!(map.solid, level == 3, "at {x} m");
            // Never without its map, which shines whole.
            assert_eq!(road.specular.unwrap().map, Some(map.handle));
            let normal = materials.uploaded(12).unwrap().handle;
            assert_eq!(road.normal_map.unwrap().texture, normal);
            for t in [7, 8] {
                assert_eq!(materials.wanted_level(t), Some(0));
                assert_eq!(materials.texture_level(t), Some(0));
            }
        }

        // The cell gives its holds back as it goes.
        materials.hold_levels(&[11], 3);
        let Some(Slot::Ready(cell)) = world.cells.remove(&5) else {
            panic!("the cell is not up");
        };
        world
            .free_terrain(&mut backend, &mut materials, cell)
            .unwrap();
        for t in [7, 8, 11, 12] {
            assert!(!materials.has_texture(t));
        }
    }

    // A cell is at the finest level any of its patches asks for, and a map
    // two cells draw with at the finer cell's.
    #[test]
    fn a_cell_is_as_fine_as_its_nearest_patch() {
        let mut materials = MaterialCache::new();
        let mut backend = NullBackend::new();
        for t in [11, 12] {
            (materials.add_texture_at(&mut backend, t, Some(&shading_map(0)), 0)).unwrap();
        }
        let (_, mut mesh) = shiny_road();
        mesh.origin = Vec3::new(1000.0, 0.0, 0.0);
        mesh.patches = vec![
            (Vec3::new(150.0, 0.0, 0.0), 70.0),
            (Vec3::new(-150.0, 0.0, 0.0), 70.0),
        ];
        let mut near = CellLevel::of(&mesh);
        mesh.origin.x = 1400.0;
        let mut far = CellLevel::of(&mesh);
        for (x, level) in [(850.0, 0), (1000.0, 2), (0.0, 3)] {
            let eye = Vec3::new(x, 0.0, 0.0);
            near.update(&mut materials, eye);
            far.update(&mut materials, eye);
            assert_eq!(materials.wanted_level(11), Some(level), "at {x}");
        }
        near.let_go(&mut materials);
        far.let_go(&mut materials);
        assert_eq!(materials.wanted_level(11), None);
    }

    // The fault of the far signs (issue 1647) reached roads that share a
    // map with a prop: read at level 3 for the far prop it was kept as
    // missing, and the road drawn with a whole highlight, near or far. As
    // a solid colour it gives way to the road's own map.
    #[test]
    fn a_road_gets_its_own_map_after_a_far_prop_brought_in_a_solid_one() {
        let mut backend = NullBackend::new();
        let mut materials = MaterialCache::new();
        for t in [11, 12] {
            (materials.add_texture_at(&mut backend, t, Some(&shading_map(3)), 3)).unwrap();
        }
        materials.hold_levels(&[11, 12], 3);
        let (mut world, _send) = world_with_a_shiny_road(&mut backend, &mut materials);
        world
            .update(&mut backend, &mut materials, Vec3::ZERO)
            .unwrap();
        let shown = |world: &World, materials: &MaterialCache, backend: &NullBackend| {
            let map = road_of(world, backend).specular.unwrap().map;
            assert_eq!(map, materials.uploaded(11).map(|t| t.handle));
            materials.uploaded(11).unwrap().solid
        };
        assert!(shown(&world, &materials, &backend));
        let mut asked = materials.relevel_with(&mut backend, shading_map);
        asked.sort_unstable();
        assert_eq!(asked, [(11, 0), (12, 0)]);
        assert!(!shown(&world, &materials, &backend));
    }

    // What reads its textures whole keeps them so: a model of the world's,
    // a low-resolution tile, and a cell that uses one as its picture too.
    #[test]
    fn a_road_map_something_reads_whole_stays_whole() {
        let mut materials = MaterialCache::new();
        let mut backend = NullBackend::new();
        (materials.add_texture_at(&mut backend, 11, Some(&shading_map(0)), 0)).unwrap();
        materials.want_whole([11]);
        let (_, mut mesh) = shiny_road();
        let mut level = CellLevel::of(&mesh);
        assert_eq!(level.textures, [11, 12]);
        level.update(&mut materials, Vec3::new(900.0, 0.0, 0.0));
        assert_eq!(materials.wanted_level(11), Some(0));
        assert_eq!(materials.wanted_level(12), Some(3));

        mesh.surfaces
            .push(TerrainSurface::Surface(road_material(11)));
        assert_eq!(CellLevel::of(&mesh).textures, [12]);
        mesh.patches.clear();
        assert!(CellLevel::of(&mesh).textures.is_empty());
    }

    // A debug tint draws a textured road without its texture, and a cell
    // repeats records that draw nothing: neither is a road gone pale.
    #[test]
    fn a_tinted_road_and_a_record_not_drawn_are_not_named() {
        let mut backend = NullBackend::new();
        let mut materials = MaterialCache::new();
        materials
            .add_texture(&mut backend, 7, Some(&plain_texture()))
            .unwrap();
        let untextured = materials
            .define(&mut backend, &MaterialDesc::default())
            .unwrap();
        let mut mesh = TerrainMesh {
            surfaces: vec![TerrainSurface::Surface(road_material(7))],
            ranges: vec![(0, 3, 0)],
            ..TerrainMesh::default()
        };
        assert!(suspect_pieces(5, &mesh, &[untextured], &materials).is_empty());

        mesh.surfaces
            .push(TerrainSurface::Surface(road_material(0)));
        let ids = [untextured; 2];
        assert!(suspect_pieces(5, &mesh, &ids, &materials).is_empty());
        mesh.ranges.push((3, 3, 1));
        assert_eq!(suspect_pieces(5, &mesh, &ids, &materials).len(), 1);
    }

    // What is a loose body is found where it lies now, by the piece's
    // place and the object's size.
    #[test]
    fn a_loose_object_is_found_where_it_lies() {
        let mut physics = Physics::new();
        let half = Vec3::splat(0.5);
        let block = crate::LoosePiece::block(None, Vec3::ZERO, half, 100.0);
        let mut body = |x: f32| {
            let at = Mat4::from_translation(Vec3::new(x, 0.0, 0.0));
            physics.add_prop_body(&block, at, true)
        };
        let mut knocked: FastMap<usize, Vec<DebrisId>> = FastMap::default();
        knocked.insert(7, vec![body(3.0)]);
        knocked.insert(2, vec![body(40.0), body(5.0)]);
        knocked.insert(9, vec![body(20.0)]);
        let near = |half: f32| knocked_within(&knocked, &physics, Vec3::ZERO, 6.0, |_| half);
        assert_eq!(near(0.0), [2, 7]);
        assert_eq!(near(15.0), [2, 7, 9]);
    }

    // An object that is a body of its own is where that has been moved to,
    // by its model's origin rather than the body's.
    #[test]
    fn a_moved_objects_place_is_its_bodys() {
        let at = Vec3::new(5.0, 1.0, 0.0);
        let mut index = WorldIndex::default();
        index.objects.push(crate::world::ObjectPlacement {
            entity: 9,
            model: 3,
            position: at,
            rotation: Quat::IDENTITY,
            named: false,
            fade: None,
            template: 0,
        });
        let mut world = World::by_hand(index).unwrap();
        let place = |w: &World| w.object_place(0).unwrap();
        assert_eq!(place(&world), Mat4::from_translation(at));
        let mut block = crate::LoosePiece::block(None, Vec3::ZERO, Vec3::splat(0.5), 100.0);
        block.from_model = Mat4::from_translation(-Vec3::Y);
        world.loose.insert(3, Arc::new(Loose::single(block)));
        assert_eq!(world.raise_bodies([0]), 1);
        let same = |a: Mat4, b: Mat4| a.abs_diff_eq(b, 1e-4);
        assert!(same(place(&world), Mat4::from_translation(at)));
        let to = Mat4::from_rotation_translation(Quat::from_rotation_y(1.0), Vec3::X * 20.0);
        let body = world.knocked[&0][0];
        world.physics.move_debris(body, to);
        let want = to * Mat4::from_translation(-Vec3::Y);
        assert!(same(place(&world), want), "{}", place(&world));
        assert!(world.object_place(1).is_none());
    }

    // The standing objects are made bodies in the same order from two maps
    // seeded differently (as two runs' are), so their physics handles are
    // too.
    #[test]
    fn a_cells_ground_takes_its_fade_and_grain_repeat() {
        let materials = crate::model::MaterialCache::new();
        let fade = crate::world::TerrainFade {
            global_start: -75.0,
            global_end: 300.0,
            ..crate::world::TerrainFade::default()
        };
        let cell = ground_material(&materials, None, None, &[], Some(fade));
        assert_eq!(cell.ground_fade, Some(fade.ground()));
        // Low-resolution tiles keep the renderer's own.
        let tile = ground_material(&materials, None, None, &[], None);
        assert_eq!(tile.ground_fade, None);
        // A different fade is a different material.
        assert_ne!(
            ground_key(Some(1), Some(2), &[], Some(fade)),
            ground_key(
                Some(1),
                Some(2),
                &[],
                Some(crate::world::TerrainFade::default())
            )
        );
    }

    #[test]
    fn standing_objects_become_bodies_in_object_order_whatever_the_seed() {
        use std::collections::hash_map::RandomState;
        let fill = |seed: RandomState| {
            let mut models: HashMap<u32, (), RandomState> = HashMap::with_hasher(seed);
            let mut by_model: HashMap<u32, Vec<usize>> = HashMap::new();
            for m in 0..200u32 {
                models.insert(m * 7919, ());
                by_model.insert(m * 7919, vec![(m as usize * 37) % 211, 400 + m as usize]);
            }
            (models, by_model)
        };
        let (a, by_a) = fill(RandomState::new());
        let (b, by_b) = fill(RandomState::new());
        let first = in_object_order(a.keys(), &by_a);
        let second = in_object_order(b.keys(), &by_b);
        assert_eq!(first, second);
        assert!(first.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(first.len(), 400);
    }

    /// A texture 4 wide of one `finest` wide, as the level it was read at
    /// left it.
    fn texture_of(finest: u32) -> crate::assets::DecodedTexture {
        crate::assets::DecodedTexture {
            width: 4,
            height: 4,
            finest: (finest, finest),
            mips: vec![vec![255; 64]],
            ..plain_texture()
        }
    }

    /// A model drawn with `texture` alone, in place of the osprey's own
    /// materials.
    fn model_with(hash: u32, texture: u32) -> CpuModel {
        let mut m = crate::osprey::model();
        m.hash = hash;
        for material in &mut m.materials {
            *material = road_material(texture);
        }
        m
    }

    /// Puts the island's one object, of model 5, at the origin, and has the
    /// loader send texture 7 whole and then the model.
    fn stand_one(
        world: &mut World,
        send: &Sender<Loaded>,
        backend: &mut NullBackend,
        materials: &mut MaterialCache,
        model: CpuModel,
    ) {
        let whole = crate::assets::DecodedTexture {
            finest: (4, 4),
            ..texture_of(4)
        };
        send.send(Loaded::Texture(7, Some(whole))).unwrap();
        stand_unsent(world, send, backend, materials, model);
    }

    /// As [`stand_one`], the loader sending the model alone.
    fn stand_unsent(
        world: &mut World,
        send: &Sender<Loaded>,
        backend: &mut NullBackend,
        materials: &mut MaterialCache,
        model: CpuModel,
    ) {
        let object = ObjectPlacement {
            entity: 0x99,
            model: 5,
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            named: false,
            fade: None,
            template: 0,
        };
        world.index = Arc::new(WorldIndex {
            objects: vec![object],
            ..Default::default()
        });
        world.objects.insert(bucket(0.0, 0.0), vec![0]);
        world.by_model.insert(5, vec![0]);
        world.models.insert(5, Slot::Loading);
        world.model_asked.insert(5, 0);
        send.send(Loaded::Model(5, Ok(Box::new(model)))).unwrap();
        world.receive(backend, materials).unwrap();
        assert!(matches!(world.models.get(&5), Some(Slot::Ready(_))));
    }

    /// Has a far prop's model bring texture 7 in at `level` and hold it, its
    /// own material drawing with it.
    fn a_prop_holds_seven(
        backend: &mut NullBackend,
        materials: &mut MaterialCache,
        level: u8,
    ) -> GpuModel {
        let read = if level == 0 {
            whole_seven()
        } else {
            texture_of(16)
        };
        materials
            .add_texture_at(backend, 7, Some(&read), level)
            .unwrap();
        let mut prop = GpuModel::upload(backend, materials, &model_with(6, 7)).unwrap();
        prop.hold_texture_level(materials, level);
        prop
    }

    /// Texture 7 as level 0 has it: 16 wide.
    fn whole_seven() -> crate::assets::DecodedTexture {
        crate::assets::DecodedTexture {
            width: 16,
            height: 16,
            mips: vec![vec![255; 16 * 16 * 4]],
            ..texture_of(16)
        }
    }

    // Issue 1754: a far prop's model read texture 7 at level 3 and the
    // island's object close by, sharing it, wants it whole. The finest level
    // any holder asks for wins (`Res_AddLevelRef` 0x82847D98): it is read
    // again whole and both draw with that one. Until it is in, the log names
    // the object.
    #[test]
    fn a_shared_texture_a_far_model_left_coarse_is_read_whole() {
        // The loader sends the texture with the object, or had sent it
        // before (it was freed since, and the prop read it).
        for sent in [true, false] {
            let mut backend = NullBackend::new();
            let mut materials = MaterialCache::new();
            let (mut world, _asked, send) = bare_world(&mut backend, &mut materials);
            let prop = a_prop_holds_seven(&mut backend, &mut materials, 3);
            let coarse = materials.texture(7).unwrap().0;
            let model = model_with(5, 7);
            if sent {
                stand_one(&mut world, &send, &mut backend, &mut materials, model);
            } else {
                stand_unsent(&mut world, &send, &mut backend, &mut materials, model);
            }

            assert_eq!(materials.texture_level(7), Some(3));
            let found = world.coarse_near(&materials, Vec3::ZERO);
            assert_eq!(found.len(), 1);
            assert_eq!((found[0].model, found[0].texture), (Some(5), Some(7)));
            assert_eq!(
                found[0].line,
                "coarse: placed object 00000099 at [0, 0] 0 m off, read whole, model 00000005: \
                 texture 00000007 is 4x4 of 16x16, read at level 3, level 0 asked for"
            );
            // Far from it, nothing is said.
            assert!(world.coarse_near(&materials, Vec3::X * 150.0).is_empty());

            let asked = materials.relevel_with(&mut backend, |_| whole_seven());
            assert_eq!(asked, [(7, 0)]);
            assert_eq!(materials.texture_level(7), Some(0));
            assert!(world.coarse_near(&materials, Vec3::ZERO).is_empty());
            let whole = materials.texture(7).unwrap().0;
            assert_ne!(whole, coarse);
            let Some(Slot::Ready(object)) = world.models.get(&5) else {
                panic!("the object is not up");
            };
            for &id in object.material_ids().iter().chain(prop.material_ids()) {
                assert_eq!(backend.material(id).texture, Some(whole));
            }
        }
    }

    // The other way round: the prop was close and had read the texture at
    // level 0, then goes off. The island's object still wants it whole.
    #[test]
    fn a_shared_texture_stays_whole_as_the_other_model_goes_off() {
        let mut backend = NullBackend::new();
        let mut materials = MaterialCache::new();
        let (mut world, _asked, send) = bare_world(&mut backend, &mut materials);
        let mut prop = a_prop_holds_seven(&mut backend, &mut materials, 0);
        stand_unsent(
            &mut world,
            &send,
            &mut backend,
            &mut materials,
            model_with(5, 7),
        );
        prop.hold_texture_level(&mut materials, 3);
        let asked = materials.relevel_with(&mut backend, |_| texture_of(16));
        assert_eq!(asked, []);
        assert_eq!(materials.texture_level(7), Some(0));
        assert!(world.coarse_near(&materials, Vec3::ZERO).is_empty());
    }

    // Held by props alone it still follows them, down as well as up.
    #[test]
    fn a_texture_of_props_alone_follows_their_level() {
        let mut backend = NullBackend::new();
        let mut materials = MaterialCache::new();
        let mut prop = a_prop_holds_seven(&mut backend, &mut materials, 0);
        prop.hold_texture_level(&mut materials, 3);
        let asked = materials.relevel_with(&mut backend, |_| texture_of(16));
        assert_eq!(asked, [(7, 3)]);
        assert_eq!(materials.texture_level(7), Some(3));
    }

    // An object that comes loose whole is a body of its own as soon as its
    // model is in, with nothing having hit it, and `near` leaves it out: it
    // is named where it lies, and no longer where it was placed.
    #[test]
    fn a_loose_objects_coarse_model_is_named_where_it_lies() {
        let mut backend = NullBackend::new();
        let mut materials = MaterialCache::new();
        let (mut world, _asked, send) = bare_world(&mut backend, &mut materials);
        let mut model = model_with(5, 7);
        model.lods = (1, 0);
        let nodes = model.pieces.iter().map(|p| usize::from(p.at) + 1).max();
        let mut rest = vec![Mat4::IDENTITY; nodes.unwrap()];
        for p in &model.pieces {
            rest[usize::from(p.at)] = p.local;
        }
        let piece = crate::LoosePiece::block(None, Vec3::ZERO, Vec3::splat(0.5), 50.0);
        let loose = Loose::on_nodes(&vec![None; rest.len()], vec![piece], false, rest);
        let mut shape = CollisionShape::cuboid(Vec3::splat(0.5));
        shape.loose = loose.map(Arc::new);
        model.collision = Some(shape);
        stand_one(&mut world, &send, &mut backend, &mut materials, model);
        assert_eq!(world.as_bodies().count(), 1);
        assert!(world.near(Vec3::ZERO, coarse_log::CLOSE).is_empty());

        let named = world.coarse_near(&materials, Vec3::ZERO);
        assert_eq!(named.len(), 1);
        assert!(
            named[0].line.contains("00000099 (a loose body)"),
            "{}",
            named[0].line
        );
        let away = Vec3::new(150.0, 0.0, 0.0);
        assert!(world.coarse_near(&materials, away).is_empty());
        let body = world.knocked[&0][0];
        (world.physics).move_debris(body, Mat4::from_translation(away));
        assert!(world.coarse_near(&materials, Vec3::ZERO).is_empty());
        let named = world.coarse_near(&materials, away);
        assert_eq!(named.len(), 1);
        assert!(named[0].line.contains("at [15"), "{}", named[0].line);
    }

    // The same scatter texture in two cells is one entry to name.
    #[test]
    fn a_scatter_texture_is_named_once_whatever_the_cell() {
        let mut backend = NullBackend::new();
        let mut materials = MaterialCache::new();
        let (mut world, _asked, send) = bare_world(&mut backend, &mut materials);
        materials
            .add_texture(&mut backend, 7, Some(&texture_of(16)))
            .unwrap();
        for cell in [5, 6] {
            world.scatter.insert(cell, Slot::Loading);
            let found = crate::scatter::CellScatter {
                meshes: vec![crate::scatter::ClumpMesh {
                    vertices: vec![0; 3 * world::SIMPLE_STRIDE],
                    indices: vec![0, 1, 2],
                    material: road_material(7),
                    fade: [0.0; 2],
                    instances: vec![Mat4::IDENTITY],
                }],
            };
            send.send(Loaded::Scatter(cell, Ok(found))).unwrap();
        }
        world.receive(&mut backend, &mut materials).unwrap();
        let found = world.coarse_near(&materials, Vec3::ZERO);
        assert_eq!(found.len(), 2);
        let mut log = coarse_log::CoarseLog::default();
        assert!(log.lines(found.clone()).is_empty());
        assert_eq!(log.lines(found).len(), 1);
    }

    // Issue 1647: a sign whose texture could not be read is drawn plain, and
    // the log names it. Nothing asks for the texture again, though the
    // island's object wants it whole (the port as it stands, not the 360's).
    #[test]
    fn a_sign_without_its_texture_is_named() {
        let mut backend = NullBackend::new();
        let mut materials = MaterialCache::new();
        let (mut world, _asked, send) = bare_world(&mut backend, &mut materials);
        // A far prop's read of it at level 3 failed.
        (materials.add_texture_at(&mut backend, 7, None, 3)).unwrap();
        stand_one(
            &mut world,
            &send,
            &mut backend,
            &mut materials,
            model_with(5, 7),
        );
        assert_eq!(materials.relevel_with(&mut backend, |_| whole_seven()), []);
        assert!(world.coarse_near(&materials, Vec3::ZERO).is_empty());

        let index = Arc::get_mut(&mut world.index).unwrap();
        index.objects[0].template = 0x8000_0001;
        let names = &mut index.template_db.names;
        names.insert(0x8000_0001, "_road_sign01".into());
        let found = world.coarse_near(&materials, Vec3::ZERO);
        assert_eq!(found.len(), 1);
        assert!(found[0].sign);
        let line = &found[0].line;
        assert!(
            line.starts_with(
                "sign: placed object 00000099 at [0, 0] 0 m off, read whole, \
                 template \"_road_sign01\", model 00000005: \
                 material 00000001 without base texture 00000007"
            ),
            "{line}"
        );
    }

    // With no other holder the same object's texture is whole.
    #[test]
    fn a_texture_read_whole_is_not_named() {
        let mut backend = NullBackend::new();
        let mut materials = MaterialCache::new();
        let (mut world, _asked, send) = bare_world(&mut backend, &mut materials);
        stand_one(
            &mut world,
            &send,
            &mut backend,
            &mut materials,
            model_with(5, 7),
        );
        assert_eq!(materials.texture_level(7), Some(0));
        assert!(world.coarse_near(&materials, Vec3::ZERO).is_empty());
    }

    // A destroyed object is drawn with its wrecked parts, at the level of
    // detail its model is at: a coarser one than its finest is named; one
    // with no wreck draws nothing and is not.
    #[test]
    fn a_ruins_coarse_geometry_is_named() {
        let mut backend = NullBackend::new();
        let mut materials = MaterialCache::new();
        let (mut world, _asked, send) = bare_world(&mut backend, &mut materials);
        let mut model = model_with(5, 7);
        model.lods = (1, 0);
        model.hidden = [vec![false, true], vec![true, false]];
        stand_one(&mut world, &send, &mut backend, &mut materials, model);
        world.destroyed.insert(0);
        let lines: Vec<String> = (world.coarse_near(&materials, Vec3::ZERO).into_iter())
            .map(|c| c.line)
            .collect();
        assert_eq!(
            lines,
            [
                "coarse: placed object 00000099 (destroyed) at [0, 0] 0 m off, read whole, \
                 model 00000005: geometry is LOD 1, finest 0"
            ]
        );
        if let Some(Slot::Ready(m)) = world.models.get_mut(&5) {
            *m = GpuModel::upload(&mut backend, &mut materials, &{
                let mut m = model_with(5, 7);
                m.lods = (1, 0);
                m
            })
            .unwrap();
        }
        assert!(world.coarse_near(&materials, Vec3::ZERO).is_empty());
    }

    /// A tree's stand-in is named with why it stands so near: its model
    /// not in yet, or its fade distance still growing. Drawn by its
    /// model, that is named and the stand-in is not.
    #[test]
    fn foliage_large_at_the_camera_is_named_as_it_is_drawn() {
        let mut backend = NullBackend::new();
        let mut materials = MaterialCache::new();
        let (mut world, _asked, send) = bare_world(&mut backend, &mut materials);
        let mut model = model_with(5, 7);
        model.bounds = (Vec3::new(-3.0, 0.0, -3.0), Vec3::new(3.0, 9.0, 3.0));
        model.hardpoints = Arc::new(vec![
            (crate::foliage_push::STILL, Mat4::IDENTITY),
            (crate::foliage_push::SWAYING, Mat4::IDENTITY),
        ]);
        stand_one(&mut world, &send, &mut backend, &mut materials, model);
        world.index = Arc::new(WorldIndex {
            objects: vec![ObjectPlacement {
                entity: world::TREE_ENTITIES,
                fade: Some(200.0),
                ..world.index.objects[0]
            }],
            ..Default::default()
        });
        world.far_trees = vec![Some(FarTreeGpu {
            vertex_buffer: world.sea.0,
            index_buffer: world.sea.1,
            ranges: vec![(0, 6, world.sea.2, false)],
            middle: 5.0,
            radius: 5.0f32.hypot(4.0),
            half: (4.0, 5.0),
        })];
        let ready = world.models.insert(5, Slot::Loading).unwrap();
        let everything = Frustum::everything();
        let mut look = |world: &mut World, eye: Vec3, f: &Frustum| -> Vec<(Kind, String)> {
            backend.begin_frame(&Default::default()).unwrap();
            let mut queue = DrawQueue::default();
            world.draw(&mut backend, &mut queue, eye, f).unwrap();
            backend.end_frame().unwrap();
            (world.close_foliage(&materials, eye, f).into_iter())
                .map(|c| (c.kind, c.line))
                .collect()
        };

        let near = Vec3::new(4.0, 2.0, 0.0);
        let found = look(&mut world, near, &everything);
        assert_eq!(
            found,
            [(
                Kind::StandIn,
                "foliage close: tree stand-in (a flat card facing the camera) of f0000000 at [0, 0] \
                 4.0 m off, 8.0 m wide, 10.0 m high, opacity 1.00; its model 00000005 is loading, \
                 its fade distance 200 m now of 200 m"
                    .to_owned()
            )]
        );
        // Drawn, but not large from here.
        assert!(look(&mut world, Vec3::new(6.0, 2.0, 0.0), &everything).is_empty());
        // Behind the camera.
        let view = Mat4::look_to_rh(near + Vec3::X * 5.0, Vec3::X, Vec3::Y);
        let proj = Mat4::perspective_rh(1.0, 1.0, 0.1, 100.0);
        let away = Frustum::from_view_proj(proj * view);
        assert!(look(&mut world, near + Vec3::X * 0.5, &away).is_empty());

        // Its model in: that is drawn, and named.
        world.models.insert(5, ready);
        world.tree_fades.insert(0, 200.0);
        let found = look(&mut world, near, &everything);
        assert_eq!(
            found,
            [(
                Kind::Model,
                "foliage close: model 00000005 of placed object f0000000 at [0, 0] 1.0 m off its \
                 box, 9.0 m across, its swaying leaves hidden"
                    .to_owned()
            )]
        );
        // Its wreck is other pieces: nothing is said of its leaves.
        if let Some(Slot::Ready(m)) = world.models.get_mut(&5) {
            *m = {
                let mut wreck = model_with(5, 7);
                wreck.bounds = m.bounds;
                wreck.hardpoints = m.hardpoints.clone();
                wreck.hidden = [vec![false, true], vec![true, false]];
                GpuModel::upload(&mut NullBackend::new(), &mut MaterialCache::new(), &wreck)
                    .unwrap()
            };
        }
        world.destroyed.insert(0);
        let lines: Vec<String> = (world.close_foliage(&MaterialCache::new(), near, &everything))
            .into_iter()
            .map(|c| c.line)
            .collect();
        assert_eq!(
            lines,
            [
                "foliage close: model 00000005 of placed object f0000000 (destroyed) at [0, 0] \
              1.0 m off its box, 9.0 m across"
            ]
        );
        world.destroyed.clear();
        // Its fade distance still under how far it stands: its
        // stand-in again.
        world.tree_fades.insert(0, 1.0);
        let found = look(&mut world, near, &everything);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, Kind::StandIn);
        assert!(
            found[0]
                .1
                .contains("is loaded, its fade distance 1 m now of 200 m")
        );
    }

    /// A world of trees of one species (fade 200 m) at `places`, its model
    /// (5) in, `wind_rest` the nodes of its swaying leaves.
    fn grove(
        backend: &mut NullBackend,
        materials: &mut MaterialCache,
        places: &[Vec3],
        wind_rest: Vec<bool>,
    ) -> World {
        let (mut world, _asked, send) = bare_world(backend, materials);
        let mut model = model_with(5, 7);
        model.wind_rest = wind_rest;
        stand_one(&mut world, &send, backend, materials, model);
        let one = world.index.objects[0];
        world.index = Arc::new(WorldIndex {
            objects: (places.iter().zip(0..))
                .map(|(&position, k)| ObjectPlacement {
                    entity: world::TREE_ENTITIES | k,
                    fade: Some(200.0),
                    position,
                    ..one
                })
                .collect(),
            ..Default::default()
        });
        world.objects.clear();
        for (i, p) in places.iter().enumerate() {
            (world.objects.entry(bucket(p.x, p.z)).or_default()).push(i);
        }
        world.far_trees = vec![Some(FarTreeGpu {
            vertex_buffer: world.sea.0,
            index_buffer: world.sea.1,
            ranges: vec![(0, 6, world.sea.2, false)],
            middle: 5.0,
            radius: 5.0f32.hypot(4.0),
            half: (4.0, 5.0),
        })];
        world
    }

    /// Draws a frame from `eye`: each stand-in drawn (tree, opacity), and
    /// how many models were.
    fn trees_from(
        world: &mut World,
        backend: &mut NullBackend,
        eye: Vec3,
    ) -> (Vec<(usize, f32)>, usize) {
        backend.begin_frame(&Default::default()).unwrap();
        let mut queue = DrawQueue::default();
        let everything = Frustum::everything();
        world.draw(backend, &mut queue, eye, &everything).unwrap();
        backend.end_frame().unwrap();
        (world.stood_in[0].clone(), world.stats.objects_drawn)
    }

    // Issue 1554, 0x821F0938: each tree has its own fade distance, from
    // 0.75 of its own distance as its model comes in, so one by the eye
    // gives its flat stand-in up as soon as any other. With one for a 200 m
    // bucket, from its middle, an eye at the middle kept them all flat.
    #[test]
    fn a_tree_by_the_eye_gives_up_its_stand_in_in_its_own_time() {
        let mut backend = NullBackend::new();
        let mut materials = MaterialCache::new();
        // The middle of a bucket.
        let eye = Vec3::new(100.0, 0.0, 100.0);
        let places = [
            eye + Vec3::X * 3.0,
            eye + Vec3::X * 60.0,
            eye + Vec3::X * 250.0,
        ];
        let mut world = grove(&mut backend, &mut materials, &places, Vec::new());
        let mut see = |world: &mut World, eye| trees_from(world, &mut backend, eye);
        let far = (2, 1.0);
        assert_eq!(see(&mut world, eye), (vec![(0, 1.0), (1, 1.0), far], 0));
        // 1.01^29 is the first over 1 / 0.75.
        for _ in 0..28 {
            assert_eq!(see(&mut world, eye).1, 0);
        }
        assert_eq!(see(&mut world, eye).1, 2);
        // 1.01^58 is the first over 1 / 0.75^2: the stand-ins are gone.
        for _ in 0..28 {
            assert_eq!(see(&mut world, eye).0.len(), 3);
        }
        assert_eq!(see(&mut world, eye), (vec![far], 2));
        // Settled (from 2.25 m to 200 m in 451 frames), a tree is drawn as
        // its species' distance has it.
        for _ in 0..400 {
            see(&mut world, eye);
        }
        assert_eq!(see(&mut world, eye - Vec3::X * 115.0).0, [(1, 0.5), far]);
        // Out of its reach it is a stand-in, and comes in afresh.
        assert_eq!(see(&mut world, eye - Vec3::X * 210.0).0.len(), 3);
        assert!(world.tree_fades.is_empty());
        assert_eq!(see(&mut world, eye), (vec![(0, 1.0), (1, 1.0), far], 0));
        // So does one whose model went.
        world.models.insert(5, Slot::Loading);
        assert_eq!(see(&mut world, eye).0.len(), 3);
        assert!(world.tree_fades.is_empty());
    }

    // 0x821F1038, 0x821F0938, 0x821F0D30: a tree brought down has no
    // stand-in: near, far, or its model not in.
    #[test]
    fn a_tree_brought_down_has_no_stand_in() {
        let mut backend = NullBackend::new();
        let mut materials = MaterialCache::new();
        let places = [Vec3::ZERO, Vec3::X, Vec3::Z, Vec3::NEG_X];
        let mut world = grove(&mut backend, &mut materials, &places, Vec::new());
        world.taken.insert(0);
        world.knocked.insert(1, Vec::new());
        world.destroyed.insert(2);
        let standing = [(3, 1.0)];
        let mut see = |world: &mut World, eye| trees_from(world, &mut backend, eye).0;
        assert_eq!(see(&mut world, Vec3::Y), standing);
        assert_eq!(see(&mut world, Vec3::X * 300.0), standing);
        world.models.insert(5, Slot::Loading);
        assert_eq!(see(&mut world, Vec3::Y), standing);
    }

    // Issue 1554, 0x82414218: the island's own trees show one set of
    // leaves at rest, not both; what is on other nodes draws as before.
    #[test]
    fn an_island_trees_swaying_leaves_are_not_drawn_at_rest() {
        let mut backend = NullBackend::new();
        let mut materials = MaterialCache::new();
        let model = model_with(5, 7);
        let swaying = usize::from(model.pieces[0].at);
        let rest: Vec<bool> = (0..=swaying).map(|n| n == swaying).collect();
        let drawn = |world: &World, flying: &[bool]| {
            let Some(Slot::Ready(m)) = world.models.get(&5) else {
                panic!("the model is not up");
            };
            let mut standing = DrawQueue::default();
            m.draw_as(&mut standing, Mat4::IDENTITY, false);
            let mut down = DrawQueue::default();
            m.draw_moved(&mut down, Mat4::IDENTITY, &[], false, flying);
            (standing.len(), down.len())
        };
        let on = |p: &&crate::model::CpuPiece| usize::from(p.at) == swaying;
        let of = model.pieces.iter().filter(on).count();
        assert!(of > 0 && of < model.pieces.len());
        let flying = vec![true; swaying + 1];
        let whole = grove(&mut backend, &mut materials, &[Vec3::ZERO], Vec::new());
        let both = drawn(&whole, &flying);
        let still = grove(&mut backend, &mut materials, &[Vec3::ZERO], rest);
        let one = drawn(&still, &flying);
        assert!(one.0 < both.0 && one.0 > 0);
        assert!(one.1 < both.1 && one.1 > 0);
        assert_eq!(both.0 - one.0, both.1 - one.1);
    }

    /// Ground scatter is named by each large instance, at its own scale.
    #[test]
    fn scatter_large_at_the_camera_is_named() {
        let mut backend = NullBackend::new();
        let mut materials = MaterialCache::new();
        let (mut world, _asked, send) = bare_world(&mut backend, &mut materials);
        materials
            .add_texture(&mut backend, 7, Some(&texture_of(16)))
            .unwrap();
        world.scatter.insert(5, Slot::Loading);
        let mut vertices = Vec::new();
        for p in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
            for f in p.into_iter().chain([0.0; 5]) {
                vertices.extend(f.to_le_bytes());
            }
        }
        let twice =
            |x: f32| Mat4::from_translation(Vec3::X * x) * Mat4::from_scale(Vec3::splat(2.0));
        let found = crate::scatter::CellScatter {
            meshes: vec![crate::scatter::ClumpMesh {
                vertices,
                indices: vec![0, 1, 2],
                material: m2_assets::model::Material {
                    flags: flags::CUT_OUT,
                    ..road_material(7)
                },
                fade: [50.0, 70.0],
                instances: vec![twice(10.0), twice(1.0), twice(1.25)],
            }],
        };
        send.send(Loaded::Scatter(5, Ok(found))).unwrap();
        world.receive(&mut backend, &mut materials).unwrap();

        let everything = Frustum::everything();
        let eye = Vec3::new(0.5, 1.0, 0.0);
        let found = world.close_foliage(&materials, eye, &everything);
        assert_eq!(found.len(), 2);
        assert_ne!(found[0].id, found[1].id);
        assert_eq!(
            found[0].line,
            "foliage close: ground scatter of cell 00000005, texture 00000007 (a cut-out), \
             at [1, 0] 0.5 m off, 2.0 m across at scale 2.00"
        );
        let off = Vec3::new(-0.5, 1.0, 0.0);
        assert!(world.close_foliage(&materials, off, &everything).is_empty());
    }

    /// Depth is along the view, not the distance, as the 360's fade is.
    #[test]
    fn a_clump_goes_by_its_depth() {
        let eye = Vec3::new(100.0, 5.0, -40.0);
        let view = Mat4::look_to_rh(eye, Vec3::X, Vec3::Y);
        let proj = Mat4::perspective_rh(1.0, 16.0 / 9.0, 0.1, 1000.0);
        let f = Frustum::from_view_proj(proj * view);
        for p in [Vec3::new(30.0, 0.0, 0.0), Vec3::new(30.0, 4.0, 15.0)] {
            assert!(
                (f.depth(eye + p) - 30.0).abs() < 0.01,
                "{}",
                f.depth(eye + p)
            );
        }
        assert_eq!(Frustum::everything().depth(eye), 0.0);

        let fade = Some(DepthFade {
            whole: 30.0,
            gone: 50.0,
        });
        assert_eq!(clump_fades(20.0, fade), Some(false));
        assert_eq!(clump_fades(30.0, fade), Some(true));
        assert_eq!(clump_fades(50.0 + CLUMP_RADIUS * 0.9, fade), Some(true));
        assert_eq!(clump_fades(50.0 + CLUMP_RADIUS, fade), None);
        assert_eq!(clump_fades(500.0, None), Some(false));
    }

    #[test]
    fn the_frustum_sees_ahead_not_behind() {
        let view = Mat4::look_at_rh(Vec3::ZERO, Vec3::new(0.0, 0.0, -1.0), Vec3::Y);
        let proj = Mat4::perspective_rh(1.0, 1.5, 0.1, 1000.0);
        let f = Frustum::from_view_proj(proj * view);
        assert!(f.sees(Vec3::new(0.0, 0.0, -50.0), 1.0));
        assert!(!f.sees(Vec3::new(0.0, 0.0, 50.0), 1.0));
        assert!(!f.sees(Vec3::new(200.0, 0.0, -50.0), 1.0));
        // Big enough to reach into view from just outside it.
        assert!(f.sees(Vec3::new(60.0, 0.0, -50.0), 40.0));
        assert!(Frustum::everything().sees(Vec3::new(0.0, 0.0, 50.0), 0.0));
    }

    /// A clump is only left whole when none of its instances would have
    /// drawn by itself.
    #[test]
    fn a_clump_left_out_has_nothing_to_draw() {
        let eye = Vec3::new(3.0, 8.0, -5.0);
        let frustum = Frustum::from_view_proj(
            Mat4::perspective_rh(1.0, 1.6, 0.1, 5000.0)
                * Mat4::look_to_rh(eye, Vec3::new(0.3, -0.1, -1.0), Vec3::Y),
        );
        let (reach, fade) = (
            120.0,
            Some(DepthFade {
                whole: 30.0,
                gone: 50.0,
            }),
        );
        let (mut left, mut kept) = (0, 0);
        for x in -30..30 {
            for z in -30..30 {
                let at = Vec3::new(x as f32 * 9.0, 2.0, z as f32 * 9.0);
                let places = [at, at + Vec3::new(14.0, 1.0, -11.0)];
                let bounds = places_bounds(&places.map(Mat4::from_translation));
                for fade in [fade, None] {
                    let drawn = places.iter().any(|&p| {
                        p.distance(eye) <= reach
                            && frustum.sees(p, CLUMP_RADIUS)
                            && clump_fades(frustum.depth(p), fade).is_some()
                    });
                    if clumps_out(bounds, eye, reach, &frustum, fade) {
                        assert!(!drawn, "{at}");
                        left += 1;
                    } else {
                        kept += 1;
                    }
                }
            }
        }
        assert!(left > 6000 && kept > 0, "{left} left, {kept} kept");
    }

    #[test]
    fn buckets_floor_negative_coordinates() {
        assert_eq!(bucket(0.0, 0.0), (0, 0));
        assert_eq!(bucket(199.0, -1.0), (0, -1));
        assert_eq!(bucket(-200.0, 400.0), (-1, 2));
    }
}
